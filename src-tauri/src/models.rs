use crate::search_index::SearchIndex;
use notify::RecommendedWatcher;
use serde::{Deserialize, Serialize};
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
    /// 图标地址（icon:// 自定义协议）。图标本体由后端按需读盘 / 抽取并落盘缓存，
    /// 页面里只留一个短字符串 —— 旧版把 base64 塞进来，几十张原图就是 150MB 的 JS 堆
    pub icon_data: Option<String>,
}

#[derive(Deserialize, Clone, Debug)]
pub struct HitRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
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
    /// 允许通过 icon:// 协议抽图标的目录：只有扫过的目录才放行，
    /// 否则前端能拿任意路径来探测文件是否存在
    pub allowed_icon_roots: Mutex<Vec<PathBuf>>,
    /// 命令面板索引：开始菜单 / 最近使用 / 传送门在内存里，按键不再扫盘
    pub search_index: SearchIndex,
    /// 图标地址的「代」：点「清理图标缓存」时 +1，地址跟着变，浏览器才会丢掉旧图重新请求
    pub icon_gen: AtomicU64,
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
