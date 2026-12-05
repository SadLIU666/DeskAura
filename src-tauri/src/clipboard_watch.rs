use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::thread;
use tauri::{AppHandle, Emitter};
use windows::core::w;
use windows::Win32::Foundation::{HANDLE, HGLOBAL, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::DataExchange::{
    AddClipboardFormatListener, CloseClipboard, EmptyClipboard, GetClipboardData,
    IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, RegisterClassW,
    TranslateMessage, CW_USEDEFAULT, MSG, SPI_SETDESKWALLPAPER, WINDOW_EX_STYLE, WINDOW_STYLE,
    WM_CLIPBOARDUPDATE, WM_SETTINGCHANGE, WNDCLASSW,
};

const CF_UNICODETEXT_U32: u32 = 13;
static CLIPBOARD_ENABLED: AtomicBool = AtomicBool::new(false);
static APP_HANDLE_CELL: OnceLock<AppHandle> = OnceLock::new();

pub fn set_clipboard_watch_enabled(enabled: bool) {
    CLIPBOARD_ENABLED.store(enabled, Ordering::SeqCst);
}

fn is_confidential_clipboard() -> bool {
    unsafe {
        let fmt_exclude = RegisterClipboardFormatW(w!("ExcludeClipboardContentFromMonitorProcessing"));
        if fmt_exclude != 0 && IsClipboardFormatAvailable(fmt_exclude).is_ok() {
            return true;
        }
        let fmt_history = RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory"));
        if fmt_history != 0 && IsClipboardFormatAvailable(fmt_history).is_ok() {
            if let Ok(h) = GetClipboardData(fmt_history) {
                if !h.is_invalid() {
                    let ptr = GlobalLock(HGLOBAL(h.0)) as *const u32;
                    if !ptr.is_null() {
                        let val = *ptr;
                        let _ = GlobalUnlock(HGLOBAL(h.0));
                        if val == 0 {
                            return true;
                        }
                    }
                }
            }
        }
        false
    }
}

fn read_clipboard_unicode_text() -> Option<String> {
    unsafe {
        if IsClipboardFormatAvailable(CF_UNICODETEXT_U32).is_err() {
            return None;
        }
        if OpenClipboard(HWND::default()).is_err() {
            return None;
        }
        if is_confidential_clipboard() {
            let _ = CloseClipboard();
            return None;
        }
        let res = match GetClipboardData(CF_UNICODETEXT_U32) {
            Ok(h) if !h.is_invalid() => {
                let ptr = GlobalLock(HGLOBAL(h.0)) as *const u16;
                if ptr.is_null() {
                    None
                } else {
                    let mut len = 0usize;
                    while len < 8192 && *ptr.add(len) != 0 {
                        len += 1;
                    }
                    let slice = std::slice::from_raw_parts(ptr, len);
                    let s = String::from_utf16_lossy(slice);
                    let _ = GlobalUnlock(HGLOBAL(h.0));
                    Some(s)
                }
            }
            _ => None,
        };
        let _ = CloseClipboard();
        res
    }
}

pub fn write_clipboard_unicode_text(text: &str) -> Result<(), String> {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let byte_len = wide.len() * 2;
    unsafe {
        let hmem = GlobalAlloc(GMEM_MOVEABLE, byte_len).map_err(|e| e.to_string())?;
        let dst = GlobalLock(hmem) as *mut u16;
        if dst.is_null() {
            return Err("内存锁定失败".into());
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), dst, wide.len());
        let _ = GlobalUnlock(hmem);

        if OpenClipboard(HWND::default()).is_err() {
            return Err("无法打开系统剪贴板".into());
        }
        let _ = EmptyClipboard();
        if SetClipboardData(CF_UNICODETEXT_U32, HANDLE(hmem.0)).is_err() {
            let _ = CloseClipboard();
            return Err("写入系统剪贴板失败".into());
        }
        let _ = CloseClipboard();
        Ok(())
    }
}

unsafe extern "system" fn clip_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_CLIPBOARDUPDATE {
        if CLIPBOARD_ENABLED.load(Ordering::SeqCst) {
            if let Some(text) = read_clipboard_unicode_text() {
                let trimmed = text.trim();
                if !trimmed.is_empty() {
                    let clipped: String = trimmed.chars().take(4000).collect();
                    if let Some(app) = APP_HANDLE_CELL.get() {
                        let _ = app.emit("clipboard-changed", clipped);
                    }
                }
            }
        }
        return LRESULT(0);
    }
    if msg == WM_SETTINGCHANGE {
        let is_wallpaper = wparam.0 == SPI_SETDESKWALLPAPER.0 as usize
            || (lparam.0 != 0 && {
                let ptr = lparam.0 as *const u16;
                let mut len = 0usize;
                while len < 32 && *ptr.add(len) != 0 {
                    len += 1;
                }
                let s = String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len));
                s.eq_ignore_ascii_case("WallPaper")
            });
        if is_wallpaper {
            if let Some(app) = APP_HANDLE_CELL.get().cloned() {
                thread::spawn(move || {
                    thread::sleep(std::time::Duration::from_millis(180));
                    if let Some(tint) = crate::icons::extract_wallpaper_tint() {
                        let _ = app.emit("wallpaper-changed", tint);
                    }
                });
            }
        }
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

pub fn spawn_clipboard_listener(app: AppHandle) {
    let _ = APP_HANDLE_CELL.set(app);
    thread::spawn(move || unsafe {
        let class_name = w!("DeskAuraClipboardListenerClass");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(clip_wnd_proc),
            lpszClassName: class_name,
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);
        if let Ok(hwnd) = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class_name,
            w!("DeskAuraClip"),
            WINDOW_STYLE(0),
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            HWND::default(),
            None,
            None,
            None,
        ) {
            if !hwnd.0.is_null() {
                let _ = AddClipboardFormatListener(hwnd);
                let mut msg = MSG::default();
                while GetMessageW(&mut msg, HWND::default(), 0, 0).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }
    });
}
