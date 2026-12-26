//! 独立的“压缩 / 解压设置”窗口（Tauri 版 `AskDialog.tsx`），由 `--compress=ask` /
//! `--extract=ask` 启动。负责人：dialogs 模块（复用 extract / create 表单）。
//!
//! 流程同 Tauri 版：待处理的动作排成队列，逐个显示对应表单；确认后就地跑任务并显示进度
//! （进度卡片同 `TaskProgress`），完成后处理下一项，队列处理完关闭窗口（最后一个窗口
//! 关闭时应用退出）。多个归档逐个弹解压表单，各自选位置。
//!
//! 与 Tauri 版的差别：解压遇到加密归档时不再转交主窗口，而是在本窗口弹输入密码框重试；
//! 取消输入则跳过该归档。


use crate::dialogs::conflict;
use crate::dialogs::create::{CreateChoice, CreateForm, CreateFormEvent};
use crate::dialogs::extract::ui;
use crate::dialogs::extract::{ExtractForm, ExtractFormEvent};
use crate::dialogs::password_prompt::{self, PromptAnswer};
use crate::i18n::{explain_error, tr, tr_with};
use crate::icons::UiIcon;
use crate::jobs::{self, Job, JobError, JobKind};
use crate::settings::AppSettings;
use crate::shell::progress::{render_task_card, TaskCard, Tone};
use crate::style::{ControlShape, DragsWindow};
use gpui_kit::component::button::Button;
use gpui_kit::component::Disableable;
use gpui_kit::*;
use origami_core::extract::Conflict;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::Duration;

#[derive(Clone, Debug)]
pub enum AskTask {
    /// 每个归档逐个解压到用户选的位置。
    Extract(Vec<PathBuf>),
    /// 把这些文件压缩成一个归档。
    Compress(Vec<PathBuf>),
}

/// 队列里的一项。
#[derive(Clone, Debug)]
enum Item {
    Extract(PathBuf),
    Compress(Vec<PathBuf>),
}

/// 窗口当前显示的内容，决定窗口尺寸（同 Tauri 版 AskDialog 的尺寸表）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Layout {
    Extract,
    Create,
    Progress,
    /// 进度视图上叠着输入密码框：进度窗太矮，放不下对话框。
    Password,
    /// 进度视图上叠着重名询问。
    Conflict,
    /// 任务失败：错误说明可能有好几行，进度窗的高度放不下。
    Error,
}

impl Layout {
    fn size(self) -> (f32, f32) {
        match self {
            Layout::Extract => (520., 430.),
            // 比 Tauri 版高一点：这里的行高取整后内容多出几像素，720 会让滚动条常驻。
            Layout::Create => (520., 732.),
            Layout::Progress => (480., 190.),
            Layout::Password => (480., 440.),
            Layout::Conflict => (520., 430.),
            Layout::Error => (480., 300.),
        }
    }
}

/// 解压重试需要的参数（输入密码后用）。
#[derive(Clone)]
struct ExtractArgs {
    path: PathBuf,
    dest: PathBuf,
    smart: bool,
    password: Option<PromptAnswer>,
}

struct Running {
    kind: JobKind,
    job: Option<Job>,
    error: Option<String>,
    extract: Option<ExtractArgs>,
}

enum Stage {
    Empty,
    Extract(Entity<ExtractForm>),
    Create(Entity<CreateForm>),
    Running(Running),
}

pub struct AskWindow {
    queue: VecDeque<Item>,
    stage: Stage,
    layout: Option<Layout>,
    focus: FocusHandle,
    closing: bool,
    _form_sub: Option<Subscription>,
}

fn items_of(task: AskTask) -> VecDeque<Item> {
    match task {
        AskTask::Extract(paths) => paths.into_iter().map(Item::Extract).collect(),
        AskTask::Compress(sources) if sources.is_empty() => VecDeque::new(),
        AskTask::Compress(sources) => VecDeque::from([Item::Compress(sources)]),
    }
}

fn layout_of(item: Option<&Item>) -> Layout {
    match item {
        Some(Item::Extract(_)) => Layout::Extract,
        _ => Layout::Create,
    }
}

/// 窗口逻辑尺寸：表单尺寸乘界面缩放，上限避免超出常见屏幕。
fn scaled_size(layout: Layout, scale: f32) -> Size<Pixels> {
    let (w, h) = layout.size();
    size(px((w * scale).min(1200.)), px((h * scale).min(900.)))
}

impl AskWindow {
    pub fn new(task: AskTask, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            queue: items_of(task),
            stage: Stage::Empty,
            layout: None,
            focus: cx.focus_handle(),
            closing: false,
            _form_sub: None,
        };
        this.focus.focus(window, cx);
        this.advance(window, cx);
        this
    }

    /// 处理队列下一项；没有了就关窗。
    fn advance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self._form_sub = None;
        let Some(item) = self.queue.pop_front() else {
            self.stage = Stage::Empty;
            self.close(window, cx);
            return;
        };
        match item {
            Item::Extract(path) => {
                let form = cx.new(|cx| ExtractForm::new(path, 0, window, cx));
                self._form_sub = Some(cx.subscribe_in(&form, window, Self::on_extract_form));
                self.stage = Stage::Extract(form);
                self.set_layout(Layout::Extract, window, cx);
            }
            Item::Compress(sources) => {
                let level = AppSettings::get(cx).level;
                let form = cx.new(|cx| CreateForm::new(sources, level, window, cx));
                self._form_sub = Some(cx.subscribe_in(&form, window, Self::on_create_form));
                self.stage = Stage::Create(form);
                self.set_layout(Layout::Create, window, cx);
            }
        }
        cx.notify();
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        self.closing = true;
        window.defer(cx, |window, _| window.remove_window());
    }

    fn set_layout(&mut self, layout: Layout, window: &mut Window, cx: &mut Context<Self>) {
        if self.layout == Some(layout) {
            return;
        }
        let first = self.layout.is_none();
        self.layout = Some(layout);
        // 首次的尺寸由 open_ask_window 创建窗口时给定，这里只处理之后的切换。
        if !first {
            window.resize(scaled_size(layout, AppSettings::get(cx).scale));
        }
    }

    fn on_extract_form(
        &mut self,
        form: &Entity<ExtractForm>,
        ev: &ExtractFormEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match ev {
            ExtractFormEvent::Cancel => self.advance(window, cx),
            ExtractFormEvent::Confirm { dest, smart } => {
                let path = form.read(cx).archive().to_path_buf();
                let args = ExtractArgs { path, dest: dest.clone(), smart: *smart, password: None };
                self.start_extract(args, window, cx);
            }
        }
    }

    fn on_create_form(
        &mut self,
        form: &Entity<CreateForm>,
        ev: &CreateFormEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match ev {
            CreateFormEvent::Cancel => self.advance(window, cx),
            CreateFormEvent::Confirm(choice) => {
                let sources = form.read(cx).sources().to_vec();
                self.start_create(sources, choice.clone(), window, cx);
            }
        }
    }

    fn start_extract(&mut self, args: ExtractArgs, window: &mut Window, cx: &mut Context<Self>) {
        let a = args.clone();
        let job = jobs::spawn_asking(JobKind::Extract, ui::file_name(&args.path), move |ctx, on_conflict| {
            let opts = origami_core::extract::ExtractOptions {
                job_id: "gpui-ask".into(),
                password: a.password.as_ref().map(|p| p.password.clone()),
                // 显式密码失败后才读凭据库（同 Tauri 版 LazyPasswords）。
                fallback_passwords: origami_core::LazyPasswords::new(crate::platform::passwords::candidates),
                encoding: "auto".into(),
                entries: Vec::new(),
                smart: a.smart,
                on_conflict,
            };
            origami_core::extract::extract(ctx, &a.path, &a.dest, &opts)
        });
        self.run(JobKind::Extract, job, Some(args), window, cx);
    }

    fn start_create(&mut self, sources: Vec<PathBuf>, choice: CreateChoice, window: &mut Window, cx: &mut Context<Self>) {
        let exclude_junk = AppSettings::get(cx).exclude_junk;
        let job = jobs::spawn(JobKind::Compress, ui::file_name(&choice.dest), move |ctx| {
            let opts = origami_core::create::CreateOptions {
                job_id: "gpui-ask".into(),
                format: choice.format.clone(),
                level: choice.level,
                threads: choice.threads as usize,
                method: choice.method.clone(),
                password: choice.password.clone(),
                volume_size: choice.volume_size,
                exclude_junk,
            };
            let srcs: Vec<String> = sources.iter().map(|p| p.to_string_lossy().to_string()).collect();
            origami_core::create::create(ctx, &choice.dest, &srcs, &opts)
        });
        self.run(JobKind::Compress, job, None, window, cx);
    }

    /// 切到进度视图并轮询任务快照（同 mini.rs 的写法）。
    fn run(&mut self, kind: JobKind, job: Job, extract: Option<ExtractArgs>, window: &mut Window, cx: &mut Context<Self>) {
        self._form_sub = None;
        self.stage = Stage::Running(Running { kind, job: Some(job.clone()), error: None, extract });
        self.set_layout(Layout::Progress, window, cx);
        cx.notify();
        cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(80)).await;
            let result = job.snapshot().result;
            let finished = result.is_some();
            let question = job.take_question();
            let alive = this
                .update_in(cx, |this, window, cx| {
                    if let Some(conflict) = question {
                        this.ask_conflict(conflict, job.clone(), window, cx);
                    }
                    if let Some(r) = result {
                        this.finish(r, window, cx);
                    }
                    cx.notify();
                })
                .is_ok();
            if !alive {
                // 窗口没了，没有人能看到进度或回答询问。
                job.cancel();
            }
            if finished || !alive {
                break;
            }
        })
        .detach();
    }

    /// 解压遇到同名文件：放大窗口显示询问，回答后恢复。
    fn ask_conflict(&mut self, conflict: Conflict, job: Job, window: &mut Window, cx: &mut Context<Self>) {
        self.set_layout(Layout::Conflict, window, cx);
        let this = cx.entity().downgrade();
        conflict::open(
            conflict,
            move |reply, window, cx| {
                job.answer(reply);
                let _ = this.update(cx, |this, cx| this.set_layout(Layout::Progress, window, cx));
            },
            window,
            cx,
        );
    }

    /// 窗口能否立即关闭；任务进行中先取消，等引擎清掉写了一半的文件再关。
    pub fn should_close(&mut self) -> bool {
        self.queue.clear();
        match &self.stage {
            Stage::Running(Running { job: Some(job), .. }) => {
                job.cancel();
                false
            }
            _ => true,
        }
    }

    fn finish(&mut self, r: Result<String, JobError>, window: &mut Window, cx: &mut Context<Self>) {
        let Stage::Running(running) = &mut self.stage else { return };
        running.job = None;
        let kind = running.kind;
        let extract = running.extract.clone();
        match r {
            Ok(out) => {
                if let Some(args) = &extract {
                    if let Some(pw) = &args.password {
                        crate::platform::passwords::used_in_background(pw.password.clone(), pw.save);
                    }
                    if AppSettings::get(cx).open_after_extract {
                        let out = if out.is_empty() { args.dest.clone() } else { PathBuf::from(out) };
                        cx.open_with_system(&out);
                    }
                }
                self.advance(window, cx);
            }
            Err(JobError::Cancelled) => self.advance(window, cx),
            Err(JobError::PasswordRequired) if extract.is_some() => {
                let args = extract.unwrap_or_else(|| unreachable!());
                // 带着密码仍然失败 = 密码不对，提示后重新输入。
                let wrong = args.password.is_some();
                self.set_layout(Layout::Password, window, cx);
                let this = cx.entity().downgrade();
                password_prompt::open_with(
                    wrong,
                    Some(ui::file_name(&args.path)),
                    move |answer, window, cx| {
                        let _ = this.update(cx, |this, cx| match answer {
                            Some(answer) => {
                                let args = ExtractArgs { password: Some(answer), ..args.clone() };
                                this.start_extract(args, window, cx);
                            }
                            None => this.advance(window, cx),
                        });
                    },
                    window,
                    cx,
                );
            }
            Err(e) => {
                let message = match e {
                    JobError::MissingVolumes(v) => {
                        tr_with("app.error.reason.missingVolumes", &[("names", v.join(", "))])
                    }
                    JobError::Other(s) => explain_error(&s),
                    other => other.message(),
                };
                let key = if kind == JobKind::Compress { "app.error.compress" } else { "app.error.extract" };
                running.error = Some(tr_with(key, &[("message", message)]));
                self.set_layout(Layout::Error, window, cx);
            }
        }
        cx.notify();
    }

    fn cancel_job(&mut self, cx: &mut Context<Self>) {
        if let Stage::Running(Running { job: Some(job), .. }) = &self.stage {
            job.cancel();
        }
        cx.notify();
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if ev.keystroke.key != "escape" {
            return;
        }
        match &self.stage {
            Stage::Extract(_) | Stage::Create(_) => self.advance(window, cx),
            Stage::Running(Running { error: Some(_), .. }) => self.advance(window, cx),
            _ => {}
        }
    }

    /// 进度卡片与主窗口、小窗共用（`shell::progress`），铺满整窗。
    fn render_progress(&self, running: &Running, cx: &mut Context<Self>) -> Div {
        let compress = running.kind == JobKind::Compress;
        let failed = running.error.is_some();
        let button = if failed {
            Button::new("ask-close")
                .control_small()
                .label(tr("common.close"))
                .on_click(cx.listener(|this, _, window, cx| this.advance(window, cx)))
        } else {
            Button::new("ask-cancel")
                .control_small()
                .label(tr("common.cancel"))
                .disabled(running.job.as_ref().is_none_or(|j| j.is_cancelling()))
                .on_click(cx.listener(|this, _, _, cx| this.cancel_job(cx)))
        };
        let verb = if compress { "compress" } else { "extract" };
        let state = if failed { "failed" } else { "running" };
        let mut card = TaskCard {
            id: "ask-progress".into(),
            icon: if compress { UiIcon::Archive } else { UiIcon::Extract },
            tone: if failed { Tone::Error } else { Tone::Running },
            eyebrow: tr("task.execute"),
            title: tr(&format!("task.{state}.{verb}")),
            fraction: None,
            detail: running.error.clone().unwrap_or_else(|| tr("common.preparing")),
            file: String::new(),
            // 盖在拖动区上面，遮住它才点得到。
            button: Some(div().flex_none().occlude().child(button).into_any_element()),
        };
        if let Some(job) = running.job.as_ref().filter(|_| !failed) {
            card = card.with_snapshot(&job.snapshot());
        }
        render_task_card(card, cx).size_full().justify_center().rounded(px(0.)).border_0().shadow(Vec::new())
    }
}

impl Render for AskWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = crate::theme::palette(cx);
        // 同 Tauri 版 Windows 的 ask 窗口：卡片铺满整窗，底色 bg-elev，不再套一层边框。
        let root = div()
            .size_full()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .bg(p.bg_elev)
            .text_color(p.text);
        match &self.stage {
            Stage::Empty => root,
            Stage::Extract(form) => root.child(form.clone()),
            Stage::Create(form) => root.child(form.clone()),
            Stage::Running(running) => {
                let content = self.render_progress(running, cx);
                // 没有系统标题栏，整张进度卡片都能拖动窗口。
                root.child(div().size_full().drags_window().child(content))
            }
        }
    }
}

/// 打开 ask 窗口；确认后在窗口内显示进度，完成后关闭（最后一个窗口关闭时应用退出）。
pub fn open_ask_window(task: AskTask, cx: &mut App) {
    let items = items_of(task.clone());
    if items.is_empty() {
        return;
    }
    let scale = AppSettings::get(cx).scale;
    let window_size = scaled_size(layout_of(items.front()), scale);
    let bounds = Bounds::centered(None, window_size, cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        // Windows 和 macOS 上不要系统标题栏，由表单的标题带兼任（同 Tauri 版 ask 窗口）；
        // Linux 保留系统标题栏。
        titlebar: Some(TitlebarOptions {
            title: Some("Origami".into()),
            appears_transparent: cfg!(any(target_os = "windows", target_os = "macos")),
            ..Default::default()
        }),
        app_owns_titlebar_drag: true,
        is_resizable: true,
        is_minimizable: true,
        window_min_size: Some(size(px(320.), px(150.))),
        app_id: Some("dev.vela.origami".into()),
        ..Default::default()
    };
    crate::open_tracked_window(options, cx, move |window, cx| {
        // macOS：红绿灯不能压在标题带上（其他平台为空操作）。
        crate::platform::hide_native_titlebar(window);
        // 铺满整窗的卡片：描边染成卡片色并保持圆角（同迷你窗）。
        crate::platform::material::set_border_color(crate::theme::palette(cx).bg_elev, window);
        let view = cx.new(|cx| AskWindow::new(task, window, cx));
        let weak = view.downgrade();
        window.on_window_should_close(cx, move |_, cx| weak.update(cx, |v, _| v.should_close()).unwrap_or(true));
        view
    });
}

#[cfg(test)]
mod tests {
    use super::{items_of, layout_of, scaled_size, AskTask, Layout};
    use gpui_kit::px;

    #[test]
    fn queue_and_layout() {
        let q = items_of(AskTask::Extract(vec!["a.zip".into(), "b.7z".into()]));
        assert_eq!(q.len(), 2);
        assert_eq!(layout_of(q.front()), Layout::Extract);
        let q = items_of(AskTask::Compress(vec!["x".into(), "y".into()]));
        assert_eq!(q.len(), 1);
        assert_eq!(layout_of(q.front()), Layout::Create);
        assert!(items_of(AskTask::Compress(Vec::new())).is_empty());
        let s = scaled_size(Layout::Extract, 1.0);
        assert_eq!((s.width, s.height), (px(520.), px(430.)));
        let s = scaled_size(Layout::Create, 1.8);
        assert_eq!(s.height, px(900.));
    }
}
