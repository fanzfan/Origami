//! 主窗口：打开归档、浏览条目、解压（全部 / 所选 / 智能到同目录）、测试、压缩。
//!
//! 对应 Tauri 版的 `App` + `Browser`，但这是初版：条目以平铺列表显示（不分目录层级），
//! 没有编辑、预览、设置和密码库。

use crate::i18n::t;
use crate::jobs::{self, human_size, Job, JobError, JobKind};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::progress::Progress as ProgressBar;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme, Disableable, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use origami_core::ArchiveInfo;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// 已打开的归档。
struct Loaded {
    path: PathBuf,
    info: ArchiveInfo,
    /// 打开或解压时用过的、确认有效的密码。
    password: Option<String>,
}

/// 状态栏消息。
enum Status {
    Info(String),
    Done { text: String, reveal: Option<PathBuf> },
    Error(String),
}

/// 需要密码时，输入后要重做的操作。
#[derive(Clone)]
enum Retry {
    Open(PathBuf),
    Extract { dest: PathBuf, entries: Vec<String>, smart: bool },
    OpenEntry(String),
    Test,
}

/// 任务完成后的收尾方式。
#[derive(Clone)]
enum After {
    ShowExtracted,
    OpenFile(PathBuf),
    ShowCreated(PathBuf),
    TestPassed,
}

pub struct OrigamiWindow {
    loaded: Option<Loaded>,
    loading: Option<PathBuf>,
    /// 等待密码时要重做的操作；Some 时显示密码输入栏。
    password_for: Option<Retry>,
    password_wrong: bool,
    /// 密码栏刚出现，下一次渲染时把焦点放进输入框。
    focus_password: bool,
    password_input: Entity<InputState>,
    selected: BTreeSet<usize>,
    job: Option<Job>,
    status: Option<Status>,
    _subscriptions: Vec<Subscription>,
}

impl OrigamiWindow {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let password_input = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder(t("pw.placeholder"))
        });
        let sub = cx.subscribe_in(&password_input, window, |this, _, ev: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { .. } = ev {
                this.submit_password(window, cx);
            }
        });
        Self {
            loaded: None,
            loading: None,
            password_for: None,
            password_wrong: false,
            focus_password: false,
            password_input,
            selected: BTreeSet::new(),
            job: None,
            status: None,
            _subscriptions: vec![sub],
        }
    }

    // ---------------- 打开 ----------------

    pub fn open_path(&mut self, path: PathBuf, password: Option<String>, cx: &mut Context<Self>) {
        self.loading = Some(path.clone());
        self.status = None;
        self.password_for = None;
        cx.notify();
        let task = cx.background_executor().spawn({
            let path = path.clone();
            let password = password.clone();
            async move {
                origami_core::detect_format(&path)?;
                origami_core::list::list(&path, &jobs::list_opts(password))
            }
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.loading = None;
                match result {
                    Ok(mut info) => {
                        // 按路径排序，目录与其内容相邻（初版不做树形视图）。
                        info.entries.sort_by(|a, b| a.path.cmp(&b.path));
                        this.loaded = Some(Loaded { path, info, password });
                        this.selected.clear();
                        this.password_wrong = false;
                    }
                    Err(e) => match JobError::from_engine(e) {
                        JobError::PasswordRequired => {
                            this.password_wrong = password.is_some();
                            this.password_for = Some(Retry::Open(path));
                            this.focus_password = true;
                        }
                        other => {
                            this.status = Some(Status::Error(format!(
                                "{}{}",
                                t("status.failed"),
                                other.message()
                            )));
                        }
                    },
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn prompt_open(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(t("prompt.pick_archive").into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                if let Some(p) = paths.into_iter().next() {
                    let _ = this.update(cx, |this, cx| this.open_path(p, None, cx));
                }
            }
        })
        .detach();
    }

    fn on_dropped(&mut self, paths: &ExternalPaths, cx: &mut Context<Self>) {
        let Some(first) = paths.paths().first().cloned() else { return };
        if first.is_file() && origami_core::detect_format(&first).is_ok() {
            self.open_path(first, None, cx);
        } else {
            self.status = Some(Status::Error(t("status.not_archive").into()));
            cx.notify();
        }
    }

    // ---------------- 解压 / 测试 ----------------

    fn busy(&self) -> bool {
        self.job.is_some() || self.loading.is_some()
    }

    fn prompt_extract(&mut self, only_selected: bool, cx: &mut Context<Self>) {
        let Some(loaded) = &self.loaded else { return };
        let entries = if only_selected { self.selected_paths() } else { Vec::new() };
        let _ = loaded;
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(t("prompt.pick_dest").into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                if let Some(dest) = paths.into_iter().next() {
                    let _ = this.update(cx, |this, cx| {
                        // 选目标目录时尊重用户选择，不再自动套一层文件夹。
                        this.run(Retry::Extract { dest, entries, smart: false }, cx)
                    });
                }
            }
        })
        .detach();
    }

    fn extract_here(&mut self, cx: &mut Context<Self>) {
        let Some(loaded) = &self.loaded else { return };
        let dest = jobs::quick_extract_dest(&loaded.path, "smart");
        self.run(Retry::Extract { dest, entries: Vec::new(), smart: true }, cx);
    }

    fn selected_paths(&self) -> Vec<String> {
        let Some(loaded) = &self.loaded else { return Vec::new() };
        self.selected
            .iter()
            .filter_map(|&i| loaded.info.entries.get(i))
            .map(|e| e.path.clone())
            .collect()
    }

    /// 执行一个需要归档（和可能需要密码）的操作。
    fn run(&mut self, op: Retry, cx: &mut Context<Self>) {
        if let Retry::Open(path) = op {
            let pw = self.loaded.as_ref().and_then(|l| l.password.clone());
            self.open_path(path, pw, cx);
            return;
        }
        let Some(loaded) = &self.loaded else { return };
        let path = loaded.path.clone();
        let password = loaded.password.clone();
        let subject = file_name(&path);
        let (job, after) = match op.clone() {
            Retry::Extract { dest, entries, smart } => {
                let job = jobs::spawn(JobKind::Extract, subject, move |ctx| {
                    origami_core::extract::extract(ctx, &path, &dest, &jobs::extract_opts(password, entries, smart))
                });
                (job, After::ShowExtracted)
            }
            Retry::OpenEntry(entry) => {
                let Some(rel) = origami_core::sanitize_rel_path(&entry) else { return };
                let dest = temp_dir_for_preview();
                let target = dest.join(&rel);
                let job = jobs::spawn(JobKind::Extract, subject, move |ctx| {
                    origami_core::extract::extract(ctx, &path, &dest, &jobs::extract_opts(password, vec![entry], false))
                });
                (job, After::OpenFile(target))
            }
            Retry::Test => {
                let job = jobs::spawn(JobKind::Test, subject, move |ctx| {
                    origami_core::extract::test_archive(ctx, &path, "gpui", password, origami_core::LazyPasswords::none())
                        .map(|_| String::new())
                });
                (job, After::TestPassed)
            }
            Retry::Open(_) => unreachable!(),
        };
        self.watch(job, after, Some(op), cx);
    }

    fn prompt_compress(&mut self, folders: bool, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: !folders,
            directories: folders,
            multiple: true,
            prompt: Some(t("prompt.pick_sources").into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                let _ = this.update(cx, |this, cx| this.compress(paths, "zip", cx));
            }
        })
        .detach();
    }

    pub fn compress(&mut self, sources: Vec<PathBuf>, format: &str, cx: &mut Context<Self>) {
        let Some(ext) = jobs::ext_for_format(format) else { return };
        let Some(dest) = jobs::default_create_dest(&sources, ext) else { return };
        let subject = file_name(&dest);
        let dest2 = dest.clone();
        let job = jobs::spawn(JobKind::Compress, subject, move |ctx| {
            jobs::run_create(ctx, &dest2, &sources, ext)
        });
        self.watch(job, After::ShowCreated(dest), None, cx);
    }

    /// 记录任务并定时刷新进度，结束后按 `after` 收尾。
    fn watch(&mut self, job: Job, after: After, retry: Option<Retry>, cx: &mut Context<Self>) {
        self.job = Some(job.clone());
        self.status = None;
        cx.notify();
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(80)).await;
            let result = job.snapshot().result;
            let finished = result.is_some();
            let alive = this
                .update(cx, |this, cx| {
                    if let Some(r) = result {
                        this.job = None;
                        this.finish(r, after.clone(), retry.clone(), cx);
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

    fn finish(&mut self, r: Result<String, JobError>, after: After, retry: Option<Retry>, cx: &mut Context<Self>) {
        match r {
            Ok(out) => {
                // 用户刚输入的密码确实有效（解压成功），记下供后续操作使用。
                self.password_wrong = false;
                match after {
                    After::ShowExtracted => {
                        let dir = PathBuf::from(&out);
                        self.status = Some(Status::Done {
                            text: format!("{} {}", t("status.extracted"), out),
                            reveal: Some(dir),
                        });
                    }
                    After::OpenFile(p) => cx.open_with_system(&p),
                    After::ShowCreated(p) => {
                        self.status = Some(Status::Done {
                            text: format!("{} {}", t("status.created"), p.display()),
                            reveal: Some(p),
                        });
                    }
                    After::TestPassed => {
                        self.status = Some(Status::Info(t("status.test_ok").into()));
                    }
                }
            }
            Err(JobError::PasswordRequired) if retry.is_some() => {
                self.password_wrong = self.loaded.as_ref().is_some_and(|l| l.password.is_some());
                if let Some(l) = &mut self.loaded {
                    l.password = None;
                }
                self.password_for = retry;
                self.focus_password = true;
            }
            Err(JobError::Cancelled) => self.status = Some(Status::Info(t("status.cancelled").into())),
            Err(e) => self.status = Some(Status::Error(format!("{}{}", t("status.failed"), e.message()))),
        }
        cx.notify();
    }

    fn submit_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pw = self.password_input.read(cx).value().to_string();
        if pw.is_empty() {
            return;
        }
        let Some(op) = self.password_for.take() else { return };
        self.password_input.update(cx, |s, cx| s.set_value("", window, cx));
        match op {
            Retry::Open(path) => self.open_path(path, Some(pw), cx),
            other => {
                if let Some(l) = &mut self.loaded {
                    l.password = Some(pw);
                }
                self.run(other, cx);
            }
        }
    }

    // ---------------- 渲染 ----------------

    fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let has = self.loaded.is_some();
        let busy = self.busy();
        h_flex()
            .gap_2()
            .p_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                Button::new("open")
                    .primary()
                    .small()
                    .label(t("toolbar.open"))
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, _, cx| this.prompt_open(cx))),
            )
            .child(
                Button::new("extract-here")
                    .small()
                    .label(t("toolbar.extract_here"))
                    .disabled(!has || busy)
                    .on_click(cx.listener(|this, _, _, cx| this.extract_here(cx))),
            )
            .child(
                Button::new("extract-all")
                    .small()
                    .label(t("toolbar.extract_all"))
                    .disabled(!has || busy)
                    .on_click(cx.listener(|this, _, _, cx| this.prompt_extract(false, cx))),
            )
            .child(
                Button::new("extract-selected")
                    .small()
                    .label(t("toolbar.extract_selected"))
                    .disabled(!has || busy || self.selected.is_empty())
                    .on_click(cx.listener(|this, _, _, cx| this.prompt_extract(true, cx))),
            )
            .child(
                Button::new("test")
                    .small()
                    .label(t("toolbar.test"))
                    .disabled(!has || busy)
                    .on_click(cx.listener(|this, _, _, cx| this.run(Retry::Test, cx))),
            )
            .child(div().flex_1())
            .child(
                Button::new("compress-files")
                    .small()
                    .label(t("toolbar.compress_files"))
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, _, cx| this.prompt_compress(false, cx))),
            )
            .child(
                Button::new("compress-folder")
                    .small()
                    .label(t("toolbar.compress_folder"))
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, _, cx| this.prompt_compress(true, cx))),
            )
    }

    fn render_header(&self, loaded: &Loaded, cx: &mut Context<Self>) -> impl IntoElement {
        let info = &loaded.info;
        let mut meta = format!(
            "{} · {} {} · {} / {}",
            info.format.to_uppercase(),
            info.entries.len(),
            t("header.entries"),
            human_size(info.total_size),
            human_size(info.total_compressed),
        );
        if info.has_encrypted {
            meta.push_str(" · ");
            meta.push_str(t("header.encrypted"));
        }
        if !self.selected.is_empty() {
            meta.push_str(&format!(" · {} {}", self.selected.len(), t("status.selected")));
        }
        let missing = info
            .volumes
            .as_ref()
            .filter(|v| !v.missing.is_empty())
            .map(|v| format!("{}{}", t("header.missing_volumes"), v.missing.join(", ")));
        v_flex()
            .px_3()
            .py_2()
            .gap_1()
            .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child(file_name(&loaded.path)))
            .child(div().text_sm().text_color(cx.theme().muted_foreground).child(meta))
            .children(missing.map(|m| div().text_sm().text_color(cx.theme().danger).child(m)))
    }

    fn render_password_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let title = if self.password_wrong { t("pw.wrong") } else { t("pw.title") };
        h_flex()
            .gap_2()
            .px_3()
            .py_2()
            .bg(cx.theme().muted)
            .border_b_1()
            .border_color(cx.theme().border)
            .child(div().text_sm().child(title))
            .child(div().w(px(280.)).child(Input::new(&self.password_input).small()))
            .child(
                Button::new("pw-ok")
                    .primary()
                    .small()
                    .label(t("pw.ok"))
                    .on_click(cx.listener(|this, _, window, cx| this.submit_password(window, cx))),
            )
    }

    fn render_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self.loaded.as_ref().map_or(0, |l| l.info.entries.len());
        let header = h_flex()
            .px_3()
            .py_1()
            .text_xs()
            .text_color(cx.theme().muted_foreground)
            .border_b_1()
            .border_color(cx.theme().border)
            .child(div().flex_1().child(t("col.name")))
            .child(div().w(px(100.)).text_right().child(t("col.size")))
            .child(div().w(px(100.)).text_right().child(t("col.packed")))
            .child(div().w(px(150.)).pl_4().child(t("col.modified")));
        v_flex().flex_1().min_h_0().child(header).child(
            uniform_list(
                "entries",
                count,
                cx.processor(|this, range: std::ops::Range<usize>, _window, cx| {
                    let Some(loaded) = &this.loaded else { return Vec::new() };
                    let theme = cx.theme();
                    let (sel_bg, hover_bg, muted) = (theme.primary.opacity(0.14), theme.muted, theme.muted_foreground);
                    range
                        .filter_map(|i| loaded.info.entries.get(i).map(|e| (i, e)))
                        .map(|(i, e)| {
                            let selected = this.selected.contains(&i);
                            let name = if e.is_dir { format!("{}/", e.path.trim_end_matches('/')) } else { e.path.clone() };
                            let lock = if e.encrypted { " 🔒" } else { "" };
                            let is_dir = e.is_dir;
                            let path = e.path.clone();
                            h_flex()
                                .id(("entry", i))
                                .w_full()
                                .px_3()
                                .h(px(26.))
                                .text_sm()
                                .when(selected, |d| d.bg(sel_bg))
                                .hover(|s| s.bg(hover_bg))
                                .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                                    if ev.click_count() >= 2 && !is_dir && !this.busy() {
                                        this.run(Retry::OpenEntry(path.clone()), cx);
                                        return;
                                    }
                                    let m = ev.modifiers();
                                    if !(m.control || m.platform) {
                                        let was = this.selected.contains(&i) && this.selected.len() == 1;
                                        this.selected.clear();
                                        if was {
                                            cx.notify();
                                            return;
                                        }
                                    }
                                    if !this.selected.remove(&i) {
                                        this.selected.insert(i);
                                    }
                                    cx.notify();
                                }))
                                .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(format!("{name}{lock}")))
                                .child(div().w(px(100.)).text_right().text_color(muted).child(if is_dir { String::new() } else { human_size(e.size) }))
                                .child(div().w(px(100.)).text_right().text_color(muted).child(if is_dir { String::new() } else { human_size(e.compressed) }))
                                .child(div().w(px(150.)).pl_4().text_color(muted).child(e.mtime.map(format_time).unwrap_or_default()))
                        })
                        .collect()
                }),
            )
            .flex_1(),
        )
    }

    fn render_empty(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let title = if let Some(p) = &self.loading {
            format!("{} {}", t("status.loading"), file_name(p))
        } else {
            t("empty.title").to_string()
        };
        v_flex()
            .flex_1()
            .items_center()
            .justify_center()
            .gap_2()
            .child(div().text_xl().font_weight(FontWeight::SEMIBOLD).child(title))
            .child(div().text_sm().text_color(cx.theme().muted_foreground).child(t("empty.hint")))
    }

    fn render_status(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if let Some(job) = &self.job {
            let snap = job.snapshot();
            let verb = match job.kind {
                JobKind::Extract => t("status.extracting"),
                JobKind::Compress => t("status.compressing"),
                JobKind::Test => t("status.testing"),
            };
            let cancelling = job.is_cancelling();
            return Some(
                v_flex()
                    .gap_1()
                    .px_3()
                    .py_2()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(
                        h_flex()
                            .gap_2()
                            .child(div().text_sm().child(format!("{verb} {} · {:.0}%", job.subject, snap.percent())))
                            .child(div().flex_1())
                            .child(
                                Button::new("cancel-job")
                                    .small()
                                    .label(t("btn.cancel"))
                                    .disabled(cancelling)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(j) = &this.job {
                                            j.cancel();
                                        }
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(ProgressBar::new("job-progress").value(snap.percent()))
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(snap.file),
                    )
                    .into_any_element(),
            );
        }
        let status = self.status.as_ref()?;
        let bar = h_flex().gap_2().px_3().py_2().border_t_1().border_color(cx.theme().border).text_sm();
        Some(match status {
            Status::Info(s) => bar.child(s.clone()).into_any_element(),
            Status::Error(s) => bar
                .child(div().flex_1().text_color(cx.theme().danger).child(s.clone()))
                .into_any_element(),
            Status::Done { text, reveal } => bar
                .child(div().flex_1().overflow_hidden().text_ellipsis().whitespace_nowrap().child(text.clone()))
                .children(reveal.clone().map(|p| {
                    Button::new("reveal")
                        .small()
                        .label(t("btn.reveal"))
                        .on_click(move |_, _, cx| cx.reveal_path(&p))
                }))
                .into_any_element(),
        })
    }
}

impl Render for OrigamiWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.focus_password) {
            self.password_input.update(cx, |s, cx| s.focus(window, cx));
        }
        let body = if let Some(loaded) = &self.loaded {
            v_flex()
                .flex_1()
                .min_h_0()
                .child(self.render_header(loaded, cx))
                .child(self.render_list(cx))
                .into_any_element()
        } else {
            self.render_empty(cx).into_any_element()
        };
        v_flex()
            .id("origami-root")
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| this.on_dropped(paths, cx)))
            .child(self.render_toolbar(cx))
            .children(self.password_for.is_some().then(|| self.render_password_bar(cx)))
            .child(body)
            .children(self.render_status(cx))
    }
}

pub fn file_name(p: &Path) -> String {
    p.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| p.display().to_string())
}

/// 双击条目时的临时解压目录（每次新建，互不覆盖）。
fn temp_dir_for_preview() -> PathBuf {
    use std::sync::atomic::{AtomicU32, Ordering};
    static N: AtomicU32 = AtomicU32::new(0);
    std::env::temp_dir()
        .join("origami-gpui")
        .join(format!("{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)))
}

/// 本机时区相对 UTC 的偏移（秒）。须在启动其他线程之前调用一次（Linux 上
/// `time` 只在单线程时才肯读本地时区），读不到就按 UTC 显示。
pub fn init_local_offset() {
    let secs = time::UtcOffset::current_local_offset().map(|o| o.whole_seconds() as i64).unwrap_or(0);
    let _ = LOCAL_OFFSET.set(secs);
}

static LOCAL_OFFSET: std::sync::OnceLock<i64> = std::sync::OnceLock::new();

/// Unix 时间戳 → 本地时间 "YYYY-MM-DD HH:MM"。
fn format_time(ts: i64) -> String {
    let ts = ts + LOCAL_OFFSET.get().copied().unwrap_or(0);
    let days = ts.div_euclid(86_400);
    let secs = ts.rem_euclid(86_400);
    let (h, m) = (secs / 3600, secs % 3600 / 60);
    // 公历换算（Howard Hinnant 的 civil_from_days）。
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(mo <= 2);
    format!("{y:04}-{mo:02}-{d:02} {h:02}:{m:02}")
}
