//! Tauri 命令按职责拆分（窗口 / 扫描 / 文件 / 系统 / 对话框 / 自启动）。
//!
//! 各子模块的公开命令统一 re-export 到 `crate::commands`，因此 `main.rs` 里的
//! `commands::xxx` 调用路径保持不变。

mod autostart;
mod dialog;
mod files;
mod scan;
mod system;
mod window;

pub use autostart::*;
pub use dialog::*;
pub use files::*;
pub use scan::*;
pub use system::*;
pub use window::*;
