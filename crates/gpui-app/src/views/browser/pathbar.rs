//! 路径栏（对应 Tauri 版 `PathBar.tsx`）：资源管理器式地址栏。
//!
//! 平时显示可点击的面包屑：“此电脑 › 盘符 › … › 归档所在文件夹 › 归档 › 包内目录…”。
//! 真实路径段点击后离开归档（`AppAction::NavigateFs`），归档段与包内段在包内跳目录。
//! 点击空白处切换为可编辑的完整路径，回车跳转（交给主窗口按真实路径处理），
//! Esc 或失焦取消。右侧附带“全选 / 反选”。

use super::{tree, ArchiveBrowser};
use crate::i18n::{tr, tr_with};
use crate::model::AppAction;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::Input;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, ActiveTheme, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// 面包屑的一段。
#[derive(Clone, Debug, PartialEq)]
enum Crumb {
    /// 真实文件系统目录（"" = 此电脑）。
    Fs(String),
    /// 包内目录（"" = 归档根）。
    Inner(String),
}

impl ArchiveBrowser {
    /// 地址栏完整路径：归档路径 + 包内子目录。
    fn full_path(&self) -> String {
        tree::full_path(&self.archive.path.to_string_lossy(), &self.cwd)
    }

    fn crumbs(&self) -> Vec<(String, Crumb)> {
        let (parent, name) = self.archive_parent();
        let mut list = vec![(tr("app.title.thisComputer"), Crumb::Fs(String::new()))];
        for (label, path) in tree::fs_crumbs(&parent) {
            list.push((label, Crumb::Fs(path)));
        }
        list.push((name, Crumb::Inner(String::new())));
        for (label, path) in tree::inner_crumbs(&self.cwd) {
            list.push((label, Crumb::Inner(path)));
        }
        list
    }

    fn on_crumb(&mut self, crumb: Crumb, window: &mut Window, cx: &mut Context<Self>) {
        match crumb {
            Crumb::Fs(path) => cx.emit(AppAction::NavigateFs(path)),
            Crumb::Inner(path) => self.enter_dir(path, window, cx),
        }
    }

    fn start_path_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let full = self.full_path();
        self.path_input.update(cx, |s, cx| s.set_value(full, window, cx));
        self.path_editing = true;
        self.focus_path_input = true;
        cx.notify();
    }

    /// 回车：路径有变化时交给主窗口跳转（真实目录或另一个归档由主窗口判断）。
    pub(super) fn commit_path(&mut self, cx: &mut Context<Self>) {
        let value = self.path_input.read(cx).value().trim().to_string();
        self.path_editing = false;
        if !value.is_empty() && value != self.full_path() {
            cx.emit(AppAction::NavigateFs(value));
        }
        cx.notify();
    }

    pub(super) fn render_pathbar(&self, cx: &Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let bar = h_flex()
            .id("pathbar")
            .flex_none()
            .mx(px(14.))
            .mb(px(10.))
            .px(px(10.))
            .min_h(px(40.))
            .gap(px(2.))
            .text_sm()
            .text_color(theme.muted_foreground)
            // `.breadcrumb`：bg-elev 90%、轻投影。
            .bg(crate::theme::palette(cx).bg_elev.opacity(0.9))
            .shadow(crate::style::soft_shadow(&crate::theme::palette(cx)))
            .border_1()
            .border_color(theme.border)
            .rounded(px(11.));

        if self.path_editing {
            return bar.py(px(3.)).child(div().flex_1().child(Input::new(&self.path_input).small()));
        }

        let crumbs = self.crumbs();
        let last = crumbs.len().saturating_sub(1);
        // 面包屑放不下时裁掉开头几段、保证末段（当前目录）可见：外层右对齐并裁剪溢出。
        let mut row = h_flex().flex_none().gap(px(2.));
        for (i, (label, crumb)) in crumbs.into_iter().enumerate() {
            if i > 0 {
                row = row.child(div().flex_none().opacity(0.5).child("›"));
            }
            let current = i == last;
            row = row.child(
                h_flex()
                    .id(("crumb", i))
                    .flex_none()
                    .gap_1()
                    .px_2()
                    .py(px(3.))
                    .rounded(px(6.))
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .hover(|s| s.bg(theme.list_hover).text_color(theme.foreground))
                    .when(current, |d| d.text_color(theme.foreground).font_weight(FontWeight::SEMIBOLD))
                    .when(i == 0, |d| d.child("💻"))
                    .child(label)
                    .on_click(cx.listener(move |this, _, window, cx| this.on_crumb(crumb.clone(), window, cx))),
            );
        }

        let hint = tr("gpui.browser.editPathHint");
        bar.child(h_flex().min_w_0().overflow_hidden().justify_end().child(row))
            .child(
                // 空白处：点击进入编辑态。
                div()
                    .id("pathspace")
                    .flex_1()
                    .min_w(px(24.))
                    .h(px(28.))
                    .cursor(CursorStyle::IBeam)
                    .tooltip(move |window, cx| Tooltip::new(hint.clone()).build(window, cx))
                    .on_click(cx.listener(|this, _, window, cx| this.start_path_edit(window, cx))),
            )
            .child(
                Button::new("select-all")
                    .ghost()
                    .xsmall()
                    .text_color(theme.muted_foreground)
                    .label(tr("gpui.browser.selectAll"))
                    .tooltip(tr_with("gpui.browser.selectAllTitle", &[("shortcut", super::shortcut("A"))]))
                    .on_click(cx.listener(|this, _, _, cx| this.select_all(cx))),
            )
            .child(
                Button::new("invert-selection")
                    .ghost()
                    .xsmall()
                    .text_color(theme.muted_foreground)
                    .label(tr("gpui.browser.invert"))
                    .on_click(cx.listener(|this, _, _, cx| this.invert_selection(cx))),
            )
    }
}
