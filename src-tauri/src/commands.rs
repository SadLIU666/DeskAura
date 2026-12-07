use crate::clipboard_watch::{set_clipboard_watch_enabled, write_clipboard_unicode_text};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use crate::desktop::{native_desktop_icons_actually_visible, persist_icons_hidden_flag, set_native_desktop_icons_visible, set_window_peek_mode, show_native_desktop_context_menu};
use crate::icons::{extract_native_icon, extract_wallpaper_tint, save_disk_cache_async};
use crate::models::{AppState, DesktopItem, HitRect, IconCacheEntry, WallpaperTint};
use std::collections::HashSet;
use crate::organizer::{desktop_scan_paths, ensure_bundle_folder};
use notify::{RecursiveMode, Watcher};
use std::ffi::c_void;
use std::fs;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::Ordering;
use std::time::UNIX_EPOCH;
use tauri::{Manager, State};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{BOOL, ERROR_SUCCESS, HWND, POINT};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ,
};
use windows::Win32::UI::Shell::{
    FileOpenDialog, IFileOpenDialog, SHFileOperationW, FOF_ALLOWUNDO,
    FOF_NOCONFIRMATION, FOF_SILENT, FOS_PICKFOLDERS, FO_DELETE, SHFILEOPSTRUCTW,
    SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

fn file_modified(path: &Path) -> u64 {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[tauri::command]
pub fn set_peek_mode(window: tauri::WebviewWindow, peek: bool, state: State<AppState>) {
    state.is_peeking.store(peek, Ordering::SeqCst);
    if peek {
        if let Ok(mut guard) = state.rects.lock() {
            guard.clear();
        }
    }
    if let Ok(raw_hwnd) = window.hwnd() {
        set_window_peek_mode(HWND(raw_hwnd.0), peek);
    }
    if peek {
        let _ = window.set_focus();
    }
}

/// 弹窗（新建/修改/重命名/DIY 面板）打开期间把主窗口临时置顶。
/// 主窗口平时贴在桌面层（HWND_BOTTOM），弹窗画在它里面会被任何前台应用窗口盖住。
/// 复用 peek 的窗口样式切换，但不碰 peek 状态机（is_peeking 原子量与命中区），
/// 关闭弹窗时由前端传 enable=false 还原贴底。
#[tauri::command]
pub fn set_modal_foreground(window: tauri::WebviewWindow, enable: bool, state: State<AppState>) {
    state.modal_foreground.store(enable, Ordering::SeqCst);
    // 系统对话框开着时不能让位失效，否则对话框又被压回去
    let topmost = enable && !state.system_dialog_open.load(Ordering::SeqCst);
    if let Ok(raw_hwnd) = window.hwnd() {
        set_window_peek_mode(HWND(raw_hwnd.0), topmost);
    }
}

/// 顶层呼出（Peek）模式下窗口盖在桌面上、鼠标不穿透，空白处的右键必须
/// 由我们显式转交给 Explorer 的桌面视图，用户才能看到系统自带右键菜单。
/// 坐标直接用光标物理坐标，避免多显示器 / DPI 缩放换算出错。
#[tauri::command]
pub fn show_native_desktop_menu_at_cursor() -> bool {
    let mut pt = POINT::default();
    if unsafe { GetCursorPos(&mut pt) }.is_err() {
        return false;
    }
    show_native_desktop_context_menu(pt.x, pt.y)
}

/// 手动刷新桌面快捷方式图标（设置页「清理图标缓存」按钮调用）
#[tauri::command]
pub fn refresh_shortcut_icons() -> usize {
    crate::shortcut::refresh_deskaura_shortcuts()
}

#[tauri::command]
pub fn toggle_native_desktop_icons(hide: bool, state: State<AppState>) -> bool {
    state.desktop_icons_hidden.store(hide, Ordering::SeqCst);
    persist_icons_hidden_flag(hide);
    set_native_desktop_icons_visible(!hide);
    hide
}

#[tauri::command]
pub fn get_native_desktop_icons_hidden(state: State<AppState>) -> bool {
    if state.desktop_icons_hidden.load(Ordering::SeqCst) {
        !native_desktop_icons_actually_visible()
    } else {
        false
    }
}

/// 读取自启动项的值（REG_SZ）。不存在或读取失败返回 None
fn read_autostart_value() -> Option<String> {
    unsafe {
        let mut hkey = HKEY::default();
        let subkey = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
        if RegOpenKeyExW(HKEY_CURRENT_USER, subkey, 0, KEY_READ, &mut hkey) != ERROR_SUCCESS {
            return None;
        }
        let mut buf = [0u8; 4096];
        let mut size = buf.len() as u32;
        let res = RegQueryValueExW(
            hkey,
            w!("DeskAura"),
            None,
            None,
            Some(buf.as_mut_ptr()),
            Some(&mut size),
        );
        let _ = RegCloseKey(hkey);
        if res != ERROR_SUCCESS || size < 2 {
            return None;
        }
        let units: Vec<u16> = buf[..size as usize]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        Some(String::from_utf16_lossy(&units).trim_end_matches('\0').to_string())
    }
}

fn normalize_path_key(p: &str) -> String {
    p.replace('/', "\\").to_lowercase()
}

/// 自启动项是否指向一个「已过期的调试版」：值落在 target\debug 里，
/// 而当前运行的这个不是调试版。调试版是控制台子系统程序，开机就会带出一个
/// 黑色终端窗口；老版本曾经允许把它注册成自启动，这里负责纠正回来。
fn is_stale_debug_autostart(registered: Option<&str>, current_exe: &str) -> bool {
    let Some(reg) = registered else {
        return false;
    };
    let reg = normalize_path_key(reg);
    let cur = normalize_path_key(current_exe);
    if reg == cur || cur.contains(r"target\debug") {
        // 已经一致，或当前就是开发实例（开发实例不该动用户注册表）
        return false;
    }
    reg.contains(r"target\debug")
}

/// 启动时自愈：发现残留的调试版自启动项就改写为当前可执行文件
pub fn heal_stale_autostart() {
    let Ok(current) = std::env::current_exe() else {
        return;
    };
    let current = current.to_string_lossy().to_string();
    if is_stale_debug_autostart(read_autostart_value().as_deref(), &current) {
        let _ = set_autostart(true);
    }
}

#[cfg(test)]
mod autostart_tests {
    use super::is_stale_debug_autostart;

    const DEBUG: &str = r#"E:\AI\Gemini\DeskAura\src-tauri\target\debug\deskaura.exe"#;
    const RELEASE: &str = r#"C:\Users\Administrator\AppData\Local\DeskAura\deskaura.exe"#;

    #[test]
    fn detects_leftover_debug_autostart_when_running_release() {
        // 正是「开机弹黑窗口」那台机器的状态
        assert!(is_stale_debug_autostart(Some(DEBUG), RELEASE));
        // 注册表写法带正斜杠也要认出来
        assert!(is_stale_debug_autostart(
            Some(r#"E:/AI/Gemini/DeskAura/src-tauri/target/debug/deskaura.exe"#),
            RELEASE
        ));
    }

    #[test]
    fn leaves_everything_alone_when_not_stale() {
        assert!(!is_stale_debug_autostart(None, RELEASE));
        assert!(!is_stale_debug_autostart(Some(RELEASE), RELEASE));
        assert!(!is_stale_debug_autostart(Some(r#"D:\Tools\Other.exe"#), RELEASE));
    }

    #[test]
    fn never_rewrites_registry_from_a_debug_instance() {
        // 开发实例（cargo tauri dev）绝不能改用户注册表
        assert!(!is_stale_debug_autostart(Some(RELEASE), DEBUG));
        assert!(!is_stale_debug_autostart(Some(DEBUG), DEBUG));
    }
}

#[tauri::command]
pub fn get_autostart() -> bool {
    unsafe {
        let mut hkey = HKEY::default();
        let subkey = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
        if RegOpenKeyExW(HKEY_CURRENT_USER, subkey, 0, KEY_READ, &mut hkey) != ERROR_SUCCESS {
            return false;
        }
        let mut size = 0u32;
        let exists = RegQueryValueExW(
            hkey,
            w!("DeskAura"),
            None,
            None,
            None,
            Some(&mut size),
        ) == ERROR_SUCCESS
            && size > 0;
        let _ = RegCloseKey(hkey);
        exists
    }
}

#[tauri::command]
pub fn set_autostart(enable: bool) -> Result<bool, String> {
    unsafe {
        let subkey = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
        let mut hkey = HKEY::default();
        let status = RegCreateKeyExW(
            HKEY_CURRENT_USER,
            subkey,
            0,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut hkey,
            None,
        );
        if status != ERROR_SUCCESS {
            return Err(format!("打开注册表失败 (错误码 {})", status.0));
        }
        if enable {
            let exe = std::env::current_exe().map_err(|e| {
                let _ = RegCloseKey(hkey);
                e.to_string()
            })?;
            // 阻止调试版注册自启动：target\debug 会在 cargo clean 后失效
            let exe_lower = exe.to_string_lossy().to_lowercase();
            if exe_lower.contains(r"target\debug") || exe_lower.contains("target/debug") {
                let _ = RegCloseKey(hkey);
                return Err("当前为调试版 (target\\debug)，已阻止注册自启动，请使用正式安装版".into());
            }
            let val = format!("\"{}\"", exe.to_string_lossy());
            let wide: Vec<u16> = val.encode_utf16().chain(std::iter::once(0)).collect();
            let bytes = std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2);
            let set_res = RegSetValueExW(hkey, w!("DeskAura"), 0, REG_SZ, Some(bytes));
            let _ = RegCloseKey(hkey);
            if set_res != ERROR_SUCCESS {
                return Err(format!("写入自启动项失败 (错误码 {})", set_res.0));
            }
            Ok(true)
        } else {
            let _ = RegDeleteValueW(hkey, w!("DeskAura"));
            let _ = RegCloseKey(hkey);
            Ok(false)
        }
    }
}

#[tauri::command]
pub fn watch_directories(extra_dirs: Vec<String>, state: State<AppState>) {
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

#[tauri::command]
pub fn set_interacting(active: bool, state: State<AppState>) {
    state.is_interacting.store(active, Ordering::SeqCst);
}

#[tauri::command]
pub fn update_hit_rects(rects: Vec<HitRect>, state: State<AppState>) {
    if state.is_peeking.load(Ordering::SeqCst) {
        return;
    }
    if let Ok(mut guard) = state.rects.lock() {
        *guard = rects;
    }
    // 矩形变了，立刻按当前光标位置重算一次穿透，避免「鼠标没动导致第一击落空」
    crate::mouse_hook::force_recheck();
}

/// 前端打开 / 关闭右键菜单时同步给钩子层。
/// rect 是菜单在 CSS 坐标下的 [x, y, w, h]：钩子只对矩形之外的左键
/// 做「收菜单」，落在菜单内的点击必须原样放行，否则 WebView 的
/// mouseup / click 会因为菜单被提前隐藏而丢失。
#[tauri::command]
pub fn set_context_menu_open(open: bool, rect: Option<Vec<f64>>) {
    crate::mouse_hook::set_context_menu_open(open, rect);
}

#[tauri::command]
pub fn focus_window(window: tauri::WebviewWindow) {
    let _ = window.set_focus();
}

#[tauri::command]
pub fn clear_icon_cache(state: State<AppState>) {
    if let Ok(mut cache) = state.icon_cache.lock() {
        cache.clear();
        let _ = fs::remove_file(&state.cache_file);
    }
}

#[tauri::command]
pub fn create_new_file_folder(base_dir: String, kind: String) -> Result<String, String> {
    let root = if base_dir.trim().is_empty() {
        dirs::desktop_dir().ok_or("无法获取桌面目录")?
    } else {
        PathBuf::from(base_dir)
    };
    let folder = ensure_bundle_folder(&root)?;
    let target = if kind == "file" {
        let f = crate::util::unique_path(&folder, "新建文本文档.txt");
        fs::write(&f, "").map_err(|e| e.to_string())?;
        f
    } else {
        let sub = crate::util::unique_path(&folder, "新建文件夹");
        fs::create_dir_all(&sub).map_err(|e| e.to_string())?;
        sub
    };
    let _ = Command::new("explorer").arg(&folder).spawn();
    Ok(target.to_string_lossy().to_string())
}

/// 桌面空白右键「新建」：在桌面（或归类文件夹）里直接创建条目。
/// 不使用系统 shell 的新建流程 —— 原生桌面图标被隐藏时那条路会以 16389 失败。
#[tauri::command]
pub fn create_desktop_item(kind: String, in_bundle: bool) -> Result<String, String> {
    let desktop = dirs::desktop_dir().ok_or("无法获取桌面目录")?;
    let root = if in_bundle {
        ensure_bundle_folder(&desktop)?
    } else {
        desktop
    };

    let (base, ext) = match kind.as_str() {
        "folder" => ("新建文件夹", ""),
        "text" => ("新建文本文档", ".txt"),
        "md" => ("新建 Markdown 文档", ".md"),
        other => return Err(format!("未知的新建类型：{}", other)),
    };

    let target = crate::util::unique_path(&root, &format!("{}{}", base, ext));

    if ext.is_empty() {
        fs::create_dir_all(&target).map_err(|e| e.to_string())?;
    } else {
        fs::write(&target, "").map_err(|e| e.to_string())?;
    }
    Ok(target.to_string_lossy().to_string())
}

#[tauri::command]
pub fn quit_app(app: tauri::AppHandle) {
    persist_icons_hidden_flag(false);
    set_native_desktop_icons_visible(true);
    app.exit(0);
}

/// NSIS 安装版会把卸载器写到程序同目录的 uninstall.exe
fn find_uninstaller() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let p = exe.parent()?.join("uninstall.exe");
    p.is_file().then_some(p)
}

#[tauri::command]
pub fn uninstall_available() -> bool {
    find_uninstaller().is_some()
}

#[tauri::command]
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

#[tauri::command]
pub fn open_settings_window(app: tauri::AppHandle) {
    if let Some(win) = app.get_webview_window("settings") {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
    }
}

#[tauri::command]
pub fn set_auto_organize(enable: bool, state: State<AppState>) -> bool {
    state.auto_organize.store(enable, Ordering::SeqCst);
    enable
}

#[tauri::command]
pub fn get_auto_organize(state: State<AppState>) -> bool {
    state.auto_organize.load(Ordering::SeqCst)
}

#[tauri::command]
pub fn get_app_version(app: tauri::AppHandle) -> String {
    app.package_info().version.to_string()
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

fn scan_directories(dirs_to_scan: Vec<PathBuf>, state: &State<AppState>) -> Vec<DesktopItem> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }

    // Phase 1: 收集目录条目（不持锁）
    struct ScanEntry {
        path_str: String,
        display_name: String,
        ext: String,
        is_dir: bool,
        modified: u64,
    }
    let mut entries: Vec<ScanEntry> = Vec::new();
    for dir in dirs_to_scan {
        if let Ok(entries_iter) = fs::read_dir(dir) {
            for entry in entries_iter.flatten() {
                let path = entry.path();
                let name = entry.file_name().to_string_lossy().to_string();

                if name.eq_ignore_ascii_case("desktop.ini") || name.starts_with('.') {
                    continue;
                }

                // 与资源管理器默认视图一致：隐藏 / 系统属性的条目不显示。
                // 只看文件名会漏掉程序偷偷放在桌面的 .ico（带 Hidden+System），
                // 用户看到的就是一个资源管理器里根本不存在、也点不到的幽灵图标
                if entry.metadata().map(|md| crate::util::metadata_is_hidden(&md)).unwrap_or(false) {
                    continue;
                }

                let ext = path
                    .extension()
                    .map(|e| e.to_string_lossy().to_lowercase())
                    .unwrap_or_default();
                let display_name = if ext == "lnk" {
                    name.trim_end_matches(".lnk")
                        .trim_end_matches(".LNK")
                        .to_string()
                } else {
                    name
                };

                entries.push(ScanEntry {
                    path_str: path.to_string_lossy().to_string(),
                    display_name,
                    ext,
                    is_dir: path.is_dir(),
                    modified: file_modified(&path),
                });
            }
        }
    }

    // Phase 2: 短锁内完成缓存快照查询，避免图标提取期间长时间持锁
    let mut icons: Vec<Option<String>> = Vec::with_capacity(entries.len());
    let mut to_extract: Vec<usize> = Vec::new();
    if let Ok(mut cache) = state.icon_cache.lock() {
        for (i, e) in entries.iter().enumerate() {
            let mut hit = None;
            if e.modified > 0 {
                if let Some(cached) = cache.get(&e.path_str) {
                    if cached.modified == e.modified {
                        hit = Some(cached.data.clone());
                    } else {
                        cache.remove(&e.path_str);
                    }
                }
            }
            if hit.is_some() {
                icons.push(hit);
            } else {
                icons.push(None);
                to_extract.push(i);
            }
        }
    } else {
        icons.resize(entries.len(), None);
        to_extract.extend(0..entries.len());
    }

    // Phase 3: 锁外提取缺失图标（慢操作）
    let mut newly_extracted: Vec<(usize, String)> = Vec::new();
    for &i in &to_extract {
        let path = PathBuf::from(&entries[i].path_str);
        if let Some(data) = extract_native_icon(&path) {
            newly_extracted.push((i, data));
        }
    }

    // Phase 4: 短锁写回缓存 + 异步落盘
    if !newly_extracted.is_empty() {
        if let Ok(mut cache) = state.icon_cache.lock() {
            for (i, data) in &newly_extracted {
                icons[*i] = Some(data.clone());
                cache.insert(
                    entries[*i].path_str.clone(),
                    IconCacheEntry {
                        data: data.clone(),
                        touched: state.cache_seq.fetch_add(1, Ordering::Relaxed),
                        modified: entries[*i].modified,
                    },
                );
            }
            save_disk_cache_async(state.cache_file.clone(), &cache);
        }
    }

    entries
        .into_iter()
        .zip(icons)
        .map(|(e, icon_data)| {
            DesktopItem {
                name: e.display_name,
                path: e.path_str,
                ext: e.ext,
                is_dir: e.is_dir,
                modified: e.modified,
                icon_data,
            }
        })
        .collect()
}

fn scan_signature(items: &[DesktopItem]) -> String {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    let mut h = DefaultHasher::new();
    for it in items {
        it.path.hash(&mut h);
        it.modified.hash(&mut h);
        it.is_dir.hash(&mut h);
    }
    format!("{:x}", h.finish())
}

#[tauri::command]
pub fn get_desktop_items(known_signature: Option<String>, state: State<AppState>) -> crate::models::ScanResult {
    let mut items = scan_directories(desktop_scan_paths(), &state);
    // 固定顺序，避免 read_dir 顺序抖动导致签名/渲染抖动
    items.sort_by(|a, b| a.path.cmp(&b.path));
    let sig = scan_signature(&items);
    if known_signature.as_deref() == Some(sig.as_str()) {
        return crate::models::ScanResult { items: Vec::new(), signature: sig, unchanged: true };
    }
    crate::models::ScanResult { items, signature: sig, unchanged: false }
}

#[tauri::command]
pub fn get_folder_items(folder_path: String, state: State<AppState>) -> Vec<DesktopItem> {
    scan_directories(vec![PathBuf::from(folder_path)], &state)
}

#[tauri::command]
pub async fn move_item_to_folder(src_path: String, target_dir: String) -> Result<String, String> {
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
pub fn rename_item(src_path: String, new_name: String) -> Result<String, String> {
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

/// SHFileOperationW 的返回码翻译成可操作的建议（错误码原样附上，方便进一步排查）
fn file_op_error_text(code: i32) -> &'static str {
    match code {
        2 => "文件已不存在，可能被其它程序移动或删除",
        3 => "路径不存在",
        5 => "拒绝访问：公共桌面的快捷方式等系统位置需要管理员权限",
        32 => "文件正被其它程序占用",
        33 => "文件被锁定（正被其它程序独占）",
        80 => "目标已存在同名项",
        124 => "操作被取消（可能被安全软件或系统弹窗拦截）",
        1223 => "操作被取消（没有界面的取消，常见于安全软件拦截）",
        -2147418113 => "系统内部错误：该盘的回收站可能被禁用或已损坏",
        _ => "系统拒绝执行",
    }
}

#[tauri::command]
pub async fn trash_item(path: String) -> Result<(), String> {
    let norm = path.replace('/', "\\");
    let wide = crate::file_actions::double_null(std::slice::from_ref(&norm));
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
            return Err(format!(
                "{}（错误码 {} / 0x{:X}）",
                file_op_error_text(res),
                res,
                res
            ));
        }
        // 返回 0 但被中止也是「什么都没发生」：以前这里当成成功，
        // 用户看到「已移入回收站」而文件还在，就是现在反馈的现象之一
        if op.fAnyOperationsAborted.as_bool() {
            return Err("删除被中止：文件可能被占用，或被安全软件拦截".into());
        }
        if !norm.is_empty() && std::path::Path::new(&norm).exists() {
            return Err("系统报告删除成功，但文件仍然存在（可能被其它程序立即恢复或被拦截）".into());
        }
    }
    Ok(())
}

/// 明显不该被「彻底删除」的路径：盘根、Windows 目录、用户目录本身。
/// 前端有确认框，这里再兜一层，防止路径异常时一次删掉整棵目录树。
fn looks_too_dangerous(p: &Path) -> bool {
    let s = p.to_string_lossy().to_lowercase();
    let trimmed = s.trim_end_matches(['\\', '/']);
    // 盘根（C:\ 的父目录为空）或只有一级
    if p.parent().is_none() || trimmed.split(['\\', '/']).count() <= 1 {
        return true;
    }
    let critical: Vec<String> = ["WINDIR", "USERPROFILE", "SYSTEMROOT"]
        .iter()
        .filter_map(|k| std::env::var(k).ok())
        .map(|v| v.to_lowercase().trim_end_matches(['\\', '/']).to_string())
        .collect();
    critical.iter().any(|c| !c.is_empty() && c == trimmed)
}

/// 彻底删除（不进回收站）。目录会递归删除，因此只允许出现在显式确认之后。
#[tauri::command]
pub async fn delete_item_permanent(path: String) -> Result<(), String> {
    let p = PathBuf::from(path.replace('/', "\\"));
    if looks_too_dangerous(&p) {
        return Err("为防误删，盘根目录、Windows 目录与用户目录本身不允许彻底删除".into());
    }
    if !p.exists() {
        return Err("文件已不存在，可能被其它程序移动或删除".into());
    }
    let is_dir = p.is_dir();
    let res = if is_dir { fs::remove_dir_all(&p) } else { fs::remove_file(&p) };
    res.map_err(|e| match e.kind() {
        std::io::ErrorKind::PermissionDenied => {
            format!("拒绝访问：文件可能被占用或需要管理员权限（{}）", e)
        }
        _ => format!("删除失败：{}", e),
    })
}

#[tauri::command]
pub fn open_as_admin(path: String) -> Result<(), String> {
    crate::file_actions::shell_exec("runas", &path, "")
}

#[tauri::command]
pub fn open_item(path: String) -> Result<(), String> {
    crate::file_actions::shell_exec("open", &path, "")
}

#[tauri::command]
pub fn reveal_in_explorer(path: String) -> Result<(), String> {
    let norm = path.replace('/', "\\");
    if !Path::new(&norm).exists() {
        return Err("文件或文件夹已不存在，可能已被移动或删除".into());
    }
    // explorer 的 /select 必须和路径拼成同一个参数：分成两个参数或由 Rust
    // 自动加引号都会解析失败（带空格的路径尤其明显，表现就是「点了没反应」）
    Command::new("explorer")
        .raw_arg(format!("/select,\"{}\"", norm))
        .spawn()
        .map_err(|e| format!("无法打开资源管理器：{}", e))?;
    Ok(())
}

#[tauri::command]
pub fn export_config_json(json_str: String) -> Result<String, String> {
    let desktop = dirs::desktop_dir().unwrap_or_else(|| PathBuf::from("."));
    let file_path = desktop.join("DeskAura_Backup.json");
    fs::write(&file_path, json_str).map_err(|e| e.to_string())?;
    let p_str = file_path.to_string_lossy().to_string();
    let _ = Command::new("explorer").args(["/select,", &p_str]).spawn();
    Ok(p_str)
}

/// 系统文件选择对话框，返回所选条目的文件系统路径。
/// folders_only 为 true 时只能选文件夹。同步阻塞到用户关闭对话框为止，
/// 因此只能从 async 命令里调用，否则对话框期间整个应用没有响应。
fn pick_path_with_dialog(folders_only: bool) -> Option<String> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL).ok()?;
        if folders_only {
            let opts = dialog.GetOptions().ok()?;
            dialog.SetOptions(opts | FOS_PICKFOLDERS).ok()?;
        }
        dialog.Show(None).ok()?;
        let item = dialog.GetResult().ok()?;
        let pwstr = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path_str = pwstr.to_string().ok();
        CoTaskMemFree(Some(pwstr.0 as *const c_void));
        path_str
    }
}

/// 主窗口此刻是否应该处于「置顶」：弹窗打开期间置顶，但系统对话框期间必须让位
fn effective_foreground(state: &State<AppState>) -> bool {
    state.modal_foreground.load(Ordering::SeqCst) && !state.system_dialog_open.load(Ordering::SeqCst)
}

fn apply_main_foreground(app: &tauri::AppHandle, topmost: bool) {
    if let Some(win) = app.get_webview_window("main") {
        if let Ok(raw) = win.hwnd() {
            set_window_peek_mode(HWND(raw.0), topmost);
        }
    }
}

/// 弹系统对话框（选择文件夹 / 导入配置）期间的窗口让位守卫。
///
/// DIY 面板打开时主窗口是「置顶 + 整窗接收点击」的（否则弹窗会被前台应用盖住），
/// 但系统对话框是普通层级窗口：不让位就会被压在置顶的 DeskAura 窗口下面，
/// 而且全屏的主窗口会把整屏点击全部吞掉 —— 表现为选择文件夹的窗口点不动、一碰就消失。
/// 对话框期间临时退回桌面层并恢复鼠标穿透，退出时按弹窗的最新状态还原
///（期间面板若被快捷键关掉，就不会再把窗口重新顶上去）。
struct DialogForegroundGuard {
    app: tauri::AppHandle,
    released: bool,
}

impl DialogForegroundGuard {
    fn new(app: tauri::AppHandle) -> Self {
        let released = {
            let state = app.state::<AppState>();
            let topmost = effective_foreground(&state);
            state.system_dialog_open.store(true, Ordering::SeqCst);
            topmost
        };
        if released {
            apply_main_foreground(&app, false);
        }
        Self { app, released }
    }
}

impl Drop for DialogForegroundGuard {
    fn drop(&mut self) {
        let restore = {
            let state = self.app.state::<AppState>();
            state.system_dialog_open.store(false, Ordering::SeqCst);
            effective_foreground(&state)
        };
        if self.released {
            apply_main_foreground(&self.app, restore);
        }
    }
}

#[tauri::command]
pub async fn import_config_json(app: tauri::AppHandle) -> Option<String> {
    let _guard = DialogForegroundGuard::new(app);
    let path_str = pick_path_with_dialog(false)?;
    fs::read_to_string(path_str).ok()
}

#[tauri::command]
pub async fn pick_folder(app: tauri::AppHandle) -> Option<String> {
    let _guard = DialogForegroundGuard::new(app);
    pick_path_with_dialog(true)
}

#[tauri::command]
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

#[tauri::command]
pub fn write_clipboard_text(text: String) -> Result<(), String> {
    write_clipboard_unicode_text(&text)
}

#[tauri::command]
pub fn save_note_to_bundle(title: String, content: String) -> Result<String, String> {
    let root = dirs::desktop_dir().ok_or("无法获取桌面目录")?;
    let folder = ensure_bundle_folder(&root)?;
    let safe_title: String = title
        .chars()
        .map(|c| if "\\/:*?\"<>|".contains(c) { '_' } else { c })
        .collect();
    let stem = if safe_title.trim().is_empty() {
        "桌面随记".to_string()
    } else {
        safe_title.trim().to_string()
    };
    let file = crate::util::unique_path(&folder, &format!("{}.md", stem));
    fs::write(&file, content).map_err(|e| e.to_string())?;
    Ok(file.to_string_lossy().to_string())
}

#[tauri::command]
pub fn get_wallpaper_tint() -> Option<WallpaperTint> {
    extract_wallpaper_tint()
}

/// 读取剪贴板图片缓存目录内的 PNG 并返回 data URL（前端缩略图展示用）。
/// 路径校验：只允许 clip_images 目录，防止被当作任意文件读取。
#[tauri::command]
pub fn read_clip_image_base64(path: String) -> Result<String, String> {
    let base = dirs::config_dir()
        .ok_or("无法获取配置目录")?
        .join("DeskAura")
        .join("clip_images");
    let canonical = PathBuf::from(&path)
        .canonicalize()
        .map_err(|_| "图片不存在或已被清理".to_string())?;
    let base_canonical = base.canonicalize().map_err(|e| e.to_string())?;
    if !canonical.starts_with(&base_canonical) {
        return Err("路径不在剪贴板图片缓存目录内".into());
    }
    let bytes = fs::read(&canonical).map_err(|e| e.to_string())?;
    Ok(format!("data:image/png;base64,{}", STANDARD.encode(bytes)))
}

fn app_state_file_path() -> PathBuf {
    let base = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
    let dir = base.join("DeskAura");
    let _ = fs::create_dir_all(&dir);
    dir.join("state.json")
}

/// 原子写入应用状态（.tmp 写入 -> 旧文件备份至 .bak -> 原子替换 state.json），防止掉电或异常退出写坏配置
#[tauri::command]
pub fn save_app_state_atomic(json_str: String) -> Result<(), String> {
    serde_json::from_str::<serde_json::Value>(&json_str)
        .map_err(|e| format!("无效的状态 JSON: {e}"))?;
    let path = app_state_file_path();
    let tmp = path.with_extension("json.tmp");
    let bak = path.with_extension("json.bak");
    fs::write(&tmp, json_str.as_bytes()).map_err(|e| e.to_string())?;
    if path.exists() {
        let _ = fs::copy(&path, &bak);
    }
    if fs::rename(&tmp, &path).is_err() {
        let _ = fs::remove_file(&path);
        fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// 读取原子状态文件；主文件缺失或损坏时自动回退至 .bak 备份
#[tauri::command]
pub fn load_app_state_atomic() -> Option<String> {
    let path = app_state_file_path();
    for cand in [path.clone(), path.with_extension("json.bak")] {
        if let Ok(raw) = fs::read_to_string(&cand) {
            if serde_json::from_str::<serde_json::Value>(&raw).is_ok() {
                return Some(raw);
            }
        }
    }
    None
}

#[cfg(test)]
mod delete_guard_tests {
    use super::looks_too_dangerous;
    use std::path::Path;

    #[test]
    fn blocks_drive_roots_and_system_folders() {
        assert!(looks_too_dangerous(Path::new("C:\\")));
        assert!(looks_too_dangerous(Path::new("E:")));
        let windir = std::env::var("WINDIR").unwrap_or_default();
        let profile = std::env::var("USERPROFILE").unwrap_or_default();
        assert!(looks_too_dangerous(Path::new(&windir)));
        assert!(looks_too_dangerous(Path::new(&format!("{}\\", windir))));
        assert!(looks_too_dangerous(Path::new(&profile)));
    }

    #[test]
    fn allows_ordinary_files_and_folders() {
        let profile = std::env::var("USERPROFILE").unwrap_or_default();
        assert!(!looks_too_dangerous(Path::new(&format!(r"{}\Desktop\a.txt", profile))));
        assert!(!looks_too_dangerous(Path::new(&format!(r"{}\Desktop\子目录", profile))));
        assert!(!looks_too_dangerous(Path::new(r"D:\data\x.zip")));
    }
}
