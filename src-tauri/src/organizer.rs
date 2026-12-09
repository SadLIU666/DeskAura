use crate::desktop::{
    ensure_desktop_layer_zorder, ensure_window_matches_virtual_screen,
    native_desktop_icons_actually_visible, set_native_desktop_icons_visible,
};
use notify::Watcher;
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::{Duration, Instant, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, Manager};
use windows::Win32::Foundation::HWND;

const QUIET_PERIOD: Duration = Duration::from_millis(2500);
const MAX_RETRIES: u8 = 12;
/// 无事件时的兜底全量扫描间隔（watcher 漏报时的保险丝）
const SAFETY_SCAN_INTERVAL: Duration = Duration::from_secs(10);
/// z 序校准 / 分辨率检测周期
const CALIBRATION_INTERVAL: Duration = Duration::from_secs(3);

/// 公共桌面（所有用户共享的那一个）。必须问系统要，不能写死
/// `C:\Users\Public\Desktop`：系统盘不是 C、或该目录被重定向时写死的路径会扫不到。
fn public_desktop_dir() -> Option<PathBuf> {
    use windows::Win32::UI::Shell::{
        FOLDERID_PublicDesktop, SHGetKnownFolderPath, KF_FLAG_DEFAULT,
    };
    unsafe {
        let pwz = SHGetKnownFolderPath(&FOLDERID_PublicDesktop, KF_FLAG_DEFAULT, None).ok()?;
        let path = pwz.to_string().ok();
        windows::Win32::System::Com::CoTaskMemFree(Some(pwz.0 as *mut _));
        path.map(PathBuf::from)
    }
}

pub fn desktop_scan_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Some(p) = dirs::desktop_dir() {
        paths.push(p);
    }
    // 已知文件夹接口不可用时才退回惯例路径
    let public = public_desktop_dir()
        .filter(|p| p.is_dir())
        .unwrap_or_else(|| PathBuf::from(r"C:\Users\Public\Desktop"));
    if !paths.contains(&public) {
        paths.push(public);
    }
    paths
}

pub fn is_bundle_folder_name(name: &str) -> bool {
    name.eq_ignore_ascii_case("新建文件") || (name.starts_with("新建文件 (") && name.ends_with(')'))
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

pub fn ensure_bundle_folder(root: &Path) -> Result<PathBuf, String> {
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

pub fn move_new_item_into_bundle(src: &Path, root: &Path) -> Result<PathBuf, String> {
    let folder = ensure_bundle_folder(root)?;
    let file_name = src.file_name().ok_or("无效文件名")?;
    let name = file_name.to_string_lossy();
    let dest = crate::util::unique_path(&folder, &name);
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

fn signature(path: &Path) -> (u64, u64) {
    match fs::metadata(path) {
        Ok(m) => {
            let size = if m.is_dir() { 0 } else { m.len() };
            let modified = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);
            (size, modified)
        }
        Err(_) => (0, 0),
    }
}

struct PendingEntry {
    sig: (u64, u64),
    since: Instant,
    retries: u8,
}

pub fn spawn_auto_organizer(
    app: AppHandle,
    hidden: Arc<AtomicBool>,
    peeking: Arc<AtomicBool>,
    auto_enabled: Arc<AtomicBool>,
) {
    thread::spawn(move || {
        // 事件驱动：文件系统 watcher 直接唤醒本线程，空闲时零轮询
        let (event_tx, event_rx) = mpsc::channel::<()>();
        let watcher_result =
            notify::recommended_watcher(move |_res: Result<notify::Event, notify::Error>| {
                // 任何文件系统事件（含错误路径变化）都唤醒扫描
                let _ = event_tx.send(());
            });
        let mut watcher = watcher_result.ok();
        if let Some(ref mut w) = watcher {
            for dir in desktop_scan_paths() {
                let _ = w.watch(&dir, notify::RecursiveMode::NonRecursive);
            }
        }

        let mut was_hidden = false;
        let mut known: HashSet<PathBuf> = HashSet::new();
        let mut pending: HashMap<PathBuf, PendingEntry> = HashMap::new();
        let mut last_calibration = Instant::now() - Duration::from_secs(5);
        let mut last_scan = Instant::now() - Duration::from_secs(30);
        let mut last_bounds = (0i32, 0i32, 0u32, 0u32);

        loop {
            let timeout = if pending.is_empty() {
                Duration::from_millis(1500)
            } else {
                Duration::from_millis(450)
            };
            let got_event = match event_rx.recv_timeout(timeout) {
                Ok(()) => true,
                Err(mpsc::RecvTimeoutError::Timeout) => false,
                Err(mpsc::RecvTimeoutError::Disconnected) => false,
            };
            // 排空本轮积压事件，一次扫描即可
            while event_rx.try_recv().is_ok() {}

            // 每 3 秒校准：z 序 + 原图标隐藏状态 + 分辨率/显示器变化
            if last_calibration.elapsed() >= CALIBRATION_INTERVAL {
                last_calibration = Instant::now();
                if let Some(win) = app.get_webview_window("main") {
                    ensure_window_matches_virtual_screen(&win, &mut last_bounds);
                    if let Ok(raw) = win.hwnd() {
                        ensure_desktop_layer_zorder(
                            HWND(raw.0),
                            peeking.load(Ordering::SeqCst)
                                || app
                                    .state::<crate::models::AppState>()
                                    .modal_foreground
                                    .load(Ordering::SeqCst),
                        );
                    }
                }
                let actually_visible = native_desktop_icons_actually_visible();
                let wants_hidden_now = hidden.load(Ordering::SeqCst);
                if wants_hidden_now && actually_visible {
                    set_native_desktop_icons_visible(false);
                } else if !wants_hidden_now && !actually_visible {
                    set_native_desktop_icons_visible(true);
                    let _ = app.emit("desktop-icons-state", false);
                }
            }

            let wants_hidden = hidden.load(Ordering::SeqCst);
            if !auto_enabled.load(Ordering::SeqCst) || !wants_hidden {
                if was_hidden {
                    known.clear();
                    pending.clear();
                    was_hidden = false;
                }
                continue;
            }

            // 扫描触发条件：有事件 / 有待落定的条目 / 定期兜底
            let should_scan =
                got_event || !pending.is_empty() || last_scan.elapsed() >= SAFETY_SCAN_INTERVAL;
            if !should_scan {
                continue;
            }
            last_scan = Instant::now();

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

            let now = Instant::now();
            let mut ready = Vec::new();
            for path in newcomers {
                let Some(name_os) = path.file_name() else {
                    continue;
                };
                if is_auto_organize_excluded(&name_os.to_string_lossy())
                    // 隐藏 / 系统文件在资源管理器里本来就看不见，不该被当成「新出现的桌面文件」抓走
                    || crate::util::is_hidden_or_system(&path)
                {
                    continue;
                }
                let sig = signature(&path);
                pending.insert(
                    path.clone(),
                    PendingEntry {
                        sig,
                        since: now,
                        retries: 0,
                    },
                );
            }

            for (path, entry) in pending.iter_mut() {
                let sig = signature(path);
                if sig != entry.sig {
                    entry.sig = sig;
                    entry.since = now;
                    continue;
                }
                if now.duration_since(entry.since) >= QUIET_PERIOD {
                    ready.push(path.clone());
                }
            }

            for path in ready {
                let Some(root) = path.parent().map(|p| p.to_path_buf()) else {
                    continue;
                };
                match move_new_item_into_bundle(&path, &root) {
                    Ok(dest) => {
                        pending.remove(&path);
                        known.insert(dest.clone());
                        let label = dest
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .to_string();
                        let folder = dest
                            .parent()
                            .unwrap_or(Path::new(""))
                            .to_string_lossy()
                            .to_string();
                        let _ = app.emit(
                            "auto-organized",
                            json!({ "name": label, "folder": folder, "path": dest.to_string_lossy() }),
                        );
                    }
                    Err(_) => {
                        known.remove(&path);
                        if let Some(entry) = pending.get_mut(&path) {
                            entry.retries += 1;
                            entry.since = now;
                            if entry.retries >= MAX_RETRIES {
                                pending.remove(&path);
                            }
                        }
                    }
                }
            }
        }
    });
}
