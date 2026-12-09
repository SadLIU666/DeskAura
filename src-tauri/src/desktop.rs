use std::fs;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use tauri::{PhysicalPosition, PhysicalSize, WebviewWindow};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO,
};
use windows::Win32::System::Threading::{
    OpenProcess, WaitForSingleObject, INFINITE, PROCESS_SYNCHRONIZE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowExW, FindWindowW, GetSystemMetrics, GetWindowLongPtrW, IsIconic,
    IsWindowVisible, SendMessageTimeoutW, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos,
    ShowWindow, SystemParametersInfoW, GWL_EXSTYLE, HWND_BOTTOM, HWND_TOPMOST, SMTO_ABORTIFHUNG,
    SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SPI_GETWORKAREA,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_HIDE, SW_RESTORE, SW_SHOW,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, WM_COMMAND, WM_CONTEXTMENU, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW,
};

static GUARD_CHILD_PID: AtomicU32 = AtomicU32::new(0);

/// Explorer「显示/隐藏桌面图标」菜单项的命令 ID（桌面视图的 WM_COMMAND）
const TOGGLE_DESKTOP_ICONS_CMD: usize = 0x7402;

fn state_marker_path() -> PathBuf {
    let base = dirs::cache_dir().unwrap_or_else(|| PathBuf::from("."));
    let dir = base.join("DeskAura");
    let _ = fs::create_dir_all(&dir);
    dir.join("desktop_icons_state.flag")
}

pub fn persist_icons_hidden_flag(hidden: bool) {
    let path = state_marker_path();
    if hidden {
        let _ = fs::write(&path, "1");
        spawn_watchdog_if_needed();
    } else {
        let _ = fs::remove_file(&path);
    }
}

/// 启动时检测上次是否因强杀/崩溃导致桌面图标仍被隐藏，若是则自动恢复
pub fn recover_if_dirty_shutdown() -> bool {
    let path = state_marker_path();
    if path.exists() {
        let _ = fs::remove_file(&path);
        set_native_desktop_icons_visible(true);
        return true;
    }
    false
}

/// 轻量看门狗子进程模式：等待父进程退出（含任务管理器强杀）后立即恢复桌面图标
pub fn run_watchdog_if_requested() -> bool {
    let args: Vec<String> = std::env::args().collect();
    if let Some(pos) = args.iter().position(|a| a == "--guard-pid") {
        if let Some(pid_str) = args.get(pos + 1) {
            if let Ok(pid) = pid_str.parse::<u32>() {
                unsafe {
                    if let Ok(handle) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
                        let _ = WaitForSingleObject(handle, INFINITE);
                        if state_marker_path().exists() {
                            let _ = fs::remove_file(state_marker_path());
                            set_native_desktop_icons_visible(true);
                        }
                    }
                }
            }
        }
        return true;
    }
    false
}

fn spawn_watchdog_if_needed() {
    let existing = GUARD_CHILD_PID.load(Ordering::SeqCst);
    if existing != 0 {
        return;
    }
    if let Ok(exe) = std::env::current_exe() {
        let my_pid = std::process::id().to_string();
        let child = Command::new(exe)
            .args(["--guard-pid", &my_pid])
            // 调试版是控制台子系统程序：不加这个标志，看门狗子进程会自己开一个黑窗口
            // （历史上「每次开机弹终端」就是这么来的，正式版无感）
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .spawn();
        if let Ok(child) = child {
            GUARD_CHILD_PID.store(child.id(), Ordering::SeqCst);
        }
    }
}

unsafe extern "system" fn find_shelldll_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    if let Ok(view) = FindWindowExW(
        hwnd,
        HWND::default(),
        w!("SHELLDLL_DefView"),
        PCWSTR::null(),
    ) {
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
            if let Ok(view) = FindWindowExW(
                progman,
                HWND::default(),
                w!("SHELLDLL_DefView"),
                PCWSTR::null(),
            ) {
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
        FindWindowExW(
            def_view,
            HWND::default(),
            w!("SysListView32"),
            PCWSTR::null(),
        )
        .unwrap_or_default()
    }
}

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

/// 显隐系统原生桌面图标。
///
/// **必须走 Explorer 自己的命令**（给 SHELLDLL_DefView 发 WM_COMMAND 0x7402），
/// 而不是直接 ShowWindow(SW_HIDE) 把图标列表窗口藏起来：
/// 后者会让 shell 的「新建」找不到可用的桌面视图，用户在桌面右键新建文件时
/// 会收到「文件系统错误 (16389)」。用官方命令时 Explorer 自己知道图标是隐藏的，
/// 右键「新建」仍然正常工作。ShowWindow 只作为命令失效时的兜底。
pub fn set_native_desktop_icons_visible(visible: bool) {
    unsafe {
        let def_view = find_shell_view();
        if def_view.0.is_null() {
            return;
        }

        // 只在状态不一致时才发命令（0x7402 是「切换」，重复发会来回翻）
        if native_desktop_icons_actually_visible() != visible {
            let mut ok = false;
            let _ = SendMessageTimeoutW(
                def_view,
                WM_COMMAND,
                WPARAM(TOGGLE_DESKTOP_ICONS_CMD),
                LPARAM(0),
                SMTO_ABORTIFHUNG,
                1200,
                Some(&mut ok as *mut _ as *mut usize),
            );
            // 给 Explorer 一点时间处理
            std::thread::sleep(std::time::Duration::from_millis(120));
            if native_desktop_icons_actually_visible() == visible {
                return;
            }
        }

        // 兜底：直接操作窗口（少数被第三方 shell 接管的情况）
        let lv = find_list_view(def_view);
        if !lv.0.is_null() {
            let _ = ShowWindow(lv, if visible { SW_SHOW } else { SW_HIDE });
            return;
        }
        let _ = ShowWindow(def_view, if visible { SW_SHOW } else { SW_HIDE });
    }
}

/// 在顶层呼出模式下，把空白处右键显式交给 Explorer 的桌面视图。
/// 普通桌面模式不会经过这里：鼠标穿透后右键本就由 Explorer 直接接收。
pub fn show_native_desktop_context_menu(screen_x: i32, screen_y: i32) -> bool {
    unsafe {
        let view = find_shell_view();
        if view.0.is_null() {
            return false;
        }
        let list = find_list_view(view);
        let target = if list.0.is_null() { view } else { list };
        let packed = ((screen_y as u16 as usize) << 16) | screen_x as u16 as usize;
        let mut result = 0usize;
        let sent = SendMessageTimeoutW(
            target,
            WM_CONTEXTMENU,
            WPARAM(target.0 as usize),
            LPARAM(packed as isize),
            SMTO_ABORTIFHUNG,
            1500,
            Some(&mut result as *mut _),
        );
        sent.0 != 0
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

/// 仅使用 WS_EX_TOOLWINDOW + WS_EX_NOACTIVATE + HWND_BOTTOM 贴底，避免跨进程 GWLP_HWNDPARENT 导致输入队列阻塞
pub fn configure_desktop_layer(hwnd: HWND) {
    unsafe {
        let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let new_style = ex_style | (WS_EX_TOOLWINDOW.0 as isize) | (WS_EX_NOACTIVATE.0 as isize);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, new_style);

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

/// 防止 Win+D 显示桌面或壁纸重建后窗口被最小化或脱离底层
pub fn ensure_desktop_layer_zorder(hwnd: HWND, is_peeking: bool) {
    if is_peeking || hwnd.0.is_null() {
        return;
    }
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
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

/// 枚举所有显示器的工作区（去掉各自任务栏后的可用区域）
unsafe extern "system" fn collect_work_area_proc(
    hmonitor: HMONITOR,
    _hdc: HDC,
    _lprc: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    let out = lparam.0 as *mut Vec<RECT>;
    if out.is_null() {
        return BOOL(1);
    }
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if GetMonitorInfoW(hmonitor, &mut mi).as_bool() {
        (*out).push(mi.rcWork);
    }
    BOOL(1)
}

/// 所有显示器工作区的并集。
///
/// 多屏时不能只取「窗口所在那一台」的工作区：窗口铺满整块虚拟屏幕，
/// 副屏可能更高、任务栏也可能停在另一台屏上，只按单屏夹取会把副屏底部裁掉。
/// 取并集后只有「每台屏都让出这一条」时才真的收窄窗口。
fn union_work_area() -> Option<RECT> {
    let mut rects: Vec<RECT> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(
            HDC::default(),
            None,
            Some(collect_work_area_proc),
            LPARAM(&mut rects as *mut Vec<RECT> as isize),
        );
    }
    let mut iter = rects.into_iter();
    let mut union = iter.next()?;
    for r in iter {
        union.left = union.left.min(r.left);
        union.top = union.top.min(r.top);
        union.right = union.right.max(r.right);
        union.bottom = union.bottom.max(r.bottom);
    }
    Some(union)
}

pub fn apply_virtual_screen_bounds(window: &WebviewWindow) {
    unsafe {
        let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN);

        let mut work = RECT::default();
        let mut has_work = SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some(&mut work as *mut _ as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_ok();

        if let Some(union) = union_work_area() {
            work = union;
            has_work = true;
        }

        if vw > 0 && vh > 0 {
            let top = if has_work && work.top > vy {
                work.top
            } else {
                vy
            };
            let bottom = if has_work && work.bottom < vy + vh {
                work.bottom
            } else {
                vy + vh
            };
            let _ = window.set_position(PhysicalPosition::new(vx, top));
            let _ = window.set_size(PhysicalSize::new(vw as u32, (bottom - top).max(400) as u32));
        }
    }
}

/// 仅当虚拟屏幕度量发生变化（改分辨率 / 插拔显示器）时才重设窗口，避免无谓的位置写入
pub fn ensure_window_matches_virtual_screen(
    window: &WebviewWindow,
    last_bounds: &mut (i32, i32, u32, u32),
) {
    unsafe {
        let cur = (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN).max(0) as u32,
            GetSystemMetrics(SM_CYVIRTUALSCREEN).max(0) as u32,
        );
        if cur.2 == 0 || cur.3 == 0 {
            return;
        }
        if *last_bounds != cur {
            *last_bounds = cur;
            apply_virtual_screen_bounds(window);
        }
    }
}
