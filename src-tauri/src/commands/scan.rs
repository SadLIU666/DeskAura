//! 桌面 / 目录扫描、图标地址生成。

use crate::icons::icon_url;
use crate::models::{AppState, DesktopItem};
use crate::organizer::desktop_scan_paths;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::UNIX_EPOCH;
use tauri::State;

fn file_modified(path: &Path) -> u64 {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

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

                let path_str = path.to_string_lossy().to_string();
                let modified = file_modified(&path);
                items.push(DesktopItem {
                    name: display_name,
                    icon_data: Some(icon_url(
                        &path_str,
                        modified,
                        state.icon_gen.load(Ordering::Relaxed),
                    )),
                    path: path_str,
                    ext,
                    is_dir: path.is_dir(),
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
// 只做文件名匹配、不提取图标（提取图标要逐个读 shell 资源，无法跟手到每次按键），
// 命中结果由前端按来源分组展示。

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

fn collect_matches(
    dir: &Path,
    q: &str,
    kind: &str,
    depth: usize,
    gen: u64,
    out: &mut Vec<SearchHit>,
) {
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
            // 传送门里的子文件夹本身也要能搜到：旧版只递归、不入结果，
            // 于是搜文件夹名永远「没有匹配结果」，只能搜到里面的文件
            if kind == "portal" && crate::pinyin::matches(&name, q) {
                let path_str = path.to_string_lossy().to_string();
                out.push(SearchHit {
                    name: name.clone(),
                    icon_data: Some(icon_url(&path_str, file_modified(&path), gen)),
                    path: path_str,
                    kind: kind.to_string(),
                    is_dir: true,
                });
            }
            collect_matches(&path, q, kind, depth - 1, gen, out);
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
        // 原文子串 / 全拼 / 首字母都算命中：打「芒果」「mangguo」「mg」都能搜到
        if crate::pinyin::matches(&display, q) {
            let path_str = path.to_string_lossy().to_string();
            out.push(SearchHit {
                name: display,
                icon_data: Some(icon_url(&path_str, file_modified(&path), gen)),
                path: path_str,
                kind: kind.to_string(),
                is_dir: false,
            });
        }
    }
}

/// 每次按键都会走一遍开始菜单递归遍历，同样不能占着主线程。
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
    // 命中的图标要能走 icon 协议：开始菜单 / 最近使用 / 传送门这些目录
    // 也得登记成「允许抽图标」的根，否则协议会按安全规则直接回 404
    let root_dirs: Vec<PathBuf> = roots.iter().map(|(p, _, _)| p.clone()).collect();
    register_icon_roots(&root_dirs, &state);
    for (root, kind, depth) in roots {
        collect_matches(&root, &q, kind, depth, gen, &mut out);
    }
    let extra_paths: Vec<PathBuf> = extra_dirs.iter().map(PathBuf::from).collect();
    register_icon_roots(&extra_paths, &state);
    for dir in extra_dirs {
        // 传送门里的子文件夹要往下多走几层：素材 / 游戏这类目录常有两三层嵌套
        collect_matches(Path::new(&dir), &q, "portal", 5, gen, &mut out);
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

#[cfg(test)]
mod search_tests {
    use super::*;

    fn tree() -> PathBuf {
        let root = std::env::temp_dir().join("deskaura_search_test");
        let _ = fs::remove_dir_all(&root);
        let sub = root.join("小福星壁纸长成");
        fs::create_dir_all(&sub).unwrap();
        fs::write(sub.join("壁纸1.png"), b"x").unwrap();
        fs::write(root.join("顶层.txt"), b"x").unwrap();
        root
    }

    #[test]
    fn finds_files_and_folders_in_subfolders() {
        let root = tree();

        let mut out = Vec::new();
        collect_matches(&root, "壁纸", "portal", 5, 0, &mut out);
        assert!(
            out.iter().any(|h| h.name == "壁纸1.png" && !h.is_dir),
            "子文件夹里的文件应当能搜到"
        );

        let mut out2 = Vec::new();
        collect_matches(&root, "小福星", "portal", 5, 0, &mut out2);
        assert!(
            out2.iter().any(|h| h.name == "小福星壁纸长成" && h.is_dir),
            "子文件夹本身应当能搜到"
        );

        let mut out3 = Vec::new();
        collect_matches(&root, "xiaofuxing", "portal", 5, 0, &mut out3);
        assert!(
            out3.iter().any(|h| h.name == "小福星壁纸长成"),
            "全拼应当能搜到子文件夹"
        );

        let _ = fs::remove_dir_all(&root);
    }
}
