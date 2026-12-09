//! 文件 / 文件夹的新建、移动、重命名、回收站、彻底删除与外壳动作。

use crate::organizer::ensure_bundle_folder;
use std::fs;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{BOOL, HWND};
use windows::Win32::UI::Shell::{
    SHFileOperationW, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_SILENT, FO_DELETE, SHFILEOPSTRUCTW,
};

#[tauri::command(async)]
pub fn create_new_file_folder(base_dir: String, kind: String) -> Result<String, String> {
    let root = if base_dir.trim().is_empty() {
        dirs::desktop_dir().ok_or("无法获取桌面目录")?
    } else {
        PathBuf::from(base_dir)
    };
    let folder = ensure_bundle_folder(&root)?;
    let target = if kind == "file" {
        let f = crate::util::unique_path(&folder, "新建文本文档.txt");
        fs::write(&f, "").map_err(|e| e.to_string())?;
        f
    } else {
        let sub = crate::util::unique_path(&folder, "新建文件夹");
        fs::create_dir_all(&sub).map_err(|e| e.to_string())?;
        sub
    };
    let _ = Command::new("explorer").arg(&folder).spawn();
    Ok(target.to_string_lossy().to_string())
}

/// 桌面空白右键「新建」：在桌面（或归类文件夹）里直接创建条目。
/// 不使用系统 shell 的新建流程 —— 原生桌面图标被隐藏时那条路会以 16389 失败。
#[tauri::command(async)]
pub fn create_desktop_item(kind: String, in_bundle: bool) -> Result<String, String> {
    let desktop = dirs::desktop_dir().ok_or("无法获取桌面目录")?;
    let root = if in_bundle {
        ensure_bundle_folder(&desktop)?
    } else {
        desktop
    };

    let (base, ext) = match kind.as_str() {
        "folder" => ("新建文件夹", ""),
        "text" => ("新建文本文档", ".txt"),
        "md" => ("新建 Markdown 文档", ".md"),
        other => return Err(format!("未知的新建类型：{}", other)),
    };

    let target = crate::util::unique_path(&root, &format!("{}{}", base, ext));

    if ext.is_empty() {
        fs::create_dir_all(&target).map_err(|e| e.to_string())?;
    } else {
        fs::write(&target, "").map_err(|e| e.to_string())?;
    }
    Ok(target.to_string_lossy().to_string())
}

/// 移动核心。`policy` 决定目标已存在同名项时的处理方式：
/// - `error`（默认）：报错，由前端弹冲突对话框
/// - `skip`：跳过，返回 Ok(None)
/// - `rename`：自动改成「原名 (2).扩展名」
/// - `overwrite`：删除目标文件后覆盖（同名文件夹不覆盖，避免误删目录）
fn move_with_policy(src: &Path, target: &Path, policy: &str) -> Result<Option<PathBuf>, String> {
    if !target.is_dir() {
        return Err("目标路径不是有效文件夹".into());
    }
    if src == target || target.starts_with(src) {
        return Err("不能将文件夹移入自身内部".into());
    }
    let file_name = src.file_name().ok_or("无效文件路径")?;
    let mut dest = target.join(file_name);
    if src == dest {
        return Ok(Some(dest));
    }
    if dest.exists() {
        match policy {
            "skip" => return Ok(None),
            "rename" => {
                let name = file_name.to_string_lossy();
                dest = crate::util::unique_path(target, &name);
            }
            "overwrite" => {
                if dest.is_dir() {
                    return Err("目标位置已存在同名文件夹，无法覆盖".into());
                }
                fs::remove_file(&dest).map_err(|e| format!("覆盖同名文件失败：{}", e))?;
            }
            _ => return Err("目标文件夹已存在同名文件".into()),
        }
    }
    if fs::rename(src, &dest).is_err() {
        if src.is_dir() {
            return Err("不支持跨磁盘移动非空文件夹".into());
        }
        fs::copy(src, &dest).map_err(|e| e.to_string())?;
        fs::remove_file(src).map_err(|e| e.to_string())?;
    }
    Ok(Some(dest))
}

/// 移动条目。`policy` 省略时保持旧行为（同名直接报错），前端据此弹出冲突对话框。
/// 返回空字符串表示按 `skip` 策略跳过了该项。
#[tauri::command]
pub async fn move_item_to_folder(
    src_path: String,
    target_dir: String,
    policy: Option<String>,
) -> Result<String, String> {
    let pol = policy.as_deref().unwrap_or("error");
    Ok(
        move_with_policy(Path::new(&src_path), Path::new(&target_dir), pol)?
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default(),
    )
}

/// 移动前查同名冲突：返回目标位置的完整路径，没有冲突返回 None。
#[tauri::command(async)]
pub fn find_move_conflict(src_path: String, target_dir: String) -> Result<Option<String>, String> {
    let src = Path::new(&src_path);
    let target = Path::new(&target_dir);
    if !target.is_dir() {
        return Err("目标路径不是有效文件夹".into());
    }
    let name = src.file_name().ok_or("无效文件路径")?;
    let dest = target.join(name);
    Ok(if dest.exists() {
        Some(dest.to_string_lossy().to_string())
    } else {
        None
    })
}

#[tauri::command(async)]
pub fn rename_item(src_path: String, new_name: String) -> Result<String, String> {
    let src = Path::new(&src_path);
    let parent = src.parent().ok_or("无法获取父目录")?;
    let trimmed = new_name.trim();
    if trimmed.is_empty() {
        return Err("名称不能为空".into());
    }
    let mut final_name = trimmed.to_string();
    if let Some(ext) = src.extension().and_then(|e| e.to_str()) {
        if ext.eq_ignore_ascii_case("lnk") && !final_name.to_lowercase().ends_with(".lnk") {
            final_name.push_str(".lnk");
        }
    }
    let dest = parent.join(&final_name);
    if dest.exists() {
        return Err("同名文件或文件夹已存在".into());
    }
    fs::rename(src, &dest).map_err(|e| e.to_string())?;
    Ok(dest.to_string_lossy().to_string())
}

/// SHFileOperationW 的返回码翻译成可操作的建议（错误码原样附上，方便进一步排查）
fn file_op_error_text(code: i32) -> &'static str {
    match code {
        2 => "文件已不存在，可能被其它程序移动或删除",
        3 => "路径不存在",
        5 => "拒绝访问：公共桌面的快捷方式等系统位置需要管理员权限",
        32 => "文件正被其它程序占用",
        33 => "文件被锁定（正被其它程序独占）",
        80 => "目标已存在同名项",
        124 => "操作被取消（可能被安全软件或系统弹窗拦截）",
        1223 => "操作被取消（没有界面的取消，常见于安全软件拦截）",
        -2147418113 => "系统内部错误：该盘的回收站可能被禁用或已损坏",
        _ => "系统拒绝执行",
    }
}

#[tauri::command]
pub async fn trash_item(path: String) -> Result<(), String> {
    let norm = path.replace('/', "\\");
    let wide = crate::file_actions::double_null(std::slice::from_ref(&norm));
    unsafe {
        let mut op = SHFILEOPSTRUCTW {
            hwnd: HWND::default(),
            wFunc: FO_DELETE,
            pFrom: PCWSTR(wide.as_ptr()),
            pTo: PCWSTR::null(),
            fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT).0 as u16,
            fAnyOperationsAborted: BOOL(0),
            hNameMappings: std::ptr::null_mut(),
            lpszProgressTitle: PCWSTR::null(),
        };
        let res = SHFileOperationW(&mut op);
        if res != 0 {
            crate::diag::log("file", format!("移入回收站失败 {}：错误码 {}", norm, res));
            return Err(format!(
                "{}（错误码 {} / 0x{:X}）",
                file_op_error_text(res),
                res,
                res
            ));
        }
        // 返回 0 但被中止也是「什么都没发生」：以前这里当成成功，
        // 用户看到「已移入回收站」而文件还在，就是现在反馈的现象之一
        if op.fAnyOperationsAborted.as_bool() {
            crate::diag::log("file", format!("移入回收站被中止 {}", norm));
            return Err("删除被中止：文件可能被占用，或被安全软件拦截".into());
        }
        if !norm.is_empty() && std::path::Path::new(&norm).exists() {
            crate::diag::log("file", format!("移入回收站后文件仍在 {}", norm));
            return Err(
                "系统报告删除成功，但文件仍然存在（可能被其它程序立即恢复或被拦截）".into(),
            );
        }
    }
    crate::diag::log("file", format!("已移入回收站 {}", norm));
    Ok(())
}

/// 明显不该被「彻底删除」的路径：盘根、Windows 目录、用户目录本身。
/// 前端有确认框，这里再兜一层，防止路径异常时一次删掉整棵目录树。
fn looks_too_dangerous(p: &Path) -> bool {
    let s = p.to_string_lossy().to_lowercase();
    let trimmed = s.trim_end_matches(['\\', '/']);
    // 盘根（C:\ 的父目录为空）或只有一级
    if p.parent().is_none() || trimmed.split(['\\', '/']).count() <= 1 {
        return true;
    }
    let critical: Vec<String> = ["WINDIR", "USERPROFILE", "SYSTEMROOT"]
        .iter()
        .filter_map(|k| std::env::var(k).ok())
        .map(|v| v.to_lowercase().trim_end_matches(['\\', '/']).to_string())
        .collect();
    critical.iter().any(|c| !c.is_empty() && c == trimmed)
}

/// 彻底删除（不进回收站）。目录会递归删除，因此只允许出现在显式确认之后。
#[tauri::command]
pub async fn delete_item_permanent(path: String) -> Result<(), String> {
    let p = PathBuf::from(path.replace('/', "\\"));
    if looks_too_dangerous(&p) {
        crate::diag::log("file", format!("彻底删除被拒绝（危险路径）{}", p.display()));
        return Err("为防误删，盘根目录、Windows 目录与用户目录本身不允许彻底删除".into());
    }
    if !p.exists() {
        crate::diag::log("file", format!("彻底删除失败（已不存在）{}", p.display()));
        return Err("文件已不存在，可能被其它程序移动或删除".into());
    }
    let is_dir = p.is_dir();
    let res = if is_dir {
        fs::remove_dir_all(&p)
    } else {
        fs::remove_file(&p)
    };
    res.map_err(|e| {
        crate::diag::log("file", format!("彻底删除失败 {}：{}", p.display(), e));
        match e.kind() {
            std::io::ErrorKind::PermissionDenied => {
                format!("拒绝访问：文件可能被占用或需要管理员权限（{}）", e)
            }
            _ => format!("删除失败：{}", e),
        }
    })?;
    crate::diag::log(
        "file",
        format!(
            "已彻底删除 {}（{}）",
            p.display(),
            if is_dir { "目录" } else { "文件" }
        ),
    );
    Ok(())
}

#[tauri::command(async)]
pub fn open_as_admin(path: String) -> Result<(), String> {
    crate::file_actions::shell_exec("runas", &path, "")
}

#[tauri::command(async)]
pub fn open_item(path: String) -> Result<(), String> {
    crate::file_actions::shell_exec("open", &path, "")
}

#[tauri::command(async)]
pub fn reveal_in_explorer(path: String) -> Result<(), String> {
    let norm = path.replace('/', "\\");
    if !Path::new(&norm).exists() {
        return Err("文件或文件夹已不存在，可能已被移动或删除".into());
    }
    // explorer 的 /select 必须和路径拼成同一个参数：分成两个参数或由 Rust
    // 自动加引号都会解析失败（带空格的路径尤其明显，表现就是「点了没反应」）
    Command::new("explorer")
        .raw_arg(format!("/select,\"{}\"", norm))
        .spawn()
        .map_err(|e| format!("无法打开资源管理器：{}", e))?;
    Ok(())
}

#[tauri::command(async)]
pub fn export_config_json(json_str: String) -> Result<String, String> {
    let desktop = dirs::desktop_dir().unwrap_or_else(|| PathBuf::from("."));
    let file_path = desktop.join("DeskAura_Backup.json");
    fs::write(&file_path, json_str).map_err(|e| e.to_string())?;
    let p_str = file_path.to_string_lossy().to_string();
    let _ = Command::new("explorer").args(["/select,", &p_str]).spawn();
    Ok(p_str)
}

#[tauri::command(async)]
pub fn save_note_to_bundle(title: String, content: String) -> Result<String, String> {
    let root = dirs::desktop_dir().ok_or("无法获取桌面目录")?;
    let folder = ensure_bundle_folder(&root)?;
    let safe_title: String = title
        .chars()
        .map(|c| if "\\/:*?\"<>|".contains(c) { '_' } else { c })
        .collect();
    let stem = if safe_title.trim().is_empty() {
        "桌面随记".to_string()
    } else {
        safe_title.trim().to_string()
    };
    let file = crate::util::unique_path(&folder, &format!("{}.md", stem));
    fs::write(&file, content).map_err(|e| e.to_string())?;
    Ok(file.to_string_lossy().to_string())
}

#[cfg(test)]
mod move_policy_tests {
    use super::move_with_policy;
    use std::fs;
    use std::path::PathBuf;

    fn probe_dir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("deskaura_move_{}_{}", tag, std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(path: &std::path::Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    /// 每次用例准备一套「源文件 + 目标同名文件」，保证策略之间互不影响
    fn setup(tag: &str) -> (PathBuf, PathBuf, PathBuf) {
        let root = probe_dir(tag);
        let src_dir = root.join("src");
        let dst_dir = root.join("dst");
        fs::create_dir_all(&src_dir).unwrap();
        fs::create_dir_all(&dst_dir).unwrap();
        let src = src_dir.join("报告.txt");
        write(&src, "新内容");
        write(&dst_dir.join("报告.txt"), "旧内容");
        (root, src, dst_dir)
    }

    #[test]
    fn default_policy_reports_conflict() {
        let (root, src, dst) = setup("error");
        let err = move_with_policy(&src, &dst, "error").unwrap_err();
        assert!(err.contains("同名"), "错误应说明同名冲突：{}", err);
        assert!(src.exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn skip_policy_leaves_both_files() {
        let (root, src, dst) = setup("skip");
        assert!(move_with_policy(&src, &dst, "skip").unwrap().is_none());
        assert!(src.exists());
        assert_eq!(fs::read_to_string(dst.join("报告.txt")).unwrap(), "旧内容");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rename_policy_appends_counter_before_extension() {
        let (root, src, dst) = setup("rename");
        let moved = move_with_policy(&src, &dst, "rename").unwrap().unwrap();
        assert_eq!(moved.file_name().unwrap().to_string_lossy(), "报告 (2).txt");
        assert_eq!(fs::read_to_string(&moved).unwrap(), "新内容");
        assert!(!src.exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn overwrite_policy_replaces_target_file() {
        let (root, src, dst) = setup("overwrite");
        let moved = move_with_policy(&src, &dst, "overwrite").unwrap().unwrap();
        assert_eq!(moved, dst.join("报告.txt"));
        assert_eq!(fs::read_to_string(&moved).unwrap(), "新内容");
        assert!(!src.exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn overwrite_refuses_to_replace_directory() {
        let (root, src, dst) = setup("overwrite_dir");
        fs::remove_file(dst.join("报告.txt")).unwrap();
        fs::create_dir_all(dst.join("报告.txt")).unwrap();
        let err = move_with_policy(&src, &dst, "overwrite").unwrap_err();
        assert!(err.contains("文件夹"), "应拒绝覆盖目录：{}", err);
        assert!(src.exists());
        let _ = fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
mod delete_guard_tests {
    use super::looks_too_dangerous;
    use std::path::Path;

    #[test]
    fn blocks_drive_roots_and_system_folders() {
        assert!(looks_too_dangerous(Path::new("C:\\")));
        assert!(looks_too_dangerous(Path::new("E:")));
        let windir = std::env::var("WINDIR").unwrap_or_default();
        let profile = std::env::var("USERPROFILE").unwrap_or_default();
        assert!(looks_too_dangerous(Path::new(&windir)));
        assert!(looks_too_dangerous(Path::new(&format!("{}\\", windir))));
        assert!(looks_too_dangerous(Path::new(&profile)));
    }

    #[test]
    fn allows_ordinary_files_and_folders() {
        let profile = std::env::var("USERPROFILE").unwrap_or_default();
        assert!(!looks_too_dangerous(Path::new(&format!(
            r"{}\Desktop\a.txt",
            profile
        ))));
        assert!(!looks_too_dangerous(Path::new(&format!(
            r"{}\Desktop\子目录",
            profile
        ))));
        assert!(!looks_too_dangerous(Path::new(r"D:\data\x.zip")));
    }
}
