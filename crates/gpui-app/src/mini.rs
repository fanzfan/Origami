//! 快捷任务小窗：右键菜单 / 命令行的 `--extract=smart|here|folder`、`--compress=<fmt>`
//! 不打开主窗口，只显示这个进度窗（同 Tauri 版的 `MiniProgress` + `TaskProgress`）。
//!
//! 先逐个压缩，再逐个解压；用户取消不算失败。已存密码打不开的归档先放一边，其余都做完后
//! 在本窗口逐个询问密码并继续解压；取消输入则跳过该归档。全部成功时显示“完成”约 0.8 秒后
//! 退出；出错时停在错误信息上，等用户关闭。

use crate::dialogs;
use crate::dialogs::password_prompt::{self, PromptAnswer};
use crate::i18n::{explain_error, tr, tr_with};
use crate::icons::UiIcon;
use crate::jobs::{self, Job, JobError, JobKind};
use crate::main_window::file_name;
use crate::settings::AppSettings;
use crate::shell::progress::{render_task_card, TaskCard, Tone};
use crate::style::ControlShape;
use gpui_kit::component::button::Button;
use gpui_kit::component::{Disableable};
use gpui_kit::*;
use origami_core::extract::{Conflict, ConflictAction, OnConflict};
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

/// 小窗的逻辑尺寸（未乘界面缩放）。
pub const SIZE: (f32, f32) = (480., 190.);
/// 放得下重名询问、输入密码框和多条错误的尺寸。
const CONFLICT_SIZE: (f32, f32) = (520., 430.);
const PASSWORD_SIZE: (f32, f32) = (480., 440.);
const ERRORS_SIZE: (f32, f32) = (480., 300.);

/// 需要密码才能解压的归档。
struct Locked {
    mode: String,
    path: PathBuf,
    /// 已经试过、打不开的密码。
    tried: Option<String>,
    /// `tried` 是用户刚为它输入的，要提示密码不对。
    wrong: bool,
}

/// 正在进行的解压，结束时据此决定下一步。
#[derive(Clone)]
struct Extracting {
    mode: String,
    path: PathBuf,
    password: Option<PromptAnswer>,
    /// 密码是用户刚为这个归档输入的，而不是沿用上一个归档的。
    typed: bool,
}

pub struct MiniWindow {
    queue: VecDeque<QuickTask>,
    job: Option<Job>,
    verb: Verb,
    cancelled: bool,
    /// 失败的任务（不含取消）：文件名与已翻成人话的错误。队列跑完前只记录，不显示。
    errors: Vec<(String, String)>,
    /// 这个窗口接过的任务数；多于一个时，错误要说明是哪个文件。
    tasks: usize,
    /// 队列全部跑完后要显示的错误；有值时停下等用户关闭（同 Tauri 版，整条队列跑完才报错）。
    error: Option<String>,
    done: bool,
    /// 等其余任务做完后再问密码的归档。
    locked: VecDeque<Locked>,
    /// 正在等用户输入密码。
    asking: bool,
    /// 这一批里用户输入过、确实有效的密码；同一批归档的密码往往相同，后面的先试它。
    password: Option<PromptAnswer>,
    close_requested: bool,
    /// 用户要关窗口，正在等任务清理完。
    closing: bool,
    window: AnyWindowHandle,
    /// 用户对重名选了“余下的都这样处理”，这一批里后面的归档也照办。
    conflict_default: Option<ConflictAction>,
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
        let queue_len = queue.len();
        let mut this = Self {
            queue,
            job: None,
            verb: if all_extract { Verb::Extract } else { Verb::Compress },
            cancelled: false,
            errors: Vec::new(),
            tasks: queue_len,
            error: None,
            done: false,
            locked: VecDeque::new(),
            asking: false,
            password: None,
            close_requested: false,
            closing: false,
            window: window.window_handle(),
            conflict_default: None,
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
        if self.error.is_some() || self.done || self.close_requested || self.closing {
            return false;
        }
        if tasks.iter().any(|t| matches!(t, QuickTask::Compress { .. })) {
            self.verb = Verb::Compress;
        }
        self.tasks += tasks.len();
        self.queue.extend(tasks);
        if self.job.is_none() && !self.asking {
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
        match self.queue.pop_front() {
            Some(QuickTask::Extract { mode, path }) => {
                let password = self.password.clone();
                self.start_extract(Extracting { mode, path, password, typed: false }, cx);
            }
            Some(QuickTask::Compress { format, sources }) => self.start_compress(format, sources, cx),
            None => match self.locked.pop_front() {
                Some(locked) => self.unlock(locked, cx),
                None => self.all_done(cx),
            },
        }
    }

    /// 处理一个需要密码的归档：先试这一批里已经有效的密码，不行再问用户。
    fn unlock(&mut self, locked: Locked, cx: &mut Context<Self>) {
        let known = self.password.clone().filter(|p| !locked.wrong && Some(&p.password) != locked.tried.as_ref());
        if known.is_some() {
            let Locked { mode, path, .. } = locked;
            self.start_extract(Extracting { mode, path, password: known, typed: false }, cx);
            return;
        }
        self.asking = true;
        let handle = self.window;
        let this = cx.entity().downgrade();
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| {
                resize(window, PASSWORD_SIZE, cx);
                // 前面的任务可能跑了很久，用户已经切到别处。
                window.activate_window();
                let Locked { mode, path, wrong, .. } = locked;
                password_prompt::open_with(
                    wrong,
                    Some(file_name(&path)),
                    move |answer, window, cx| {
                        resize(window, SIZE, cx);
                        let _ = this.update(cx, |this, cx| {
                            this.asking = false;
                            match answer {
                                Some(answer) => {
                                    let (mode, path) = (mode.clone(), path.clone());
                                    this.start_extract(Extracting { mode, path, password: Some(answer), typed: true }, cx);
                                }
                                None => {
                                    this.cancelled = true;
                                    this.next(cx);
                                }
                            }
                        });
                    },
                    window,
                    cx,
                );
            });
        });
        cx.notify();
    }

    fn start_extract(&mut self, task: Extracting, cx: &mut Context<Self>) {
        self.verb = Verb::Extract;
        let dest = jobs::quick_extract_dest(&task.path, &task.mode);
        // smart → 智能解压（多个顶层文件自动套一层文件夹）；here / folder → 原样。
        let smart = task.mode == "smart";
        let path = task.path.clone();
        let password = task.password.as_ref().map(|p| p.password.clone());
        let always = self.conflict_default.map(OnConflict::Always);
        let job = jobs::spawn_asking(JobKind::Extract, file_name(&path), move |ctx, ask| {
            let mut opts = jobs::extract_opts(password, Vec::new(), smart);
            opts.on_conflict = always.unwrap_or(ask);
            origami_core::extract::extract(ctx, &path, &dest, &opts)
        });
        self.run(job, Some(task), cx);
    }

    fn start_compress(&mut self, format: String, sources: Vec<PathBuf>, cx: &mut Context<Self>) {
        let settings = AppSettings::get(cx).clone();
        self.verb = Verb::Compress;
        let Some(dest) = jobs::ext_for_format(&format).and_then(|e| jobs::default_create_dest(&sources, e)) else {
            let name = sources.first().map(|p| file_name(p)).unwrap_or_default();
            self.errors.push((name, tr("task.failed.compress")));
            self.next(cx);
            return;
        };
        let opts = jobs::create_opts_with(&format, settings.level as u32, settings.exclude_junk);
        let job = jobs::spawn(JobKind::Compress, file_name(&dest), move |ctx| {
            jobs::run_create_with(ctx, &dest, &sources, &opts)
        });
        self.run(job, None, cx);
    }

    /// 轮询任务直到结束，再接着处理队列。
    fn run(&mut self, job: Job, extracting: Option<Extracting>, cx: &mut Context<Self>) {
        self.job = Some(job.clone());
        cx.notify();
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(80)).await;
            if let Some(result) = job.snapshot().result {
                let _ = this.update(cx, |this, cx| {
                    this.job = None;
                    this.finish(result, &job, extracting, cx);
                });
                break;
            }
            let question = job.take_question();
            let shown = this.update(cx, |this, cx| {
                if let Some(conflict) = question {
                    this.ask_conflict(conflict, job.clone(), cx);
                }
                cx.notify();
            });
            if shown.is_err() {
                // 窗口没了，没有人能看到进度或回答询问。
                job.cancel();
                break;
            }
        })
        .detach();
    }

    fn finish(
        &mut self,
        result: Result<String, JobError>,
        job: &Job,
        extracting: Option<Extracting>,
        cx: &mut Context<Self>,
    ) {
        match (result, extracting) {
            (Ok(out), Some(task)) => {
                if let Some(answer) = task.password {
                    // 已存密码打开的归档不会用到它，只有用户刚输入的才确定有效。
                    if task.typed {
                        crate::platform::passwords::used_in_background(answer.password.clone(), answer.save);
                        self.password = Some(answer);
                    }
                }
                if AppSettings::get(cx).open_after_extract && !out.is_empty() {
                    cx.open_with_system(std::path::Path::new(&out));
                }
            }
            (Ok(_), None) => {}
            (Err(JobError::Cancelled), _) => self.cancelled = true,
            // 正在关窗口，不再弹密码框。
            (Err(JobError::PasswordRequired), Some(_)) if self.closing => self.cancelled = true,
            (Err(JobError::PasswordRequired), Some(task)) => {
                let locked = Locked {
                    mode: task.mode,
                    path: task.path,
                    tried: task.password.map(|p| p.password),
                    wrong: task.typed,
                };
                if locked.wrong {
                    self.unlock(locked, cx);
                    return;
                }
                self.locked.push_back(locked);
            }
            (Err(e), _) => self.errors.push((job.subject.clone(), explain_error(&e.token()))),
        }
        self.next(cx);
    }

    /// 解压遇到同名文件：放大小窗显示询问，回答后恢复。
    fn ask_conflict(&mut self, conflict: Conflict, job: Job, cx: &mut Context<Self>) {
        let handle = self.window;
        let this = cx.entity().downgrade();
        cx.defer(move |cx| {
            let unanswered = job.clone();
            let opened = handle.update(cx, |_, window, cx| {
                resize(window, CONFLICT_SIZE, cx);
                dialogs::conflict::open(
                    conflict,
                    move |reply, window, cx| {
                        if let Some(r) = reply.filter(|r| r.apply_to_all) {
                            let _ = this.update(cx, |this, _| this.conflict_default = Some(r.action));
                        }
                        job.answer(reply);
                        resize(window, SIZE, cx);
                    },
                    window,
                    cx,
                );
            });
            if opened.is_err() {
                unanswered.cancel();
            }
        });
    }

    /// 窗口能否立即关闭；任务进行中先取消，等引擎清掉写了一半的文件再关。
    pub fn should_close(&mut self) -> bool {
        self.queue.clear();
        self.locked.clear();
        self.closing = true;
        match &self.job {
            Some(job) => {
                job.cancel();
                false
            }
            None => true,
        }
    }

    fn all_done(&mut self, cx: &mut Context<Self>) {
        if !self.errors.is_empty() {
            // 全部跑完才停在错误信息上，等用户点“关闭”。
            let errors = std::mem::take(&mut self.errors);
            if errors.len() > 1 {
                let handle = self.window;
                cx.defer(move |cx| {
                    let _ = handle.update(cx, |_, window, cx| resize(window, ERRORS_SIZE, cx));
                });
            }
            self.error = Some(error_text(&errors, self.tasks > 1));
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

fn resize(window: &mut Window, (w, h): (f32, f32), cx: &App) {
    let scale = AppSettings::get(cx).scale;
    window.resize(size(px(w * scale), px(h * scale)));
}

/// 错误说明，每个失败的任务一行；`named` 为真时标出文件名，窗口放不下的只报数量。
fn error_text(errors: &[(String, String)], named: bool) -> String {
    const MAX_LINES: usize = 3;
    if let ([(_, message)], false) = (errors, named) {
        return message.clone();
    }
    let mut lines: Vec<String> = errors
        .iter()
        .take(MAX_LINES)
        .map(|(name, message)| tr_with("gpui.task.failedItem", &[("name", name.clone()), ("message", message.clone())]))
        .collect();
    if errors.len() > MAX_LINES {
        lines.push(crate::i18n::tr_count("gpui.task.failedMore", (errors.len() - MAX_LINES) as u64, &[]));
    }
    lines.join("\n")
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
