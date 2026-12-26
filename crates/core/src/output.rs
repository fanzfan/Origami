//! 解压时的落盘：所有格式都经 [`Output`] 写文件，统一处理
//!
//! - 重名：按 [`OnConflict`] 覆盖、跳过、改名或询问；
//! - 半成品：写完整才以正式文件名留下，取消或出错时删除；
//! - 越界：路径经 [`sanitize_rel_path`]，不经由链接写入，链接最后才创建，
//!   指向目标目录之外的不创建；
//! - 来源标记：归档带“来自网络”标记时传给解出的文件。

use crate::dostime;
use crate::extract::Tracker;
use crate::{sanitize_rel_path, Error};
use anyhow::Context;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

/// 目标位置已有同名文件。
#[derive(Debug, Clone)]
pub struct Conflict {
    /// 已存在的文件。
    pub path: PathBuf,
    pub existing_size: u64,
    pub existing_mtime: Option<i64>,
    /// 归档中文件的大小与修改时间，格式不提供时为 None。
    pub new_size: Option<u64>,
    pub new_mtime: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictAction {
    Overwrite,
    Skip,
    /// 保留两者：新文件改名为 `name (1).ext`。
    Rename,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConflictReply {
    pub action: ConflictAction,
    /// 本次解压余下的重名都照此处理。
    pub apply_to_all: bool,
}

/// 询问如何处理重名，在工作线程上调用、可以阻塞；返回 None 表示取消整个任务。
pub type AskConflict = Arc<dyn Fn(&Conflict) -> Option<ConflictReply> + Send + Sync>;

/// 目标位置已有同名文件时怎么办。
#[derive(Clone)]
pub enum OnConflict {
    Always(ConflictAction),
    Ask(AskConflict),
}

/// 条目最终要写到的位置。
pub(crate) struct Slot {
    path: PathBuf,
    /// 该位置已有文件，写完后替换它。
    replace: bool,
}

/// 条目的元数据，写完内容后设置。
#[derive(Default, Clone, Copy)]
pub(crate) struct Meta {
    pub size: Option<u64>,
    pub mtime: Option<i64>,
    pub mode: Option<u32>,
}

struct Link {
    name: String,
    target: String,
    mtime: Option<i64>,
}

pub(crate) struct Output {
    base: PathBuf,
    policy: OnConflict,
    /// 供编辑归档时用：解出的内容还要原样打包回去，任何会走样的情况都报错。
    strict: bool,
    mark: Option<Mark>,
    /// 本次已处理的条目名 → 写到哪里（None = 跳过）。归档内的同名条目以后者为准，
    /// 不必再问；RAR 换密码重试时也靠它认出自己写的文件。
    done: HashMap<String, Option<PathBuf>>,
    /// 已确认是真实目录（不是链接）的路径。
    dirs: HashSet<PathBuf>,
    dir_meta: Vec<(PathBuf, Meta)>,
    links: Vec<Link>,
}

impl Output {
    pub fn new(archive: &Path, base: PathBuf, policy: OnConflict, strict: bool) -> anyhow::Result<Self> {
        std::fs::create_dir_all(&base).with_context(|| format!("无法创建文件夹 {}", base.display()))?;
        Ok(Self {
            mark: if strict { None } else { Mark::read(archive) },
            base,
            policy,
            strict,
            done: HashMap::new(),
            dirs: HashSet::new(),
            dir_meta: Vec::new(),
            links: Vec::new(),
        })
    }

    pub fn base(&self) -> &Path {
        &self.base
    }

    fn rel(&self, name: &str) -> anyhow::Result<Option<PathBuf>> {
        let rel = sanitize_rel_path(name);
        if self.strict {
            let kept: Vec<_> = rel.iter().flat_map(|r| r.components()).map(|c| c.as_os_str().to_string_lossy()).collect();
            let same = !name.starts_with('/')
                && name.split('/').filter(|c| !c.is_empty() && *c != ".").eq(kept.iter().map(|c| c.as_ref()));
            if !same {
                anyhow::bail!("条目名“{name}”在本系统上无法原样保留，为避免损坏归档，已放弃修改");
            }
        }
        Ok(rel)
    }

    /// 逐级创建 `rel`；中途遇到链接就拒绝，否则会写到目标目录之外。
    fn ensure_dir(&mut self, rel: &Path) -> anyhow::Result<PathBuf> {
        let mut dir = self.base.clone();
        for c in rel.components() {
            dir.push(c);
            if self.dirs.contains(&dir) {
                continue;
            }
            match std::fs::symlink_metadata(&dir) {
                Ok(m) if m.file_type().is_symlink() => {
                    anyhow::bail!("“{}”是指向别处的链接，已拒绝经由它写入文件", dir.display())
                }
                Ok(m) if m.is_dir() => {}
                Ok(_) => anyhow::bail!("无法创建文件夹“{}”：已有同名文件", dir.display()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    std::fs::create_dir(&dir).with_context(|| format!("无法创建文件夹 {}", dir.display()))?
                }
                Err(e) => return Err(e).with_context(|| format!("无法访问 {}", dir.display())),
            }
            self.dirs.insert(dir.clone());
        }
        Ok(dir)
    }

    pub fn dir(&mut self, name: &str, meta: Meta) -> anyhow::Result<()> {
        if let Some(rel) = self.rel(name)? {
            let path = self.ensure_dir(&rel)?;
            // 权限可能不许写入，时间会被后写的文件改掉，都等最后再设。
            if meta.mode.is_some() || meta.mtime.is_some() {
                self.dir_meta.push((path, meta));
            }
        }
        Ok(())
    }

    /// 决定条目写到哪里；None 表示不写（名字无效，或用户选了跳过）。
    pub fn slot(&mut self, name: &str, meta: Meta) -> anyhow::Result<Option<Slot>> {
        let Some(rel) = self.rel(name)? else { return Ok(None) };
        let parent = self.ensure_dir(rel.parent().unwrap_or(Path::new("")))?;
        let path = parent.join(rel.file_name().unwrap_or_default());
        if let Some(prev) = self.done.get(&key(name)) {
            return Ok(prev.clone().map(|path| Slot { replace: path.symlink_metadata().is_ok(), path }));
        }
        let slot = match std::fs::symlink_metadata(&path) {
            Err(_) => Some(Slot { path, replace: false }),
            Ok(_) if self.strict => {
                anyhow::bail!("归档内有只差大小写的同名条目“{name}”，为避免丢失内容，已放弃修改")
            }
            Ok(existing) => match self.decide(&path, &existing, meta)? {
                ConflictAction::Skip => None,
                ConflictAction::Rename => Some(Slot { path: free_name(&path), replace: false }),
                ConflictAction::Overwrite if existing.is_dir() => {
                    anyhow::bail!("无法写入“{}”：已有同名文件夹", path.display())
                }
                ConflictAction::Overwrite => Some(Slot { path, replace: true }),
            },
        };
        self.done.insert(key(name), slot.as_ref().map(|s| s.path.clone()));
        Ok(slot)
    }

    fn decide(&mut self, path: &Path, existing: &std::fs::Metadata, meta: Meta) -> anyhow::Result<ConflictAction> {
        let ask = match &self.policy {
            OnConflict::Always(a) => return Ok(*a),
            OnConflict::Ask(ask) => ask,
        };
        let reply = ask(&Conflict {
            path: path.to_path_buf(),
            existing_size: existing.len(),
            existing_mtime: existing.modified().ok().map(dostime::unix_seconds),
            new_size: meta.size,
            new_mtime: meta.mtime,
        })
        .ok_or(Error::Cancelled)?;
        if reply.apply_to_all {
            self.policy = OnConflict::Always(reply.action);
        }
        Ok(reply.action)
    }

    /// 写一个普通文件。返回 false 表示跳过，`reader` 未被读取。
    pub fn file(
        &mut self,
        name: &str,
        meta: Meta,
        reader: &mut dyn Read,
        mut on_bytes: impl FnMut(u64) -> anyhow::Result<()>,
    ) -> anyhow::Result<bool> {
        let Some(slot) = self.slot(name, meta)? else { return Ok(false) };
        let mut part = Part::create(&slot)?;
        let mut buf = [0u8; 64 * 1024];
        loop {
            let n = reader.read(&mut buf)?;
            if n == 0 {
                break;
            }
            part.file().write_all(&buf[..n]).with_context(|| format!("写入 {} 失败", slot.path.display()))?;
            on_bytes(n as u64)?;
        }
        part.close();
        self.apply(&part.path, meta);
        part.commit(&slot)?;
        Ok(true)
    }

    /// 接收由外部库写好的文件（RAR），移到正式位置。
    pub fn adopt(&mut self, name: &str, slot: Slot, tmp: &Path, meta: Meta) -> anyhow::Result<()> {
        let found = std::fs::symlink_metadata(tmp).with_context(|| format!("解压 {name} 失败"))?;
        if found.file_type().is_symlink() {
            let target = std::fs::read_link(tmp)?;
            std::fs::remove_file(tmp).or_else(|_| std::fs::remove_dir(tmp))?;
            self.done.remove(&key(name));
            self.link(name, target.to_string_lossy().replace('\\', "/"), meta.mtime);
            return Ok(());
        }
        let mtime = found.modified().ok().map(dostime::unix_seconds);
        self.apply(tmp, Meta { mtime, ..meta });
        std::fs::rename(tmp, &slot.path).with_context(|| format!("无法写入 {}", slot.path.display()))
    }

    fn apply(&self, path: &Path, meta: Meta) {
        if let Some(mark) = &self.mark {
            mark.write(path);
        }
        self.set_mode(path, meta.mode);
        // 写来源标记会改动修改时间，所以时间最后设。
        set_mtime(path, meta.mtime);
    }

    #[cfg(unix)]
    fn set_mode(&self, path: &Path, mode: Option<u32>) {
        use std::os::unix::fs::PermissionsExt;
        // 不让归档给出 setuid / setgid 文件。
        let mask = if self.strict { 0o7777 } else { 0o777 };
        if let Some(mode) = mode {
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode & mask));
        }
    }

    #[cfg(not(unix))]
    fn set_mode(&self, _: &Path, _: Option<u32>) {}

    /// 记下符号链接，等所有文件写完再创建：先创建的话，后面的条目就能经由它写到别处。
    pub fn link(&mut self, name: &str, target: String, mtime: Option<i64>) {
        self.links.push(Link { name: name.to_string(), target, mtime });
    }

    /// 硬链接：`target` 是归档内更早的条目名。
    pub fn hard_link(&mut self, name: &str, target: &str, meta: Meta) -> anyhow::Result<()> {
        if let Some(link) = self.links.iter().find(|l| key(&l.name) == key(target)) {
            let (target, mtime) = (link.target.clone(), link.mtime);
            self.link(name, target, mtime);
            return Ok(());
        }
        // 只认本次解出的文件，不去链接目标目录里原有的、更不会是目录之外的文件。
        let source = match self.done.get(&key(target)) {
            Some(Some(path)) => path.clone(),
            Some(None) => return Ok(()),
            None => anyhow::bail!("硬链接“{name}”指向的“{target}”不在本次解压的内容里"),
        };
        let Some(slot) = self.slot(name, meta)? else { return Ok(()) };
        if slot.path == source {
            return Ok(());
        }
        if slot.replace {
            std::fs::remove_file(&slot.path)?;
        }
        if std::fs::hard_link(&source, &slot.path).is_err() {
            // 文件系统不支持硬链接（如 exFAT）时复制一份。
            let mut part = Part::create(&Slot { path: slot.path.clone(), replace: false })?;
            std::io::copy(&mut File::open(&source)?, part.file())?;
            part.close();
            self.apply(&part.path, meta);
            part.commit(&slot)?;
        }
        Ok(())
    }

    /// 创建链接、设置目录元数据。有链接因越界而没有创建时返回 [`Error::UnsafeLinks`]，
    /// 其余内容此时都已解压完成。
    pub fn finish(mut self) -> anyhow::Result<PathBuf> {
        let mut rejected = Vec::new();
        for link in std::mem::take(&mut self.links) {
            if !self.strict && !stays_inside(&link) {
                rejected.push(link.name);
                continue;
            }
            let Some(slot) = self.slot(&link.name, Meta { mtime: link.mtime, ..Default::default() })? else { continue };
            if slot.replace {
                std::fs::remove_file(&slot.path).with_context(|| format!("无法替换 {}", slot.path.display()))?;
            }
            self.make_link(&link, &slot.path)?;
        }
        for (path, meta) in self.dir_meta.iter().rev() {
            self.set_mode(path, meta.mode);
            set_mtime(path, meta.mtime);
        }
        if !rejected.is_empty() {
            return Err(Error::UnsafeLinks(rejected).into());
        }
        Ok(self.base)
    }

    #[cfg(unix)]
    fn make_link(&self, link: &Link, path: &Path) -> anyhow::Result<()> {
        std::os::unix::fs::symlink(&link.target, path).with_context(|| format!("无法创建链接 {}", path.display()))?;
        if let Some(modified) = link.mtime.and_then(dostime::system_time) {
            let _ = std::fs::set_times_nofollow(path, std::fs::FileTimes::new().set_modified(modified));
        }
        Ok(())
    }

    #[cfg(windows)]
    fn make_link(&self, link: &Link, path: &Path) -> anyhow::Result<()> {
        use std::os::windows::fs::{symlink_dir, symlink_file};
        // 相对链接里的 `/` 不会被 Windows 当作分隔符。
        let target = link.target.replace('/', "\\");
        let is_dir = path.parent().is_some_and(|p| p.join(&target).is_dir());
        let made = if is_dir { symlink_dir(&target, path) } else { symlink_file(&target, path) };
        match made {
            Ok(()) => Ok(()),
            Err(e) if self.strict => Err(e).with_context(|| format!("无法创建链接“{}”，为避免损坏归档，已放弃修改", link.name)),
            // 创建符号链接需要特权或开发者模式；没有时把目标路径写成普通文件，不中断解压。
            Err(_) => {
                std::fs::write(path, link.target.as_bytes())?;
                set_mtime(path, link.mtime);
                Ok(())
            }
        }
    }
}

/// 正在写的文件；没有 [`Part::commit`] 就被丢弃时删除。
struct Part {
    path: PathBuf,
    file: Option<File>,
    armed: bool,
}

impl Part {
    /// 目标不存在时直接写在原位（`create_new` 保证不会碰到已有文件或链接），
    /// 要替换已有文件时先写在旁边。
    fn create(slot: &Slot) -> anyhow::Result<Self> {
        let open = |p: &Path| std::fs::OpenOptions::new().write(true).create_new(true).open(p);
        let mut path = slot.path.clone();
        let mut n = 0u32;
        let file = loop {
            if slot.replace {
                path = slot.path.with_file_name(format!(".origami-{}-{n}.part", std::process::id()));
            }
            match open(&path) {
                Err(e) if slot.replace && e.kind() == std::io::ErrorKind::AlreadyExists => n += 1,
                other => break other.with_context(|| format!("无法创建 {}", slot.path.display()))?,
            }
        };
        Ok(Self { path, file: Some(file), armed: true })
    }

    fn file(&mut self) -> &mut File {
        self.file.as_mut().expect("文件已关闭")
    }

    fn close(&mut self) {
        self.file = None;
    }

    fn commit(mut self, slot: &Slot) -> anyhow::Result<()> {
        if self.path != slot.path {
            std::fs::rename(&self.path, &slot.path).with_context(|| format!("无法替换 {}", slot.path.display()))?;
        }
        self.armed = false;
        Ok(())
    }
}

impl Drop for Part {
    fn drop(&mut self) {
        if self.armed {
            self.file = None;
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// 链接是否指向目标目录之内。
///
/// `..` 只允许出现在开头：链接所在目录是真实目录，从它往上走的结果确定；若允许
/// `a/..`，而 `a` 本身是另一个链接，按字面算在里面、实际却可能走到外面。
fn stays_inside(link: &Link) -> bool {
    let Some(rel) = sanitize_rel_path(&link.name) else { return false };
    let mut depth = rel.components().count().saturating_sub(1);
    let target = if cfg!(windows) { link.target.replace('\\', "/") } else { link.target.clone() };
    if target.is_empty() || target.starts_with('/') || (cfg!(windows) && target.contains(':')) {
        return false;
    }
    let mut entered = false;
    for c in Path::new(&target).components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir if entered || depth == 0 => return false,
            Component::ParentDir => depth -= 1,
            Component::Normal(_) => entered = true,
            Component::RootDir | Component::Prefix(_) => return false,
        }
    }
    true
}

/// 同一条目的不同写法（`./a`、`a`、`d/`）归一，用来比较名字。
fn key(name: &str) -> String {
    name.split('/').filter(|c| !c.is_empty() && *c != ".").collect::<Vec<_>>().join("/")
}

/// `name.ext` → 第一个不存在的 `name (n).ext`。
fn free_name(path: &Path) -> PathBuf {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    (1u64..)
        .map(|n| path.with_file_name(format!("{stem} ({n}){ext}")))
        .find(|p| p.symlink_metadata().is_err())
        .expect("总有可用的名字")
}

fn set_mtime(path: &Path, mtime: Option<i64>) {
    if let Some(modified) = mtime.and_then(dostime::system_time) {
        let _ = std::fs::set_times(path, std::fs::FileTimes::new().set_modified(modified));
    }
}

/// 归档的“来自网络”标记：Windows 的 `Zone.Identifier` 数据流、macOS 的隔离属性。
/// 解出的文件带上它，系统才会照常拦截下载来的程序和宏。读写失败（如 FAT 盘）都忽略。
struct Mark(#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))] Vec<u8>);

#[cfg(windows)]
impl Mark {
    fn stream(path: &Path) -> PathBuf {
        let mut s = path.as_os_str().to_owned();
        s.push(":Zone.Identifier");
        s.into()
    }

    fn read(path: &Path) -> Option<Self> {
        let mut data = Vec::new();
        File::open(Self::stream(path)).ok()?.take(64 * 1024).read_to_end(&mut data).ok()?;
        // 3 = Internet，4 = 受限站点；本机与内网的标记不必传递。
        let text = String::from_utf8_lossy(&data).replace(' ', "").to_ascii_lowercase();
        text.lines().any(|l| matches!(l.trim(), "zoneid=3" | "zoneid=4")).then_some(Self(data))
    }

    fn write(&self, path: &Path) {
        let _ = std::fs::write(Self::stream(path), &self.0);
    }
}

#[cfg(target_os = "macos")]
impl Mark {
    const NAME: &'static str = "com.apple.quarantine";

    fn read(path: &Path) -> Option<Self> {
        xattr::get(path, Self::NAME).ok().flatten().map(Self)
    }

    fn write(&self, path: &Path) {
        let _ = xattr::set(path, Self::NAME, &self.0);
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
impl Mark {
    fn read(_: &Path) -> Option<Self> {
        None
    }

    fn write(&self, _: &Path) {}
}

/// 在 `dest` 旁边建临时文件，写完后用 [`replace_file`] 换上去：中途失败不影响原有的 `dest`。
pub(crate) fn temp_beside(dest: &Path) -> anyhow::Result<tempfile::TempPath> {
    let parent = dest.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let mut b = tempfile::Builder::new();
    b.prefix(".origami-").suffix(".part");
    // tempfile 默认只给属主读写；归档应与普通新建文件一样，由 umask 决定。
    #[cfg(unix)]
    b.permissions(std::os::unix::fs::PermissionsExt::from_mode(0o666));
    let tmp = b.tempfile_in(parent).with_context(|| format!("无法写入文件夹 {}", parent.display()))?;
    Ok(tmp.into_temp_path())
}

/// 原子替换。`keep_attrs`：把原文件的权限和来源标记带给新文件（编辑归档时用）。
pub(crate) fn replace_file(tmp: tempfile::TempPath, dest: &Path, keep_attrs: bool) -> anyhow::Result<()> {
    if keep_attrs {
        #[cfg(unix)]
        if let Ok(m) = std::fs::metadata(dest) {
            let _ = std::fs::set_permissions(&tmp, m.permissions());
        }
        if let Some(mark) = Mark::read(dest) {
            mark.write(&tmp);
        }
    }
    tmp.persist(dest).map_err(|e| anyhow::Error::from(e.error).context(format!("无法写入 {}", dest.display())))
}

/// 把 `Tracker::add` 接成 [`Output::file`] 的回调。
pub(crate) fn counted(t: &Tracker) -> impl FnMut(u64) -> anyhow::Result<()> + '_ {
    move |n| t.add(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(name: &str, target: &str) -> Link {
        Link { name: name.into(), target: target.into(), mtime: None }
    }

    #[test]
    fn link_targets() {
        for (name, target) in [("a", "b"), ("d/a", "../b"), ("d/a", "../x/y"), ("a", "./b"), ("d/e/a", "../..")] {
            assert!(stays_inside(&link(name, target)), "{name} -> {target}");
        }
        for (name, target) in [("a", ".."), ("a", "/etc"), ("d/a", "../../b"), ("a", "b/../../c"), ("a", "b/.."), ("a", "")] {
            assert!(!stays_inside(&link(name, target)), "{name} -> {target}");
        }
        #[cfg(windows)]
        for target in ["C:\\Windows", "C:x", "\\\\host\\share", "..\\x"] {
            assert!(!stays_inside(&link("a", target)), "{target}");
        }
    }

    #[test]
    fn free_name_skips_taken() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.txt");
        std::fs::write(dir.path().join("a (1).txt"), "").unwrap();
        assert_eq!(free_name(&p), dir.path().join("a (2).txt"));
        assert_eq!(free_name(&dir.path().join("b")), dir.path().join("b (1)"));
    }
}
