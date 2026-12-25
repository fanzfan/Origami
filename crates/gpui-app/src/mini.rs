//! 快捷任务小窗：右键菜单 / 命令行的 `--extract=smart|here|folder`、`--compress=<fmt>`
//! 不打开主窗口，只显示这个进度窗（同 Tauri 版的 `MiniProgress` + `TaskProgress`）。
//!
//! 流程同 Tauri 版：先逐个压缩，再逐个解压；用户取消不算失败；需要密码的归档
//! 记下来，全部做完后转交主窗口打开（同 `request_open_in_main`）。全部成功时显示
//! “完成”约 0.8 秒后退出；出错时停在错误信息上，等用户关闭。

use crate::i18n::{explain_error, tr};
use crate::icons::UiIcon;
use crate::jobs::{self, Job, JobError, JobKind};
use crate::main_window::file_name;
use crate::settings::AppSettings;
use crate::shell::progress::{render_task_card, TaskCard, Tone};
use crate::style::ControlShape;
use gpui_kit::component::button::Button;
use gpui_kit::component::{Disableable};
use gpui_kit::*;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::Duration;

/// 一个快捷任务。
#[derive(Clone, Debug, PartialEq)]
pub enum QuickTask {
    /// mode: smart / here / folder
    Extract { mode: String, path: PathBuf },
    /// 把所有源打成一个归档。
    Compress { format: String, sources: Vec<PathBuf> },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Verb {
    Compress,
    Extract,
}

impl Verb {
    fn key(self) -> &'static str {
        match self {
            Verb::Compress => "compress",
            Verb::Extract => "extract",
        }
    }
}

pub struct MiniWindow {
    queue: VecDeque<QuickTask>,
    job: Option<Job>,
    verb: Verb,
    /// 有任务失败（不含取消）。
    failed: bool,
    cancelled: bool,
    /// 运行中最后一个错误（已翻成人话）；队列跑完前只记录，不显示。
    last_error: Option<String>,
    /// 队列全部跑完后要显示的错误；有值时停下等用户关闭（同 Tauri 版，整条队列跑完才报错）。
    error: Option<String>,
    done: bool,
    /// 需要转交主窗口打开的归档（如需要密码）。
    handoff: Vec<PathBuf>,
    close_requested: bool,
    window: AnyWindowHandle,
    /// 按住卡片空白处拖动窗口。
    dragging: bool,
    _appearance: Option<Subscription>,
}

impl MiniWindow {
    pub fn new(tasks: Vec<QuickTask>, window: &Window, cx: &mut Context<Self>) -> Self {
        // 批次通常只含一种动作；只有解压时标题显示“解压”。
        let all_extract = !tasks.is_empty() && tasks.iter().all(|t| matches!(t, QuickTask::Extract { .. }));
        // 压缩在前、解压在后（同 Tauri 版）。
        let mut queue: VecDeque<QuickTask> = tasks.iter().filter(|t| matches!(t, QuickTask::Compress { .. })).cloned().collect();
        queue.extend(tasks.into_iter().filter(|t| matches!(t, QuickTask::Extract { .. })));
        let mut this = Self {
            queue,
            job: None,
            verb: if all_extract { Verb::Extract } else { Verb::Compress },
            failed: false,
            cancelled: false,
            last_error: None,
            error: None,
            done: false,
            handoff: Vec::new(),
            close_requested: false,
            window: window.window_handle(),
            dragging: false,
            _appearance: None,
        };
        this.next(cx);
        this
    }

    /// 在窗口创建后调用：系统外观变化时跟随（设置为“跟随系统”时）。
    pub fn observe_appearance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self._appearance =
            Some(cx.observe_window_appearance(window, |_, _, cx| crate::theme::on_system_appearance_changed(cx)));
    }

    /// 单实例转发来的快捷任务接到队列后面。小窗已经结束、正在报错或收尾时返回 false，
    /// 由调用方另开一个小窗。
    pub fn enqueue(&mut self, tasks: Vec<QuickTask>, cx: &mut Context<Self>) -> bool {
        if self.error.is_some() || self.done || self.close_requested {
            return false;
        }
        if tasks.iter().any(|t| matches!(t, QuickTask::Compress { .. })) {
            self.verb = Verb::Compress;
        }
        self.queue.extend(tasks);
        if self.job.is_none() {
            self.next(cx);
        }
        cx.notify();
        true
    }

    /// 只关闭小窗自己；主窗口等其他窗口还在时进程继续运行（最后一个窗口关闭才退出）。
    ///
    /// 不能等到 `render` 里再关：macOS 不给被完全遮住的窗口发绘制帧，而解压完成时
    /// 弹出的访达窗口正好会盖住小窗，那样它永远不会关，进程也不退出。
    fn close(&mut self, cx: &mut Context<Self>) {
        self.close_requested = true;
        let handle = self.window;
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        });
    }

    fn next(&mut self, cx: &mut Context<Self>) {
        let Some(task) = self.queue.pop_front() else {
            self.all_done(cx);
            return;
        };
        let settings = AppSettings::get(cx).clone();
        let (job, extract_path) = match task {
            QuickTask::Extract { mode, path } => {
                self.verb = Verb::Extract;
                let dest = jobs::quick_extract_dest(&path, &mode);
                // smart → 智能解压（多个顶层文件自动套一层文件夹）；here / folder → 原样。
                let smart = mode == "smart";
                let p = path.clone();
                let job = jobs::spawn(JobKind::Extract, file_name(&path), move |ctx| {
                    origami_core::extract::extract(ctx, &p, &dest, &jobs::extract_opts(None, Vec::new(), smart))
                });
                (job, Some(path))
            }
            QuickTask::Compress { format, sources } => {
                self.verb = Verb::Compress;
                let Some(dest) = jobs::ext_for_format(&format).and_then(|e| jobs::default_create_dest(&sources, e)) else {
                    self.failed = true;
                    self.last_error = Some(tr(&format!("task.failed.{}", self.verb.key())));
                    self.next(cx);
                    return;
                };
                let opts = jobs::create_opts_with(&format, settings.level as u32, settings.exclude_junk);
                let job = jobs::spawn(JobKind::Compress, file_name(&dest), move |ctx| {
                    jobs::run_create_with(ctx, &dest, &sources, &opts)
                });
                (job, None)
            }
        };
        self.job = Some(job.clone());
        cx.notify();
        let open_after = settings.open_after_extract;
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(80)).await;
            if let Some(result) = job.snapshot().result {
                let _ = this.update(cx, |this, cx| {
                    this.job = None;
                    match result {
                        Ok(out) => {
                            if extract_path.is_some() && open_after && !out.is_empty() {
                                cx.open_with_system(std::path::Path::new(&out));
                            }
                        }
                        Err(JobError::Cancelled) => this.cancelled = true,
                        Err(JobError::PasswordRequired) if extract_path.is_some() => {
                            this.handoff.extend(extract_path.clone());
                        }
                        Err(e) => {
                            this.failed = true;
                            this.last_error = Some(explain_error(&e.token()));
                        }
                    }
                    this.next(cx);
                });
                break;
            }
            if this.update(cx, |_, cx| cx.notify()).is_err() {
                break;
            }
        })
        .detach();
    }

    fn all_done(&mut self, cx: &mut Context<Self>) {
        // 有归档需要密码：打开主窗口让用户输入，小窗关闭。
        if !self.handoff.is_empty() {
            let paths = std::mem::take(&mut self.handoff);
            crate::open_main_window_with(paths, cx);
            self.close(cx);
            return;
        }
        if self.failed {
            // 全部跑完才停在错误信息上，等用户点“关闭”。
            self.error = Some(
                self.last_error.take().unwrap_or_else(|| tr(&format!("task.failed.{}", self.verb.key()))),
            );
            cx.notify();
            return;
        }
        if self.cancelled {
            self.close(cx);
            return;
        }
        // 全部成功：让 100% 状态停留一瞬再退出。
        self.done = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(800)).await;
            let _ = this.update(cx, |this, cx| this.close(cx));
        })
        .detach();
    }
}

impl Render for MiniWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = crate::theme::palette(cx);
        let verb = self.verb.key();
        let (tone, state) = if self.error.is_some() {
            (Tone::Error, "failed")
        } else if self.done {
            (Tone::Done, "completed")
        } else {
            (Tone::Running, "running")
        };
        let icon = match tone {
            Tone::Done => UiIcon::Verify,
            _ if self.verb == Verb::Extract => UiIcon::Extract,
            _ => UiIcon::Archive,
        };
        let button = match tone {
            Tone::Error => Some(
                Button::new("mini-close")
                    .control_small()
                    .label(tr("common.close"))
                    .on_click(cx.listener(|this, _, _, cx| this.close(cx)))
                    .into_any_element(),
            ),
            Tone::Running => {
                let cancelling = self.job.as_ref().is_some_and(|j| j.is_cancelling());
                Some(
                    Button::new("mini-cancel")
                        .control_small()
                        .label(tr("common.cancel"))
                        .disabled(cancelling || self.job.is_none())
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(j) = &this.job {
                                j.cancel();
                            }
                            cx.notify();
                        }))
                        .into_any_element(),
                )
            }
            Tone::Done => None,
        };
        let mut card = TaskCard {
            id: "mini-progress".into(),
            icon,
            tone,
            eyebrow: tr("task.quick"),
            title: tr(&format!("task.{state}.{verb}")),
            fraction: None,
            detail: tr("common.preparing"),
            file: String::new(),
            button,
        };
        match tone {
            Tone::Error => card.detail = self.error.clone().unwrap_or_default(),
            Tone::Done => card.detail = tr("task.finished"),
            Tone::Running => {
                if let Some(job) = &self.job {
                    card = card.with_snapshot(&job.snapshot());
                }
            }
        }
        // 整张卡片可拖动窗口（无系统标题栏）；按钮按下时会阻止默认行为，不触发拖动。
        div()
            .id("mini-root")
            .size_full()
            .relative()
            .overflow_hidden()
            // 同 Tauri 版 Windows 小窗：卡片铺满整窗（不留边、不描边、不投影），底色 bg-elev，
            // 右上角一抹强调色光晕。
            .bg(p.bg_elev)
            .text_color(p.text)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, _| {
                    let drag = !window.default_prevented();
                    // macOS 从按下开始自己跟随鼠标；其他平台等到真正移动再交给系统。
                    if cfg!(target_os = "macos") {
                        if drag {
                            crate::platform::window_drag::start();
                        }
                    } else {
                        this.dragging = drag;
                    }
                }),
            )
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, _| this.dragging = false))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, window, _| {
                if this.dragging && ev.pressed_button == Some(MouseButton::Left) {
                    this.dragging = false;
                    window.start_window_move();
                }
            }))
            .child(crate::style::corner_glow(&p))
            .child(
                render_task_card(card, cx)
                    .size_full()
                    .justify_center()
                    .rounded(px(0.))
                    .border_0()
                    .bg(p.bg_elev.opacity(0.))
                    .shadow(Vec::new()),
            )
    }
}
