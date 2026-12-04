#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use base64::{engine::general_purpose::STANDARD, Engine as _};
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::fs;
use std::mem::size_of;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Emitter, Manager, PhysicalPosition, PhysicalSize, RunEvent, State};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{BOOL, ERROR_ALREADY_EXISTS, GetLastError, HWND, LPARAM, POINT, SIZE};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, GetObjectW, BITMAP, BITMAPINFO,
    BITMAPINFOHEADER, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, MOD_ALT, MOD_NOREPEAT,
};
use windows::Win32::UI::Shell::{
    FileOpenDialog, IFileOpenDialog, IShellItemImageFactory, SHCreateItemFromParsingName,
    SHFileOperationW, ShellExecuteW, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_SILENT,
    FOS_PICKFOLDERS, FO_DELETE, SHFILEOPSTRUCTW, SIGDN_FILESYSPATH, SIIGBF_BIGGERSIZEOK,
    SIIGBF_ICONONLY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowExW, FindWindowW, GetCursorPos, GetSystemMetrics, GetWindowLongPtrW,
    PeekMessageW, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    GWLP_HWNDPARENT, GWL_EXSTYLE, HWND_BOTTOM, HWND_TOPMOST, MSG, PM_REMOVE, SM_CXVIRTUALSCREEN,
    SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SW_HIDE, SW_SHOW, SW_SHOWNORMAL, WM_HOTKEY, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};

#[derive(Serialize)]
struct DesktopItem {
    name: String,
    path: String,
    ext: String,
    is_dir: bool,
    modified: u64,
    icon_data: Option<String>,
}

#[derive(Deserialize, Clone, Debug)]
struct HitRect {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

struct AppState {
    rects: Arc<Mutex<Vec<HitRect>>>,
    is_interacting: Arc<AtomicBool>,
    is_peeking: Arc<AtomicBool>,
    icon_cache: Mutex<HashMap<String, String>>,
    cache_file: PathBuf,
    watcher: Mutex<Option<RecommendedWatcher>>,
    watched_paths: Mutex<Vec<PathBuf>>,
    desktop_icons_hidden: Arc<AtomicBool>,
}

fn get_cache_file_path() -> PathBuf {
    let base = dirs::cache_dir().unwrap_or_else(|| PathBuf::from("."));
    let dir = base.join("DeskAura");
    let _ = fs::create_dir_all(&dir);
    dir.join("icon_cache_v1.json")
}

fn load_disk_cache(path: &Path) -> HashMap<String, String> {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_disk_cache(path: &Path, map: &HashMap<String, String>) {
    if let Ok(json) = serde_json::to_string(map) {
        let _ = fs::write(path, json);
    }
}

unsafe extern "system" fn find_shelldll_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    if let Ok(view) = FindWindowExW(hwnd, HWND::default(), w!("SHELLDLL_DefView"), PCWSTR::null()) {
        if !view.0.is_null() {
            let target = lparam.0 as *mut HWND;
            *target = view;
            return BOOL(0);
        }
    }
    BOOL(1)
}

fn set_native_desktop_icons_visible(visible: bool) {
    unsafe {
        let mut def_view = HWND::default();
        if let Ok(progman) = FindWindowW(w!("Progman"), PCWSTR::null()) {
            if let Ok(view) =
                FindWindowExW(progman, HWND::default(), w!("SHELLDLL_DefView"), PCWSTR::null())
            {
                def_view = view;
            }
        }
        if def_view.0.is_null() {
            let _ = EnumWindows(
                Some(find_shelldll_proc),
                LPARAM(&mut def_view as *mut HWND as isize),
            );
        }
        if !def_view.0.is_null() {
            let _ = ShowWindow(def_view, SW_SHOW);
            if let Ok(lv) =
                FindWindowExW(def_view, HWND::default(), w!("SysListView32"), PCWSTR::null())
            {
                if !lv.0.is_null() {
                    let _ = ShowWindow(lv, if visible { SW_SHOW } else { SW_HIDE });
                    return;
                }
            }
            let _ = ShowWindow(def_view, if visible { SW_SHOW } else { SW_HIDE });
        }
    }
}

fn set_window_peek_mode(hwnd: HWND, peek: bool) {
    unsafe {
        if peek {
            let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex_style & !(WS_EX_NOACTIVATE.0 as isize));
            let _ = SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
            let _ = SetForegroundWindow(hwnd);
        } else {
            let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            SetWindowLongPtrW(
                hwnd,
                GWL_EXSTYLE,
                ex_style | (WS_EX_TOOLWINDOW.0 as isize) | (WS_EX_NOACTIVATE.0 as isize),
            );
            let _ = SetWindowPos(
                hwnd,
                HWND_BOTTOM,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }
}

fn extract_native_icon(path: &Path) -> Option<String> {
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

        let mut png_bytes = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut png_bytes, width as u32, height as u32);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().ok()?;
            writer.write_image_data(&buf).ok()?;
        }

        Some(format!("data:image/png;base64,{}", STANDARD.encode(&png_bytes)))
    }
}

fn configure_desktop_layer(hwnd: HWND) {
    unsafe {
        let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let new_style = ex_style | (WS_EX_TOOLWINDOW.0 as isize) | (WS_EX_NOACTIVATE.0 as isize);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, new_style);

        if let Ok(progman) = FindWindowW(w!("Progman"), PCWSTR::null()) {
            if !progman.0.is_null() {
                SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, progman.0 as isize);
            }
        }

        let _ = SetWindowPos(
            hwnd,
            HWND_BOTTOM,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

fn apply_virtual_screen_bounds(window: &tauri::WebviewWindow) {
    unsafe {
        let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN);
        if vw > 0 && vh > 0 {
            let scale = window.scale_factor().unwrap_or(1.0);
            let taskbar_reserve = (48.0 * scale) as i32;
            let _ = window.set_position(PhysicalPosition::new(vx, vy));
            let _ = window.set_size(PhysicalSize::new(
                vw as u32,
                (vh - taskbar_reserve).max(400) as u32,
            ));
        }
    }
}

#[tauri::command]
fn set_peek_mode(window: tauri::WebviewWindow, peek: bool, state: State<AppState>) {
    state.is_peeking.store(peek, Ordering::SeqCst);
    if let Ok(raw_hwnd) = window.hwnd() {
        set_window_peek_mode(HWND(raw_hwnd.0), peek);
    }
    if peek {
        let _ = window.set_focus();
    }
}

#[tauri::command]
fn toggle_native_desktop_icons(hide: bool, state: State<AppState>) -> bool {
    state.desktop_icons_hidden.store(hide, Ordering::SeqCst);
    set_native_desktop_icons_visible(!hide);
    hide
}

#[tauri::command]
fn get_autostart() -> bool {
    Command::new("reg")
        .args([
            "query",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
            "/v",
            "DeskAura",
        ])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

#[tauri::command]
fn set_autostart(enable: bool) -> Result<bool, String> {
    if enable {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let val = format!("\"{}\"", exe.to_string_lossy());
        Command::new("reg")
            .args([
                "add",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                "/v",
                "DeskAura",
                "/t",
                "REG_SZ",
                "/d",
                &val,
                "/f",
            ])
            .output()
            .map_err(|e| e.to_string())?;
        Ok(true)
    } else {
        let _ = Command::new("reg")
            .args([
                "delete",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                "/v",
                "DeskAura",
                "/f",
            ])
            .output();
        Ok(false)
    }
}

#[tauri::command]
fn watch_directories(extra_dirs: Vec<String>, state: State<AppState>) {
    let mut dirs_list: Vec<PathBuf> = Vec::new();
    if let Some(ud) = dirs::desktop_dir() {
        dirs_list.push(ud);
    }
    dirs_list.push(PathBuf::from(r"C:\Users\Public\Desktop"));
    for d in extra_dirs {
        let p = PathBuf::from(d);
        if p.exists() && !dirs_list.contains(&p) {
            dirs_list.push(p);
        }
    }

    if let (Ok(mut w_guard), Ok(mut p_guard)) = (state.watcher.lock(), state.watched_paths.lock()) {
        if let Some(ref mut watcher) = *w_guard {
            for old in p_guard.iter() {
                let _ = watcher.unwatch(old);
            }
            p_guard.clear();
            for d in dirs_list {
                if watcher.watch(&d, RecursiveMode::NonRecursive).is_ok() {
                    p_guard.push(d);
                }
            }
        }
    }
}

#[tauri::command]
fn set_interacting(active: bool, state: State<AppState>) {
    state.is_interacting.store(active, Ordering::SeqCst);
}

#[tauri::command]
fn update_hit_rects(rects: Vec<HitRect>, state: State<AppState>) {
    if let Ok(mut guard) = state.rects.lock() {
        *guard = rects;
    }
}

#[tauri::command]
fn focus_window(window: tauri::WebviewWindow) {
    let _ = window.set_focus();
}

#[tauri::command]
fn clear_icon_cache(state: State<AppState>) {
    if let Ok(mut cache) = state.icon_cache.lock() {
        cache.clear();
        let _ = fs::remove_file(&state.cache_file);
    }
}

fn desktop_scan_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Some(p) = dirs::desktop_dir() {
        paths.push(p);
    }
    let public = PathBuf::from(r"C:\Users\Public\Desktop");
    if !paths.contains(&public) {
        paths.push(public);
    }
    paths
}

fn is_bundle_folder_name(name: &str) -> bool {
    name.eq_ignore_ascii_case("新建文件")
        || (name.starts_with("新建文件 (") && name.ends_with(')'))
}

fn is_auto_organize_excluded(name: &str) -> bool {
    if name.starts_with('.') || name.eq_ignore_ascii_case("desktop.ini") {
        return true;
    }
    if is_bundle_folder_name(name) {
        return true;
    }
    let lower = name.to_lowercase();
    if lower.starts_with("deskaura_backup") || name.starts_with("~$") {
        return true;
    }
    [".tmp", ".temp", ".part", ".crdownload", ".download"]
        .iter()
        .any(|ext| lower.ends_with(ext))
}

fn ensure_bundle_folder(root: &Path) -> Result<PathBuf, String> {
    let mut folder = root.join("新建文件");
    if folder.exists() && !folder.is_dir() {
        let mut idx = 2;
        loop {
            let cand = root.join(format!("新建文件 ({})", idx));
            if !cand.exists() {
                folder = cand;
                break;
            }
            idx += 1;
        }
    }
    fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    Ok(folder)
}

fn move_new_item_into_bundle(src: &Path, root: &Path) -> Result<PathBuf, String> {
    let folder = ensure_bundle_folder(root)?;
    let file_name = src.file_name().ok_or("无效文件名")?;
    let mut dest = folder.join(file_name);
    let mut idx = 2;
    while dest.exists() {
        let p = Path::new(file_name);
        let stem = p.file_stem().unwrap_or_default().to_string_lossy();
        let renamed = match p.extension() {
            Some(ext) => format!("{} ({}).{}", stem, idx, ext.to_string_lossy()),
            None => format!("{} ({})", stem, idx),
        };
        dest = folder.join(renamed);
        idx += 1;
    }
    if fs::rename(src, &dest).is_ok() {
        return Ok(dest);
    }
    if src.is_dir() {
        return Err("文件夹移动失败".into());
    }
    fs::copy(src, &dest).map_err(|e| e.to_string())?;
    fs::remove_file(src).map_err(|e| e.to_string())?;
    Ok(dest)
}

#[tauri::command]
fn create_new_file_folder(base_dir: String, kind: String) -> Result<String, String> {
    let root = if base_dir.trim().is_empty() {
        dirs::desktop_dir().ok_or("无法获取桌面目录")?
    } else {
        PathBuf::from(base_dir)
    };
    let folder = ensure_bundle_folder(&root)?;
    let target = if kind == "file" {
        let mut f = folder.join("新建文本文档.txt");
        let mut i = 2;
        while f.exists() {
            f = folder.join(format!("新建文本文档 ({}).txt", i));
            i += 1;
        }
        fs::write(&f, "").map_err(|e| e.to_string())?;
        f
    } else {
        let mut sub = folder.join("新建文件夹");
        let mut i = 2;
        while sub.exists() {
            sub = folder.join(format!("新建文件夹 ({})", i));
            i += 1;
        }
        fs::create_dir_all(&sub).map_err(|e| e.to_string())?;
        sub
    };
    let _ = Command::new("explorer").arg(&folder).spawn();
    Ok(target.to_string_lossy().to_string())
}

#[tauri::command]
fn quit_app(app: tauri::AppHandle) {
    set_native_desktop_icons_visible(true);
    app.exit(0);
}

fn scan_directories(dirs_to_scan: Vec<PathBuf>, state: &State<AppState>) -> Vec<DesktopItem> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }

    let mut items = Vec::new();
    let mut cache_dirty = false;
    let mut cache_guard = state.icon_cache.lock().ok();

    for dir in dirs_to_scan {
        if let Ok(entries) = fs::read_dir(dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                let name = entry.file_name().to_string_lossy().to_string();

                if name.eq_ignore_ascii_case("desktop.ini") || name.starts_with('.') {
                    continue;
                }

                let is_dir = path.is_dir();
                let ext = path
                    .extension()
                    .map(|e| e.to_string_lossy().to_lowercase())
                    .unwrap_or_default();

                let modified = entry
                    .metadata()
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_secs())
                    .unwrap_or(0);

                let display_name = if ext == "lnk" {
                    name.trim_end_matches(".lnk")
                        .trim_end_matches(".LNK")
                        .to_string()
                } else {
                    name
                };

                let path_str = path.to_string_lossy().to_string();
                let icon_data = if let Some(ref mut cache) = cache_guard {
                    if let Some(cached) = cache.get(&path_str) {
                        Some(cached.clone())
                    } else if let Some(extracted) = extract_native_icon(&path) {
                        cache.insert(path_str.clone(), extracted.clone());
                        cache_dirty = true;
                        Some(extracted)
                    } else {
                        None
                    }
                } else {
                    extract_native_icon(&path)
                };

                items.push(DesktopItem {
                    name: display_name,
                    path: path_str,
                    ext,
                    is_dir,
                    modified,
                    icon_data,
                });
            }
        }
    }

    if cache_dirty {
        if let Some(ref cache) = cache_guard {
            save_disk_cache(&state.cache_file, cache);
        }
    }

    items
}

#[tauri::command]
fn get_desktop_items(state: State<AppState>) -> Vec<DesktopItem> {
    let mut paths_to_scan: Vec<PathBuf> = Vec::new();
    if let Some(user_desktop) = dirs::desktop_dir() {
        paths_to_scan.push(user_desktop);
    }
    paths_to_scan.push(PathBuf::from(r"C:\Users\Public\Desktop"));
    scan_directories(paths_to_scan, &state)
}

#[tauri::command]
fn get_folder_items(folder_path: String, state: State<AppState>) -> Vec<DesktopItem> {
    scan_directories(vec![PathBuf::from(folder_path)], &state)
}

#[tauri::command]
fn move_item_to_folder(src_path: String, target_dir: String) -> Result<String, String> {
    let src = Path::new(&src_path);
    let target = Path::new(&target_dir);
    if !target.is_dir() {
        return Err("目标路径不是有效文件夹".into());
    }
    if src == target || target.starts_with(src) {
        return Err("不能将文件夹移入自身内部".into());
    }
    let file_name = src.file_name().ok_or("无效文件路径")?;
    let dest = target.join(file_name);
    if src == dest {
        return Ok(dest.to_string_lossy().to_string());
    }
    if dest.exists() {
        return Err("目标文件夹已存在同名文件".into());
    }
    if fs::rename(src, &dest).is_err() {
        if src.is_dir() {
            return Err("不支持跨磁盘移动非空文件夹".into());
        }
        fs::copy(src, &dest).map_err(|e| e.to_string())?;
        fs::remove_file(src).map_err(|e| e.to_string())?;
    }
    Ok(dest.to_string_lossy().to_string())
}

#[tauri::command]
fn rename_item(src_path: String, new_name: String) -> Result<String, String> {
    let src = Path::new(&src_path);
    let parent = src.parent().ok_or("无法获取父目录")?;
    let trimmed = new_name.trim();
    if trimmed.is_empty() {
        return Err("名称不能为空".into());
    }
    let mut final_name = trimmed.to_string();
    if let Some(ext) = src.extension().and_then(|e| e.to_str()) {
        if ext.eq_ignore_ascii_case("lnk") && !final_name.to_lowercase().ends_with(".lnk") {
            final_name.push_str(".lnk");
        }
    }
    let dest = parent.join(&final_name);
    if dest.exists() {
        return Err("同名文件或文件夹已存在".into());
    }
    fs::rename(src, &dest).map_err(|e| e.to_string())?;
    Ok(dest.to_string_lossy().to_string())
}

#[tauri::command]
fn trash_item(path: String) -> Result<(), String> {
    let mut wide: Vec<u16> = path.encode_utf16().collect();
    wide.push(0);
    wide.push(0);
    unsafe {
        let mut op = SHFILEOPSTRUCTW {
            hwnd: HWND::default(),
            wFunc: FO_DELETE,
            pFrom: PCWSTR(wide.as_ptr()),
            pTo: PCWSTR::null(),
            fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT).0 as u16,
            fAnyOperationsAborted: BOOL(0),
            hNameMappings: std::ptr::null_mut(),
            lpszProgressTitle: PCWSTR::null(),
        };
        let res = SHFileOperationW(&mut op);
        if res != 0 {
            return Err(format!("移入回收站失败 (错误码 {})", res));
        }
    }
    Ok(())
}

fn shell_execute(path: &str, verb: &str) -> Result<(), String> {
    let wide_path: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    let wide_verb: Vec<u16> = verb.encode_utf16().chain(std::iter::once(0)).collect();
    let result = unsafe {
        ShellExecuteW(
            HWND::default(),
            PCWSTR(wide_verb.as_ptr()),
            PCWSTR(wide_path.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if (result.0 as isize) <= 32 {
        return Err(format!("无法打开「{}」", path));
    }
    Ok(())
}

#[tauri::command]
fn open_as_admin(path: String) -> Result<(), String> {
    shell_execute(&path, "runas")
}

#[tauri::command]
fn export_config_json(json_str: String) -> Result<String, String> {
    let desktop = dirs::desktop_dir().unwrap_or_else(|| PathBuf::from("."));
    let file_path = desktop.join("DeskAura_Backup.json");
    fs::write(&file_path, json_str).map_err(|e| e.to_string())?;
    let p_str = file_path.to_string_lossy().to_string();
    let _ = Command::new("explorer").args(["/select,", &p_str]).spawn();
    Ok(p_str)
}

#[tauri::command]
fn import_config_json() -> Option<String> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL).ok()?;
        dialog.Show(None).ok()?;
        let item = dialog.GetResult().ok()?;
        let pwstr = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path_str = pwstr.to_string().ok()?;
        CoTaskMemFree(Some(pwstr.0 as *const c_void));
        fs::read_to_string(path_str).ok()
    }
}

#[tauri::command]
fn pick_folder() -> Option<String> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL).ok()?;
        let opts = dialog.GetOptions().ok()?;
        dialog.SetOptions(opts | FOS_PICKFOLDERS).ok()?;
        dialog.Show(None).ok()?;
        let item = dialog.GetResult().ok()?;
        let pwstr = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path_str = pwstr.to_string().ok();
        CoTaskMemFree(Some(pwstr.0 as *const c_void));
        path_str
    }
}

#[tauri::command]
fn open_item(path: String) -> Result<(), String> {
    shell_execute(&path, "open")
}

#[tauri::command]
fn reveal_in_explorer(path: String) -> Result<(), String> {
    Command::new("explorer")
        .args(["/select,", &path])
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(())
}

fn main() {
    unsafe {
        let _ = CreateMutexW(None, true, w!("Local\\DeskAura_SingleInstance_Mutex"));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return;
        }
    }

    let hit_rects = Arc::new(Mutex::new(Vec::<HitRect>::new()));
    let hit_rects_for_thread = Arc::clone(&hit_rects);
    let is_interacting = Arc::new(AtomicBool::new(false));
    let interacting_for_thread = Arc::clone(&is_interacting);
    let is_peeking = Arc::new(AtomicBool::new(false));
    let peeking_for_thread = Arc::clone(&is_peeking);

    let cache_file = get_cache_file_path();
    let initial_cache = load_disk_cache(&cache_file);
    let hidden_for_auto = Arc::new(AtomicBool::new(false));

    let app = tauri::Builder::default()
        .manage(AppState {
            rects: hit_rects,
            is_interacting,
            is_peeking,
            icon_cache: Mutex::new(initial_cache),
            cache_file,
            watcher: Mutex::new(None),
            watched_paths: Mutex::new(Vec::new()),
            desktop_icons_hidden: Arc::clone(&hidden_for_auto),
        })
        .setup(move |app| {
            let window = app.get_webview_window("main").unwrap();
            apply_virtual_screen_bounds(&window);

            if let Ok(raw_hwnd) = window.hwnd() {
                configure_desktop_layer(HWND(raw_hwnd.0));
            }

            let app_handle_fs = app.handle().clone();
            let last_emit = Arc::new(Mutex::new(Instant::now() - Duration::from_secs(5)));
            if let Ok(watcher) = RecommendedWatcher::new(
                move |res: notify::Result<notify::Event>| {
                    if res.is_ok() {
                        if let Ok(mut guard) = last_emit.lock() {
                            if guard.elapsed() > Duration::from_millis(450) {
                                *guard = Instant::now();
                                let _ = app_handle_fs.emit("fs-changed", ());
                            }
                        }
                    }
                },
                notify::Config::default(),
            ) {
                let state = app.state::<AppState>();
                if let Ok(mut w_guard) = state.watcher.lock() {
                    *w_guard = Some(watcher);
                };
            }

            let app_handle_auto = app.handle().clone();
            let hidden_auto = Arc::clone(&hidden_for_auto);
            thread::spawn(move || {
                let mut was_hidden = false;
                let mut known: HashSet<PathBuf> = HashSet::new();
                let mut pending: HashMap<PathBuf, (u64, u8)> = HashMap::new();

                loop {
                    thread::sleep(Duration::from_millis(700));

                    if !hidden_auto.load(Ordering::SeqCst) {
                        if was_hidden {
                            known.clear();
                            pending.clear();
                            was_hidden = false;
                        }
                        continue;
                    }

                    let mut current: HashSet<PathBuf> = HashSet::new();
                    for dir in desktop_scan_paths() {
                        if let Ok(entries) = fs::read_dir(dir) {
                            for entry in entries.flatten() {
                                current.insert(entry.path());
                            }
                        }
                    }

                    if !was_hidden {
                        known = current;
                        pending.clear();
                        was_hidden = true;
                        continue;
                    }

                    let newcomers: Vec<PathBuf> = current.difference(&known).cloned().collect();
                    known = current.clone();
                    pending.retain(|p, _| current.contains(p));

                    let mut ready = Vec::new();
                    for path in newcomers {
                        let Some(name_os) = path.file_name() else { continue };
                        if is_auto_organize_excluded(&name_os.to_string_lossy()) {
                            continue;
                        }
                        let size = fs::metadata(&path)
                            .map(|m| if m.is_dir() { 0 } else { m.len() })
                            .unwrap_or(0);
                        let entry = pending.entry(path.clone()).or_insert((size, 0));
                        if entry.0 == size {
                            entry.1 += 1;
                        } else {
                            entry.0 = size;
                            entry.1 = 0;
                        }
                        if entry.1 >= 2 {
                            ready.push(path);
                        }
                    }

                    for path in ready {
                        let Some(root) = path.parent().map(|p| p.to_path_buf()) else { continue };
                        match move_new_item_into_bundle(&path, &root) {
                            Ok(dest) => {
                                pending.remove(&path);
                                known.insert(dest.clone());
                                let label = dest
                                    .file_name()
                                    .unwrap_or_default()
                                    .to_string_lossy()
                                    .to_string();
                                let _ = app_handle_auto.emit("auto-organized", label);
                            }
                            Err(_) => {
                                known.remove(&path);
                                if let Some(entry) = pending.get_mut(&path) {
                                    entry.1 = 1;
                                }
                            }
                        }
                    }
                }
            });

            let app_handle_hk = app.handle().clone();
            let win_hk = window.clone();
            let peek_hk = Arc::clone(&peeking_for_thread);
            thread::spawn(move || unsafe {
                let _ = RegisterHotKey(HWND::default(), 1, MOD_ALT | MOD_NOREPEAT, 0x20);
                let _ = RegisterHotKey(HWND::default(), 2, MOD_ALT | MOD_NOREPEAT, 0x46);
                let _ = RegisterHotKey(HWND::default(), 3, MOD_ALT | MOD_NOREPEAT, 0x48);

                let mut msg = MSG::default();
                loop {
                    while PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_REMOVE).as_bool() {
                        if msg.message == WM_HOTKEY {
                            match msg.wParam.0 {
                                1 => {
                                    let next = !peek_hk.load(Ordering::SeqCst);
                                    peek_hk.store(next, Ordering::SeqCst);
                                    if let Ok(raw) = win_hk.hwnd() {
                                        set_window_peek_mode(HWND(raw.0), next);
                                    }
                                    let _ = app_handle_hk.emit("peek-state", next);
                                }
                                2 => {
                                    peek_hk.store(true, Ordering::SeqCst);
                                    if let Ok(raw) = win_hk.hwnd() {
                                        set_window_peek_mode(HWND(raw.0), true);
                                    }
                                    let _ = app_handle_hk.emit("global-search", ());
                                }
                                3 => {
                                    let _ = app_handle_hk.emit("tray-action", "toggle_boxes");
                                }
                                _ => {}
                            }
                        }
                    }
                    thread::sleep(Duration::from_millis(20));
                }
            });

            let m_peek = MenuItem::with_id(app, "peek_mode", "⚡ 顶层呼出 / 退回桌面 (Alt+Space)", true, None::<&str>)?;
            let m_toggle = MenuItem::with_id(app, "toggle_boxes", "👁️ 显示 / 隐藏盒子 (Alt+H)", true, None::<&str>)?;
            let m_arrange = MenuItem::with_id(app, "arrange_boxes", "📐 一键整齐排列", true, None::<&str>)?;
            let m_desk_icons = MenuItem::with_id(app, "toggle_desk_icons", "🖥️ 隐藏 / 恢复原桌面图标", true, None::<&str>)?;
            let m_quit = MenuItem::with_id(app, "quit", "✕ 退出 DeskAura", true, None::<&str>)?;
            let tray_menu = Menu::with_items(app, &[&m_peek, &m_toggle, &m_arrange, &m_desk_icons, &m_quit])?;

            let _tray = TrayIconBuilder::new()
                .icon(app.default_window_icon().unwrap().clone())
                .tooltip("DeskAura 桌面整理 (Alt+Space 随时呼出)")
                .menu(&tray_menu)
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "peek_mode" => {
                        let state = app.state::<AppState>();
                        let next = !state.is_peeking.load(Ordering::SeqCst);
                        state.is_peeking.store(next, Ordering::SeqCst);
                        if let Some(win) = app.get_webview_window("main") {
                            if let Ok(raw) = win.hwnd() {
                                set_window_peek_mode(HWND(raw.0), next);
                            }
                        }
                        let _ = app.emit("peek-state", next);
                    }
                    "toggle_boxes" => {
                        let _ = app.emit("tray-action", "toggle_boxes");
                    }
                    "arrange_boxes" => {
                        let _ = app.emit("tray-action", "arrange_boxes");
                    }
                    "toggle_desk_icons" => {
                        let state = app.state::<AppState>();
                        let next = !state.desktop_icons_hidden.load(Ordering::SeqCst);
                        state.desktop_icons_hidden.store(next, Ordering::SeqCst);
                        set_native_desktop_icons_visible(!next);
                        let _ = app.emit("desktop-icons-state", next);
                    }
                    "quit" => {
                        set_native_desktop_icons_visible(true);
                        app.exit(0);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        let _ = tray.app_handle().emit("tray-action", "toggle_boxes");
                    }
                })
                .build(app)?;

            let win_clone = window.clone();
            thread::spawn(move || {
                let mut last_ignore = win_clone.set_ignore_cursor_events(true).is_ok();

                loop {
                    thread::sleep(Duration::from_millis(24));

                    if interacting_for_thread.load(Ordering::SeqCst) {
                        if last_ignore {
                            if win_clone.set_ignore_cursor_events(false).is_ok() {
                                last_ignore = false;
                            }
                        }
                        continue;
                    }

                    let mut pt = POINT::default();
                    if unsafe { GetCursorPos(&mut pt).is_err() } {
                        continue;
                    }

                    let scale = win_clone.scale_factor().unwrap_or(1.0);
                    let win_pos = win_clone
                        .outer_position()
                        .unwrap_or(PhysicalPosition::new(0, 0));
                    let rel_x = (pt.x - win_pos.x) as f64 / scale;
                    let rel_y = (pt.y - win_pos.y) as f64 / scale;

                    let is_over_ui = if let Ok(rects) = hit_rects_for_thread.lock() {
                        rects.iter().any(|r| {
                            rel_x >= r.x
                                && rel_x <= r.x + r.width
                                && rel_y >= r.y
                                && rel_y <= r.y + r.height
                        })
                    } else {
                        false
                    };

                    let should_ignore = !is_over_ui;
                    if should_ignore != last_ignore {
                        if win_clone.set_ignore_cursor_events(should_ignore).is_ok() {
                            last_ignore = should_ignore;
                        }
                    }
                }
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_desktop_items,
            get_folder_items,
            pick_folder,
            open_item,
            open_as_admin,
            rename_item,
            trash_item,
            reveal_in_explorer,
            move_item_to_folder,
            export_config_json,
            import_config_json,
            toggle_native_desktop_icons,
            set_peek_mode,
            get_autostart,
            set_autostart,
            watch_directories,
            update_hit_rects,
            set_interacting,
            focus_window,
            clear_icon_cache, create_new_file_folder,
            quit_app
        ])
        .build(tauri::generate_context!())
        .expect("error while building DeskAura");

    app.run(|_app_handle, event| {
        if let RunEvent::Exit = event {
            set_native_desktop_icons_visible(true);
        }
    });
}
