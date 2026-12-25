//! 主窗口（Tauri 版 `App.tsx`）：自绘标题栏、三种视图（欢迎页 / 文件系统 / 归档浏览）
//! 之间的切换，以及所有业务流程——打开（含密码重试、换编码）、解压、压缩、增删、
//! 测试、预览、外部打开、拖入、最近打开。长任务显示模态进度层，结果用 toast 提示。
//!
//! 视图只发 `AppAction`，这里统一调引擎、管任务和密码。

use crate::dialogs;
use crate::i18n::{explain_error, tr, tr_count, tr_with};
use crate::icons::UiIcon;
use crate::jobs::{self, Job, JobError, JobKind};
use crate::model::{AppAction, LoadedArchive, ToastKind};
use crate::settings::AppSettings;
use crate::shell::actions::OpenSettings;
use crate::shell::assets::LOGO;
use crate::shell::progress::{render_task_card, TaskCard, Tone};
use crate::style::{ControlShape, DragsWindow};
use crate::theme::palette;
use crate::toast;
use crate::views::browser::ArchiveBrowser;
use crate::views::explorer::FileExplorer;
use crate::views::welcome::Welcome;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme, Disableable, Sizable, TitleBar};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use origami_core::Ctx;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// 正在运行、显示在进度层里的任务。
struct ActiveJob {
    job: Job,
    /// 进度层标题（“正在解压…”等）。
    title: String,
    icon: UiIcon,
}

pub struct OrigamiWindow {
    focus: FocusHandle,
    welcome: Entity<Welcome>,
    /// 文件系统视图；首次浏览时创建，之后保留（关闭归档后回到原目录）。
    explorer: Option<Entity<FileExplorer>>,
    /// 没有打开归档时是否显示文件系统视图（对应 Tauri 版 `fsListing != null`）。
    in_explorer: bool,
    browser: Option<Entity<ArchiveBrowser>>,
    /// 当前打开的归档（路径、列表、有效密码、编码）。
    archive: Option<LoadedArchive>,
    /// 文件名编码，换归档时沿用（同 Tauri 版）。
    encoding: String,
    /// 正在读取归档列表。
    loading: bool,
    /// 归档内当前目录（拖入添加文件的目标）。
    archive_cwd: String,
    /// 有外部文件正拖过窗口。
    drag_over: bool,
    job: Option<ActiveJob>,
    /// 上次设置到系统的窗口标题。
    window_title: String,
    /// 上次施加的窗口材质参数（材质、透明度、主题、深浅），变化时才重新施加。
    material_key: Option<(String, u8, String, bool)>,
    browser_sub: Option<Subscription>,
    /// 下一次渲染时把焦点交给文件浏览列表（进入 / 回到文件浏览时；有些入口拿不到 `window`）。
    focus_explorer: bool,
    _subs: Vec<Subscription>,
}

impl OrigamiWindow {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let welcome = cx.new(Welcome::new);
        let mut subs = vec![
            cx.subscribe_in(&welcome, window, |this, _, action: &AppAction, window, cx| {
                this.handle_action(action.clone(), window, cx)
            }),
            // 设置变化（材质、主题等）时重新施加窗口材质。
            cx.observe_global_in::<AppSettings>(window, |this, window, cx| this.sync_material(window, cx)),
            // 系统深浅色变化：设置为“跟随系统”时重新应用主题，并同步材质色调。
            cx.observe_window_appearance(window, |this, window, cx| {
                crate::theme::on_system_appearance_changed(cx);
                this.sync_material(window, cx);
            }),
        ];
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        // 点标题栏或空白处时焦点落在根元素上；转交给当前视图，否则列表的 ⌘F、方向键等会失效。
        subs.push(cx.on_focus(&focus, window, |this, window, cx| {
            if let Some(b) = &this.browser {
                b.focus_handle(cx).focus(window, cx);
            } else if let (true, Some(e)) = (this.in_explorer, &this.explorer) {
                e.focus_handle(cx).focus(window, cx);
            }
        }));
        subs.shrink_to_fit();
        let mut this = Self {
            focus,
            welcome,
            explorer: None,
            in_explorer: false,
            browser: None,
            archive: None,
            encoding: "auto".into(),
            loading: false,
            archive_cwd: String::new(),
            drag_over: false,
            job: None,
            window_title: String::new(),
            material_key: None,
            browser_sub: None,
            focus_explorer: false,
            _subs: subs,
        };
        this.sync_material(window, cx);
        this
    }

    // ---------------- 视图事件 ----------------

    fn handle_action(&mut self, action: AppAction, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            AppAction::PickArchive => self.pick_archive(window, cx),
            AppAction::OpenArchive(p) => self.open_archive(p, None, None, window, cx),
            AppAction::PickCompressFiles => self.pick_sources(false, window, cx),
            AppAction::PickCompressFolder => self.pick_sources(true, window, cx),
            AppAction::BrowseFs(path) => self.browse(path, window, cx),
            AppAction::OpenFile(p) => cx.open_with_system(&p),
            AppAction::Compress(paths) => self.open_create(paths, window, cx),
            AppAction::Extract(entries) => self.open_extract(entries, window, cx),
            AppAction::Test => self.run_test(None, window, cx),
            AppAction::Preview(entry) => {
                if let Some(a) = &self.archive {
                    crate::views::preview::open_preview(
                        a.path.clone(),
                        entry,
                        a.password.clone(),
                        a.encoding.clone(),
                        window,
                        cx,
                    );
                }
            }
            AppAction::OpenEntryExternal(entry) => self.open_external(entry, None, window, cx),
            AppAction::AddFiles { dir } => self.pick_files_to_add(dir, window, cx),
            AppAction::Remove(entries) => self.run_remove(entries, window, cx),
            AppAction::EncodingChanged(enc) => self.reopen_with_encoding(enc, window, cx),
            AppAction::NavigateFs(path) => {
                // 路径栏里手输的可能是文件：归档就打开，普通文件则进入它所在的目录。
                let p = PathBuf::from(&path);
                if !path.is_empty() && p.is_file() {
                    if jobs::is_archive_name(&p) || origami_core::detect_format(&p).is_ok() {
                        self.open_archive(p, None, None, window, cx);
                    } else {
                        let parent = p.parent().map(|d| d.to_string_lossy().to_string()).unwrap_or_default();
                        self.close_archive(cx);
                        self.browse(Some(parent), window, cx);
                    }
                    return;
                }
                self.close_archive(cx);
                self.browse(Some(path), window, cx);
            }
            AppAction::CwdChanged(cwd) => self.archive_cwd = cwd,
            AppAction::DragNeedsPassword => self.ask_password(window, cx, |this, pw, window, cx| {
                if let Some(a) = &mut this.archive {
                    a.password = Some(pw.clone());
                }
                if let Some(b) = &this.browser {
                    b.update(cx, |b, _| b.set_password(pw));
                }
                this.toast(ToastKind::Info, tr("app.info.dragPasswordSaved"), window, cx);
            }),
            AppAction::Toast(kind, text) => toast::push(window, cx, kind, text),
        }
    }

    fn toast(&self, kind: ToastKind, text: String, window: &mut Window, cx: &mut Context<Self>) {
        toast::push(window, cx, kind, text);
    }

    // ---------------- 打开 / 关闭 ----------------

    fn set_loading(&mut self, loading: bool, cx: &mut Context<Self>) {
        self.loading = loading;
        self.welcome.update(cx, |w, cx| {
            w.loading = loading;
            cx.notify();
        });
        if let Some(b) = &self.browser {
            b.update(cx, |b, cx| b.set_loading(loading, cx));
        }
        cx.notify();
    }

    /// 打开归档。`encoding` 为 None 时沿用当前编码。需要密码时弹出输入框并重试。
    pub fn open_archive(
        &mut self,
        path: PathBuf,
        password: Option<String>,
        encoding: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let enc = encoding.unwrap_or_else(|| self.encoding.clone());
        self.set_loading(true, cx);
        let task = cx.background_executor().spawn({
            let (path, password, enc) = (path.clone(), password.clone(), enc.clone());
            async move { origami_core::list::list(&path, &jobs::list_opts_with(password, &enc)) }
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.set_loading(false, cx);
                match result {
                    Ok(info) => this.show_archive(path, password, enc, info, window, cx),
                    Err(e) => match JobError::from_engine(e) {
                        JobError::PasswordRequired => {
                            let weak = cx.entity().downgrade();
                            dialogs::password_prompt::open(
                                move |pw, window, cx| {
                                    let (path, enc) = (path.clone(), enc.clone());
                                    let _ = weak.update(cx, |this, cx| match pw {
                                        Some(pw) => this.open_archive(path, Some(pw), Some(enc), window, cx),
                                        None => this.toast(
                                            ToastKind::Info,
                                            tr("app.info.encryptedOpenCancelled"),
                                            window,
                                            cx,
                                        ),
                                    });
                                },
                                window,
                                cx,
                            );
                        }
                        other => this.toast(
                            ToastKind::Error,
                            tr_with("app.error.open", &[("message", explain_error(&other.token()))]),
                            window,
                            cx,
                        ),
                    },
                }
            });
        })
        .detach();
    }

    fn show_archive(
        &mut self,
        path: PathBuf,
        password: Option<String>,
        encoding: String,
        info: origami_core::ArchiveInfo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let password = info.used_password.clone().or(password);
        let loaded = LoadedArchive { path: path.clone(), info, password, encoding: encoding.clone() };
        self.encoding = encoding;
        let same_archive = self.archive.as_ref().is_some_and(|a| a.path == path);
        self.archive = Some(loaded.clone());
        // 同一个归档重新读取（增删条目、换编码）：沿用浏览视图，保留目录、排序和搜索。
        if let (true, Some(browser)) = (same_archive, self.browser.clone()) {
            browser.update(cx, |b, cx| b.replace_archive(loaded, cx));
            self.archive_cwd = browser.read(cx).cwd();
            cx.notify();
            return;
        }
        self.archive_cwd.clear();
        // 换了归档才重建浏览视图。
        let browser = cx.new(|cx| ArchiveBrowser::new(loaded, window, cx));
        self.browser_sub = Some(cx.subscribe_in(&browser, window, |this, _, action: &AppAction, window, cx| {
            this.handle_action(action.clone(), window, cx)
        }));
        self.browser = Some(browser);
        AppSettings::update(cx, |s| s.push_recent(path));
        cx.notify();
    }

    fn reopen_with_encoding(&mut self, enc: String, window: &mut Window, cx: &mut Context<Self>) {
        self.encoding = enc.clone();
        if let Some(a) = &self.archive {
            let (path, pw) = (a.path.clone(), a.password.clone());
            self.open_archive(path, pw, Some(enc), window, cx);
        }
    }

    /// 重新读取当前归档（增删条目后）。
    fn reload_archive(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(a) = &self.archive {
            let (path, pw, enc) = (a.path.clone(), a.password.clone(), a.encoding.clone());
            self.open_archive(path, pw, Some(enc), window, cx);
        }
    }

    fn close_archive(&mut self, cx: &mut Context<Self>) {
        self.archive = None;
        self.browser = None;
        self.browser_sub = None;
        self.archive_cwd.clear();
        self.focus_explorer = self.in_explorer;
        cx.notify();
    }

    /// 进入 / 切换文件系统视图：None = 主目录，Some("") = 此电脑。
    fn browse(&mut self, path: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let explorer = match &self.explorer {
            Some(e) => e.clone(),
            None => {
                let e = cx.new(|cx| FileExplorer::new(window, cx));
                let sub = cx.subscribe_in(&e, window, |this, _, action: &AppAction, window, cx| {
                    this.handle_action(action.clone(), window, cx)
                });
                self._subs.push(sub);
                self.explorer = Some(e.clone());
                e
            }
        };
        explorer.update(cx, |e, cx| e.navigate(path, cx));
        self.in_explorer = true;
        self.focus_explorer = true;
        cx.notify();
    }

    fn go_home(&mut self, cx: &mut Context<Self>) {
        self.in_explorer = false;
        cx.notify();
    }

    /// 单个归档 → 打开；其他（普通文件 / 文件夹 / 多个文件）→ 新建压缩包。
    /// 扩展名看不出时按内容再确认一次（同 Tauri 版 `openOrCompress`）。
    pub fn open_or_compress(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        // 单实例转发来的打开请求可能在任务进行中到达，不能把正在处理的归档换掉。
        if self.busy() {
            toast::push(window, cx, ToastKind::Info, tr("gpui.app.busy"));
            return;
        }
        if paths.len() == 1 {
            let p = paths[0].clone();
            if jobs::is_archive_name(&p) {
                self.open_archive(p, None, None, window, cx);
                return;
            }
            let probe = cx.background_executor().spawn({
                let p = p.clone();
                async move { p.is_file() && origami_core::detect_format(&p).is_ok() }
            });
            cx.spawn_in(window, async move |this, cx| {
                let is_archive = probe.await;
                let _ = this.update_in(cx, |this, window, cx| {
                    if is_archive {
                        this.open_archive(p, None, None, window, cx);
                    } else {
                        this.open_create(paths, window, cx);
                    }
                });
            })
            .detach();
            return;
        }
        self.open_create(paths, window, cx);
    }

    // ---------------- 文件选择 ----------------

    fn pick_archive(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr("welcome.openArchive").into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                if let Some(p) = paths.into_iter().next() {
                    let _ = this.update_in(cx, |this, window, cx| this.open_archive(p, None, None, window, cx));
                }
            }
        })
        .detach();
    }

    fn pick_sources(&mut self, folder: bool, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: !folder,
            directories: folder,
            multiple: !folder,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                if !paths.is_empty() {
                    let _ = this.update_in(cx, |this, window, cx| this.open_create(paths, window, cx));
                }
            }
        })
        .detach();
    }

    fn pick_files_to_add(&mut self, dir: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.archive.is_none() {
            return;
        }
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(tr("app.dialog.addFiles").into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                if !paths.is_empty() {
                    let _ = this.update_in(cx, |this, window, cx| this.add_sources(paths, dir, window, cx));
                }
            }
        })
        .detach();
    }

    // ---------------- 任务 ----------------

    fn busy(&self) -> bool {
        self.job.is_some()
    }

    /// 启动一个后台任务并显示进度层；结束后关掉进度层再调 `on_done`。
    fn start_job(
        &mut self,
        kind: JobKind,
        title_key: &str,
        work: impl FnOnce(&Ctx) -> origami_core::Result<String> + Send + 'static,
        on_done: impl FnOnce(&mut Self, Result<String, JobError>, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // 进度层只挡鼠标，快捷键（如 Delete）仍可能在任务进行中再起一个任务；
        // 同时只允许一个，否则第一个结束时会把第二个的进度层和取消按钮一起清掉。
        if self.busy() {
            return;
        }
        let subject = self.archive.as_ref().map(|a| file_name(&a.path)).unwrap_or_default();
        let job = jobs::spawn(kind, subject, work);
        let icon = match kind {
            JobKind::Extract => UiIcon::Extract,
            JobKind::Compress => UiIcon::Archive,
            JobKind::Test => UiIcon::Verify,
        };
        self.job = Some(ActiveJob { job: job.clone(), title: tr(title_key), icon });
        cx.notify();
        cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(80)).await;
            if let Some(result) = job.snapshot().result {
                let _ = this.update_in(cx, move |this, window, cx| {
                    this.job = None;
                    on_done(this, result, window, cx);
                    cx.notify();
                });
                break;
            }
            if this.update(cx, |_, cx| cx.notify()).is_err() {
                break;
            }
        })
        .detach();
    }

    fn open_extract(&mut self, entries: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(a) = &self.archive else { return };
        let weak = cx.entity().downgrade();
        dialogs::extract::open(
            a.path.clone(),
            entries.len(),
            move |dest, smart, window, cx| {
                let entries = entries.clone();
                let _ = weak.update(cx, |this, cx| this.run_extract(dest, smart, entries, window, cx));
            },
            window,
            cx,
        );
    }

    fn run_extract(&mut self, dest: PathBuf, smart: bool, entries: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(a) = &self.archive else { return };
        let (path, password, encoding) = (a.path.clone(), a.password.clone(), a.encoding.clone());
        let open_after = AppSettings::get(cx).open_after_extract;
        let retry = (dest.clone(), entries.clone());
        self.start_job(
            JobKind::Extract,
            "app.status.extracting",
            move |ctx| {
                let opts = jobs::extract_opts_with(password.clone(), &encoding, entries, smart);
                let r = origami_core::extract::extract(ctx, &path, &dest, &opts);
                // 用户输入的密码解压成功：存进密码库，下次自动尝试（同 Tauri 版）。
                if r.is_ok() {
                    if let Some(pw) = &password {
                        crate::platform::passwords::save_in_background(pw.clone(), true);
                    }
                }
                r
            },
            move |this, result, window, cx| match result {
                Ok(out) => {
                    this.toast(ToastKind::Ok, tr("app.success.extracted"), window, cx);
                    if open_after && !out.is_empty() {
                        cx.open_with_system(Path::new(&out));
                    }
                }
                Err(JobError::PasswordRequired) => {
                    let (dest, entries) = retry;
                    this.ask_password(window, cx, move |this, pw, window, cx| {
                        if let Some(a) = &mut this.archive {
                            a.password = Some(pw);
                        }
                        this.run_extract(dest.clone(), smart, entries.clone(), window, cx);
                    });
                }
                Err(JobError::Cancelled) => this.toast(ToastKind::Info, tr("common.cancelled"), window, cx),
                Err(e) => this.toast(
                    ToastKind::Error,
                    tr_with("app.error.extract", &[("message", explain_error(&e.token()))]),
                    window,
                    cx,
                ),
            },
            window,
            cx,
        );
    }

    /// 弹密码框；用户确认后回调 `on_password`（取消则什么也不做）。
    fn ask_password(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        on_password: impl Fn(&mut Self, String, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let weak = cx.entity().downgrade();
        let on_password = std::rc::Rc::new(on_password);
        dialogs::password_prompt::open(
            move |pw, window, cx| {
                if let Some(pw) = pw {
                    let f = on_password.clone();
                    let _ = weak.update(cx, |this, cx| f(this, pw, window, cx));
                }
            },
            window,
            cx,
        );
    }

    fn open_create(&mut self, sources: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        if sources.is_empty() {
            return;
        }
        let level = AppSettings::get(cx).level;
        let weak = cx.entity().downgrade();
        dialogs::create::open(
            sources.clone(),
            level,
            move |choice, window, cx| {
                let sources = sources.clone();
                let _ = weak.update(cx, |this, cx| this.run_create(sources, choice, window, cx));
            },
            window,
            cx,
        );
    }

    fn run_create(
        &mut self,
        sources: Vec<PathBuf>,
        choice: dialogs::create::CreateChoice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let opts = origami_core::create::CreateOptions {
            job_id: "gpui".into(),
            format: choice.format.clone(),
            level: choice.level,
            threads: choice.threads as usize,
            method: choice.method.clone(),
            password: choice.password.clone().filter(|p| !p.is_empty()),
            volume_size: choice.volume_size,
            exclude_junk: AppSettings::get(cx).exclude_junk,
        };
        let dest = choice.dest.clone();
        self.start_job(
            JobKind::Compress,
            "app.status.compressing",
            move |ctx| jobs::run_create_with(ctx, &dest, &sources, &opts),
            |this, result, window, cx| match result {
                Ok(_) => {
                    this.toast(ToastKind::Ok, tr("app.success.compressed"), window, cx);
                    // 文件系统视图下刷新当前目录，让新建的压缩包立即出现。
                    if this.in_explorer {
                        if let Some(e) = &this.explorer {
                            e.update(cx, |e, cx| e.refresh(cx));
                        }
                    }
                }
                Err(JobError::Cancelled) => this.toast(ToastKind::Info, tr("common.cancelled"), window, cx),
                Err(e) => this.toast(
                    ToastKind::Error,
                    tr_with("app.error.compress", &[("message", explain_error(&e.token()))]),
                    window,
                    cx,
                ),
            },
            window,
            cx,
        );
    }

    /// 把真实路径添加进当前归档的 `dir` 目录。
    fn add_sources(&mut self, sources: Vec<PathBuf>, dir: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(a) = &self.archive else { return };
        // 把包自己拖进自己会无限套娃，直接剔除。
        let list: Vec<String> =
            sources.iter().filter(|s| **s != a.path).map(|s| s.to_string_lossy().to_string()).collect();
        if list.is_empty() {
            return;
        }
        let count = list.len() as u64;
        let (path, password, encoding) = (a.path.clone(), a.password.clone(), a.encoding.clone());
        self.start_job(
            JobKind::Compress,
            "app.status.adding",
            move |ctx| {
                origami_core::edit::add_files(ctx, &path, &list, &dir, &jobs::edit_opts(password, &encoding))
                    .map(|_| String::new())
            },
            move |this, result, window, cx| match result {
                Ok(_) => {
                    this.toast(ToastKind::Ok, tr_count("app.success.added", count, &[]), window, cx);
                    this.reload_archive(window, cx);
                }
                Err(JobError::Cancelled) => this.toast(ToastKind::Info, tr("common.cancelled"), window, cx),
                Err(e) => this.toast(
                    ToastKind::Error,
                    tr_with("app.error.add", &[("message", explain_error(&e.token()))]),
                    window,
                    cx,
                ),
            },
            window,
            cx,
        );
    }

    fn run_remove(&mut self, entries: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(a) = &self.archive else { return };
        if entries.is_empty() {
            return;
        }
        let count = entries.len() as u64;
        let (path, password, encoding) = (a.path.clone(), a.password.clone(), a.encoding.clone());
        self.start_job(
            JobKind::Compress,
            "app.status.removing",
            move |ctx| {
                origami_core::edit::remove_entries(ctx, &path, &entries, &jobs::edit_opts(password, &encoding))
                    .map(|_| String::new())
            },
            move |this, result, window, cx| match result {
                Ok(_) => {
                    this.toast(ToastKind::Ok, tr_count("app.success.removed", count, &[]), window, cx);
                    this.reload_archive(window, cx);
                }
                Err(JobError::Cancelled) => this.toast(ToastKind::Info, tr("common.cancelled"), window, cx),
                Err(e) => this.toast(
                    ToastKind::Error,
                    tr_with("app.error.remove", &[("message", explain_error(&e.token()))]),
                    window,
                    cx,
                ),
            },
            window,
            cx,
        );
    }

    fn run_test(&mut self, password: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(a) = &self.archive else { return };
        let path = a.path.clone();
        let password = password.or_else(|| a.password.clone());
        self.start_job(
            JobKind::Test,
            "app.status.verifying",
            move |ctx| {
                origami_core::extract::test_archive(ctx, &path, "gpui", password, jobs::lazy_passwords())
                    .map(|_| String::new())
            },
            |this, result, window, cx| match result {
                Ok(_) => this.toast(ToastKind::Ok, tr("app.success.verified"), window, cx),
                Err(JobError::PasswordRequired) => {
                    this.ask_password(window, cx, |this, pw, window, cx| {
                        if let Some(a) = &mut this.archive {
                            a.password = Some(pw.clone());
                        }
                        this.run_test(Some(pw), window, cx);
                    });
                }
                Err(JobError::Cancelled) => this.toast(ToastKind::Info, tr("common.cancelled"), window, cx),
                Err(e) => this.toast(
                    ToastKind::Error,
                    tr_with("app.error.verify", &[("message", explain_error(&e.token()))]),
                    window,
                    cx,
                ),
            },
            window,
            cx,
        );
    }

    /// 解压单个条目到缓存目录再交给系统默认程序（同 Tauri 版 `extract_entry_to_temp`）。
    /// 走 `start_job`：有进度层和取消，任务进行中不会再起第二个（连点两次不会并行解到同一目录）。
    fn open_external(&mut self, entry: String, password: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(a) = &self.archive else { return };
        let path = a.path.clone();
        let password = password.or_else(|| a.password.clone());
        let encoding = a.encoding.clone();
        let retry_entry = entry.clone();
        self.start_job(
            JobKind::Extract,
            "app.status.extracting",
            move |ctx| {
                extract_entry_to_temp(ctx, &path, &entry, password, &encoding).map(|p| p.to_string_lossy().into_owned())
            },
            move |this, result, window, cx| match result {
                Ok(file) => cx.open_with_system(Path::new(&file)),
                Err(JobError::PasswordRequired) => {
                    this.ask_password(window, cx, move |this, pw, window, cx| {
                        if let Some(a) = &mut this.archive {
                            a.password = Some(pw.clone());
                        }
                        this.open_external(retry_entry.clone(), Some(pw), window, cx);
                    });
                }
                Err(JobError::Cancelled) => {}
                Err(e) => this.toast(
                    ToastKind::Error,
                    tr_with("app.error.open", &[("message", explain_error(&e.token()))]),
                    window,
                    cx,
                ),
            },
            window,
            cx,
        );
    }

    fn cancel_job(&mut self, cx: &mut Context<Self>) {
        if let Some(j) = &self.job {
            j.job.cancel();
        }
        cx.notify();
    }

    // ---------------- 拖放 ----------------

    /// 拖入时是否添加到当前归档：已打开可编辑格式、且不是分卷。
    fn add_on_drop(&self) -> bool {
        self.archive
            .as_ref()
            .is_some_and(|a| jobs::is_editable_format(&a.info.format) && a.info.volumes.is_none())
    }

    fn set_drag_over(&mut self, over: bool, cx: &mut Context<Self>) {
        if self.drag_over != over {
            self.drag_over = over;
            self.welcome.update(cx, |w, cx| {
                w.drag_over = over;
                cx.notify();
            });
            cx.notify();
        }
    }

    fn handle_drop(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        self.set_drag_over(false, cx);
        if paths.is_empty() || self.busy() || self.loading {
            return;
        }
        if self.add_on_drop() {
            let dir = self.archive_cwd.clone();
            self.add_sources(paths, dir, window, cx);
        } else {
            self.open_or_compress(paths, window, cx);
        }
    }

    // ---------------- 窗口材质 ----------------

    fn sync_material(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let s = AppSettings::get(cx).clone();
        let key = (s.material.clone(), s.acrylic_opacity, s.theme.clone(), palette(cx).dark);
        if self.material_key.as_ref() == Some(&key) {
            return;
        }
        self.material_key = Some(key);
        // 背景外观与可调透明度的亚克力都由平台模块处理。
        crate::platform::material::apply(&s, window, cx);
        cx.notify();
    }

    /// 窗口底色的不透明度，各材质的取值见平台模块。
    fn surface_alpha(cx: &App) -> f32 {
        crate::platform::material::root_background_alpha(AppSettings::get(cx))
    }

    // ---------------- 渲染 ----------------

    fn title(&self, cx: &App) -> String {
        if let Some(a) = &self.archive {
            return format!("{} — {}", file_name(&a.path), a.info.format);
        }
        if self.in_explorer {
            if let Some(e) = &self.explorer {
                let p = e.read(cx).current_path();
                return if p.is_empty() { tr("app.title.thisComputer") } else { p };
            }
        }
        "Origami".into()
    }

    fn render_title_bar(&self, title: String, alpha: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        // 标题栏本身透明：底色由根节点画（含右上角光晕），有材质时同样透出材质。
        let _ = alpha;
        let bar = TitleBar::new()
            .h(crate::style::TITLE_BAR_HEIGHT)
            .bg(p.bg.opacity(0.0))
            // Tauri 版标题栏没有底边线。
            .border_color(p.border.opacity(0.0))
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .gap_2()
                    .pr_2()
                    .child(img(LOGO).size(px(25.)).rounded(px(7.)).flex_none())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.text)
                            .child(title),
                    )
                    .child(self.render_title_actions(cx)),
            );
        // macOS 上组件库自带的拖动不起作用，见 `platform::window_drag`；其他平台仍由 TitleBar 处理。
        div().flex_none().when(cfg!(target_os = "macos"), |d| d.drags_window()).child(bar)
    }

    /// 标题栏右侧的按钮组。
    ///
    /// TitleBar 把整条标题栏标成拖动区；Windows 的命中测试只要鼠标下有拖动区就返回
    /// HTCAPTION，按下会进入系统移动循环并吞掉松开，按钮永远收不到点击。
    /// 这里用 `occlude` 遮挡住下面的拖动区，按钮所在位置就不再被当作标题栏。
    fn render_title_actions(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let settings_tip = if cfg!(target_os = "macos") {
            tr("app.title.settingsShortcutMac")
        } else {
            tr("app.title.settingsShortcutOther")
        };
        // Button 渲染时会用自身尺寸覆盖图标尺寸（图标 = 按钮边长 × 0.75），直接给 Icon
        // 设尺寸不生效；这里按 16px 图标反推 `with_size`，再把外框定成 Tauri 版的 34×30。
        const ICON: f32 = 16.;
        let tool = |id: &'static str, icon: UiIcon, tip: String| {
            Button::new(id).ghost().icon(icon).with_size(px(ICON / 0.75)).w(px(34.)).h(px(30.)).rounded(px(8.)).tooltip(tip)
        };
        h_flex()
            .id("title-actions")
            .occlude()
            .flex_none()
            .h_full()
            .items_center()
            .gap(px(8.))
            .when(self.archive.is_some(), |d| {
                d.child(
                    Button::new("close-archive")
                        .ghost()
                        .control_small()
                        .icon(UiIcon::Close)
                        .label(tr("app.title.closeArchive"))
                        .disabled(self.busy())
                        .on_click(cx.listener(|this, _, _, cx| this.close_archive(cx))),
                )
            })
            .when(self.archive.is_none() && self.in_explorer, |d| {
                d.child(
                    Button::new("go-home")
                        .ghost()
                        .control_small()
                        .icon(UiIcon::Home)
                        .label(tr("app.title.home"))
                        .tooltip(tr("app.title.returnHome"))
                        .on_click(cx.listener(|this, _, _, cx| this.go_home(cx))),
                )
            })
            .child(
                tool("shell-integration", UiIcon::Integration, tr("app.title.shellIntegration"))
                    .on_click(|_, window, cx| dialogs::shell_integration::open(window, cx)),
            )
            .child(
                tool("file-assoc", UiIcon::Link, tr("app.title.fileAssociations"))
                    .on_click(|_, window, cx| dialogs::file_assoc::open(window, cx)),
            )
            .child(
                tool("password-manager", UiIcon::Key, tr("app.title.passwordManager"))
                    .on_click(|_, window, cx| dialogs::password_manager::open(window, cx)),
            )
            .child(
                tool("settings", UiIcon::Settings, settings_tip)
                    .on_click(|_, window, cx| dialogs::settings_dialog::open(window, cx)),
            )
    }

    fn render_drop_overlay(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let adding = self.add_on_drop();
        let text = if adding {
            let name = self.archive.as_ref().map(|a| file_name(&a.path)).unwrap_or_default();
            tr_with("app.drop.addTo", &[("name", name)])
        } else {
            tr("app.drop.compress")
        };
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .p(px(22.))
            .bg(p.accent_soft.opacity(0.55))
            .child(
                v_flex()
                    .items_center()
                    .gap(px(10.))
                    .max_w(relative(0.8))
                    .py(px(26.))
                    .px(px(34.))
                    .rounded(px(15.))
                    .border_2()
                    .border_dashed()
                    .border_color(p.accent)
                    .bg(p.bg_elev)
                    .shadow(crate::style::overlay_shadow(&p))
                    .text_color(p.accent_text)
                    .child(if adding { UiIcon::Add } else { UiIcon::FolderArchive }.icon().size(px(30.)))
                    .child(div().text_center().font_weight(FontWeight::SEMIBOLD).text_color(p.text).child(text)),
            )
    }

    fn render_progress(&self, job: &ActiveJob, cx: &mut Context<Self>) -> impl IntoElement {
        let cancelling = job.job.is_cancelling();
        let card = TaskCard {
            id: "job-progress".into(),
            icon: job.icon,
            tone: Tone::Running,
            eyebrow: tr("task.execute"),
            title: job.title.clone(),
            fraction: None,
            detail: String::new(),
            file: String::new(),
            button: Some(
                Button::new("cancel-job")
                    .control_small()
                    .label(tr("common.cancel"))
                    .disabled(cancelling)
                    .on_click(cx.listener(|this, _, _, cx| this.cancel_job(cx)))
                    .into_any_element(),
            ),
        }
        .with_snapshot(&job.job.snapshot());
        div()
            .id("progress-layer")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .p(px(24.))
            .bg(cx.theme().overlay)
            .occlude()
            .child(render_task_card(card, cx).w(px(480.)).max_w_full())
    }
}

impl Focusable for OrigamiWindow {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for OrigamiWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // 拖放已在别处结束（拖出窗口、取消）时收起拖入提示。
        if self.drag_over && !cx.has_active_drag() {
            self.drag_over = false;
            self.welcome.update(cx, |w, _| w.drag_over = false);
        }
        let title = self.title(cx);
        if title != self.window_title {
            window.set_window_title(&title);
            self.window_title = title.clone();
        }
        let p = palette(cx);
        // 全屏时窗口后面是黑底，半透明只会让界面发灰。
        let alpha = if window.is_fullscreen() { 1.0 } else { Self::surface_alpha(cx) };
        // 文件浏览的快捷键（Backspace、Enter、全选）要求列表有焦点。
        if std::mem::take(&mut self.focus_explorer) && self.browser.is_none() && self.in_explorer {
            if let Some(e) = &self.explorer {
                e.focus_handle(cx).focus(window, cx);
            }
        }

        let body: AnyElement = if let Some(b) = &self.browser {
            b.clone().into_any_element()
        } else if self.in_explorer {
            match &self.explorer {
                Some(e) => e.clone().into_any_element(),
                None => self.welcome.clone().into_any_element(),
            }
        } else {
            self.welcome.clone().into_any_element()
        };
        // 欢迎页自带拖放区，这里的拖入提示只覆盖归档 / 文件系统视图。
        let show_drop = self.drag_over && (self.archive.is_some() || self.in_explorer);

        v_flex()
            .id("origami-root")
            .key_context("OrigamiWindow")
            .track_focus(&self.focus)
            .size_full()
            .relative()
            .bg(p.bg.opacity(alpha))
            .text_color(p.text)
            .font_family(cx.theme().font_family.clone())
            .on_action(cx.listener(|_, _: &OpenSettings, window, cx| dialogs::settings_dialog::open(window, cx)))
            .on_drag_move(cx.listener(|this, _: &DragMoveEvent<ExternalPaths>, _, cx| this.set_drag_over(true, cx)))
            .on_file_drop_exit(cx.listener(|this, _: &FileDropEvent, _, cx| this.set_drag_over(false, cx)))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                this.handle_drop(paths.paths().to_vec(), window, cx)
            }))
            .child(crate::style::corner_glow(&p))
            .child(self.render_title_bar(title, alpha, cx))
            .child(div().flex_1().min_h_0().w_full().child(body))
            .when(show_drop, |d| d.child(self.render_drop_overlay(cx)))
            .when_some(self.job.as_ref(), |d, job| d.child(self.render_progress(job, cx)))
    }
}

// ---------------- 工具函数 ----------------

pub fn file_name(p: &Path) -> String {
    p.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| p.display().to_string())
}

/// 单个条目解压到 `cache_dir()/open/<哈希>/` 并返回完整路径（同 Tauri 版 `extract_entry_to_temp`）。
fn extract_entry_to_temp(
    ctx: &Ctx,
    archive: &Path,
    entry: &str,
    password: Option<String>,
    encoding: &str,
) -> origami_core::Result<PathBuf> {
    use std::hash::{Hash, Hasher};
    let missing = || origami_core::Error::Other(anyhow::anyhow!("{entry}"));
    let mut h = std::collections::hash_map::DefaultHasher::new();
    archive.hash(&mut h);
    entry.hash(&mut h);
    let dest = crate::paths::cache_dir().join("open").join(format!("{:016x}", h.finish()));
    std::fs::create_dir_all(&dest).map_err(|e| origami_core::Error::Other(e.into()))?;
    let opts = jobs::extract_opts_with(password, encoding, vec![entry.to_string()], false);
    origami_core::extract::extract(ctx, archive, &dest, &opts)?;
    let out = dest.join(origami_core::sanitize_rel_path(entry).ok_or_else(missing)?);
    if out.exists() {
        Ok(out)
    } else {
        Err(missing())
    }
}

/// 本机时区相对 UTC 的偏移（秒）。须在启动其他线程之前调用一次（Linux 上
/// `time` 只在单线程时才肯读本地时区），读不到就按 UTC 显示。
pub fn init_local_offset() {
    let secs = time::UtcOffset::current_local_offset().map(|o| o.whole_seconds() as i64).unwrap_or(0);
    let _ = LOCAL_OFFSET.set(secs);
}

static LOCAL_OFFSET: std::sync::OnceLock<i64> = std::sync::OnceLock::new();

/// 某一时刻的本地时区偏移。能按日期取（含夏令时）就按日期取；macOS / Linux 上进程已多线程时
/// `time` 拒绝读取，退回启动时（单线程阶段）由 [`init_local_offset`] 取到的偏移。
pub fn local_offset_at(ts: i64) -> time::UtcOffset {
    time::OffsetDateTime::from_unix_timestamp(ts)
        .ok()
        .and_then(|utc| time::UtcOffset::local_offset_at(utc).ok())
        .unwrap_or_else(|| {
            let secs = LOCAL_OFFSET.get().copied().unwrap_or(0);
            time::UtcOffset::from_whole_seconds(secs as i32).unwrap_or(time::UtcOffset::UTC)
        })
}
