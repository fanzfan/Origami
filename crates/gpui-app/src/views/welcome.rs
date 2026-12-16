//! 欢迎页（Tauri 版 `Welcome.tsx`）：打开归档、浏览文件、压缩文件 / 文件夹、最近打开、拖放提示。
//! 负责人：shell 模块。操作通过 `cx.emit(AppAction::…)` 交给主窗口。
//!
//! `loading` / `drag_over` 由主窗口设置；最近打开列表直接读 `AppSettings`。

use crate::i18n::tr;
use crate::model::AppAction;
use crate::settings::AppSettings;
use crate::shell::assets::LOGO;
use crate::style::{surface_shadow, tinted_border, BrandButton, ControlShape};
use crate::theme::palette;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::{h_flex, v_flex, Disableable, Icon, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::path::PathBuf;

pub struct Welcome {
    pub loading: bool,
    pub drag_over: bool,
    scroll: ScrollHandle,
}

impl EventEmitter<AppAction> for Welcome {}

impl Welcome {
    pub fn new(_cx: &mut Context<Self>) -> Self {
        Self { loading: false, drag_over: false, scroll: ScrollHandle::new() }
    }

    fn render_card(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let loading = self.loading;
        let brand = h_flex()
            .gap_4()
            .child(img(LOGO).size(px(64.)).rounded(px(16.)).flex_none())
            .child(
                div()
                    .text_size(px(26.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(p.text)
                    .child("Origami"),
            );

        let actions = h_flex()
            .flex_wrap()
            .justify_center()
            .gap(px(9.))
            .child(
                Button::new("welcome-open")
                    .primary()
                    .icon(Icon::new(IconName::Archive))
                    .label(tr("welcome.openArchive"))
                    .disabled(loading)
                    .control()
                    .brand(!loading, cx)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(AppAction::PickArchive))),
            )
            .child(
                Button::new("welcome-browse")
                    .outline()
                    .icon(Icon::new(IconName::FolderOpen))
                    .label(tr("welcome.browseFiles"))
                    .disabled(loading)
                    .control()
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(AppAction::BrowseFs(None)))),
            )
            .child(
                Button::new("welcome-compress-files")
                    .outline()
                    .icon(Icon::new(IconName::FileArchive))
                    .label(tr("welcome.compressFiles"))
                    .disabled(loading)
                    .control()
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(AppAction::PickCompressFiles))),
            )
            .child(
                Button::new("welcome-compress-folder")
                    .outline()
                    .icon(Icon::new(IconName::FolderArchive))
                    .label(tr("welcome.compressFolder"))
                    .disabled(loading)
                    .control()
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(AppAction::PickCompressFolder))),
            );

        let over = self.drag_over;
        let dropzone = v_flex()
            .w_full()
            .items_center()
            .gap(px(9.))
            .py(px(24.))
            .px(px(26.))
            .rounded(px(13.))
            .border_1()
            .border_dashed()
            .when(over, |d| {
                d.border_color(p.accent)
                    .bg(p.accent_soft)
                    .shadow(vec![BoxShadow::new(px(0.), px(0.), p.accent.opacity(0.10)).spread_radius(px(4.))])
            })
            .when(!over, |d| {
                d.border_color(p.border.blend(p.accent.opacity(0.38))).bg(p.accent_soft.opacity(0.48))
            })
            .child(div().text_color(p.accent_text).child(Icon::new(IconName::Archive).with_size(px(26.))))
            .child(
                div()
                    .text_color(p.text_dim)
                    .text_center()
                    .child(if loading { tr("welcome.reading") } else { tr("welcome.dropHint") }),
            )
            .child(actions);

        v_flex()
            .w_full()
            .max_w(px(680.))
            .p(px(26.))
            .gap(px(20.))
            .rounded(px(18.))
            .border_1()
            .border_color(tinted_border(&p, 0.22))
            .bg(p.bg_elev.opacity(0.94))
            .shadow(surface_shadow(&p))
            .child(brand)
            .child(dropzone)
    }

    fn render_recent(&self, recent: Vec<PathBuf>, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        v_flex()
            .w_full()
            .max_w(px(680.))
            .p(px(10.))
            .rounded(px(14.))
            .border_1()
            .border_color(p.border.opacity(0.72))
            .bg(p.bg_elev.opacity(0.76))
            .child(
                div()
                    .mx(px(8.))
                    .mt(px(2.))
                    .mb(px(7.))
                    .text_size(rems(0.8))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text_dim)
                    .child(tr("welcome.recent")),
            )
            .children(recent.into_iter().enumerate().map(|(i, path)| {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| path.display().to_string());
                let full = path.display().to_string();
                h_flex()
                    .id(("recent", i))
                    .w_full()
                    .gap(px(10.))
                    .px(px(10.))
                    .py(px(8.))
                    .rounded(px(9.))
                    .cursor_pointer()
                    .hover(|s| s.bg(p.bg_hover))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.loading {
                            cx.emit(AppAction::OpenArchive(path.clone()));
                        }
                    }))
                    .child(div().text_color(p.accent_text).child(Icon::new(IconName::Archive).with_size(px(17.))))
                    .child(div().flex_1().min_w_0().truncate().text_color(p.text).child(name))
                    .child(
                        div()
                            .max_w(relative(0.45))
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis_start()
                            .text_size(rems(0.8))
                            .text_color(p.text_dim)
                            .child(full),
                    )
            }))
    }
}

impl Render for Welcome {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let recent = AppSettings::get(cx).recent.clone();
        div().id("welcome-scroll").size_full().overflow_y_scroll().track_scroll(&self.scroll).child(
            v_flex()
                .min_h_full()
                .w_full()
                .items_center()
                .justify_center()
                .gap(px(18.))
                .pt(px(28.))
                .pb(px(34.))
                .px(px(36.))
                .child(self.render_card(cx))
                .when(!recent.is_empty(), |d| d.child(self.render_recent(recent, cx))),
        )
    }
}
