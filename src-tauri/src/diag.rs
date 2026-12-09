//! 诊断日志：内存环形缓冲 + 落盘滚动文件。
//!
//! 起因是「彻底删除点了没反应」这类问题：现象是按钮看得见却收不到点击，
//! 根因在窗口穿透状态，靠读代码看不出来，最后是实机抓 `WindowFromPoint`
//! 才定位到「菜单打开时窗口还带着 WS_EX_TRANSPARENT」。
//! 有了这份日志，下次同类问题一行就能看出穿透状态是怎么变的。
//!
//! 约束：**WH_MOUSE_LL 钩子回调里绝不能写日志**。低级钩子回调跑在系统输入链上，
//! 一次文件写入就可能让钩子超时被系统摘除（表现为鼠标穿透彻底失灵）。
//! 所以只在 worker 线程和 Tauri 命令线程里埋点。

use std::collections::VecDeque;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

/// 内存里保留的最近行数（导出诊断日志时用）
const MEM_LINES: usize = 2000;
/// 落盘文件上限，超过后滚动到 deskaura.log.1
const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;

struct LogState {
    lines: VecDeque<String>,
    file: Option<File>,
    written: u64,
}

static LOG: OnceLock<Mutex<LogState>> = OnceLock::new();

fn state() -> &'static Mutex<LogState> {
    LOG.get_or_init(|| {
        Mutex::new(LogState {
            lines: VecDeque::new(),
            file: None,
            written: 0,
        })
    })
}

/// 日志文件路径：%APPDATA%\DeskAura\deskaura.log
pub fn log_path() -> PathBuf {
    let base = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
    base.join("DeskAura").join("deskaura.log")
}

/// 本地时间 `HH:MM:SS.mmm`（诊断日志要和用户口述的时间对得上，必须是本地时间）
fn local_stamp() -> String {
    use windows::Win32::System::SystemInformation::GetLocalTime;
    let st = unsafe { GetLocalTime() };
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        st.wHour, st.wMinute, st.wSecond, st.wMilliseconds
    )
}

/// 记一行诊断日志。写盘失败一律静默：日志本身绝不能影响主流程。
pub fn log(tag: &str, msg: impl AsRef<str>) {
    let line = format!("[{}] [{}] {}", local_stamp(), tag, msg.as_ref());
    let Ok(mut st) = state().lock() else { return };

    if st.lines.len() >= MEM_LINES {
        st.lines.pop_front();
    }
    st.lines.push_back(line.clone());

    if st.file.is_none() {
        let path = log_path();
        if let Some(dir) = path.parent() {
            let _ = fs::create_dir_all(dir);
        }
        if let Ok(f) = OpenOptions::new().create(true).append(true).open(&path) {
            st.written = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            st.file = Some(f);
        }
    }
    if let Some(f) = st.file.as_mut() {
        let _ = writeln!(f, "{line}");
    }
    st.written += line.len() as u64 + 1;

    if st.written > MAX_FILE_BYTES {
        st.file = None;
        let path = log_path();
        let _ = fs::rename(&path, path.with_extension("log.1"));
        st.written = 0;
    }
}

/// 内存里最近的日志行（不含落盘文件里的历史）
pub fn recent_lines() -> Vec<String> {
    state()
        .lock()
        .map(|st| st.lines.iter().cloned().collect())
        .unwrap_or_default()
}

/// 前端性能埋点：把耗时类指标（扫描 / 渲染 / 图标回传量）写进诊断日志，
/// 以后排查卡顿有数据可看，不用靠猜。
#[tauri::command(async)]
pub fn log_perf(msg: String) {
    log("perf", msg);
}

/// 导出诊断日志到桌面，返回文件路径。
/// 内容 = 本次运行的内存日志 + 落盘文件里的历史（滚动文件在前，时间正序）。
/// 读两个日志文件再写到桌面，属于纯 IO，放线程池。
#[tauri::command(async)]
pub fn export_diag_log() -> Result<String, String> {
    let mut out = String::new();
    out.push_str("DeskAura 诊断日志\n");
    out.push_str(&format!("日志文件：{}\n", log_path().display()));
    out.push_str("时间均为本地时间；格式 [HH:MM:SS.mmm] [模块] 内容\n");
    out.push_str("------------------------------------------------------------\n");

    let path = log_path();
    for cand in [path.with_extension("log.1"), path.clone()] {
        if let Ok(text) = fs::read_to_string(&cand) {
            out.push_str(&text);
            if !text.ends_with('\n') {
                out.push('\n');
            }
        }
    }
    out.push_str("--- 本次运行内存缓冲 ---\n");
    for line in recent_lines() {
        out.push_str(&line);
        out.push('\n');
    }

    let desktop = dirs::desktop_dir().ok_or("无法获取桌面目录")?;
    let target = crate::util::unique_path(&desktop, "DeskAura_Diag.log");
    fs::write(&target, out).map_err(|e| e.to_string())?;
    let p_str = target.to_string_lossy().to_string();
    let _ = std::process::Command::new("explorer")
        .args(["/select,", &p_str])
        .spawn();
    Ok(p_str)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// 两个用例共用同一份全局环形缓冲，并行跑会互相挤掉对方的行
    /// （CI 上出现过 log_lines_carry_tag_and_message 读到另一个用例的 "line N"），
    /// 这里用一把测试专用锁把两者串行化。
    static LOG_TEST_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn log_keeps_memory_buffer_bounded() {
        let _guard = LOG_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        for i in 0..(MEM_LINES + 50) {
            log("test", format!("line {i}"));
        }
        let lines = recent_lines();
        assert_eq!(lines.len(), MEM_LINES, "内存缓冲应封顶在 MEM_LINES");
        assert!(lines[0].ends_with("line 50"), "最旧的行应被挤出");
        assert!(lines[MEM_LINES - 1].ends_with(&format!("line {}", MEM_LINES + 49)));
    }

    #[test]
    fn log_lines_carry_tag_and_message() {
        let _guard = LOG_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        log("unit", "穿透 -> 可点");
        let last = recent_lines().pop().expect("应至少有一行");
        assert!(last.contains("[unit]"), "应带模块标签：{last}");
        assert!(last.contains("穿透 -> 可点"), "应带消息内容：{last}");
        assert!(last.starts_with('['), "应以时间戳开头：{last}");
    }

    #[test]
    fn log_path_is_under_config_dir() {
        let p = log_path();
        assert_eq!(p.file_name().unwrap(), "deskaura.log");
        assert!(p.parent().unwrap().ends_with("DeskAura"));
    }
}
