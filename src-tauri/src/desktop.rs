use tauri::{PhysicalPosition, PhysicalSize, WebviewWindow};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{BOOL, HWND, LPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowExW, FindWindowW, GetSystemMetrics, GetWindowLongPtrW,
    IsWindowVisible, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, ShowWindow,
    GWLP_HWNDPARENT, GWL_EXSTYLE, HWND_BOTTOM, HWND_TOPMOST, SM_CXVIRTUALSCREEN,
    SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SW_HIDE, SW_SHOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};

unsafe extern "system" fn find_shelldll_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    if let Ok(view) = FindWindowExW(hwnd, HWND::default(), w!("SHELLDLL_DefView"), PCWSTR::null()) {
        if !view.0.is_null() {
            let target = lparam.0 as *mut HWND;
            *target = view;
            return BOOL(0);
        }
    }
    BOOL(1)
}

fn find_shell_view() -> HWND {
    unsafe {
        let mut def_view = HWND::default();
        if let Ok(progman) = FindWindowW(w!("Progman"), PCWSTR::null()) {
            if let Ok(view) =
                FindWindowExW(progman, HWND::default(), w!("SHELLDLL_DefView"), PCWSTR::null())
            {
                def_view = view;
            }
        }
        if def_view.0.is_null() {
            let _ = EnumWindows(
                Some(find_shelldll_proc),
                LPARAM(&mut def_view as *mut HWND as isize),
            );
        }
        def_view
    }
}

fn find_list_view(def_view: HWND) -> HWND {
    unsafe {
        FindWindowExW(def_view, HWND::default(), w!("SysListView32"), PCWSTR::null())
            .unwrap_or_default()
    }
}

/// 回读 Windows 原生图标的实际可见状态，用于校准内部标记。
pub fn native_desktop_icons_actually_visible() -> bool {
    unsafe {
        let view = find_shell_view();
        if view.0.is_null() {
            return true;
        }
        let lv = find_list_view(view);
        if !lv.0.is_null() {
            return IsWindowVisible(lv).as_bool();
        }
        IsWindowVisible(view).as_bool()
    }
}

pub fn set_native_desktop_icons_visible(visible: bool) {
    unsafe {
        let def_view = find_shell_view();
        if def_view.0.is_null() {
            return;
        }
        let _ = ShowWindow(def_view, SW_SHOW);
        let lv = find_list_view(def_view);
        if !lv.0.is_null() {
            let _ = ShowWindow(lv, if visible { SW_SHOW } else { SW_HIDE });
            return;
        }
        let _ = ShowWindow(def_view, if visible { SW_SHOW } else { SW_HIDE });
    }
}

pub fn set_window_peek_mode(hwnd: HWND, peek: bool) {
    unsafe {
        if peek {
            let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex_style & !(WS_EX_NOACTIVATE.0 as isize));
            let _ = SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
            let _ = SetForegroundWindow(hwnd);
        } else {
            let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            SetWindowLongPtrW(
                hwnd,
                GWL_EXSTYLE,
                ex_style | (WS_EX_TOOLWINDOW.0 as isize) | (WS_EX_NOACTIVATE.0 as isize),
            );
            let _ = SetWindowPos(
                hwnd,
                HWND_BOTTOM,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }
}

pub fn configure_desktop_layer(hwnd: HWND) {
    unsafe {
        let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let new_style = ex_style | (WS_EX_TOOLWINDOW.0 as isize) | (WS_EX_NOACTIVATE.0 as isize);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, new_style);

        if let Ok(progman) = FindWindowW(w!("Progman"), PCWSTR::null()) {
            if !progman.0.is_null() {
                SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, progman.0 as isize);
            }
        }

        let _ = SetWindowPos(
            hwnd,
            HWND_BOTTOM,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

pub fn apply_virtual_screen_bounds(window: &WebviewWindow) {
    unsafe {
        let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN);
        if vw > 0 && vh > 0 {
            let scale = window.scale_factor().unwrap_or(1.0);
            let taskbar_reserve = (48.0 * scale) as i32;
            let _ = window.set_position(PhysicalPosition::new(vx, vy));
            let _ = window.set_size(PhysicalSize::new(
                vw as u32,
                (vh - taskbar_reserve).max(400) as u32,
            ));
        }
    }
}
