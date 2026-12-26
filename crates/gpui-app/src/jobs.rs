//! 后台任务：在独立线程上跑引擎的长操作，界面定时读取进度快照。
//!
//! 引擎只通过 `ProgressSink` + `CancelToken` 与外界交互（见 `origami_core::progress`），
//! 这里的 sink 把最新一次汇报写进共享快照，界面每 ~80ms 读一次并重绘，
//! 不需要跨线程回调 GPUI。
//!
//! 另外集中放引擎调用的默认参数（与 Tauri 版 `lib.rs` 的命令保持一致）：回退密码
//! 统一用 [`lazy_passwords`] 惰性读取系统凭据库，只有显式密码失败时才会读。

use origami_core::extract::{Conflict, ConflictAction, ConflictReply, OnConflict};
use origami_core::{CancelToken, Ctx, LazyPasswords, Progress};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

/// 引擎错误在界面侧的分类。`origami_core::Error` 不可克隆，这里转成可克隆的形状。
#[derive(Clone, Debug)]
pub enum JobError {
    PasswordRequired,
    Cancelled,
    MissingVolumes(Vec<String>),
    /// 其他错误：引擎的错误标记（`SPLIT_ARCHIVE_READONLY` 等）或完整的错误链文本。
    Other(String),
}

impl JobError {
    /// 同 Tauri 版 `engine_err` / `err_str`：类型化变体保留标记，其余取整条错误链，
    /// 链上任何一处出现 `PASSWORD_REQUIRED` / `CANCELLED` 也按对应变体处理。
    pub fn from_engine(e: origami_core::Error) -> Self {
        use origami_core::Error as E;
        match e {
            E::PasswordRequired => JobError::PasswordRequired,
            E::Cancelled => JobError::Cancelled,
            E::MissingVolumes(v) => JobError::MissingVolumes(v),
            E::Other(e) => {
                let s = format!("{e:#}");
                if s.contains("PASSWORD_REQUIRED") {
                    JobError::PasswordRequired
                } else if s.contains("CANCELLED") {
                    JobError::Cancelled
                } else {
                    JobError::Other(s)
                }
            }
            typed => JobError::Other(typed.to_string()),
        }
    }

    /// 与 Tauri 版前端拿到的字符串相同的错误标记（`PASSWORD_REQUIRED`、`MISSING_VOLUMES: …`）。
    pub fn token(&self) -> String {
        match self {
            JobError::PasswordRequired => "PASSWORD_REQUIRED".into(),
            JobError::Cancelled => "CANCELLED".into(),
            JobError::MissingVolumes(v) => format!("MISSING_VOLUMES: {}", v.join(", ")),
            JobError::Other(s) => s.clone(),
        }
    }

    /// 给用户看的说明（经 `i18n::explain_error` 把错误标记翻成人话）。
    #[allow(dead_code)] // 公共辅助，供 ask / dialogs 等模块使用
    pub fn message(&self) -> String {
        match self {
            JobError::PasswordRequired => crate::i18n::tr("passwords.prompt.title"),
            JobError::Cancelled => crate::i18n::tr("common.cancelled"),
            other => crate::i18n::explain_error(&other.token()),
        }
    }
}

#[derive(Default, Clone)]
pub struct Snapshot {
    pub current: u64,
    pub total: u64,
    pub file: String,
    /// 引擎是否已经汇报过进度；还没有时界面显示“准备中”。
    pub reported: bool,
    /// 任务结束后为 Some。
    pub result: Option<Result<String, JobError>>,
}

impl Snapshot {
    /// 0..=100 的百分比；总量未知时为 0。
    #[allow(dead_code)] // 公共辅助，供 ask / dialogs 等模块使用
    pub fn percent(&self) -> f32 {
        self.fraction().map_or(0.0, |f| f * 100.0)
    }

    /// 0..=1 的完成比例；还没有可用的总量时为 None（界面显示不定进度）。
    pub fn fraction(&self) -> Option<f32> {
        if !self.reported || self.total == 0 {
            None
        } else {
            Some((self.current as f64 / self.total as f64).clamp(0.0, 1.0) as f32)
        }
    }

    /// “已处理 / 总量”文字，同 Tauri 版 `TaskProgress`。
    pub fn size_text(&self) -> String {
        if self.total > 0 {
            format!("{} / {}", human_size(self.current), human_size(self.total))
        } else {
            human_size(self.current)
        }
    }
}

/// 正在运行的任务。克隆共享同一份状态。
#[derive(Clone)]
pub struct Job {
    #[allow(dead_code)] // 供 ask 窗口等按任务类型显示
    pub kind: JobKind,
    /// 界面上展示的对象（归档名或目标名）。
    #[allow(dead_code)]
    pub subject: String,
    state: Arc<Mutex<Snapshot>>,
    cancel: CancelToken,
    question: Arc<Question>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum JobKind {
    Extract,
    Compress,
    Test,
}

impl Job {
    pub fn snapshot(&self) -> Snapshot {
        self.state.lock().map(|s| s.clone()).unwrap_or_default()
    }
    pub fn cancel(&self) {
        self.cancel.cancel();
    }
    pub fn is_cancelling(&self) -> bool {
        self.cancel.is_cancelled()
    }

    /// 任务正在等用户决定的重名文件；每次询问只取到一次，取到后必须调用 [`Job::answer`]。
    pub fn take_question(&self) -> Option<Conflict> {
        self.question.state.lock().ok()?.asked.take()
    }

    /// 回答询问；None 表示取消整个任务。
    pub fn answer(&self, reply: Option<ConflictReply>) {
        if let Ok(mut s) = self.question.state.lock() {
            s.reply = Some(reply);
            self.question.ready.notify_all();
        }
    }
}

/// 任务线程与界面之间的一问一答。
#[derive(Default)]
struct Question {
    state: Mutex<QuestionState>,
    ready: Condvar,
}

#[derive(Default)]
struct QuestionState {
    asked: Option<Conflict>,
    reply: Option<Option<ConflictReply>>,
}

impl Question {
    /// 在任务线程上阻塞，直到用户回答或任务被取消。
    fn ask(&self, conflict: &Conflict, cancel: &CancelToken) -> Option<ConflictReply> {
        let mut s = self.state.lock().ok()?;
        *s = QuestionState { asked: Some(conflict.clone()), reply: None };
        loop {
            if let Some(reply) = s.reply.take() {
                return reply;
            }
            if cancel.is_cancelled() {
                s.asked = None;
                return None;
            }
            s = self.ready.wait_timeout(s, Duration::from_millis(100)).ok()?.0;
        }
    }
}

static RUNNING: AtomicUsize = AtomicUsize::new(0);

/// 是否还有任务线程没结束。退出进程前要等它们清理完临时文件（见 `main.rs` 的 `quit_if_idle`）。
pub fn any_running() -> bool {
    RUNNING.load(Ordering::SeqCst) > 0
}

/// 在新线程上运行 `work`，立即返回句柄。
pub fn spawn(
    kind: JobKind,
    subject: String,
    work: impl FnOnce(&Ctx) -> origami_core::Result<String> + Send + 'static,
) -> Job {
    spawn_asking(kind, subject, move |ctx, _| work(ctx))
}

/// 同 [`spawn`]，另给 `work` 一个“遇到重名就问用户”的策略；界面要轮询
/// [`Job::take_question`] 并回答。
pub fn spawn_asking(
    kind: JobKind,
    subject: String,
    work: impl FnOnce(&Ctx, OnConflict) -> origami_core::Result<String> + Send + 'static,
) -> Job {
    /// 线程结束（包括 panic）时把计数减回去。
    struct Running;
    impl Drop for Running {
        fn drop(&mut self) {
            RUNNING.fetch_sub(1, Ordering::SeqCst);
        }
    }
    let question = Arc::new(Question::default());
    let cancel = CancelToken::new();
    let state = Arc::new(Mutex::new(Snapshot::default()));
    let sink_state = state.clone();
    let sink = move |p: &Progress| {
        if let Ok(mut s) = sink_state.lock() {
            s.reported = true;
            s.current = p.current;
            s.total = p.total;
            if !p.file.is_empty() {
                s.file = p.file.clone();
            }
        }
    };
    let ctx = Ctx::new(Arc::new(sink), cancel.clone());
    let done_state = state.clone();
    let policy = {
        let (question, cancel) = (question.clone(), cancel.clone());
        OnConflict::Ask(Arc::new(move |c| question.ask(c, &cancel)))
    };
    RUNNING.fetch_add(1, Ordering::SeqCst);
    let running = Running;
    std::thread::Builder::new()
        .name("origami-job".into())
        .spawn(move || {
            let _running = running;
            let r = work(&ctx, policy).map_err(JobError::from_engine);
            if let Ok(mut s) = done_state.lock() {
                s.result = Some(r);
            }
        })
        .expect("无法创建任务线程");
    Job { kind, subject, state, cancel, question }
}

// ---------------- 引擎调用的默认参数（与 Tauri 版保持一致） ----------------

/// 回退密码：首次需要时才读系统凭据库（同 Tauri 版 `LazyPasswords::new(candidates)`）。
pub fn lazy_passwords() -> LazyPasswords {
    crate::platform::passwords::lazy()
}

/// 解压参数；文件名编码为 auto。需要指定编码时用 [`extract_opts_with`]。
pub fn extract_opts(password: Option<String>, entries: Vec<String>, smart: bool) -> origami_core::extract::ExtractOptions {
    extract_opts_with(password, "auto", entries, smart)
}

/// 默认覆盖同名文件，只适合解到自己的临时目录；解到用户的文件夹时要另设 `on_conflict`。
pub fn extract_opts_with(
    password: Option<String>,
    encoding: &str,
    entries: Vec<String>,
    smart: bool,
) -> origami_core::extract::ExtractOptions {
    origami_core::extract::ExtractOptions {
        job_id: "gpui".into(),
        password,
        fallback_passwords: lazy_passwords(),
        encoding: encoding.into(),
        entries,
        smart,
        on_conflict: OnConflict::Always(ConflictAction::Overwrite),
    }
}

/// 列表参数；文件名编码为 auto。需要指定编码时用 [`list_opts_with`]。
#[allow(dead_code)] // 公共辅助，供 ask / dialogs 等模块使用
pub fn list_opts(password: Option<String>) -> origami_core::list::ListOptions {
    list_opts_with(password, "auto")
}

pub fn list_opts_with(password: Option<String>, encoding: &str) -> origami_core::list::ListOptions {
    origami_core::list::ListOptions { password, encoding: encoding.into(), fallback_passwords: lazy_passwords() }
}

/// 编辑归档：先用 `password`，不行再依次试已保存的密码（引擎的编辑函数不自带回退）。
pub fn edit_with_passwords(
    password: Option<String>,
    mut edit: impl FnMut(Option<String>) -> origami_core::Result<()>,
) -> origami_core::Result<String> {
    let mut result = edit(password);
    if matches!(result, Err(origami_core::Error::PasswordRequired)) {
        for p in crate::platform::passwords::candidates() {
            result = edit(Some(p));
            if !matches!(result, Err(origami_core::Error::PasswordRequired)) {
                break;
            }
        }
    }
    result.map(|_| String::new())
}

pub fn edit_opts(password: Option<String>, encoding: &str) -> origami_core::edit::EditOptions {
    origami_core::edit::EditOptions { job_id: "gpui".into(), password, encoding: encoding.into() }
}

/// 快捷压缩的参数：等级与剔除垃圾文件取自设置（同 Tauri 版 `quickCreate`）。
#[allow(dead_code)] // 公共辅助，供 ask / dialogs 等模块使用
pub fn create_opts(format: &str) -> origami_core::create::CreateOptions {
    create_opts_with(format, 6, true)
}

pub fn create_opts_with(format: &str, level: u32, exclude_junk: bool) -> origami_core::create::CreateOptions {
    origami_core::create::CreateOptions {
        job_id: "gpui".into(),
        format: format.into(),
        level,
        threads: 0,
        method: String::new(),
        password: None,
        volume_size: 0,
        exclude_junk,
    }
}

/// 快捷解压的目标目录，规则同 Tauri 版 `quick_extract_dest`：
/// "folder" 为同目录下的同名子文件夹，其他（smart / here）为归档所在目录。
pub fn quick_extract_dest(path: &Path, mode: &str) -> PathBuf {
    let parent = path.parent().map(Path::to_path_buf).unwrap_or_else(|| path.to_path_buf());
    if mode == "folder" {
        parent.join(origami_core::extract::archive_stem(path))
    } else {
        parent
    }
}

/// 解压对话框的默认目标：归档所在目录（同 Tauri 版 `default_extract_dir`）。
#[allow(dead_code)] // 公共辅助，供 ask / dialogs 等模块使用
pub fn default_extract_dir(path: &Path) -> PathBuf {
    path.parent().map(Path::to_path_buf).unwrap_or_else(|| path.to_path_buf())
}

/// 新归档的默认路径，规则同 Tauri 版 `default_create_dest`：单个源取其名，
/// 多个源取所在目录名；重名时追加 " (1)"、" (2)"…。
pub fn default_create_dest(sources: &[PathBuf], ext: &str) -> Option<PathBuf> {
    let first = sources.first()?;
    let dir = first.parent().unwrap_or(first).to_path_buf();
    let fallback = || if crate::i18n::lang() == crate::i18n::Lang::Zh { "归档".to_string() } else { "Archive".to_string() };
    let name = if sources.len() == 1 {
        let stem = if first.is_dir() { first.file_name() } else { first.file_stem() };
        stem.map(|s| s.to_string_lossy().to_string()).unwrap_or_else(fallback)
    } else {
        dir.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(fallback)
    };
    let mut dest = dir.join(format!("{name}.{ext}"));
    let mut i = 1;
    while dest.exists() {
        dest = dir.join(format!("{name} ({i}).{ext}"));
        i += 1;
    }
    Some(dest)
}

/// 创建归档（默认参数）。
#[allow(dead_code)] // 公共辅助，供 ask / dialogs 等模块使用
pub fn run_create(ctx: &Ctx, dest: &Path, sources: &[PathBuf], format: &str) -> origami_core::Result<String> {
    run_create_with(ctx, dest, sources, &create_opts(format))
}

/// 按给定参数创建归档。引擎写完整才替换目标，失败时已有的同名文件不受影响。
pub fn run_create_with(
    ctx: &Ctx,
    dest: &Path,
    sources: &[PathBuf],
    opts: &origami_core::create::CreateOptions,
) -> origami_core::Result<String> {
    let srcs: Vec<String> = sources.iter().map(|p| p.to_string_lossy().to_string()).collect();
    origami_core::create::create(ctx, dest, &srcs, opts)
}

/// 归档格式对应的扩展名（命令行 `--compress=<fmt>` 用）。
pub fn ext_for_format(format: &str) -> Option<&'static str> {
    Some(match format {
        "zip" => "zip",
        "7z" => "7z",
        "tar" => "tar",
        "tar.gz" | "tgz" => "tar.gz",
        "tar.bz2" => "tar.bz2",
        "tar.xz" => "tar.xz",
        "tar.zst" => "tar.zst",
        _ => return None,
    })
}

/// 同 Tauri 版 `fmtSize`：1024 进制，≥100 或字节时取整，否则保留一位小数。
pub fn human_size(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    if n == 0 {
        return "0 B".into();
    }
    let mut v = n as f64;
    let mut u = 0;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if u == 0 || v >= 100.0 {
        format!("{} {}", v.round() as u64, UNITS[u])
    } else {
        format!("{v:.1} {}", UNITS[u])
    }
}

// ---------------- 文件名判断（同 Tauri 版 api.ts） ----------------

/// 按扩展名能认出的归档（零 IO）。
pub const ARCHIVE_EXTS: [&str; 14] =
    ["zip", "7z", "rar", "tar", "gz", "tgz", "bz2", "tbz2", "xz", "txz", "zst", "tzst", "jar", "apk"];

/// 是否是分卷的某一卷：`.001`、`.part1.rar`、`.r00`、`.z01`（卷号按 3 位 / 2 位识别）。
pub fn is_volume_part(path: &Path) -> bool {
    let name = path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    let Some((stem, ext)) = name.rsplit_once('.') else { return false };
    let digits = |s: &str, n: usize| s.len() == n && s.bytes().all(|b| b.is_ascii_digit());
    if digits(ext, 3) {
        return true;
    }
    if let Some(rest) = ext.strip_prefix('r').or_else(|| ext.strip_prefix('z')) {
        if digits(rest, 2) {
            return true;
        }
    }
    if ext == "rar" {
        if let Some((_, part)) = stem.rsplit_once('.') {
            if let Some(n) = part.strip_prefix("part") {
                return !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit());
            }
        }
    }
    false
}

/// 按名字判断是不是归档（同 Tauri 版 `isArchive`）。
pub fn is_archive_name(path: &Path) -> bool {
    let name = path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    ARCHIVE_EXTS.iter().any(|e| name.ends_with(&format!(".{e}"))) || is_volume_part(path)
}

/// 支持增删条目的格式（同 Tauri 版 `EDITABLE_FORMATS`）。
pub fn is_editable_format(format: &str) -> bool {
    matches!(format, "ZIP" | "7Z" | "TAR" | "TAR.GZ" | "TAR.BZ2" | "TAR.XZ" | "TAR.ZST")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wait<T>(mut f: impl FnMut() -> Option<T>) -> T {
        for _ in 0..500 {
            if let Some(v) = f() {
                return v;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("等待超时");
    }

    /// 解压遇到重名时停下等回答；取消任务也能让它从等待中退出，且不动已有文件。
    #[test]
    fn conflict_question_round_trip() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("a.txt");
        std::fs::write(&src, "new").unwrap();
        let zip = tmp.path().join("t.zip");
        run_create_with(&Ctx::silent(), &zip, &[src], &create_opts("zip")).unwrap();
        let out = tmp.path().join("out");
        std::fs::create_dir(&out).unwrap();
        std::fs::write(out.join("a.txt"), "old").unwrap();
        let start = || {
            let (zip, out) = (zip.clone(), out.clone());
            spawn_asking(JobKind::Extract, String::new(), move |ctx, ask| {
                let mut opts = extract_opts(None, Vec::new(), false);
                opts.on_conflict = ask;
                origami_core::extract::extract(ctx, &zip, &out, &opts)
            })
        };

        let job = start();
        assert_eq!(wait(|| job.take_question()).path, out.join("a.txt"));
        assert!(job.take_question().is_none(), "同一次询问只取到一次");
        assert!(any_running() && job.snapshot().result.is_none());
        job.cancel();
        assert!(matches!(wait(|| job.snapshot().result), Err(JobError::Cancelled)));
        assert_eq!(std::fs::read_to_string(out.join("a.txt")).unwrap(), "old");

        let job = start();
        wait(|| job.take_question());
        job.answer(Some(ConflictReply { action: ConflictAction::Overwrite, apply_to_all: false }));
        assert!(wait(|| job.snapshot().result).is_ok());
        assert_eq!(std::fs::read_to_string(out.join("a.txt")).unwrap(), "new");
    }

    #[test]
    fn archive_names() {
        assert!(is_archive_name(Path::new("a/b.ZIP")));
        assert!(is_archive_name(Path::new("x.tar.gz")));
        assert!(is_archive_name(Path::new("x.7z.001")));
        assert!(is_archive_name(Path::new("x.part2.rar")));
        assert!(is_archive_name(Path::new("x.r00")));
        assert!(is_archive_name(Path::new("x.z01")));
        assert!(!is_archive_name(Path::new("report.2024")));
        assert!(!is_archive_name(Path::new("notes.txt")));
    }

    #[test]
    fn sizes() {
        assert_eq!(human_size(0), "0 B");
        assert_eq!(human_size(512), "512 B");
        assert_eq!(human_size(1536), "1.5 KB");
        assert_eq!(human_size(200 * 1024), "200 KB");
    }
}
