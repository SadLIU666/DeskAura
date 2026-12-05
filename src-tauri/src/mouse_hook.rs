//! 事件驱动的鼠标穿透层：WH_MOUSE_LL 低级钩子替代 24ms GetCursorPos 轮询，
//! 空闲时零 CPU 占用。钩子回调内只做纯计算（原子量 + try_lock），
//! 所有 Tauri 调用（set_ignore_cursor_events / emit）统一由 worker 线程执行。

use crate::desktop::is_desktop_surface_point;
use crate::models::HitRect;
use serde_json::json;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, WebviewWindow};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetMessageW, SetWindowsHookExW, UnhookWindowsHookEx, HHOOK, MSG,
    MSLLHOOKSTRUCT, WH_MOUSE_LL, WM_MOUSEMOVE, WM_RBUTTONDOWN, WM_RBUTTONUP,
};

enum MouseMsg {
    Sync,
    BlankMenu { rel_x: f64, rel_y: f64 },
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
static RIGHT_DOWN: AtomicBool = AtomicBool::new(false);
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

fn handle_right_down(ctx: &MouseCtx, pt: &POINT) {
    if RIGHT_DOWN.swap(true, Ordering::SeqCst) {
        return;
    }
    if ctx.interacting.load(Ordering::SeqCst) {
        return;
    }
    let scale = f64::from_bits(SCALE_BITS.load(Ordering::Relaxed)).max(0.01);
    let rel_x = (pt.x - POS_X.load(Ordering::Relaxed)) as f64 / scale;
    let rel_y = (pt.y - POS_Y.load(Ordering::Relaxed)) as f64 / scale;
    if hit_test(ctx, rel_x, rel_y) != Some(false) {
        return;
    }
    let own = HWND(OWN_HWND.load(Ordering::Relaxed) as *mut _);
    if is_desktop_surface_point(*pt, own) {
        let _ = ctx.tx.send(MouseMsg::BlankMenu { rel_x, rel_y });
    }
}

unsafe extern "system" fn mouse_hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        if let Some(ctx) = MOUSE_CTX.get() {
            let ms = &*(lparam.0 as *const MSLLHOOKSTRUCT);
            match wparam.0 as u32 {
                WM_MOUSEMOVE => handle_move(ctx, &ms.pt),
                WM_RBUTTONDOWN => handle_right_down(ctx, &ms.pt),
                WM_RBUTTONUP => {
                    RIGHT_DOWN.store(false, Ordering::SeqCst);
                }
                _ => {}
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

pub fn spawn_mouse_layer(
    app: AppHandle,
    win: WebviewWindow,
    rects: Arc<Mutex<Vec<HitRect>>>,
    interacting: Arc<AtomicBool>,
) {
    let (tx, rx) = mpsc::channel::<MouseMsg>();

    let _ = MOUSE_CTX.set(MouseCtx { tx, rects, interacting });
    refresh_geometry(&win);

    // worker：执行所有 Tauri 调用 + 定期刷新几何缓存（节流 1 秒）
    let wwin = win.clone();
    let wapp = app.clone();
    std::thread::spawn(move || {
        if wwin.set_ignore_cursor_events(true).is_ok() {
            APPLIED_IGNORE.store(true, Ordering::SeqCst);
        }
        let mut last_geom_refresh = Instant::now();
        while let Ok(msg) = rx.recv() {
            if let MouseMsg::BlankMenu { rel_x, rel_y } = msg {
                let _ = wapp.emit("blank-context-menu", json!({ "x": rel_x, "y": rel_y }));
            }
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
