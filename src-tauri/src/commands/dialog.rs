//! 系统文件对话框与弹窗期间的窗口让位守卫。

use crate::desktop::set_window_peek_mode;
use crate::models::AppState;
use std::ffi::c_void;
use std::fs;
use std::sync::atomic::Ordering;
use tauri::{Manager, State};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::Shell::{
    FileOpenDialog, IFileOpenDialog, FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
};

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
    state.modal_foreground.load(Ordering::SeqCst)
        && !state.system_dialog_open.load(Ordering::SeqCst)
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
