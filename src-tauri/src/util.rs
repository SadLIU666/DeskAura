//! 跨模块共用的小工具：时间戳、唯一文件名、隐藏/系统属性判断、URL 安全的 base64。

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// URL 安全的 base64（无填充）：自定义协议地址里放路径 / 文件名时用，
/// 路径里的中文、反斜杠、冒号不会把 URL 结构搞坏
pub fn b64url_encode(s: &str) -> String {
    URL_SAFE_NO_PAD.encode(s.as_bytes())
}

pub fn b64url_decode(s: &str) -> Option<String> {
    let raw = URL_SAFE_NO_PAD.decode(s).ok()?;
    String::from_utf8(raw).ok()
}

/// 去掉 `canonicalize` 带上的扩展路径前缀。
///
/// 文件 API 认 `\\?\C:\...` 和 `\\?\UNC\server\share`，
/// Shell 的图标解析（`SHCreateItemFromParsingName`）不认：
/// 搜索索引如果把这种路径交给图标协议，快捷方式就会抽失败，页面只能退回 emoji。
pub fn strip_verbatim_prefix(path: &Path) -> PathBuf {
    PathBuf::from(strip_verbatim_prefix_str(&path.to_string_lossy()))
}

pub fn strip_verbatim_prefix_str(path: &str) -> String {
    if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
        return format!(r"\\{rest}");
    }
    if let Some(rest) = path.strip_prefix(r"\\?\") {
        return rest.to_string();
    }
    path.to_string()
}

/// 当前 Unix 时间戳（毫秒）；系统时钟早于纪元时返回 0
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 与资源管理器默认视图保持一致：带「隐藏」或「系统」属性的条目不展示、也不自动归类。
/// 典型例子是目录里的 `desktop.ini` 和程序偷偷放在桌面的 `.ico` —— 资源管理器看不见，
/// DeskAura 之前只看文件名，于是多出一个用户点不到的幽灵图标。
pub fn hidden_or_system_from_attrs(attrs: u32) -> bool {
    const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
    const FILE_ATTRIBUTE_SYSTEM: u32 = 0x4;
    attrs & FILE_ATTRIBUTE_HIDDEN != 0 || attrs & FILE_ATTRIBUTE_SYSTEM != 0
}

/// 按已取到的元数据判断（扫描目录时避免多一次 stat）
pub fn metadata_is_hidden(md: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        hidden_or_system_from_attrs(md.file_attributes())
    }
    #[cfg(not(windows))]
    {
        let _ = md;
        false
    }
}

/// 修改时间（秒）。扫描时和隐藏属性共用同一次 `metadata()`，不要再单独 stat。
pub fn metadata_modified_secs(md: &fs::Metadata) -> u64 {
    md.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// 按路径判断（读不到元数据时按「不隐藏」处理，宁可多显示也不静默丢文件）
pub fn is_hidden_or_system(path: &Path) -> bool {
    match fs::metadata(path) {
        Ok(md) => metadata_is_hidden(&md),
        Err(_) => false,
    }
}

/// 在 `dir` 里给 `file_name` 找一个不存在的路径：原名可用就直接用，
/// 否则按资源管理器的习惯在扩展名前追加 ` (2)`、` (3)`……
pub fn unique_path(dir: &Path, file_name: &str) -> PathBuf {
    let cand = Path::new(file_name);
    let (stem, ext) = match cand.extension().and_then(|e| e.to_str()) {
        Some(ext) => (
            cand.file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string(),
            format!(".{ext}"),
        ),
        None => (file_name.to_string(), String::new()),
    };
    let mut path = dir.join(file_name);
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("{stem} ({n}){ext}"));
        n += 1;
    }
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    fn probe_dir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("deskaura_util_{}_{}", tag, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn unique_path_appends_counter_before_extension() {
        let dir = probe_dir("ext");
        // 目录为空：原名可用
        assert_eq!(unique_path(&dir, "报告.md"), dir.join("报告.md"));
        std::fs::write(dir.join("报告.md"), "").unwrap();
        std::fs::write(dir.join("报告 (2).md"), "").unwrap();
        assert_eq!(unique_path(&dir, "报告.md"), dir.join("报告 (3).md"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unique_path_handles_names_without_extension() {
        let dir = probe_dir("plain");
        std::fs::create_dir(dir.join("新建文件夹")).unwrap();
        assert_eq!(unique_path(&dir, "新建文件夹"), dir.join("新建文件夹 (2)"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn now_ms_is_a_recent_unix_timestamp() {
        let secs = now_ms() / 1000;
        // 2025-01-01 之后，且不超过当前时刻 1 天（防单位写错）
        assert!(secs > 1_735_689_600);
        assert!(
            secs < SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_secs()
                + 86_400
        );
    }

    #[test]
    fn b64url_roundtrips_windows_paths_with_chinese() {
        let path = r"C:\Users\张三\桌面\发票 2024.pdf";
        let enc = b64url_encode(path);
        // URL 安全的 base64 不含 + / =，放进自定义协议地址不会破坏结构
        assert!(!enc.contains(['+', '/', '=']));
        assert_eq!(b64url_decode(&enc).as_deref(), Some(path));
    }

    #[test]
    fn b64url_decode_rejects_garbage() {
        assert!(b64url_decode("这不是 base64").is_none());
    }

    #[test]
    fn strip_verbatim_prefix_turns_extended_paths_back_into_shell_paths() {
        let plain = r"C:\ProgramData\QQ.lnk";
        assert_eq!(strip_verbatim_prefix_str(plain), plain);
        assert_eq!(
            strip_verbatim_prefix_str(r"\\?\C:\ProgramData\QQ.lnk"),
            plain
        );
        assert_eq!(
            strip_verbatim_prefix_str(r"\\?\UNC\server\share\QQ.lnk"),
            r"\\server\share\QQ.lnk"
        );
        assert_eq!(
            strip_verbatim_prefix_str(r"\\server\share\QQ.lnk"),
            r"\\server\share\QQ.lnk"
        );
    }

    #[test]
    fn hidden_flag_only_covers_hidden_and_system() {
        assert!(hidden_or_system_from_attrs(0x2)); // Hidden
        assert!(hidden_or_system_from_attrs(0x4)); // System
        assert!(hidden_or_system_from_attrs(0x6)); // 两者都有
        assert!(!hidden_or_system_from_attrs(0x20)); // Archive（普通文件）
        assert!(!hidden_or_system_from_attrs(0x10)); // Directory
        assert!(!hidden_or_system_from_attrs(0x0));
    }

    #[test]
    fn reads_the_attribute_from_the_real_file() {
        use windows::core::HSTRING;
        use windows::Win32::Storage::FileSystem::{
            SetFileAttributesW, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_NORMAL,
        };

        let dir = probe_dir("attr");
        let f = dir.join("zcode.ico");
        std::fs::write(&f, b"x").unwrap();
        assert!(!is_hidden_or_system(&f), "刚写的普通文件不应算隐藏");

        let h = HSTRING::from(f.as_path());
        unsafe { SetFileAttributesW(&h, FILE_ATTRIBUTE_HIDDEN).unwrap() };
        assert!(
            is_hidden_or_system(&f),
            "打上 Hidden 属性后应识别出来（与资源管理器同款判断）"
        );

        unsafe { SetFileAttributesW(&h, FILE_ATTRIBUTE_NORMAL).unwrap() };
        let _ = std::fs::remove_dir_all(&dir);
    }
}
