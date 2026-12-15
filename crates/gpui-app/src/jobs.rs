//! 后台任务：在独立线程上跑引擎的长操作，界面定时读取进度快照。
//!
//! 引擎只通过 `ProgressSink` + `CancelToken` 与外界交互（见 `origami_core::progress`），
//! 这里的 sink 把最新一次汇报写进共享快照，界面每 ~80ms 读一次并重绘，
//! 不需要跨线程回调 GPUI。

use origami_core::{CancelToken, Ctx, Progress};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// 引擎错误在界面侧的分类。`origami_core::Error` 不可克隆，这里转成可克隆的形状。
#[derive(Clone, Debug)]
pub enum JobError {
    PasswordRequired,
    Cancelled,
    MissingVolumes(Vec<String>),
    Other(String),
}

impl JobError {
    pub fn from_engine(e: origami_core::Error) -> Self {
        use origami_core::Error as E;
        match e {
            E::PasswordRequired => JobError::PasswordRequired,
            E::Cancelled => JobError::Cancelled,
            E::MissingVolumes(v) => JobError::MissingVolumes(v),
            E::SpannedZipUnsupported => JobError::Other(crate::i18n::t("err.spanned_zip").into()),
            E::SplitArchiveReadonly => JobError::Other(crate::i18n::t("err.split_readonly").into()),
            E::Other(e) => JobError::Other(format!("{e:#}")),
        }
    }

    pub fn message(&self) -> String {
        use crate::i18n::t;
        match self {
            JobError::PasswordRequired => t("err.password").into(),
            JobError::Cancelled => t("status.cancelled").into(),
            JobError::MissingVolumes(v) => format!("{}{}", t("err.missing_volumes"), v.join(", ")),
            JobError::Other(s) => s.clone(),
        }
    }
}

#[derive(Default, Clone)]
pub struct Snapshot {
    pub current: u64,
    pub total: u64,
    pub file: String,
    /// 任务结束后为 Some。
    pub result: Option<Result<String, JobError>>,
}

impl Snapshot {
    /// 0..=100 的百分比；总量未知时为 0。
    pub fn percent(&self) -> f32 {
        if self.total == 0 {
            0.0
        } else {
            (self.current as f64 / self.total as f64 * 100.0) as f32
        }
    }
}

/// 正在运行的任务。克隆共享同一份状态。
#[derive(Clone)]
pub struct Job {
    pub kind: JobKind,
    /// 界面上展示的对象（归档名或目标名）。
    pub subject: String,
    state: Arc<Mutex<Snapshot>>,
    cancel: CancelToken,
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
}

/// 在新线程上运行 `work`，立即返回句柄。
pub fn spawn(
    kind: JobKind,
    subject: String,
    work: impl FnOnce(&Ctx) -> origami_core::Result<String> + Send + 'static,
) -> Job {
    let state = Arc::new(Mutex::new(Snapshot::default()));
    let cancel = CancelToken::new();
    let sink_state = state.clone();
    let sink = move |p: &Progress| {
        if let Ok(mut s) = sink_state.lock() {
            s.current = p.current;
            s.total = p.total;
            if !p.file.is_empty() {
                s.file = p.file.clone();
            }
        }
    };
    let ctx = Ctx::new(Arc::new(sink), cancel.clone());
    let done_state = state.clone();
    std::thread::Builder::new()
        .name("origami-job".into())
        .spawn(move || {
            let r = work(&ctx).map_err(JobError::from_engine);
            if let Ok(mut s) = done_state.lock() {
                s.result = Some(r);
            }
        })
        .expect("无法创建任务线程");
    Job { kind, subject, state, cancel }
}

// ---------------- 引擎调用的默认参数（与 Tauri 版保持一致） ----------------

pub fn extract_opts(password: Option<String>, entries: Vec<String>, smart: bool) -> origami_core::extract::ExtractOptions {
    origami_core::extract::ExtractOptions {
        job_id: "gpui".into(),
        password,
        // 初版还没接系统凭据库，没有回退密码。
        fallback_passwords: origami_core::LazyPasswords::none(),
        encoding: "auto".into(),
        entries,
        smart,
    }
}

pub fn list_opts(password: Option<String>) -> origami_core::list::ListOptions {
    origami_core::list::ListOptions {
        password,
        encoding: "auto".into(),
        fallback_passwords: origami_core::LazyPasswords::none(),
    }
}

pub fn create_opts(format: &str) -> origami_core::create::CreateOptions {
    origami_core::create::CreateOptions {
        job_id: "gpui".into(),
        format: format.into(),
        // 与 Tauri 版默认设置一致：等级 6，剔除系统垃圾文件。
        level: 6,
        threads: 0,
        method: String::new(),
        password: None,
        volume_size: 0,
        exclude_junk: true,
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

/// 创建归档；失败时删除写了一半的目标文件（同 Tauri 版）。
pub fn run_create(ctx: &Ctx, dest: &Path, sources: &[PathBuf], format: &str) -> origami_core::Result<String> {
    let srcs: Vec<String> = sources.iter().map(|p| p.to_string_lossy().to_string()).collect();
    let r = origami_core::create::create(ctx, dest, &srcs, &create_opts(format));
    if r.is_err() {
        let _ = std::fs::remove_file(dest);
    }
    r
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

pub fn human_size(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = n as f64;
    let mut u = 0;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if u == 0 {
        format!("{n} B")
    } else {
        format!("{v:.1} {}", UNITS[u])
    }
}
