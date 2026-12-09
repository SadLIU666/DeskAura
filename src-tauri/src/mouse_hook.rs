//! 桌面鼠标穿透与 DeskAura 自有菜单的关闭处理。
//!
//! 空白桌面和 Windows 原生图标的右键消息一律不拦截，直接交给 Explorer，
//! 因而弹出的始终是系统自带菜单。DeskAura 自定义菜单只绑定盒子内的元素。

use crate::models::HitRect;
use crate::util::now_ms;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::{Emitter, WebviewWindow};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetClassNameW, GetCursorPos, GetMessageW, SetWindowsHookExW,
    UnhookWindowsHookEx, WindowFromPoint, HHOOK, MSG, MSLLHOOKSTRUCT, WH_MOUSE_LL, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE,
};

enum MouseMsg {
    Sync,
    CloseMenu,
}

struct MouseCtx {
    tx: mpsc::Sender<MouseMsg>,
    rects: Arc<Mutex<Vec<HitRect>>>,
    interacting: Arc<AtomicBool>,
    peeking: Arc<AtomicBool>,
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
/// DeskAura 右键菜单是否打开。打开期间任何位置的左键按下都要先关掉菜单
/// （空白桌面是穿透的，WebView 收不到点击，只能由钩子层来收）
static MENU_OPEN: AtomicBool = AtomicBool::new(false);
/// 本次左键按下是否已被吃掉（抬起也一起吞，避免半截点击落到桌面）
static LEFT_SUPPRESSED: AtomicBool = AtomicBool::new(false);
/// 自定义菜单在 CSS 坐标下的矩形；宽高为 0 表示没有菜单
static MENU_X: AtomicI32 = AtomicI32::new(0);
static MENU_Y: AtomicI32 = AtomicI32::new(0);
static MENU_W: AtomicI32 = AtomicI32::new(0);
static MENU_H: AtomicI32 = AtomicI32::new(0);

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
        rects.iter().any(|r| {
            rel_x >= r.x && rel_x <= r.x + r.width && rel_y >= r.y && rel_y <= r.y + r.height
        })
    })
}

fn handle_move(ctx: &MouseCtx, pt: &POINT) {
    // 交互（弹窗）、顶部呼出（Peek）或右键菜单打开期间整窗必须可点：
    // 这些状态下命中矩形可能被清空或存在换算偏差，若仍按「不在命中区就穿透」
    // 处理，鼠标一动窗口就变透明 —— 菜单、确认框看得见却点不动。
    if ctx.interacting.load(Ordering::SeqCst)
        || ctx.peeking.load(Ordering::SeqCst)
        || MENU_OPEN.load(Ordering::SeqCst)
    {
        if DESIRED_IGNORE.swap(false, Ordering::SeqCst) {
            notify_worker(ctx);
        }
        return;
    }
    let (rel_x, rel_y) = css_coords(pt);
    // 缓存锁被占用时沿用上次判定，避免钩子回调阻塞
    if let Some(is_over_ui) = hit_test(ctx, rel_x, rel_y) {
        let desired = !is_over_ui;
        if DESIRED_IGNORE.swap(desired, Ordering::SeqCst) != desired {
            notify_worker(ctx);
        }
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
                // 菜单打开时，只有点在菜单外才收菜单（和系统原生右键菜单一致）。
                // 点在菜单内必须原样放行：若此时广播 close-context-menu，
                // 前端会在 mouseup 之前把 display 改成 none，click 永远不触发，
                // 所有菜单项都会变成「点了没反应」。
                if MENU_OPEN.load(Ordering::SeqCst) {
                    let (rx, ry) = css_coords(&ms.pt);
                    let mx = MENU_X.load(Ordering::Relaxed) as f64;
                    let my = MENU_Y.load(Ordering::Relaxed) as f64;
                    let mw = MENU_W.load(Ordering::Relaxed) as f64;
                    let mh = MENU_H.load(Ordering::Relaxed) as f64;
                    let in_menu = mw > 0.0
                        && mh > 0.0
                        && rx >= mx - 4.0
                        && rx <= mx + mw + 4.0
                        && ry >= my - 4.0
                        && ry <= my + mh + 4.0;
                    if in_menu {
                        return CallNextHookEx(None, code, wparam, lparam);
                    }
                    // 只有落在「穿透的桌面背景」上，WebView 才真的收不到点击，
                    // 这时才由钩子广播收菜单并吞掉这一下（避免顺带选中桌面图标）。
                    // 其余 WebView 区域内的点击一律放行：前端的 pointerdown
                    // 捕获监听会自己收菜单，钩子抢先广播只会让 click 丢失。
                    if desktop_under_cursor(&ms.pt) {
                        MENU_OPEN.store(false, Ordering::SeqCst);
                        MENU_W.store(0, Ordering::Relaxed);
                        MENU_H.store(0, Ordering::Relaxed);
                        let _ = ctx.tx.send(MouseMsg::CloseMenu);
                        LEFT_SUPPRESSED.store(true, Ordering::SeqCst);
                        return LRESULT(1);
                    }
                    LEFT_SUPPRESSED.store(false, Ordering::SeqCst);
                }
            } else if msg == WM_LBUTTONUP && LEFT_SUPPRESSED.swap(false, Ordering::SeqCst) {
                return LRESULT(1);
            }
            // WM_RBUTTONDOWN / UP 不在这里拦截：空白桌面与原生图标必须交给 Explorer。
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
        crate::diag::log("hook", "低级鼠标钩子已卸载");
    }
}

/// 前端菜单开关时同步给钩子层：打开后，钩子只对菜单矩形外的左键
/// 接管一次用来关菜单；矩形内的点击全部放行给 WebView。
pub fn set_context_menu_open(open: bool, rect: Option<Vec<f64>>) {
    if open {
        if let Some(r) = rect {
            if r.len() >= 4 {
                MENU_X.store(r[0].floor() as i32, Ordering::Relaxed);
                MENU_Y.store(r[1].floor() as i32, Ordering::Relaxed);
                MENU_W.store(r[2].ceil() as i32, Ordering::Relaxed);
                MENU_H.store(r[3].ceil() as i32, Ordering::Relaxed);
            }
        }
        MENU_OPEN.store(true, Ordering::SeqCst);
        crate::diag::log(
            "menu",
            format!(
                "右键菜单打开 rect=({}, {}, {}, {})",
                MENU_X.load(Ordering::Relaxed),
                MENU_Y.load(Ordering::Relaxed),
                MENU_W.load(Ordering::Relaxed),
                MENU_H.load(Ordering::Relaxed)
            ),
        );
        // 菜单可能落在任何位置：命中矩形 / DPI 换算一旦有偏差，点击就会穿到
        // 底层桌面，表现成「菜单看得见、点哪都没反应」。打开期间强制整窗可点，
        // 收菜单交给钩子或前端捕获监听处理。
        force_interactive();
    } else {
        MENU_OPEN.store(false, Ordering::SeqCst);
        MENU_W.store(0, Ordering::Relaxed);
        MENU_H.store(0, Ordering::Relaxed);
        LEFT_SUPPRESSED.store(false, Ordering::SeqCst);
        crate::diag::log("menu", "右键菜单关闭");
        force_recheck();
    }
}

/// 立即把窗口切回可点状态，不等下一次鼠标移动。
/// 用于弹窗、右键菜单、Peek 这些「整窗可见且必须响应点击」的状态。
pub fn force_interactive() {
    let Some(ctx) = MOUSE_CTX.get() else { return };
    if DESIRED_IGNORE.swap(false, Ordering::SeqCst) {
        notify_worker(ctx);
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
    peeking: Arc<AtomicBool>,
) {
    let (tx, rx) = mpsc::channel::<MouseMsg>();

    let _ = MOUSE_CTX.set(MouseCtx {
        tx,
        rects,
        interacting,
        peeking,
    });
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
        let mut last_cursor = POINT::default();

        loop {
            let event = rx.recv_timeout(Duration::from_millis(300));

            if last_geom_refresh.elapsed() >= Duration::from_secs(1) {
                last_geom_refresh = Instant::now();
                refresh_geometry(&wwin);
            }

            // 看门狗：每 2 秒核对一次钩子心跳。只有「钩子没有任何事件、但光标确实动过」
            // 才判定钩子被系统摘除，切到本线程轮询兜底；光标静止时钩子本来就没事件，
            // 不能据此误判。心跳恢复后自动退出兜底（钩子被重新装回时不再重复计算）。
            let mut pt = POINT::default();
            let got = unsafe { GetCursorPos(&mut pt) }.is_ok();
            if last_beat_check.elapsed() >= Duration::from_secs(2) {
                last_beat_check = Instant::now();
                let beat = HOOK_BEAT.load(Ordering::Relaxed);
                let cursor_moved = got && (pt.x != last_cursor.x || pt.y != last_cursor.y);
                let prev_fallback = FALLBACK_POLL.load(Ordering::SeqCst);
                if beat != last_seen_beat {
                    FALLBACK_POLL.store(false, Ordering::SeqCst);
                } else if cursor_moved {
                    FALLBACK_POLL.store(true, Ordering::SeqCst);
                }
                let now_fallback = FALLBACK_POLL.load(Ordering::SeqCst);
                if now_fallback != prev_fallback {
                    crate::diag::log(
                        "hook",
                        if now_fallback {
                            "钩子心跳丢失，改由 worker 轮询兜底"
                        } else {
                            "钩子心跳恢复，退出轮询兜底"
                        },
                    );
                }
                last_seen_beat = beat;
            }
            if got {
                last_cursor = pt;
            }
            // 兜底期间每一轮（≤300ms）都重算穿透，否则鼠标不穿透会卡上最多 2 秒
            if FALLBACK_POLL.load(Ordering::SeqCst) && got {
                if let Some(ctx) = MOUSE_CTX.get() {
                    handle_move(ctx, &pt);
                }
            }

            if let Ok(MouseMsg::CloseMenu) = event {
                let _ = wapp.emit("close-context-menu", serde_json::json!({}));
            }

            let desired = DESIRED_IGNORE.load(Ordering::SeqCst);
            if desired != APPLIED_IGNORE.load(Ordering::SeqCst)
                && wwin.set_ignore_cursor_events(desired).is_ok()
            {
                APPLIED_IGNORE.store(desired, Ordering::SeqCst);
                // 「点了没反应」几乎都发生在这一行前后：把穿透状态与当时的三态一起记下来，
                // 一眼就能看出窗口是不是在不该穿透的时候被切成了穿透。
                let (interacting, peeking) = MOUSE_CTX
                    .get()
                    .map(|c| {
                        (
                            c.interacting.load(Ordering::SeqCst),
                            c.peeking.load(Ordering::SeqCst),
                        )
                    })
                    .unwrap_or((false, false));
                crate::diag::log(
                    "click",
                    format!(
                        "窗口{}（interacting={} peeking={} menu={}）",
                        if desired {
                            "恢复穿透"
                        } else {
                            "整窗可点"
                        },
                        interacting as u8,
                        peeking as u8,
                        MENU_OPEN.load(Ordering::SeqCst) as u8
                    ),
                );
            }
        }
    });

    // 钩子线程：LL 钩子回调依赖安装线程的消息泵
    std::thread::spawn(move || unsafe {
        if let Ok(h) =
            SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook_proc), HINSTANCE::default(), 0)
        {
            HOOK_HANDLE.store(h.0 as isize, Ordering::SeqCst);
            HOOK_BEAT.store(now_ms(), Ordering::Relaxed);
            crate::diag::log("hook", "低级鼠标钩子安装成功");
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, HWND::default(), 0, 0).as_bool() {}
        } else {
            crate::diag::log("hook", "低级鼠标钩子安装失败，穿透将只能靠 worker 轮询");
        }
    });
}

#[cfg(test)]
mod click_through_tests {
    use super::*;

    fn make_ctx(interacting: bool, peeking: bool, rects: Vec<HitRect>) -> MouseCtx {
        let (tx, _rx) = mpsc::channel();
        MouseCtx {
            tx,
            rects: Arc::new(Mutex::new(rects)),
            interacting: Arc::new(AtomicBool::new(interacting)),
            peeking: Arc::new(AtomicBool::new(peeking)),
        }
    }

    // 回归：Peek / 弹窗（交互）期间命中区可能为空或光标在空白处，
    // 窗口仍必须可点；否则鼠标一动就穿透，菜单与确认框「看得见点不动」。
    /// 穿透判定全表：三种「必须整窗可点」的状态（弹窗 / Peek / 右键菜单）任一成立时，
    /// 无论光标在不在命中矩形内都必须可点；都不成立时才按命中矩形决定穿透。
    ///
    /// 写成表而不是几个孤立用例，是因为这块已经退化过三次（防重叠静默失效、
    /// 确认框被兜底取消、Peek 点不动），每次都是「新增了某个状态但没进这张表」。
    /// 以后再加状态，这里会直接告诉你漏了哪一格。
    ///
    /// 注意：所有用例放在同一个测试函数里顺序执行 —— 它们改的是进程级静态量，
    /// 拆成多个 #[test] 会被 cargo 默认的并行执行互相干扰。
    #[test]
    fn click_through_decision_table() {
        SCALE_BITS.store(1.0f64.to_bits(), Ordering::Relaxed);
        POS_X.store(0, Ordering::Relaxed);
        POS_Y.store(0, Ordering::Relaxed);

        let rect = HitRect {
            x: 100.0,
            y: 100.0,
            width: 200.0,
            height: 200.0,
        };
        let inside = POINT { x: 150, y: 150 };
        let outside = POINT { x: 900, y: 900 };

        for interacting in [false, true] {
            for peeking in [false, true] {
                for menu_open in [false, true] {
                    for (label, pt, over_ui) in
                        [("命中区内", inside, true), ("命中区外", outside, false)]
                    {
                        MENU_OPEN.store(menu_open, Ordering::SeqCst);
                        // 每次都从「穿透」起步，确保结论是本次 handle_move 算出来的
                        DESIRED_IGNORE.store(true, Ordering::SeqCst);
                        let ctx = make_ctx(interacting, peeking, vec![rect.clone()]);
                        handle_move(&ctx, &pt);

                        let force_clickable = interacting || peeking || menu_open;
                        let expect_ignore = !force_clickable && !over_ui;
                        assert_eq!(
                            DESIRED_IGNORE.load(Ordering::SeqCst),
                            expect_ignore,
                            "interacting={interacting} peeking={peeking} menu={menu_open} \
                             光标{label}：期望{}",
                            if expect_ignore { "穿透" } else { "可点" }
                        );
                    }
                }
            }
        }
        MENU_OPEN.store(false, Ordering::SeqCst);

        // 命中矩形为空（Peek 会清空、启动时还没上报）时，普通模式必须穿透，
        // 否则整块桌面都会被 DeskAura 吞掉点击。
        DESIRED_IGNORE.store(false, Ordering::SeqCst);
        handle_move(&make_ctx(false, false, Vec::new()), &outside);
        assert!(
            DESIRED_IGNORE.load(Ordering::SeqCst),
            "没有命中矩形时普通模式应穿透"
        );

        // 命中矩形缓存被占用时沿用上次判定，不能误判成可点
        DESIRED_IGNORE.store(true, Ordering::SeqCst);
        let ctx = make_ctx(false, false, vec![rect]);
        let _held = ctx.rects.lock().expect("测试里锁应可用");
        handle_move(&ctx, &inside);
        assert!(
            DESIRED_IGNORE.load(Ordering::SeqCst),
            "缓存锁被占用时应保持原判定"
        );
    }
}
