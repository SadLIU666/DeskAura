use crate::models::WallpaperTint;
use crate::util::b64url_encode;
use std::collections::hash_map::DefaultHasher;
use std::ffi::c_void;
use std::fs;
use std::hash::{Hash, Hasher};
use std::mem::size_of;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, GetObjectW, BITMAP, BITMAPINFO,
    BITMAPINFOHEADER, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ,
};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::Shell::{
    IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF, SIIGBF_ICONONLY,
    SIIGBF_RESIZETOFIT,
};

/// 图标位图最大边长：超过说明 shell 没按请求尺寸缩放，给回的是整张原图
const MAX_ICON_DIM: i32 = 256;
/// 磁盘图标缓存的清理阈值：超过 30 天或超过 2000 个文件就从最旧的开始删
const ICON_CACHE_MAX_AGE: Duration = Duration::from_secs(30 * 24 * 3600);
const ICON_CACHE_MAX_FILES: usize = 2000;
/// 抽取规则变了就 +1：磁盘缓存键和图标地址都带上它，
/// 旧图标（磁盘上的 PNG 与浏览器里的 HTTP 缓存）自动作废
const ICON_CACHE_VERSION: u32 = 2;

/// 图标 PNG 缓存目录（%LOCALAPPDATA%\DeskAura\icons）
pub fn icon_cache_dir() -> PathBuf {
    let base = dirs::cache_dir().unwrap_or_else(|| PathBuf::from("."));
    let dir = base.join("DeskAura").join("icons");
    let _ = fs::create_dir_all(&dir);
    dir
}

/// 图标地址：路径做 base64url 编码放进 URL，页面只拿这个短字符串。
/// Windows 上 wry 把自定义协议注册成 `http://<协议名>.*`（Tauri 自己的页面也是
/// `http://tauri.localhost/`），所以这里用 http://icon.localhost 而不是 icon://。
/// `m` 是扫描时的修改时间，文件变了地址就变；`g` 是缓存代，清理缓存后地址也变；
/// `v` 是抽取规则版本，规则一改旧图自动作废 —— 浏览器不会拿旧图顶替新图标
pub fn icon_url(path: &str, modified: u64, gen: u64) -> String {
    format!(
        "http://icon.localhost/{}.png?m={}&g={}&v={}",
        b64url_encode(path),
        modified,
        gen,
        ICON_CACHE_VERSION
    )
}

fn icon_key(path: &str, modified: u64) -> String {
    let mut h = DefaultHasher::new();
    ICON_CACHE_VERSION.hash(&mut h);
    path.hash(&mut h);
    modified.hash(&mut h);
    format!("{:016x}", h.finish())
}

fn file_modified(path: &Path) -> u64 {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// 给出图标 PNG：磁盘缓存命中直接读，没有就现场抽取并落盘。
/// 抽取走 shell 的 IShellItemImageFactory（慢且吃 COM），用全局锁串行化。
pub fn serve_icon_png(path: &Path, extract_lock: &Mutex<()>) -> Option<Vec<u8>> {
    // 以文件当前的修改时间算缓存键：URL 里的 m 只负责让浏览器换地址，
    // 真正的失效判断必须以磁盘上的文件为准
    let modified = file_modified(path);
    let key = icon_key(&path.to_string_lossy(), modified);
    let file = icon_cache_dir().join(format!("{key}.png"));
    if let Ok(bytes) = fs::read(&file) {
        return Some(bytes);
    }

    let png = {
        let _guard = extract_lock.lock().ok()?;
        // 拿锁后复查：并发的另一个请求可能刚抽完同一个图标
        if let Ok(bytes) = fs::read(&file) {
            return Some(bytes);
        }
        extract_icon_with_com(path)?
    };

    let tmp = file.with_extension("png.tmp");
    if fs::write(&tmp, &png).is_ok() {
        let _ = fs::rename(&tmp, &file);
    }
    Some(png)
}

/// 「清理图标缓存」：删掉全部缓存 PNG 和旧版的 base64 JSON 缓存
pub fn clear_icon_cache_dir() {
    let dir = icon_cache_dir();
    if let Ok(entries) = fs::read_dir(&dir) {
        for entry in entries.flatten() {
            if entry
                .path()
                .extension()
                .map(|x| x == "png")
                .unwrap_or(false)
            {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
    for legacy in [
        "icon_cache_v1.json",
        "icon_cache_v2.json",
        "icon_cache_v3.json",
    ] {
        let _ = fs::remove_file(dir.parent().unwrap_or(&dir).join(legacy));
    }
}

/// 启动时清一次：超龄 / 超量的 PNG 删掉，旧版遗留的 base64 JSON 缓存一并清掉
pub fn prune_icon_cache_dir() {
    for legacy in [
        "icon_cache_v1.json",
        "icon_cache_v2.json",
        "icon_cache_v3.json",
    ] {
        if let Some(parent) = icon_cache_dir().parent() {
            let _ = fs::remove_file(parent.join(legacy));
        }
    }

    let dir = icon_cache_dir();
    let Ok(entries) = fs::read_dir(&dir) else {
        return;
    };
    let mut files: Vec<(PathBuf, SystemTime)> = entries
        .flatten()
        .filter(|e| e.path().extension().map(|x| x == "png").unwrap_or(false))
        .filter_map(|e| {
            let meta = e.metadata().ok()?;
            Some((e.path(), meta.modified().ok()?))
        })
        .collect();
    // 从新到旧：超龄的删掉，剩下的超过数量上限也从最旧的开始删
    files.sort_by_key(|(_, t)| std::cmp::Reverse(*t));
    let now = SystemTime::now();
    let mut kept = 0usize;
    for (path, t) in files {
        let too_old = now
            .duration_since(t)
            .map(|age| age > ICON_CACHE_MAX_AGE)
            .unwrap_or(false);
        if too_old || kept >= ICON_CACHE_MAX_FILES {
            let _ = fs::remove_file(&path);
        } else {
            kept += 1;
        }
    }
}

/// 图片类文件才先要缩略图；其余文件一律先要纯图标。
/// RESIZETOFIT 不带 ICONONLY 时，shell 对 .url（Internet 快捷方式）这类文件会给
/// 「未知文件类型」的通用白纸，尺寸又不超过上限，于是直接被采用 —— 纯图标那一档永远轮不到，
/// 表现就是盒子里的 .url 全是白纸图标，而资源管理器里是正常图标
fn icon_flag_sets(path: &Path) -> [SIIGBF; 2] {
    if !path.is_dir() && is_thumbnail_worthy(path) {
        [SIIGBF_RESIZETOFIT, SIIGBF_ICONONLY | SIIGBF_RESIZETOFIT]
    } else {
        [SIIGBF_ICONONLY | SIIGBF_RESIZETOFIT, SIIGBF_RESIZETOFIT]
    }
}

fn is_thumbnail_worthy(path: &Path) -> bool {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    matches!(
        ext.as_str(),
        "jpg"
            | "jpeg"
            | "png"
            | "gif"
            | "bmp"
            | "webp"
            | "tif"
            | "tiff"
            | "heic"
            | "heif"
            | "avif"
            | "jfif"
    )
}

/// 抽取前必须初始化 COM：shell 的图标解析是 COM 调用。
/// 协议处理线程在阻塞线程池里，默认没有初始化 —— 少了这一步，
/// shell 对 .url 这类文件会直接给成「未知文件类型」的通用白纸（实测同一文件
/// 有 COM 是真实图标、没有则是白纸）。用完配对 CoUninitialize，不给池化线程留计数
pub(crate) fn extract_icon_with_com(path: &Path) -> Option<Vec<u8>> {
    unsafe {
        let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let png = extract_native_icon_png(path);
        if hr.is_ok() {
            CoUninitialize();
        }
        png
    }
}

/// 抽取文件 / 目录的原生图标，返回 PNG 字节（请求 96×96，超过 256px 视为 shell 没缩放）
pub fn extract_native_icon_png(path: &Path) -> Option<Vec<u8>> {
    extract_png_with(path, &icon_flag_sets(path))
}

fn extract_png_with(path: &Path, flag_sets: &[SIIGBF]) -> Option<Vec<u8>> {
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
        let mut picked: Option<(HBITMAP, i32, i32)> = None;
        for &flags in flag_sets {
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

        Some(png_bytes)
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

#[cfg(test)]
mod icon_flag_tests {
    use super::*;

    /// 造一个带 IconFile 的 .url（指向 notepad.exe），返回路径
    fn probe_url() -> Option<PathBuf> {
        let dir = std::env::temp_dir().join("deskaura_icon_flag_test");
        fs::create_dir_all(&dir).ok()?;
        let root = std::env::var("SystemRoot").ok()?;
        let icon = PathBuf::from(root).join(r"System32\notepad.exe");
        if !icon.exists() {
            return None;
        }
        let url = dir.join("probe.url");
        let body = format!(
            "[InternetShortcut]\r\nURL=https://example.com\r\nIconFile={}\r\nIconIndex=0\r\n",
            icon.display()
        );
        fs::write(&url, body).ok()?;
        Some(url)
    }

    /// 只有图片才先要缩略图；.url / .lnk / 目录都必须先要纯图标
    #[test]
    fn non_image_files_ask_for_icon_only_first() {
        let icon_only = SIIGBF_ICONONLY | SIIGBF_RESIZETOFIT;
        assert_eq!(icon_flag_sets(Path::new("a.url"))[0], icon_only);
        assert_eq!(icon_flag_sets(Path::new("a.lnk"))[0], icon_only);
        assert_eq!(icon_flag_sets(Path::new("a.txt"))[0], icon_only);
        assert_eq!(icon_flag_sets(&std::env::temp_dir())[0], icon_only);
        assert_eq!(icon_flag_sets(Path::new("a.png"))[0], SIIGBF_RESIZETOFIT);
    }

    /// 抽取必须在没有 COM 的新线程里也拿到正确图标：
    /// 协议处理线程（阻塞线程池）默认没有 COM，抽取函数得自己初始化，
    /// 否则 shell 会把 .url 这类文件解析成通用白纸
    /// （实测同一文件：有 COM 是真实图标，没有则是白纸）
    #[test]
    fn extraction_works_on_fresh_thread_without_caller_com() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        }
        let Some(url) = probe_url() else {
            return; // 没有 notepad 的环境直接跳过
        };
        let expected = extract_native_icon_png(&url);
        assert!(expected.is_some(), "基准抽取应当成功");

        let p2 = url.clone();
        let got = std::thread::spawn(move || extract_icon_with_com(&p2))
            .join()
            .ok()
            .flatten();
        assert_eq!(got, expected, "新线程里必须由抽取函数自己初始化 COM");
    }
}
