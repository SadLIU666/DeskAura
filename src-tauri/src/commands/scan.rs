//! 桌面 / 目录扫描、图标地址生成。

use crate::icons::icon_url;
use crate::models::{AppState, DesktopItem};
use crate::organizer::desktop_scan_paths;
use crate::search_index;
use crate::util::{metadata_is_hidden, metadata_modified_secs};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use tauri::State;

/// 「清理图标缓存」：删掉磁盘上的图标 PNG 缓存，并把地址的代 +1 ——
/// 地址变了，浏览器才会丢掉旧图重新请求
#[tauri::command]
pub fn clear_icon_cache(state: State<AppState>) {
    state.icon_gen.fetch_add(1, Ordering::Relaxed);
    crate::icons::clear_icon_cache_dir();
}

/// 登记允许抽图标的目录：icon:// 协议只放行扫过的目录
fn register_icon_roots(dirs: &[PathBuf], state: &State<AppState>) {
    let Ok(mut roots) = state.allowed_icon_roots.lock() else {
        return;
    };
    for dir in dirs {
        let canon = dir.canonicalize().unwrap_or_else(|_| dir.clone());
        if !roots.contains(&canon) {
            roots.push(canon);
        }
    }
}

fn scan_directories(dirs_to_scan: Vec<PathBuf>, state: &State<AppState>) -> Vec<DesktopItem> {
    register_icon_roots(&dirs_to_scan, state);

    // 只枚举目录 + 生成图标地址：图标本体不在这里抽，
    // 由 icon:// 协议在页面真正请求时按需读缓存 / 抽取（离屏图标根本不请求）
    let mut items = Vec::new();
    for dir in dirs_to_scan {
        if let Ok(entries_iter) = fs::read_dir(dir) {
            for entry in entries_iter.flatten() {
                let path = entry.path();
                let name = entry.file_name().to_string_lossy().to_string();

                if name.eq_ignore_ascii_case("desktop.ini") || name.starts_with('.') {
                    continue;
                }

                // 隐藏属性、是否目录、修改时间共用这一次 metadata，
                // 避免每个文件再 stat 两遍（传送门指到大目录时刷新会慢一截）。
                // 读不到元数据时按「不隐藏的文件」留下：宁可多显示，也不静默丢文件。
                let meta = entry.metadata().ok();
                if meta.as_ref().map(metadata_is_hidden).unwrap_or(false) {
                    continue;
                }
                let is_dir = match &meta {
                    Some(m) => m.is_dir(),
                    None => path.is_dir(),
                };
                let modified = meta.as_ref().map(metadata_modified_secs).unwrap_or(0);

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

                let path_str = path.to_string_lossy().to_string();
                items.push(DesktopItem {
                    name: display_name,
                    icon_data: Some(icon_url(
                        &path_str,
                        modified,
                        state.icon_gen.load(Ordering::Relaxed),
                    )),
                    path: path_str,
                    ext,
                    is_dir,
                    modified,
                });
            }
        }
    }
    items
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

/// 扫盘是 IO 活：同步命令会跑在主线程上，期间托盘菜单、两个窗口的 IPC 全部卡住。
/// 图标不在这里抽 —— 页面拿到地址后按需向 icon:// 协议要，离屏图标根本不请求
#[tauri::command(async)]
pub fn get_desktop_items(
    known_signature: Option<String>,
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
// 文件名匹配走内存索引（全拼 / 首字母在建索引时就算好），按键不再扫盘。
// 图标仍然不在这里抽，命中只带地址，由页面按需去要。

#[derive(serde::Serialize)]
pub struct SearchHit {
    pub name: String,
    pub path: String,
    pub kind: String,
    pub is_dir: bool,
    /// 图标地址（icon 协议）：和盒子里同一套，前端命令面板直接当 <img> 用，
    /// 不再退化成 emoji
    pub icon_data: Option<String>,
}

/// 查询在线程池里跑：索引还没建好时会等到固定根就绪，不能占着主线程。
#[tauri::command(async)]
pub fn search_all(
    query: String,
    extra_dirs: Vec<String>,
    state: State<AppState>,
) -> Vec<SearchHit> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return Vec::new();
    }
    let gen = state.icon_gen.load(Ordering::Relaxed);
    // 命中的图标要能走 icon 协议：开始菜单 / 最近使用 / 传送门这些目录
    // 也得登记成「允许抽图标」的根，否则协议会按安全规则直接回 404
    register_icon_roots(&search_index::icon_root_paths(&extra_dirs), &state);
    state
        .search_index
        .query(&q, &extra_dirs)
        .into_iter()
        .map(|row| SearchHit {
            icon_data: Some(icon_url(&row.path, row.modified, gen)),
            name: row.name,
            path: row.path,
            kind: row.kind,
            is_dir: row.is_dir,
        })
        .collect()
}
