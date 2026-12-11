use crate::util::now_ms;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::thread;
use tauri::{AppHandle, Emitter};
use windows::core::w;
use windows::Win32::Foundation::{HANDLE, HGLOBAL, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::DataExchange::{
    AddClipboardFormatListener, CloseClipboard, EmptyClipboard, GetClipboardData,
    IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, RegisterClassW,
    TranslateMessage, CW_USEDEFAULT, MSG, SPI_SETDESKWALLPAPER, WINDOW_EX_STYLE, WINDOW_STYLE,
    WM_CLIPBOARDUPDATE, WM_SETTINGCHANGE, WNDCLASSW,
};

const CF_UNICODETEXT_U32: u32 = 13;
const CF_DIB_U32: u32 = 8;
/// 剪贴板文本历史最多保留的字符数，超出部分截断并在前端条目标记「已截断」
const CLIP_TEXT_MAX_CHARS: usize = 50_000;
/// 扫描剪贴板缓冲区寻找 NUL 的上限（UTF-16 码元），防止极端长文本拖慢监听线程
const CLIP_SCAN_MAX_UNITS: usize = 100_001;
/// 图片缓存目录最多保留的 PNG 张数，超出按修改时间从旧到新删除
const CLIP_IMAGE_KEEP: usize = 30;
static CLIPBOARD_ENABLED: AtomicBool = AtomicBool::new(false);
static APP_HANDLE_CELL: OnceLock<AppHandle> = OnceLock::new();

pub fn set_clipboard_watch_enabled(enabled: bool) {
    CLIPBOARD_ENABLED.store(enabled, Ordering::SeqCst);
}

fn is_confidential_clipboard() -> bool {
    unsafe {
        let fmt_exclude =
            RegisterClipboardFormatW(w!("ExcludeClipboardContentFromMonitorProcessing"));
        if fmt_exclude != 0 && IsClipboardFormatAvailable(fmt_exclude).is_ok() {
            return true;
        }
        let fmt_history = RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory"));
        if fmt_history != 0 && IsClipboardFormatAvailable(fmt_history).is_ok() {
            if let Ok(h) = GetClipboardData(fmt_history) {
                if !h.is_invalid() {
                    let ptr = GlobalLock(HGLOBAL(h.0)) as *const u32;
                    if !ptr.is_null() {
                        let val = *ptr;
                        let _ = GlobalUnlock(HGLOBAL(h.0));
                        if val == 0 {
                            return true;
                        }
                    }
                }
            }
        }
        false
    }
}

fn read_clipboard_unicode_text() -> Option<String> {
    unsafe {
        if IsClipboardFormatAvailable(CF_UNICODETEXT_U32).is_err() {
            return None;
        }
        if OpenClipboard(HWND::default()).is_err() {
            return None;
        }
        if is_confidential_clipboard() {
            let _ = CloseClipboard();
            return None;
        }
        let res = match GetClipboardData(CF_UNICODETEXT_U32) {
            Ok(h) if !h.is_invalid() => {
                let ptr = GlobalLock(HGLOBAL(h.0)) as *const u16;
                if ptr.is_null() {
                    None
                } else {
                    let mut len = 0usize;
                    while len < CLIP_SCAN_MAX_UNITS && *ptr.add(len) != 0 {
                        len += 1;
                    }
                    let slice = std::slice::from_raw_parts(ptr, len);
                    let s = String::from_utf16_lossy(slice);
                    let _ = GlobalUnlock(HGLOBAL(h.0));
                    Some(s)
                }
            }
            _ => None,
        };
        let _ = CloseClipboard();
        res
    }
}

/// 剪贴板图片缓存目录（config/DeskAura/clip_images），失败返回 None
fn clip_images_dir() -> Option<PathBuf> {
    let dir = dirs::config_dir()?.join("DeskAura").join("clip_images");
    fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

/// 只保留最近 CLIP_IMAGE_KEEP 张，防止截图缓存无限膨胀
fn cleanup_clip_images(dir: &PathBuf) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(PathBuf, std::time::SystemTime)> = entries
        .filter_map(|e| e.ok())
        .filter(|e| e.path().extension().map(|x| x == "png").unwrap_or(false))
        .filter_map(|e| {
            let meta = e.metadata().ok()?;
            Some((e.path(), meta.modified().ok()?))
        })
        .collect();
    files.sort_by_key(|a| std::cmp::Reverse(a.1));
    for (path, _) in files.iter().skip(CLIP_IMAGE_KEEP) {
        let _ = fs::remove_file(path);
    }

    // 缩略图跟着原图走：原图被删掉的缩略图一并清理，不留孤儿
    if let Some(thumbs) = thumbs_dir() {
        if let Ok(list) = fs::read_dir(&thumbs) {
            for entry in list.flatten() {
                let keep = entry
                    .path()
                    .file_name()
                    .map(|n| dir.join(n).exists())
                    .unwrap_or(false);
                if !keep {
                    let _ = fs::remove_file(entry.path());
                }
            }
        }
    }
}

/// 缩略图缓存目录（clip_images/thumbs）：一次生成、长期复用，
/// 之后读缩略图只是读一个几十 KB 的小文件，不必再解码 + 缩放整张截图
fn thumbs_dir() -> Option<PathBuf> {
    let dir = clip_images_dir()?.join("thumbs");
    fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

/// 文件名白名单：只放行我们自己写出的 clip_<时间戳>.png 形态，
/// 防止前端用 ../ 之类的名字去读目录外的文件
fn clip_image_name_ok(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && name.ends_with(".png")
        && !name.contains("..")
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.')
}

/// 给出剪贴板图片的缩略图 PNG（clipimg:// 协议用）：
/// 磁盘缓存命中直接返回，否则读原图缩到 256px、落盘后再返回
pub fn serve_clip_thumb(name: &str) -> Option<Vec<u8>> {
    if !clip_image_name_ok(name) {
        return None;
    }
    let dir = clip_images_dir()?;
    let thumb = thumbs_dir()?.join(name);
    if let Ok(bytes) = fs::read(&thumb) {
        return Some(bytes);
    }
    let bytes = fs::read(dir.join(name)).ok()?;
    let png = crate::commands::make_clip_thumbnail(&bytes)?;
    let tmp = thumb.with_extension("png.tmp");
    if fs::write(&tmp, &png).is_ok() {
        let _ = fs::rename(&tmp, &thumb);
    }
    Some(png)
}

/// 现存的原图文件名：前端启动时拿它剪掉历史里指向已清理原图的死记录
#[tauri::command(async)]
pub fn list_clip_image_names() -> Vec<String> {
    let Some(dir) = clip_images_dir() else {
        return Vec::new();
    };
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|e| e.file_name().to_str().map(|s| s.to_string()))
        .filter(|n| n.ends_with(".png"))
        .collect()
}

/// 把 RGBA 像素编码为 PNG
fn encode_png(rgba: &[u8], width: u32, height: u32) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    {
        // writer 结束前持有 out 的借用，放进独立作用域先释放再返回
        let mut enc = png::Encoder::new(&mut out, width, height);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_compression(png::Compression::Fast);
        let mut writer = enc.write_header().ok()?;
        writer.write_image_data(rgba).ok()?;
    }
    Some(out)
}

/// 读取剪贴板 CF_DIB 位图并转成 PNG 字节。仅支持最常见的
/// 24/32bpp BI_RGB 与 32bpp BI_BITFIELDS（截图工具产物），其他格式返回 None。
unsafe fn read_clipboard_dib_as_png() -> Option<Vec<u8>> {
    let h = GetClipboardData(CF_DIB_U32).ok()?;
    if h.is_invalid() {
        return None;
    }
    let size = GlobalSize(HGLOBAL(h.0));
    if size < 44 {
        return None;
    }
    let ptr = GlobalLock(HGLOBAL(h.0)) as *const u8;
    if ptr.is_null() {
        return None;
    }
    let result = dib_to_png(std::slice::from_raw_parts(ptr, size));
    let _ = GlobalUnlock(HGLOBAL(h.0));
    result
}

/// 解析内存中的 CF_DIB（BITMAPINFO 结构，不含文件头）并编码为 PNG。
/// 与剪贴板 API 解耦以便单元测试。仅支持 24/32bpp BI_RGB 与 32bpp BI_BITFIELDS。
fn dib_to_png(buf: &[u8]) -> Option<Vec<u8>> {
    let le_u32 = |o: usize| u32::from_le_bytes([buf[o], buf[o + 1], buf[o + 2], buf[o + 3]]);
    let le_i32 = |o: usize| i32::from_le_bytes([buf[o], buf[o + 1], buf[o + 2], buf[o + 3]]);
    let le_u16 = |o: usize| u16::from_le_bytes([buf[o], buf[o + 1]]);
    let bi_size = le_u32(0) as usize;
    if bi_size < 40 || bi_size >= buf.len() {
        return None;
    }
    let width = le_i32(4);
    let height_raw = le_i32(8);
    let bpp = le_u16(14) as usize;
    let compression = le_u32(16);
    if width <= 0 || height_raw == 0 {
        return None;
    }
    let top_down = height_raw < 0;
    let height = height_raw.unsigned_abs() as usize;
    let width = width as usize;
    // 防御异常/超大位图
    if width > 8192 || height > 8192 {
        return None;
    }
    match (bpp, compression) {
        (32, 0) | (32, 3) | (24, 0) => {}
        _ => return None,
    }
    // 像素起点：BITMAPINFOHEADER + 调色板 + BI_BITFIELDS 的 3 个掩码
    let mut pixel_off = bi_size;
    if compression == 3 && bi_size == 40 {
        pixel_off += 12;
    }
    if bpp <= 8 {
        let clr_used = le_u32(32) as usize;
        pixel_off += if clr_used > 0 {
            clr_used * 4
        } else {
            (1 << bpp) * 4
        };
    }
    let stride = (width * bpp).div_ceil(32) * 4;
    if pixel_off + stride * height > buf.len() {
        return None;
    }
    let mut rgba = vec![0u8; width * height * 4];
    for row in 0..height {
        let src_row = if top_down { row } else { height - 1 - row };
        let base = pixel_off + src_row * stride;
        for col in 0..width {
            let o = base + col * (bpp / 8);
            let dst = (row * width + col) * 4;
            if bpp == 32 {
                rgba[dst] = buf[o + 2];
                rgba[dst + 1] = buf[o + 1];
                rgba[dst + 2] = buf[o];
                // CF_DIB 的 alpha 常被写 0，视为不透明
                rgba[dst + 3] = if buf[o + 3] == 0 { 255 } else { buf[o + 3] };
            } else {
                rgba[dst] = buf[o + 2];
                rgba[dst + 1] = buf[o + 1];
                rgba[dst + 2] = buf[o];
                rgba[dst + 3] = 255;
            }
        }
    }
    encode_png(&rgba, width as u32, height as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 自底向上 32bpp DIB：像素行序、行内字节序（BGRA）、alpha=0 视为不透明
    #[test]
    fn dib_32bpp_bottom_up_converts_to_png() {
        let (w, h) = (2usize, 2usize);
        let stride = w * 4;
        let mut dib = Vec::new();
        dib.extend_from_slice(&40u32.to_le_bytes());
        dib.extend_from_slice(&(w as i32).to_le_bytes());
        dib.extend_from_slice(&(h as i32).to_le_bytes());
        dib.extend_from_slice(&1u16.to_le_bytes());
        dib.extend_from_slice(&32u16.to_le_bytes());
        dib.extend_from_slice(&0u32.to_le_bytes());
        dib.extend_from_slice(&((stride * h) as u32).to_le_bytes());
        dib.extend_from_slice(&[0u8; 16]);
        // 自底向上 DIB：内存中的第一行像素是图像的底行；R 通道分别取 10 / 20 用于验证行序
        for _ in 0..w {
            dib.extend_from_slice(&[0, 0, 10, 0]);
        }
        for _ in 0..w {
            dib.extend_from_slice(&[0, 0, 20, 0]);
        }
        let png = dib_to_png(&dib).expect("32bpp DIB 应能解析");
        let decoder = png::Decoder::new(std::io::Cursor::new(png));
        let mut reader = decoder.read_info().unwrap();
        let mut out = vec![0u8; reader.output_buffer_size()];
        let frame = reader.next_frame(&mut out).unwrap();
        assert_eq!(frame.width, w as u32);
        assert_eq!(frame.height, h as u32);
        // PNG 是顶行在前：内存里的第二条存储行（R=20）是图像顶行
        assert_eq!(out[0], 20);
        assert_eq!(out[3], 255, "alpha=0 应修正为不透明");
        assert_eq!(
            out[(w * h - 1) * 4],
            10,
            "内存里的第一条存储行（R=10）是图像底行"
        );
    }

    /// 负样本：压缩格式不支持 / 数据不完整时应返回 None 而不是 panic
    #[test]
    fn dib_malformed_returns_none() {
        assert!(dib_to_png(&[0u8; 43]).is_none(), "尺寸过小应返回 None");
        let mut dib = vec![0u8; 56];
        dib[0..4].copy_from_slice(&40u32.to_le_bytes());
        dib[16..20].copy_from_slice(&1u32.to_le_bytes()); // biCompression=1(RLE) 不支持
        assert!(dib_to_png(&dib).is_none());
    }
}

/// 捕获剪贴板图片：保存 PNG 到缓存目录，返回 (绝对路径, 字节数)
fn capture_clipboard_image() -> Option<(String, u64)> {
    unsafe {
        if IsClipboardFormatAvailable(CF_DIB_U32).is_err() {
            return None;
        }
        if OpenClipboard(HWND::default()).is_err() {
            return None;
        }
        let res = (|| {
            if is_confidential_clipboard() {
                return None;
            }
            let png = read_clipboard_dib_as_png()?;
            let dir = clip_images_dir()?;
            let path = dir.join(format!("clip_{}.png", now_ms()));
            fs::write(&path, &png).ok()?;
            cleanup_clip_images(&dir);
            Some((path.to_string_lossy().to_string(), png.len() as u64))
        })();
        let _ = CloseClipboard();
        res
    }
}

/// 把缓存目录里的 PNG 图片写回系统剪贴板（PNG → 32bpp CF_DIB）。
/// 路径校验：只允许读 clip_images 目录内的文件，防止被当任意文件读取。
/// 解码 PNG + 逐像素转 CF_DIB 很吃 CPU，必须离开主线程。
#[tauri::command(async)]
pub fn write_clipboard_image_file(path: String) -> Result<(), String> {
    let dir = clip_images_dir().ok_or("无法创建图片缓存目录")?;
    let canonical = PathBuf::from(&path)
        .canonicalize()
        .map_err(|_| "图片文件不存在或已被清理".to_string())?;
    let dir_canonical = dir.canonicalize().map_err(|e| e.to_string())?;
    if !canonical.starts_with(&dir_canonical) {
        return Err("路径不在剪贴板图片缓存目录内".into());
    }
    let bytes = fs::read(&canonical).map_err(|e| e.to_string())?;
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND);
    let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
    let mut raw = vec![0u8; reader.output_buffer_size()];
    let frame = reader.next_frame(&mut raw).map_err(|e| e.to_string())?;
    let width = frame.width as usize;
    let height = frame.height as usize;
    if width == 0 || height == 0 || width > 8192 || height > 8192 {
        return Err("图片尺寸异常".into());
    }
    // 统一转 RGBA
    let mut pixels = vec![0u8; width * height * 4];
    match frame.color_type {
        png::ColorType::Rgba => {
            pixels.copy_from_slice(&raw[..width * height * 4]);
        }
        png::ColorType::Rgb => {
            for i in 0..width * height {
                pixels[i * 4] = raw[i * 3];
                pixels[i * 4 + 1] = raw[i * 3 + 1];
                pixels[i * 4 + 2] = raw[i * 3 + 2];
                pixels[i * 4 + 3] = 255;
            }
        }
        png::ColorType::Grayscale => {
            for i in 0..width * height {
                let v = raw[i];
                pixels[i * 4] = v;
                pixels[i * 4 + 1] = v;
                pixels[i * 4 + 2] = v;
                pixels[i * 4 + 3] = 255;
            }
        }
        png::ColorType::GrayscaleAlpha => {
            for i in 0..width * height {
                let v = raw[i * 2];
                pixels[i * 4] = v;
                pixels[i * 4 + 1] = v;
                pixels[i * 4 + 2] = v;
                pixels[i * 4 + 3] = raw[i * 2 + 1];
            }
        }
        _ => return Err("暂不支持该图片格式".into()),
    }
    // 构造自底向上 32bpp 的 CF_DIB
    let stride = width * 4;
    let mut dib = Vec::with_capacity(40 + stride * height);
    dib.extend_from_slice(&40u32.to_le_bytes());
    dib.extend_from_slice(&(width as i32).to_le_bytes());
    dib.extend_from_slice(&(height as i32).to_le_bytes());
    dib.extend_from_slice(&1u16.to_le_bytes());
    dib.extend_from_slice(&32u16.to_le_bytes());
    dib.extend_from_slice(&0u32.to_le_bytes());
    dib.extend_from_slice(&((stride * height) as u32).to_le_bytes());
    dib.extend_from_slice(&0u32.to_le_bytes());
    dib.extend_from_slice(&0u32.to_le_bytes());
    dib.extend_from_slice(&0u32.to_le_bytes());
    dib.extend_from_slice(&0u32.to_le_bytes());
    for row in (0..height).rev() {
        for col in 0..width {
            let o = row * stride + col * 4;
            dib.push(pixels[o + 2]);
            dib.push(pixels[o + 1]);
            dib.push(pixels[o]);
            dib.push(pixels[o + 3]);
        }
    }
    unsafe {
        let hmem = GlobalAlloc(GMEM_MOVEABLE, dib.len()).map_err(|e| e.to_string())?;
        let dst = GlobalLock(hmem) as *mut u8;
        if dst.is_null() {
            return Err("内存锁定失败".into());
        }
        std::ptr::copy_nonoverlapping(dib.as_ptr(), dst, dib.len());
        let _ = GlobalUnlock(hmem);
        if OpenClipboard(HWND::default()).is_err() {
            return Err("无法打开系统剪贴板".into());
        }
        let _ = EmptyClipboard();
        if SetClipboardData(CF_DIB_U32, HANDLE(hmem.0)).is_err() {
            let _ = CloseClipboard();
            return Err("写入系统剪贴板失败".into());
        }
        let _ = CloseClipboard();
    }
    Ok(())
}

pub fn write_clipboard_unicode_text(text: &str) -> Result<(), String> {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let byte_len = wide.len() * 2;
    unsafe {
        let hmem = GlobalAlloc(GMEM_MOVEABLE, byte_len).map_err(|e| e.to_string())?;
        let dst = GlobalLock(hmem) as *mut u16;
        if dst.is_null() {
            return Err("内存锁定失败".into());
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), dst, wide.len());
        let _ = GlobalUnlock(hmem);

        if OpenClipboard(HWND::default()).is_err() {
            return Err("无法打开系统剪贴板".into());
        }
        let _ = EmptyClipboard();
        if SetClipboardData(CF_UNICODETEXT_U32, HANDLE(hmem.0)).is_err() {
            let _ = CloseClipboard();
            return Err("写入系统剪贴板失败".into());
        }
        let _ = CloseClipboard();
        Ok(())
    }
}

unsafe extern "system" fn clip_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_CLIPBOARDUPDATE {
        if CLIPBOARD_ENABLED.load(Ordering::SeqCst) {
            // 文本优先，没有文本再看图片（截图工具放到剪贴板的基本是纯图片）
            let mut emitted = false;
            if let Some(text) = read_clipboard_unicode_text() {
                let trimmed = text.trim();
                if !trimmed.is_empty() {
                    if let Some(app) = APP_HANDLE_CELL.get() {
                        let truncated = trimmed.chars().count() > CLIP_TEXT_MAX_CHARS;
                        let clipped: String = trimmed.chars().take(CLIP_TEXT_MAX_CHARS).collect();
                        let payload = serde_json::json!({
                            "kind": "text",
                            "text": clipped,
                            "truncated": truncated,
                        });
                        let _ = app.emit("clipboard-changed", payload.to_string());
                        emitted = true;
                    }
                }
            }
            if !emitted {
                if let Some((path, bytes)) = capture_clipboard_image() {
                    if let Some(app) = APP_HANDLE_CELL.get() {
                        let payload = serde_json::json!({
                            "kind": "image",
                            "path": path,
                            "bytes": bytes,
                        });
                        let _ = app.emit("clipboard-changed", payload.to_string());
                    }
                }
            }
        }
        return LRESULT(0);
    }
    if msg == WM_SETTINGCHANGE {
        let is_wallpaper = wparam.0 == SPI_SETDESKWALLPAPER.0 as usize
            || (lparam.0 != 0 && {
                let ptr = lparam.0 as *const u16;
                let mut len = 0usize;
                while len < 32 && *ptr.add(len) != 0 {
                    len += 1;
                }
                let s = String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len));
                s.eq_ignore_ascii_case("WallPaper")
            });
        if is_wallpaper {
            if let Some(app) = APP_HANDLE_CELL.get().cloned() {
                thread::spawn(move || {
                    thread::sleep(std::time::Duration::from_millis(180));
                    if let Some(tint) = crate::icons::extract_wallpaper_tint() {
                        let _ = app.emit("wallpaper-changed", tint);
                    }
                });
            }
        }
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

pub fn spawn_clipboard_listener(app: AppHandle) {
    let _ = APP_HANDLE_CELL.set(app);
    thread::spawn(move || unsafe {
        let class_name = w!("DeskAuraClipboardListenerClass");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(clip_wnd_proc),
            lpszClassName: class_name,
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);
        if let Ok(hwnd) = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class_name,
            w!("DeskAuraClip"),
            WINDOW_STYLE(0),
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            HWND::default(),
            None,
            None,
            None,
        ) {
            if !hwnd.0.is_null() {
                let _ = AddClipboardFormatListener(hwnd);
                let mut msg = MSG::default();
                while GetMessageW(&mut msg, HWND::default(), 0, 0).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }
    });
}
