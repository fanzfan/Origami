//! 确认框：一段说明、可选的几行名称，和若干按钮。覆盖、删除、放弃修改等不可撤销的操作前使用。

use super::extract::ui;
use super::modal::{open_once, Answer, Modal};
use crate::icons::UiIcon;
use crate::style::{BrandButton, ControlShape};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// 名称最多列出几行，其余合并成一行“另有 N 项”。
const MAX_ITEMS: usize = 6;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Primary,
    /// 会丢失内容的操作。
    Danger,
}

pub struct Confirm {
    pub title: String,
    pub icon: UiIcon,
    pub message: String,
    pub items: Vec<String>,
    /// 取消按钮的文字；它和 Esc、右上角关闭都回调 None。
    pub cancel: String,
    /// 其余按钮，回调其下标。
    pub buttons: Vec<(String, Tone)>,
}

impl EventEmitter<Answer<usize>> for Confirm {}

impl Render for Confirm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = crate::theme::palette(cx);
        let more = self.items.len().saturating_sub(MAX_ITEMS);
        let body = v_flex()
            .child(div().line_height(relative(1.5)).child(self.message.clone()))
            .when(!self.items.is_empty(), |d| {
                d.child(
                    v_flex()
                        .gap(px(4.))
                        .px(px(12.))
                        .py(px(10.))
                        .rounded(px(10.))
                        .bg(p.accent_soft.opacity(0.5))
                        .text_size(px(12.))
                        .children(self.items.iter().take(MAX_ITEMS).map(|n| div().truncate().child(n.clone())))
                        .when(more > 0, |d| {
                            d.child(ui::hint(crate::i18n::tr_count("gpui.confirm.more", more as u64, &[]), cx))
                        }),
                )
            });
        let mut footer = vec![Button::new("confirm-cancel")
            .control()
            .label(self.cancel.clone())
            .on_click(cx.listener(|_, _, _, cx| cx.emit(Answer(None))))
            .into_any_element()];
        for (i, (label, tone)) in self.buttons.iter().enumerate() {
            let b = Button::new(("confirm", i))
                .control()
                .label(label.clone())
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(Answer(Some(i)))));
            footer.push(match tone {
                Tone::Primary => b.primary().brand(true, cx).into_any_element(),
                Tone::Danger => b.danger_text(true, cx).into_any_element(),
            });
        }
        Modal::new(self.title.clone(), cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(Answer(None))))
            .icon(self.icon)
            .render(body, footer, window, cx)
    }
}

/// 回调按钮下标；取消时为 None。
pub fn open(
    confirm: Confirm,
    on_result: impl Fn(Option<usize>, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let view = cx.new(|_| confirm);
    open_once(view, px(460.), on_result, window, cx);
}
