//! 系统集成：目录监听、快捷键刷新、更新 / 通知 / 卸载、剪贴板与原子状态文件。

use crate::clipboard_watch::{set_clipboard_watch_enabled, write_clipboard_unicode_text};
use crate::desktop::{persist_icons_hidden_flag, set_native_desktop_icons_visible};
use crate::icons::extract_wallpaper_tint;
use crate::models::{AppState, WallpaperTint};
use crate::organizer::{desktop_scan_paths, ensure_bundle_folder};
use notify::{RecursiveMode, Watcher};
use std::collections::HashSet;
use std::fs;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use tauri::State;

#[tauri::command]
pub fn watch_directories(extra_dirs: Vec<String>, state: State<AppState>) {
    // 传送门提前进搜索索引，第一次按键不用现场扫盘
    state.search_index.prefetch_portals(&extra_dirs);
    let mut desired: Vec<PathBuf> = desktop_scan_paths();
    for d in extra_dirs {
        let p = PathBuf::from(d);
        if p.exists() && !desired.contains(&p) {
            desired.push(p);
        }
    }

    if let (Ok(mut w_guard), Ok(mut p_guard)) = (state.watcher.lock(), state.watched_paths.lock()) {
        if let Some(ref mut watcher) = *w_guard {
            let old: HashSet<PathBuf> = p_guard.iter().cloned().collect();
            let new: HashSet<PathBuf> = desired.iter().cloned().collect();

            for p in old.difference(&new) {
                let _ = watcher.unwatch(p);
            }
            for p in new.difference(&old) {
                if watcher.watch(p, RecursiveMode::NonRecursive).is_ok() {
                    p_guard.push(p.clone());
                }
            }
            p_guard.retain(|p| new.contains(p));
        }
    }
}

/// 手动刷新桌面快捷方式图标（设置页「清理图标缓存」按钮调用）
/// 逐个重写 .lnk 的图标项，放到线程池，别让主线程在按钮点下去之后僵住。
#[tauri::command(async)]
pub fn refresh_shortcut_icons() -> usize {
    crate::shortcut::refresh_deskaura_shortcuts()
}

#[tauri::command]
pub async fn check_update(app: tauri::AppHandle) -> Result<crate::models::UpdateInfo, String> {
    use tauri_plugin_updater::UpdaterExt;
    let current = app.package_info().version.to_string();
    let updater = app.updater().map_err(|e| e.to_string())?;
    let found = updater.check().await.map_err(|e| e.to_string())?;
    match found {
        Some(u) => Ok(crate::models::UpdateInfo {
            available: true,
            current_version: current,
            new_version: Some(u.version.clone()),
            notes: u.body.clone(),
        }),
        None => Ok(crate::models::UpdateInfo {
            available: false,
            current_version: current,
            new_version: None,
            notes: None,
        }),
    }
}

#[tauri::command]
pub async fn install_update(app: tauri::AppHandle) -> Result<(), String> {
    use tauri_plugin_updater::UpdaterExt;
    let updater = app.updater().map_err(|e| e.to_string())?;
    if let Some(update) = updater.check().await.map_err(|e| e.to_string())? {
        update
            .download_and_install(|_downloaded, _total| {}, || {})
            .await
            .map_err(|e| e.to_string())?;
        app.restart();
    }
    Ok(())
}

#[tauri::command]
pub fn notify_todo(app: tauri::AppHandle, title: String, body: String) -> Result<(), String> {
    use tauri_plugin_notification::NotificationExt;
    app.notification()
        .builder()
        .title(title)
        .body(body)
        .show()
        .map_err(|e| e.to_string())
}

/// NSIS 安装版会把卸载器写到程序同目录的 uninstall.exe
fn find_uninstaller() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let p = exe.parent()?.join("uninstall.exe");
    p.is_file().then_some(p)
}

#[tauri::command(async)]
pub fn uninstall_available() -> bool {
    find_uninstaller().is_some()
}

#[tauri::command(async)]
pub fn uninstall_app(app: tauri::AppHandle) -> Result<(), String> {
    let Some(uninstaller) = find_uninstaller() else {
        // 便携版或 MSI 安装没有自带卸载器，退回系统「应用和功能」面板
        let _ = crate::file_actions::shell_exec("open", "ms-settings:appsfeatures", "");
        return Err("当前安装方式没有自带卸载程序，已打开系统「应用和功能」".into());
    };

    // 卸载前必须恢复原生桌面图标并落盘，否则卸载后桌面会剩一片空白
    persist_icons_hidden_flag(false);
    set_native_desktop_icons_visible(true);

    // 延迟 ~2s 再启动卸载器：先让本进程退出，否则 NSIS 会判定「应用正在运行」并中止。
    // 用 cmd + CREATE_NO_WINDOW 是为了不弹出黑色控制台窗口。
    let inner = format!(
        r#"ping 127.0.0.1 -n 3 >nul & start "" "{}" /P"#,
        uninstaller.display()
    );
    std::process::Command::new("cmd.exe")
        .arg("/C")
        // 必须用 raw_arg：cmd 不认 Rust 默认的 \" 转义，路径带空格时会被当成命令名
        .raw_arg(&inner)
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .spawn()
        .map_err(|e| format!("无法启动卸载程序：{e}"))?;

    // 主动退出，释放 exe 占用并撤掉桌面窗口
    app.exit(0);
    Ok(())
}

#[tauri::command(async)]
pub fn check_bundle_folder(base_dir: String) -> Option<String> {
    let root = if base_dir.trim().is_empty() {
        dirs::desktop_dir()?
    } else {
        PathBuf::from(base_dir)
    };
    let folder = ensure_bundle_folder(&root).ok()?;
    Some(folder.to_string_lossy().to_string())
}

#[tauri::command]
pub fn set_clipboard_watch(enable: bool) -> bool {
    set_clipboard_watch_enabled(enable);
    enable
}

#[tauri::command(async)]
pub fn write_clipboard_text(text: String) -> Result<(), String> {
    write_clipboard_unicode_text(&text)
}

/// 抽壁纸主色要走 Shell 缩略图 + GDI 取像素，属于 IO/CPU 活，不该占主线程。
#[tauri::command(async)]
pub fn get_wallpaper_tint() -> Option<WallpaperTint> {
    extract_wallpaper_tint()
}

/// 缩略图最长边：前端显示约 110px，256 在高分屏上依然清晰
pub(crate) const CLIP_THUMB_MAX: u32 = 256;

fn encode_rgba_png(rgba: &[u8], w: u32, h: u32) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_compression(png::Compression::Fast);
        let mut writer = enc.write_header().ok()?;
        writer.write_image_data(rgba).ok()?;
    }
    Some(out)
}

/// PNG → 统一 RGBA → 等比缩到 CLIP_THUMB_MAX 以内（面积平均，不是最近邻，缩略图不发虚）
pub(crate) fn make_clip_thumbnail(png_bytes: &[u8]) -> Option<Vec<u8>> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(png_bytes));
    decoder.set_transformations(png::Transformations::EXPAND);
    let mut reader = decoder.read_info().ok()?;
    let mut raw = vec![0u8; reader.output_buffer_size()];
    let frame = reader.next_frame(&mut raw).ok()?;
    let w = frame.width as usize;
    let h = frame.height as usize;
    if w == 0 || h == 0 || w > 16384 || h > 16384 {
        return None;
    }

    let mut pixels = vec![0u8; w * h * 4];
    match frame.color_type {
        png::ColorType::Rgba => pixels.copy_from_slice(&raw[..w * h * 4]),
        png::ColorType::Rgb => {
            for i in 0..w * h {
                pixels[i * 4] = raw[i * 3];
                pixels[i * 4 + 1] = raw[i * 3 + 1];
                pixels[i * 4 + 2] = raw[i * 3 + 2];
                pixels[i * 4 + 3] = 255;
            }
        }
        png::ColorType::Grayscale => {
            for i in 0..w * h {
                let v = raw[i];
                pixels[i * 4] = v;
                pixels[i * 4 + 1] = v;
                pixels[i * 4 + 2] = v;
                pixels[i * 4 + 3] = 255;
            }
        }
        png::ColorType::GrayscaleAlpha => {
            for i in 0..w * h {
                let v = raw[i * 2];
                pixels[i * 4] = v;
                pixels[i * 4 + 1] = v;
                pixels[i * 4 + 2] = v;
                pixels[i * 4 + 3] = raw[i * 2 + 1];
            }
        }
        _ => return None,
    }

    let longest = w.max(h);
    if longest <= CLIP_THUMB_MAX as usize {
        return encode_rgba_png(&pixels, w as u32, h as u32);
    }

    let scale = CLIP_THUMB_MAX as f64 / longest as f64;
    let tw = ((w as f64 * scale).round() as usize).max(1);
    let th = ((h as f64 * scale).round() as usize).max(1);
    let mut out = vec![0u8; tw * th * 4];
    for ty in 0..th {
        let y0 = ty * h / th;
        let y1 = (((ty + 1) * h) / th).max(y0 + 1).min(h);
        for tx in 0..tw {
            let x0 = tx * w / tw;
            let x1 = (((tx + 1) * w) / tw).max(x0 + 1).min(w);
            let (mut r, mut g, mut b, mut a, mut n) = (0u32, 0u32, 0u32, 0u32, 0u32);
            for y in y0..y1 {
                for x in x0..x1 {
                    let i = (y * w + x) * 4;
                    r += pixels[i] as u32;
                    g += pixels[i + 1] as u32;
                    b += pixels[i + 2] as u32;
                    a += pixels[i + 3] as u32;
                    n += 1;
                }
            }
            let o = (ty * tw + tx) * 4;
            out[o] = (r / n) as u8;
            out[o + 1] = (g / n) as u8;
            out[o + 2] = (b / n) as u8;
            out[o + 3] = (a / n) as u8;
        }
    }
    encode_rgba_png(&out, tw as u32, th as u32)
}

#[cfg(test)]
mod clip_thumb_tests {
    use super::{encode_rgba_png, make_clip_thumbnail, CLIP_THUMB_MAX};

    /// 大图必须被缩到 CLIP_THUMB_MAX 以内，且仍是可解码的 PNG
    #[test]
    fn big_image_is_downscaled() {
        let (w, h) = (2720usize, 1530usize);
        let rgba = vec![128u8; w * h * 4];
        let png = encode_rgba_png(&rgba, w as u32, h as u32).expect("编码应成功");
        let thumb = make_clip_thumbnail(&png).expect("缩略图应成功");
        let decoder = png::Decoder::new(std::io::Cursor::new(&thumb));
        let mut reader = decoder.read_info().expect("缩略图应是合法 PNG");
        let mut raw = vec![0u8; reader.output_buffer_size()];
        let frame = reader.next_frame(&mut raw).expect("应能解码");
        assert!(frame.width.max(frame.height) <= CLIP_THUMB_MAX);
        assert!(thumb.len() < png.len() / 10, "缩略图应远小于原图");
    }

    /// 小图不该被放大
    #[test]
    fn small_image_keeps_size() {
        let (w, h) = (96usize, 64usize);
        let rgba = vec![200u8; w * h * 4];
        let png = encode_rgba_png(&rgba, w as u32, h as u32).expect("编码应成功");
        let thumb = make_clip_thumbnail(&png).expect("缩略图应成功");
        let decoder = png::Decoder::new(std::io::Cursor::new(&thumb));
        let mut reader = decoder.read_info().expect("缩略图应是合法 PNG");
        let mut raw = vec![0u8; reader.output_buffer_size()];
        let frame = reader.next_frame(&mut raw).expect("应能解码");
        assert_eq!((frame.width, frame.height), (w as u32, h as u32));
    }

    /// 坏数据不能 panic
    #[test]
    fn malformed_returns_none() {
        assert!(make_clip_thumbnail(&[0u8; 32]).is_none());
    }
}

fn state_dir() -> PathBuf {
    let base = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
    let dir = base.join("DeskAura");
    let _ = fs::create_dir_all(&dir);
    dir
}

/// 布局与外观（盒子 / 手动归类 / 视口 / 液态选项）：小而常改
fn app_state_file_path() -> PathBuf {
    state_dir().join("state.json")
}

/// 功能格子数据（剪贴板历史 / 待办 / 随记）：体量最大、最少改动。
/// 拆出去之后拖个盒子不必把几 MB 的剪贴板历史重写一遍
fn widgets_state_file_path() -> PathBuf {
    state_dir().join("widgets.json")
}

/// 原子写入（.tmp 写入 -> 旧文件备份至 .bak -> 原子替换），防止掉电或异常退出写坏配置
fn atomic_write(path: &Path, json_str: &str) -> Result<(), String> {
    serde_json::from_str::<serde_json::Value>(json_str)
        .map_err(|e| format!("无效的状态 JSON: {e}"))?;
    let tmp = path.with_extension("json.tmp");
    let bak = path.with_extension("json.bak");
    fs::write(&tmp, json_str.as_bytes()).map_err(|e| e.to_string())?;
    if path.exists() {
        let _ = fs::copy(path, &bak);
    }
    if fs::rename(&tmp, path).is_err() {
        let _ = fs::remove_file(path);
        fs::rename(&tmp, path).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// 读一个状态文件；主文件缺失或损坏时自动回退至 .bak 备份
fn read_state_file(path: &Path) -> Option<serde_json::Value> {
    for cand in [path.to_path_buf(), path.with_extension("json.bak")] {
        if let Ok(raw) = fs::read_to_string(&cand) {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) {
                return Some(v);
            }
        }
    }
    None
}

#[tauri::command(async)]
pub fn save_app_state_atomic(json_str: String) -> Result<(), String> {
    atomic_write(&app_state_file_path(), &json_str)
}

#[tauri::command(async)]
pub fn save_widgets_state_atomic(json_str: String) -> Result<(), String> {
    atomic_write(&widgets_state_file_path(), &json_str)
}

/// 读布局 + 功能格子两份状态，合并成一个对象给前端做恢复。
/// 旧版只有一个 state.json（含全部字段）：第一次读取时把格子数据迁到 widgets.json，
/// 否则之后第一次保存布局（payload 里已经没有格子字段）会把旧数据冲掉
#[tauri::command(async)]
pub fn load_app_state_atomic() -> Option<String> {
    let mut state = read_state_file(&app_state_file_path())?;
    if let Some(widgets) = read_state_file(&widgets_state_file_path()) {
        if let (Some(obj), Some(w)) = (state.as_object_mut(), widgets.as_object()) {
            for (k, v) in w {
                obj.insert(k.clone(), v.clone());
            }
        }
    } else if let Some(obj) = state.as_object() {
        let legacy: serde_json::Map<String, serde_json::Value> =
            ["clipboardHistory", "todoList", "noteData"]
                .iter()
                .filter_map(|k| obj.get(*k).map(|v| (k.to_string(), v.clone())))
                .collect();
        if !legacy.is_empty() {
            if let Ok(json) = serde_json::to_string(&serde_json::Value::Object(legacy)) {
                let _ = atomic_write(&widgets_state_file_path(), &json);
            }
        }
    }
    serde_json::to_string(&state).ok()
}
