//! 密码库（Tauri 版 `passwords.rs` 的移植）：明文只存系统凭据库（服务名
//! `dev.vela.origami.passwords`），索引存 `paths::data_dir()/passwords.json`，与 Tauri 版共用
//! （同一文件、同一字段名、同一保险库项），两个版本看到的是同一份密码。
//!
//! 与 Tauri 版的差别只在存储位置的来源（`crate::paths` 代替 `AppHandle`），以及把
//! “索引文件 + 凭据库”抽成 [`Store`]，便于单元测试迁移逻辑而不碰真实钥匙串。
//!
//! 规则（AGENTS.md）：
//! - 明文只写凭据库；索引只有 id、指纹、备注、时间戳。读写索引时自动迁移旧明文。
//! - 列表、去重、标记使用都只读索引，不触碰凭据库（打开管理器不弹钥匙串）。
//! - 回退密码经 [`lazy`] 延迟读取：先试显式密码，失败后才读凭据库。
//!
//! 凭据库读写可能阻塞（macOS 钥匙串会弹系统框），界面应在后台线程调用这里的函数。

use anyhow::Context;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

pub use origami_core::passwords::LazyPasswords;

/// 系统凭据库里的 service 名。
const KR_SERVICE: &str = "dev.vela.origami.passwords";

/// 单一“保险库”凭据项的 account：所有明文以一个 JSON blob（{id: 明文}）整体存放，
/// 读取 / 写入全部密码只触碰一个钥匙串项 → 只弹一次系统授权。
const VAULT_ACCOUNT: &str = "__vault__";

/// 索引文件名（与 Tauri 版相同）。
const INDEX_FILE: &str = "passwords.json";

/// 列表展示用的元数据：不含明文，读取它不会触碰系统凭据库。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PwMeta {
    pub id: String,
    pub label: Option<String>,
    pub added_at: u64,
    pub last_used: Option<u64>,
}

/// 显示明文时按需返回（仅在用户主动“显示密码”时调用，会读凭据库）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RevealedPassword {
    pub id: String,
    pub password: String,
}

/// 磁盘索引条目：不含密码明文（字段名与 Tauri 版一致，保证两版共用）。
/// - `fp`：明文指纹（FNV-1a），用于去重 / 标记使用，避免为此读取凭据库。
/// - 兼容旧版明文文件：旧条目无 `id`、含 `password`，加载时自动迁移。
#[derive(Debug, Clone, Serialize, Deserialize)]
struct IndexEntry {
    #[serde(default)]
    id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    password: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    fp: Option<String>,
    label: Option<String>,
    added_at: u64,
    last_used: Option<u64>,
}

// ---------------- 存储后端 ----------------

/// 凭据库抽象：生产环境是系统钥匙串 / 凭据管理器，测试里是内存表。
trait Vault: Send + Sync {
    /// 条目不存在时为 `Ok(None)`；读取失败（用户拒绝钥匙串授权、钥匙串锁定等）必须返回错误，
    /// 不能当成“没有”：保险库是一整项，按空的写回去会抹掉全部密码。
    fn get(&self, account: &str) -> anyhow::Result<Option<String>>;
    fn set(&self, account: &str, secret: &str) -> anyhow::Result<()>;
    fn del(&self, account: &str);
}

/// 系统凭据库（keyring）。
struct KeyringVault;

impl KeyringVault {
    fn entry(account: &str) -> anyhow::Result<keyring::Entry> {
        Ok(keyring::Entry::new(KR_SERVICE, account)?)
    }
}

impl Vault for KeyringVault {
    fn get(&self, account: &str) -> anyhow::Result<Option<String>> {
        match Self::entry(account)?.get_password() {
            Ok(s) => Ok(Some(s)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(anyhow::Error::new(e).context("读取系统凭据库失败")),
        }
    }
    fn set(&self, account: &str, secret: &str) -> anyhow::Result<()> {
        Self::entry(account)?.set_password(secret)?;
        Ok(())
    }
    fn del(&self, account: &str) {
        if let Ok(e) = Self::entry(account) {
            let _ = e.delete_credential();
        }
    }
}

/// 索引文件 + 凭据库。
struct Store<'a> {
    index: PathBuf,
    vault: &'a dyn Vault,
}

fn default_store() -> Store<'static> {
    static VAULT: KeyringVault = KeyringVault;
    Store { index: crate::paths::data_dir().join(INDEX_FILE), vault: &VAULT }
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn new_id() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let c = COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("pw-{nanos:x}-{c:x}")
}

/// 明文指纹（FNV-1a 64-bit）。仅用于去重 / 匹配，跨进程稳定、不落明文。须与 Tauri 版一致。
fn fingerprint(password: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in password.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// 补齐缺失的 id（纯文件操作，不触碰凭据库）。
fn assign_ids(idx: &mut [IndexEntry]) -> bool {
    let mut changed = false;
    for e in idx.iter_mut() {
        if e.id.is_empty() {
            e.id = new_id();
            changed = true;
        }
    }
    changed
}

impl Store<'_> {
    fn load_index(&self) -> Vec<IndexEntry> {
        fs::read_to_string(&self.index)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    fn save_index(&self, idx: &[IndexEntry]) -> anyhow::Result<()> {
        if let Some(dir) = self.index.parent() {
            fs::create_dir_all(dir)?;
        }
        // 先写临时文件再改名：写到一半被打断（进程退出、断电）时旧索引仍完整，
        // 不会留下读不出来、被当成空列表的 passwords.json。
        let tmp = self.index.with_extension("json.tmp");
        fs::write(&tmp, serde_json::to_string_pretty(idx)?)?;
        fs::rename(&tmp, &self.index)?;
        Ok(())
    }

    /// 读取保险库（单个凭据项）：{id: 明文}。读不出来时返回错误，调用方不得继续写入。
    fn read_vault(&self) -> anyhow::Result<HashMap<String, String>> {
        match self.vault.get(VAULT_ACCOUNT)? {
            Some(s) => serde_json::from_str(&s).context("系统凭据库里的密码数据无法解析"),
            None => Ok(HashMap::new()),
        }
    }

    /// 写回保险库；为空时删除该项。
    fn write_vault(&self, vault: &HashMap<String, String>) -> anyhow::Result<()> {
        if vault.is_empty() {
            self.vault.del(VAULT_ACCOUNT);
            Ok(())
        } else {
            self.vault.set(VAULT_ACCOUNT, &serde_json::to_string(vault)?)
        }
    }

    /// 读取索引 + 保险库，并完成一次性迁移：旧版明文文件、旧版“每条一个凭据项”
    /// 统一合并进单一保险库，并删除旧的逐条项。旧数据只在保险库写成功之后才清除。
    fn load_all(&self) -> anyhow::Result<(Vec<IndexEntry>, HashMap<String, String>)> {
        let mut idx = self.load_index();
        let mut idx_changed = assign_ids(&mut idx);
        let mut vault = self.read_vault()?;
        let mut vault_changed = false;
        let mut migrated = Vec::new();
        for e in idx.iter_mut() {
            if let Some(pw) = e.password.take() {
                // 旧版明文文件 → 保险库。
                if e.fp.is_none() {
                    e.fp = Some(fingerprint(&pw));
                }
                vault.insert(e.id.clone(), pw);
                idx_changed = true;
                vault_changed = true;
            } else if !vault.contains_key(&e.id) {
                // 旧版逐条凭据项（account = id）→ 保险库，随后删除旧项。
                if let Ok(Some(pw)) = self.vault.get(&e.id) {
                    if e.fp.is_none() {
                        e.fp = Some(fingerprint(&pw));
                        idx_changed = true;
                    }
                    vault.insert(e.id.clone(), pw);
                    migrated.push(e.id.clone());
                    vault_changed = true;
                }
            }
        }
        if vault_changed {
            self.write_vault(&vault)?;
            migrated.iter().for_each(|id| self.vault.del(id));
        }
        if idx_changed {
            let _ = self.save_index(&idx);
        }
        Ok((idx, vault))
    }

    /// 读索引（不读凭据库）；若索引里还有旧版明文，立即迁进保险库，保证明文不留在磁盘上。
    /// 迁移不成功时原样返回，下次再试。
    fn load_index_migrated(&self) -> Vec<IndexEntry> {
        let idx = self.load_index();
        if idx.iter().any(|e| e.password.is_some()) {
            if let Ok((migrated, _)) = self.load_all() {
                return migrated;
            }
        }
        idx
    }

    fn list_meta(&self) -> Vec<PwMeta> {
        let mut idx = self.load_index_migrated();
        if assign_ids(&mut idx) {
            let _ = self.save_index(&idx);
        }
        idx.into_iter()
            .map(|e| PwMeta { id: e.id, label: e.label, added_at: e.added_at, last_used: e.last_used })
            .collect()
    }

    /// 只读场景用：读不出来时按没有密码处理。结果不可用于写回。
    fn load_all_or_empty(&self) -> (Vec<IndexEntry>, HashMap<String, String>) {
        self.load_all().unwrap_or_else(|e| {
            eprintln!("读取已存密码失败：{e:#}");
            Default::default()
        })
    }

    fn reveal_all(&self) -> Vec<RevealedPassword> {
        let (idx, vault) = self.load_all_or_empty();
        idx.into_iter()
            .filter_map(|e| vault.get(&e.id).map(|pw| RevealedPassword { id: e.id, password: pw.clone() }))
            .collect()
    }

    fn add(&self, password: String, label: Option<String>) -> anyhow::Result<()> {
        let mut idx = self.load_index_migrated();
        assign_ids(&mut idx);
        let fp = fingerprint(&password);
        // 先按指纹去重（纯文件）：已存在则只更新备注，完全不触碰凭据库。
        if let Some(slot) = idx.iter_mut().find(|e| e.fp.as_deref() == Some(fp.as_str())) {
            slot.label = label.or(slot.label.take());
            return self.save_index(&idx);
        }
        let mut vault = self.read_vault()?;
        let id = new_id();
        vault.insert(id.clone(), password);
        self.write_vault(&vault)?;
        idx.push(IndexEntry { id, password: None, fp: Some(fp), label, added_at: now(), last_used: None });
        self.save_index(&idx)
    }

    fn remove(&self, id: &str) -> anyhow::Result<()> {
        let mut idx = self.load_index_migrated();
        assign_ids(&mut idx);
        idx.retain(|e| e.id != id);
        let mut vault = self.read_vault()?;
        vault.remove(id);
        self.write_vault(&vault)?;
        self.vault.del(id); // 清掉可能残留的旧版逐条项
        self.save_index(&idx)
    }

    fn mark_used(&self, password: &str) {
        let fp = fingerprint(password);
        let mut idx = self.load_index_migrated();
        assign_ids(&mut idx);
        if let Some(e) = idx.iter_mut().find(|e| e.fp.as_deref() == Some(fp.as_str())) {
            e.last_used = Some(now());
            let _ = self.save_index(&idx);
        }
    }

    fn reorder(&self, order: &[String]) -> anyhow::Result<()> {
        let mut idx = self.load_index_migrated();
        assign_ids(&mut idx);
        let rank = |e: &IndexEntry| order.iter().position(|o| o == &e.id).unwrap_or(usize::MAX);
        idx.sort_by_key(rank);
        self.save_index(&idx)
    }

    fn export_to_file(&self, path: &Path, sep: Option<&str>) -> anyhow::Result<ExportReport> {
        let sep = effective_sep(sep);
        let (idx, vault) = self.load_all()?;
        let mut items = Vec::new();
        let mut skipped = 0usize;
        for e in idx {
            let Some(pw) = vault.get(&e.id) else { continue };
            if pw.contains(sep) || (sep == DEFAULT_SEPARATOR && pw.contains('\r')) {
                skipped += 1;
                continue;
            }
            items.push(pw.as_str());
        }
        let mut text = items.join(sep);
        // 换行分隔时补一个行尾；自定义分隔符不追加，避免多出一个空项。
        if sep == DEFAULT_SEPARATOR && !text.is_empty() {
            text.push('\n');
        }
        fs::write(path, text)?;
        // 明文文件，尽量收紧权限（仅本人可读写）；不支持的平台忽略。
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
        }
        Ok(ExportReport { exported: items.len(), skipped })
    }

    fn import_from_file(&self, path: &Path, sep: Option<&str>) -> anyhow::Result<ImportReport> {
        let text = decode_text(&fs::read(path)?);
        self.add_many(split_import(&text, sep))
    }

    fn add_many(&self, list: Vec<String>) -> anyhow::Result<ImportReport> {
        let (mut idx, mut vault) = self.load_all()?;
        let mut seen: HashSet<String> = idx.iter().filter_map(|e| e.fp.clone()).collect();
        let mut added = 0usize;
        let mut duplicated = 0usize;
        for pw in list {
            let fp = fingerprint(&pw);
            if !seen.insert(fp.clone()) {
                duplicated += 1;
                continue;
            }
            let id = new_id();
            vault.insert(id.clone(), pw);
            idx.push(IndexEntry { id, password: None, fp: Some(fp), label: None, added_at: now(), last_used: None });
            added += 1;
        }
        if added > 0 {
            self.write_vault(&vault)?;
            self.save_index(&idx)?;
        }
        Ok(ImportReport { added, duplicated })
    }

    fn candidates(&self) -> Vec<String> {
        // 一条都没存过就不碰凭据库，免得白弹一次授权。
        if self.load_index().is_empty() {
            return Vec::new();
        }
        let (idx, vault) = self.load_all_or_empty();
        idx.into_iter().filter_map(|e| vault.get(&e.id).cloned()).collect()
    }
}

// ---------------- 导入 / 导出 ----------------

/// 导入 / 导出的默认分隔符：换行。
pub const DEFAULT_SEPARATOR: &str = "\n";

/// 导出结果统计。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExportReport {
    pub exported: usize,
    /// 密码本身含分隔符，写出后无法再正确切分，跳过。
    pub skipped: usize,
}

/// 导入结果统计。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImportReport {
    pub added: usize,
    /// 与已存在（或文件内前面出现过）的密码重复，跳过。
    pub duplicated: usize,
}

/// 空分隔符视作未指定 → 用默认换行。
fn effective_sep(sep: Option<&str>) -> &str {
    match sep {
        Some(s) if !s.is_empty() => s,
        _ => DEFAULT_SEPARATOR,
    }
}

/// 解码导入文件：按 UTF-8 宽松解码并去掉 BOM。
fn decode_text(raw: &[u8]) -> String {
    let s = String::from_utf8_lossy(raw).into_owned();
    s.strip_prefix('\u{feff}').map(str::to_string).unwrap_or(s)
}

/// 按分隔符切分导入文本；只丢弃纯空白项（首尾空格可能是密码的一部分，不做 trim）。
fn split_import(text: &str, sep: Option<&str>) -> Vec<String> {
    let sep = effective_sep(sep);
    let parts: Vec<String> = if sep == DEFAULT_SEPARATOR {
        // 兼容 CRLF：按 \n 切分后去掉行尾的 \r。
        text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l).to_string()).collect()
    } else {
        text.split(sep).map(str::to_string).collect()
    };
    parts.into_iter().filter(|s| !s.trim().is_empty()).collect()
}

/// 分隔符输入框里的 `\n` `\r` `\t` `\\` 按转义处理；留空 = 默认（换行）。
/// 同 Tauri 版前端 `parseSeparator`。
pub fn parse_separator(raw: &str) -> Option<String> {
    if raw.is_empty() {
        return None;
    }
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' {
            let mapped = match chars.peek() {
                Some('n') => Some('\n'),
                Some('r') => Some('\r'),
                Some('t') => Some('\t'),
                Some('\\') => Some('\\'),
                _ => None,
            };
            if let Some(m) = mapped {
                chars.next();
                out.push(m);
                continue;
            }
        }
        out.push(c);
    }
    Some(out)
}

// ---------------- 公开接口 ----------------

/// 所有公开接口串行执行：`passwords.json` 与 `__vault__` 都是读改写，界面上快速连续
/// 增删（各自在后台线程）时不加锁会互相覆盖，留下本该删掉的明文或丢掉新加的密码。
static STORE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn locked<R>(f: impl FnOnce(Store<'static>) -> R) -> R {
    let _guard = STORE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    f(default_store())
}

/// 正在后台保存的密码数。界面线程退出前要等它归零（见 `main.rs` 的 `quit_if_idle`），
/// 否则 ask 窗口解压成功后随即关闭、进程退出，保存线程会被半路结束。
static SAVES_IN_FLIGHT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// 是否还有密码在后台保存。
pub fn saves_in_flight() -> bool {
    SAVES_IN_FLIGHT.load(std::sync::atomic::Ordering::SeqCst) > 0
}

/// 在后台线程保存密码，`used` 时再标记刚刚成功使用。凭据库可能弹系统授权（macOS 钥匙串），
/// 不能放在界面线程上等用户回答。
pub fn save_in_background(password: String, used: bool) {
    use std::sync::atomic::Ordering;
    /// 线程结束（包括 panic）时把计数减回去。
    struct InFlight;
    impl Drop for InFlight {
        fn drop(&mut self) {
            SAVES_IN_FLIGHT.fetch_sub(1, Ordering::SeqCst);
        }
    }
    // 在起线程之前计数，调用方随后关窗口时一定能看到。
    SAVES_IN_FLIGHT.fetch_add(1, Ordering::SeqCst);
    let guard = InFlight;
    let spawned = std::thread::Builder::new().name("save-password".into()).spawn(move || {
        let _guard = guard;
        if let Err(e) = add(password.clone(), None) {
            eprintln!("保存密码失败：{e:#}");
        }
        if used {
            mark_used(&password);
        }
    });
    if let Err(e) = spawned {
        // 闭包（连同 guard）已被丢弃，计数已减回。
        eprintln!("保存密码失败：{e}");
    }
}

/// 引擎回退时尝试的已存密码，按列表（用户可调整的）顺序。会读一次凭据库。
pub fn candidates() -> Vec<String> {
    locked(|s| s.candidates())
}

/// 引擎用的惰性回退密码：只有显式密码失败、真的需要回退时才读凭据库。
pub fn lazy() -> LazyPasswords {
    LazyPasswords::new(candidates)
}

/// 保存一个密码；已存在（按指纹）时只更新备注，不碰凭据库。
pub fn add(password: String, label: Option<String>) -> anyhow::Result<()> {
    locked(|s| s.add(password, label))
}

/// 标记某个密码刚刚成功使用过（按指纹匹配，不读凭据库）。
pub fn mark_used(password: &str) {
    locked(|s| s.mark_used(password))
}

/// 列表元数据（不含明文，不读凭据库）。
pub fn list_meta() -> Vec<PwMeta> {
    locked(|s| s.list_meta())
}

/// 读取全部明文（仅在用户主动“显示密码”且已过系统认证后调用）。
pub fn reveal_all() -> Vec<RevealedPassword> {
    locked(|s| s.reveal_all())
}

/// 删除一条（索引与凭据同步删除）。
pub fn remove(id: &str) -> anyhow::Result<()> {
    locked(|s| s.remove(id))
}

/// 按给定 id 顺序重排；未列出的条目保持相对顺序追加到末尾。
pub fn reorder(order: &[String]) -> anyhow::Result<()> {
    locked(|s| s.reorder(order))
}

/// 导出全部明文到文本文件（`sep` 为 None / 空时按换行分隔）。
pub fn export_to_file(path: &Path, sep: Option<&str>) -> anyhow::Result<ExportReport> {
    locked(|s| s.export_to_file(path, sep))
}

/// 从文本文件导入（`sep` 为 None / 空时按换行分隔），重复的跳过。
pub fn import_from_file(path: &Path, sep: Option<&str>) -> anyhow::Result<ImportReport> {
    locked(|s| s.import_from_file(path, sep))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// 第二个字段为 true 时模拟用户拒绝授权：读取失败，写入和删除仍然放行（macOS 默认如此）。
    #[derive(Default)]
    struct MemVault(Mutex<HashMap<String, String>>, std::sync::atomic::AtomicBool);

    impl Vault for MemVault {
        fn get(&self, account: &str) -> anyhow::Result<Option<String>> {
            anyhow::ensure!(!self.1.load(Ordering::Relaxed), "denied");
            Ok(self.0.lock().unwrap().get(account).cloned())
        }
        fn set(&self, account: &str, secret: &str) -> anyhow::Result<()> {
            self.0.lock().unwrap().insert(account.into(), secret.into());
            Ok(())
        }
        fn del(&self, account: &str) {
            self.0.lock().unwrap().remove(account);
        }
    }

    fn store<'a>(dir: &tempfile::TempDir, vault: &'a MemVault) -> Store<'a> {
        Store { index: dir.path().join(INDEX_FILE), vault }
    }

    #[test]
    fn fingerprint_matches_tauri() {
        // 与 Tauri 版同一算法：FNV-1a 64 的空串值即 offset basis。
        assert_eq!(fingerprint(""), "cbf29ce484222325");
        assert_ne!(fingerprint("a"), fingerprint("b"));
    }

    #[test]
    fn index_is_replaced_atomically() {
        let dir = tempfile::tempdir().unwrap();
        let vault = MemVault::default();
        let s = store(&dir, &vault);
        s.add("one".into(), None).unwrap();
        s.add("two".into(), Some("b".into())).unwrap();
        // 写完不留临时文件，索引完整可读。
        let names: Vec<_> = std::fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(names, vec![std::ffi::OsString::from(INDEX_FILE)]);
        assert_eq!(s.list_meta().len(), 2);
    }

    #[test]
    fn migrates_legacy_plaintext_index() {
        let dir = tempfile::tempdir().unwrap();
        let vault = MemVault::default();
        let s = store(&dir, &vault);
        // 最早的版本：无 id、明文写在索引里。
        std::fs::write(
            &s.index,
            r#"[{"password":"hunter2","label":"old","added_at":1,"last_used":null}]"#,
        )
        .unwrap();

        // 只列元数据也要把明文迁走，不能继续留在磁盘上。
        let meta = s.list_meta();
        assert_eq!(meta.len(), 1);
        assert_eq!(meta[0].label.as_deref(), Some("old"));
        let on_disk = std::fs::read_to_string(&s.index).unwrap();
        assert!(!on_disk.contains("hunter2"), "索引里不应再有明文：{on_disk}");
        assert!(on_disk.contains("\"fp\""));

        let revealed = s.reveal_all();
        assert_eq!(revealed, vec![RevealedPassword { id: meta[0].id.clone(), password: "hunter2".into() }]);
        assert_eq!(s.candidates(), vec!["hunter2".to_string()]);
    }

    #[test]
    fn migrates_legacy_per_entry_credentials() {
        let dir = tempfile::tempdir().unwrap();
        let vault = MemVault::default();
        let s = store(&dir, &vault);
        // 第二代：索引有 id 无明文，明文在以 id 为 account 的逐条凭据里。
        std::fs::write(&s.index, r#"[{"id":"pw-1","label":null,"added_at":1,"last_used":null}]"#).unwrap();
        vault.set("pw-1", "s3cret").unwrap();

        assert_eq!(s.candidates(), vec!["s3cret".to_string()]);
        assert!(vault.get("pw-1").unwrap().is_none(), "旧逐条项应被删除");
        let blob = vault.get(VAULT_ACCOUNT).unwrap().unwrap();
        assert!(blob.contains("s3cret"));
    }

    #[test]
    fn denied_read_never_overwrites_the_vault() {
        let dir = tempfile::tempdir().unwrap();
        let vault = MemVault::default();
        let s = store(&dir, &vault);
        s.add("a".into(), None).unwrap();
        s.add("b".into(), None).unwrap();
        let id = s.list_meta()[0].id.clone();
        let file = dir.path().join("in.txt");
        std::fs::write(&file, "c\nd\n").unwrap();

        vault.1.store(true, Ordering::Relaxed);
        assert!(s.add("c".into(), None).is_err());
        assert!(s.remove(&id).is_err());
        assert!(s.import_from_file(&file, None).is_err());
        assert!(s.candidates().is_empty());

        vault.1.store(false, Ordering::Relaxed);
        assert_eq!(s.candidates(), vec!["a", "b"]);
    }

    #[test]
    fn denied_migration_keeps_the_old_data() {
        let dir = tempfile::tempdir().unwrap();
        let vault = MemVault::default();
        let s = store(&dir, &vault);
        std::fs::write(&s.index, r#"[{"password":"hunter2","label":null,"added_at":1,"last_used":null}]"#).unwrap();
        vault.1.store(true, Ordering::Relaxed);
        assert_eq!(s.list_meta().len(), 1);
        vault.1.store(false, Ordering::Relaxed);
        assert_eq!(s.candidates(), vec!["hunter2"]);
    }

    #[test]
    fn list_meta_does_not_touch_vault() {
        let dir = tempfile::tempdir().unwrap();
        let vault = MemVault::default();
        let s = store(&dir, &vault);
        s.add("a".into(), None).unwrap();
        // 清空凭据库后列表仍可读（证明列表只依赖索引）。
        vault.0.lock().unwrap().clear();
        assert_eq!(s.list_meta().len(), 1);
    }

    #[test]
    fn add_dedupes_by_fingerprint_and_updates_label() {
        let dir = tempfile::tempdir().unwrap();
        let vault = MemVault::default();
        let s = store(&dir, &vault);
        s.add("pw".into(), None).unwrap();
        s.add("pw".into(), Some("note".into())).unwrap();
        let meta = s.list_meta();
        assert_eq!(meta.len(), 1);
        assert_eq!(meta[0].label.as_deref(), Some("note"));
        s.mark_used("pw");
        assert!(s.list_meta()[0].last_used.is_some());
    }

    #[test]
    fn remove_and_reorder() {
        let dir = tempfile::tempdir().unwrap();
        let vault = MemVault::default();
        let s = store(&dir, &vault);
        for p in ["a", "b", "c"] {
            s.add(p.into(), None).unwrap();
        }
        let ids: Vec<String> = s.list_meta().into_iter().map(|m| m.id).collect();
        s.reorder(&[ids[2].clone(), ids[0].clone()]).unwrap();
        assert_eq!(s.candidates(), vec!["c", "a", "b"]);
        s.remove(&ids[0]).unwrap();
        assert_eq!(s.candidates(), vec!["c", "b"]);
        s.remove(&ids[1]).unwrap();
        s.remove(&ids[2]).unwrap();
        assert!(vault.get(VAULT_ACCOUNT).unwrap().is_none(), "清空后应删除保险库项");
    }

    #[test]
    fn export_import_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let vault = MemVault::default();
        let s = store(&dir, &vault);
        for p in ["one", "two", "has\nnewline"] {
            s.add(p.into(), None).unwrap();
        }
        let out = dir.path().join("out.txt");
        let r = s.export_to_file(&out, None).unwrap();
        assert_eq!(r, ExportReport { exported: 2, skipped: 1 });
        assert_eq!(std::fs::read_to_string(&out).unwrap(), "one\ntwo\n");

        let dir2 = tempfile::tempdir().unwrap();
        let vault2 = MemVault::default();
        let s2 = store(&dir2, &vault2);
        s2.add("two".into(), None).unwrap();
        let r = s2.import_from_file(&out, None).unwrap();
        assert_eq!(r, ImportReport { added: 1, duplicated: 1 });
        assert_eq!(s2.candidates(), vec!["two", "one"]);
    }

    #[test]
    fn import_split_rules() {
        assert_eq!(split_import("\u{feff}a\r\nb\n\n  \n c ", None).len(), 3);
        let text = decode_text("\u{feff}a\r\n b\n".as_bytes());
        assert_eq!(split_import(&text, None), vec!["a", " b"]);
        assert_eq!(split_import("x;;y;", Some(";")), vec!["x", "y"]);
        assert_eq!(split_import("x;y", Some("")), vec!["x;y"]);
    }

    #[test]
    fn separator_escapes() {
        assert_eq!(parse_separator(""), None);
        assert_eq!(parse_separator("\\n").as_deref(), Some("\n"));
        assert_eq!(parse_separator("\\t|\\\\").as_deref(), Some("\t|\\"));
        assert_eq!(parse_separator("\\x").as_deref(), Some("\\x"));
        assert_eq!(parse_separator(",").as_deref(), Some(","));
    }
}
