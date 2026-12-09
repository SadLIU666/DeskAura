//! 开机自启动：注册表读写、过期调试版自启动项自愈。

use windows::core::w;
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ,
};

/// 读取自启动项的值（REG_SZ）。不存在或读取失败返回 None
fn read_autostart_value() -> Option<String> {
    unsafe {
        let mut hkey = HKEY::default();
        let subkey = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
        if RegOpenKeyExW(HKEY_CURRENT_USER, subkey, 0, KEY_READ, &mut hkey) != ERROR_SUCCESS {
            return None;
        }
        let mut buf = [0u8; 4096];
        let mut size = buf.len() as u32;
        let res = RegQueryValueExW(
            hkey,
            w!("DeskAura"),
            None,
            None,
            Some(buf.as_mut_ptr()),
            Some(&mut size),
        );
        let _ = RegCloseKey(hkey);
        if res != ERROR_SUCCESS || size < 2 {
            return None;
        }
        let units: Vec<u16> = buf[..size as usize]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        Some(
            String::from_utf16_lossy(&units)
                .trim_end_matches('\0')
                .to_string(),
        )
    }
}

fn normalize_path_key(p: &str) -> String {
    p.replace('/', "\\").to_lowercase()
}

/// 自启动项是否指向一个「已过期的调试版」：值落在 target\debug 里，
/// 而当前运行的这个不是调试版。调试版是控制台子系统程序，开机就会带出一个
/// 黑色终端窗口；老版本曾经允许把它注册成自启动，这里负责纠正回来。
fn is_stale_debug_autostart(registered: Option<&str>, current_exe: &str) -> bool {
    let Some(reg) = registered else {
        return false;
    };
    let reg = normalize_path_key(reg);
    let cur = normalize_path_key(current_exe);
    if reg == cur || cur.contains(r"target\debug") {
        // 已经一致，或当前就是开发实例（开发实例不该动用户注册表）
        return false;
    }
    reg.contains(r"target\debug")
}

/// 启动时自愈：发现残留的调试版自启动项就改写为当前可执行文件
pub fn heal_stale_autostart() {
    let Ok(current) = std::env::current_exe() else {
        return;
    };
    let current = current.to_string_lossy().to_string();
    if is_stale_debug_autostart(read_autostart_value().as_deref(), &current) {
        let _ = set_autostart(true);
    }
}

#[cfg(test)]
mod autostart_tests {
    use super::is_stale_debug_autostart;

    const DEBUG: &str = r#"E:\AI\Gemini\DeskAura\src-tauri\target\debug\deskaura.exe"#;
    const RELEASE: &str = r#"C:\Users\Administrator\AppData\Local\DeskAura\deskaura.exe"#;

    #[test]
    fn detects_leftover_debug_autostart_when_running_release() {
        // 正是「开机弹黑窗口」那台机器的状态
        assert!(is_stale_debug_autostart(Some(DEBUG), RELEASE));
        // 注册表写法带正斜杠也要认出来
        assert!(is_stale_debug_autostart(
            Some(r#"E:/AI/Gemini/DeskAura/src-tauri/target/debug/deskaura.exe"#),
            RELEASE
        ));
    }

    #[test]
    fn leaves_everything_alone_when_not_stale() {
        assert!(!is_stale_debug_autostart(None, RELEASE));
        assert!(!is_stale_debug_autostart(Some(RELEASE), RELEASE));
        assert!(!is_stale_debug_autostart(
            Some(r#"D:\Tools\Other.exe"#),
            RELEASE
        ));
    }

    #[test]
    fn never_rewrites_registry_from_a_debug_instance() {
        // 开发实例（cargo tauri dev）绝不能改用户注册表
        assert!(!is_stale_debug_autostart(Some(RELEASE), DEBUG));
        assert!(!is_stale_debug_autostart(Some(DEBUG), DEBUG));
    }
}

#[tauri::command]
pub fn get_autostart() -> bool {
    unsafe {
        let mut hkey = HKEY::default();
        let subkey = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
        if RegOpenKeyExW(HKEY_CURRENT_USER, subkey, 0, KEY_READ, &mut hkey) != ERROR_SUCCESS {
            return false;
        }
        let mut size = 0u32;
        let exists = RegQueryValueExW(hkey, w!("DeskAura"), None, None, None, Some(&mut size))
            == ERROR_SUCCESS
            && size > 0;
        let _ = RegCloseKey(hkey);
        exists
    }
}

#[tauri::command]
pub fn set_autostart(enable: bool) -> Result<bool, String> {
    unsafe {
        let subkey = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
        let mut hkey = HKEY::default();
        let status = RegCreateKeyExW(
            HKEY_CURRENT_USER,
            subkey,
            0,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut hkey,
            None,
        );
        if status != ERROR_SUCCESS {
            return Err(format!("打开注册表失败 (错误码 {})", status.0));
        }
        if enable {
            let exe = std::env::current_exe().map_err(|e| {
                let _ = RegCloseKey(hkey);
                e.to_string()
            })?;
            // 阻止调试版注册自启动：target\debug 会在 cargo clean 后失效
            let exe_lower = exe.to_string_lossy().to_lowercase();
            if exe_lower.contains(r"target\debug") || exe_lower.contains("target/debug") {
                let _ = RegCloseKey(hkey);
                return Err(
                    "当前为调试版 (target\\debug)，已阻止注册自启动，请使用正式安装版".into(),
                );
            }
            let val = format!("\"{}\"", exe.to_string_lossy());
            let wide: Vec<u16> = val.encode_utf16().chain(std::iter::once(0)).collect();
            let bytes = std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2);
            let set_res = RegSetValueExW(hkey, w!("DeskAura"), 0, REG_SZ, Some(bytes));
            let _ = RegCloseKey(hkey);
            if set_res != ERROR_SUCCESS {
                return Err(format!("写入自启动项失败 (错误码 {})", set_res.0));
            }
            Ok(true)
        } else {
            let _ = RegDeleteValueW(hkey, w!("DeskAura"));
            let _ = RegCloseKey(hkey);
            Ok(false)
        }
    }
}
