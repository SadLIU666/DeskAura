use crate::models::IconCacheEntry;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use std::collections::HashMap;
use std::ffi::c_void;
use std::fs;
use std::mem::size_of;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::UNIX_EPOCH;
use windows::core::PCWSTR;
use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, GetObjectW, BITMAP, BITMAPINFO,
    BITMAPINFOHEADER, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ,
};
use windows::Win32::UI::Shell::{
    IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY,
};

const MAX_CACHE_ENTRIES: usize = 400;
const MAX_CACHE_BYTES: usize = 8 * 1024 * 1024;
const CACHE_TTL_SECS: u64 = 7 * 24 * 3600;

pub fn get_cache_file_path() -> PathBuf {
    let base = dirs::cache_dir().unwrap_or_else(|| PathBuf::from("."));
    let dir = base.join("DeskAura");
    let _ = fs::create_dir_all(&dir);
    dir.join("icon_cache_v2.json")
}

fn file_modified(path: &Path) -> u64 {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn load_disk_cache(path: &Path) -> HashMap<String, IconCacheEntry> {
    let raw = match fs::read_to_string(path) {
        Ok(s) => s,
        Err(_) => {
            let legacy = path.with_file_name("icon_cache_v1.json");
            return fs::read_to_string(legacy)
                .ok()
                .and_then(|s| serde_json::from_str::<HashMap<String, String>>(&s).ok())
                .map(|m| {
                    m.into_iter()
                        .map(|(k, v)| (k, IconCacheEntry { data: v, touched: 0, modified: 0 }))
                        .collect()
                })
                .unwrap_or_default();
        }
    };

    let entries: HashMap<String, IconCacheEntry> =
        serde_json::from_str(&raw).unwrap_or_default();
    let now = std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    entries
        .into_iter()
        .filter(|(k, v)| {
            if now.saturating_sub(v.touched) > CACHE_TTL_SECS {
                return false;
            }
            let m = file_modified(Path::new(k));
            m == 0 || v.modified == 0 || m == v.modified
        })
        .collect()
}

pub fn save_disk_cache_async(path: PathBuf, map: HashMap<String, IconCacheEntry>) {
    thread::spawn(move || {
        let mut entries: Vec<(&String, &IconCacheEntry)> = map.iter().collect();
        entries.sort_by(|a, b| b.1.touched.cmp(&a.1.touched));

        let mut kept: Vec<(&String, &IconCacheEntry)> = Vec::new();
        let mut bytes = 0usize;
        for (k, v) in entries {
            let size = k.len() + v.data.len() + 32;
            if kept.len() >= MAX_CACHE_ENTRIES || bytes + size > MAX_CACHE_BYTES {
                break;
            }
            kept.push((k, v));
            bytes += size;
        }

        let trimmed: HashMap<String, IconCacheEntry> = kept
            .into_iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        if let Ok(json) = serde_json::to_string(&trimmed) {
            let tmp = path.with_extension("tmp");
            if fs::write(&tmp, &json).is_ok() {
                let _ = fs::rename(&tmp, &path);
            } else {
                let _ = fs::write(&path, json);
            }
        }
    });
}

pub fn extract_native_icon(path: &Path) -> Option<String> {
    let path_str = path.to_string_lossy();
    let wide_path: Vec<u16> = path_str.encode_utf16().chain(std::iter::once(0)).collect();

    unsafe {
        let factory: IShellItemImageFactory =
            SHCreateItemFromParsingName(PCWSTR(wide_path.as_ptr()), None).ok()?;

        let size = SIZE { cx: 96, cy: 96 };
        let flags = if path.is_dir() {
            SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK
        } else {
            SIIGBF_BIGGERSIZEOK
        };

        let hbmp: HBITMAP = factory
            .GetImage(size, flags)
            .or_else(|_| factory.GetImage(size, SIIGBF_ICONONLY))
            .ok()?;

        if hbmp.0.is_null() {
            return None;
        }

        let mut bm = BITMAP::default();
        let obj_res = GetObjectW(
            HGDIOBJ(hbmp.0),
            size_of::<BITMAP>() as i32,
            Some(&mut bm as *mut _ as *mut c_void),
        );

        let width = bm.bmWidth;
        let height = bm.bmHeight;
        if obj_res == 0 || width <= 0 || height <= 0 {
            let _ = DeleteObject(HGDIOBJ(hbmp.0));
            return None;
        }

        let hdc = CreateCompatibleDC(HDC::default());
        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: 0,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut buf = vec![0u8; (width * height * 4) as usize];
        let lines = GetDIBits(
            hdc,
            hbmp,
            0,
            height as u32,
            Some(buf.as_mut_ptr() as *mut c_void),
            &mut bmi,
            DIB_RGB_COLORS,
        );

        let _ = DeleteDC(hdc);
        let _ = DeleteObject(HGDIOBJ(hbmp.0));

        if lines == 0 {
            return None;
        }

        let mut has_alpha = false;
        for chunk in buf.chunks_exact_mut(4) {
            chunk.swap(0, 2);
            if chunk[3] != 0 {
                has_alpha = true;
            }
        }
        if !has_alpha {
            for chunk in buf.chunks_exact_mut(4) {
                if chunk[0] > 10 || chunk[1] > 10 || chunk[2] > 10 {
                    chunk[3] = 255;
                }
            }
        }

        let mut png_bytes = Vec::with_capacity((width * height) as usize);
        {
            let mut encoder = png::Encoder::new(&mut png_bytes, width as u32, height as u32);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder.set_compression(png::Compression::Fast);
            let mut writer = encoder.write_header().ok()?;
            writer.write_image_data(&buf).ok()?;
        }

        Some(format!("data:image/png;base64,{}", STANDARD.encode(&png_bytes)))
    }
}
