//! 解压遇到同名文件时的询问。解压线程停下来等回答（见 `jobs::Job::take_question`）。

use super::extract::ui;
use super::modal::{open_once, Answer, Modal};
use crate::i18n::{tr, tr_with};
use crate::icons::UiIcon;
use crate::jobs::human_size;
use crate::style::{tinted_border, BrandButton, ControlShape};
use crate::theme::palette;
use crate::views::browser::fmt_date;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use origami_core::extract::{Conflict, ConflictAction, ConflictReply};

struct ConflictDialog {
    conflict: Conflict,
    apply_to_all: bool,
}

impl EventEmitter<Answer<ConflictReply>> for ConflictDialog {}

impl ConflictDialog {
    /// 一侧文件的大小与时间。
    fn side(&self, label: String, size: Option<u64>, mtime: Option<i64>, cx: &App) -> Div {
        let p = palette(cx);
        v_flex()
            .flex_1()
            .min_w_0()
            .gap(px(4.))
            .px(px(12.))
            .py(px(10.))
            .rounded(px(12.))
            .border_1()
            .border_color(tinted_border(&p, 0.28))
            .bg(p.bg_elev.blend(p.accent_soft.opacity(0.42)))
            .child(ui::hint(label, cx))
            .child(div().font_weight(FontWeight::SEMIBOLD).child(size.map_or("—".into(), human_size)))
            .child(div().text_size(px(12.)).child(fmt_date(mtime)))
    }
}

impl Render for ConflictDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = &self.conflict;
        let name = crate::main_window::file_name(&c.path);
        let folder = c.path.parent().map(|p| p.display().to_string()).unwrap_or_default();
        let body = v_flex()
            .child(
                v_flex()
                    .gap(px(3.))
                    .child(div().line_height(relative(1.45)).child(tr_with("gpui.conflict.message", &[("name", name)])))
                    .child(ui::hint(folder, cx).truncate()),
            )
            .child(
                h_flex()
                    .gap(px(10.))
                    .child(self.side(tr("gpui.conflict.existing"), Some(c.existing_size), c.existing_mtime, cx))
                    .child(self.side(tr("gpui.conflict.incoming"), c.new_size, c.new_mtime, cx)),
            )
            .child(
                Checkbox::new("conflict-all")
                    .checked(self.apply_to_all)
                    .label(tr("gpui.conflict.applyAll"))
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.apply_to_all = *checked;
                        cx.notify();
                    })),
            );
        let choice = |id: &'static str, key: &str, action: ConflictAction| {
            Button::new(id).control().label(tr(key)).on_click(cx.listener(move |this, _, _, cx| {
                cx.emit(Answer(Some(ConflictReply { action, apply_to_all: this.apply_to_all })))
            }))
        };
        let skip = choice("conflict-skip", "gpui.conflict.skip", ConflictAction::Skip);
        let both = choice("conflict-both", "gpui.conflict.keepBoth", ConflictAction::Rename);
        let overwrite = choice("conflict-overwrite", "gpui.conflict.overwrite", ConflictAction::Overwrite);
        let footer = vec![
            Button::new("conflict-cancel")
                .control()
                .label(tr("gpui.conflict.cancel"))
                .on_click(cx.listener(|_, _, _, cx| cx.emit(Answer(None))))
                .into_any_element(),
            div().flex_1().into_any_element(),
            overwrite.danger_text(true, cx).into_any_element(),
            skip.into_any_element(),
            // 两边的内容都不会丢，作为默认建议。
            both.primary().brand(true, cx).into_any_element(),
        ];
        Modal::new(tr("gpui.conflict.title"), cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(Answer(None))))
            .icon(UiIcon::Layers)
            .render(body, footer, window, cx)
    }
}

/// 回调用户的选择；None 表示取消解压。
pub fn open(
    conflict: Conflict,
    on_result: impl Fn(Option<ConflictReply>, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let view = cx.new(|_| ConflictDialog { conflict, apply_to_all: false });
    open_once(view, px(480.), on_result, window, cx);
}
