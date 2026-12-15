//! 文件关联门面（Tauri 版 `file_assoc_supported` / `file_assoc_list` / `file_assoc_set`）。
//!
//! - Windows：HKCU\Software\Classes 下的 ProgID（`winassoc.rs`），打开命令指向当前 exe；
//! - macOS：Launch Services（`macassoc.rs`），按 bundle id `dev.vela.origami` 设置；
//! - 其它平台：不支持，`list` 返回全部未关联，`set` 报错。

/// 可由本应用接管的压缩包扩展名（与 Tauri 版 `ASSOC_EXTS` 一致）。
pub const ASSOC_EXTS: &[&str] = &["zip", "7z", "rar", "tar", "gz", "tgz", "bz2", "xz", "zst"];

/// 分卷首卷的扩展名。`.001` 之类并非压缩格式专属，界面上单独成组，
/// 不跟着“全选”一起勾上（同 Tauri 版 `ASSOC_VOLUME_EXTS`）。
pub const ASSOC_VOLUME_EXTS: &[&str] = &["001", "r00", "z01"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssocKind {
    /// 压缩格式。
    Archive,
    /// 分卷首卷。
    Volume,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssocEntry {
    /// 不含点的扩展名。
    pub ext: String,
    /// 当前是否由 Origami 关联为默认。
    pub associated: bool,
    /// 当前默认打开程序的标识（Windows：ProgID；macOS：bundle id），仅供展示。
    pub current_app: Option<String>,
    pub kind: AssocKind,
}

/// 当前平台是否支持在应用内管理文件关联。
pub fn supported() -> bool {
    cfg!(any(target_os = "macos", target_os = "windows"))
}

/// 全部可管理的扩展名及其分组（压缩格式在前，分卷在后）。
pub fn all_exts() -> impl Iterator<Item = (&'static str, AssocKind)> {
    ASSOC_EXTS
        .iter()
        .map(|&e| (e, AssocKind::Archive))
        .chain(ASSOC_VOLUME_EXTS.iter().map(|&e| (e, AssocKind::Volume)))
}

/// 列出各扩展名的当前关联状态。只读注册表 / Launch Services，可能稍慢，宜在后台线程调用。
pub fn list() -> Vec<AssocEntry> {
    all_exts()
        .map(|(ext, kind)| {
            let (associated, current_app) = query(ext);
            AssocEntry { ext: ext.to_string(), associated, current_app, kind }
        })
        .collect()
}

fn query(ext: &str) -> (bool, Option<String>) {
    #[cfg(target_os = "windows")]
    {
        (super::winassoc::is_associated(ext), super::winassoc::current(ext))
    }
    #[cfg(target_os = "macos")]
    {
        (super::macassoc::is_associated(ext), super::macassoc::current(ext))
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = ext;
        (false, None)
    }
}

/// 设置或取消一批扩展名的关联（扩展名可带前导点）。
pub fn set(exts: &[String], associate: bool) -> anyhow::Result<()> {
    for ext in exts {
        let ext = ext.trim_start_matches('.');
        #[cfg(target_os = "windows")]
        {
            if associate {
                let icon = filetype_icon(ext);
                super::winassoc::associate(ext, icon.as_deref())?;
            } else {
                super::winassoc::remove(ext)?;
            }
        }
        #[cfg(target_os = "macos")]
        {
            if associate {
                super::macassoc::associate(ext)?;
            } else {
                super::macassoc::remove(ext)?;
            }
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        {
            let _ = (ext, associate);
            anyhow::bail!("{}", crate::i18n::tr("gpui.assoc.unsupported"));
        }
    }
    Ok(())
}

/// 该格式专属图标：Tauri 版从安装包 resource 目录解析 `icons/filetypes/{ext}.ico`；
/// GPUI 版在 exe 同目录下找同样的相对路径，找不到时退回 exe 主图标（winassoc 内处理）。
#[cfg(target_os = "windows")]
fn filetype_icon(ext: &str) -> Option<String> {
    let dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
    let p = dir.join("icons").join("filetypes").join(format!("{ext}.ico"));
    p.exists().then(|| p.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 关联列表里的每个分卷扩展名都必须是 `origami_core::volume` 真认得的，否则关联上去
    /// 只会得到一个打不开的文件（移植自 Tauri 版 `volume_assoc_exts_are_all_recognized`）。
    #[test]
    fn volume_assoc_exts_are_all_recognized() {
        for &ext in ASSOC_VOLUME_EXTS {
            let dir = tempfile::tempdir().unwrap();
            let picked = match ext {
                "001" => {
                    for n in ["a.7z.001", "a.7z.002"] {
                        std::fs::write(dir.path().join(n), b"x").unwrap();
                    }
                    dir.path().join("a.7z.001")
                }
                "r00" => {
                    for n in ["b.rar", "b.r00"] {
                        std::fs::write(dir.path().join(n), b"x").unwrap();
                    }
                    dir.path().join("b.r00")
                }
                "z01" => {
                    for n in ["c.zip", "c.z01"] {
                        std::fs::write(dir.path().join(n), b"x").unwrap();
                    }
                    dir.path().join("c.z01")
                }
                other => panic!("ASSOC_VOLUME_EXTS 新增了 .{other}，请补上样例与 volume::detect 支持"),
            };
            let set = origami_core::volume::detect(&picked).unwrap_or_else(|| panic!(".{ext} 未被识别为分卷"));
            assert!(set.is_split(), ".{ext} 应被认作分卷集合");
            assert!(set.first.exists(), ".{ext} 的首卷路径应存在");
        }
    }

    #[test]
    fn groups_are_ordered_and_disjoint() {
        let all: Vec<_> = all_exts().collect();
        assert_eq!(all.len(), ASSOC_EXTS.len() + ASSOC_VOLUME_EXTS.len());
        let first_volume = all.iter().position(|(_, k)| *k == AssocKind::Volume).unwrap();
        assert!(all[..first_volume].iter().all(|(_, k)| *k == AssocKind::Archive));
        assert!(all[first_volume..].iter().all(|(_, k)| *k == AssocKind::Volume));
        for v in ASSOC_VOLUME_EXTS {
            assert!(!ASSOC_EXTS.contains(v));
        }
    }

    /// 只读：列出当前关联状态不应失败或改动系统（本机 Windows 上实际读一次注册表）。
    #[test]
    fn list_is_read_only_and_complete() {
        let rows = list();
        assert_eq!(rows.len(), ASSOC_EXTS.len() + ASSOC_VOLUME_EXTS.len());
        if !supported() {
            assert!(rows.iter().all(|r| !r.associated && r.current_app.is_none()));
        }
    }
}
