//! 系统集成：右键菜单安装 / 移除（Tauri 版 `ShellIntegration`）。负责人：platform 模块。
//!
//! Windows 写 HKCU 经典右键菜单（命令行指向当前运行的 exe）；macOS 安装 Finder 快速操作。
//! 安装状态检测与安装 / 移除都在后台线程进行。

use crate::i18n::{tr, tr_with};
use crate::model::ToastKind;
use crate::platform::{run_bg, shell_menu};
use crate::toast;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme, Disableable, WindowExt};
use gpui_kit::*;
use crate::dialogs::modal::Modal;
use crate::style::{BrandButton, ControlShape};

pub fn open(window: &mut Window, cx: &mut App) {
    let view = cx.new(|_| ShellIntegration { installed: None, busy: false });
    view.update(cx, |v, cx| v.check(window, cx));
    window.open_dialog(cx, move |dialog, _, cx| {
        crate::style::dialog_frame(dialog, cx).w(px(480.)).child(view.clone())
    });
}

/// “资源管理器” / “Finder”。
fn where_name() -> String {
    if cfg!(target_os = "windows") {
        tr("gpui.shell.whereExplorer")
    } else {
        tr("gpui.shell.whereFinder")
    }
}

pub struct ShellIntegration {
    /// None = 检查中。
    installed: Option<bool>,
    busy: bool,
}

impl ShellIntegration {
    fn check(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        run_bg(window, cx, shell_menu::installed, |this, installed, _, cx| {
            this.installed = Some(installed);
            cx.notify();
        });
    }

    fn set_installed(&mut self, install: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.busy = true;
        cx.notify();
        run_bg(
            window,
            cx,
            move || if install { shell_menu::install() } else { shell_menu::uninstall() },
            move |this, r, window, cx| {
                this.busy = false;
                let w = where_name();
                match r {
                    Ok(()) => {
                        this.installed = Some(install);
                        let key = if install { "gpui.shell.installedToast" } else { "gpui.shell.removedToast" };
                        toast::push(window, cx, ToastKind::Ok, tr_with(key, &[("where", w)]));
                    }
                    Err(e) => {
                        let key = if install { "gpui.shell.installFailed" } else { "gpui.shell.removeFailed" };
                        toast::push(window, cx, ToastKind::Error, tr_with(key, &[("message", format!("{e:#}"))]));
                    }
                }
                cx.notify();
            },
        );
    }
}

/// 列表项：前面一个圆点，与 Tauri 版的 `<ul>` 观感一致。
fn bullet(text: String, cx: &App) -> impl IntoElement {
    h_flex()
        .items_start()
        .gap_2()
        .pl_2()
        .child(div().text_color(cx.theme().muted_foreground).child("•"))
        .child(div().flex_1().child(text))
}

impl Render for ShellIntegration {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let supported = shell_menu::supported();
        let w = where_name();
        let status = match self.installed {
            None => tr("gpui.shell.statusChecking"),
            Some(true) => tr("gpui.shell.statusInstalled"),
            Some(false) => tr("gpui.shell.statusNotInstalled"),
        };
        let mut note = tr_with("gpui.shell.status", &[("status", status)]);
        if !supported {
            note.push(' ');
            note.push_str(&tr("gpui.shell.unsupported"));
        } else if cfg!(target_os = "windows") {
            note.push(' ');
            note.push_str(&tr("gpui.shell.windowsHint"));
        } else {
            note.push(' ');
            note.push_str(&tr("gpui.shell.macHint"));
        }
        let action = if self.installed == Some(true) {
            Button::new("shell-uninstall")
                .control()
                .label(tr("gpui.shell.uninstall"))
                .loading(self.busy)
                .disabled(self.busy)
                .on_click(cx.listener(|this, _, window, cx| this.set_installed(false, window, cx)))
        } else {
            Button::new("shell-install")
                .primary()
                .control()
                .label(tr("gpui.shell.install"))
                .loading(self.busy)
                .disabled(self.busy || self.installed.is_none() || !supported)
                .brand(!(self.busy || self.installed.is_none() || !supported), cx)
                .on_click(cx.listener(|this, _, window, cx| this.set_installed(true, window, cx)))
        };
        let body = v_flex()
            .child(div().child(tr_with("gpui.shell.intro", &[("where", w)])))
            .child(
                v_flex()
                    .gap_1()
                    .child(bullet(tr("gpui.shell.compressZip"), cx))
                    .child(bullet(tr("gpui.shell.compress7z"), cx))
                    .child(bullet(tr("gpui.shell.compressAsk"), cx)),
            )
            .child(div().child(tr("gpui.shell.extractIntro")))
            .child(
                v_flex()
                    .gap_1()
                    .child(bullet(tr("gpui.shell.extractHere"), cx))
                    .child(bullet(tr("gpui.shell.extractFolder"), cx))
                    .child(bullet(tr("gpui.shell.extractAsk"), cx)),
            )
            .child(div().text_size(px(12.)).text_color(muted).child(note));
        let close = Button::new("shell-close")
            .control()
            .label(tr("common.close"))
            .on_click(|_, window, cx| window.close_dialog(cx));
        Modal::new(tr_with("gpui.shell.title", &[("where", where_name())]), |_, window, cx| window.close_dialog(cx)).render(
            body,
            vec![close.into_any_element(), action.into_any_element()],
            window,
            cx,
        )
    }
}
