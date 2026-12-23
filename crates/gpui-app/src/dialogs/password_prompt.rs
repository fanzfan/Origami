//! 输入密码（Tauri 版 `PasswordPrompt`）。负责人：dialogs 模块。
//!
//! 掩码输入（可切换显示）、回车确认、Esc / 取消回调 `None`，打开时自动聚焦输入框。
//! 勾选“保存到密码管理器”时确认即写入密码库（同 Tauri 版 `api.pwAdd`）。


use super::extract::ui;
use crate::i18n::tr;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::{v_flex, Disableable, WindowExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use crate::dialogs::modal::Modal;
use crate::style::{BrandButton, ControlShape};
use std::cell::Cell;
use std::rc::Rc;

enum PromptEvent {
    Submit(String),
    Cancel,
}

struct PasswordPrompt {
    input: Entity<InputState>,
    save: bool,
    /// 上一次输入的密码不对，显示提示。
    wrong: bool,
    _subs: Vec<Subscription>,
}

impl EventEmitter<PromptEvent> for PasswordPrompt {}

impl PasswordPrompt {
    fn new(wrong: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).masked(true).placeholder(tr("passwords.prompt.placeholder")));
        let sub = cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, _, cx| match ev {
            InputEvent::PressEnter { .. } => this.submit(cx),
            _ => cx.notify(),
        });
        Self { input, save: true, wrong, _subs: vec![sub] }
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        let pw = self.input.read(cx).value().to_string();
        if pw.is_empty() {
            return;
        }
        if self.save {
            crate::platform::passwords::save_in_background(pw.clone(), false);
        }
        cx.emit(PromptEvent::Submit(pw));
    }
}

impl Render for PasswordPrompt {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let empty = self.input.read(cx).value().is_empty();
        let body = v_flex()
            .child(ui::hint(tr("passwords.prompt.hint"), cx))
            .when(self.wrong, |d| d.child(ui::note(tr("gpui.passwords.prompt.wrong"), true, cx)))
            .child(ui::input(&self.input, cx).mask_toggle())
            .child(
                Checkbox::new("pw-save")
                    .checked(self.save)
                    .label(tr("passwords.prompt.save"))
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.save = *checked;
                        cx.notify();
                    })),
            );
        let footer = vec![
            Button::new("pw-cancel")
                .control()
                .label(tr("common.cancel"))
                .on_click(cx.listener(|_, _, _, cx| cx.emit(PromptEvent::Cancel)))
                .into_any_element(),
            Button::new("pw-ok")
                .primary()
                .control()
                .label(tr("passwords.prompt.confirm"))
                .disabled(empty)
                .brand(!empty, cx)
                .on_click(cx.listener(|this, _, _, cx| this.submit(cx)))
                .into_any_element(),
        ];
        Modal::new(tr("passwords.prompt.title"), cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(PromptEvent::Cancel)))
            .render(body, footer, window, cx)
    }
}

/// 用户确认时回调 `Some(密码)`，取消时回调 `None`。
pub fn open(on_result: impl Fn(Option<String>, &mut Window, &mut App) + 'static, window: &mut Window, cx: &mut App) {
    open_with(false, on_result, window, cx);
}

/// 同 `open`；`wrong` 为真时额外提示“上次输入的密码不对”（重试时用）。
pub fn open_with(
    wrong: bool,
    on_result: impl Fn(Option<String>, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let prompt = cx.new(|cx| PasswordPrompt::new(wrong, window, cx));
    let on_result: Rc<dyn Fn(Option<String>, &mut Window, &mut App)> = Rc::new(on_result);
    // 回调只触发一次：按钮、回车、Esc、点遮罩任一先到为准。
    let done = Rc::new(Cell::new(false));

    {
        let on_result = on_result.clone();
        let done = done.clone();
        window
            .subscribe(&prompt, cx, move |_, ev: &PromptEvent, window, cx| {
                if done.replace(true) {
                    return;
                }
                window.close_dialog(cx);
                match ev {
                    PromptEvent::Submit(pw) => on_result(Some(pw.clone()), window, cx),
                    PromptEvent::Cancel => on_result(None, window, cx),
                }
            })
            .detach();
    }

    let input = prompt.read(cx).input.clone();
    let first = Cell::new(true);
    window.open_dialog(cx, move |dialog, window, cx| {
        if first.replace(false) {
            input.focus_handle(cx).focus(window, cx);
        }
        let on_result = on_result.clone();
        let done = done.clone();
        crate::style::dialog_frame(dialog, cx)
            .w(px(480.))
            .overlay_closable(false)
            .on_cancel(move |_, window, cx| {
                if !done.replace(true) {
                    // 等对话框关掉再回调，免得回调里新开的对话框被这次关闭误关。
                    let on_result = on_result.clone();
                    window.defer(cx, move |window, cx| on_result(None, window, cx));
                }
                true
            })
            .child(prompt.clone())
    });
}
