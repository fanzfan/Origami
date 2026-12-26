use crate::Error;
use super::volume;
use super::{detect_format, Format};
use crate::encoding::decode_name;
use crate::passwords::{attempts, RarPasswordCheck};
use crate::progress::CancelToken;
use crate::sevenz::SevenZ;
use base64::Engine;
use serde::Serialize;
use std::io::{BufReader, Read};
use std::path::Path;

const MAX_PREVIEW: u64 = 8 * 1024 * 1024;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    /// "text" | "image" | "binary"
    pub kind: String,
    pub text: Option<String>,
    /// base64 for images
    pub data: Option<String>,
    pub mime: Option<String>,
    pub truncated: bool,
    pub size: u64,
}

fn image_mime(name: &str) -> Option<&'static str> {
    let lower = name.to_lowercase();
    let m = if lower.ends_with(".png") {
        "image/png"
    } else if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
        "image/jpeg"
    } else if lower.ends_with(".gif") {
        "image/gif"
    } else if lower.ends_with(".webp") {
        "image/webp"
    } else if lower.ends_with(".bmp") {
        "image/bmp"
    } else if lower.ends_with(".svg") {
        "image/svg+xml"
    } else {
        return None;
    };
    Some(m)
}

fn build_preview(name: &str, data: Vec<u8>, truncated: bool, full_size: u64) -> Preview {
    if let Some(mime) = image_mime(name) {
        return Preview {
            kind: "image".into(),
            text: None,
            data: Some(base64::engine::general_purpose::STANDARD.encode(&data)),
            mime: Some(mime.to_string()),
            truncated,
            size: full_size,
        };
    }
    // Try text.
    let looks_binary = data.iter().take(8192).any(|&b| b == 0);
    if !looks_binary {
        let text = String::from_utf8(data.clone())
            .unwrap_or_else(|_| decode_name(&data, "auto"));
        return Preview {
            kind: "text".into(),
            text: Some(text),
            data: None,
            mime: None,
            truncated,
            size: full_size,
        };
    }
    Preview {
        kind: "binary".into(),
        text: None,
        data: None,
        mime: None,
        truncated,
        size: full_size,
    }
}

#[cfg(test)]
mod tests {
    use super::{read_capped, MAX_PREVIEW};
    use std::io::Cursor;

    #[test]
    fn capped_reader_reads_one_extra_byte_to_detect_truncation() {
        let mut input = vec![b'x'; MAX_PREVIEW as usize];
        let (data, truncated) = read_capped(&mut Cursor::new(&input)).unwrap();
        assert_eq!(data.len() as u64, MAX_PREVIEW);
        assert!(!truncated);

        input.push(b'x');
        let (data, truncated) = read_capped(&mut Cursor::new(&input)).unwrap();
        assert_eq!(data.len() as u64, MAX_PREVIEW);
        assert!(truncated);
    }
}

fn read_capped(r: &mut dyn Read) -> anyhow::Result<(Vec<u8>, bool)> {
    // 多读 1 字节来区分“恰好到上限”和“确实被截断”。
    let mut data = Vec::with_capacity(MAX_PREVIEW as usize + 1);
    r.take(MAX_PREVIEW + 1).read_to_end(&mut data)?;
    let truncated = data.len() as u64 > MAX_PREVIEW;
    data.truncate(MAX_PREVIEW as usize);
    Ok((data, truncated))
}

pub fn preview_entry(
    archive_path: &Path,
    entry_path: &str,
    password: Option<String>,
    fallbacks: crate::passwords::LazyPasswords,
    encoding: &str,
) -> crate::Result<Preview> {
    preview_entry_inner(archive_path, entry_path, password, fallbacks, encoding)
        .map_err(Error::classify)
}

fn preview_entry_inner(
    archive_path: &Path,
    entry_path: &str,
    password: Option<String>,
    fallbacks: crate::passwords::LazyPasswords,
    encoding: &str,
) -> anyhow::Result<Preview> {
    let format = detect_format(archive_path)?;
    match format {
        Format::Zip => {
            let mut zip = zip::ZipArchive::new(volume::open_reader(archive_path)?)?;
            for i in 0..zip.len() {
                let (name, encrypted, size) = {
                    let f = zip.by_index_raw(i)?;
                    (decode_name(f.name_raw(), encoding), f.encrypted(), f.size())
                };
                if name != entry_path {
                    continue;
                }
                if !encrypted {
                    let (data, truncated) = read_capped(&mut zip.by_index(i)?)?;
                    return Ok(build_preview(&name, data, truncated, size));
                }
                // 读到结尾才会核对校验值，读得出来才算密码正确。
                let mut found = None;
                for pw in attempts(&password, &fallbacks).flatten() {
                    let mut f = match zip.by_index_decrypt(i, pw.as_bytes()) {
                        Ok(f) => f,
                        Err(zip::result::ZipError::InvalidPassword) => continue,
                        Err(e) => return Err(e.into()),
                    };
                    if let Ok(read) = read_capped(&mut f) {
                        found = Some(read);
                        break;
                    }
                }
                let (data, truncated) = found.ok_or(Error::PasswordRequired)?;
                return Ok(build_preview(&name, data, truncated, size));
            }
            anyhow::bail!("条目不存在: {entry_path}")
        }
        Format::SevenZ => {
            let target = |name: &str| name == entry_path;
            let cancel = CancelToken::default();
            let mut archive = SevenZ::open(archive_path, &password, &fallbacks, &target, &cancel)?;
            let mut result = None;
            archive.for_each(&cancel, |entry, name, r| {
                if entry.is_directory {
                    return Ok(true);
                }
                let (data, truncated) = read_capped(r)?;
                result = Some(build_preview(name, data, truncated, entry.size));
                Ok(false)
            })?;
            result.ok_or_else(|| anyhow::anyhow!("条目不存在: {entry_path}"))
        }
        Format::Rar => {
            // unrar 按路径工作：原生分卷给首卷，裸切分先合并到临时文件。
            let native = volume::native_path(archive_path)?;
            let archive_path = native.path();
            let mut last = anyhow::anyhow!("条目不存在: {entry_path}");
            for cand in attempts(&password, &fallbacks) {
                let mut check = RarPasswordCheck::default();
                let temp_dir = tempfile::tempdir()?;
                let temp_file = temp_dir.path().join("preview.bin");
                let result =
                    (|| -> Result<Option<(String, u64, bool)>, unrar::error::UnrarError> {
                        let archive = match &cand {
                            Some(p) => unrar::Archive::with_password(archive_path, p),
                            None => unrar::Archive::new(archive_path),
                        };
                        let mut open = archive.open_for_processing()?;
                        check.opened(open.has_encrypted_headers());
                        loop {
                            let Some(cursor) = open.read_header()? else {
                                break;
                            };
                            check.entry(cursor.entry());
                            let name = cursor.entry().filename.to_string_lossy().replace('\\', "/");
                            let size = cursor.entry().unpacked_size;
                            if name == entry_path {
                                // unrar 0.5.x 只提供 read()->Vec<u8>，没有带长度上限的流式读取。
                                // 大条目在解码前按头部声明大小拒绝，避免将完整内容读入 Rust 内存。
                                if size > MAX_PREVIEW {
                                    let split_after = cursor.entry().is_split_after();
                                    let encrypted = cursor.entry().is_encrypted();
                                    open = if encrypted {
                                        cursor.test()?
                                    } else {
                                        cursor.skip()?
                                    };
                                    if split_after && !encrypted {
                                        // 只跟进同名且带 split-before 标志的目标续卷；遇到其他条目
                                        // 立即停止，避免把后续条目的错误归到当前预览上。
                                        loop {
                                            let Some(next) = open.read_header()? else {
                                                break;
                                            };
                                            let next_name = next
                                                .entry()
                                                .filename
                                                .to_string_lossy()
                                                .replace('\\', "/");
                                            if next_name != name || !next.entry().is_split_before()
                                            {
                                                break;
                                            }
                                            let next_split_after = next.entry().is_split_after();
                                            open = if next.entry().is_encrypted() {
                                                next.test()?
                                            } else {
                                                next.skip()?
                                            };
                                            if !next_split_after {
                                                break;
                                            }
                                        }
                                    }
                                    return Ok(Some((name, size, true)));
                                }
                                cursor.extract_to(&temp_file)?;
                                return Ok(Some((name, size, false)));
                            }
                            open = cursor.skip()?;
                        }
                        Ok(None)
                    })();
                match result {
                    Ok(Some((_name, size, true))) => {
                        return Err(anyhow::anyhow!("RAR_PREVIEW_TOO_LARGE:{size}"));
                    }
                    Ok(Some((name, _size, false))) => {
                        let mut file = std::fs::File::open(&temp_file)?;
                        let size = file.metadata()?.len();
                        let (data, truncated) = read_capped(&mut file)?;
                        return Ok(build_preview(&name, data, truncated, size));
                    }
                    Ok(None) => anyhow::bail!("条目不存在: {entry_path}"),
                    Err(e) => {
                        if volume::is_missing_rar_volume(&e) {
                            return Err(anyhow::anyhow!("RAR_VOLUME_REQUIRED"));
                        }
                        if check.is_wrong_password(&e) {
                            last = anyhow::Error::from(Error::PasswordRequired);
                            continue;
                        }
                        return Err(anyhow::anyhow!("读取失败: {:?}", e.code));
                    }
                }
            }
            Err(last)
        }
        Format::Tar | Format::TarGz | Format::TarBz2 | Format::TarXz | Format::TarZst => {
            let r: Box<dyn Read + Send> = match format {
                Format::Tar => Box::new(BufReader::new(volume::open_reader(archive_path)?)),
                f => super::list::open_decompressor(archive_path, f)?,
            };
            let mut ar = tar::Archive::new(r);
            for entry in ar.entries()? {
                let mut entry = entry?;
                let raw = entry.path_bytes().to_vec();
                let name = decode_name(&raw, encoding);
                if name == entry_path {
                    let size = entry.header().size().unwrap_or(0);
                    let (data, truncated) = read_capped(&mut entry)?;
                    return Ok(build_preview(&name, data, truncated, size));
                }
            }
            anyhow::bail!("条目不存在: {entry_path}")
        }
        Format::Gz | Format::Bz2 | Format::Xz | Format::Zst => {
            let mut r = super::list::open_decompressor(archive_path, format)?;
            let (data, truncated) = read_capped(&mut r)?;
            let size = data.len() as u64;
            Ok(build_preview(entry_path, data, truncated, size))
        }
    }
}
