//! Origami 的 GPUI 原生界面。
//!
//! 启动方式与 Tauri 版的 `cli.rs` 一致：
//! - `origami-gpui [路径…]`：打开主窗口；单个归档直接打开，其他（普通文件 / 文件夹 /
//!   多个文件）进入新建压缩包（同 Tauri 版 `openOrCompress`）；
//! - `origami-gpui --extract=smart|here|folder <归档…>`：只显示快捷任务小窗，完成后退出；
//! - `origami-gpui --compress=zip|7z|tar|tar.gz|… <文件…>`：同上，压缩成一个归档；
//! - `--extract=ask` / `--compress=ask`（或不带值的 `--extract` / `--compress`）：
//!   弹出独立的解压 / 压缩设置窗口；
//! - 也接受 `origami://create|extract?format=…&mode=…&p=<base64url 路径>` 深链。

// 发布版不弹控制台窗口。
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod ask;
mod dialogs;
mod i18n;
mod jobs;
mod main_window;
mod mini;
mod model;
mod paths;
mod platform;
mod settings;
mod shell;
mod theme;
mod toast;
mod views;

use ask::AskTask;
use gpui_kit::component::TitleBar;
use gpui_kit::*;
use main_window::OrigamiWindow;
use mini::{MiniWindow, QuickTask};
use std::path::PathBuf;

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
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(size(px(760.), px(480.))),
        titlebar: Some(titlebar),
        app_id: Some("dev.vela.origami".into()),
        ..TitleBar::window_options()
    };
    gpui_kit::open_window(options, cx, move |window, cx| {
        cx.new(|cx| {
            let mut view = OrigamiWindow::new(window, cx);
            if !paths.is_empty() {
                view.open_or_compress(paths, window, cx);
            }
            view
        })
    })
    .detach_and_log_err(cx);
}

fn open_mini_window(tasks: Vec<QuickTask>, cx: &mut App) {
    // 同 Tauri 版：480×190，按界面缩放放大。
    let scale = settings::AppSettings::get(cx).scale;
    let bounds = Bounds::centered(None, size(px(480. * scale), px(190. * scale)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some("Origami".into()),
            appears_transparent: true,
            traffic_light_position: None,
        }),
        is_resizable: false,
        is_minimizable: true,
        app_id: Some("dev.vela.origami".into()),
        ..Default::default()
    };
    gpui_kit::open_window(options, cx, move |window, cx| {
        cx.new(|cx| {
            let mut view = MiniWindow::new(tasks, cx);
            view.observe_appearance(window, cx);
            // 铺满整窗的卡片：Win11 描边染成卡片色并保持圆角（同 Tauri 版迷你窗）。
            platform::material::set_border_color(theme::palette(cx).bg_elev, window);
            view
        })
    })
    .detach_and_log_err(cx);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let launch = parse_args(&args);
    main_window::init_local_offset();
    gpui_kit::application()
        .with_assets(shell::assets::AppAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            shell::actions::init(cx);
            // 读设置并应用语言 / 主题 / 字体 / 缩放。
            settings::AppSettings::init(cx);
            // 最后一个窗口关闭后退出（Windows 上 GPUI 默认不会自己退出）。
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            match launch {
                Launch::Main(paths) => open_main_window_with(paths, cx),
                Launch::Quick(tasks) => open_mini_window(tasks, cx),
                Launch::Ask(AskLaunch::Extract(p)) => ask::open_ask_window(AskTask::Extract(p), cx),
                Launch::Ask(AskLaunch::Compress(p)) => ask::open_ask_window(AskTask::Compress(p), cx),
            }
            cx.activate(true);
        });
}

#[cfg(test)]
mod tests {
    use super::{parse_args, parse_deep_link, AskLaunch, Launch, QuickTask};
    use std::path::PathBuf;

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
