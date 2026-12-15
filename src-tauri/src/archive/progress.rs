//! 归档任务的进度上报与取消。
//!
//! 引擎只依赖这里的 `ProgressSink` 和一个取消标志，不知道 Tauri 的存在：
//! Tauri 侧在 `lib.rs` 里把 `Progress` 转成 `job-progress` 事件；测试或其他
//! 宿主（命令行、别的 GUI 框架）可以接自己的实现，或直接用 `NoopSink`。

use serde::Serialize;
use std::io::Read;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// 一次进度快照。序列化字段与前端 `job-progress` 事件的载荷一致，改动时同步 `src/api.ts`。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub job_id: String,
    pub current: u64,
    pub total: u64,
    pub file: String,
    pub done: bool,
}

/// 进度的接收方。会在工作线程（含 ZIP 并行压缩的多个线程）里调用，
/// 实现应当很快返回，不要阻塞；`Tracker` 已经做了约 80ms 的限频。
pub trait ProgressSink: Send + Sync {
    fn emit(&self, p: &Progress);
}

/// 丢弃所有进度。
pub struct NoopSink;

impl ProgressSink for NoopSink {
    fn emit(&self, _: &Progress) {}
}

/// 闭包也可直接作为接收方，便于测试收集事件。
impl<F: Fn(&Progress) + Send + Sync> ProgressSink for F {
    fn emit(&self, p: &Progress) {
        self(p)
    }
}

/// 一次归档任务的上下文：进度去向 + 取消标志。
pub struct Ctx {
    pub sink: Arc<dyn ProgressSink>,
    pub cancel: Arc<AtomicBool>,
}

impl Ctx {
    pub fn new(sink: Arc<dyn ProgressSink>, cancel: Arc<AtomicBool>) -> Self {
        Self { sink, cancel }
    }

    /// 不上报进度，只响应取消。
    pub fn silent(cancel: Arc<AtomicBool>) -> Self {
        Self::new(Arc::new(NoopSink), cancel)
    }

    pub(crate) fn emit(&self, p: &Progress) {
        self.sink.emit(p);
    }

    /// 任务结束：发一条 done 事件（current = total = 1）。
    pub(crate) fn emit_done(&self, job_id: &str) {
        self.emit(&Progress {
            job_id: job_id.to_string(),
            current: 1,
            total: 1,
            file: String::new(),
            done: true,
        });
    }
}

/// 字节级进度跟踪器，线程安全，发射限频 ~80ms。current/total 单位为字节。
pub struct Tracker {
    sink: Arc<dyn ProgressSink>,
    cancel: Arc<AtomicBool>,
    job_id: String,
    total: AtomicU64,
    current: AtomicU64,
    file: Mutex<String>,
    last: Mutex<Instant>,
}

impl Tracker {
    pub fn new(ctx: &Ctx, job_id: &str, total: u64) -> Arc<Self> {
        Arc::new(Self {
            sink: ctx.sink.clone(),
            cancel: ctx.cancel.clone(),
            job_id: job_id.to_string(),
            total: AtomicU64::new(total),
            current: AtomicU64::new(0),
            file: Mutex::new(String::new()),
            last: Mutex::new(Instant::now() - Duration::from_secs(1)),
        })
    }

    pub fn check(&self) -> anyhow::Result<()> {
        if self.cancel.load(Ordering::Relaxed) {
            anyhow::bail!("CANCELLED");
        }
        Ok(())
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

    fn emit_throttled(&self) {
        {
            let mut last = self.last.lock().unwrap();
            if last.elapsed() < Duration::from_millis(80) {
                return;
            }
            *last = Instant::now();
        }
        self.sink.emit(&Progress {
            job_id: self.job_id.clone(),
            current: self.current.load(Ordering::Relaxed),
            total: self.total.load(Ordering::Relaxed),
            file: self.file.lock().unwrap().clone(),
            done: false,
        });
    }

    pub fn done(&self) {
        let t = self.total.load(Ordering::Relaxed);
        self.sink.emit(&Progress {
            job_id: self.job_id.clone(),
            current: t,
            total: t,
            file: String::new(),
            done: true,
        });
    }
}

/// 包装 Read，把读取的字节数计入 Tracker（取消时返回 io 错误，消息为 CANCELLED）。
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
            .map_err(|_| std::io::Error::other("CANCELLED"))?;
        Ok(n)
    }
}
