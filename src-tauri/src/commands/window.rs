//! 窗口层级、鼠标穿透命中区、托盘 / 窗口开关相关的 Tauri 命令。

use crate::desktop::{
    native_desktop_icons_actually_visible, persist_icons_hidden_flag,
    set_native_desktop_icons_visible, set_window_peek_mode, show_native_desktop_context_menu,
};
use crate::models::{AppState, HitRect};
use std::sync::atomic::Ordering;
use tauri::{Manager, State};
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

#[tauri::command]
pub fn set_peek_mode(window: tauri::WebviewWindow, peek: bool, state: State<AppState>) {
    state.is_peeking.store(peek, Ordering::SeqCst);
    crate::diag::log(
        "peek",
        if peek {
            "进入顶部呼出"
        } else {
            "退出顶部呼出"
        },
    );
    if peek {
        if let Ok(mut guard) = state.rects.lock() {
            guard.clear();
        }
    }
    if let Ok(raw_hwnd) = window.hwnd() {
        set_window_peek_mode(HWND(raw_hwnd.0), peek);
    }
    // 立即按新状态重算穿透：进入 Peek 后命中区被清空，若不马上切回可点，
    // 鼠标一动整窗就会变透明，盒子/菜单都点不动。
    crate::mouse_hook::force_recheck();
    if peek {
        let _ = window.set_focus();
    }
}

/// 弹窗（新建/修改/重命名/DIY 面板）打开期间把主窗口临时置顶。
/// 主窗口平时贴在桌面层（HWND_BOTTOM），弹窗画在它里面会被任何前台应用窗口盖住。
/// 复用 peek 的窗口样式切换，但不碰 peek 状态机（is_peeking 原子量与命中区），
/// 关闭弹窗时由前端传 enable=false 还原贴底。
#[tauri::command]
pub fn set_modal_foreground(window: tauri::WebviewWindow, enable: bool, state: State<AppState>) {
    state.modal_foreground.store(enable, Ordering::SeqCst);
    // 系统对话框开着时不能让位失效，否则对话框又被压回去
    let topmost = enable && !state.system_dialog_open.load(Ordering::SeqCst);
    if let Ok(raw_hwnd) = window.hwnd() {
        set_window_peek_mode(HWND(raw_hwnd.0), topmost);
    }
}

/// 顶层呼出（Peek）模式下窗口盖在桌面上、鼠标不穿透，空白处的右键必须
/// 由我们显式转交给 Explorer 的桌面视图，用户才能看到系统自带右键菜单。
/// 坐标直接用光标物理坐标，避免多显示器 / DPI 缩放换算出错。
#[tauri::command]
pub fn show_native_desktop_menu_at_cursor() -> bool {
    let mut pt = POINT::default();
    if unsafe { GetCursorPos(&mut pt) }.is_err() {
        return false;
    }
    show_native_desktop_context_menu(pt.x, pt.y)
}

#[tauri::command]
pub fn toggle_native_desktop_icons(hide: bool, state: State<AppState>) -> bool {
    state.desktop_icons_hidden.store(hide, Ordering::SeqCst);
    persist_icons_hidden_flag(hide);
    set_native_desktop_icons_visible(!hide);
    hide
}

#[tauri::command]
pub fn get_native_desktop_icons_hidden(state: State<AppState>) -> bool {
    if state.desktop_icons_hidden.load(Ordering::SeqCst) {
        !native_desktop_icons_actually_visible()
    } else {
        false
    }
}

#[tauri::command]
pub fn set_interacting(active: bool, state: State<AppState>) {
    state.is_interacting.store(active, Ordering::SeqCst);
    crate::diag::log(
        "modal",
        if active {
            "弹窗打开"
        } else {
            "弹窗关闭"
        },
    );
    // 弹窗打开时立刻整窗可点，关闭时按命中区恢复穿透。
    // 只改标志位的话要等下一次鼠标移动才生效，弹窗按钮可能第一下点不动。
    if active {
        crate::mouse_hook::force_interactive();
    } else {
        crate::mouse_hook::force_recheck();
    }
}

#[tauri::command]
pub fn update_hit_rects(rects: Vec<HitRect>, state: State<AppState>) {
    if state.is_peeking.load(Ordering::SeqCst) {
        return;
    }
    if let Ok(mut guard) = state.rects.lock() {
        *guard = rects;
    }
    // 矩形变了，立刻按当前光标位置重算一次穿透，避免「鼠标没动导致第一击落空」
    crate::mouse_hook::force_recheck();
}

/// 前端打开 / 关闭右键菜单时同步给钩子层。
/// rect 是菜单在 CSS 坐标下的 [x, y, w, h]：钩子只对矩形之外的左键
/// 做「收菜单」，落在菜单内的点击必须原样放行，否则 WebView 的
/// mouseup / click 会因为菜单被提前隐藏而丢失。
#[tauri::command]
pub fn set_context_menu_open(open: bool, rect: Option<Vec<f64>>) {
    crate::mouse_hook::set_context_menu_open(open, rect);
}

#[tauri::command]
pub fn focus_window(window: tauri::WebviewWindow) {
    let _ = window.set_focus();
}

#[tauri::command]
pub fn quit_app(app: tauri::AppHandle) {
    persist_icons_hidden_flag(false);
    set_native_desktop_icons_visible(true);
    app.exit(0);
}

#[tauri::command]
pub fn open_settings_window(app: tauri::AppHandle) {
    if let Some(win) = app.get_webview_window("settings") {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
    }
}

#[tauri::command]
pub fn set_auto_organize(enable: bool, state: State<AppState>) -> bool {
    state.auto_organize.store(enable, Ordering::SeqCst);
    enable
}

#[tauri::command]
pub fn get_auto_organize(state: State<AppState>) -> bool {
    state.auto_organize.load(Ordering::SeqCst)
}

#[tauri::command]
pub fn get_app_version(app: tauri::AppHandle) -> String {
    app.package_info().version.to_string()
}
