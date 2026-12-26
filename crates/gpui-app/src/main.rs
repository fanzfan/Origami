//! Origami 的 GPUI 原生界面。
//!
//! 启动方式与 Tauri 版的 `cli.rs` 一致：
//! - `origami-gpui [路径…]`：打开主窗口；单个归档直接打开，其他（普通文件 / 文件夹 /
//!   多个文件）进入新建压缩包（同 Tauri 版 `openOrCompress`）；
//! - `origami-gpui --extract=smart|here|folder <归档…>`：只显示快捷任务小窗，完成后退出；
//! - `origami-gpui --compress=zip|7z|tar|tar.gz|… <文件…>`：同上，压缩成一个归档；
//! - `--extract=ask` / `--compress=ask`（或不带值的 `--extract` / `--compress`）：
//!   弹出独立的解压 / 压缩设置窗口；
//! - macOS 上访达的打开请求和深链不走命令行，见 `open_urls.rs`；
//! - 也接受 `origami://create|extract?format=…&mode=…&p=<base64url 路径>` 深链。

// 发布版不弹控制台窗口。
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod ask;
mod dialogs;
mod i18n;
mod icons;
mod instance;
mod jobs;
mod main_window;
mod mini;
mod model;
mod open_urls;
mod opened;
mod paths;
mod platform;
mod settings;
mod shell;
mod style;
mod theme;
mod toast;
mod views;

use ask::AskTask;
use gpui_kit::component::TitleBar;
use gpui_kit::*;
use main_window::OrigamiWindow;
use mini::{MiniWindow, QuickTask};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// 命令行解析结果。
#[derive(Debug, PartialEq)]
enum Launch {
    /// 打开主窗口，并按 openOrCompress 处理这些路径（可为空）。
    Main(Vec<PathBuf>),
    /// 快捷任务小窗。
    Quick(Vec<QuickTask>),
    /// 需要用户设置的解压 / 压缩（独立 ask 窗口）。
    Ask(AskLaunch),
}

/// `AskTask` 不实现 PartialEq（不归本模块），这里用自己的形状便于测试。
#[derive(Debug, PartialEq)]
enum AskLaunch {
    Extract(Vec<PathBuf>),
    Compress(Vec<PathBuf>),
}

/// 解析 `origami://create|extract?…` 深链：返回 (是否解压, format 或 mode, 路径)。
fn parse_deep_link(s: &str) -> Option<(bool, String, Vec<PathBuf>)> {
    use base64::Engine;
    let rest = s.strip_prefix("origami://")?;
    let (host, query) = rest.split_once('?').unwrap_or((rest, ""));
    let host = host.trim_end_matches('/');
    if host != "create" && host != "extract" {
        return None;
    }
    let mut value = String::from("ask");
    let mut paths = Vec::new();
    for pair in query.split('&') {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        match k {
            "format" if host == "create" => value = v.to_string(),
            "mode" if host == "extract" => value = v.to_string(),
            "p" => {
                if let Ok(bytes) = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(v.trim_end_matches('=')) {
                    if let Ok(s) = String::from_utf8(bytes) {
                        paths.push(PathBuf::from(s));
                    }
                }
            }
            _ => {}
        }
    }
    (!paths.is_empty()).then_some((host == "extract", value, paths))
}

fn parse_args(args: &[String]) -> Launch {
    let mut format: Option<String> = None;
    let mut extract: Option<String> = None;
    let mut paths: Vec<PathBuf> = Vec::new();
    for a in args {
        if let Some(rest) = a.strip_prefix("--compress=") {
            format = Some(rest.to_string());
        } else if a == "--compress" {
            format = Some("ask".into());
        } else if let Some(rest) = a.strip_prefix("--extract=") {
            extract = Some(rest.to_string());
        } else if a == "--extract" {
            extract = Some("ask".into());
        } else if a.starts_with("origami://") {
            if let Some((is_extract, value, p)) = parse_deep_link(a) {
                if is_extract {
                    extract = Some(value);
                } else {
                    format = Some(value);
                }
                paths.extend(p);
            }
        } else if !a.starts_with("--") {
            paths.push(PathBuf::from(a));
        }
    }
    if paths.is_empty() {
        return Launch::Main(Vec::new());
    }
    // 优先级同 Tauri 版：--extract > --compress > 打开。
    if let Some(mode) = extract {
        return match mode.as_str() {
            "ask" => Launch::Ask(AskLaunch::Extract(paths)),
            "smart" | "here" | "folder" => {
                Launch::Quick(paths.into_iter().map(|path| QuickTask::Extract { mode: mode.clone(), path }).collect())
            }
            _ => Launch::Main(paths),
        };
    }
    if let Some(f) = format {
        if f == "ask" {
            return Launch::Ask(AskLaunch::Compress(paths));
        }
        if jobs::ext_for_format(&f).is_some() {
            return Launch::Quick(vec![QuickTask::Compress { format: f, sources: paths }]);
        }
    }
    Launch::Main(paths)
}

/// 打开主窗口；`path` 有值时直接打开该归档。
pub fn open_main_window(path: Option<PathBuf>, cx: &mut App) {
    open_main_window_with(path.into_iter().collect(), cx);
}

/// 打开主窗口，并按 Tauri 版 `openOrCompress` 的规则处理这些路径：
/// 单个归档 → 打开；其他 → 新建压缩包对话框。
pub fn open_main_window_with(paths: Vec<PathBuf>, cx: &mut App) {
    let bounds = Bounds::centered(None, size(px(1080.), px(720.)), cx);
    let mut titlebar = TitleBar::title_bar_options();
    titlebar.title = Some("Origami".into());
    // 红绿灯在加高后的标题栏里垂直居中（按钮高约 16px）。
    titlebar.traffic_light_position = Some(point(px(14.), (style::TITLE_BAR_HEIGHT - px(16.)) / 2.));
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(size(px(760.), px(480.))),
        titlebar: Some(titlebar),
        app_id: Some("dev.vela.origami".into()),
        ..TitleBar::window_options()
    };
    open_tracked_window(options, cx, move |window, cx| {
        let view = cx.new(|cx| {
            let mut view = OrigamiWindow::new(window, cx);
            if !paths.is_empty() {
                view.open_or_compress(paths, window, cx);
            }
            view
        });
        let weak = view.downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            weak.update(cx, |v, cx| v.should_close(window, cx)).unwrap_or(true)
        });
        cx.default_global::<Dispatcher>().main = Some((window.window_handle(), view.downgrade()));
        view
    });
}

fn open_mini_window(tasks: Vec<QuickTask>, cx: &mut App) {
    let scale = settings::AppSettings::get(cx).scale;
    let (w, h) = mini::SIZE;
    let bounds = Bounds::centered(None, size(px(w * scale), px(h * scale)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some("Origami".into()),
            appears_transparent: true,
            traffic_light_position: None,
        }),
        app_owns_titlebar_drag: true,
        is_resizable: false,
        is_minimizable: true,
        app_id: Some("dev.vela.origami".into()),
        ..Default::default()
    };
    open_tracked_window(options, cx, move |window, cx| {
        let view = cx.new(|cx| {
            let mut view = MiniWindow::new(tasks, window, cx);
            view.observe_appearance(window, cx);
            // macOS：小窗是一张卡片，不显示红绿灯（其他平台为空操作）。
            crate::platform::hide_native_titlebar(window);
            // 铺满整窗的卡片：Win11 描边染成卡片色并保持圆角（同 Tauri 版迷你窗）。
            platform::material::set_border_color(theme::palette(cx).bg_elev, window);
            view
        });
        let weak = view.downgrade();
        window.on_window_should_close(cx, move |_, cx| weak.update(cx, |v, _| v.should_close()).unwrap_or(true));
        cx.default_global::<Dispatcher>().mini = Some(view.downgrade());
        view
    });
}

/// 快捷任务、ask 请求的合并。资源管理器多选后用右键菜单时，每个文件各起一个进程，
/// 参数陆续转发过来；同类请求要合并成一个任务，否则会压出好几个归档。
///
/// 每来一个请求就重新等 `QUIET`，机器慢、文件多时也能等齐；从第一个请求算起
/// 最多等 `MAX`，免得一直不开始。
#[derive(Clone, Copy)]
struct BatchClock {
    first: Instant,
    last: Instant,
}

impl BatchClock {
    const QUIET: Duration = Duration::from_millis(350);
    const MAX: Duration = Duration::from_secs(5);

    fn new(now: Instant) -> Self {
        Self { first: now, last: now }
    }

    /// 还要等多久才开始处理；None 表示现在就处理。
    fn remaining(&self, now: Instant) -> Option<Duration> {
        let due = (self.last + Self::QUIET).min(self.first + Self::MAX);
        due.checked_duration_since(now).filter(|d| !d.is_zero())
    }
}

/// 主实例的启动请求调度（本进程的命令行和其他进程转发来的参数都走这里）。
#[derive(Default)]
struct Dispatcher {
    /// 等待合并的快捷任务 / ask 请求。
    batch: Vec<Launch>,
    /// 有请求在等待合并时为 Some。
    batch_clock: Option<BatchClock>,
    main: Option<(AnyWindowHandle, WeakEntity<OrigamiWindow>)>,
    mini: Option<WeakEntity<MiniWindow>>,
    /// 其他进程转发来的参数（单实例）。
    inbox: Option<instance::Inbox>,
    /// macOS 以 URL 形式交来的打开请求。
    opened: open_urls::OpenUrls,
    /// 已经请求打开、但还没出现在 `cx.windows()` 里的窗口数。
    opening: usize,
    /// 已安排稍后重新判断是否退出（等后台保存密码）。
    quit_retry_scheduled: bool,
}

impl Global for Dispatcher {}

/// 合并一批请求：同格式的快捷压缩并成一个归档（源去重、保持顺序），快捷解压依次排队；
/// ask 的压缩源并成一个窗口，ask 的解压归档并成一个队列。
fn merge_batch(batch: Vec<Launch>) -> (Vec<QuickTask>, Vec<PathBuf>, Vec<PathBuf>) {
    fn push_unique(into: &mut Vec<PathBuf>, from: Vec<PathBuf>) {
        for p in from {
            if !into.contains(&p) {
                into.push(p);
            }
        }
    }
    let mut compress: Vec<(String, Vec<PathBuf>)> = Vec::new();
    let mut extract: Vec<QuickTask> = Vec::new();
    let (mut ask_extract, mut ask_compress) = (Vec::new(), Vec::new());
    for launch in batch {
        match launch {
            Launch::Quick(tasks) => {
                for task in tasks {
                    match task {
                        QuickTask::Compress { format, sources } => {
                            match compress.iter_mut().find(|(f, _)| *f == format) {
                                Some((_, all)) => push_unique(all, sources),
                                None => {
                                    let mut all = Vec::new();
                                    push_unique(&mut all, sources);
                                    compress.push((format, all));
                                }
                            }
                        }
                        t @ QuickTask::Extract { .. } => {
                            if !extract.contains(&t) {
                                extract.push(t);
                            }
                        }
                    }
                }
            }
            Launch::Ask(AskLaunch::Extract(p)) => push_unique(&mut ask_extract, p),
            Launch::Ask(AskLaunch::Compress(p)) => push_unique(&mut ask_compress, p),
            Launch::Main(_) => {}
        }
    }
    let mut quick: Vec<QuickTask> =
        compress.into_iter().map(|(format, sources)| QuickTask::Compress { format, sources }).collect();
    quick.extend(extract);
    (quick, ask_extract, ask_compress)
}

fn dispatch(launch: Launch, cx: &mut App) {
    match launch {
        Launch::Main(paths) => open_in_main(paths, cx),
        other => {
            let d = cx.default_global::<Dispatcher>();
            d.batch.push(other);
            let now = Instant::now();
            if let Some(clock) = &mut d.batch_clock {
                clock.last = now;
                return;
            }
            d.batch_clock = Some(BatchClock::new(now));
            cx.spawn(async move |cx: &mut AsyncApp| {
                while let Some(wait) = cx.update(|cx| {
                    cx.default_global::<Dispatcher>().batch_clock.and_then(|c| c.remaining(Instant::now()))
                }) {
                    cx.background_executor().timer(wait).await;
                }
                cx.update(flush_batch);
            })
            .detach();
        }
    }
}

fn flush_batch(cx: &mut App) {
    let d = cx.default_global::<Dispatcher>();
    d.batch_clock = None;
    let batch = std::mem::take(&mut d.batch);
    let mini = d.mini.clone();
    let (quick, ask_extract, ask_compress) = merge_batch(batch);
    if !quick.is_empty() {
        // 小窗还在跑：接到它的队列后面；已结束（或在报错 / 收尾）就另开一个。
        let queued = mini
            .and_then(|m| m.update(cx, |m, cx| m.enqueue(quick.clone(), cx)).ok())
            .unwrap_or(false);
        if !queued {
            open_mini_window(quick, cx);
        }
    }
    if !ask_extract.is_empty() {
        ask::open_ask_window(AskTask::Extract(ask_extract), cx);
    }
    if !ask_compress.is_empty() {
        ask::open_ask_window(AskTask::Compress(ask_compress), cx);
    }
    cx.activate(true);
}

/// 打开窗口并计入 [`Dispatcher::opening`]。`gpui_kit::open_window` 是异步的，窗口真正
/// 建好之前 `cx.windows()` 里还没有它；这时另一个窗口关闭，不能当成“最后一个窗口”而退出。
pub fn open_tracked_window<V: Render>(
    options: WindowOptions,
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V> + 'static,
) {
    cx.default_global::<Dispatcher>().opening += 1;
    let task = gpui_kit::open_window(options, cx, build);
    cx.spawn(async move |cx: &mut AsyncApp| {
        let result = task.await;
        cx.update(|cx| {
            let d = cx.default_global::<Dispatcher>();
            d.opening = d.opening.saturating_sub(1);
            if let Err(e) = result {
                eprintln!("打开窗口失败：{e:#}");
                quit_if_idle(cx);
            }
        });
    })
    .detach();
}

/// 处理其他进程转发来的参数，以及 macOS 交来的打开请求。
fn drain_inbox(cx: &mut App) {
    let d = cx.default_global::<Dispatcher>();
    let mut got = d.inbox.as_ref().map(|i| i.take()).unwrap_or_default();
    got.extend(d.opened.take());
    got.iter().for_each(|args| dispatch(parse_args(args), cx));
}

/// 没有窗口、也没有待处理的请求时退出。
///
/// 退出前先让单实例停止应答，并把已应答但还没处理的转发参数取出来处理：次实例收到
/// 应答就退出了，这些参数若随本进程一起丢掉，用户的操作就没了。
fn quit_if_idle(cx: &mut App) {
    if !cx.windows().is_empty() {
        return;
    }
    let d = cx.default_global::<Dispatcher>();
    // 合并窗口内的请求、正在打开的窗口，稍后都会有窗口出现。
    if d.batch_clock.is_some() || d.opening > 0 {
        return;
    }
    // 任务线程正在收尾（清理写了一半的文件），或密码还在后台保存（可能在等钥匙串授权）：
    // 稍后再看。这期间本进程仍是主实例，
    // 转发来的请求照常处理。
    if jobs::any_running() || crate::platform::passwords::saves_in_flight() {
        if !std::mem::replace(&mut d.quit_retry_scheduled, true) {
            cx.spawn(async move |cx: &mut AsyncApp| {
                cx.background_executor().timer(Duration::from_millis(100)).await;
                cx.update(|cx| {
                    cx.default_global::<Dispatcher>().quit_retry_scheduled = false;
                    quit_if_idle(cx);
                });
            })
            .detach();
        }
        return;
    }
    let mut pending = d.opened.take();
    // 还有打开请求就不退出，单实例也继续应答。
    if pending.is_empty() {
        pending = d.inbox.as_ref().map(|i| i.begin_shutdown()).unwrap_or_default();
    }
    if pending.is_empty() {
        cx.quit();
        return;
    }
    pending.iter().for_each(|args| dispatch(parse_args(args), cx));
}

/// 菜单里的“退出”（⌘Q）：关掉所有窗口，其余交给 [`quit_if_idle`]，正在后台保存的密码会先存完。
/// 主窗口有任务或没写回的修改时会先问用户；其他窗口的任务随窗口关闭而取消。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn request_quit(cx: &mut App) {
    cx.defer(|cx| {
        let main = cx.default_global::<Dispatcher>().main.clone();
        for w in cx.windows() {
            let view = main.as_ref().filter(|(h, _)| *h == w).and_then(|(_, v)| v.upgrade());
            let _ = w.update(cx, |_, window, cx| match view {
                Some(view) => view.update(cx, |view, cx| view.request_close(window, cx)),
                None => window.remove_window(),
            });
        }
        cx.defer(quit_if_idle);
    });
}

/// 已经有窗口，或马上会有。
#[cfg(target_os = "macos")]
fn has_or_expects_window(cx: &mut App) -> bool {
    if !cx.windows().is_empty() {
        return true;
    }
    let d = cx.default_global::<Dispatcher>();
    d.batch_clock.is_some() || d.opening > 0
}

/// macOS 不带参数启动时，稍等一下系统的打开请求再决定要不要显示主窗口：
/// 双击文件或点 Finder 菜单引起的冷启动，命令行也是空的，请求随后才以 URL 送到。
#[cfg(target_os = "macos")]
fn open_main_unless_urls_arrive(cx: &mut App) {
    const GRACE: Duration = Duration::from_millis(200);
    drain_inbox(cx);
    if has_or_expects_window(cx) {
        return;
    }
    cx.spawn(async move |cx: &mut AsyncApp| {
        cx.background_executor().timer(GRACE).await;
        cx.update(|cx| {
            drain_inbox(cx);
            if !has_or_expects_window(cx) {
                dispatch(Launch::Main(Vec::new()), cx);
            }
        });
    })
    .detach();
}

/// 打开请求：主窗口已在就交给它并提到前面，否则新开一个。
fn open_in_main(paths: Vec<PathBuf>, cx: &mut App) {
    if let Some((handle, view)) = cx.default_global::<Dispatcher>().main.clone() {
        let shown = handle
            .update(cx, |_, window, cx| {
                let Some(view) = view.upgrade() else { return false };
                if !paths.is_empty() {
                    view.update(cx, |view, cx| view.open_or_compress(paths.clone(), window, cx));
                }
                window.activate_window();
                true
            })
            .unwrap_or(false);
        if shown {
            cx.activate(true);
            return;
        }
    }
    open_main_window_with(paths, cx);
    cx.activate(true);
}

fn main() {
    // 必须在起任何线程（包括单实例的监听线程）之前读本地时区。
    main_window::init_local_offset();
    let args: Vec<String> = std::env::args().skip(1).collect();
    // 已有实例在运行：把参数交给它，本进程直接退出。
    let inbox = match instance::acquire(&args) {
        instance::Role::Forwarded => return,
        instance::Role::Primary(inbox) => inbox,
    };
    let launch = parse_args(&args);
    let app = gpui_kit::application().with_assets(shell::assets::AppAssets);
    let opened = open_urls::OpenUrls::default();
    #[cfg(target_os = "macos")]
    {
        let queue = opened.clone();
        app.on_open_urls(move |urls| queue.push(urls));
        // 没有可见窗口时点 Dock 图标。
        app.on_reopen(|cx| {
            // 主窗口正在打开时不要再开一个。
            if !cx.windows().is_empty() || !has_or_expects_window(cx) {
                open_in_main(Vec::new(), cx);
            }
        });
    }
    app.run(move |cx| {
        gpui_kit::init(cx);
        shell::actions::init(cx);
        // 读设置并应用语言 / 主题 / 字体 / 缩放。
        settings::AppSettings::init(cx);
        #[cfg(target_os = "macos")]
        shell::menu::init(cx);
        opened::clean_leftovers();
        let d = cx.default_global::<Dispatcher>();
        d.inbox = Some(inbox);
        d.opened = opened;
        // 何时退出由 `quit_if_idle` 决定：GPUI 默认在非 macOS 上最后一个窗口关闭就立即退出，
        // 不管还有没有已应答的转发、合并中的请求或正在打开的窗口。
        cx.set_quit_mode(QuitMode::Explicit);
        cx.on_window_closed(|cx, _| quit_if_idle(cx)).detach();
        #[cfg(target_os = "macos")]
        if launch == Launch::Main(Vec::new()) {
            open_main_unless_urls_arrive(cx);
        } else {
            dispatch(launch, cx);
        }
        #[cfg(not(target_os = "macos"))]
        dispatch(launch, cx);
        cx.activate(true);
        // 其他进程转发来的参数（单实例）。
        cx.spawn(async move |cx: &mut AsyncApp| loop {
            cx.background_executor().timer(Duration::from_millis(100)).await;
            cx.update(drain_inbox);
        })
        .detach();
    });
}

#[cfg(test)]
mod tests {
    use super::{merge_batch, parse_args, parse_deep_link, AskLaunch, BatchClock, Launch, QuickTask};
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parses_launch_modes() {
        assert_eq!(parse_args(&[]), Launch::Main(vec![]));
        assert_eq!(parse_args(&args(&["a.zip"])), Launch::Main(vec!["a.zip".into()]));
        assert_eq!(parse_args(&args(&["a", "b"])), Launch::Main(vec!["a".into(), "b".into()]));
        assert_eq!(
            parse_args(&args(&["--extract=smart", "a.zip", "b.7z"])),
            Launch::Quick(vec![
                QuickTask::Extract { mode: "smart".into(), path: "a.zip".into() },
                QuickTask::Extract { mode: "smart".into(), path: "b.7z".into() },
            ])
        );
        assert_eq!(
            parse_args(&args(&["--compress=7z", "x", "y"])),
            Launch::Quick(vec![QuickTask::Compress { format: "7z".into(), sources: vec!["x".into(), "y".into()] }])
        );
        assert_eq!(parse_args(&args(&["--extract=ask", "a.zip"])), Launch::Ask(AskLaunch::Extract(vec!["a.zip".into()])));
        assert_eq!(parse_args(&args(&["--extract", "a.zip"])), Launch::Ask(AskLaunch::Extract(vec!["a.zip".into()])));
        assert_eq!(parse_args(&args(&["--compress=ask", "x"])), Launch::Ask(AskLaunch::Compress(vec!["x".into()])));
        // 没有路径时只打开主窗口。
        assert_eq!(parse_args(&args(&["--extract=smart"])), Launch::Main(vec![]));
    }

    #[test]
    fn merges_forwarded_requests() {
        // 多选后右键「压缩为 zip」：每个文件一个进程，合并成一个归档。
        let batch = ["a", "b", "a"]
            .iter()
            .map(|p| parse_args(&args(&["--compress=zip", p])))
            .chain([
                parse_args(&args(&["--compress=7z", "c"])),
                parse_args(&args(&["--extract=smart", "x.zip"])),
                parse_args(&args(&["--extract=smart", "x.zip"])),
                parse_args(&args(&["--compress=ask", "d"])),
                parse_args(&args(&["--compress=ask", "e"])),
                parse_args(&args(&["--extract=ask", "y.zip"])),
            ])
            .collect();
        let (quick, ask_extract, ask_compress) = merge_batch(batch);
        assert_eq!(
            quick,
            vec![
                QuickTask::Compress { format: "zip".into(), sources: vec!["a".into(), "b".into()] },
                QuickTask::Compress { format: "7z".into(), sources: vec!["c".into()] },
                QuickTask::Extract { mode: "smart".into(), path: "x.zip".into() },
            ]
        );
        assert_eq!(ask_extract, vec![PathBuf::from("y.zip")]);
        assert_eq!(ask_compress, vec![PathBuf::from("d"), PathBuf::from("e")]);
    }

    #[test]
    fn batch_waits_for_stragglers_up_to_a_limit() {
        let start = Instant::now();
        let ms = |n: u64| start + Duration::from_millis(n);
        let mut clock = BatchClock::new(start);
        assert_eq!(clock.remaining(start), Some(BatchClock::QUIET));
        // 后来的请求让等待重新计时。
        clock.last = ms(300);
        assert_eq!(clock.remaining(ms(400)), Some(Duration::from_millis(250)));
        assert_eq!(clock.remaining(ms(650)), None);
        // 请求一直来也不会无限等下去。
        clock.last = start + BatchClock::MAX;
        assert_eq!(clock.remaining(start + BatchClock::MAX), None);
    }

    #[test]
    fn parses_deep_links() {
        use base64::Engine;
        let p = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode("C:\\数据\\a.zip");
        let link = format!("origami://extract?mode=folder&p={p}");
        assert_eq!(
            parse_deep_link(&link),
            Some((true, "folder".to_string(), vec![PathBuf::from("C:\\数据\\a.zip")]))
        );
        assert_eq!(
            parse_args(&args(&[&format!("origami://create?format=zip&p={p}")])),
            Launch::Quick(vec![QuickTask::Compress { format: "zip".into(), sources: vec!["C:\\数据\\a.zip".into()] }])
        );
        assert_eq!(parse_deep_link("origami://other?p=x"), None);
    }
}
