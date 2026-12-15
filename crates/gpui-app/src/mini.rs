//! 快捷任务小窗：右键菜单 / 命令行的 `--extract=…`、`--compress=…` 不打开主窗口，
//! 只显示这个进度窗，成功后自动退出（同 Tauri 版的 `MiniProgress`）。
//! 遇到需要密码的归档，转交主窗口打开（同 Tauri 版的 `request_open_in_main`）。

use crate::i18n::t;
use crate::jobs::{self, Job, JobError, JobKind};
use crate::main_window::file_name;
use gpui_kit::component::button::Button;
use gpui_kit::component::progress::Progress as ProgressBar;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme, Disableable, Sizable};
use gpui_kit::*;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::Duration;

/// 一个快捷任务。
#[derive(Clone, Debug)]
pub enum QuickTask {
    /// mode: smart / here / folder
    Extract { mode: String, path: PathBuf },
    /// 把所有源打成一个归档。
    Compress { format: String, sources: Vec<PathBuf> },
}

pub struct MiniWindow {
    queue: VecDeque<QuickTask>,
    job: Option<Job>,
    /// 失败信息；有值时停下等用户关闭。
    error: Option<String>,
    /// 需要转交主窗口打开的归档（如需要密码）。
    handoff: Vec<PathBuf>,
    close_requested: bool,
}

impl MiniWindow {
    pub fn new(tasks: Vec<QuickTask>, cx: &mut Context<Self>) -> Self {
        let mut this = Self { queue: tasks.into(), job: None, error: None, handoff: Vec::new(), close_requested: false };
        this.next(cx);
        this
    }

    fn next(&mut self, cx: &mut Context<Self>) {
        let Some(task) = self.queue.pop_front() else {
            self.all_done(cx);
            return;
        };
        let (job, path) = match task {
            QuickTask::Extract { mode, path } => {
                let dest = jobs::quick_extract_dest(&path, &mode);
                let smart = mode == "smart";
                let p = path.clone();
                let job = jobs::spawn(JobKind::Extract, file_name(&path), move |ctx| {
                    origami_core::extract::extract(ctx, &p, &dest, &jobs::extract_opts(None, Vec::new(), smart))
                });
                (job, Some(path))
            }
            QuickTask::Compress { format, sources } => {
                let (Some(ext), Some(dest)) = (
                    jobs::ext_for_format(&format),
                    jobs::ext_for_format(&format).and_then(|e| jobs::default_create_dest(&sources, e)),
                ) else {
                    self.error = Some(format!("{}{format}", t("status.failed")));
                    cx.notify();
                    return;
                };
                let job = jobs::spawn(JobKind::Compress, file_name(&dest), move |ctx| {
                    jobs::run_create(ctx, &dest, &sources, ext)
                });
                (job, None)
            }
        };
        self.job = Some(job.clone());
        cx.notify();
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(80)).await;
            let result = job.snapshot().result;
            let finished = result.is_some();
            let alive = this
                .update(cx, |this, cx| {
                    if let Some(r) = result {
                        this.job = None;
                        match r {
                            Ok(_) => this.next(cx),
                            Err(JobError::PasswordRequired) => {
                                this.handoff.extend(path.clone());
                                this.next(cx);
                            }
                            Err(JobError::Cancelled) => cx.quit(),
                            Err(e) => this.error = Some(e.message()),
                        }
                    }
                    cx.notify();
                })
                .is_ok();
            if finished || !alive {
                break;
            }
        })
        .detach();
    }

    fn all_done(&mut self, cx: &mut Context<Self>) {
        if self.handoff.is_empty() {
            cx.quit();
            return;
        }
        // 需要交互的归档交给主窗口，小窗在下一次渲染时自行关闭。
        let paths = std::mem::take(&mut self.handoff);
        crate::open_main_window(paths.into_iter().next(), cx);
        self.close_requested = true;
        cx.notify();
    }
}

impl Render for MiniWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.close_requested {
            window.defer(cx, |window, _| window.remove_window());
        }
        let theme = cx.theme();
        let (bg, fg, muted, danger) = (theme.background, theme.foreground, theme.muted_foreground, theme.danger);
        let mut root = v_flex().size_full().p_4().gap_2().bg(bg).text_color(fg);
        if let Some(err) = &self.error {
            return root
                .child(div().text_sm().text_color(danger).child(format!("{}{err}", t("status.failed"))))
                .child(div().flex_1())
                .child(
                    h_flex().justify_end().child(
                        Button::new("close").small().label(t("btn.close")).on_click(|_, _, cx| cx.quit()),
                    ),
                );
        }
        let (title, percent, file, cancelling) = match &self.job {
            Some(job) => {
                let snap = job.snapshot();
                let verb = if job.kind == JobKind::Compress { t("mini.compress") } else { t("mini.extract") };
                (format!("{verb} {}", job.subject), snap.percent(), snap.file, job.is_cancelling())
            }
            None => (t("mini.preparing").to_string(), 0.0, String::new(), false),
        };
        root = root
            .child(div().text_sm().overflow_hidden().text_ellipsis().whitespace_nowrap().child(title))
            .child(ProgressBar::new("mini-progress").value(percent))
            .child(
                div()
                    .text_xs()
                    .text_color(muted)
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .child(file),
            )
            .child(div().flex_1())
            .child(
                h_flex().justify_end().child(
                    Button::new("cancel")
                        .small()
                        .label(t("btn.cancel"))
                        .disabled(cancelling || self.job.is_none())
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(j) = &this.job {
                                j.cancel();
                            }
                            cx.notify();
                        })),
                ),
            );
        root
    }
}
