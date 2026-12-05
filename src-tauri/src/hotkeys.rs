//! 可自定义的全局热键。
//!
//! 热键注册必须在拥有消息泵的线程里完成，且 UnregisterHotKey 要由同一线程调用，
//! 所以这里用一个专用线程：开机时按配置文件注册，之后通过
//! `PostThreadMessage(WM_APP+1)` 唤醒它重新注册，避免轮询空转。

use crate::desktop::set_window_peek_mode;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::Duration;
use tauri::{AppHandle, Emitter, WebviewWindow};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT,
    MOD_SHIFT, MOD_WIN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetMessageW, PostThreadMessageW, MSG, WM_APP, WM_HOTKEY,
};

const ID_PEEK: i32 = 1;
const ID_SEARCH: i32 = 2;
const ID_BOXES: i32 = 3;

/// 自定义唤醒消息：WM_APP + 1
const WM_APPLY_HOTKEYS: u32 = WM_APP + 1;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct HotkeyMap {
    /// 顶层呼出 / 退回桌面
    pub peek: String,
    /// 全局搜索
    pub search: String,
    /// 显示 / 隐藏全部盒子
    pub boxes: String,
}

impl Default for HotkeyMap {
    fn default() -> Self {
        Self {
            peek: "Alt+Space".into(),
            search: "Alt+F".into(),
            boxes: "Alt+H".into(),
        }
    }
}

pub fn config_path() -> PathBuf {
    let base = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
    let dir = base.join("DeskAura");
    let _ = fs::create_dir_all(&dir);
    dir.join("hotkeys.json")
}

pub fn load_config() -> HotkeyMap {
    fs::read_to_string(config_path())
        .ok()
        .and_then(|s| serde_json::from_str::<HotkeyMap>(&s).ok())
        .unwrap_or_default()
}

fn save_config(map: &HotkeyMap) -> Result<(), String> {
    let json = serde_json::to_string_pretty(map).map_err(|e| e.to_string())?;
    let tmp = config_path().with_extension("tmp");
    fs::write(&tmp, json).map_err(|e| e.to_string())?;
    fs::rename(&tmp, config_path()).map_err(|e| e.to_string())?;
    Ok(())
}

fn key_to_vk(name: &str) -> Option<u32> {
    let up = name.to_ascii_uppercase();
    match up.as_str() {
        "SPACE" => return Some(0x20),
        "TAB" => return Some(0x09),
        "ENTER" | "RETURN" => return Some(0x0D),
        "ESC" | "ESCAPE" => return Some(0x1B),
        "BACKSPACE" => return Some(0x08),
        "DELETE" | "DEL" => return Some(0x2E),
        "INSERT" | "INS" => return Some(0x2D),
        "HOME" => return Some(0x24),
        "END" => return Some(0x23),
        "PAGEUP" | "PGUP" => return Some(0x21),
        "PAGEDOWN" | "PGDN" => return Some(0x22),
        "UP" => return Some(0x26),
        "DOWN" => return Some(0x28),
        "LEFT" => return Some(0x25),
        "RIGHT" => return Some(0x27),
        "`" | "~" => return Some(0xC0),
        "-" => return Some(0xBD),
        "=" => return Some(0xBB),
        "[" => return Some(0xDB),
        "]" => return Some(0xDD),
        "\\" => return Some(0xDC),
        ";" => return Some(0xBA),
        "'" => return Some(0xDE),
        "," => return Some(0xBC),
        "." => return Some(0xBE),
        "/" => return Some(0xBF),
        _ => {}
    }
    if up.len() == 1 {
        let c = up.as_bytes()[0] as char;
        if c.is_ascii_alphanumeric() {
            return Some(c.to_ascii_uppercase() as u32);
        }
    }
    if let Some(rest) = up.strip_prefix('F') {
        if let Ok(n) = rest.parse::<u32>() {
            if (1..=24).contains(&n) {
                return Some(0x70 + n - 1);
            }
        }
    }
    None
}

/// "Ctrl+Alt+X" → (modifiers, virtual key)
fn parse_combo(combo: &str) -> Option<(u32, u32)> {
    let parts: Vec<&str> = combo
        .split('+')
        .map(|p| p.trim())
        .filter(|p| !p.is_empty())
        .collect();
    if parts.is_empty() {
        return None;
    }
    let mut mods = 0u32;
    let mut vk: Option<u32> = None;
    for (i, part) in parts.iter().enumerate() {
        let is_last = i == parts.len() - 1;
        match part.to_ascii_uppercase().as_str() {
            "CTRL" | "CONTROL" => mods |= MOD_CONTROL.0,
            "ALT" => mods |= MOD_ALT.0,
            "SHIFT" => mods |= MOD_SHIFT.0,
            "WIN" | "META" | "SUPER" => mods |= MOD_WIN.0,
            _ => {
                if !is_last {
                    return None;
                }
                vk = Some(key_to_vk(part)?);
            }
        }
    }
    let vk = vk?;
    // 无修饰键时只允许 F1~F24，避免把普通按键全局抢走
    if mods == 0 && !(0x70..=0x87).contains(&vk) {
        return None;
    }
    Some((mods | MOD_NOREPEAT.0, vk))
}

fn unregister_all() {
    unsafe {
        let _ = UnregisterHotKey(HWND::default(), ID_PEEK);
        let _ = UnregisterHotKey(HWND::default(), ID_SEARCH);
        let _ = UnregisterHotKey(HWND::default(), ID_BOXES);
    }
}

/// 规范化显示形式："CTRL+ALT+SPACE" → "Ctrl+Alt+Space"（界面/配置里更好读）
fn pretty_combo(combo: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    for part in combo.split('+').map(|p| p.trim()).filter(|p| !p.is_empty()) {
        let up = part.to_ascii_uppercase();
        let pretty = match up.as_str() {
            "CTRL" => "Ctrl".to_string(),
            "ALT" => "Alt".to_string(),
            "SHIFT" => "Shift".to_string(),
            "WIN" | "META" | "SUPER" => "Win".to_string(),
            "SPACE" => "Space".to_string(),
            "TAB" => "Tab".to_string(),
            "ENTER" | "RETURN" => "Enter".to_string(),
            "ESC" | "ESCAPE" => "Esc".to_string(),
            "BACKSPACE" => "Backspace".to_string(),
            "DELETE" | "DEL" => "Delete".to_string(),
            "INSERT" | "INS" => "Insert".to_string(),
            "HOME" => "Home".to_string(),
            "END" => "End".to_string(),
            "PAGEUP" | "PGUP" => "PageUp".to_string(),
            "PAGEDOWN" | "PGDN" => "PageDown".to_string(),
            "UP" => "Up".to_string(),
            "DOWN" => "Down".to_string(),
            "LEFT" => "Left".to_string(),
            "RIGHT" => "Right".to_string(),
            _ => {
                if up.len() == 1 {
                    up
                } else if up.starts_with('F') && up[1..].parse::<u32>().is_ok() {
                    up
                } else {
                    part.to_string()
                }
            }
        };
        out.push(pretty);
    }
    out.join("+")
}

/// 某个组合被占用时的备选顺序：原组合 → 加 Ctrl → 加 Ctrl+Alt → 加 Ctrl+Shift。
/// 例如 Alt+Space 常被外壳 / 输入法占用，会自动退到 Ctrl+Alt+Space。
fn combo_candidates(base: &str) -> Vec<String> {
    let up = base.to_ascii_uppercase();
    let parts: Vec<String> = up
        .split('+')
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
        .collect();
    let mut out = vec![base.to_string()];
    if parts.len() < 2 {
        return out;
    }
    let key = parts.last().cloned().unwrap_or_default();
    let mods: Vec<String> = parts[..parts.len() - 1].to_vec();
    let has = |m: &str| mods.iter().any(|x| x == m);
    let build = |prefix: &[&str]| -> String {
        let mut v: Vec<String> = prefix.iter().map(|x| x.to_string()).collect();
        for m in ["CTRL", "ALT", "SHIFT"] {
            if has(m) && !v.iter().any(|x| x == m) {
                v.push(m.to_string());
            }
        }
        v.push(key.clone());
        v.join("+")
    };
    if !has("CTRL") {
        out.push(build(&["CTRL"]));
    }
    out.push(build(&["CTRL", "ALT"]));
    if !has("CTRL") {
        out.push(build(&["CTRL", "SHIFT"]));
    }
    out.dedup();
    out
}

/// 注册结果：失败的 action、实际生效的配置、发生避让的 (action, 新组合)
pub struct ApplyResult {
    pub failed: Vec<String>,
    pub effective: HotkeyMap,
    pub fallbacks: Vec<(String, String)>,
}

/// 注册一组热键。被别的程序占用时自动换一个能用的组合（并记录避让结果）
fn apply_bindings(map: &HotkeyMap) -> ApplyResult {
    let mut failed = Vec::new();
    let mut effective = map.clone();
    let mut fallbacks = Vec::new();
    let items = [
        (ID_PEEK, "peek", map.peek.clone()),
        (ID_SEARCH, "search", map.search.clone()),
        (ID_BOXES, "boxes", map.boxes.clone()),
    ];
    for (id, action, combo) in items {
        if combo.trim().is_empty() {
            continue; // 留空 = 禁用该热键
        }
        let mut chosen: Option<String> = None;
        for cand in combo_candidates(&combo) {
            match parse_combo(&cand) {
                Some((mods, vk)) => {
                    let ok =
                        unsafe { RegisterHotKey(HWND::default(), id, HOT_KEY_MODIFIERS(mods), vk) };
                    if ok.is_ok() {
                        chosen = Some(cand);
                        break;
                    }
                }
                None => {}
            }
        }
        match chosen {
            Some(c) => {
                let pretty = pretty_combo(&c);
                if !c.eq_ignore_ascii_case(&combo) {
                    fallbacks.push((action.to_string(), pretty.clone()));
                }
                match action {
                    "peek" => effective.peek = pretty,
                    "search" => effective.search = pretty,
                    "boxes" => effective.boxes = pretty,
                    _ => {}
                }
            }
            None => failed.push(action.to_string()),
        }
    }
    ApplyResult {
        failed,
        effective,
        fallbacks,
    }
}

enum HotkeyCmd {
    Apply(HotkeyMap, Sender<ApplyResult>),
}

static CMD_TX: OnceLock<Sender<HotkeyCmd>> = OnceLock::new();
static HOTKEY_TID: AtomicU32 = AtomicU32::new(0);

pub fn spawn_hotkey_layer(
    app: AppHandle,
    window: WebviewWindow,
    peeking: Arc<AtomicBool>,
) {
    let (tx, rx) = mpsc::channel::<HotkeyCmd>();
    let _ = CMD_TX.set(tx);

    thread::spawn(move || unsafe {
        HOTKEY_TID.store(GetCurrentThreadId(), Ordering::SeqCst);

        let initial = load_config();
        let res = apply_bindings(&initial);
        if res.effective != initial {
            // 记录实际生效的组合，下次启动直接用它，避免每次都重新探测
            let _ = save_config(&res.effective);
        }
        let _ = app.emit(
            "hotkeys-status",
            json!({
                "failed": res.failed,
                "config": res.effective,
                "fallbacks": res.fallbacks,
            }),
        );

        let mut msg = MSG::default();
        // 阻塞式消息循环：无按键时线程完全沉睡，零 CPU 占用
        while GetMessageW(&mut msg, HWND::default(), 0, 0).as_bool() {
            if msg.message == WM_HOTKEY {
                match msg.wParam.0 as i32 {
                    ID_PEEK => {
                        let next = !peeking.load(Ordering::SeqCst);
                        peeking.store(next, Ordering::SeqCst);
                        if let Ok(raw) = window.hwnd() {
                            set_window_peek_mode(HWND(raw.0), next);
                        }
                        let _ = app.emit("peek-state", next);
                    }
                    ID_SEARCH => {
                        peeking.store(true, Ordering::SeqCst);
                        if let Ok(raw) = window.hwnd() {
                            set_window_peek_mode(HWND(raw.0), true);
                        }
                        let _ = app.emit("global-search", ());
                    }
                    ID_BOXES => {
                        let _ = app.emit("tray-action", "toggle_boxes");
                    }
                    _ => {}
                }
            } else if msg.message == WM_APPLY_HOTKEYS {
                while let Ok(cmd) = rx.try_recv() {
                    match cmd {
                        HotkeyCmd::Apply(map, reply) => {
                            unregister_all();
                            let res = apply_bindings(&map);
                            let _ = app.emit(
                                "hotkeys-status",
                                json!({
                                    "failed": res.failed,
                                    "config": res.effective,
                                    "fallbacks": res.fallbacks,
                                }),
                            );
                            let _ = reply.send(res);
                        }
                    }
                }
            }
        }
    });
}

/// 让热键线程按新配置重新注册（同步等待结果，最多 3 秒）
fn request_apply(map: HotkeyMap) -> Result<Vec<String>, String> {
    let (reply_tx, reply_rx) = mpsc::channel::<ApplyResult>();
    let sender = CMD_TX
        .get()
        .ok_or_else(|| "热键线程尚未就绪".to_string())?;
    sender
        .send(HotkeyCmd::Apply(map, reply_tx))
        .map_err(|e| e.to_string())?;
    let tid = HOTKEY_TID.load(Ordering::SeqCst);
    if tid == 0 {
        return Err("热键线程尚未就绪".into());
    }
    unsafe {
        let _ = PostThreadMessageW(tid, WM_APPLY_HOTKEYS, WPARAM(0), LPARAM(0));
    }
    let res = reply_rx
        .recv_timeout(Duration::from_secs(3))
        .map_err(|_| "热键重新注册超时".to_string())?;
    // 避让后的组合写回配置，保证下次启动与界面显示一致
    let _ = save_config(&res.effective);
    Ok(res.failed)
}

#[tauri::command]
pub fn get_hotkeys() -> HotkeyMap {
    load_config()
}

/// 保存并立即生效。返回注册失败的动作名（例如快捷键被其他程序占用）。
#[tauri::command]
pub fn set_hotkeys(map: HotkeyMap) -> Result<Vec<String>, String> {
    // 简单冲突检测：三个动作不允许完全相同的组合
    let mut seen: Vec<String> = Vec::new();
    for (name, combo) in [
        ("peek", &map.peek),
        ("search", &map.search),
        ("boxes", &map.boxes),
    ] {
        let key = combo.trim().to_ascii_lowercase();
        if key.is_empty() {
            continue;
        }
        if seen.contains(&key) {
            return Err(format!("{} 的快捷键与其他功能重复", name));
        }
        seen.push(key);
    }

    save_config(&map)?;
    request_apply(map)
}

#[tauri::command]
pub fn reset_hotkeys() -> Result<Vec<String>, String> {
    let map = HotkeyMap::default();
    save_config(&map)?;
    request_apply(map)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_alt_space() {
        let (mods, vk) = parse_combo("Alt+Space").expect("Alt+Space 应可解析");
        assert_eq!(vk, 0x20);
        assert_eq!(mods & MOD_ALT.0, MOD_ALT.0);
        assert_eq!(mods & MOD_NOREPEAT.0, MOD_NOREPEAT.0);
    }

    #[test]
    fn parses_three_modifiers() {
        let (mods, vk) = parse_combo("Ctrl+Alt+Shift+K").expect("多修饰键应可解析");
        assert_eq!(vk, 'K' as u32);
        assert_eq!(mods & MOD_CONTROL.0, MOD_CONTROL.0);
        assert_eq!(mods & MOD_ALT.0, MOD_ALT.0);
        assert_eq!(mods & MOD_SHIFT.0, MOD_SHIFT.0);
    }

    #[test]
    fn parses_function_key() {
        assert_eq!(parse_combo("F9").map(|(_, vk)| vk), Some(0x78));
        assert_eq!(parse_combo("Ctrl+F12").map(|(_, vk)| vk), Some(0x7B));
    }

    #[test]
    fn rejects_bare_letter() {
        // 裸字母会抢走系统按键，必须拒绝
        assert!(parse_combo("A").is_none());
        assert!(parse_combo("1").is_none());
    }

    #[test]
    fn rejects_two_main_keys() {
        assert!(parse_combo("Alt+A+B").is_none());
        assert!(parse_combo("Alt+NotAKey").is_none());
    }

    #[test]
    fn default_config_is_sane() {
        let d = HotkeyMap::default();
        assert_eq!(d.peek, "Alt+Space");
        assert!(parse_combo(&d.peek).is_some());
        assert!(parse_combo(&d.search).is_some());
        assert!(parse_combo(&d.boxes).is_some());
    }
}
