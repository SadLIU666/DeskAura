//! 桌面空白处右键：由本层接管并**吞掉右键消息**，因此系统原生桌面菜单不会弹出，
//! 桌面只会出现 DeskAura 的菜单（不会再出现两个菜单重叠）。
//! 菜单里的「新建文本文档 / 新建文件夹」由程序自己落盘（commands::create_desktop_item），
//! 不依赖 Explorer 的 shell 新建流程 —— 那条路在我们的覆盖窗口下会报
//! 「文件系统错误 (16389)」。

use crate::models::HitRect;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::{Emitter, WebviewWindow};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetClassNameW, GetCursorPos, GetMessageW, SetWindowsHookExW,
    UnhookWindowsHookEx, WindowFromPoint, HHOOK, MSG, MSLLHOOKSTRUCT, WH_MOUSE_LL,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_RBUTTONDOWN, WM_RBUTTONUP,
};

enum MouseMsg {
    Sync,
    BlankMenu { x: f64, y: f64 },
    CloseMenu,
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
/// 钩子最近一次活着的时刻（毫秒），供 worker 做看门狗
static HOOK_BEAT: AtomicU64 = AtomicU64::new(0);
/// 钩子失效时改由 worker 兜底轮询
static FALLBACK_POLL: AtomicBool = AtomicBool::new(false);
/// 空白桌面右键接管开关（Peek 模式下关闭，交还系统）
static CAPTURE_ENABLED: AtomicBool = AtomicBool::new(true);
/// 本次右键按下是否已吞掉（抬起也要一起吞）
static RIGHT_SUPPRESSED: AtomicBool = AtomicBool::new(false);
/// 上一次判定的「光标是否在 UI 命中区内」
static LAST_OVER_UI: AtomicBool = AtomicBool::new(false);
/// DeskAura 右键菜单是否打开。打开期间任何位置的左键按下都要先关掉菜单
/// （空白桌面是穿透的，WebView 收不到点击，只能由钩子层来收）
static MENU_OPEN: AtomicBool = AtomicBool::new(false);
/// 本次左键按下是否已被吃掉（抬起也一起吞，避免半截点击落到桌面）
static LEFT_SUPPRESSED: AtomicBool = AtomicBool::new(false);

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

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

fn css_coords(pt: &POINT) -> (f64, f64) {
    let scale = f64::from_bits(SCALE_BITS.load(Ordering::Relaxed)).max(0.01);
    (
        (pt.x - POS_X.load(Ordering::Relaxed)) as f64 / scale,
        (pt.y - POS_Y.load(Ordering::Relaxed)) as f64 / scale,
    )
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
    let (rel_x, rel_y) = css_coords(pt);
    match hit_test(ctx, rel_x, rel_y) {
        Some(is_over_ui) => {
            LAST_OVER_UI.store(is_over_ui, Ordering::SeqCst);
            let desired = !is_over_ui;
            if DESIRED_IGNORE.swap(desired, Ordering::SeqCst) != desired {
                notify_worker(ctx);
            }
        }
        // 缓存锁被占用时沿用上次判定，避免钩子回调阻塞
        None => {}
    }
}

/// 光标下是否为系统桌面背景（避免在别的程序窗口上误吞右键）
fn desktop_under_cursor(pt: &POINT) -> bool {
    unsafe {
        let hit = WindowFromPoint(*pt);
        if hit.0.is_null() {
            return false;
        }
        if hit.0 as isize == OWN_HWND.load(Ordering::Relaxed) {
            return false;
        }
        let mut buf = [0u16; 64];
        let len = GetClassNameW(hit, &mut buf);
        if len <= 0 {
            return false;
        }
        let cls = String::from_utf16_lossy(&buf[..len as usize]);
        matches!(
            cls.as_str(),
            "Progman" | "WorkerW" | "SHELLDLL_DefView" | "SysListView32"
        )
    }
}

unsafe extern "system" fn mouse_hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        HOOK_BEAT.store(now_ms(), Ordering::Relaxed);
        if let Some(ctx) = MOUSE_CTX.get() {
            let ms = &*(lparam.0 as *const MSLLHOOKSTRUCT);
            let msg = wparam.0 as u32;

            if msg == WM_MOUSEMOVE {
                handle_move(ctx, &ms.pt);
            } else if msg == WM_LBUTTONDOWN {
                // 菜单打开时，点哪儿都应该先收掉菜单（和系统原生右键菜单一致）
                if MENU_OPEN.load(Ordering::SeqCst) {
                    // 立刻在钩子层自清标记：即使前端异常没回来关菜单，
                    // 也绝不会持续吞左键把桌面点死
                    MENU_OPEN.store(false, Ordering::SeqCst);
                    let _ = ctx.tx.send(MouseMsg::CloseMenu);
                    // 落在空白桌面上就吞掉这一下，避免顺带选中 / 清空桌面图标
                    if desktop_under_cursor(&ms.pt) {
                        LEFT_SUPPRESSED.store(true, Ordering::SeqCst);
                        return LRESULT(1);
                    }
                    LEFT_SUPPRESSED.store(false, Ordering::SeqCst);
                }
            } else if msg == WM_LBUTTONUP {
                if LEFT_SUPPRESSED.swap(false, Ordering::SeqCst) {
                    return LRESULT(1);
                }
            } else if msg == WM_RBUTTONDOWN {
                let (rel_x, rel_y) = css_coords(&ms.pt);
                if let Some(over) = hit_test(ctx, rel_x, rel_y) {
                    LAST_OVER_UI.store(over, Ordering::SeqCst);
                }
                let capture = CAPTURE_ENABLED.load(Ordering::SeqCst)
                    && !ctx.interacting.load(Ordering::SeqCst)
                    && !LAST_OVER_UI.load(Ordering::SeqCst)
                    && APPLIED_IGNORE.load(Ordering::SeqCst)
                    && desktop_under_cursor(&ms.pt);
                if capture {
                    RIGHT_SUPPRESSED.store(true, Ordering::SeqCst);
                    let _ = ctx.tx.send(MouseMsg::BlankMenu { x: rel_x, y: rel_y });
                    // 吞掉按下消息：系统原生桌面菜单不会弹出来
                    return LRESULT(1);
                }
                RIGHT_SUPPRESSED.store(false, Ordering::SeqCst);
            } else if msg == WM_RBUTTONUP {
                if RIGHT_SUPPRESSED.swap(false, Ordering::SeqCst) {
                    return LRESULT(1);
                }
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

/// Peek（顶层呼出）模式下窗口本身可交互，右键交还系统，避免抢掉盒子自己的右键菜单
pub fn set_capture_enabled(enabled: bool) {
    CAPTURE_ENABLED.store(enabled, Ordering::SeqCst);
    if !enabled {
        RIGHT_SUPPRESSED.store(false, Ordering::SeqCst);
    }
}

/// 前端菜单开关时同步给钩子层：打开后钩子会接管一次左键按下用来关菜单
pub fn set_context_menu_open(open: bool) {
    MENU_OPEN.store(open, Ordering::SeqCst);
    if !open {
        LEFT_SUPPRESSED.store(false, Ordering::SeqCst);
    }
}

/// 命中矩形更新后立即按当前光标位置重算穿透状态，
/// 否则鼠标不动时不会再有 WM_MOUSEMOVE，会表现为「点盒子第一下没反应」。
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
    let (tx, rx) = mpsc::channel::<MouseMsg>();

    let _ = MOUSE_CTX.set(MouseCtx { tx, rects, interacting });
    refresh_geometry(&win);

    // worker：应用穿透状态 + 刷新几何缓存 + 转发菜单事件 + 钩子看门狗
    let wwin = win.clone();
    let wapp = app.clone();
    std::thread::spawn(move || {
        if wwin.set_ignore_cursor_events(true).is_ok() {
            APPLIED_IGNORE.store(true, Ordering::SeqCst);
        }
        let mut last_geom_refresh = Instant::now();
        let mut last_beat_check = Instant::now();
        let mut last_seen_beat = HOOK_BEAT.load(Ordering::Relaxed);

        loop {
            let event = rx.recv_timeout(Duration::from_millis(300));

            if last_geom_refresh.elapsed() >= Duration::from_secs(1) {
                last_geom_refresh = Instant::now();
                refresh_geometry(&wwin);
            }

            // 看门狗：2 秒内钩子没有任何事件、但光标确实动过 -> 钩子被系统摘除，
            // 改用本线程轮询兜底，避免窗口卡在非穿透态导致整个桌面点不动。
            if last_beat_check.elapsed() >= Duration::from_secs(2) {
                last_beat_check = Instant::now();
                let beat = HOOK_BEAT.load(Ordering::Relaxed);
                let mut pt = POINT::default();
                let got = unsafe { GetCursorPos(&mut pt) }.is_ok();
                if beat == last_seen_beat && got {
                    FALLBACK_POLL.store(true, Ordering::SeqCst);
                }
                last_seen_beat = beat;
                if FALLBACK_POLL.load(Ordering::SeqCst) && got {
                    if let Some(ctx) = MOUSE_CTX.get() {
                        handle_move(ctx, &pt);
                    }
                }
            }

            match event {
                Ok(MouseMsg::BlankMenu { x, y }) => {
                    let _ = wapp.emit("blank-context-menu", serde_json::json!({ "x": x, "y": y }));
                }
                Ok(MouseMsg::CloseMenu) => {
                    let _ = wapp.emit("close-context-menu", serde_json::json!({}));
                }
                _ => {}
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
            HOOK_BEAT.store(now_ms(), Ordering::Relaxed);
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, HWND::default(), 0, 0).as_bool() {}
        }
    });
}
