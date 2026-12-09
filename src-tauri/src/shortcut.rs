//! 桌面快捷方式图标修复。
//!
//! Tauri/NSIS 创建快捷方式时不写 IconLocation，Windows 会按「exe 路径 + 缓存」解析图标，
//! 升级后图标资源换了、缓存却没失效，桌面 .lnk 就一直显示旧图标。
//! 这里在程序启动时把 Desktop / Public Desktop 上所有 DeskAura 快捷方式的图标
//! **显式绑定到当前可执行文件**，再广播一次 Shell 关联变更，强制 Explorer 重新取图标。

use std::path::PathBuf;
use windows::core::{Interface, PCWSTR};
use windows::Win32::Foundation::BOOL;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, IPersistFile, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED, STGM_READWRITE,
};
use windows::Win32::UI::Shell::{
    IShellLinkW, SHChangeNotify, ShellLink, SHCNE_ASSOCCHANGED, SHCNF_IDLIST,
};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn desktop_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(p) = dirs::desktop_dir() {
        dirs.push(p);
    }
    if let Ok(public) = std::env::var("PUBLIC") {
        dirs.push(PathBuf::from(public).join("Desktop"));
    }
    dirs.dedup();
    dirs
}

/// 返回成功更新的快捷方式数量。失败一律静默跳过，绝不影响主程序启动。
pub fn refresh_deskaura_shortcuts() -> usize {
    let fallback_exe = std::env::current_exe().ok();
    let fallback_w = fallback_exe
        .as_ref()
        .map(|p| wide(&p.to_string_lossy()))
        .unwrap_or_default();
    let mut fixed = 0usize;

    unsafe {
        // 独立线程里初始化 COM，不干扰 WebView 主线程的 apartment
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }

    for dir in desktop_dirs() {
        let entries = match std::fs::read_dir(&dir) {
            Ok(e) => e,
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let is_lnk = path
                .extension()
                .and_then(|x| x.to_str())
                .map(|x| x.eq_ignore_ascii_case("lnk"))
                .unwrap_or(false);
            if !is_lnk {
                continue;
            }
            let name = path.file_name().and_then(|x| x.to_str()).unwrap_or("");
            if !name.to_ascii_lowercase().contains("deskaura") {
                continue;
            }
            let path_w = wide(&path.to_string_lossy());
            unsafe {
                let link: IShellLinkW =
                    match CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) {
                        Ok(l) => l,
                        Err(_) => continue,
                    };
                let persist: IPersistFile = match link.cast() {
                    Ok(p) => p,
                    Err(_) => continue,
                };
                if persist
                    .Load(PCWSTR(path_w.as_ptr()), STGM_READWRITE)
                    .is_err()
                {
                    continue;
                }
                // 以快捷方式自身的目标为准：只处理指向 deskaura.exe 的 .lnk，
                // 并把图标显式绑定到那个 exe（而不是当前进程，兼容多版本共存）
                let mut target_buf = [0u16; 1024];
                let target = if link
                    .GetPath(&mut target_buf, std::ptr::null_mut(), 0)
                    .is_ok()
                {
                    let len = target_buf
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(target_buf.len());
                    String::from_utf16_lossy(&target_buf[..len])
                } else {
                    String::new()
                };
                if !target.is_empty() && !target.to_ascii_lowercase().ends_with("deskaura.exe") {
                    continue;
                }
                let icon_path = if target.is_empty() {
                    if fallback_w.is_empty() {
                        continue;
                    }
                    fallback_w.clone()
                } else {
                    wide(&target)
                };
                if link.SetIconLocation(PCWSTR(icon_path.as_ptr()), 0).is_err() {
                    continue;
                }
                // 重新写回 .lnk：文件时间戳变化后 Explorer 必定重新解析图标
                if persist.Save(PCWSTR(path_w.as_ptr()), BOOL(1)).is_ok() {
                    fixed += 1;
                }
            }
        }
    }

    unsafe {
        // SHCNE_ASSOCCHANGED + SHCNF_IDLIST：通知 Shell 刷新图标/关联缓存
        SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
        CoUninitialize();
    }
    fixed
}
