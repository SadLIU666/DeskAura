use crate::models::{IconCacheEntry, WallpaperTint};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use std::collections::HashMap;
use std::ffi::c_void;
use std::fs;
use std::mem::size_of;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::UNIX_EPOCH;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, GetObjectW, BITMAP, BITMAPINFO,
    BITMAPINFOHEADER, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ,
};
use windows::Win32::UI::Shell::{
    IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_ICONONLY, SIIGBF_RESIZETOFIT,
};

const MAX_CACHE_ENTRIES: usize = 400;
const MAX_CACHE_BYTES: usize = 8 * 1024 * 1024;
const CACHE_TTL_SECS: u64 = 7 * 24 * 3600;
/// 单条图标缓存上限：老版本把照片原图（单张 11MB）也存进了缓存，读回来一样会卡死页面
const MAX_ENTRY_BYTES: usize = 512 * 1024;
/// 图标位图最大边长：超过说明 shell 没按请求尺寸缩放，给回的是整张原图
const MAX_ICON_DIM: i32 = 256;

pub fn get_cache_file_path() -> PathBuf {
    let base = dirs::cache_dir().unwrap_or_else(|| PathBuf::from("."));
    let dir = base.join("DeskAura");
    let _ = fs::create_dir_all(&dir);
    dir.join("icon_cache_v3.json")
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
                        .map(|(k, v)| {
                            (
                                k,
                                IconCacheEntry {
                                    data: v,
                                    touched: 0,
                                    modified: 0,
                                },
                            )
                        })
                        .collect()
                })
                .unwrap_or_default();
        }
    };

    let entries: HashMap<String, IconCacheEntry> = serde_json::from_str(&raw).unwrap_or_default();
    let now = std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    entries
        .into_iter()
        .filter(|(k, v)| {
            if v.data.len() > MAX_ENTRY_BYTES {
                return false;
            }
            if now.saturating_sub(v.touched) > CACHE_TTL_SECS {
                return false;
            }
            let m = file_modified(Path::new(k));
            m == 0 || v.modified == 0 || m == v.modified
        })
        .collect()
}

pub fn save_disk_cache_async(path: PathBuf, map: &HashMap<String, IconCacheEntry>) {
    // 先裁剪 + 序列化为字符串（无全量 clone），后台线程只负责落盘
    let mut entries: Vec<(&String, &IconCacheEntry)> = map.iter().collect();
    entries.sort_by_key(|(_, v)| std::cmp::Reverse(v.touched));

    let mut kept_len = 0usize;
    let mut kept_bytes = 0usize;
    let mut obj = serde_json::Map::new();
    for (k, v) in entries {
        let size = k.len() + v.data.len() + 32;
        if kept_len >= MAX_CACHE_ENTRIES || kept_bytes + size > MAX_CACHE_BYTES {
            break;
        }
        if let Ok(val) = serde_json::to_value(v) {
            obj.insert(k.clone(), val);
            kept_len += 1;
            kept_bytes += size;
        }
    }
    let json = match serde_json::to_string(&serde_json::Value::Object(obj)) {
        Ok(s) => s,
        Err(_) => return,
    };

    thread::spawn(move || {
        let tmp = path.with_extension("tmp");
        if fs::write(&tmp, &json).is_ok() {
            let _ = fs::rename(&tmp, &path);
        } else {
            let _ = fs::write(&path, json);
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
        // 只用 RESIZETOFIT（让 shell 把预览缩到请求尺寸）。
        // 旧版带 BIGGERSIZEOK：对照片类文件 shell 会直接返回整张原图（实测 2720×1530），
        // 编码成 PNG base64 后单张就 11MB，几十张堆进页面 = 150MB 的 JS 堆，
        // 之后每次 V8 完整 GC 都要卡 0.6 秒（表现就是拖动、展开都掉帧）。
        let flag_sets = [
            if path.is_dir() {
                SIIGBF_ICONONLY | SIIGBF_RESIZETOFIT
            } else {
                SIIGBF_RESIZETOFIT
            },
            // 第一档没按尺寸缩放时退到纯图标
            SIIGBF_ICONONLY | SIIGBF_RESIZETOFIT,
        ];

        let mut picked: Option<(HBITMAP, i32, i32)> = None;
        for flags in flag_sets {
            let Ok(hbmp) = factory.GetImage(size, flags) else {
                continue;
            };
            if hbmp.0.is_null() {
                continue;
            }
            let mut bm = BITMAP::default();
            let obj_res = GetObjectW(
                HGDIOBJ(hbmp.0),
                size_of::<BITMAP>() as i32,
                Some(&mut bm as *mut _ as *mut c_void),
            );
            if obj_res == 0 || bm.bmWidth <= 0 || bm.bmHeight <= 0 {
                let _ = DeleteObject(HGDIOBJ(hbmp.0));
                continue;
            }
            if bm.bmWidth > MAX_ICON_DIM || bm.bmHeight > MAX_ICON_DIM {
                // shell 忽略了缩放请求，把原图整张给了回来：丢掉，换纯图标再试
                let _ = DeleteObject(HGDIOBJ(hbmp.0));
                continue;
            }
            picked = Some((hbmp, bm.bmWidth, bm.bmHeight));
            break;
        }

        let (hbmp, width, height) = picked?;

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
        for chunk in buf.as_chunks_mut::<4>().0 {
            chunk.swap(0, 2);
            if chunk[3] != 0 {
                has_alpha = true;
            }
        }
        if !has_alpha {
            for chunk in buf.as_chunks_mut::<4>().0 {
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

        Some(format!(
            "data:image/png;base64,{}",
            STANDARD.encode(&png_bytes)
        ))
    }
}

/// 壁纸路径兜底：部分系统（Windows 聚焦 / 组策略 / Server 精简镜像）下
/// SPI_GETDESKWALLPAPER 返回空字符串，但注册表 TranscodedImageCache 里仍记录着
/// 当前合成壁纸的真实路径。该值前 24 字节是结构头，之后是 UTF-16LE 路径。
unsafe fn wallpaper_path_from_registry() -> Option<Vec<u16>> {
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_BINARY};

    let mut buf = vec![0u8; 4096];
    let mut size = buf.len() as u32;
    let status = RegGetValueW(
        HKEY_CURRENT_USER,
        w!(r"Control Panel\Desktop"),
        w!("TranscodedImageCache"),
        RRF_RT_REG_BINARY,
        None,
        Some(buf.as_mut_ptr() as *mut c_void),
        Some(&mut size),
    );
    if status != ERROR_SUCCESS || size <= 24 {
        return None;
    }
    let mut out: Vec<u16> = Vec::new();
    for pair in buf[24..size as usize].as_chunks::<2>().0 {
        let unit = u16::from_le_bytes([pair[0], pair[1]]);
        if unit == 0 {
            break;
        }
        out.push(unit);
    }
    // 至少要像个盘符路径（C:\...）
    if out.len() < 4 || out[1] != b':' as u16 {
        return None;
    }
    out.push(0);
    Some(out)
}

/// 从当前 Windows 桌面壁纸提取主色调 RGB 与平均亮度（通过 Shell 32x32 缩略图采样，零外部解码依赖）
pub fn extract_wallpaper_tint() -> Option<WallpaperTint> {
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
    use windows::Win32::UI::WindowsAndMessaging::{
        SystemParametersInfoW, SPI_GETDESKWALLPAPER, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    };

    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let mut path_buf = [0u16; 520];
        let spi_ok = SystemParametersInfoW(
            SPI_GETDESKWALLPAPER,
            path_buf.len() as u32,
            Some(path_buf.as_mut_ptr() as *mut c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_ok();
        let end = path_buf.iter().position(|&c| c == 0).unwrap_or(0);
        let registry_path = if spi_ok && end > 0 {
            None
        } else {
            wallpaper_path_from_registry()
        };
        let path_ptr = if spi_ok && end > 0 {
            path_buf.as_ptr()
        } else {
            {
                let v = registry_path.as_deref()?;
                v.as_ptr()
            }
        };
        let factory: IShellItemImageFactory =
            SHCreateItemFromParsingName(PCWSTR(path_ptr), None).ok()?;
        let hbmp: HBITMAP = factory
            .GetImage(SIZE { cx: 32, cy: 32 }, SIIGBF_RESIZETOFIT)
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
        // 取色只要 32×32 的缩略图；个别 provider 不按请求缩放时宁可放弃，
        // 也不为一张 4K 壁纸分配几十 MB 缓冲并逐像素遍历
        if width > 512 || height > 512 {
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

        let (mut sum_r, mut sum_g, mut sum_b, mut total_w) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
        let (mut lum_sum, mut px_count) = (0.0f64, 0usize);
        for chunk in buf.as_chunks::<4>().0 {
            let b = chunk[0] as f64;
            let g = chunk[1] as f64;
            let r = chunk[2] as f64;
            let max_c = r.max(g).max(b);
            let min_c = r.min(g).min(b);
            let sat = if max_c > 1.0 {
                (max_c - min_c) / max_c
            } else {
                0.0
            };
            let lum = (r * 0.299 + g * 0.587 + b * 0.114) / 255.0;
            lum_sum += lum;
            px_count += 1;
            let lum_weight = 1.0 - (lum - 0.52).abs() * 1.4;
            let w = (0.15 + sat * 2.2) * lum_weight.max(0.15);
            sum_r += r * w;
            sum_g += g * w;
            sum_b += b * w;
            total_w += w;
        }
        if total_w <= 0.0 || px_count == 0 {
            return None;
        }
        let r = (sum_r / total_w).clamp(30.0, 235.0) as u8;
        let g = (sum_g / total_w).clamp(30.0, 235.0) as u8;
        let b = (sum_b / total_w).clamp(30.0, 235.0) as u8;
        let luminance = (lum_sum / px_count as f64).clamp(0.0, 1.0) as f32;
        Some(WallpaperTint { r, g, b, luminance })
    }
}

#[cfg(test)]
mod wallpaper_tests {
    use super::extract_wallpaper_tint;

    /// 真实调用一次壁纸取色：图片壁纸应能取到主色与亮度；
    /// 纯色/远程会话取不到时不应 panic（前端会保留上次缓存）。
    #[test]
    fn wallpaper_tint_smoke() {
        if let Some(t) = extract_wallpaper_tint() {
            assert!(
                (0.0..=1.0).contains(&t.luminance),
                "亮度应在 0..=1 之间：{}",
                t.luminance
            );
        }
    }
}
