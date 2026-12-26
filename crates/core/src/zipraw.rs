//! ZIP 容器的字节级搬运，供编辑时原样保留条目。
//!
//! `zip` 库的 `raw_copy_file*` 只原样复制压缩数据，条目头按解析后的属性重建：未识别的
//! 扩展字段会丢（9.x 之前连 ZipCrypto 标记和 UT 时间戳也会丢），非 UTF-8 文件名会按 cp437 解码后重新编码。加密标记一丢，密文就被当成明文；
//! 而且 ZipCrypto 配合 data descriptor 时用 DOS 时间校验密码，连时间都不能改。
//! 所以这里不解释条目内容，本地头、数据、data descriptor 与中央目录头全部逐字节复制，
//! 只改中央目录头里的本地头偏移。

use super::extract::Tracker;
use anyhow::{bail, ensure, Context};
use std::io::{self, Read, Seek, SeekFrom, Write};

const LOCAL_SIG: &[u8] = b"PK\x03\x04";
const CENTRAL_SIG: &[u8] = b"PK\x01\x02";
const DESCRIPTOR_SIG: &[u8] = b"PK\x07\x08";
const LOCAL_LEN: usize = 30;
const CENTRAL_LEN: usize = 46;
const ZIP64_ID: u16 = 0x0001;
/// 通用标志位 3：CRC 与大小写在数据之后的 data descriptor 里。
const FLAG_DESCRIPTOR: u16 = 1 << 3;
const U32_MAX: u64 = u32::MAX as u64;

fn u16_at(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}

fn u64_at(b: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(b[at..at + 8].try_into().unwrap())
}

/// 中央目录中的一个条目，`header` 是含文件名、扩展字段与注释的完整原始字节。
pub(crate) struct CentralEntry {
    /// 该中央目录头在源文件中的位置，用来与 `zip` 库解析出的条目对应。
    pub position: u64,
    header: Vec<u8>,
    pub compressed_size: u64,
    size: u64,
    /// 本地头在源文件中的绝对位置（已计入自解压前缀造成的偏移）。
    local_start: u64,
}

impl CentralEntry {
    pub fn name_raw(&self) -> &[u8] {
        &self.header[CENTRAL_LEN..CENTRAL_LEN + u16_at(&self.header, 28) as usize]
    }

    fn uses_descriptor(&self) -> bool {
        u16_at(&self.header, 8) & FLAG_DESCRIPTOR != 0
    }

    /// 改写本地头偏移。原来就放在 ZIP64 字段里的仍写回原处；放不进 32 位的补一个 ZIP64 值。
    fn set_local_offset(&mut self, offset: u64) -> anyhow::Result<()> {
        let extra_start = CENTRAL_LEN + u16_at(&self.header, 28) as usize;
        let extra_len = u16_at(&self.header, 30) as usize;
        // ZIP64 字段依次存放：原始大小、压缩大小、偏移，只有对应的 32 位字段为全 1 时才出现。
        let before = [24, 20]
            .iter()
            .filter(|&&at| u32_at(&self.header, at) == u32::MAX)
            .count()
            * 8;

        if u32_at(&self.header, 42) == u32::MAX {
            let zip64 = find_zip64(&self.header[extra_start..extra_start + extra_len]);
            if let Some((at, len)) = zip64.filter(|(_, len)| *len >= before + 8) {
                debug_assert!(at + len <= extra_len);
                let at = extra_start + at + before;
                self.header[at..at + 8].copy_from_slice(&offset.to_le_bytes());
                return Ok(());
            }
        }
        if offset < U32_MAX {
            self.header[42..46].copy_from_slice(&(offset as u32).to_le_bytes());
            return Ok(());
        }

        let zip64 = find_zip64(&self.header[extra_start..extra_start + extra_len]);
        let grown = match zip64 {
            Some((at, len)) => {
                ensure!(len >= before, "ZIP64 扩展字段损坏，无法编辑");
                let len_at = extra_start + at - 2;
                self.header[len_at..len_at + 2]
                    .copy_from_slice(&u16::try_from(len + 8)?.to_le_bytes());
                let at = extra_start + at + before;
                self.header.splice(at..at, offset.to_le_bytes());
                8
            }
            None => {
                // 插在最前面：有的工具会在扩展字段末尾留不成形的填充，接在后面就读不到了。
                let mut field = Vec::with_capacity(12);
                field.extend(ZIP64_ID.to_le_bytes());
                field.extend(8u16.to_le_bytes());
                field.extend(offset.to_le_bytes());
                self.header.splice(extra_start..extra_start, field);
                12
            }
        };
        let extra_len = u16::try_from(extra_len + grown).context("条目扩展字段过长，无法编辑")?;
        self.header[30..32].copy_from_slice(&extra_len.to_le_bytes());
        self.header[42..46].copy_from_slice(&u32::MAX.to_le_bytes());
        // 解压所需版本至少 4.5（低字节是版本，高字节是系统）。
        self.header[6] = self.header[6].max(45);
        Ok(())
    }
}

/// 在扩展字段中找 ZIP64 字段，返回其内容的（起点，长度）。
fn find_zip64(extra: &[u8]) -> Option<(usize, usize)> {
    let mut at = 0;
    while at + 4 <= extra.len() {
        let len = u16_at(extra, at + 2) as usize;
        if at + 4 + len > extra.len() {
            return None;
        }
        if u16_at(extra, at) == ZIP64_ID {
            return Some((at + 4, len));
        }
        at += 4 + len;
    }
    None
}

/// 顺序读出整个中央目录。`archive_offset` 是归档前缀造成的偏移（`ZipArchive::offset`）。
///
/// 不用 `ZipArchive` 的条目列表，因为它会把原始文件名相同的条目合并成一个。
pub(crate) fn read_central_directory(
    r: &mut (impl Read + Seek),
    start: u64,
    archive_offset: u64,
) -> anyhow::Result<Vec<CentralEntry>> {
    let mut entries = Vec::new();
    let mut position = r.seek(SeekFrom::Start(start))?;
    loop {
        let mut sig = [0u8; 4];
        r.read_exact(&mut sig).context("ZIP 中央目录不完整")?;
        if sig != CENTRAL_SIG {
            return Ok(entries);
        }
        let mut header = vec![0u8; CENTRAL_LEN];
        header[..4].copy_from_slice(&sig);
        r.read_exact(&mut header[4..])?;
        let extra_start = CENTRAL_LEN + u16_at(&header, 28) as usize;
        let extra_end = extra_start + u16_at(&header, 30) as usize;
        header.resize(extra_end + u16_at(&header, 32) as usize, 0);
        r.read_exact(&mut header[CENTRAL_LEN..])?;

        let zip64 = find_zip64(&header[extra_start..extra_end])
            .map(|(at, len)| &header[extra_start + at..extra_start + at + len])
            .unwrap_or_default();
        let mut wide = zip64.chunks_exact(8).map(|b| u64_at(b, 0));
        // 没有对应的 ZIP64 值时，全 1 就是它本身的数值。
        let mut field = |at: usize| match u32_at(&header, at) {
            u32::MAX => wide.next().unwrap_or(U32_MAX),
            v => u64::from(v),
        };
        let size = field(24);
        let compressed_size = field(20);
        let local_start = field(42)
            .checked_add(archive_offset)
            .context("ZIP 条目偏移无效")?;

        let next = position + header.len() as u64;
        entries.push(CentralEntry { position, header, compressed_size, size, local_start });
        position = next;
    }
}

/// 自解压包等挂在归档前面的数据长度。以 `PK` 开头的不是前缀，而是被别的工具删掉的旧条目
/// 或分卷标记，不保留。
pub(crate) fn prefix_len(
    r: &mut (impl Read + Seek),
    entries: &[CentralEntry],
    central_start: u64,
) -> io::Result<u64> {
    let len = entries
        .iter()
        .map(|e| e.local_start)
        .fold(central_start, u64::min);
    if len < 2 {
        return Ok(len);
    }
    let mut head = [0u8; 2];
    r.seek(SeekFrom::Start(0))?;
    r.read_exact(&mut head)?;
    Ok(if &head == b"PK" { 0 } else { len })
}

/// 复制 `len` 字节；源文件提前结束时报错。
pub(crate) fn copy_exact(
    r: &mut impl Read,
    w: &mut impl Write,
    mut len: u64,
    mut on_chunk: impl FnMut(u64) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    let mut buf = vec![0u8; 64 * 1024];
    while len > 0 {
        let n = buf.len().min(usize::try_from(len).unwrap_or(usize::MAX));
        r.read_exact(&mut buf[..n]).context("ZIP 条目数据不完整")?;
        w.write_all(&buf[..n])?;
        len -= n as u64;
        on_chunk(n as u64)?;
    }
    Ok(())
}

/// 把条目的本地头、数据与 data descriptor 原样复制到 `w` 的 `offset` 处（即当前写入位置），
/// 并更新中央目录头中的偏移。返回写入的字节数。
///
/// `boundary` 是源文件中该条目之后最近的结构（下一个本地头或中央目录）的位置。
pub(crate) fn copy_entry(
    t: &Tracker,
    r: &mut (impl Read + Seek),
    w: &mut impl Write,
    entry: &mut CentralEntry,
    boundary: u64,
    offset: u64,
) -> anyhow::Result<u64> {
    r.seek(SeekFrom::Start(entry.local_start))?;
    let mut local = [0u8; LOCAL_LEN];
    r.read_exact(&mut local).context("ZIP 本地文件头不完整")?;
    ensure!(local.starts_with(LOCAL_SIG), "ZIP 本地文件头无效，无法编辑");
    w.write_all(&local)?;
    let names = u64::from(u16_at(&local, 26)) + u64::from(u16_at(&local, 28));
    copy_exact(r, w, names, |_| Ok(()))?;
    copy_exact(r, w, entry.compressed_size, |n| t.add(n))?;

    let mut written = LOCAL_LEN as u64 + names + entry.compressed_size;
    if entry.uses_descriptor() || u16_at(&local, 6) & FLAG_DESCRIPTOR != 0 {
        let gap = boundary.saturating_sub(entry.local_start.saturating_add(written));
        let mut tail = Vec::new();
        r.take(gap.min(24)).read_to_end(&mut tail)?;
        let len = descriptor_len(entry, &tail, gap)?;
        w.write_all(&tail[..len])?;
        written += len as u64;
    }
    entry.set_local_offset(offset)?;
    Ok(written)
}

/// 判断 data descriptor 的长度。签名可有可无，大小可能是 32 位或 64 位，格式本身没有标明，
/// 只能与中央目录中的值比对。`tail` 是数据之后至多 24 字节，`gap` 是到下一结构的距离。
fn descriptor_len(entry: &CentralEntry, tail: &[u8], gap: u64) -> anyhow::Result<usize> {
    // 从长到短：空文件的 64 位描述符，其前 16 字节也符合 32 位的形式。
    for (signed, wide) in [(true, true), (false, true), (true, false), (false, false)] {
        let mut expect = Vec::with_capacity(24);
        if signed {
            expect.extend(DESCRIPTOR_SIG);
        }
        expect.extend(&entry.header[16..20]); // CRC
        for v in [entry.compressed_size, entry.size] {
            if wide {
                expect.extend(v.to_le_bytes());
            } else {
                expect.extend((v as u32).to_le_bytes());
            }
        }
        if tail.starts_with(&expect) {
            return Ok(expect.len());
        }
    }
    // 对不上：有的工具设了标志却不写描述符，或写了不同的 CRC（如 AE-2 加密）。
    // 间隔恰好是合法长度时照搬；否则说明中央目录记录的大小不可信，照抄会截断数据。
    match gap {
        0 | 12 | 16 | 20 | 24 => Ok(gap as usize),
        _ => bail!(
            "条目 {} 的大小与实际数据不符，无法安全编辑",
            String::from_utf8_lossy(entry.name_raw())
        ),
    }
}

/// 在 `start`（即当前写入位置）写入中央目录与结尾记录，必要时使用 ZIP64。
pub(crate) fn write_central_directory(
    w: &mut impl Write,
    start: u64,
    entries: &[CentralEntry],
    comment: &[u8],
) -> anyhow::Result<()> {
    let mut size = 0u64;
    for e in entries {
        w.write_all(&e.header)?;
        size += e.header.len() as u64;
    }
    let count = entries.len() as u64;
    if count >= u64::from(u16::MAX) || size >= U32_MAX || start >= U32_MAX {
        w.write_all(b"PK\x06\x06")?;
        w.write_all(&44u64.to_le_bytes())?; // 本记录剩余长度
        w.write_all(&45u16.to_le_bytes())?; // 制作版本
        w.write_all(&45u16.to_le_bytes())?; // 所需版本
        w.write_all(&[0; 8])?; // 本卷号、中央目录所在卷号
        for v in [count, count, size, start] {
            w.write_all(&v.to_le_bytes())?;
        }
        w.write_all(b"PK\x06\x07")?;
        w.write_all(&0u32.to_le_bytes())?;
        w.write_all(&(start + size).to_le_bytes())?;
        w.write_all(&1u32.to_le_bytes())?;
    }
    let count = count.min(u64::from(u16::MAX)) as u16;
    w.write_all(b"PK\x05\x06")?;
    w.write_all(&[0; 4])?;
    w.write_all(&count.to_le_bytes())?;
    w.write_all(&count.to_le_bytes())?;
    w.write_all(&(size.min(U32_MAX) as u32).to_le_bytes())?;
    w.write_all(&(start.min(U32_MAX) as u32).to_le_bytes())?;
    w.write_all(&u16::try_from(comment.len())?.to_le_bytes())?;
    w.write_all(comment)?;
    Ok(())
}

/// 把 `inner` 中 `base` 之后的部分当作一个独立文件，让 `ZipWriter` 直接写在保留条目后面，
/// 不必先写临时文件再复制一遍。
#[derive(Debug)]
pub(crate) struct Section<F> {
    inner: F,
    base: u64,
}

impl<F: Seek> Section<F> {
    pub fn new(mut inner: F, base: u64) -> io::Result<Self> {
        inner.seek(SeekFrom::Start(base))?;
        Ok(Self { inner, base })
    }

    pub fn into_inner(self) -> F {
        self.inner
    }
}

impl<F: Read> Read for Section<F> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.inner.read(buf)
    }
}

impl<F: Write> Write for Section<F> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.inner.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

impl<F: Seek> Seek for Section<F> {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        let pos = match pos {
            SeekFrom::Start(n) => SeekFrom::Start(
                n.checked_add(self.base)
                    .ok_or(io::ErrorKind::InvalidInput)?,
            ),
            other => other,
        };
        self.inner
            .seek(pos)?
            .checked_sub(self.base)
            .ok_or_else(|| io::ErrorKind::InvalidInput.into())
    }
}

/// 让 `Section` 中写好的条目以整个文件为基准：偏移加上 `base`。
pub(crate) fn rebase(entries: &mut [CentralEntry], base: u64) -> anyhow::Result<()> {
    for e in entries {
        e.set_local_offset(e.local_start + base)?;
    }
    Ok(())
}

/// 条目之后最近的结构位置。`starts` 须已排序。
pub(crate) fn boundary_after(starts: &[u64], entry: &CentralEntry) -> u64 {
    let i = starts.partition_point(|&s| s <= entry.local_start);
    starts.get(i).copied().unwrap_or(entry.local_start)
}

/// 所有本地头与中央目录的位置，已排序。
pub(crate) fn structure_starts(entries: &[CentralEntry], central_start: u64) -> Vec<u64> {
    let mut starts: Vec<u64> = entries.iter().map(|e| e.local_start).collect();
    starts.push(central_start);
    starts.sort_unstable();
    starts
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    /// 拼一个中央目录头：名字 `n`、注释 `c`。
    fn central(size: u32, csize: u32, offset: u32, extra: &[u8]) -> Vec<u8> {
        let mut h = vec![0u8; CENTRAL_LEN];
        h[..4].copy_from_slice(CENTRAL_SIG);
        h[6] = 20;
        h[20..24].copy_from_slice(&csize.to_le_bytes());
        h[24..28].copy_from_slice(&size.to_le_bytes());
        h[28] = 1;
        h[30..32].copy_from_slice(&(extra.len() as u16).to_le_bytes());
        h[32] = 1;
        h[42..46].copy_from_slice(&offset.to_le_bytes());
        h.push(b'n');
        h.extend(extra);
        h.push(b'c');
        h
    }

    fn parse(header: &[u8]) -> CentralEntry {
        let mut bytes = header.to_vec();
        bytes.extend(b"PK\x05\x06");
        let mut all = read_central_directory(&mut Cursor::new(bytes), 0, 0).unwrap();
        assert_eq!(all.len(), 1);
        all.remove(0)
    }

    fn zip64(values: &[u64]) -> Vec<u8> {
        let mut f = ZIP64_ID.to_le_bytes().to_vec();
        f.extend((values.len() as u16 * 8).to_le_bytes());
        f.extend(values.iter().flat_map(|v| v.to_le_bytes()));
        f
    }

    /// 偏移跨过 4 GiB 时补 ZIP64 值，且不影响其余扩展字段、大小与注释。
    #[test]
    fn local_offset_beyond_4gib() {
        const BIG: u64 = 5 << 30;
        let ut: &[u8] = b"UT\x05\x00\x01\x01\x02\x03\x04";
        // 末尾 3 字节是不成形的填充。
        let padded = [ut, &[0, 0, 0]].concat();
        let sizes = [ut, &zip64(&[BIG + 1, BIG])].concat();
        let cases = [
            (central(7, 5, 9, &padded), 7, 5),
            (central(u32::MAX, u32::MAX, 9, &sizes), BIG + 1, BIG),
            (central(7, u32::MAX, 9, &zip64(&[BIG])), 7, BIG),
        ];
        for (header, size, csize) in cases {
            let mut e = parse(&header);
            e.set_local_offset(BIG + 2).unwrap();
            let got = parse(&e.header);
            assert_eq!((got.size, got.compressed_size), (size, csize));
            assert_eq!(got.local_start, BIG + 2);
            assert_eq!(got.header[6], 45);
            assert_eq!(got.header.last(), Some(&b'c'));
            let has_ut = |h: &[u8]| h.windows(ut.len()).any(|w| w == ut);
            assert_eq!(has_ut(&got.header), has_ut(&header));
        }
    }

    /// 偏移已在 ZIP64 字段里的，改小后仍留在原处，头部长度不变。
    #[test]
    fn local_offset_in_zip64_field_stays() {
        let header = central(u32::MAX, 5, u32::MAX, &zip64(&[6 << 30, 5 << 30]));
        let mut e = parse(&header);
        assert_eq!(e.local_start, 5 << 30);
        e.set_local_offset(42).unwrap();
        assert_eq!(e.header.len(), header.len());
        let got = parse(&e.header);
        assert_eq!((got.size, got.local_start), (6 << 30, 42));
    }

    /// 中央目录位于 4 GiB 之后、或条目数超出 16 位时写 ZIP64 结尾记录，`zip` 库能读回。
    #[test]
    fn zip64_end_records() {
        const START: u64 = 5 << 30;
        let mut f = tempfile::tempfile().unwrap();
        f.seek(SeekFrom::Start(START)).unwrap(); // 稀疏文件，不实际占用空间
        write_central_directory(&mut f, START, &[], b"note").unwrap();
        let ar = zip::ZipArchive::new(&mut f).unwrap();
        assert_eq!(ar.central_directory_start(), START);
        assert_eq!(ar.comment(), b"note");

        let entries: Vec<_> = (0..70_000u32)
            .map(|i| {
                let mut e = parse(&central(0, 0, 0, b""));
                e.header.splice(CENTRAL_LEN..CENTRAL_LEN + 1, i.to_le_bytes());
                e.header[28] = 4;
                e
            })
            .collect();
        let mut out = Vec::new();
        write_central_directory(&mut out, 0, &entries, b"").unwrap();
        assert_eq!(zip::ZipArchive::new(Cursor::new(out)).unwrap().len(), 70_000);
    }
}
