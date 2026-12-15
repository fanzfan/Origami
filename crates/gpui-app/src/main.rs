//! Origami 的 GPUI 原生界面（初版）。
//!
//! 启动方式与 Tauri 版的 `cli.rs` 一致：
//! - `origami-gpui [归档]`：打开主窗口（可带一个归档直接打开）；
//! - `origami-gpui --extract=smart|here|folder <归档…>`：只显示进度小窗，完成后退出；
//! - `origami-gpui --compress=zip|7z|tar|tar.gz|… <文件…>`：同上，压缩成一个归档。
//! `ask` 模式（弹设置窗）尚未实现，退回为打开主窗口。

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
mod theme;
mod toast;
mod views;

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::*;
use main_window::OrigamiWindow;
use mini::{MiniWindow, QuickTask};
use std::path::PathBuf;

/// 命令行解析结果。
#[derive(Debug, PartialEq)]
enum Launch {
    Main(Option<PathBuf>),
    Quick(Vec<QuickTask>),
}

impl PartialEq for QuickTask {
    fn eq(&self, other: &Self) -> bool {
        format!("{self:?}") == format!("{other:?}")
    }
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
        } else if !a.starts_with("--") {
            paths.push(PathBuf::from(a));
        }
    }
    if paths.is_empty() {
        return Launch::Main(None);
    }
    // 优先级同 Tauri 版：--extract > --compress > 打开。
    if let Some(mode) = extract.filter(|m| matches!(m.as_str(), "smart" | "here" | "folder")) {
        return Launch::Quick(
            paths.into_iter().map(|path| QuickTask::Extract { mode: mode.clone(), path }).collect(),
        );
    }
    if let Some(f) = format.filter(|f| jobs::ext_for_format(f).is_some()) {
        return Launch::Quick(vec![QuickTask::Compress { format: f, sources: paths }]);
    }
    Launch::Main(paths.into_iter().next())
}

/// 打开主窗口；`path` 有值时直接打开该归档。
pub fn open_main_window(path: Option<PathBuf>, cx: &mut App) {
    let bounds = Bounds::centered(None, size(px(980.), px(660.)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions { title: Some(i18n::t("app.title").into()), ..Default::default() }),
        app_id: Some("dev.vela.origami".into()),
        ..Default::default()
    };
    gpui_kit::open_window(options, cx, move |window, cx| {
        cx.new(|cx| {
            let mut view = OrigamiWindow::new(window, cx);
            if let Some(p) = path {
                view.open_path(p, None, cx);
            }
            view
        })
    })
    .detach_and_log_err(cx);
}

fn open_mini_window(tasks: Vec<QuickTask>, cx: &mut App) {
    let bounds = Bounds::centered(None, size(px(440.), px(150.)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions { title: Some(i18n::t("app.title").into()), ..Default::default() }),
        is_resizable: false,
        is_minimizable: true,
        app_id: Some("dev.vela.origami".into()),
        ..Default::default()
    };
    gpui_kit::open_window(options, cx, move |_, cx| cx.new(|cx| MiniWindow::new(tasks, cx)))
        .detach_and_log_err(cx);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let launch = parse_args(&args);
    main_window::init_local_offset();
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            Theme::change(ThemeMode::Light, None, cx);
            settings::AppSettings::init(cx);
            // 最后一个窗口关闭后退出（Windows 上 GPUI 默认不会自己退出）。
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            match launch {
                Launch::Main(path) => open_main_window(path, cx),
                Launch::Quick(tasks) => open_mini_window(tasks, cx),
            }
            cx.activate(true);
        });
}

#[cfg(test)]
mod tests {
    use super::{parse_args, Launch, QuickTask};

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn parses_launch_modes() {
        assert_eq!(parse_args(&[]), Launch::Main(None));
        assert_eq!(parse_args(&args(&["a.zip"])), Launch::Main(Some("a.zip".into())));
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
        // ask 模式尚未实现，退回为打开主窗口。
        assert_eq!(parse_args(&args(&["--extract=ask", "a.zip"])), Launch::Main(Some("a.zip".into())));
    }
}
