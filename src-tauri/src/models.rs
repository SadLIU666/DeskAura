use notify::RecommendedWatcher;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::{Arc, Mutex};

#[derive(Serialize)]
pub struct DesktopItem {
    pub name: String,
    pub path: String,
    pub ext: String,
    pub is_dir: bool,
    pub modified: u64,
    pub icon_data: Option<String>,
    /// 前端已经持有该路径同一修改时间的图标：此时 icon_data 为空，前端用本地缓存补齐，
    /// 避免桌面上任何一个文件变动就把全部 base64 图标重发一遍（几 MB 的 IPC）
    pub icon_unchanged: bool,
}

#[derive(Deserialize, Clone, Debug)]
pub struct HitRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct IconCacheEntry {
    pub data: String,
    pub touched: u64,
    pub modified: u64,
}

#[derive(Serialize)]
pub struct ScanResult {
    pub items: Vec<DesktopItem>,
    pub signature: String,
    pub unchanged: bool,
}

#[derive(Serialize)]
pub struct UpdateInfo {
    pub available: bool,
    pub current_version: String,
    pub new_version: Option<String>,
    pub notes: Option<String>,
}

pub struct AppState {
    pub rects: Arc<Mutex<Vec<HitRect>>>,
    pub is_interacting: Arc<AtomicBool>,
    pub is_peeking: Arc<AtomicBool>,
    pub icon_cache: Mutex<HashMap<String, IconCacheEntry>>,
    pub cache_file: PathBuf,
    pub cache_seq: AtomicU64,
    pub watcher: Mutex<Option<RecommendedWatcher>>,
    pub watched_paths: Mutex<Vec<PathBuf>>,
    pub desktop_icons_hidden: Arc<AtomicBool>,
    pub auto_organize: Arc<AtomicBool>,
    /// 弹窗打开期间主窗口被临时置顶；此时贴底校准必须让路，否则弹窗会被前台窗口盖住
    pub modal_foreground: Arc<AtomicBool>,
    /// 系统对话框（选择文件夹 / 导入配置）正在前台：对话框是普通层级窗口，
    /// 期间必须让主窗口退回桌面层，否则会被置顶的主窗口压住并吞掉全部点击
    pub system_dialog_open: Arc<AtomicBool>,
}

#[derive(Serialize, Clone, Debug)]
pub struct WallpaperTint {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub luminance: f32,
}
