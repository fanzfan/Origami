use crate::Error;
use super::create::{self, CreateOptions, SourceFile};
use super::extract::{self, selected, Ctx, ExtractOptions, Tracker};
use super::{detect_format, output, sanitize_rel_path, Format};
use crate::encoding::decode_name;
use crate::passwords::find_zip_key;
use crate::zipraw;
use anyhow::Context;
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, BufWriter, Seek, SeekFrom, Write};
use std::path::Path;

pub struct EditOptions {
    pub job_id: String,
    pub password: Option<String>,
    pub encoding: String,
}

/// 把文件/目录添加到压缩包内 `dir` 目录下（"" = 根目录）。
pub fn add_files(
    ctx: &Ctx,
    archive_path: &Path,
    sources: &[String],
    dir: &str,
    opts: &EditOptions,
) -> crate::Result<()> {
    add_files_inner(ctx, archive_path, sources, dir, opts).map_err(Error::classify)
}

fn add_files_inner(
    ctx: &Ctx,
    archive_path: &Path,
    sources: &[String],
    dir: &str,
    opts: &EditOptions,
) -> anyhow::Result<()> {
    let dir = dir.trim_matches('/');
    let mut files = create::collect_sources(sources, false)?;
    if !dir.is_empty() {
        for f in &mut files {
            f.rel = format!("{dir}/{}", f.rel);
        }
    }
    edit(ctx, archive_path, &[], &files, opts)
}

/// 从压缩包中删除条目（目录条目会连同其子项一起删除）。
pub fn remove_entries(
    ctx: &Ctx,
    archive_path: &Path,
    entries: &[String],
    opts: &EditOptions,
) -> crate::Result<()> {
    remove_entries_inner(ctx, archive_path, entries, opts).map_err(Error::classify)
}

fn remove_entries_inner(
    ctx: &Ctx,
    archive_path: &Path,
    entries: &[String],
    opts: &EditOptions,
) -> anyhow::Result<()> {
    if entries.is_empty() {
        return Ok(());
    }
    edit(ctx, archive_path, entries, &[], opts)
}

fn edit(
    ctx: &Ctx,
    archive_path: &Path,
    remove: &[String],
    add: &[SourceFile],
    opts: &EditOptions,
) -> anyhow::Result<()> {
    // 分卷包的增删要整包重切，语义与卷边界都难以保证，明确拒绝而不是写坏文件。
    if super::volume::detect(archive_path).is_some_and(|s| s.is_split()) {
        return Err(Error::SplitArchiveReadonly.into());
    }
    let format = detect_format(archive_path)?;
    match format {
        Format::Zip => edit_zip(ctx, archive_path, remove, add, opts),
        Format::SevenZ
        | Format::Tar
        | Format::TarGz
        | Format::TarBz2
        | Format::TarXz
        | Format::TarZst => edit_rebuild(ctx, archive_path, format, remove, add, opts),
        f => anyhow::bail!("{} 格式不支持编辑", f.label()),
    }
}

fn format_str(format: Format) -> &'static str {
    match format {
        Format::SevenZ => "7z",
        Format::Tar => "tar",
        Format::TarGz => "tar.gz",
        Format::TarBz2 => "tar.bz2",
        Format::TarXz => "tar.xz",
        Format::TarZst => "tar.zst",
        _ => unreachable!(),
    }
}

/// ZIP：保留条目逐字节复制到新文件（加密、文件名字节、扩展字段都不变，无需密码），
/// 再追加新增文件，最后原子替换。
fn edit_zip(
    ctx: &Ctx,
    archive_path: &Path,
    remove: &[String],
    add: &[SourceFile],
    opts: &EditOptions,
) -> anyhow::Result<()> {
    let mut ar = zip::ZipArchive::new(BufReader::new(File::open(archive_path)?))
        .context("打开 ZIP 失败")?;

    // 用户看到的名字以 zip 库的解析为准（它会处理 Unicode Path 扩展字段）。
    let mut names: HashMap<u64, String> = HashMap::new();
    for i in 0..ar.len() {
        let e = ar.by_index_raw(i)?;
        names.insert(e.central_header_start(), decode_name(e.name_raw(), &opts.encoding));
    }
    let central_start = ar.central_directory_start();
    let archive_offset = ar.offset();
    let comment = ar.comment().to_vec();
    let mut src = ar.into_inner();
    let entries = zipraw::read_central_directory(&mut src, central_start, archive_offset)?;
    let prefix = zipraw::prefix_len(&mut src, &entries, central_start)?;
    let starts = zipraw::structure_starts(&entries, central_start);

    // 新增文件覆盖同名旧条目。
    let added_names: Vec<&str> = add.iter().map(|f| f.rel.as_str()).collect();
    let mut keep = Vec::new();
    for e in entries {
        // 被同名条目遮住的重复条目不在 zip 库的列表里，直接解码原始名字。
        let name = names
            .remove(&e.position)
            .unwrap_or_else(|| decode_name(e.name_raw(), &opts.encoding));
        let name_norm = name.trim_end_matches('/');
        if selected(remove, name_norm) && !remove.is_empty() {
            continue;
        }
        if added_names.iter().any(|a| *a == name_norm) {
            continue;
        }
        keep.push((name, e));
    }

    // 往加密包里加文件而不加密，会让用户误以为新文件也受保护；密码不对则同一个包里混用两个密码。
    if !add.is_empty() {
        check_zip_password(ctx, archive_path, opts)?;
    }

    let total: u64 = keep.iter().map(|(_, e)| e.compressed_size).sum::<u64>()
        + add.iter().map(|f| f.size).sum::<u64>();
    let t = Tracker::new(ctx, &opts.job_id, total);

    let tmp = output::temp_beside(archive_path)?;
    let mut w = BufWriter::new(File::options().read(true).write(true).open(&tmp)?);

    // 自解压包的可执行部分。
    src.seek(SeekFrom::Start(0))?;
    zipraw::copy_exact(&mut src, &mut w, prefix, |_| t.check())?;
    let mut end = prefix;
    let mut central = Vec::with_capacity(keep.len() + add.len());
    for (name, mut e) in keep {
        t.check()?;
        t.set_file(&name);
        let boundary = zipraw::boundary_after(&starts, &e);
        end += zipraw::copy_entry(&t, &mut src, &mut w, &mut e, boundary, end)?;
        central.push(e);
    }
    drop(src);

    if !add.is_empty() {
        let copts = CreateOptions {
            job_id: opts.job_id.clone(),
            format: "zip".into(),
            level: 6,
            threads: 0,
            method: String::new(),
            password: opts.password.clone(),
            volume_size: 0,
            exclude_junk: false,
        };
        w.flush()?;
        let section = zipraw::Section::new(w.into_inner()?, end)?;
        let mut zw = zip::ZipWriter::new(BufWriter::new(section));
        for f in add {
            t.check()?;
            create::zip_write_file_streamed(&t, &mut zw, f, &copts)?;
        }
        // 新增部分此时自成一个 ZIP：取出它的中央目录，与保留条目的合并后写回原处。
        let ar = zip::ZipArchive::new(BufReader::new(zw.finish()?.into_inner()?))?;
        let (start, offset) = (ar.central_directory_start(), ar.offset());
        let mut section = ar.into_inner();
        let mut added = zipraw::read_central_directory(&mut section, start, offset)?;
        zipraw::rebase(&mut added, end)?;
        central.append(&mut added);
        end += start;
        let mut file = section.into_inner().into_inner();
        file.set_len(end)?;
        file.seek(SeekFrom::Start(end))?;
        w = BufWriter::new(file);
    }
    zipraw::write_central_directory(&mut w, end, &central, &comment)?;
    w.flush()?;
    drop(w);

    output::replace_file(tmp, archive_path, true)?;
    t.done();
    Ok(())
}

/// 归档含加密条目时，要求给出能解开它们的密码，否则返回 [`Error::PasswordRequired`]。
fn check_zip_password(ctx: &Ctx, archive_path: &Path, opts: &EditOptions) -> anyhow::Result<()> {
    let mut zip = zip::ZipArchive::new(BufReader::new(File::open(archive_path)?))?;
    let all = 0..zip.len();
    let candidate = opts.password.as_deref().into_iter();
    // 不设读取上限：密码若只是碰巧通过，新旧内容就会用上两个密码。
    find_zip_key(&mut zip, all, candidate, u64::MAX, &ctx.cancel)?;
    Ok(())
}

/// 7Z / TAR 系：解包到临时目录 → 增删 → 在原归档旁边重新打包 → 原子替换。
fn edit_rebuild(
    ctx: &Ctx,
    archive_path: &Path,
    format: Format,
    remove: &[String],
    add: &[SourceFile],
    opts: &EditOptions,
) -> anyhow::Result<()> {
    let work = tempfile::Builder::new().prefix("origami-edit-").tempdir()?;
    let content = work.path().join("content");
    std::fs::create_dir(&content)?;

    let eopts = ExtractOptions {
        job_id: opts.job_id.clone(),
        password: opts.password.clone(),
        fallback_passwords: crate::passwords::LazyPasswords::none(),
        encoding: opts.encoding.clone(),
        entries: Vec::new(),
        smart: false,
        on_conflict: extract::OnConflict::Always(extract::ConflictAction::Overwrite),
    };
    extract::extract_strict(ctx, archive_path, &content, &eopts)?;

    for entry in remove {
        let Some(rel) = sanitize_rel_path(entry) else { continue };
        let p = content.join(&rel);
        refuse_link_parent(&content, &rel)?;
        if p.is_dir() && !p.is_symlink() {
            std::fs::remove_dir_all(&p)?;
        } else if p.exists() || p.is_symlink() {
            // Windows 上指向目录的链接要用 remove_dir。
            std::fs::remove_file(&p).or_else(|e| std::fs::remove_dir(&p).map_err(|_| e))?;
        }
    }

    for f in add {
        let Some(rel) = sanitize_rel_path(&f.rel) else { continue };
        let dst = content.join(&rel);
        refuse_link_parent(&content, &rel)?;
        // 复制会写进链接指向的文件，先去掉同名的旧链接。
        if dst.is_symlink() {
            std::fs::remove_file(&dst).or_else(|e| std::fs::remove_dir(&dst).map_err(|_| e))?;
        }
        if let Some(parent) = dst.parent() {
            std::fs::create_dir_all(parent)?;
        }
        if f.is_dir {
            std::fs::create_dir_all(&dst)?;
        } else if f.is_symlink {
            let target = std::fs::read_link(&f.abs)?;
            let _ = std::fs::remove_file(&dst);
            #[cfg(unix)]
            std::os::unix::fs::symlink(&target, &dst)?;
            // Windows 创建符号链接需特权；失败则退化为复制链接指向的内容。
            #[cfg(windows)]
            if std::os::windows::fs::symlink_file(&target, &dst).is_err() {
                std::fs::copy(&f.abs, &dst)?;
            }
        } else {
            std::fs::copy(&f.abs, &dst)?;
        }
    }

    let mut roots: Vec<String> = Vec::new();
    for e in std::fs::read_dir(&content)? {
        roots.push(e?.path().to_string_lossy().to_string());
    }

    let copts = CreateOptions {
        job_id: opts.job_id.clone(),
        format: format_str(format).into(),
        level: 6,
        threads: 0,
        method: String::new(),
        password: opts.password.clone(),
        volume_size: 0,
        exclude_junk: false,
    };
    // 临时文件与原归档同目录，替换只是改名：中途失败时原归档保持原样。
    let files = create::collect_sources(&roots, false)?;
    let tmp = create::write_temp(ctx, archive_path, &files, &copts)?;
    output::replace_file(tmp, archive_path, true)
}

/// 解包出来的内容里可能有指向外面的目录链接，增删时不能经由它动到用户的文件。
fn refuse_link_parent(content: &Path, rel: &Path) -> anyhow::Result<()> {
    let through_link = rel
        .ancestors()
        .skip(1)
        .filter(|a| !a.as_os_str().is_empty())
        .any(|a| content.join(a).is_symlink());
    if through_link {
        anyhow::bail!("“{}”位于一个链接之内，无法修改", rel.display());
    }
    Ok(())
}
