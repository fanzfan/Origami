//! 进度汇报与取消：引擎与 UI 框架之间唯一的接口。
//!
//! 引擎只调用 [`ProgressSink::report`]，由调用方决定怎么把进度送到界面
//! （Tauri 版发 `job-progress` 事件，测试里丢弃或记录）。取消用 [`CancelToken`]，
//! 引擎在读写循环中检查它，命中后返回 [`crate::Error::Cancelled`]。

use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// 一次进度汇报。字段与序列化形状与拆分前的 `job-progress` 事件负载一致。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub job_id: String,
    /// 已处理量；按字节计（`create`/`extract` 的流式阶段），少数场景按条目计。
    pub current: u64,
    pub total: u64,
    /// 当前处理的条目名，可能为空。
    pub file: String,
    /// 任务结束时最后一次汇报为 `true`。
    pub done: bool,
}

/// 进度接收方。会在工作线程（含并行压缩的多个线程）上调用，实现须线程安全且
/// 足够轻量；引擎已按约 80ms 节流，`done` 汇报不节流。
pub trait ProgressSink: Send + Sync {
    fn report(&self, progress: &Progress);
}

/// 丢弃所有进度。
#[derive(Debug, Default, Clone, Copy)]
pub struct NoProgress;

impl ProgressSink for NoProgress {
    fn report(&self, _: &Progress) {}
}

impl<F: Fn(&Progress) + Send + Sync> ProgressSink for F {
    fn report(&self, progress: &Progress) {
        self(progress)
    }
}

/// 取消令牌。克隆后共享同一个标志。
#[derive(Debug, Default, Clone)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// 长任务的执行上下文：进度接收方 + 取消令牌。
#[derive(Clone)]
pub struct Ctx {
    pub progress: Arc<dyn ProgressSink>,
    pub cancel: CancelToken,
}

impl Ctx {
    pub fn new(progress: Arc<dyn ProgressSink>, cancel: CancelToken) -> Self {
        Self { progress, cancel }
    }

    /// 不汇报进度、也不会被取消的上下文。
    pub fn silent() -> Self {
        Self::new(Arc::new(NoProgress), CancelToken::new())
    }

    pub(crate) fn report(&self, p: &Progress) {
        self.progress.report(p);
    }
}
