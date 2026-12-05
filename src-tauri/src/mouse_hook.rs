//! 事件驱动的鼠标穿透层：WH_MOUSE_LL 低级钩子替代 24ms GetCursorPos 轮询，
//! 空闲时零 CPU 占用。钩子回调内只做纯计算（原子量 + try_lock），
//! 所有 Tauri 调用（set_ignore_cursor_events）统一由 worker 线程执行。
//!
//! 注意：空白桌面右键**不再由本程序接管**，直接放行给系统桌面，
//! 避免出现「系统右键菜单 + DeskAura 右键菜单」两个菜单叠加。

use crate::models::HitRect;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::WebviewWindow;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetCursorPos, GetMessageW, SetWindowsHookExW, UnhookWindowsHookEx, HHOOK, MSG,
    MSLLHOOKSTRUCT, WH_MOUSE_LL, WM_MOUSEMOVE,
};

enum MouseMsg {
    Sync,
}

struct MouseCtx {
    tx: mpsc::Sender<MouseMsg>,
    rects: Arc<Mutex<Vec<HitRect>>>,
    interacting: Arc<AtomicBool>,
}

static MOUSE_CTX: OnceLock<MouseCtx> = OnceLock::new();
/// 钩子计算出的期望穿透状态
static DESIRED_IGNORE: AtomicBool = AtomicBool::new(true);
/// worker 实际应用到窗口的状态
static APPLIED_IGNORE: AtomicBool = AtomicBool::new(true);
/// 窗口几何缓存（钩子内无锁读取，worker 定期刷新）
static SCALE_BITS: AtomicU64 = AtomicU64::new(0);
static POS_X: AtomicI32 = AtomicI32::new(0);
static POS_Y: AtomicI32 = AtomicI32::new(0);
static OWN_HWND: AtomicIsize = AtomicIsize::new(0);
static HOOK_HANDLE: AtomicIsize = AtomicIsize::new(0);

fn refresh_geometry(win: &WebviewWindow) {
    if let Ok(raw) = win.hwnd() {
        OWN_HWND.store(raw.0 as isize, Ordering::Relaxed);
    }
    if let Ok(s) = win.scale_factor() {
        SCALE_BITS.store(s.to_bits(), Ordering::Relaxed);
    }
    if let Ok(pos) = win.outer_position() {
        POS_X.store(pos.x, Ordering::Relaxed);
        POS_Y.store(pos.y, Ordering::Relaxed);
    }
}

fn notify_worker(ctx: &MouseCtx) {
    let _ = ctx.tx.send(MouseMsg::Sync);
}

fn hit_test(ctx: &MouseCtx, rel_x: f64, rel_y: f64) -> Option<bool> {
    ctx.rects.try_lock().ok().map(|rects| {
        rects
            .iter()
            .any(|r| rel_x >= r.x && rel_x <= r.x + r.width && rel_y >= r.y && rel_y <= r.y + r.height)
    })
}

fn handle_move(ctx: &MouseCtx, pt: &POINT) {
    if ctx.interacting.load(Ordering::SeqCst) {
        if DESIRED_IGNORE.swap(false, Ordering::SeqCst) {
            notify_worker(ctx);
        }
        return;
    }
    let scale = f64::from_bits(SCALE_BITS.load(Ordering::Relaxed)).max(0.01);
    let rel_x = (pt.x - POS_X.load(Ordering::Relaxed)) as f64 / scale;
    let rel_y = (pt.y - POS_Y.load(Ordering::Relaxed)) as f64 / scale;
    match hit_test(ctx, rel_x, rel_y) {
        Some(is_over_ui) => {
            let desired = !is_over_ui;
            if DESIRED_IGNORE.swap(desired, Ordering::SeqCst) != desired {
                notify_worker(ctx);
            }
        }
        // 缓存锁被占用时沿用上次判定，避免钩子回调阻塞
        None => {}
    }
}

unsafe extern "system" fn mouse_hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        if let Some(ctx) = MOUSE_CTX.get() {
            let ms = &*(lparam.0 as *const MSLLHOOKSTRUCT);
            if wparam.0 as u32 == WM_MOUSEMOVE {
                handle_move(ctx, &ms.pt);
            }
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}

pub fn unhook_mouse_hook() {
    let h = HOOK_HANDLE.swap(0, Ordering::SeqCst);
    if h != 0 {
        unsafe {
            let _ = UnhookWindowsHookEx(HHOOK(h as *mut _));
        }
    }
}

/// 命中矩形更新后（渲染 / 滚动 / 盒子移动完成）立即按当前光标位置重算穿透状态。
/// 否则鼠标停在原地不动时不会再有 WM_MOUSEMOVE，窗口会保持旧的穿透判定，
/// 表现就是「点盒子里的东西第一下没反应」。
pub fn force_recheck() {
    let Some(ctx) = MOUSE_CTX.get() else { return };
    let mut pt = POINT::default();
    if unsafe { GetCursorPos(&mut pt) }.is_err() {
        return;
    }
    handle_move(ctx, &pt);
}

pub fn spawn_mouse_layer(
    app: tauri::AppHandle,
    win: WebviewWindow,
    rects: Arc<Mutex<Vec<HitRect>>>,
    interacting: Arc<AtomicBool>,
) {
    let _ = app;
    let (tx, rx) = mpsc::channel::<MouseMsg>();

    let _ = MOUSE_CTX.set(MouseCtx { tx, rects, interacting });
    refresh_geometry(&win);

    // worker：执行所有 Tauri 调用 + 定期刷新几何缓存（节流 1 秒）
    let wwin = win.clone();
    std::thread::spawn(move || {
        if wwin.set_ignore_cursor_events(true).is_ok() {
            APPLIED_IGNORE.store(true, Ordering::SeqCst);
        }
        let mut last_geom_refresh = Instant::now();
        while rx.recv().is_ok() {
            if last_geom_refresh.elapsed() >= Duration::from_secs(1) {
                last_geom_refresh = Instant::now();
                refresh_geometry(&wwin);
            }
            let desired = DESIRED_IGNORE.load(Ordering::SeqCst);
            if desired != APPLIED_IGNORE.load(Ordering::SeqCst) {
                if wwin.set_ignore_cursor_events(desired).is_ok() {
                    APPLIED_IGNORE.store(desired, Ordering::SeqCst);
                }
            }
        }
    });

    // 钩子线程：LL 钩子回调依赖安装线程的消息泵
    std::thread::spawn(move || unsafe {
        if let Ok(h) = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook_proc), HINSTANCE::default(), 0) {
            HOOK_HANDLE.store(h.0 as isize, Ordering::SeqCst);
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, HWND::default(), 0, 0).as_bool() {}
        }
    });
}
