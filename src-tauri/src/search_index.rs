//! 命令面板的内存索引。
//!
//! 开始菜单、最近使用、传送门目录在启动时（以及第一次用到某个传送门时）走一遍，
//! 文件名的全拼和首字母一并算好。之后每次按键只过滤这张表。
//! 目录有变动时先改内存里的那一条，静默 320ms 后再整根重扫，用来补上监听漏掉的情况。

use crate::pinyin::{self, fold_v, match_prepared};
use crate::util::{metadata_is_hidden, metadata_modified_secs, strip_verbatim_prefix};
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use std::collections::{HashMap, HashSet};
use std::fs::{self, DirEntry};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::thread;
use std::time::Duration;

const PORTAL_DEPTH: usize = 5;
const REFRESH_QUIET: Duration = Duration::from_millis(320);

struct RootSpec {
    path: PathBuf,
    kind: &'static str,
    depth: usize,
    /// 去重时谁先留下：用户开始菜单 < 最近使用 < 公共开始菜单 < 传送门
    priority: u8,
}

#[derive(Clone)]
struct IdxEntry {
    name: String,
    name_lower: String,
    path: String,
    path_lower: String,
    is_dir: bool,
    modified: u64,
    pinyin: String,
    initials: String,
}

struct BuiltRoot {
    path: PathBuf,
    kind: String,
    depth: usize,
    priority: u8,
    entries: Vec<IdxEntry>,
}

struct Gate {
    building: HashSet<String>,
    fixed_ready: bool,
}

struct Inner {
    roots: RwLock<HashMap<String, BuiltRoot>>,
    gate: Mutex<Gate>,
    cv: Condvar,
    dirty: Mutex<HashSet<String>>,
    wake: mpsc::Sender<()>,
    watcher: Mutex<Option<RecommendedWatcher>>,
    /// 前端传来的传送门路径 → 已建索引的根键。查询用它避免每次 canonicalize。
    portal_keys: Mutex<HashMap<String, String>>,
}

/// 按键查询的一条命中。图标地址由调用方按当前缓存代现算。
pub struct SearchRow {
    pub name: String,
    pub path: String,
    pub kind: String,
    pub is_dir: bool,
    pub modified: u64,
    name_lower: String,
}

#[derive(Clone)]
pub struct SearchIndex {
    inner: Arc<Inner>,
}

fn fixed_specs() -> Vec<RootSpec> {
    let mut specs = Vec::new();
    if let Ok(appdata) = std::env::var("APPDATA") {
        let base = PathBuf::from(appdata);
        specs.push(RootSpec {
            path: base.join(r"Microsoft\Windows\Start Menu\Programs"),
            kind: "app",
            depth: 4,
            priority: 0,
        });
        specs.push(RootSpec {
            path: base.join(r"Microsoft\Windows\Recent"),
            kind: "recent",
            depth: 1,
            priority: 1,
        });
    }
    if let Ok(program_data) = std::env::var("ProgramData") {
        specs.push(RootSpec {
            path: PathBuf::from(program_data).join(r"Microsoft\Windows\Start Menu\Programs"),
            kind: "app",
            depth: 4,
            priority: 2,
        });
    }
    specs
}

/// 图标协议要放行的根：固定搜索目录 + 这次查询的传送门。
pub fn icon_root_paths(extra_dirs: &[String]) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = fixed_specs().into_iter().map(|s| s.path).collect();
    for dir in extra_dirs {
        paths.push(PathBuf::from(dir));
    }
    paths
}

fn canonical_dir(path: &Path) -> Option<PathBuf> {
    let canon = path.canonicalize().ok()?;
    canon.is_dir().then_some(canon)
}

/// 前端传来的目录字符串，用来查「这个传送门建过没有」。
fn alias_key(path: &Path) -> String {
    norm_key(&strip_verbatim_prefix(path))
}

/// 比较用的路径键：去掉 `\\?\` 前缀、统一反斜杠、转小写。
fn norm_key(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let stripped = raw.strip_prefix(r"\\?\").unwrap_or(raw.as_ref());
    stripped
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

fn is_under(root_key: &str, event_key: &str) -> bool {
    event_key == root_key
        || event_key
            .strip_prefix(root_key)
            .is_some_and(|rest| rest.starts_with('\\'))
}

fn entry_snapshot(entry: &DirEntry) -> Option<(bool, u64)> {
    // 隐藏、是否目录、修改时间共用这一次 metadata。
    // 读失败时退回 path.is_dir()，和桌面扫描一样：宁可多留一条，也不静默丢掉。
    match entry.metadata() {
        Ok(meta) => {
            if metadata_is_hidden(&meta) {
                return None;
            }
            Some((meta.is_dir(), metadata_modified_secs(&meta)))
        }
        Err(_) => Some((entry.path().is_dir(), 0)),
    }
}

fn push_entry(out: &mut Vec<IdxEntry>, name: String, path: PathBuf, is_dir: bool, modified: u64) {
    // 索引用 canonicalize 过的目录来扫，条目路径会带 `\\?\`。
    // 打开文件没问题，但图标协议拿这个路径去问 Shell 会直接失败。
    let path = strip_verbatim_prefix(&path);
    let name_lower = name.to_lowercase();
    let path_str = path.to_string_lossy().to_string();
    out.push(IdxEntry {
        pinyin: pinyin::full_pinyin(&name),
        initials: pinyin::initials(&name),
        name,
        name_lower,
        path_lower: path_str.to_lowercase(),
        path: path_str,
        is_dir,
        modified,
    });
}

fn walk(dir: &Path, kind: &str, depth: usize, out: &mut Vec<IdxEntry>) {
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
        let Some((is_dir, modified)) = entry_snapshot(&entry) else {
            continue;
        };
        let path = entry.path();
        if is_dir {
            if kind == "portal" {
                push_entry(out, name, path.clone(), true, modified);
            }
            walk(&path, kind, depth - 1, out);
            continue;
        }
        let ext = path
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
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
        push_entry(out, display, path, false, modified);
    }
}

fn walk_root(dir: &Path, kind: &str, depth: usize) -> Vec<IdxEntry> {
    let mut out = Vec::new();
    walk(dir, kind, depth, &mut out);
    out
}

/// `ensure_root` 中途失败也要把「正在建索引」的标记清掉，否则别的查询会一直等。
struct BuildingGuard<'a> {
    index: &'a SearchIndex,
    key: String,
}

impl Drop for BuildingGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut gate) = self.index.inner.gate.lock() {
            gate.building.remove(&self.key);
            self.index.inner.cv.notify_all();
        }
    }
}

impl SearchIndex {
    /// 后台建固定根的索引，并挂上递归监听。不阻塞进程启动。
    pub fn start() -> Self {
        let (wake, wake_rx) = mpsc::channel();
        let idx = SearchIndex {
            inner: Arc::new(Inner {
                roots: RwLock::new(HashMap::new()),
                gate: Mutex::new(Gate {
                    building: HashSet::new(),
                    fixed_ready: false,
                }),
                cv: Condvar::new(),
                dirty: Mutex::new(HashSet::new()),
                wake,
                watcher: Mutex::new(None),
                portal_keys: Mutex::new(HashMap::new()),
            }),
        };

        let builder = idx.clone();
        let _ = thread::Builder::new()
            .name("search-index".into())
            .spawn(move || builder.build_fixed());

        let refresher = idx.clone();
        let _ = thread::Builder::new()
            .name("search-refresh".into())
            .spawn(move || refresher.refresh_loop(wake_rx));

        idx
    }

    /// 传送门目录提前建索引，让第一次按键不用等扫盘。
    pub fn prefetch_portals(&self, dirs: &[String]) {
        let missing: Vec<String> = dirs
            .iter()
            .filter(|d| {
                let path = PathBuf::from(d.as_str());
                match canonical_dir(&path) {
                    Some(canon) => !self.has_root(&norm_key(&canon)),
                    None => false,
                }
            })
            .cloned()
            .collect();
        if missing.is_empty() {
            return;
        }
        let idx = self.clone();
        let _ = thread::Builder::new()
            .name("search-prefetch".into())
            .spawn(move || {
                for dir in missing {
                    idx.ensure_root(Path::new(&dir), "portal", PORTAL_DEPTH, 3);
                }
            });
    }

    pub fn query(&self, q: &str, extra_dirs: &[String]) -> Vec<SearchRow> {
        self.wait_fixed();
        let mut portal_keys = HashSet::new();
        let mut missing = Vec::new();
        for dir in extra_dirs {
            if let Some(key) = self.cached_portal_key(dir) {
                portal_keys.insert(key);
            } else {
                missing.push(dir.clone());
            }
        }
        // 还没建过的传送门放到后台。按键线程不再 canonicalize，也不等大目录扫完。
        if !missing.is_empty() {
            self.prefetch_portals(&missing);
        }

        let folded = fold_v(q);
        let mut hits: Vec<SearchRow> = Vec::new();
        {
            let Ok(roots) = self.inner.roots.read() else {
                return hits;
            };
            let mut ordered: Vec<&BuiltRoot> = roots.values().collect();
            ordered.sort_by(|a, b| a.priority.cmp(&b.priority).then(a.path.cmp(&b.path)));

            let mut seen: HashSet<&str> = HashSet::new();
            for root in ordered {
                if root.kind == "portal" {
                    let key = norm_key(&root.path);
                    if !portal_keys.contains(&key) {
                        continue;
                    }
                }
                for entry in &root.entries {
                    if !seen.insert(entry.path_lower.as_str()) {
                        continue;
                    }
                    if !match_prepared(
                        &entry.name_lower,
                        &entry.pinyin,
                        &entry.initials,
                        q,
                        folded.as_deref(),
                    ) {
                        continue;
                    }
                    hits.push(SearchRow {
                        name: entry.name.clone(),
                        path: entry.path.clone(),
                        kind: root.kind.clone(),
                        is_dir: entry.is_dir,
                        modified: entry.modified,
                        name_lower: entry.name_lower.clone(),
                    });
                }
            }
        }

        hits.sort_by(|a, b| {
            let ap = a.name_lower.starts_with(q);
            let bp = b.name_lower.starts_with(q);
            bp.cmp(&ap)
                .then(a.name.len().cmp(&b.name.len()))
                .then(a.name.cmp(&b.name))
        });
        hits.truncate(60);
        let missing: Vec<String> = hits
            .iter()
            .filter(|h| !Path::new(&h.path).exists())
            .map(|h| h.path.clone())
            .collect();
        if !missing.is_empty() {
            // 改名时监听有时只报新路径，旧名字会留在索引里。结果里已经点不开的，当场删掉。
            self.forget_paths(&missing);
            let gone: HashSet<String> = missing.into_iter().map(|p| p.to_lowercase()).collect();
            hits.retain(|h| !gone.contains(&h.path.to_lowercase()));
        }
        hits
    }

    /// 桌面监听和索引自己的递归监听都走这里。不在任何已建根下的路径直接忽略。
    /// 同一文件可能同时落在「桌面」和更深层的传送门里，命中的每个根都要改，
    /// 只改 HashMap 里碰到的第一个的话，另一份索引会一直留着改名前的旧路径。
    pub fn note_fs_event(&self, path: &Path) {
        let event_key = norm_key(path);
        let Ok(roots) = self.inner.roots.read() else {
            return;
        };
        let hits: Vec<String> = roots
            .keys()
            .filter(|key| is_under(key, &event_key))
            .cloned()
            .collect();
        drop(roots);
        if hits.is_empty() {
            return;
        }
        for key in &hits {
            self.patch_fs_event(key, path);
        }
        if let Ok(mut dirty) = self.inner.dirty.lock() {
            for key in hits {
                dirty.insert(key);
            }
        }
        let _ = self.inner.wake.send(());
    }

    fn forget_paths(&self, paths: &[String]) {
        let gone: HashSet<String> = paths.iter().map(|p| p.to_lowercase()).collect();
        let Ok(mut roots) = self.inner.roots.write() else {
            return;
        };
        for root in roots.values_mut() {
            root.entries.retain(|e| !gone.contains(&e.path_lower));
        }
    }

    fn cached_portal_key(&self, dir: &str) -> Option<String> {
        let alias = alias_key(Path::new(dir));
        let key = self.inner.portal_keys.lock().ok()?.get(&alias).cloned()?;
        self.has_root(&key).then_some(key)
    }

    fn remember_portal(&self, requested: &Path, key: &str) {
        let alias = alias_key(requested);
        if let Ok(mut map) = self.inner.portal_keys.lock() {
            map.insert(alias, key.to_string());
        }
    }

    /// 监听回调里直接改这一条：新建/改名立刻能搜到，删除立刻消失。
    /// 整根重扫仍在静默之后做，用来补上「新建了一个文件夹、里面的文件还没逐个通知」这类缺口。
    fn patch_fs_event(&self, root_key: &str, path: &Path) {
        let Ok(mut roots) = self.inner.roots.write() else {
            return;
        };
        let Some(root) = roots.get_mut(root_key) else {
            return;
        };
        let plain = strip_verbatim_prefix(path);
        let path_lower = plain.to_string_lossy().to_lowercase();
        root.entries
            .retain(|e| e.path_lower != path_lower && !is_under(&path_lower, &e.path_lower));

        let Ok(meta) = fs::metadata(&plain) else {
            return;
        };
        if metadata_is_hidden(&meta) {
            return;
        }
        let is_dir = meta.is_dir();
        let Some(name) = plain.file_name().map(|n| n.to_string_lossy().to_string()) else {
            return;
        };
        if name.eq_ignore_ascii_case("desktop.ini") || name.starts_with('.') {
            return;
        }
        let rel = path_lower
            .strip_prefix(root_key)
            .unwrap_or("")
            .matches('\\')
            .count();
        if rel == 0 || rel > root.depth {
            return;
        }
        let ext = plain
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if is_dir {
            if root.kind != "portal" {
                return;
            }
        } else if (root.kind == "app" || root.kind == "recent") && ext != "lnk" && ext != "url" {
            return;
        }
        let display = if ext == "lnk" {
            name.trim_end_matches(".lnk")
                .trim_end_matches(".LNK")
                .to_string()
        } else {
            name
        };
        let mut one = Vec::new();
        push_entry(
            &mut one,
            display,
            plain,
            is_dir,
            metadata_modified_secs(&meta),
        );
        if let Some(entry) = one.pop() {
            root.entries.push(entry);
        }
    }

    fn has_root(&self, key: &str) -> bool {
        self.inner
            .roots
            .read()
            .map(|roots| roots.contains_key(key))
            .unwrap_or(false)
    }

    fn wait_fixed(&self) {
        let Ok(mut gate) = self.inner.gate.lock() else {
            return;
        };
        while !gate.fixed_ready {
            let Ok(next) = self.inner.cv.wait(gate) else {
                return;
            };
            gate = next;
        }
    }

    fn build_fixed(&self) {
        for spec in fixed_specs() {
            self.ensure_root(&spec.path, spec.kind, spec.depth, spec.priority);
        }
        if let Ok(mut gate) = self.inner.gate.lock() {
            gate.fixed_ready = true;
            self.inner.cv.notify_all();
        }
        let count = self
            .inner
            .roots
            .read()
            .map(|roots| roots.values().map(|r| r.entries.len()).sum::<usize>())
            .unwrap_or(0);
        crate::diag::log("search", format!("搜索索引就绪：{count} 条"));
    }

    fn ensure_root(&self, path: &Path, kind: &str, depth: usize, priority: u8) {
        let Some(canon) = canonical_dir(path) else {
            return;
        };
        let key = norm_key(&canon);
        self.remember_portal(path, &key);
        {
            let Ok(mut gate) = self.inner.gate.lock() else {
                return;
            };
            if self.has_root(&key) {
                return;
            }
            while gate.building.contains(&key) {
                let Ok(next) = self.inner.cv.wait(gate) else {
                    return;
                };
                gate = next;
                if self.has_root(&key) {
                    return;
                }
            }
            if self.has_root(&key) {
                return;
            }
            gate.building.insert(key.clone());
        }

        let _clear = BuildingGuard {
            index: self,
            key: key.clone(),
        };
        let entries = walk_root(&canon, kind, depth);
        if let Ok(mut roots) = self.inner.roots.write() {
            roots.entry(key).or_insert(BuiltRoot {
                path: canon.clone(),
                kind: kind.to_string(),
                depth,
                priority,
                entries,
            });
        }
        self.watch_path(&canon);
    }

    fn watch_path(&self, path: &Path) {
        let Ok(mut slot) = self.inner.watcher.lock() else {
            return;
        };
        if slot.is_none() {
            let idx = self.clone();
            match RecommendedWatcher::new(
                move |res: notify::Result<notify::Event>| {
                    if let Ok(ev) = res {
                        for p in ev.paths {
                            idx.note_fs_event(&p);
                        }
                    }
                },
                notify::Config::default(),
            ) {
                Ok(watcher) => *slot = Some(watcher),
                Err(err) => {
                    crate::diag::log("search", format!("索引监听未建立：{err}"));
                    return;
                }
            }
        }
        if let Some(watcher) = slot.as_mut() {
            let _ = watcher.watch(path, RecursiveMode::Recursive);
        }
    }

    fn refresh_loop(&self, rx: mpsc::Receiver<()>) {
        loop {
            if rx.recv().is_err() {
                return;
            }
            while rx.recv_timeout(REFRESH_QUIET).is_ok() {}
            self.refresh_dirty();
        }
    }

    fn refresh_dirty(&self) {
        let keys: Vec<String> = match self.inner.dirty.lock() {
            Ok(mut dirty) => dirty.drain().collect(),
            Err(_) => return,
        };
        for key in keys {
            let spec = {
                let Ok(roots) = self.inner.roots.read() else {
                    continue;
                };
                roots
                    .get(&key)
                    .map(|root| (root.path.clone(), root.kind.clone(), root.depth))
            };
            let Some((path, kind, depth)) = spec else {
                continue;
            };
            let entries = walk_root(&path, &kind, depth);
            if let Ok(mut roots) = self.inner.roots.write() {
                if let Some(root) = roots.get_mut(&key) {
                    root.entries = entries;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{fold_v, match_prepared, walk_root, PORTAL_DEPTH};
    use std::fs;
    use std::path::{Path, PathBuf};

    fn tree() -> PathBuf {
        let root = std::env::temp_dir().join("deskaura_search_test");
        let _ = fs::remove_dir_all(&root);
        let sub = root.join("小福星壁纸长成");
        fs::create_dir_all(&sub).unwrap();
        fs::write(sub.join("壁纸1.png"), b"x").unwrap();
        fs::write(root.join("顶层.txt"), b"x").unwrap();
        root
    }

    fn names_matching(root: &Path, q: &str) -> Vec<String> {
        let entries = walk_root(root, "portal", PORTAL_DEPTH);
        let folded = fold_v(q);
        entries
            .into_iter()
            .filter(|e| {
                match_prepared(&e.name_lower, &e.pinyin, &e.initials, q, folded.as_deref())
            })
            .map(|e| e.name)
            .collect()
    }

    #[test]
    fn finds_files_and_folders_in_subfolders() {
        let root = tree();

        let names = names_matching(&root, "壁纸");
        assert!(
            names.iter().any(|n| n == "壁纸1.png"),
            "子文件夹里的文件应当能搜到"
        );
        let entries = walk_root(&root, "portal", PORTAL_DEPTH);
        assert!(
            entries.iter().any(|e| e.name == "壁纸1.png" && !e.is_dir),
            "文件不应当被记成目录"
        );

        let names = names_matching(&root, "小福星");
        assert!(
            names.iter().any(|n| n == "小福星壁纸长成"),
            "子文件夹本身应当能搜到"
        );
        assert!(
            entries.iter().any(|e| e.name == "小福星壁纸长成" && e.is_dir),
            "子文件夹应当记成目录"
        );

        let names = names_matching(&root, "xiaofuxing");
        assert!(
            names.iter().any(|n| n == "小福星壁纸长成"),
            "全拼应当能搜到子文件夹"
        );

        // canonicalize 在 Windows 上会加上 \\?\。索引必须把前缀去掉，
        // 否则搜索结果的图标地址 Shell 解析不了，页面只能显示 emoji。
        let canon = root.canonicalize().unwrap();
        if canon.to_string_lossy().starts_with(r"\\?\") {
            let indexed = walk_root(&canon, "portal", PORTAL_DEPTH);
            assert!(
                indexed.iter().any(|e| e.name == "壁纸1.png"),
                "从扩展路径扫下来仍应有文件"
            );
            assert!(
                indexed.iter().all(|e| !e.path.starts_with(r"\\?\")),
                "索引路径不应保留扩展前缀"
            );
            assert!(
                indexed.iter().all(|e| Path::new(&e.path).exists()),
                "去掉前缀后路径应仍然指向原文件"
            );
        }

        let _ = fs::remove_dir_all(&root);
    }
}
