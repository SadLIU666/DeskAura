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

/// 搜索匹配：原文子串 / 全拼 / 首字母。查询必须已经是小写。
pub fn matches(name: &str, q: &str) -> bool {
    if name.to_lowercase().contains(q) {
        return true;
    }
    // 只有纯小写字母才可能是拼音输入
    if q.is_empty() || !q.chars().all(|c| c.is_ascii_lowercase()) {
        return false;
    }
    let py = full_pinyin(name);
    if py.contains(q) {
        return true;
    }
    // ü 在表里记作 u，而拼音输入法习惯打 v：nv 也应当能搜到「女」
    if q.contains('v') && py.contains(&q.replace('v', "u")) {
        return true;
    }
    initials(name).contains(q)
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
