//! 归档浏览的纯逻辑：从扁平条目推导当前目录的行（含隐式目录）、排序、面包屑、
//! 大小 / 日期格式化。对应 Tauri 版 `Browser.tsx` 的 `rows` 计算与 `api.ts` 的辅助函数。
//! 不依赖 GPUI，便于单元测试。

use origami_core::Entry;
use std::cmp::Ordering;
use std::collections::HashMap;

/// 列表里的一行：真实条目，或由子路径推出的隐式目录。
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// 显示名（搜索模式下为完整路径）。
    pub name: String,
    /// 包内完整路径（不带结尾 `/`）。
    pub path: String,
    pub is_dir: bool,
    /// 目录为其下所有文件之和（只统计经由子路径推出的部分，同 Tauri 版）。
    pub size: u64,
    pub compressed: u64,
    pub mtime: Option<i64>,
    pub encrypted: bool,
    pub crc: Option<u32>,
    /// 是否对应一个真实条目（隐式目录为 false）。
    pub explicit: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortKey {
    Name,
    Size,
    Ratio,
    Mtime,
}

/// 压缩率（%）；原始大小为 0 时无意义。
pub fn ratio_of(size: u64, compressed: u64) -> Option<i64> {
    (size > 0).then(|| ((1.0 - compressed as f64 / size as f64) * 100.0).round() as i64)
}

fn row_from(e: &Entry, name: String, path: String) -> Row {
    Row {
        name,
        path,
        is_dir: e.is_dir,
        size: e.size,
        compressed: e.compressed,
        mtime: e.mtime,
        encrypted: e.encrypted,
        crc: e.crc,
        explicit: true,
    }
}

/// 计算 `cwd`（"" = 根，否则 "a/b"，不带结尾 `/`）下的行。
/// `search` 非空时忽略目录层级，平铺显示路径包含关键字（不区分大小写）的所有条目。
pub fn build_rows(entries: &[Entry], cwd: &str, search: &str, key: SortKey, asc: bool) -> Vec<Row> {
    let prefix = if cwd.is_empty() { String::new() } else { format!("{cwd}/") };
    let q = search.trim().to_lowercase();
    // 目录按首次出现顺序保存，查找用索引。
    let mut dirs: Vec<Row> = Vec::new();
    let mut dir_index: HashMap<String, usize> = HashMap::new();
    let mut files: Vec<Row> = Vec::new();

    for e in entries {
        let norm = e.path.trim_end_matches('/');
        if !q.is_empty() {
            if norm.to_lowercase().contains(&q) {
                files.push(row_from(e, norm.to_string(), norm.to_string()));
            }
            continue;
        }
        if norm == cwd || !norm.starts_with(&prefix) {
            continue;
        }
        let rest = &norm[prefix.len()..];
        if rest.is_empty() {
            continue;
        }
        match rest.find('/') {
            None => {
                if e.is_dir {
                    if !dir_index.contains_key(rest) {
                        dir_index.insert(rest.to_string(), dirs.len());
                        let mut r = row_from(e, rest.to_string(), norm.to_string());
                        r.size = 0;
                        r.compressed = 0;
                        r.encrypted = false;
                        r.crc = None;
                        dirs.push(r);
                    }
                } else {
                    files.push(row_from(e, rest.to_string(), norm.to_string()));
                }
            }
            Some(slash) => {
                let dir = &rest[..slash];
                if let Some(&i) = dir_index.get(dir) {
                    dirs[i].size += e.size;
                    dirs[i].compressed += e.compressed;
                } else {
                    dir_index.insert(dir.to_string(), dirs.len());
                    dirs.push(Row {
                        name: dir.to_string(),
                        path: format!("{prefix}{dir}"),
                        is_dir: true,
                        size: e.size,
                        compressed: e.compressed,
                        mtime: None,
                        encrypted: false,
                        crc: None,
                        explicit: false,
                    });
                }
            }
        }
    }

    let mut all = dirs;
    all.extend(files);
    sort_rows(&mut all, key, asc);
    all
}

/// 名称比较：不区分大小写，相同时再按原文，保证顺序稳定。
/// Tauri 版用 `localeCompare(…, "zh")`（中文按拼音），这里退化为按字符比较。
fn cmp_name(a: &str, b: &str) -> Ordering {
    let la = a.chars().flat_map(char::to_lowercase);
    let lb = b.chars().flat_map(char::to_lowercase);
    la.cmp(lb).then_with(|| a.cmp(b))
}

/// 目录总在文件前；同类按所选列排序。
pub fn sort_rows(rows: &mut [Row], key: SortKey, asc: bool) {
    rows.sort_by(|a, b| {
        if a.is_dir != b.is_dir {
            return if a.is_dir { Ordering::Less } else { Ordering::Greater };
        }
        let o = match key {
            SortKey::Name => cmp_name(&a.name, &b.name),
            SortKey::Size => a.size.cmp(&b.size),
            SortKey::Ratio => ratio_of(a.size, a.compressed)
                .unwrap_or(-1)
                .cmp(&ratio_of(b.size, b.compressed).unwrap_or(-1)),
            SortKey::Mtime => a.mtime.unwrap_or(0).cmp(&b.mtime.unwrap_or(0)),
        };
        if asc {
            o
        } else {
            o.reverse()
        }
    });
}

/// 上级目录："a/b" → "a"，"a" → ""。
pub fn parent_dir(cwd: &str) -> String {
    cwd.rfind('/').map(|i| cwd[..i].to_string()).unwrap_or_default()
}

/// 包内面包屑：每段的 (显示名, 目标目录)。
pub fn inner_crumbs(cwd: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut acc = String::new();
    for part in cwd.split('/').filter(|p| !p.is_empty()) {
        if !acc.is_empty() {
            acc.push('/');
        }
        acc.push_str(part);
        out.push((part.to_string(), acc.clone()));
    }
    out
}

/// 文件系统路径拆成面包屑（不含最前面的“此电脑”）：每段的 (显示名, 导航用真实路径)。
/// 同 Tauri 版 `fsBreadcrumbs`：Windows 路径的盘符段为 `C:\`。
pub fn fs_crumbs(path: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    if path.is_empty() {
        return out;
    }
    let b = path.as_bytes();
    let win = (b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':') || path.contains('\\');
    if win {
        let mut acc = String::new();
        for (i, part) in path.split(['\\', '/']).filter(|p| !p.is_empty()).enumerate() {
            if i == 0 {
                acc = format!("{part}\\");
            } else {
                if !acc.ends_with('\\') {
                    acc.push('\\');
                }
                acc.push_str(part);
            }
            out.push((part.to_string(), acc.clone()));
        }
    } else {
        let mut acc = String::new();
        for part in path.split('/').filter(|p| !p.is_empty()) {
            acc.push('/');
            acc.push_str(part);
            out.push((part.to_string(), acc.clone()));
        }
    }
    out
}

/// 取父目录与末段名（兼容两种分隔符），同 Tauri 版 `splitParent`。
pub fn split_parent(path: &str) -> (String, String) {
    match path.rfind(['\\', '/']) {
        Some(i) => (path[..i].to_string(), path[i + 1..].to_string()),
        None => (String::new(), path.to_string()),
    }
}

/// 地址栏编辑态预填的完整路径：归档真实路径 + 包内子目录（沿用归档路径的分隔符）。
pub fn full_path(archive: &str, cwd: &str) -> String {
    if cwd.is_empty() {
        return archive.to_string();
    }
    let sep = if archive.contains('\\') { "\\" } else { "/" };
    format!("{archive}{sep}{}", cwd.split('/').collect::<Vec<_>>().join(sep))
}

/// 支持增删条目的格式（与引擎 edit 的能力一致）。
pub fn is_editable_format(format: &str) -> bool {
    matches!(format, "ZIP" | "7Z" | "TAR" | "TAR.GZ" | "TAR.BZ2" | "TAR.XZ" | "TAR.ZST")
}

/// 字节数 → "1.5 MB"，同 Tauri 版 `fmtSize`。
pub fn fmt_size(n: u64) -> String {
    if n == 0 {
        return "0 B".into();
    }
    const U: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let i = ((63 - n.leading_zeros()) as usize / 10).min(U.len() - 1);
    let v = n as f64 / (1u64 << (10 * i)) as f64;
    if v >= 100.0 || i == 0 {
        format!("{} {}", v.round() as u64, U[i])
    } else {
        format!("{v:.1} {}", U[i])
    }
}

/// 千分位："1234567" → "1,234,567"。
pub fn group_digits(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Unix 时间戳 → 本地时间 "YYYY-MM-DD HH:MM"；无值（或 0）显示 "—"，同 Tauri 版 `fmtDate`。
/// 读不到本地时区（如 Linux 多线程下）时按 UTC 显示。
pub fn fmt_date(ts: Option<i64>) -> String {
    let Some(ts) = ts.filter(|&t| t != 0) else { return "—".into() };
    let Ok(utc) = time::OffsetDateTime::from_unix_timestamp(ts) else { return "—".into() };
    let off = time::UtcOffset::local_offset_at(utc).unwrap_or(time::UtcOffset::UTC);
    fmt_with_offset(utc, off)
}

fn fmt_with_offset(utc: time::OffsetDateTime, off: time::UtcOffset) -> String {
    let d = utc.to_offset(off);
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        d.year(),
        u8::from(d.month()),
        d.day(),
        d.hour(),
        d.minute()
    )
}

/// 文件名编码选项（值, 显示名）；值与引擎 / Tauri 版一致。
/// 显示名都是各语言的自称，不随界面语言变化；"auto" 的显示名单独走 i18n。
pub const ENCODINGS: [(&str, &str); 8] = [
    ("auto", ""),
    ("utf-8", "UTF-8"),
    ("gbk", "简体中文 (GBK)"),
    ("big5", "繁體中文 (Big5)"),
    ("shift_jis", "日本語 (Shift-JIS)"),
    ("euc-kr", "한국어 (EUC-KR)"),
    ("windows-1251", "Кириллица (CP1251)"),
    ("cp437", "DOS (CP437)"),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn e(path: &str, size: u64, dir: bool) -> Entry {
        Entry {
            path: path.into(),
            size,
            compressed: size / 2,
            is_dir: dir,
            mtime: Some(1_700_000_000),
            encrypted: false,
            crc: None,
        }
    }

    fn names(rows: &[Row]) -> Vec<&str> {
        rows.iter().map(|r| r.name.as_str()).collect()
    }

    #[test]
    fn rows_from_flat_entries_with_implicit_dirs() {
        let entries = vec![
            e("b.txt", 10, false),
            e("src/", 0, true),
            e("src/main.rs", 100, false),
            e("src/lib/mod.rs", 50, false),
            e("docs/readme.md", 7, false), // docs 没有显式目录条目
            e("A.txt", 3, false),
        ];
        let root = build_rows(&entries, "", "", SortKey::Name, true);
        assert_eq!(names(&root), ["docs", "src", "A.txt", "b.txt"]);
        let docs = &root[0];
        assert!(docs.is_dir && !docs.explicit);
        assert_eq!(docs.size, 7);
        let src = &root[1];
        assert!(src.is_dir && src.explicit);
        assert_eq!(src.size, 150);
        assert_eq!(src.path, "src");

        let inner = build_rows(&entries, "src", "", SortKey::Name, true);
        assert_eq!(names(&inner), ["lib", "main.rs"]);
        assert_eq!(inner[0].path, "src/lib");
        assert_eq!(inner[1].path, "src/main.rs");
    }

    #[test]
    fn search_is_flat_and_case_insensitive() {
        let entries = vec![e("a/Readme.MD", 1, false), e("b/x.txt", 1, false), e("readme/", 0, true)];
        let rows = build_rows(&entries, "a", "readme", SortKey::Name, true);
        assert_eq!(names(&rows), ["readme", "a/Readme.MD"]);
    }

    #[test]
    fn sorting_keeps_dirs_first() {
        let entries = vec![e("big", 1000, false), e("small", 1, false), e("d/x", 5, false)];
        let rows = build_rows(&entries, "", "", SortKey::Size, false);
        assert_eq!(names(&rows), ["d", "big", "small"]);
        let rows = build_rows(&entries, "", "", SortKey::Size, true);
        assert_eq!(names(&rows), ["d", "small", "big"]);
    }

    #[test]
    fn ratio_and_sizes() {
        assert_eq!(ratio_of(0, 0), None);
        assert_eq!(ratio_of(100, 25), Some(75));
        assert_eq!(ratio_of(100, 120), Some(-20));
        assert_eq!(fmt_size(0), "0 B");
        assert_eq!(fmt_size(1023), "1023 B");
        assert_eq!(fmt_size(1536), "1.5 KB");
        assert_eq!(fmt_size(150 * 1024), "150 KB");
        assert_eq!(fmt_size(5 * 1024 * 1024 * 1024), "5.0 GB");
        assert_eq!(group_digits(1234567), "1,234,567");
        assert_eq!(group_digits(12), "12");
    }

    #[test]
    fn date_format() {
        assert_eq!(fmt_date(None), "—");
        assert_eq!(fmt_date(Some(0)), "—");
        let utc = time::OffsetDateTime::from_unix_timestamp(1_700_000_000).unwrap();
        assert_eq!(fmt_with_offset(utc, time::UtcOffset::UTC), "2023-11-14 22:13");
    }

    #[test]
    fn breadcrumbs() {
        assert_eq!(
            fs_crumbs(r"C:\Users\fan"),
            vec![
                ("C:".to_string(), r"C:\".to_string()),
                ("Users".to_string(), r"C:\Users".to_string()),
                ("fan".to_string(), r"C:\Users\fan".to_string()),
            ]
        );
        assert_eq!(
            fs_crumbs("/home/fan"),
            vec![("home".to_string(), "/home".to_string()), ("fan".to_string(), "/home/fan".to_string())]
        );
        assert!(fs_crumbs("").is_empty());
        assert_eq!(
            inner_crumbs("a/b"),
            vec![("a".to_string(), "a".to_string()), ("b".to_string(), "a/b".to_string())]
        );
        assert_eq!(parent_dir("a/b"), "a");
        assert_eq!(parent_dir("a"), "");
        assert_eq!(split_parent(r"C:\x\y.zip"), (r"C:\x".to_string(), "y.zip".to_string()));
        assert_eq!(split_parent("y.zip"), (String::new(), "y.zip".to_string()));
        assert_eq!(full_path(r"C:\x\y.zip", "a/b"), r"C:\x\y.zip\a\b");
        assert_eq!(full_path("/x/y.zip", ""), "/x/y.zip");
        assert!(is_editable_format("TAR.GZ") && !is_editable_format("RAR"));
    }
}
