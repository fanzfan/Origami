//! 把归档里的条目拖出到应用外（对应 Tauri 版 `stage_entries_for_drag` + `useDragOut.ts`）。
//!
//! 系统只接受真实存在的文件，所以拖动一开始就在后台把选中条目解压到缓存目录，指针离开
//! 窗口时把解压好的路径交给系统。那一刻还没解压完就只能放弃这次拖放，等完成后提示再拖
//! 一次（暂存区按归档指纹缓存，第二次立即可用）。只在窗口内拖了一下就松手的，取消解压。
//!
//! 目前只在 macOS 上启用：GPUI 0.3 的 Windows 后端没有实现文件拖出。

use super::ArchiveBrowser;
use crate::i18n::{explain_error, tr, tr_count, tr_with};
use crate::jobs::{self, Job, JobError, JobKind};
use crate::model::{AppAction, LoadedArchive, ToastKind};
use gpui_kit::*;
use origami_core::Ctx;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// 是否给列表行挂上拖出手势。
pub const ENABLED: bool = cfg!(target_os = "macos");
/// 指针离开窗口时，最多再等这么久（期间界面不响应，不能太长）。
const WAIT_ON_LEAVE: Duration = Duration::from_millis(400);

/// 拖动的值：按下的那一行。实际拖哪些由当时的选中项决定。
pub struct EntryDrag(pub String);

/// 一次拖出的暂存任务。丢弃时取消还没完成的解压。
pub(super) struct DragStage {
    job: Job,
    /// 解压完成后各条目的位置。
    paths: Vec<PathBuf>,
    /// 指针离开过窗口，但那时还没准备好。
    missed: bool,
}

impl Drop for DragStage {
    fn drop(&mut self) {
        self.job.cancel();
    }
}

impl DragStage {
    fn start(archive: &LoadedArchive, entries: Vec<String>) -> Option<Self> {
        let dest = stage_dir(&crate::paths::cache_dir().join("drag"), &archive.path, &archive.encoding, &entries);
        // 含非法路径（`..` 等）的条目拒绝拖出。
        let paths = entries
            .iter()
            .map(|e| origami_core::sanitize_rel_path(e.trim_end_matches('/')).map(|rel| dest.join(rel)))
            .collect::<Option<Vec<_>>>()?;
        let (src, password, encoding) = (archive.path.clone(), archive.password.clone(), archive.encoding.clone());
        let job = jobs::spawn(JobKind::Extract, crate::main_window::file_name(&src), move |ctx| {
            stage(ctx, &src, entries, password, &encoding, &dest).map(|_| String::new())
        });
        Some(Self { job, paths, missed: false })
    }

    fn ready(&self) -> bool {
        matches!(self.job.snapshot().result, Some(Ok(_)))
    }
}

/// 暂存目录：归档路径、大小、修改时间、编码、条目任一不同就换一个，不会拖出旧内容。
fn stage_dir(root: &Path, archive: &Path, encoding: &str, entries: &[String]) -> PathBuf {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    archive.hash(&mut h);
    if let Ok(meta) = std::fs::metadata(archive) {
        meta.len().hash(&mut h);
        meta.modified().ok().hash(&mut h);
    }
    encoding.hash(&mut h);
    entries.hash(&mut h);
    root.join(format!("{:016x}", h.finish()))
}

/// 解压到临时目录，全部成功后再改名为 `dest`：`dest` 存在就说明内容完整，可以直接复用。
fn stage(
    ctx: &Ctx,
    archive: &Path,
    entries: Vec<String>,
    password: Option<String>,
    encoding: &str,
    dest: &Path,
) -> origami_core::Result<()> {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    if dest.is_dir() {
        return Ok(());
    }
    let io = |e: std::io::Error| origami_core::Error::Other(e.into());
    let tmp = dest.with_extension(format!("{}-{}.tmp", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed)));
    std::fs::create_dir_all(&tmp).map_err(io)?;
    let opts = jobs::extract_opts_with(password, encoding, entries, false);
    let result = origami_core::extract::extract(ctx, archive, &tmp, &opts).and_then(|_| {
        std::fs::rename(&tmp, dest).or_else(|e| if dest.is_dir() { Ok(()) } else { Err(io(e)) })
    });
    // 失败、取消，或别的任务已先完成：清掉自己的临时目录（改名成功后它已不存在）。
    let _ = std::fs::remove_dir_all(&tmp);
    result
}

impl ArchiveBrowser {
    /// 开始拖动 `path` 这一行：未选中则先选中它，并开始准备文件。返回跟随指针的文字。
    pub(super) fn begin_drag_out(&mut self, path: &str, cx: &mut Context<Self>) -> SharedString {
        self.select_for_menu(path, cx);
        let entries = self.selected_paths();
        let label = match entries.as_slice() {
            [one] => one.trim_end_matches('/').rsplit('/').next().unwrap_or(one).to_string(),
            many => tr_count("app.drag.items", many.len() as u64, &[]),
        };
        self.drag_seq += 1;
        self.drag_stage = DragStage::start(&self.archive, entries);
        self.watch_drag_out(self.drag_seq, cx);
        label.into()
    }

    /// 指针离开窗口：文件已就绪就交给系统。
    pub(super) fn drag_out_payload(&mut self) -> Option<ExternalDragPayload> {
        let stage = self.drag_stage.as_mut()?;
        let deadline = Instant::now() + WAIT_ON_LEAVE;
        while stage.job.snapshot().result.is_none() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        if !stage.ready() {
            stage.missed = true;
            return None;
        }
        Some(ExternalDragPayload::Files(FileDragPaths::new(stage.paths.iter().map(|p| (p.clone(), p.is_dir())))))
    }

    /// 拖动结束后收尾：没用上的解压取消掉；错过时机的，等结果出来再提示。
    fn watch_drag_out(&mut self, seq: u64, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(100)).await;
            let go_on = this.update(cx, |this, cx| {
                // 又开始了新的一次拖动，由新的任务负责。
                if this.drag_seq != seq {
                    return false;
                }
                let Some(stage) = &this.drag_stage else { return false };
                // 鼠标还没松开。
                if cx.has_active_drag() {
                    return true;
                }
                if stage.missed {
                    match stage.job.snapshot().result {
                        None => return true,
                        Some(Ok(_)) => cx.emit(AppAction::Toast(ToastKind::Info, tr("app.info.dragReady"))),
                        Some(Err(JobError::PasswordRequired)) => cx.emit(AppAction::DragNeedsPassword),
                        Some(Err(JobError::Cancelled)) => {}
                        Some(Err(e)) => cx.emit(AppAction::Toast(
                            ToastKind::Error,
                            tr_with("app.error.dragOut", &[("message", explain_error(&e.token()))]),
                        )),
                    }
                }
                if this.drag_stage.take().is_some_and(|s| s.ready()) {
                    cx.emit(AppAction::DragExtracted);
                }
                false
            });
            if !go_on.unwrap_or(false) {
                break;
            }
        })
        .detach();
    }

    /// 拖出时补输的密码，下一次拖动使用。
    pub fn set_password(&mut self, password: String) {
        self.archive.password = Some(password);
    }
}

#[cfg(test)]
mod tests {
    use super::{jobs, stage, stage_dir, Ctx, Path};

    #[test]
    fn stages_once_and_tracks_archive_changes() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src");
        std::fs::create_dir_all(src.join("sub")).unwrap();
        std::fs::write(src.join("a.txt"), "甲").unwrap();
        std::fs::write(src.join("sub/b.txt"), "乙").unwrap();
        let zip = dir.path().join("t.zip");
        jobs::run_create_with(&Ctx::silent(), &zip, &[src], &jobs::create_opts("zip")).unwrap();

        let root = dir.path().join("drag");
        let entries = vec!["src/sub".to_string()];
        let dest = stage_dir(&root, &zip, "auto", &entries);
        stage(&Ctx::silent(), &zip, entries.clone(), None, "auto", &dest).unwrap();
        assert_eq!(std::fs::read_to_string(dest.join("src/sub/b.txt")).unwrap(), "乙");
        assert!(!dest.join("src/a.txt").exists());
        // 已就绪的直接复用，不再读归档；临时目录不残留。
        stage(&Ctx::silent(), Path::new("不存在.zip"), entries.clone(), None, "auto", &dest).unwrap();
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 1);

        // 失败时不留下看似完整的目录。
        let other = stage_dir(&root, &zip, "auto", &["src/a.txt".to_string()]);
        assert_ne!(other, dest);
        assert!(stage(&Ctx::silent(), Path::new("不存在.zip"), vec![], None, "auto", &other).is_err());
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 1);

        // 归档改动后换用新的目录。
        std::fs::write(&zip, "x").unwrap();
        assert_ne!(stage_dir(&root, &zip, "auto", &entries), dest);
    }
}
