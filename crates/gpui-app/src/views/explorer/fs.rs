//! 文件系统浏览的纯逻辑（不依赖 GPUI，便于单元测试）：
//! - [`list_dir`]：移植自 Tauri 版后端 `list_dir` / `home_path` / `mtime_secs`；
//! - [`breadcrumbs`]：移植自 `api.ts` 的 `fsBreadcrumbs`；
//! - [`sort_entries`]：`FileExplorer.tsx` 的排序规则（目录在前）；
//! - [`is_archive`] / [`fmt_size`] / [`fmt_date`]：同 `api.ts`。

use std::cmp::Ordering;
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FsEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
    pub mtime: Option<i64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DirListing {
    /// 当前目录绝对路径；"" 表示“此电脑”（驱动器列表 / 根）。
    pub path: String,
    /// 上级目录路径；None 表示已在最顶层；"" 表示上级是“此电脑”。
    pub parent: Option<String>,
    pub entries: Vec<FsEntry>,
}

/// 用户主目录（同 Tauri 版 `home_path`）。
pub fn home_path() -> String {
    std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")).unwrap_or_default()
}

fn mtime_secs(meta: &std::fs::Metadata) -> Option<i64> {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
}

/// 列出文件系统目录。
/// - `path` 为 None：列出用户主目录；
/// - `path` 为 ""：列出“此电脑”（Windows 各驱动器；其它平台为根 `/`）；
/// - 其它：列出该目录。无权限等无法读取的条目跳过（同 Tauri 版，不隐藏任何文件）。
pub fn list_dir(path: Option<String>) -> Result<DirListing, String> {
    let p = path.unwrap_or_else(home_path);

    if p.is_empty() {
        #[cfg(target_os = "windows")]
        {
            let mut entries = Vec::new();
            for c in b'A'..=b'Z' {
                let root = format!("{}:\\", c as char);
                if std::fs::metadata(&root).is_ok() {
                    entries.push(FsEntry {
                        name: format!("{}:", c as char),
                        path: root,
                        is_dir: true,
                        size: 0,
                        mtime: None,
                    });
                }
            }
            return Ok(DirListing { path: String::new(), parent: None, entries });
        }
        #[cfg(not(target_os = "windows"))]
        {
            return list_dir(Some("/".to_string()));
        }
    }

    let dir = PathBuf::from(&p);
    let rd = std::fs::read_dir(&dir).map_err(|e| e.to_string())?;
    let mut entries = Vec::new();
    for ent in rd.flatten() {
        let Ok(meta) = ent.metadata() else { continue };
        let is_dir = meta.is_dir();
        entries.push(FsEntry {
            name: ent.file_name().to_string_lossy().into_owned(),
            path: ent.path().to_string_lossy().into_owned(),
            is_dir,
            size: if is_dir { 0 } else { meta.len() },
            mtime: mtime_secs(&meta),
        });
    }

    // 驱动器根（如 C:\）的上级是“此电脑”("")；其它取 parent。
    let parent = match dir.parent() {
        Some(par) if !par.as_os_str().is_empty() => Some(par.to_string_lossy().into_owned()),
        _ => Some(String::new()),
    };

    Ok(DirListing { path: p, parent, entries })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortKey {
    Name,
    Size,
    Mtime,
}

/// 名称比较：先忽略大小写，再按原文区分，结果稳定。
fn cmp_name(a: &str, b: &str) -> Ordering {
    a.to_lowercase().cmp(&b.to_lowercase()).then_with(|| a.cmp(b))
}

/// 排序：目录永远在前；其余按所选列升 / 降序（同 `FileExplorer.tsx`）。
pub fn sort_entries(entries: &mut [FsEntry], key: SortKey, asc: bool) {
    entries.sort_by(|a, b| {
        if a.is_dir != b.is_dir {
            return if a.is_dir { Ordering::Less } else { Ordering::Greater };
        }
        let ord = match key {
            SortKey::Size => a.size.cmp(&b.size),
            SortKey::Mtime => a.mtime.unwrap_or(0).cmp(&b.mtime.unwrap_or(0)),
            SortKey::Name => cmp_name(&a.name, &b.name),
        };
        if asc {
            ord
        } else {
            ord.reverse()
        }
    });
}

/// 面包屑的一节：`path` 为点击后要进入的路径（"" = 此电脑）。首节总是“此电脑”，
/// 其 `label` 为空，由界面显示本地化文案。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Crumb {
    pub label: String,
    pub path: String,
}

/// 把路径拆成面包屑（同 `api.ts` 的 `fsBreadcrumbs`）。
pub fn breadcrumbs(path: &str) -> Vec<Crumb> {
    let mut crumbs = vec![Crumb { label: String::new(), path: String::new() }];
    if path.is_empty() {
        return crumbs;
    }
    let bytes = path.as_bytes();
    let win = (bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':') || path.contains('\\');
    if win {
        let mut acc = String::new();
        for (i, part) in path.split(['\\', '/']).filter(|s| !s.is_empty()).enumerate() {
            if i == 0 {
                acc = format!("{part}\\");
            } else {
                if !acc.ends_with('\\') {
                    acc.push('\\');
                }
                acc.push_str(part);
            }
            crumbs.push(Crumb { label: part.to_string(), path: acc.clone() });
        }
    } else {
        let mut acc = String::new();
        for part in path.split('/').filter(|s| !s.is_empty()) {
            acc.push('/');
            acc.push_str(part);
            crumbs.push(Crumb { label: part.to_string(), path: acc.clone() });
        }
    }
    crumbs
}

/// 压缩包扩展名（同 `api.ts` 的 `ARCHIVE_EXTS`）。
pub const ARCHIVE_EXTS: &[&str] =
    &["zip", "7z", "rar", "tar", "gz", "tgz", "bz2", "tbz2", "xz", "txz", "zst", "tzst", "jar", "apk"];

/// 分卷文件名：`.001` / `.partN.rar` / `.r00` / `.z01`（同 `api.ts` 的 `VOLUME_RE`）。
pub fn is_volume_part(path: &str) -> bool {
    let lower = path.to_lowercase();
    let Some((stem, ext)) = lower.rsplit_once('.') else { return false };
    let digits = |s: &str, n: usize| s.len() == n && s.bytes().all(|b| b.is_ascii_digit());
    if digits(ext, 3) {
        return true;
    }
    if let Some(rest) = ext.strip_prefix('r') {
        if digits(rest, 2) {
            return true;
        }
    }
    if let Some(rest) = ext.strip_prefix('z') {
        if digits(rest, 2) {
            return true;
        }
    }
    if ext == "rar" {
        if let Some((_, part)) = stem.rsplit_once('.') {
            if let Some(n) = part.strip_prefix("part") {
                return !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit());
            }
        }
    }
    false
}

/// 按扩展名判断是否像压缩包（不读文件内容；同 `api.ts` 的 `isArchive`）。
pub fn is_archive(path: &str) -> bool {
    let lower = path.to_lowercase();
    if ARCHIVE_EXTS.iter().any(|e| lower.ends_with(&format!(".{e}"))) {
        return true;
    }
    is_volume_part(&lower)
}

/// 文件大小（同 `api.ts` 的 `fmtSize`：≥100 或字节取整，否则保留一位小数）。
pub fn fmt_size(n: u64) -> String {
    if n == 0 {
        return "0 B".into();
    }
    const U: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let i = (((n as f64).log2() / 10.0).floor() as usize).min(U.len() - 1);
    let v = n as f64 / 2f64.powi(10 * i as i32);
    if v >= 100.0 || i == 0 {
        format!("{} {}", v.round() as u64, U[i])
    } else {
        format!("{v:.1} {}", U[i])
    }
}

/// 本机时区相对 UTC 的偏移（秒）。首次调用时读取；读不到按 UTC。
fn local_offset() -> i64 {
    static OFFSET: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
    *OFFSET.get_or_init(|| time::UtcOffset::current_local_offset().map(|o| o.whole_seconds() as i64).unwrap_or(0))
}

/// Unix 时间戳 → 本地 "YYYY-MM-DD HH:MM"；None / 0 显示 "—"（同 `api.ts` 的 `fmtDate`）。
pub fn fmt_date(ts: Option<i64>) -> String {
    match ts {
        Some(t) if t != 0 => fmt_date_with_offset(t, local_offset()),
        _ => "—".into(),
    }
}

fn fmt_date_with_offset(ts: i64, offset: i64) -> String {
    let ts = ts + offset;
    let days = ts.div_euclid(86_400);
    let secs = ts.rem_euclid(86_400);
    let (h, m) = (secs / 3600, secs % 3600 / 60);
    // 公历换算（Howard Hinnant 的 civil_from_days）。
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(mo <= 2);
    format!("{y:04}-{mo:02}-{d:02} {h:02}:{m:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(name: &str, is_dir: bool, size: u64, mtime: Option<i64>) -> FsEntry {
        FsEntry { name: name.into(), path: format!("/x/{name}"), is_dir, size, mtime }
    }

    fn names(v: &[FsEntry]) -> Vec<&str> {
        v.iter().map(|e| e.name.as_str()).collect()
    }

    #[test]
    fn sort_dirs_first_and_by_key() {
        let mut v = vec![
            e("b.txt", false, 10, Some(3)),
            e("Zeta", true, 0, Some(1)),
            e("a.zip", false, 30, Some(2)),
            e("alpha", true, 0, Some(5)),
            e("C.md", false, 20, None),
        ];
        sort_entries(&mut v, SortKey::Name, true);
        assert_eq!(names(&v), ["alpha", "Zeta", "a.zip", "b.txt", "C.md"]);
        sort_entries(&mut v, SortKey::Name, false);
        assert_eq!(names(&v), ["Zeta", "alpha", "C.md", "b.txt", "a.zip"]);
        sort_entries(&mut v, SortKey::Size, true);
        assert_eq!(names(&v)[2..], ["b.txt", "C.md", "a.zip"]);
        sort_entries(&mut v, SortKey::Mtime, false);
        assert_eq!(names(&v), ["alpha", "Zeta", "b.txt", "a.zip", "C.md"]);
    }

    #[test]
    fn breadcrumbs_windows_and_unix() {
        let c = breadcrumbs(r"C:\Users\fan");
        let paths: Vec<_> = c.iter().map(|c| c.path.as_str()).collect();
        assert_eq!(paths, ["", "C:\\", "C:\\Users", "C:\\Users\\fan"]);
        assert_eq!(c[1].label, "C:");
        assert_eq!(breadcrumbs("C:\\").len(), 2);
        let c = breadcrumbs("/home/fan");
        let paths: Vec<_> = c.iter().map(|c| c.path.as_str()).collect();
        assert_eq!(paths, ["", "/home", "/home/fan"]);
        assert_eq!(breadcrumbs("").len(), 1);
    }

    #[test]
    fn archive_detection_by_name() {
        for p in ["a.zip", "B.7Z", "c.tar.gz", "d.tzst", "e.7z.001", "f.001", "g.part2.rar", "h.r00", "i.z01", "j.apk"] {
            assert!(is_archive(p), "{p}");
        }
        for p in ["a.txt", "zip", "a.zipx", "a.r0", "a.0001", "a.partx.rar2", "a.part.rar.txt"] {
            assert!(!is_archive(p), "{p}");
        }
        assert!(is_archive("a.part.rar"), "以 .rar 结尾本身就是归档");
        assert!(is_volume_part("x.part12.rar"));
        assert!(!is_volume_part("x.part.rar"));
    }

    #[test]
    fn size_format_matches_api_ts() {
        assert_eq!(fmt_size(0), "0 B");
        assert_eq!(fmt_size(512), "512 B");
        assert_eq!(fmt_size(1536), "1.5 KB");
        assert_eq!(fmt_size(150 * 1024), "150 KB");
        assert_eq!(fmt_size(5 * 1024 * 1024), "5.0 MB");
    }

    #[test]
    fn date_format() {
        assert_eq!(fmt_date(None), "—");
        assert_eq!(fmt_date(Some(0)), "—");
        assert_eq!(fmt_date_with_offset(0, 0), "1970-01-01 00:00");
        assert_eq!(fmt_date_with_offset(1_700_000_000, 8 * 3600), "2023-11-15 06:13");
    }

    #[test]
    fn list_dir_reads_entries_and_parent() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        std::fs::write(dir.path().join("f.txt"), b"hello").unwrap();
        let path = dir.path().to_string_lossy().into_owned();
        let l = list_dir(Some(path.clone())).unwrap();
        assert_eq!(l.path, path);
        assert_eq!(l.parent.as_deref(), dir.path().parent().map(|p| p.to_string_lossy()).as_deref());
        let mut entries = l.entries.clone();
        sort_entries(&mut entries, SortKey::Name, true);
        assert_eq!(names(&entries), ["sub", "f.txt"]);
        assert_eq!(entries[1].size, 5);
        assert_eq!(entries[0].size, 0);
        assert!(entries[1].mtime.is_some());
        assert!(list_dir(Some(dir.path().join("missing").to_string_lossy().into_owned())).is_err());
    }

    #[test]
    fn this_computer_has_no_parent() {
        let l = list_dir(Some(String::new())).unwrap();
        if cfg!(windows) {
            assert_eq!(l.path, "");
            assert_eq!(l.parent, None);
            assert!(l.entries.iter().all(|e| e.is_dir && e.path.ends_with(":\\")));
        } else {
            assert_eq!(l.path, "/");
        }
    }
}
