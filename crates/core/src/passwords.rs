//! 回退密码的惰性提供者。
//!
//! 调用方提供一个闭包（应用从系统凭据库读取），引擎只在显式密码失败、
//! 确实需要回退时才调用它，打开普通归档不会触发钥匙串等系统提示。

use crate::progress::CancelToken;
use crate::Error;
use std::io::{Read, Seek};
use std::sync::{Arc, OnceLock};

/// 惰性回退密码集合：首次 [`LazyPasswords::get`] 时才执行 provider，并缓存结果。
#[derive(Clone)]
pub struct LazyPasswords(Arc<LazyInner>);

struct LazyInner {
    provider: Box<dyn Fn() -> Vec<String> + Send + Sync>,
    cache: OnceLock<Vec<String>>,
}

impl LazyPasswords {
    pub fn new(f: impl Fn() -> Vec<String> + Send + Sync + 'static) -> Self {
        Self(Arc::new(LazyInner { provider: Box::new(f), cache: OnceLock::new() }))
    }
    /// 空集合（无回退密码）。
    pub fn none() -> Self {
        Self::new(Vec::new)
    }
    /// 读取并缓存——首次调用才真正执行 provider（可能读凭据库）。
    pub fn get(&self) -> &[String] {
        self.0.cache.get_or_init(|| (self.0.provider)())
    }
}

/// 依次尝试的密码：先是用户给的（None 表示不用密码），都不行才读取已存密码。
pub(crate) fn attempts<'a>(
    explicit: &'a Option<String>,
    fallbacks: &'a LazyPasswords,
) -> impl Iterator<Item = Option<&'a str>> {
    let saved = std::iter::once(()).flat_map(|_| fallbacks.get().iter().map(|p| Some(p.as_str())));
    std::iter::once(explicit.as_deref()).chain(saved)
}

/// 记下读取是否出过错，以便区分“内容解不出来”和“写不进磁盘”。
pub(crate) struct WatchedReader<R> {
    inner: R,
    failed: bool,
}

impl<R: Read> WatchedReader<R> {
    pub fn new(inner: R) -> Self {
        Self { inner, failed: false }
    }

    pub fn failed(&self) -> bool {
        self.failed
    }
}

impl<R: Read> Read for WatchedReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let result = self.inner.read(buf);
        self.failed |= result.is_err();
        result
    }
}

/// 能打开 ZIP 加密条目的密码。
pub(crate) struct ZipKey {
    pub password: String,
    /// 已由校验值证实。为 false 时读取内容失败仍可能是密码不对。
    pub verified: bool,
}

/// 为 `indices` 里的加密条目找出正确的密码；没有加密条目时返回 None，
/// 都不对时返回 [`Error::PasswordRequired`]。
///
/// ZipCrypto 的密码校验只有 1 字节，错误密码有 1/256 的机会通过，所以要选最小的条目
/// 读完并核对校验值；最多读 `limit` 字节，免得大文件要解两遍。
pub(crate) fn find_zip_key<'a, R: Read + Seek>(
    zip: &mut zip::ZipArchive<R>,
    indices: impl IntoIterator<Item = usize>,
    candidates: impl Iterator<Item = &'a str>,
    limit: u64,
    cancel: &CancelToken,
) -> anyhow::Result<Option<ZipKey>> {
    let mut smallest = None;
    for i in indices {
        let e = zip.by_index_raw(i)?;
        if e.encrypted() && !e.is_dir() {
            // 空文件没有内容可核对，尽量不选。
            let rank = (e.size() == 0, e.compressed_size(), i);
            smallest = Some(smallest.map_or(rank, |s| rank.min(s)));
        }
    }
    let Some((_, _, index)) = smallest else { return Ok(None) };
    'next: for password in candidates {
        let mut entry = match zip.by_index_decrypt(index, password.as_bytes()) {
            Ok(entry) => entry,
            Err(zip::result::ZipError::InvalidPassword) => continue,
            Err(e) => return Err(e.into()),
        };
        let mut buf = [0u8; 64 * 1024];
        let mut total = 0u64;
        while total < limit {
            if cancel.is_cancelled() {
                return Err(Error::Cancelled.into());
            }
            match entry.read(&mut buf) {
                Ok(0) => return Ok(Some(ZipKey { password: password.to_string(), verified: true })),
                Ok(n) => total += n as u64,
                Err(_) => continue 'next,
            }
        }
        return Ok(Some(ZipKey { password: password.to_string(), verified: false }));
    }
    Err(Error::PasswordRequired.into())
}

/// 判断 RAR 报错是不是因为密码不对。
///
/// RAR5 之前的格式没有密码校验值，密码不对时解出的是乱码，报的是数据损坏。只要还没有
/// 加密内容用当前密码成功解开过，就按密码不对处理。
#[derive(Default)]
pub(crate) struct RarPasswordCheck {
    encrypted_headers: bool,
    /// 当前密码已成功解开过内容。
    proven: bool,
    /// 正在处理的内容若解坏了，可能是密码不对。
    suspect: bool,
}

impl RarPasswordCheck {
    /// 刚打开归档；`encrypted_headers` 表示文件名也加密了。
    pub fn opened(&mut self, encrypted_headers: bool) {
        self.encrypted_headers = encrypted_headers;
        self.suspect = encrypted_headers;
    }

    /// 读到了一个条目头。
    pub fn entry(&mut self, header: &unrar::FileHeader) {
        // 能读到条目头，说明加密的文件头解开了。
        self.proven |= self.encrypted_headers;
        self.suspect = !self.proven
            && header.is_encrypted()
            && header.unpack_version < 50
            && header.unpacked_size > 0;
    }

    /// 刚才的条目已解开并通过校验。
    pub fn entry_ok(&mut self) {
        self.proven |= self.suspect;
        self.suspect = false;
    }

    pub fn is_wrong_password(&self, e: &unrar::error::UnrarError) -> bool {
        use unrar::error::Code;
        match e.code {
            Code::MissingPassword | Code::BadPassword => true,
            Code::BadData => self.suspect,
            _ => false,
        }
    }
}
