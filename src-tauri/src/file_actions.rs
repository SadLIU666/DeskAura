//! 盒内文件的主流右键能力：真正的系统剪贴板复制 / 剪切 / 粘贴、
//! 属性对话框、打印、记事本打开、文本复制、设为壁纸、zip 解压。
//!
//! 复制 / 剪切写入 CF_HDROP + "Preferred DropEffect"，因此在 Windows
//! 资源管理器里按 Ctrl+V 也能直接粘贴（剪切会变成移动），不是摆设。

use crate::clipboard_watch::write_clipboard_unicode_text;
use std::ffi::c_void;
use std::fs;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{BOOL, HANDLE, HGLOBAL, HWND, LPARAM};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::UI::Shell::{
    ShellExecuteW, SHFileOperationW, SHObjectProperties, FOF_ALLOWUNDO, FOF_NOCONFIRMATION,
    FOF_SILENT, FO_COPY, FO_MOVE, SHFILEOPSTRUCTW, SHOP_FILEPATH,
};
use windows::Win32::UI::WindowsAndMessaging::{
    SystemParametersInfoW, SW_SHOWNORMAL, SYSTEM_PARAMETERS_INFO_ACTION,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};

const CF_HDROP_U32: u32 = 15;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const DROPEFFECT_COPY: u32 = 1;
const DROPEFFECT_MOVE: u32 = 2;

/// DROPFILES：20 字节头 + 双 NUL 结尾的 UTF-16 路径列表
#[repr(C)]
#[derive(Clone, Copy)]
struct DropFiles {
    p_files: u32,
    pt_x: i32,
    pt_y: i32,
    f_nc: i32,
    f_wide: i32,
}

#[derive(serde::Serialize)]
pub struct ClipboardFiles {
    pub paths: Vec<String>,
    pub cut: bool,
}

fn wide_z(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn alloc_global(bytes: usize) -> Result<HGLOBAL, String> {
    if bytes == 0 {
        return Err("剪贴板数据为空".into());
    }
    unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes).map_err(|e| e.to_string()) }
}

/// 把文件路径列表写进剪贴板。cut=true 时额外写 Preferred DropEffect=MOVE，
/// Explorer 粘贴时会把文件移动而不是复制。
pub fn write_file_drop(paths: &[String], cut: bool) -> Result<usize, String> {
    let mut list: Vec<u16> = Vec::new();
    for p in paths {
        if p.trim().is_empty() {
            continue;
        }
        list.extend(p.replace('/', "\\").encode_utf16());
        list.push(0);
    }
    if list.is_empty() {
        return Err("没有可复制的文件".into());
    }
    list.push(0); // 额外一个 NUL 表示列表结束

    let header = std::mem::size_of::<DropFiles>();
    let list_bytes = list.len() * 2;
    let total = header + list_bytes;

    unsafe {
        // 先拿到剪贴板所有权，再做内存分配，失败路径不会留下未释放的句柄
        if OpenClipboard(HWND::default()).is_err() {
            return Err("系统剪贴板被其它程序占用，请重试".into());
        }

        let hdrop = alloc_global(total)?;
        let base = GlobalLock(hdrop) as *mut u8;
        if base.is_null() {
            let _ = CloseClipboard();
            return Err("无法锁定剪贴板内存".into());
        }
        let df = DropFiles {
            p_files: header as u32,
            pt_x: 0,
            pt_y: 0,
            f_nc: 0,
            f_wide: 1,
        };
        std::ptr::copy_nonoverlapping(&df as *const _ as *const u8, base, header);
        std::ptr::copy_nonoverlapping(list.as_ptr() as *const u8, base.add(header), list_bytes);
        let _ = GlobalUnlock(hdrop);

        let heffect = alloc_global(4)?;
        let ep = GlobalLock(heffect) as *mut u32;
        if ep.is_null() {
            let _ = CloseClipboard();
            return Err("无法锁定剪贴板内存".into());
        }
        *ep = if cut { DROPEFFECT_MOVE } else { DROPEFFECT_COPY };
        let _ = GlobalUnlock(heffect);

        let _ = EmptyClipboard();
        let ok_main = SetClipboardData(CF_HDROP_U32, HANDLE(hdrop.0)).is_ok();
        let fmt = RegisterClipboardFormatW(w!("Preferred DropEffect"));
        let mut ok_effect = true;
        if fmt != 0 {
            ok_effect = SetClipboardData(fmt, HANDLE(heffect.0)).is_ok();
        }
        let _ = CloseClipboard();

        if !ok_main {
            return Err("写入文件剪贴板失败".into());
        }
        if !ok_effect {
            // 退化为普通复制，仍然可用，不向用户报错
            eprintln!("DeskAura: Preferred DropEffect 写入失败");
        }
    }
    Ok(paths.len())
}

/// 读取剪贴板里的文件列表与剪切标记（包括从 Explorer 复制来的文件）
pub fn read_file_drop() -> Result<ClipboardFiles, String> {
    let mut paths: Vec<String> = Vec::new();
    let mut cut = false;
    unsafe {
        if IsClipboardFormatAvailable(CF_HDROP_U32).is_err() {
            return Ok(ClipboardFiles { paths, cut });
        }
        if OpenClipboard(HWND::default()).is_err() {
            // 读取失败要报错，不能伪装成「剪贴板里没有文件」，
            // 否则前端会把刚复制好的状态清掉、粘贴项被误置灰
            return Err("系统剪贴板暂时被占用".into());
        }
        if let Ok(h) = GetClipboardData(CF_HDROP_U32) {
            if !h.is_invalid() {
                let base = GlobalLock(HGLOBAL(h.0)) as *const u8;
                if !base.is_null() {
                    let df = &*(base as *const DropFiles);
                    // f_wide=0 是 ANSI 路径，按 UTF-16 读会得到乱码，宁可不识别
                    if df.f_wide != 1 {
                        let _ = GlobalUnlock(HGLOBAL(h.0));
                        let _ = CloseClipboard();
                        return Ok(ClipboardFiles { paths, cut });
                    }
                    let off = (df.p_files as usize).max(std::mem::size_of::<DropFiles>());
                    let list = base.add(off) as *const u16;
                    let mut i = 0usize;
                    while i < 65536 {
                        let start = i;
                        while i < 65536 && *list.add(i) != 0 {
                            i += 1;
                        }
                        if i == start {
                            break; // 双 NUL，列表结束
                        }
                        let slice = std::slice::from_raw_parts(list.add(start), i - start);
                        let s = String::from_utf16_lossy(slice);
                        if !s.trim().is_empty() {
                            paths.push(s);
                        }
                        i += 1;
                    }
                    let _ = GlobalUnlock(HGLOBAL(h.0));
                }
            }
        }
        let fmt = RegisterClipboardFormatW(w!("Preferred DropEffect"));
        if fmt != 0 {
            if let Ok(h) = GetClipboardData(fmt) {
                if !h.is_invalid() {
                    let p = GlobalLock(HGLOBAL(h.0)) as *const u32;
                    if !p.is_null() {
                        cut = *p == DROPEFFECT_MOVE;
                        let _ = GlobalUnlock(HGLOBAL(h.0));
                    }
                }
            }
        }
        let _ = CloseClipboard();
    }
    Ok(ClipboardFiles { paths, cut })
}

fn double_null(paths: &[String]) -> Vec<u16> {
    let mut v: Vec<u16> = Vec::new();
    for p in paths {
        v.extend(p.replace('/', "\\").encode_utf16());
        v.push(0);
    }
    v.push(0);
    v
}

/// 用 Shell 文件操作粘贴：支持目录、保留撤销记录，剪切时是真的移动。
fn shell_file_op(paths: &[String], dest: &str, cut: bool) -> Result<(), String> {
    let from = double_null(paths);
    let to = double_null(&[dest.to_string()]);
    unsafe {
        let mut op = SHFILEOPSTRUCTW {
            hwnd: HWND::default(),
            wFunc: if cut { FO_MOVE } else { FO_COPY },
            pFrom: PCWSTR(from.as_ptr()),
            pTo: PCWSTR(to.as_ptr()),
            fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT).0 as u16,
            fAnyOperationsAborted: windows::Win32::Foundation::BOOL(0),
            hNameMappings: std::ptr::null_mut(),
            lpszProgressTitle: PCWSTR::null(),
        };
        let res = SHFileOperationW(&mut op);
        if res != 0 {
            return Err(format!("粘贴失败（错误码 {}）", res));
        }
        if op.fAnyOperationsAborted.as_bool() {
            return Err("粘贴已取消".into());
        }
    }
    Ok(())
}

fn clear_clipboard() {
    unsafe {
        if OpenClipboard(HWND::default()).is_ok() {
            let _ = EmptyClipboard();
            let _ = CloseClipboard();
        }
    }
}

/// ShellExecuteW 返回值 <= 32 时的中文说明，避免前端只看到「操作失败」却说不出原因
fn shell_error_text(code: isize) -> &'static str {
    match code {
        0 => "系统内存不足",
        2 => "文件不存在",
        3 => "路径不存在",
        5 => "拒绝访问（可能需要管理员权限）",
        8 => "系统内存不足",
        11 => "文件格式无效",
        26 => "文件被其它程序独占占用",
        27 => "文件关联不完整",
        28 => "操作超时",
        29 => "DDE 事务失败",
        30 => "DDE 正忙，请稍后重试",
        31 => "系统没有为该类型登记此操作（例如这台机器缺少默认程序）",
        32 => "找不到所需的系统组件",
        _ => "系统拒绝执行",
    }
}

fn shell_exec(verb: &str, file: &str, params: &str) -> Result<(), String> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let wv = wide_z(verb);
        let wf = wide_z(file);
        let wp = if params.is_empty() {
            Vec::new()
        } else {
            wide_z(params)
        };
        let pp = if wp.is_empty() {
            PCWSTR::null()
        } else {
            PCWSTR(wp.as_ptr())
        };
        let ret = ShellExecuteW(
            HWND::default(),
            PCWSTR(wv.as_ptr()),
            PCWSTR(wf.as_ptr()),
            pp,
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
        let code = ret.0 as isize;
        if code <= 32 {
            return Err(format!("{}（错误码 {}）", shell_error_text(code), code));
        }
        Ok(())
    }
}

/// 数一下本进程里现存的对话框窗口（类名 #32770）。
/// 属性页可能创建在调用线程上，需要给消息泵一个退出条件。
unsafe fn own_process_dialog_count() -> i32 {
    use windows::Win32::System::Threading::GetCurrentProcessId;
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetClassNameW, GetWindowThreadProcessId,
    };

    struct Ctx {
        pid: u32,
        found: i32,
    }

    unsafe extern "system" fn cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = unsafe { &mut *(lparam.0 as *mut Ctx) };
        let mut cls = [0u16; 64];
        let n = unsafe { GetClassNameW(hwnd, &mut cls) };
        if n > 0 {
            let name = String::from_utf16_lossy(&cls[..n as usize]);
            if name == "#32770" {
                let mut pid = 0u32;
                unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
                if pid == ctx.pid {
                    ctx.found += 1;
                }
            }
        }
        BOOL(1)
    }

    let mut ctx = Ctx { pid: GetCurrentProcessId(), found: 0 };
    let _ = EnumWindows(Some(cb), LPARAM(&mut ctx as *mut _ as isize));
    ctx.found
}

/// 抽干一次线程消息队列，避免属性页创建在本线程时假死
unsafe fn pump_once() {
    use windows::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, PeekMessageW, TranslateMessage, MSG, PM_REMOVE,
    };
    let mut msg = MSG::default();
    while PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_REMOVE).as_bool() {
        let _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
}

// ===================== Tauri 命令 =====================

#[tauri::command]
pub fn copy_files_to_clipboard(paths: Vec<String>, cut: bool) -> Result<usize, String> {
    write_file_drop(&paths, cut)
}

#[tauri::command]
pub fn get_clipboard_files() -> Result<ClipboardFiles, String> {
    read_file_drop()
}

/// target_dir 为空时粘贴到当前用户的桌面目录
#[tauri::command]
pub fn paste_clipboard_files(target_dir: Option<String>) -> Result<usize, String> {
    let clip = read_file_drop()?;
    if clip.paths.is_empty() {
        return Err("剪贴板里没有文件，请先复制或剪切".into());
    }
    let dest: PathBuf = match target_dir {
        Some(d) if !d.trim().is_empty() => PathBuf::from(d),
        _ => dirs::desktop_dir().ok_or("无法获取桌面目录")?,
    };
    if !dest.is_dir() {
        fs::create_dir_all(&dest).map_err(|e| e.to_string())?;
    }
    let dest_str = dest.to_string_lossy().to_string();
    shell_file_op(&clip.paths, &dest_str, clip.cut)?;
    if clip.cut {
        clear_clipboard(); // 和 Explorer 一致：剪切粘贴完就清空，避免重复粘贴
    }
    Ok(clip.paths.len())
}

#[tauri::command]
pub fn copy_text_file_content(path: String) -> Result<usize, String> {
    let meta = fs::metadata(&path).map_err(|e| e.to_string())?;
    if meta.len() > 512 * 1024 {
        return Err("文件超过 512KB，请改用「复制」".into());
    }
    let bytes = fs::read(&path).map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&bytes).to_string();
    write_clipboard_unicode_text(&text)?;
    Ok(text.chars().count())
}

/// 打开「属性」对话框。
///
/// 必须用 SHObjectProperties 而不是 ShellExecuteW("properties")：
/// 实测 ShellExecuteW 走该动词在部分机器上直接返回 31（SE_ERR_NOASSOC，
/// 系统没有登记这个动词），表现为点「属性」毫无反应。SHObjectProperties
/// 是 Shell 官方给出的属性对话框入口，逐类型（含文件夹、快捷方式、邮件文件）都能弹。
#[tauri::command]
pub fn show_item_properties(path: String) -> Result<(), String> {
    let norm = path.replace('/', "\\");
    if !std::path::Path::new(&norm).exists() {
        return Err("文件或文件夹已不存在，可能已被移动或删除".into());
    }

    let wide = wide_z(&norm);
    let (tx, rx) = std::sync::mpsc::channel::<bool>();
    std::thread::Builder::new()
        .name("deskaura-properties".into())
        .spawn(move || unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let ok = SHObjectProperties(
                HWND::default(),
                SHOP_FILEPATH,
                PCWSTR(wide.as_ptr()),
                PCWSTR::null(),
            )
            .as_bool();
            let _ = tx.send(ok);
            if ok {
                // 等属性页出现（最长 8 秒），随后只要属性页还在就继续泵消息，
                // 用户关掉后自然退出——这样即使属性页创建在本线程也不会白屏假死
                let start = std::time::Instant::now();
                let mut seen = false;
                loop {
                    pump_once();
                    if own_process_dialog_count() > 0 {
                        seen = true;
                    } else if seen || start.elapsed() > std::time::Duration::from_secs(8) {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
            }
            CoUninitialize();
        })
        .map_err(|e| format!("无法创建属性窗口线程：{}", e))?;

    match rx.recv_timeout(std::time::Duration::from_millis(2500)) {
        Ok(true) => Ok(()),
        // 超时说明属性对话框正在 shell 线程上等用户操作，按成功处理
        Err(_) => Ok(()),
        Ok(false) => Err("系统未能打开属性窗口（该对象可能已被锁定或被策略禁用）".into()),
    }
}

#[tauri::command]
pub fn print_item(path: String) -> Result<(), String> {
    shell_exec("print", &path, "")
}

#[tauri::command]
pub fn open_with_notepad(path: String) -> Result<(), String> {
    if !std::path::Path::new(&path).exists() {
        return Err("文件已不存在".into());
    }
    // 直接拉起记事本，不经过 Shell 动词：路径里带空格 / 引号也不会串参数
    Command::new("notepad.exe")
        .arg(&path)
        .spawn()
        .map_err(|e| format!("无法启动记事本：{}", e))?;
    Ok(())
}

#[tauri::command]
pub fn set_desktop_wallpaper(path: String) -> Result<(), String> {
    let mut wide = wide_z(&path.replace('/', "\\"));
    unsafe {
        SystemParametersInfoW(
            SYSTEM_PARAMETERS_INFO_ACTION(0x0014), // SPI_SETDESKWALLPAPER
            0,
            Some(wide.as_mut_ptr() as *mut c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0x01 | 0x02), // SPIF_UPDATEINIFILE | SPIF_SENDCHANGE
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// 用系统自带的 bsdtar 解压 zip 到同目录下的同名文件夹（不弹控制台窗口）
#[tauri::command]
pub fn extract_archive(path: String) -> Result<String, String> {
    let src = PathBuf::from(&path);
    if !src.is_file() {
        return Err("压缩包不存在".into());
    }
    let parent = src.parent().ok_or("无法获取所在文件夹")?;
    let stem = src
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or("无法解析压缩包名称")?;
    let mut dest = parent.join(stem);
    let mut n = 2;
    while dest.exists() {
        dest = parent.join(format!("{} ({})", stem, n));
        n += 1;
        if n > 99 {
            return Err("同名文件夹太多，请手动指定位置".into());
        }
    }
    fs::create_dir_all(&dest).map_err(|e| e.to_string())?;
    let dest_str = dest.to_string_lossy().to_string();
    let out = Command::new("tar.exe")
        .args(["-xf", &path, "-C", &dest_str])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        let _ = fs::remove_dir_all(&dest);
        return Err(format!(
            "解压失败：{}",
            String::from_utf8_lossy(&out.stderr).trim().chars().take(120).collect::<String>()
        ));
    }
    Ok(dest_str)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 保存测试前剪贴板里的文字，测完还原，避免破坏用户正在复制的内容
    fn current_text() -> Option<String> {
        unsafe {
            if IsClipboardFormatAvailable(13).is_err() || OpenClipboard(HWND::default()).is_err() {
                return None;
            }
            let out = match GetClipboardData(13) {
                Ok(h) if !h.is_invalid() => {
                    let p = GlobalLock(HGLOBAL(h.0)) as *const u16;
                    if p.is_null() {
                        None
                    } else {
                        let mut n = 0usize;
                        while n < 65536 && *p.add(n) != 0 {
                            n += 1;
                        }
                        let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, n));
                        let _ = GlobalUnlock(HGLOBAL(h.0));
                        Some(s)
                    }
                }
                _ => None,
            };
            let _ = CloseClipboard();
            out
        }
    }

    #[test]
    fn file_drop_roundtrip() {
        let backup = current_text();
        let paths = vec![
            r"C:\Windows\System32\notepad.exe".to_string(),
            r"C:\Windows\System32\drivers\etc\hosts".to_string(),
        ];
        assert!(write_file_drop(&paths, true).is_ok(), "写入剪切剪贴板失败");
        let cut = read_file_drop().expect("读取剪切剪贴板失败");
        assert_eq!(cut.paths, paths, "路径列表往返不一致");
        assert!(cut.cut, "剪切标记应为 DROPEFFECT_MOVE");

        assert!(write_file_drop(&paths[..1], false).is_ok(), "写入复制剪贴板失败");
        let copied = read_file_drop().expect("读取复制剪贴板失败");
        assert_eq!(copied.paths.len(), 1);
        assert!(!copied.cut, "复制标记应为 DROPEFFECT_COPY");

        // 真实粘贴：用临时目录验证 Shell 文件操作确实把文件落盘
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis();
        let root = std::env::temp_dir().join(format!("deskaura_clip_probe_{}", stamp));
        let src_dir = root.join("src");
        let dst_dir = root.join("dst");
        fs::create_dir_all(&src_dir).expect("无法创建测试源目录");
        fs::create_dir_all(&dst_dir).expect("无法创建测试目标目录");
        let src_file = src_dir.join("probe.txt");
        fs::write(&src_file, b"deskaura clipboard probe").expect("无法创建测试文件");
        assert!(write_file_drop(&[src_file.to_string_lossy().to_string()], false).is_ok());
        let pasted = paste_clipboard_files(Some(dst_dir.to_string_lossy().to_string()))
            .expect("粘贴命令失败");
        assert_eq!(pasted, 1);
        assert!(dst_dir.join("probe.txt").exists(), "粘贴后目标文件不存在");
        let _ = fs::remove_dir_all(&root);

        if let Some(t) = backup {
            let _ = write_clipboard_unicode_text(&t);
        } else {
            clear_clipboard();
        }
    }

    /// 真实弹一次「属性」：锁定 SHObjectProperties 这条链路可用。
    /// 背景：ShellExecuteW("properties") 在本机返回 31(SE_ERR_NOASSOC)，
    /// 表现为右键点「属性」完全没反应，所以必须有测试守着。
    #[test]
    fn properties_dialog_opens() {
        use windows::Win32::Foundation::WPARAM;
        use windows::Win32::System::Threading::GetCurrentProcessId;
        use windows::Win32::UI::WindowsAndMessaging::{
            EnumWindows, GetClassNameW, GetWindowTextLengthW, GetWindowTextW,
            GetWindowThreadProcessId, PostMessageW, WM_CLOSE,
        };

        struct Ctx {
            pid: u32,
            hits: Vec<(HWND, String)>,
        }

        unsafe extern "system" fn cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
            let ctx = unsafe { &mut *(lparam.0 as *mut Ctx) };
            let mut cls = [0u16; 64];
            let n = unsafe { GetClassNameW(hwnd, &mut cls) };
            if n > 0 && String::from_utf16_lossy(&cls[..n as usize]) == "#32770" {
                let mut pid = 0u32;
                unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
                if pid == ctx.pid {
                    let len = unsafe { GetWindowTextLengthW(hwnd) }.max(0) as usize;
                    let mut buf = vec![0u16; len + 1];
                    let got = unsafe { GetWindowTextW(hwnd, &mut buf) }.max(0) as usize;
                    ctx.hits.push((hwnd, String::from_utf16_lossy(&buf[..got])));
                }
            }
            BOOL(1)
        }

        let dir = std::env::temp_dir().join(format!("deskaura_props_probe_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        // 覆盖三类最容易出问题的对象：文件夹、带空格与中文的文件、子目录
        let sub = dir.join("邮件 收件箱");
        fs::create_dir_all(&sub).unwrap();
        let spaced = dir.join("我的 报告 2026.txt");
        fs::write(&spaced, b"probe").unwrap();

        let cases = vec![
            ("文件夹", dir.to_string_lossy().to_string()),
            ("带空格+中文的文件", spaced.to_string_lossy().to_string()),
            ("带空格+中文的子文件夹", sub.to_string_lossy().to_string()),
        ];

        for (label, target) in cases {
            show_item_properties(target.clone())
                .unwrap_or_else(|e| panic!("{} 属性命令返回失败：{}", label, e));

            let mut found: Option<(HWND, String)> = None;
            for _ in 0..40 {
                std::thread::sleep(std::time::Duration::from_millis(100));
                let mut ctx = Ctx { pid: unsafe { GetCurrentProcessId() }, hits: Vec::new() };
                unsafe {
                    let _ = EnumWindows(Some(cb), LPARAM(&mut ctx as *mut _ as isize));
                }
                if let Some(h) = ctx.hits.into_iter().next() {
                    found = Some(h);
                    break;
                }
            }

            let (hwnd, title) = found.unwrap_or_else(|| panic!("{}：属性对话框没有出现", label));
            println!("{} 属性对话框已弹出：{}", label, title);
            assert!(
                title.contains("属性") || title.to_lowercase().contains("properties"),
                "{} 对话框标题不符合预期：{}",
                label,
                title
            );
            unsafe {
                let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }

        let _ = fs::remove_dir_all(&dir);
    }
}
