//! 汉字全拼 / 首字母匹配（数据来自 Unicode Unihan kMandarin，去声调）。
//!
//! 搜索要支持「打拼音也能搜到」：原文子串、全拼、首字母三种都算命中。
//! 数据文件是按拼音分组的紧凑串（`mang:芒盲忙…|…`），首次使用时展开成哈希表。

use std::collections::HashMap;
use std::sync::OnceLock;

const DATA: &str = include_str!("pinyin_data.txt");

fn table() -> &'static HashMap<char, &'static str> {
    static TABLE: OnceLock<HashMap<char, &'static str>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut map = HashMap::new();
        for group in DATA.split('|') {
            if let Some((py, chars)) = group.split_once(':') {
                for ch in chars.chars() {
                    map.insert(ch, py);
                }
            }
        }
        map
    })
}

/// 名称的全拼串：汉字换成无声调拼音，其余字符原样保留并转小写
pub fn full_pinyin(name: &str) -> String {
    let t = table();
    let mut out = String::with_capacity(name.len() * 2);
    for ch in name.chars() {
        match t.get(&ch) {
            Some(py) => out.push_str(py),
            None => out.extend(ch.to_lowercase()),
        }
    }
    out
}

/// 名称的拼音首字母串：汉字取读音首字母，其余字符原样保留并转小写
pub fn initials(name: &str) -> String {
    let t = table();
    let mut out = String::with_capacity(name.len());
    for ch in name.chars() {
        match t.get(&ch) {
            Some(py) => out.push(py.chars().next().unwrap_or('?')),
            None => out.extend(ch.to_lowercase()),
        }
    }
    out
}

/// 查询里的 `v` 折成 `u`（ü 的输入法习惯）。没有 v 时不分配。
pub fn fold_v(q: &str) -> Option<String> {
    if q.contains('v') {
        Some(q.replace('v', "u"))
    } else {
        None
    }
}

/// 用已经算好的小写名 / 全拼 / 首字母做匹配，避免每次按键重新展开拼音。
/// `q` 必须已经是小写。`q_folded` 是 `fold_v(q)` 的结果。
pub fn match_prepared(
    name_lower: &str,
    pinyin: &str,
    initials: &str,
    q: &str,
    q_folded: Option<&str>,
) -> bool {
    if name_lower.contains(q) {
        return true;
    }
    if q.is_empty() || !q.bytes().all(|c| c.is_ascii_lowercase()) {
        return false;
    }
    if pinyin.contains(q) {
        return true;
    }
    if let Some(folded) = q_folded {
        if folded != q && pinyin.contains(folded) {
            return true;
        }
    }
    initials.contains(q)
}

/// 搜索匹配：原文子串 / 全拼 / 首字母。查询必须已经是小写。
pub fn matches(name: &str, q: &str) -> bool {
    let lower = name.to_lowercase();
    if lower.contains(q) {
        return true;
    }
    if q.is_empty() || !q.chars().all(|c| c.is_ascii_lowercase()) {
        return false;
    }
    let folded = fold_v(q);
    match_prepared(
        &lower,
        &full_pinyin(name),
        &initials(name),
        q,
        folded.as_deref(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_pinyin_and_initials() {
        assert_eq!(full_pinyin("芒果"), "mangguo");
        assert_eq!(full_pinyin("微信 WeChat"), "weixin wechat");
        assert_eq!(initials("芒果"), "mg");
        assert_eq!(initials("微信"), "wx");
    }

    #[test]
    fn matches_substring_pinyin_and_initials() {
        assert!(matches("芒果TV", "芒果"));
        assert!(matches("芒果TV", "mangguo"));
        assert!(matches("芒果TV", "mang"));
        assert!(matches("芒果TV", "mg"));
        assert!(matches("芒果TV", "tv"));
        assert!(matches("Mango", "mango"));
        // ü：女 记作 nu，输入法习惯打 nv
        assert!(matches("女装", "nv"));
        assert!(matches("女装", "nu"));
        // 不该误命中
        assert!(!matches("芒果TV", "mangguox"));
        assert!(!matches("芒果TV", "芒果1"));
    }
}
