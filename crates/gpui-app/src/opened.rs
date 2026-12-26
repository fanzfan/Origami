//! 用外部程序打开的包内文件：解压到缓存目录的临时副本、发现修改后写回、用完清理。
//!
//! 每次打开都用新的目录，不会覆盖用户改过的副本。主窗口关闭时删除；没来得及删的
//! （文件正被占用、进程被结束）下次启动时清理，其中改过而没写回的保留一段时间。

use crate::dialogs::password_prompt::PromptAnswer;
use crate::jobs;
use origami_core::Ctx;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime};

/// 上次运行遗留的、改过却没写回的副本保留多久。
const KEEP_MODIFIED: Duration = Duration::from_secs(30 * 24 * 3600);

/// 判断文件是否改过的依据。
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
struct Stamp {
    len: u64,
    mtime: Option<Duration>,
}

impl Stamp {
    fn of(path: &Path) -> Option<Self> {
        let m = std::fs::metadata(path).ok()?;
        let mtime = m.modified().ok().and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok());
        Some(Self { len: m.len(), mtime })
    }
}

#[derive(Clone)]
pub struct OpenedFile {
    pub archive: PathBuf,
    entry: String,
    encoding: String,
    password: Option<String>,
    /// 归档支持修改，且副本的文件名与条目名一致（写回时按文件名替换条目）。
    pub writable: bool,
    dir: PathBuf,
    pub file: PathBuf,
    archive_stamp: Option<Stamp>,
    /// 与归档内容一致时的状态。
    saved: Option<Stamp>,
    /// 上次问过用户的状态，同一次修改只问一遍。
    asked: Option<Stamp>,
}

impl OpenedFile {
    pub fn name(&self) -> String {
        crate::main_window::file_name(&self.file)
    }

    fn modified(&self) -> bool {
        // 文件不在了（被用户移走）就没有可写回的内容。
        Stamp::of(&self.file).is_some_and(|now| Some(now) != self.saved)
    }
}

#[derive(Default)]
pub struct OpenedFiles(Vec<OpenedFile>);

impl OpenedFiles {
    /// 已经打开过、可以直接再用的副本：改过的一定沿用；没改过的，归档也没变才沿用。
    pub fn reusable(&self, archive: &Path, entry: &str) -> Option<PathBuf> {
        let same = |f: &&OpenedFile| f.archive == archive && f.entry == entry && f.file.exists();
        self.0
            .iter()
            .rev()
            .filter(same)
            .find(|f| f.modified() || f.archive_stamp == Stamp::of(archive))
            .map(|f| f.file.clone())
    }

    /// 登记解压好的副本。须在交给外部程序之前调用。
    #[allow(clippy::too_many_arguments)]
    pub fn add(&mut self, archive: &Path, format: &str, split: bool, entry: &str, encoding: &str, password: Option<String>, dir: PathBuf, file: PathBuf) {
        let rel = file.strip_prefix(&dir).unwrap_or(&file);
        let rel = rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
        let saved = Stamp::of(&file);
        write_note(&dir, saved);
        self.0.push(OpenedFile {
            archive: archive.to_path_buf(),
            entry: entry.to_string(),
            encoding: encoding.to_string(),
            password,
            writable: jobs::is_editable_format(format) && !split && rel == entry,
            dir,
            file,
            archive_stamp: Stamp::of(archive),
            saved,
            asked: saved,
        });
    }

    /// 取一个改过、还没问过用户的副本，并记为已问。
    pub fn take_newly_modified(&mut self) -> Option<OpenedFile> {
        let f = self.0.iter_mut().find(|f| f.modified() && Stamp::of(&f.file) != f.asked)?;
        f.asked = Stamp::of(&f.file);
        Some(f.clone())
    }

    pub fn unsaved(&self) -> Vec<OpenedFile> {
        self.0.iter().filter(|f| f.modified()).cloned().collect()
    }

    pub fn set_password(&mut self, archive: &Path, password: &str) {
        for f in self.0.iter_mut().filter(|f| f.archive == archive) {
            f.password = Some(password.to_string());
        }
    }

    /// 写回成功：`stamp` 是写回前的状态，写回期间又有改动的仍算没保存。
    pub fn mark_saved(&mut self, done: &WriteBack) {
        for f in self.0.iter_mut().filter(|f| f.file == done.file) {
            f.saved = done.stamp;
            write_note(&f.dir, done.stamp);
        }
    }

    /// 删除全部副本。正被占用而删不掉的留给下次启动清理。
    pub fn clean(&mut self) {
        for f in self.0.drain(..) {
            remove_item(&f.dir);
        }
        let _ = std::fs::remove_dir(session_dir());
    }

    /// 放弃没写回的修改。
    pub fn discard(&mut self) {
        for f in &mut self.0 {
            f.saved = Stamp::of(&f.file);
            write_note(&f.dir, f.saved);
        }
    }
}

/// 写回归档所需的信息。
#[derive(Clone)]
pub struct WriteBack {
    pub archive: PathBuf,
    file: PathBuf,
    /// 条目在包内的目录。
    parent: String,
    encoding: String,
    password: Option<String>,
    /// 写回时另外输入的密码，优先使用。
    pub answer: Option<PromptAnswer>,
    stamp: Option<Stamp>,
}

impl From<&OpenedFile> for WriteBack {
    fn from(f: &OpenedFile) -> Self {
        Self {
            archive: f.archive.clone(),
            file: f.file.clone(),
            parent: f.entry.rsplit_once('/').map(|(p, _)| p.to_string()).unwrap_or_default(),
            encoding: f.encoding.clone(),
            password: f.password.clone(),
            answer: None,
            stamp: Stamp::of(&f.file),
        }
    }
}

impl WriteBack {
    pub fn run(&self, ctx: &Ctx) -> origami_core::Result<String> {
        let source = [self.file.to_string_lossy().into_owned()];
        let password = self.answer.as_ref().map(|a| a.password.clone()).or_else(|| self.password.clone());
        jobs::edit_with_passwords(password, |pw| {
            let opts = jobs::edit_opts(pw, &self.encoding);
            origami_core::edit::add_files(ctx, &self.archive, &source, &self.parent, &opts)
        })
    }
}

fn root() -> PathBuf {
    crate::paths::cache_dir().join("open")
}

/// 本次运行使用的目录。
fn session_dir() -> PathBuf {
    static NAME: OnceLock<String> = OnceLock::new();
    root().join(NAME.get_or_init(|| {
        let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default();
        format!("s-{}-{}", std::process::id(), now.as_millis())
    }))
}

/// 给一次打开分配的新目录。
pub fn new_dir() -> PathBuf {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    session_dir().join(SEQ.fetch_add(1, Ordering::Relaxed).to_string())
}

/// 把单个条目解压到 `dir`，返回文件路径；失败时不留下目录。
pub fn extract(
    ctx: &Ctx,
    archive: &Path,
    entry: &str,
    password: Option<String>,
    encoding: &str,
    dir: &Path,
) -> origami_core::Result<PathBuf> {
    let missing = || origami_core::Error::Other(anyhow::anyhow!("{entry}"));
    let opts = jobs::extract_opts_with(password, encoding, vec![entry.to_string()], false);
    let result = origami_core::extract::extract(ctx, archive, dir, &opts).and_then(|_| {
        let out = dir.join(origami_core::sanitize_rel_path(entry).ok_or_else(missing)?);
        if out.exists() { Ok(out) } else { Err(missing()) }
    });
    if result.is_err() {
        remove_item(dir);
    }
    result
}

/// 副本旁边的记录：下次启动时据此判断它有没有改过。
fn note_path(dir: &Path) -> PathBuf {
    dir.with_extension("json")
}

fn write_note(dir: &Path, stamp: Option<Stamp>) {
    if let Ok(s) = serde_json::to_string(&stamp) {
        let _ = std::fs::write(note_path(dir), s);
    }
}

fn remove_item(dir: &Path) {
    let _ = std::fs::remove_dir_all(dir);
    if !dir.exists() {
        let _ = std::fs::remove_file(note_path(dir));
    }
}

/// 清理以前运行留下的副本和拖出暂存。放到后台线程执行，只在成为主实例后调用。
pub fn clean_leftovers() {
    let session = session_dir();
    let spawned = std::thread::Builder::new().name("clean-cache".into()).spawn(move || {
        clean_root(&root(), &session);
        let _ = std::fs::remove_dir_all(crate::paths::cache_dir().join("drag"));
    });
    if let Err(e) = spawned {
        eprintln!("清理缓存失败：{e}");
    }
}

fn dirs_in(dir: &Path) -> Vec<PathBuf> {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    entries.filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.path()).collect()
}

fn clean_root(root: &Path, current: &Path) {
    for dir in dirs_in(root) {
        if dir == current {
            continue;
        }
        // 0.3.0 及更早版本直接用 `open/<哈希>/` 存放，没有会话这一层。
        let is_session = dir.file_name().is_some_and(|n| n.to_string_lossy().starts_with("s-"));
        let items = if is_session { dirs_in(&dir) } else { vec![dir.clone()] };
        for item in items.iter().filter(|i| !keep(i)) {
            remove_item(item);
        }
        if is_session {
            let _ = std::fs::remove_dir(&dir);
        }
    }
}

/// 改过而没写回、且还不太旧的副本要保留。
fn keep(item: &Path) -> bool {
    let note: Option<Option<Stamp>> =
        std::fs::read_to_string(note_path(item)).ok().and_then(|s| serde_json::from_str(&s).ok());
    let mut stack = vec![item.to_path_buf()];
    while let Some(dir) = stack.pop() {
        stack.extend(dirs_in(&dir));
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let Ok(m) = e.metadata() else { continue };
            if !m.is_file() {
                continue;
            }
            let Ok(mtime) = m.modified() else { continue };
            let modified = match note {
                Some(saved) => Stamp::of(&e.path()) != saved,
                // 没有记录：解压时把修改时间设成了归档里的旧时间，比创建时间还晚就是后来改的。
                None => m.created().is_ok_and(|c| mtime > c + Duration::from_secs(5)),
            };
            if modified && mtime.elapsed().unwrap_or_default() < KEEP_MODIFIED {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(p: &Path, s: &str) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, s).unwrap();
    }

    #[test]
    fn leftovers_keep_only_recent_edits() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let old = SystemTime::now() - Duration::from_secs(3600);
        for (dir, edited) in [("s-1-1/0", false), ("s-1-1/1", true), ("s-2-2/0", false)] {
            let dir = root.join(dir);
            write(&dir.join("sub/a.txt"), "x");
            write_note(&dir, Stamp::of(&dir.join("sub/a.txt")));
            if edited {
                write(&dir.join("sub/a.txt"), "changed");
            }
        }
        // 旧版本留下的目录没有记录。
        write(&root.join("0123456789abcdef/b.txt"), "x");
        std::fs::File::options().write(true).open(root.join("0123456789abcdef/b.txt")).unwrap().set_modified(old).unwrap();
        let current = root.join("s-3-3");
        write(&current.join("0/c.txt"), "x");

        clean_root(root, &current);
        assert!(!root.join("s-1-1/0").exists() && !root.join("s-1-1/0.json").exists());
        assert_eq!(std::fs::read_to_string(root.join("s-1-1/1/sub/a.txt")).unwrap(), "changed");
        assert!(!root.join("s-2-2").exists());
        assert!(!root.join("0123456789abcdef").exists());
        assert!(current.join("0/c.txt").exists());

        // 改过的也不会永远留着。
        let f = std::fs::File::options().write(true).open(root.join("s-1-1/1/sub/a.txt")).unwrap();
        f.set_modified(SystemTime::now() - KEEP_MODIFIED - Duration::from_secs(60)).unwrap();
        drop(f);
        clean_root(root, &current);
        assert!(!root.join("s-1-1").exists());
    }

    #[test]
    fn edited_copy_is_written_back_once() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("d");
        write(&src.join("a.txt"), "before");
        write(&src.join("b.txt"), "other");
        let zip = tmp.path().join("t.zip");
        jobs::run_create_with(&Ctx::silent(), &zip, &[src], &jobs::create_opts("zip")).unwrap();
        let dir = tmp.path().join("open/0");
        let file = extract(&Ctx::silent(), &zip, "d/a.txt", None, "auto", &dir).unwrap();

        let mut opened = OpenedFiles::default();
        opened.add(&zip, "ZIP", false, "d/a.txt", "auto", None, dir, file.clone());
        assert!(opened.unsaved().is_empty() && opened.take_newly_modified().is_none());
        assert_eq!(opened.reusable(&zip, "d/a.txt"), Some(file.clone()));

        write(&file, "edited by user");
        let f = opened.take_newly_modified().unwrap();
        assert!(f.writable);
        // 同一次修改只问一遍，但仍算没保存；再次打开沿用改过的副本。
        assert!(opened.take_newly_modified().is_none());
        assert_eq!(opened.unsaved().len(), 1);
        assert_eq!(opened.reusable(&zip, "d/a.txt"), Some(file));

        let wb = WriteBack::from(&f);
        wb.run(&Ctx::silent()).unwrap();
        opened.mark_saved(&wb);
        assert!(opened.unsaved().is_empty());
        let out = extract(&Ctx::silent(), &zip, "d/a.txt", None, "auto", &tmp.path().join("open/1")).unwrap();
        assert_eq!(std::fs::read_to_string(out).unwrap(), "edited by user");
        let info = origami_core::list::list(&zip, &jobs::list_opts(None)).unwrap();
        assert_eq!(info.entries.iter().filter(|e| e.path.ends_with("a.txt")).count(), 1);
    }
}
