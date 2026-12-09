//! 桌面 / 目录扫描、图标缓存查询。

use crate::icons::{extract_native_icon, save_disk_cache_async};
use crate::models::{AppState, DesktopItem, IconCacheEntry};
use crate::organizer::desktop_scan_paths;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::UNIX_EPOCH;
use tauri::State;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};

fn file_modified(path: &Path) -> u64 {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[tauri::command]
pub fn clear_icon_cache(state: State<AppState>) {
    if let Ok(mut cache) = state.icon_cache.lock() {
        cache.clear();
        let _ = fs::remove_file(&state.cache_file);
    }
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
                if entry
                    .metadata()
                    .map(|md| crate::util::metadata_is_hidden(&md))
                    .unwrap_or(false)
                {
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
                let mut stale = false;
                if let Some(cached) = cache.get_mut(&e.path_str) {
                    if cached.modified == e.modified {
                        hit = Some(cached.data.clone());
                        // 命中也要刷新 touched：落盘裁剪按 touched 排序、启动时按 touched 做过期淘汰，
                        // 只在重新抽取时更新会让天天在用的图标反而先被踢掉，下次又得重抽一遍
                        cached.touched = state.cache_seq.fetch_add(1, Ordering::Relaxed);
                    } else {
                        stale = true;
                    }
                }
                if stale {
                    cache.remove(&e.path_str);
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
        .map(|(e, icon_data)| DesktopItem {
            name: e.display_name,
            path: e.path_str,
            ext: e.ext,
            is_dir: e.is_dir,
            modified: e.modified,
            icon_data,
            icon_unchanged: false,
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

/// 扫盘 + 抽图标是重活：同步命令会跑在主线程上，期间托盘菜单、两个窗口的 IPC 全部卡住。
#[tauri::command(async)]
pub fn get_desktop_items(
    known_signature: Option<String>,
    known_icons: Option<std::collections::HashMap<String, u64>>,
    state: State<AppState>,
) -> crate::models::ScanResult {
    let mut items = scan_directories(desktop_scan_paths(), &state);
    // 固定顺序，避免 read_dir 顺序抖动导致签名/渲染抖动
    items.sort_by(|a, b| a.path.cmp(&b.path));
    let sig = scan_signature(&items);
    if known_signature.as_deref() == Some(sig.as_str()) {
        return crate::models::ScanResult {
            items: Vec::new(),
            signature: sig,
            unchanged: true,
        };
    }
    // 图标增量：前端已经持有（路径 + 修改时间）都没变的图标时，只发标记不发 base64。
    // 桌面动一个文件就重发全部图标是几 MB 的 IPC，也是每次 fs-changed 卡一下的元凶。
    if let Some(known) = known_icons.as_ref() {
        for it in items.iter_mut() {
            if it.icon_data.is_some() && known.get(&it.path).copied() == Some(it.modified) {
                it.icon_data = None;
                it.icon_unchanged = true;
            }
        }
    }
    crate::models::ScanResult {
        items,
        signature: sig,
        unchanged: false,
    }
}

#[tauri::command(async)]
pub fn get_folder_items(folder_path: String, state: State<AppState>) -> Vec<DesktopItem> {
    scan_directories(vec![PathBuf::from(folder_path)], &state)
}

// ===== 命令面板：跨「开始菜单 / 最近使用 / 传送门目录」的快速检索 =====
// 只做文件名匹配、不提取图标（提取图标要逐个读 shell 资源，无法跟手到每次按键），
// 命中结果由前端按来源分组展示。

#[derive(serde::Serialize)]
pub struct SearchHit {
    pub name: String,
    pub path: String,
    pub kind: String,
    pub is_dir: bool,
}

fn collect_matches(dir: &Path, q: &str, kind: &str, depth: usize, out: &mut Vec<SearchHit>) {
    if depth == 0 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.eq_ignore_ascii_case("desktop.ini") || name.starts_with('.') {
            continue;
        }
        if entry
            .metadata()
            .map(|md| crate::util::metadata_is_hidden(&md))
            .unwrap_or(false)
        {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            collect_matches(&path, q, kind, depth - 1, out);
            continue;
        }
        let ext = path
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        // 开始菜单 / 最近使用只关心快捷方式；传送门目录保留全部文件
        if (kind == "app" || kind == "recent") && ext != "lnk" && ext != "url" {
            continue;
        }
        let display = if ext == "lnk" {
            name.trim_end_matches(".lnk")
                .trim_end_matches(".LNK")
                .to_string()
        } else {
            name
        };
        if display.to_lowercase().contains(q) {
            out.push(SearchHit {
                name: display,
                path: path.to_string_lossy().to_string(),
                kind: kind.to_string(),
                is_dir: false,
            });
        }
    }
}

/// 每次按键都会走一遍开始菜单递归遍历，同样不能占着主线程。
#[tauri::command(async)]
pub fn search_all(query: String, extra_dirs: Vec<String>) -> Vec<SearchHit> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    let mut out: Vec<SearchHit> = Vec::new();
    let mut roots: Vec<(PathBuf, &str, usize)> = Vec::new();
    if let Ok(appdata) = std::env::var("APPDATA") {
        let base = PathBuf::from(appdata);
        roots.push((
            base.join("Microsoft\\Windows\\Start Menu\\Programs"),
            "app",
            4,
        ));
        roots.push((base.join("Microsoft\\Windows\\Recent"), "recent", 1));
    }
    if let Ok(program_data) = std::env::var("ProgramData") {
        roots.push((
            PathBuf::from(program_data).join("Microsoft\\Windows\\Start Menu\\Programs"),
            "app",
            4,
        ));
    }
    for (root, kind, depth) in roots {
        collect_matches(&root, &q, kind, depth, &mut out);
    }
    for dir in extra_dirs {
        collect_matches(Path::new(&dir), &q, "portal", 3, &mut out);
    }

    // 去重（同一程序可能在用户/公共开始菜单各有一份），前缀命中优先，短名优先
    let mut seen = std::collections::HashSet::new();
    out.retain(|h| seen.insert(h.path.to_lowercase()));
    out.sort_by(|a, b| {
        let ap = a.name.to_lowercase().starts_with(&q);
        let bp = b.name.to_lowercase().starts_with(&q);
        bp.cmp(&ap)
            .then(a.name.len().cmp(&b.name.len()))
            .then(a.name.cmp(&b.name))
    });
    out.truncate(60);
    out
}
