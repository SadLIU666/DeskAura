use crate::desktop::{
    ensure_desktop_layer_zorder, native_desktop_icons_actually_visible,
    set_native_desktop_icons_visible,
};
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, Manager};
use windows::Win32::Foundation::HWND;

const ACTIVE_SCAN_INTERVAL: Duration = Duration::from_millis(700);
const IDLE_SCAN_INTERVAL: Duration = Duration::from_millis(1800);
const QUIET_PERIOD: Duration = Duration::from_millis(2500);
const MAX_RETRIES: u8 = 12;

pub fn desktop_scan_paths() -> Vec<PathBuf> {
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

pub fn is_bundle_folder_name(name: &str) -> bool {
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

pub fn spawn_auto_organizer(app: AppHandle, hidden: Arc<AtomicBool>, peeking: Arc<AtomicBool>) {
    thread::spawn(move || {
        let mut was_hidden = false;
        let mut known: HashSet<PathBuf> = HashSet::new();
        let mut pending: HashMap<PathBuf, PendingEntry> = HashMap::new();
        let mut last_calibration = Instant::now() - Duration::from_secs(5);

        loop {
            let sleep_dur = if pending.is_empty() {
                IDLE_SCAN_INTERVAL
            } else {
                ACTIVE_SCAN_INTERVAL
            };
            thread::sleep(sleep_dur);

            let wants_hidden = hidden.load(Ordering::SeqCst);

            if last_calibration.elapsed() >= Duration::from_secs(3) {
                last_calibration = Instant::now();
                if let Some(win) = app.get_webview_window("main") {
                    if let Ok(raw) = win.hwnd() {
                        ensure_desktop_layer_zorder(
                            HWND(raw.0),
                            peeking.load(Ordering::SeqCst),
                        );
                    }
                }
                let actually_visible = native_desktop_icons_actually_visible();
                if wants_hidden && actually_visible {
                    set_native_desktop_icons_visible(false);
                } else if !wants_hidden && !actually_visible {
                    set_native_desktop_icons_visible(true);
                    let _ = app.emit("desktop-icons-state", false);
                }
            }

            if !wants_hidden {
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

            let now = Instant::now();
            let mut ready = Vec::new();
            for path in newcomers {
                let Some(name_os) = path.file_name() else { continue };
                if is_auto_organize_excluded(&name_os.to_string_lossy()) {
                    continue;
                }
                let sig = signature(&path);
                pending.insert(
                    path.clone(),
                    PendingEntry { sig, since: now, retries: 0 },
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
                        let folder = dest.parent().unwrap_or(Path::new("")).to_string_lossy().to_string();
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
