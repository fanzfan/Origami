//! 7z 的读取：列表、解压、测试与预览共用。
//!
//! 7z 可以只加密内容、不加密文件头（7-Zip 的默认方式）。文件头能打开不代表密码正确，
//! 而 7z 没有密码校验值，只有解出内容、核对 CRC 才知道。因此打开时先试解最小的加密块。

use crate::passwords::{attempts, LazyPasswords, WatchedReader};
use crate::progress::CancelToken;
use crate::volume::{self, VolumeReader};
use crate::Error;
use sevenz_rust2::{Archive, ArchiveEntry, Block, BlockDecoder, EncoderMethod, NtTime, Password};
use std::io::Read;
use std::path::Path;

/// 校验密码时最多解出这么多内容；更大的文件不值得先整个解一遍。
const PROBE_LIMIT: u64 = 16 * 1024 * 1024;

/// 7z 属性高 16 位是 Unix 模式的标志（p7zip 与 7-Zip 的约定）。
const UNIX_EXTENSION: u32 = 0x8000;
const ARCHIVE: u32 = 0x20;
const DIRECTORY: u32 = 0x10;
const S_IFMT: u32 = 0o170000;
const S_IFLNK: u32 = 0o120000;
const S_IFDIR: u32 = 0o040000;
const S_IFREG: u32 = 0o100000;

pub(crate) struct Header {
    pub archive: Archive,
    /// 文件头是用这个密码解开的；文件头未加密时为 None。
    pub password: Option<String>,
}

/// 读取文件头；加密时依次尝试各候选密码，都不对则返回 [`Error::PasswordRequired`]。
pub(crate) fn read_header(
    source: &mut VolumeReader,
    explicit: &Option<String>,
    fallbacks: &LazyPasswords,
) -> anyhow::Result<Header> {
    match Archive::read(source, &Password::empty()) {
        Ok(archive) => return Ok(Header { archive, password: None }),
        Err(sevenz_rust2::Error::PasswordRequired) => {}
        Err(e) => anyhow::bail!("打开 7z 失败: {e}"),
    }
    for p in attempts(explicit, fallbacks).flatten() {
        // 文件头确实加密了，解不开就是密码不对。
        if let Ok(archive) = Archive::read(source, &Password::from(p)) {
            return Ok(Header { archive, password: Some(p.to_string()) });
        }
    }
    Err(Error::PasswordRequired.into())
}

pub(crate) fn is_encrypted(block: &Block) -> bool {
    block.coders.iter().any(|c| c.encoder_method_id() == EncoderMethod::ID_AES256_SHA256)
}

pub(crate) fn entry_name(entry: &ArchiveEntry) -> String {
    entry.name.replace('\\', "/")
}

/// 条目的 Unix 模式（含文件类型位），归档没有记录时为 None。
pub(crate) fn unix_mode(entry: &ArchiveEntry) -> Option<u32> {
    let attrs = entry.windows_attributes;
    (entry.has_windows_attributes && attrs & UNIX_EXTENSION != 0).then_some(attrs >> 16)
}

pub(crate) fn is_symlink(entry: &ArchiveEntry) -> bool {
    unix_mode(entry).is_some_and(|m| m & S_IFMT == S_IFLNK)
}

/// 为磁盘上的文件、目录或链接新建条目。
///
/// 每种可选字段（时间、属性）都必须所有条目一起写：只有部分条目带某个字段时，libarchive
/// （macOS 归档实用工具、Windows 资源管理器）会报归档损坏。所以和 7-Zip 默认一样只写修改时间和
/// 属性，不写创建、访问时间：有的文件系统取不到它们。
pub(crate) fn new_entry(path: &Path, name: &str, symlink: bool, mode: Option<u32>) -> ArchiveEntry {
    let mut entry = if symlink {
        ArchiveEntry::new_file(name)
    } else {
        ArchiveEntry::from_path(path, name.to_string())
    };
    entry.has_creation_date = false;
    entry.has_access_date = false;
    let modified = std::fs::symlink_metadata(path).and_then(|m| m.modified()).ok();
    entry.last_modified_date = modified.and_then(|t| NtTime::try_from(t).ok()).unwrap_or(NtTime::UNIX_EPOCH);
    entry.has_last_modified_date = true;
    set_attributes(&mut entry, symlink, mode);
    entry
}

/// 给条目写属性：有 `mode` 时记录 Unix 模式；为 None（Windows 上没有权限位）时，链接仍标明
/// 类型，其余只写普通的 Windows 属性。
pub(crate) fn set_attributes(entry: &mut ArchiveEntry, symlink: bool, mode: Option<u32>) {
    let kind = match (symlink, entry.is_directory) {
        (true, _) => S_IFLNK,
        (_, true) => S_IFDIR,
        _ => S_IFREG,
    };
    entry.has_windows_attributes = true;
    let Some(mode) = mode.or(symlink.then_some(0o777)) else {
        entry.windows_attributes = if entry.is_directory { DIRECTORY } else { ARCHIVE };
        return;
    };
    let dir = if entry.is_directory { DIRECTORY } else { 0 };
    entry.windows_attributes = (kind | mode & 0o7777) << 16 | UNIX_EXTENSION | dir;
}

/// 已打开、密码已确认的 7z。
pub(crate) struct SevenZ<'a> {
    pub archive: Archive,
    source: VolumeReader,
    password: Password,
    /// 密码已由 CRC 证实。为 false 时读取加密内容失败仍可能是密码不对。
    verified: bool,
    wanted: &'a dyn Fn(&str) -> bool,
    threads: u32,
}

impl<'a> SevenZ<'a> {
    /// 打开归档并为 `wanted` 选中的条目找到可用的密码；这些条目都没加密时不需要密码。
    pub fn open(
        path: &Path,
        explicit: &Option<String>,
        fallbacks: &LazyPasswords,
        wanted: &'a dyn Fn(&str) -> bool,
        cancel: &CancelToken,
    ) -> anyhow::Result<Self> {
        let mut source = volume::open_reader(path)?;
        let header = read_header(&mut source, explicit, fallbacks)?;
        let mut this = Self {
            archive: header.archive,
            source,
            password: header.password.as_deref().map(Password::from).unwrap_or_else(Password::empty),
            verified: header.password.is_some(),
            wanted,
            threads: std::thread::available_parallelism().map_or(1, |n| n.get() as u32),
        };
        if this.verified {
            return Ok(this);
        }
        let smallest = (0..this.archive.blocks.len())
            .filter(|&b| is_encrypted(&this.archive.blocks[b]) && this.wanted_in(b) > 0)
            .min_by_key(|&b| this.archive.blocks[b].get_unpack_size());
        let Some(block) = smallest else { return Ok(this) };
        for p in attempts(explicit, fallbacks).flatten().filter(|p| !p.is_empty()) {
            this.password = Password::from(p);
            if let Some(verified) = this.probe(block, cancel)? {
                this.verified = verified;
                return Ok(this);
            }
        }
        Err(Error::PasswordRequired.into())
    }

    fn wanted_in(&self, block: usize) -> usize {
        let map = &self.archive.stream_map.file_block_index;
        self.archive
            .files
            .iter()
            .zip(map)
            .filter(|(f, b)| **b == Some(block) && (self.wanted)(&entry_name(f)))
            .count()
    }

    /// 试解一个加密块。None = 密码不对；Some(true) = CRC 相符，Some(false) = 内容太大，
    /// 解到上限仍未出错。
    fn probe(&mut self, block: usize, cancel: &CancelToken) -> anyhow::Result<Option<bool>> {
        let mut verified = false;
        let mut total = 0u64;
        let decoder = BlockDecoder::new(self.threads, block, &self.archive, &self.password, &mut self.source);
        let result = decoder.for_each_entries(&mut |entry, r| {
            let mut buf = [0u8; 64 * 1024];
            loop {
                let n = r.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                total += n as u64;
                if total > PROBE_LIMIT || cancel.is_cancelled() {
                    return Ok(false);
                }
            }
            verified = entry.has_crc && entry.size > 0;
            Ok(!verified)
        });
        if cancel.is_cancelled() {
            return Err(Error::Cancelled.into());
        }
        use sevenz_rust2::Error as E;
        match result {
            Ok(_) => Ok(Some(verified)),
            // 与密码无关，换密码也没用。
            Err(
                e @ (E::UnsupportedCompressionMethod(_) | E::Unsupported(_) | E::ExternalUnsupported | E::MaxMemLimited { .. }),
            ) => Err(e.into()),
            Err(_) => Ok(None),
        }
    }

    /// 依次处理选中的条目；`each` 返回 false 时全部停止。不含选中条目的压缩块整个跳过。
    pub fn for_each(
        &mut self,
        cancel: &CancelToken,
        mut each: impl FnMut(&ArchiveEntry, &str, &mut dyn Read) -> anyhow::Result<bool>,
    ) -> anyhow::Result<()> {
        for block in 0..self.archive.blocks.len() {
            let mut left = self.wanted_in(block);
            if left == 0 {
                continue;
            }
            let unsure = is_encrypted(&self.archive.blocks[block]) && !self.verified;
            let mut failed: Option<anyhow::Error> = None;
            let mut stopped = false;
            let decoder = BlockDecoder::new(self.threads, block, &self.archive, &self.password, &mut self.source);
            let wanted = self.wanted;
            let result = decoder.for_each_entries(&mut |entry, r| {
                let name = entry_name(entry);
                let mut r = WatchedReader::new(r);
                let mut step = || -> anyhow::Result<bool> {
                    if wanted(&name) {
                        left -= 1;
                        if !each(entry, &name, &mut r)? {
                            stopped = true;
                            return Ok(false);
                        }
                    }
                    if left == 0 {
                        return Ok(false);
                    }
                    // 同一块里的文件连续压缩在一起，没读完的部分要读掉，
                    // 否则后面的文件会从错误的位置读起。
                    let mut buf = [0u8; 64 * 1024];
                    while r.read(&mut buf)? > 0 {
                        if cancel.is_cancelled() {
                            return Err(Error::Cancelled.into());
                        }
                    }
                    Ok(true)
                };
                step().map_err(|e| {
                    failed = Some(if unsure && r.failed() { e.context(Error::PasswordRequired) } else { e });
                    sevenz_rust2::Error::Other("aborted".into())
                })
            });
            if let Some(e) = failed {
                return Err(e);
            }
            if let Err(e) = result {
                let e = anyhow::Error::from(e);
                return Err(if unsure { e.context(Error::PasswordRequired) } else { e });
            }
            if stopped {
                return Ok(());
            }
        }
        // 目录与空文件不属于任何压缩块。
        for (entry, block) in self.archive.files.iter().zip(&self.archive.stream_map.file_block_index) {
            let name = entry_name(entry);
            if block.is_none() && (self.wanted)(&name) && !each(entry, &name, &mut std::io::empty())? {
                break;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unix_mode_round_trips_through_attributes() {
        let mut file = ArchiveEntry::new_file("run");
        assert_eq!(unix_mode(&file), None);
        set_attributes(&mut file, false, None);
        assert!(file.has_windows_attributes);
        assert_eq!((file.windows_attributes, unix_mode(&file)), (0x20, None));
        set_attributes(&mut file, false, Some(0o755));
        assert_eq!(file.windows_attributes, 0x81ED_8000);
        assert!(!is_symlink(&file));

        let mut dir = ArchiveEntry::new_directory("d");
        set_attributes(&mut dir, false, Some(0o700));
        assert_eq!(dir.windows_attributes, 0x41C0_8010);

        // Windows 上没有权限位，仍要标明是链接。
        let mut link = ArchiveEntry::new_file("link");
        set_attributes(&mut link, true, None);
        assert!(is_symlink(&link));

        // 普通的 Windows 属性不是 Unix 模式。
        file.windows_attributes = 0x20;
        assert_eq!(unix_mode(&file), None);
    }

    /// 7-Zip 在 Unix 上写的链接：以链接解出，而不是内容为目标路径的文本文件。
    #[test]
    fn symlink_entry_is_extracted_as_link() {
        use crate::extract::{extract, ConflictAction, ExtractOptions, OnConflict};
        let tmp = tempfile::tempdir().unwrap();
        let archive = tmp.path().join("a.7z");
        let mut w = sevenz_rust2::ArchiveWriter::create(&archive).unwrap();
        for (name, content, symlink) in [("run", "data", false), ("link", "run", true), ("evil", "../../x", true)] {
            let mut entry = ArchiveEntry::new_file(name);
            set_attributes(&mut entry, symlink, Some(0o755));
            w.push_archive_entry(entry, Some(content.as_bytes())).unwrap();
        }
        w.finish().unwrap();
        let out = tmp.path().join("out");
        let opts = ExtractOptions {
            job_id: "t".into(),
            password: None,
            fallback_passwords: LazyPasswords::none(),
            encoding: "auto".into(),
            entries: Vec::new(),
            smart: false,
            on_conflict: OnConflict::Always(ConflictAction::Overwrite),
        };
        // 指向目标文件夹之外的链接不创建。
        let err = extract(&crate::Ctx::silent(), &archive, &out, &opts).unwrap_err();
        assert!(matches!(&err, Error::UnsafeLinks(names) if names == &["evil"]), "{err}");
        assert_eq!(std::fs::read_to_string(out.join("run")).unwrap(), "data");
        // 没有权限创建链接的 Windows 会退回成文本文件。
        match std::fs::read_link(out.join("link")) {
            Ok(target) => assert_eq!(target, Path::new("run")),
            Err(_) => assert!(cfg!(windows)),
        }
    }
}
