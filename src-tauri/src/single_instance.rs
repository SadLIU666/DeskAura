//! 单实例的「二次启动」处理。
//!
//! 第二个实例启动时不该静默退出（用户只会觉得「点了没反应」）：
//! 它通过命名管道给已运行的实例发一个激活信号，由对方打开设置窗口。

use tauri::{AppHandle, Manager};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, ERROR_PIPE_CONNECTED, GetLastError};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, OPEN_EXISTING, PIPE_ACCESS_DUPLEX,
};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, PIPE_TYPE_BYTE, PIPE_WAIT,
};

const PIPE_NAME: PCWSTR = w!(r"\\.\pipe\DeskAura_Activate");
const GENERIC_WRITE: u32 = 0x4000_0000;
/// 信号只连不写，不需要缓冲区
const PIPE_BUFS: u32 = 0;

/// 打开（或前置）设置窗口。托盘菜单和激活信号共用。
pub fn open_settings(app: &AppHandle) {
    if let Some(sw) = app.get_webview_window("settings") {
        let _ = sw.unminimize();
        let _ = sw.show();
        let _ = sw.set_focus();
    }
}

/// 已有实例在运行时通知它打开设置窗口。返回是否成功送达
///（没有服务端在监听时返回 false）。
pub fn signal_running_instance() -> bool {
    // 服务端每处理完一次连接会重建管道，中间有一个极短的空档，所以短暂重试
    for _ in 0..10 {
        let connected = unsafe {
            match CreateFileW(
                PIPE_NAME,
                GENERIC_WRITE,
                Default::default(),
                None,
                OPEN_EXISTING,
                Default::default(),
                None,
            ) {
                // 连上即送达：关句柄断开，服务端的 ConnectNamedPipe 已经返回
                Ok(client) => {
                    let _ = CloseHandle(client);
                    true
                }
                Err(_) => false,
            }
        };
        if connected {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(60));
    }
    false
}

/// 在已运行的实例里监听后续实例的激活信号（阻塞循环，需放在独立线程）。
pub fn spawn_activation_listener(app: AppHandle) {
    std::thread::Builder::new()
        .name("deskaura-activate".into())
        .spawn(move || loop {
            let server = unsafe {
                CreateNamedPipeW(
                    PIPE_NAME,
                    PIPE_ACCESS_DUPLEX,
                    PIPE_TYPE_BYTE | PIPE_WAIT,
                    1,
                    PIPE_BUFS,
                    PIPE_BUFS,
                    0,
                    None,
                )
            };
            // 失败时返回无效句柄（而不是 Result）
            if server.is_invalid() {
                // 管道名被占用等异常情况：稍后重试，不让线程退出
                std::thread::sleep(std::time::Duration::from_secs(2));
                continue;
            }
            // 客户端可能在 CreateNamedPipeW 与 ConnectNamedPipe 之间就连上了，
            // 此时 ConnectNamedPipe 返回 ERROR_PIPE_CONNECTED，同样算连接成功
            let connected = unsafe { ConnectNamedPipe(server, None) }.is_ok()
                || unsafe { GetLastError() } == ERROR_PIPE_CONNECTED;
            unsafe {
                let _ = CloseHandle(server);
            }
            if connected {
                open_settings(&app);
            }
        })
        .ok();
}
