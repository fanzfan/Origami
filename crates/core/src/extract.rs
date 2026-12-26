use super::volume;
use super::{detect_format, inner_name, Format};
use crate::encoding::decode_name;
pub use crate::progress::{Ctx, Progress};
use crate::output::{counted, Meta, Output};
use crate::passwords::{attempts, find_zip_key, RarPasswordCheck, WatchedReader, ZipKey};
use crate::sevenz::{self, SevenZ};
pub use crate::output::{AskConflict, Conflict, ConflictAction, ConflictReply, OnConflict};
use anyhow::Context;
use std::io::{BufReader, Read, Seek};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use crate::progress::{CancelToken, ProgressSink};
use crate::Error;

pub struct ExtractOptions {
    pub job_id: String,
    pub password: Option<String>,
    pub fallback_passwords: crate::passwords::LazyPasswords,
    pub encoding: String,
    /// Selected entry paths (decoded). Empty = all.
    pub entries: Vec<String>,
    /// Smart mode: create a subfolder unless the archive already has a single root.
    pub smart: bool,
    /// 目标位置已有同名文件时怎么办。
    pub on_conflict: OnConflict,
}

/// 字节级进度跟踪器，线程安全，汇报限频 ~80ms。current/total 单位为字节。
pub struct Tracker {
    sink: Arc<dyn ProgressSink>,
    cancel: CancelToken,
    job_id: String,
    total: AtomicU64,
    current: AtomicU64,
    file: Mutex<String>,
    last: Mutex<Instant>,
}

impl Tracker {
    pub fn new(ctx: &Ctx, job_id: &str, total: u64) -> Arc<Self> {
        Arc::new(Self {
            sink: ctx.progress.clone(),
            cancel: ctx.cancel.clone(),
            job_id: job_id.to_string(),
            total: AtomicU64::new(total),
            current: AtomicU64::new(0),
            file: Mutex::new(String::new()),
            last: Mutex::new(Instant::now() - Duration::from_secs(1)),
        })
    }

    pub fn check(&self) -> anyhow::Result<()> {
        if self.cancel.is_cancelled() {
            return Err(Error::Cancelled.into());
        }
        Ok(())
    }

    pub(crate) fn cancel_token(&self) -> CancelToken {
        self.cancel.clone()
    }

    pub fn set_file(&self, name: &str) {
        *self.file.lock().unwrap() = name.to_string();
        self.emit_throttled();
    }

    pub fn add(&self, n: u64) -> anyhow::Result<()> {
        self.current.fetch_add(n, Ordering::Relaxed);
        self.check()?;
        self.emit_throttled();
        Ok(())
    }

    /// 换密码重试时，退回到上次尝试之前的进度。
    fn rewind(&self, to: u64) {
        self.current.store(to, Ordering::Relaxed);
    }

    fn emit_throttled(&self) {
        {
            let mut last = self.last.lock().unwrap();
            if last.elapsed() < Duration::from_millis(80) {
                return;
            }
            *last = Instant::now();
        }
        self.sink.report(&Progress {
            job_id: self.job_id.clone(),
            current: self.current.load(Ordering::Relaxed),
            total: self.total.load(Ordering::Relaxed),
            file: self.file.lock().unwrap().clone(),
            done: false,
        });
    }

    pub fn done(&self) {
        let t = self.total.load(Ordering::Relaxed);
        self.sink.report(&Progress {
            job_id: self.job_id.clone(),
            current: t,
            total: t,
            file: String::new(),
            done: true,
        });
    }
}

/// 包装 Read，把读取的字节数计入 Tracker（取消时返回 io 错误，内含 [`Error::Cancelled`]）。
pub struct CountingReader<Rd> {
    inner: Rd,
    tracker: Arc<Tracker>,
}

impl<Rd: Read> CountingReader<Rd> {
    pub fn new(inner: Rd, tracker: Arc<Tracker>) -> Self {
        Self { inner, tracker }
    }
}

impl<Rd: Read> Read for CountingReader<Rd> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.tracker
            .add(n as u64)
            .map_err(|_| Error::Cancelled.into_io())?;
        Ok(n)
    }
}

pub(crate) fn selected(entries: &[String], path: &str) -> bool {
    if entries.is_empty() {
        return true;
    }
    entries.iter().any(|sel| {
        path == sel || path.starts_with(&format!("{}/", sel.trim_end_matches('/')))
    })
}

/// Decide the real output dir. Smart mode: if all entries share a single root
/// component, extract as-is; otherwise wrap in a folder named after the archive.
fn resolve_dest(archive: &Path, dest: &Path, smart: bool, roots: &[String]) -> PathBuf {
    if !smart {
        return dest.to_path_buf();
    }
    // 按实际会写出的路径算：`./a` 的顶层项是 a，单独的 `./` 不产生任何东西。
    let mut tops = roots.iter().filter_map(|r| {
        let rel = super::sanitize_rel_path(r)?;
        rel.components().next().map(|c| c.as_os_str().to_owned())
    });
    let single = tops.next().is_some_and(|first| tops.all(|t| t == first));
    if single {
        dest.to_path_buf()
    } else {
        let stem = archive_stem(archive);
        dest.join(stem)
    }
}

pub fn archive_stem(path: &Path) -> String {
    // 分卷取逻辑名：foo.7z.001 → foo，而不是 foo.7z。
    let logical = volume::logical_path(path);
    let name = logical.file_name().and_then(|n| n.to_str()).unwrap_or("archive");
    let lower = name.to_lowercase();
    for ext in [
        ".tar.gz", ".tar.bz2", ".tar.xz", ".tar.zst", ".tgz", ".tbz2", ".txz", ".tzst", ".zip",
        ".7z", ".rar", ".tar", ".gz", ".bz2", ".xz", ".zst", ".jar", ".apk",
    ] {
        if lower.ends_with(ext) {
            return name[..name.len() - ext.len()].to_string();
        }
    }
    name.to_string()
}

pub fn extract(
    ctx: &Ctx,
    archive_path: &Path,
    dest: &Path,
    opts: &ExtractOptions,
) -> crate::Result<String> {
    extract_inner(ctx, archive_path, dest, opts, false).map_err(Error::classify)
}

/// 供编辑归档时整包解开：内容还要原样打包回去，凡是在本系统上会走样的条目都报错，
/// 不像普通解压那样改名或降级。
pub(crate) fn extract_strict(
    ctx: &Ctx,
    archive_path: &Path,
    dest: &Path,
    opts: &ExtractOptions,
) -> crate::Result<String> {
    extract_inner(ctx, archive_path, dest, opts, true).map_err(Error::classify)
}

fn extract_inner(
    ctx: &Ctx,
    archive_path: &Path,
    dest: &Path,
    opts: &ExtractOptions,
    strict: bool,
) -> anyhow::Result<String> {
    let output = |base: PathBuf| Output::new(archive_path, base, opts.on_conflict.clone(), strict);
    let format = detect_format(archive_path)?;
    let final_dest = match format {
        Format::Zip => extract_zip(ctx, archive_path, dest, opts, output)?,
        Format::SevenZ => extract_7z(ctx, archive_path, dest, opts, output)?,
        Format::Rar => extract_rar(ctx, archive_path, dest, opts, output)?,
        Format::Tar | Format::TarGz | Format::TarBz2 | Format::TarXz | Format::TarZst => {
            // 进度按已消耗的压缩字节计：total = 包文件大小（分卷则为各卷之和）
            let t = Tracker::new(ctx, &opts.job_id, volume::total_len(archive_path)?);
            let raw = std::io::BufReader::new(CountingReader::new(
                volume::open_reader(archive_path)?,
                t.clone(),
            ));
            let r: Box<dyn Read + Send> = if format == Format::Tar {
                Box::new(raw)
            } else {
                super::list::decompress_stream(Box::new(raw), format)?
            };
            extract_tar(&t, r, archive_path, dest, opts, output)?
        }
        Format::Gz | Format::Bz2 | Format::Xz | Format::Zst => {
            let t = Tracker::new(ctx, &opts.job_id, volume::total_len(archive_path)?);
            t.set_file(&inner_name(archive_path));
            let raw = std::io::BufReader::new(CountingReader::new(
                volume::open_reader(archive_path)?,
                t.clone(),
            ));
            let mut r = super::list::decompress_stream(Box::new(raw), format)?;
            let mut out = output(dest.to_path_buf())?;
            out.file(&inner_name(archive_path), Meta::default(), &mut r, |_| Ok(()))?;
            out.finish()?
        }
    };
    ctx.report(&Progress {
        job_id: opts.job_id.clone(),
        current: 1,
        total: 1,
        file: String::new(),
        done: true,
    });
    Ok(final_dest.to_string_lossy().to_string())
}

// ---------------- ZIP ----------------

fn extract_zip(
    ctx: &Ctx,
    archive_path: &Path,
    dest: &Path,
    opts: &ExtractOptions,
    output: impl Fn(PathBuf) -> anyhow::Result<Output>,
) -> anyhow::Result<PathBuf> {
    let mut zip = zip::ZipArchive::new(volume::open_reader(archive_path)?)?;

    // Collect decoded names + encrypted flag + size first.
    let mut names: Vec<(String, bool, u64)> = Vec::with_capacity(zip.len());
    for i in 0..zip.len() {
        let f = zip.by_index_raw(i)?;
        let name = decode_name(f.name_raw(), &opts.encoding);
        names.push((name, f.encrypted(), f.size()));
    }

    let indices = (0..names.len()).filter(|&i| selected(&opts.entries, &names[i].0));
    let candidates = attempts(&opts.password, &opts.fallback_passwords).flatten();
    let mut key = find_zip_key(&mut zip, indices, candidates, KEY_CHECK_LIMIT, &ctx.cancel)?;

    let roots: Vec<String> = names
        .iter()
        .map(|(n, _, _)| n.clone())
        .filter(|n| selected(&opts.entries, n))
        .collect();
    let out_base = resolve_dest(archive_path, dest, opts.smart, &roots);
    let total_bytes: u64 = names
        .iter()
        .filter(|(n, _, _)| selected(&opts.entries, n))
        .map(|(_, _, s)| *s)
        .sum();
    let t = Tracker::new(ctx, &opts.job_id, total_bytes);
    let mut out = output(out_base)?;

    for i in 0..zip.len() {
        t.check()?;
        let (name, encrypted, _) = names[i].clone();
        if !selected(&opts.entries, &name) {
            continue;
        }
        t.set_file(&name);

        if zip.by_index_raw(i)?.is_dir() {
            out.dir(&name, Meta::default())?;
            continue;
        }
        let unsure = encrypted && key.as_ref().is_some_and(|k| !k.verified);
        let mut f = if encrypted {
            zip_decrypt(&mut zip, i, &mut key, &opts.password, &opts.fallback_passwords, ctx)?
        } else {
            zip.by_index(i)?
        };

        let mtime = crate::dostime::zip_mtime(&f);
        if f.is_symlink() {
            let mut target = Vec::new();
            f.read_to_end(&mut target)?;
            out.link(&name, String::from_utf8_lossy(&target).into_owned(), mtime);
            continue;
        }
        let meta = Meta { size: Some(f.size()), mtime, mode: f.unix_mode() };
        let mut r = WatchedReader::new(&mut f);
        let written = out
            .file(&name, meta, &mut r, counted(&t))
            .map_err(|e| if unsure && r.failed() { e.context(Error::PasswordRequired) } else { e })?;
        if !written {
            t.add(meta.size.unwrap_or(0))?;
        }
    }
    out.finish()
}

/// 校验 ZIP 密码时最多读这么多内容，见 [`find_zip_key`]。
const KEY_CHECK_LIMIT: u64 = 16 * 1024 * 1024;

/// 打开加密条目。同一个包里的条目可能用了不同的密码：现有的不对就为它单独再找一次。
fn zip_decrypt<'a, R: Read + Seek>(
    zip: &'a mut zip::ZipArchive<R>,
    index: usize,
    key: &mut Option<ZipKey>,
    password: &Option<String>,
    fallbacks: &crate::passwords::LazyPasswords,
    ctx: &Ctx,
) -> anyhow::Result<zip::read::ZipFile<'a, R>> {
    let fits = match key {
        Some(k) => match zip.by_index_decrypt(index, k.password.as_bytes()) {
            Ok(_) => true,
            Err(zip::result::ZipError::InvalidPassword) => false,
            Err(e) => return Err(e.into()),
        },
        None => false,
    };
    if !fits {
        let candidates = attempts(password, fallbacks).flatten();
        *key = find_zip_key(zip, [index], candidates, KEY_CHECK_LIMIT, &ctx.cancel)?;
    }
    let pw = key.as_ref().map_or("", |k| &k.password);
    Ok(zip.by_index_decrypt(index, pw.as_bytes())?)
}

// ---------------- 7Z ----------------

fn extract_7z(
    ctx: &Ctx,
    archive_path: &Path,
    dest: &Path,
    opts: &ExtractOptions,
    output: impl Fn(PathBuf) -> anyhow::Result<Output>,
) -> anyhow::Result<PathBuf> {
    let wanted = |name: &str| selected(&opts.entries, name);
    let mut archive = SevenZ::open(archive_path, &opts.password, &opts.fallback_passwords, &wanted, &ctx.cancel)?;

    let mut roots = Vec::new();
    let mut total_bytes = 0u64;
    for f in &archive.archive.files {
        let name = sevenz::entry_name(f);
        if wanted(&name) {
            roots.push(name);
            total_bytes += f.size;
        }
    }
    let out_base = resolve_dest(archive_path, dest, opts.smart, &roots);
    let t = Tracker::new(ctx, &opts.job_id, total_bytes);
    let mut out = output(out_base)?;

    archive.for_each(&ctx.cancel, |entry, name, r| {
        t.check()?;
        let mtime = super::list::nt_to_unix(entry.last_modified_date.into());
        let mode = sevenz::unix_mode(entry).map(|m| m & 0o7777);
        if entry.is_directory {
            out.dir(name, Meta { size: None, mtime, mode })?;
            return Ok(true);
        }
        t.set_file(name);
        if sevenz::is_symlink(entry) {
            let mut target = Vec::new();
            r.read_to_end(&mut target)?;
            out.link(name, String::from_utf8_lossy(&target).into_owned(), mtime);
            return Ok(true);
        }
        let meta = Meta { size: Some(entry.size), mtime, mode };
        if !out.file(name, meta, r, counted(&t))? {
            t.add(entry.size)?;
        }
        Ok(true)
    })?;
    out.finish()
}

// ---------------- RAR ----------------

fn extract_rar(
    ctx: &Ctx,
    archive_path: &Path,
    dest: &Path,
    opts: &ExtractOptions,
    output: impl Fn(PathBuf) -> anyhow::Result<Output>,
) -> anyhow::Result<PathBuf> {
    // Pre-list to compute roots for smart mode.（list 内部同样惰性读取已存密码）
    let list_opts = super::list::ListOptions {
        password: opts.password.clone(),
        encoding: opts.encoding.clone(),
        fallback_passwords: opts.fallback_passwords.clone(),
    };
    let info = super::list::list(archive_path, &list_opts)?;
    let roots: Vec<String> = info
        .entries
        .iter()
        .map(|e| e.path.clone())
        .filter(|n| selected(&opts.entries, n))
        .collect();
    let out_base = resolve_dest(archive_path, dest, opts.smart, &roots);
    let total_bytes: u64 = info
        .entries
        .iter()
        .filter(|e| selected(&opts.entries, &e.path))
        .map(|e| e.size)
        .sum();
    let t = Tracker::new(ctx, &opts.job_id, total_bytes);
    // unrar 按路径工作：`.partN.rar` 由它自己续卷，裸切分先合并到临时文件。
    let native = volume::native_path(archive_path)?;
    let archive_path = native.path();
    let mut out = output(out_base)?;
    // unrar 只能写到指定路径：先写进目标文件夹下的临时目录，完整后再移到正式位置。
    let work = tempfile::Builder::new().prefix(".origami-").tempdir_in(out.base())?;
    let tmp = work.path().join("entry");

    // 用单个密码尝试解压：Ok(true)=成功，Ok(false)=密码错误，Err=致命错误。
    let mut attempt = |cand: Option<&str>| -> anyhow::Result<bool> {
        let mut check = RarPasswordCheck::default();
        let result = (|| -> anyhow::Result<()> {
            let archive = match cand {
                Some(p) => unrar::Archive::with_password(archive_path, p),
                None => unrar::Archive::new(archive_path),
            };
            let mut open = archive.open_for_processing()?;
            check.opened(open.has_encrypted_headers());
            loop {
                t.check()?;
                let Some(cursor) = open.read_header()? else { break };
                check.entry(cursor.entry());
                let name = cursor.entry().filename.to_string_lossy().replace('\\', "/");
                if !selected(&opts.entries, &name) {
                    open = cursor.skip()?;
                    continue;
                }
                if cursor.entry().is_directory() {
                    out.dir(&name, Meta::default())?;
                    open = cursor.skip()?;
                    continue;
                }
                let size = cursor.entry().unpacked_size;
                let mtime = crate::dostime::dos_to_unix(cursor.entry().file_time);
                let meta = Meta { size: Some(size), mtime, mode: None };
                t.set_file(&name);
                if let Some(slot) = out.slot(&name, meta)? {
                    let _ = std::fs::remove_file(&tmp);
                    let mut left = size;
                    open = cursor.extract_to_with(&tmp, &mut |n| rar_progress(&t, &mut left, n))?;
                    check.entry_ok();
                    out.adopt(&name, slot, &tmp, meta)?;
                    t.add(left)?;
                } else {
                    open = cursor.skip()?;
                    t.add(size)?;
                }
            }
            Ok(())
        })();
        match result {
            Ok(()) => Ok(true),
            // 回调里中止时 unrar 只报“未知错误”。
            Err(_) if ctx.cancel.is_cancelled() => Err(Error::Cancelled.into()),
            Err(e) => {
                if let Some(unrar_error) = e.downcast_ref::<unrar::error::UnrarError>() {
                    if volume::is_missing_rar_volume(unrar_error) {
                        return Err(anyhow::anyhow!("RAR_VOLUME_REQUIRED"));
                    }
                    if check.is_wrong_password(unrar_error) {
                        t.rewind(0);
                        return Ok(false);
                    }
                    return Err(anyhow::anyhow!("RAR 解压失败: {:?}", unrar_error.code));
                }
                Err(e)
            }
        }
    };

    let mut ok = false;
    for cand in attempts(&opts.password, &opts.fallback_passwords) {
        if attempt(cand)? {
            ok = true;
            break;
        }
    }
    if !ok {
        return Err(anyhow::Error::from(Error::PasswordRequired));
    }
    drop(work);
    out.finish()
}

/// unrar 解出一块数据：计入进度，返回是否继续。`left` 是条目尚未计入的字节数，
/// 附带的服务数据也会经过回调，不能让进度超出条目大小。
fn rar_progress(t: &Tracker, left: &mut u64, n: usize) -> bool {
    let n = (n as u64).min(*left);
    *left -= n;
    t.add(n).is_ok()
}

// ---------------- TAR ----------------

fn extract_tar(
    t: &Tracker,
    reader: Box<dyn Read + Send>,
    archive_path: &Path,
    dest: &Path,
    opts: &ExtractOptions,
    output: impl Fn(PathBuf) -> anyhow::Result<Output>,
) -> anyhow::Result<PathBuf> {
    // First pass for smart mode requires re-reading; to avoid double decompression,
    // when smart mode is on we wrap in a folder unless the tar starts with a single dir.
    let mut ar = tar::Archive::new(reader);

    let out_base = if opts.smart {
        // Cheap heuristic: peek the listing from a fresh decompressor.
        let list_opts = super::list::ListOptions {
            password: None,
            encoding: opts.encoding.clone(),
            fallback_passwords: crate::passwords::LazyPasswords::none(),
        };
        let info = super::list::list(archive_path, &list_opts)?;
        let roots: Vec<String> = info
            .entries
            .iter()
            .map(|e| e.path.clone())
            .filter(|n| selected(&opts.entries, n))
            .collect();
        resolve_dest(archive_path, dest, true, &roots)
    } else {
        dest.to_path_buf()
    };
    let mut out = output(out_base)?;

    for entry in ar.entries()? {
        t.check()?;
        let mut entry = entry.context("读取 tar 条目失败")?;
        let raw = entry.path_bytes().to_vec();
        let name = decode_name(&raw, &opts.encoding);
        if !selected(&opts.entries, &name) {
            continue;
        }
        t.set_file(&name);
        let header = entry.header();
        let meta = Meta {
            size: Some(entry.size()),
            mtime: header.mtime().ok().map(|m| m as i64),
            mode: header.mode().ok(),
        };
        let kind = header.entry_type();
        // 旧式 tar 没有目录类型，靠结尾的斜杠表示。
        let old_dir = header.as_ustar().is_none() && raw.ends_with(b"/");
        let target = entry.link_name_bytes().map(|b| decode_name(&b, &opts.encoding)).unwrap_or_default();
        if kind.is_dir() {
            out.dir(&name, meta)?;
        } else if kind.is_symlink() {
            out.link(&name, target, meta.mtime);
        } else if kind.is_hard_link() {
            out.hard_link(&name, &target, meta)?;
        } else if kind.is_pax_global_extensions()
            || kind.is_pax_local_extensions()
            || kind.is_gnu_longname()
            || kind.is_gnu_longlink()
        {
            continue;
        } else if old_dir {
            out.dir(&name, meta)?;
        } else {
            out.file(&name, meta, &mut entry, |_| t.check())?;
        }
    }
    out.finish()
}

// ---------------- TEST ----------------

pub fn test_archive(
    ctx: &Ctx,
    archive_path: &Path,
    job_id: &str,
    password: Option<String>,
    fallbacks: crate::passwords::LazyPasswords,
) -> crate::Result<()> {
    test_archive_inner(ctx, archive_path, job_id, password, fallbacks).map_err(Error::classify)
}

fn test_archive_inner(
    ctx: &Ctx,
    archive_path: &Path,
    job_id: &str,
    password: Option<String>,
    fallbacks: crate::passwords::LazyPasswords,
) -> anyhow::Result<()> {
    let format = detect_format(archive_path)?;
    let result = match format {
        Format::Zip => {
            let mut zip = zip::ZipArchive::new(volume::open_reader(archive_path)?)?;
            let mut total = 0u64;
            for i in 0..zip.len() {
                total += zip.by_index_raw(i)?.size();
            }
            let t = Tracker::new(ctx, job_id, total);
            let all = 0..zip.len();
            let candidates = attempts(&password, &fallbacks).flatten();
            let mut key = find_zip_key(&mut zip, all, candidates, KEY_CHECK_LIMIT, &ctx.cancel)?;
            for i in 0..zip.len() {
                t.check()?;
                let raw = zip.by_index_raw(i)?;
                if raw.is_dir() {
                    continue;
                }
                let encrypted = raw.encrypted();
                let name = decode_name(raw.name_raw(), "auto");
                drop(raw);
                t.set_file(&name);
                let mut f = if encrypted {
                    zip_decrypt(&mut zip, i, &mut key, &password, &fallbacks, ctx)?
                } else {
                    zip.by_index(i)?
                };
                let unsure = encrypted && key.as_ref().is_some_and(|k| !k.verified);
                let mut buf = [0u8; 64 * 1024];
                loop {
                    match f.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => t.add(n as u64)?,
                        Err(e) if unsure => return Err(anyhow::Error::from(e).context(Error::PasswordRequired)),
                        Err(e) => anyhow::bail!("校验失败: {e}"),
                    }
                }
            }
            Ok(())
        }
        Format::SevenZ => {
            let mut archive = SevenZ::open(archive_path, &password, &fallbacks, &|_| true, &ctx.cancel)?;
            let t = Tracker::new(ctx, job_id, archive.archive.files.iter().map(|f| f.size).sum());
            archive
                .for_each(&ctx.cancel, |_, name, r| {
                    t.set_file(name);
                    let mut buf = [0u8; 64 * 1024];
                    loop {
                        match r.read(&mut buf)? {
                            0 => return Ok(true),
                            n => t.add(n as u64)?,
                        }
                    }
                })
                .map_err(|e| e.context("校验失败"))
        }
        Format::Rar => {
            let mut last = anyhow::anyhow!("测试失败");
            let mut ok = false;
            let list_opts = super::list::ListOptions {
                password: password.clone(),
                encoding: "auto".into(),
                fallback_passwords: fallbacks.clone(),
            };
            let total: u64 = super::list::list(archive_path, &list_opts)
                .map(|i| i.entries.iter().map(|e| e.size).sum())
                .unwrap_or(0);
            let t = Tracker::new(ctx, job_id, total);
            let native = volume::native_path(archive_path)?;
            let archive_path = native.path();
            for cand in attempts(&password, &fallbacks) {
                let mut check = RarPasswordCheck::default();
                t.rewind(0);
                let result = (|| -> Result<(), unrar::error::UnrarError> {
                    let archive = match &cand {
                        Some(p) => unrar::Archive::with_password(archive_path, p),
                        None => unrar::Archive::new(archive_path),
                    };
                    let mut open = archive.open_for_processing()?;
                    check.opened(open.has_encrypted_headers());
                    while !ctx.cancel.is_cancelled() {
                        let Some(cursor) = open.read_header()? else { break };
                        check.entry(cursor.entry());
                        let name = cursor.entry().filename.to_string_lossy().replace('\\', "/");
                        let mut left = cursor.entry().unpacked_size;
                        t.set_file(&name);
                        open = cursor.test_with(&mut |n| rar_progress(&t, &mut left, n))?;
                        check.entry_ok();
                        let _ = t.add(left);
                    }
                    Ok(())
                })();
                // 回调里中止时 unrar 只报“未知错误”。
                t.check()?;
                match result {
                    Ok(()) => {
                        ok = true;
                        break;
                    }
                    Err(e) => {
                        if volume::is_missing_rar_volume(&e) {
                            anyhow::bail!("RAR_VOLUME_REQUIRED");
                        }
                        if !check.is_wrong_password(&e) {
                            anyhow::bail!("校验失败: {:?}", e.code);
                        }
                        last = anyhow::Error::from(Error::PasswordRequired);
                    }
                }
            }
            if ok { Ok(()) } else { Err(last) }
        }
        _ => {
            // Streamed formats: read through, progress = consumed compressed bytes.
            let t = Tracker::new(ctx, job_id, volume::total_len(archive_path)?);
            t.set_file(&inner_name(archive_path));
            let raw = BufReader::new(CountingReader::new(
                volume::open_reader(archive_path)?,
                t.clone(),
            ));
            let mut r: Box<dyn Read + Send> = if format == Format::Tar {
                Box::new(raw)
            } else {
                super::list::decompress_stream(Box::new(raw), format)?
            };
            let mut buf = [0u8; 64 * 1024];
            loop {
                match r.read(&mut buf) {
                    Ok(0) => break,
                    Ok(_) => {}
                    Err(e) => anyhow::bail!("校验失败: {e}"),
                }
            }
            Ok(())
        }
    };
    if result.is_ok() {
        ctx.report(&Progress {
            job_id: job_id.to_string(),
            current: 1,
            total: 1,
            file: String::new(),
            done: true,
        });
    }
    result
}
