//! 跨模块共用的小工具：时间戳、同目录内的唯一文件名。

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// 当前 Unix 时间戳（毫秒）；系统时钟早于纪元时返回 0
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 在 `dir` 里给 `file_name` 找一个不存在的路径：原名可用就直接用，
/// 否则按资源管理器的习惯在扩展名前追加 ` (2)`、` (3)`……
pub fn unique_path(dir: &Path, file_name: &str) -> PathBuf {
    let cand = Path::new(file_name);
    let (stem, ext) = match cand.extension().and_then(|e| e.to_str()) {
        Some(ext) => (
            cand.file_stem().unwrap_or_default().to_string_lossy().to_string(),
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
        let dir = std::env::temp_dir().join(format!("deskaura_util_{}_{}", tag, std::process::id()));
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
        assert!(secs < SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() + 86_400);
    }
}
