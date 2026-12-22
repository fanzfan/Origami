//! 密码管理（Tauri 版 `PasswordManager`）。负责人：platform 模块。
//! 展示明文前须经 `platform::auth`；数据见 `platform::passwords`。
//!
//! 流程同 Tauri 版：
//! 1. 打开时先做系统认证（Windows Hello / Touch ID）；不可用或机制异常时放行，未通过则停在
//!    “验证未通过”页，可重试；
//! 2. 列表只读索引元数据（不读凭据库）；勾选“显示密码”时才读一次保险库取明文，取消即清空；
//! 3. 添加、删除、拖动（或上下移动）排序、按分隔符导入 / 导出纯文本文件。
//!
//! 凭据库与文件 IO 都在后台线程进行（macOS 钥匙串可能弹系统框）。

use crate::i18n::{tr, tr_count, tr_with};
use crate::model::ToastKind;
use crate::platform::auth::{self, AuthOutcome};
use crate::platform::passwords::{self, PwMeta};
use crate::platform::run_bg;
use crate::toast;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme, Disableable, Icon, IconName, Sizable, WindowExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use crate::style::{BrandButton, ControlShape};
use std::collections::HashMap;
use std::path::PathBuf;

pub fn open(window: &mut Window, cx: &mut App) {
    let view = cx.new(|cx| PasswordManager::new(window, cx));
    view.update(cx, |v, cx| v.authenticate(window, cx));
    window.open_dialog(cx, move |dialog, _, cx| crate::style::dialog_frame(dialog, cx).title(tr("passwords.title")).w(px(720.)).child(view.clone()));
}

/// 明文 / 掩码用的等宽字体（同 Tauri 版 `<code>`）。
#[cfg(target_os = "windows")]
const MONO_FONT: &str = "Consolas";
#[cfg(target_os = "macos")]
const MONO_FONT: &str = "Menlo";
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
const MONO_FONT: &str = "monospace";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Checking,
    Denied,
    Ready,
}

/// 拖动中的条目（GPUI 拖放的载荷）。
#[derive(Clone)]
struct DragPw {
    id: String,
    text: SharedString,
}

/// 拖动时跟随光标的小标签。
struct DragGhost(SharedString);

impl Render for DragGhost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        div()
            .px_2()
            .py_1()
            .rounded(theme.radius)
            .bg(theme.popover)
            .border_1()
            .border_color(theme.primary)
            .text_sm()
            .child(self.0.clone())
    }
}

pub struct PasswordManager {
    phase: Phase,
    list: Vec<PwMeta>,
    /// id → 明文。仅在勾选“显示密码”时加载，取消即清空（不缓存明文）。
    secrets: HashMap<String, String>,
    reveal: bool,
    /// 每次 `refresh` 加一；后台结果只在仍是最新一次刷新时采用，旧结果不覆盖新结果。
    refresh_gen: u64,
    io_busy: bool,
    new_pw: Entity<InputState>,
    new_label: Entity<InputState>,
    sep: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}

impl PasswordManager {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let new_pw = cx.new(|cx| InputState::new(window, cx).masked(true).placeholder(tr("passwords.newPassword")));
        let new_label = cx.new(|cx| InputState::new(window, cx).placeholder(tr("passwords.labelPlaceholder")));
        let sep = cx.new(|cx| InputState::new(window, cx).placeholder(tr("passwords.io.separatorPlaceholder")));
        let on_enter = |this: &mut Self, _: &Entity<InputState>, ev: &InputEvent, window: &mut Window, cx: &mut Context<Self>| {
            if let InputEvent::PressEnter { .. } = ev {
                this.add_password(window, cx);
            }
        };
        let subs = vec![
            cx.subscribe_in(&new_pw, window, on_enter),
            cx.subscribe_in(&new_label, window, on_enter),
            // 输入框内容变化时重绘（“添加”按钮的可用状态取决于它）。
            cx.subscribe_in(&new_pw, window, |_, _, ev: &InputEvent, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            }),
        ];
        Self {
            phase: Phase::Checking,
            list: Vec::new(),
            secrets: HashMap::new(),
            reveal: false,
            refresh_gen: 0,
            io_busy: false,
            new_pw,
            new_label,
            sep,
            _subscriptions: subs,
        }
    }

    /// 系统认证；不可用 / 机制异常时放行，避免把用户锁在自己的密码外面。
    fn authenticate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.phase = Phase::Checking;
        cx.notify();
        let task = auth::authenticate_async(tr("passwords.auth.reason"), window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let outcome = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if outcome.allows() {
                    this.phase = Phase::Ready;
                    this.refresh(window, cx);
                } else {
                    debug_assert_eq!(outcome, AuthOutcome::Denied);
                    this.phase = Phase::Denied;
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 重新读取列表元数据；正在显示明文时同时刷新明文。
    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let reveal = self.reveal;
        self.refresh_gen += 1;
        let generation = self.refresh_gen;
        run_bg(
            window,
            cx,
            move || {
                let list = passwords::list_meta();
                let secrets = reveal.then(passwords::reveal_all);
                (list, secrets)
            },
            move |this, (list, secrets), _, cx| {
                if this.refresh_gen != generation {
                    return;
                }
                this.list = list;
                if let Some(s) = secrets {
                    if this.reveal {
                        this.secrets = s.into_iter().map(|r| (r.id, r.password)).collect();
                    }
                }
                cx.notify();
            },
        );
    }

    fn toggle_reveal(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.reveal = on;
        self.new_pw.update(cx, |s, cx| s.set_masked(!on, window, cx));
        if on {
            run_bg(window, cx, passwords::reveal_all, |this, revealed, _, cx| {
                if this.reveal {
                    this.secrets = revealed.into_iter().map(|r| (r.id, r.password)).collect();
                    cx.notify();
                }
            });
        } else {
            self.secrets.clear();
        }
        cx.notify();
    }

    fn add_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pw = self.new_pw.read(cx).value().to_string();
        if pw.is_empty() {
            return;
        }
        let label = self.new_label.read(cx).value().trim().to_string();
        let label = (!label.is_empty()).then_some(label);
        self.new_pw.update(cx, |s, cx| s.set_value("", window, cx));
        self.new_label.update(cx, |s, cx| s.set_value("", window, cx));
        run_bg(window, cx, move || passwords::add(pw, label), |this, r, window, cx| {
            if let Err(e) = r {
                toast::push(window, cx, ToastKind::Error, tr_with("gpui.passwords.saveFailed", &[("message", format!("{e:#}"))]));
            }
            this.refresh(window, cx);
        });
    }

    fn remove(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.list.retain(|m| m.id != id);
        self.secrets.remove(&id);
        cx.notify();
        run_bg(window, cx, move || passwords::remove(&id), |this, r, window, cx| {
            if let Err(e) = r {
                toast::push(window, cx, ToastKind::Error, format!("{e:#}"));
            }
            this.refresh(window, cx);
        });
    }

    /// 把 `id` 移到 `to` 位置并持久化顺序。
    fn move_to(&mut self, id: &str, to: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(from) = self.list.iter().position(|m| m.id == id) else { return };
        let to = to.min(self.list.len() - 1);
        if from == to {
            return;
        }
        let item = self.list.remove(from);
        self.list.insert(to, item);
        cx.notify();
        let order: Vec<String> = self.list.iter().map(|m| m.id.clone()).collect();
        run_bg(window, cx, move || passwords::reorder(&order), |this, r, window, cx| {
            if let Err(e) = r {
                toast::push(window, cx, ToastKind::Error, format!("{e:#}"));
                this.refresh(window, cx);
            }
        });
    }

    fn separator(&self, cx: &App) -> Option<String> {
        passwords::parse_separator(&self.sep.read(cx).value())
    }

    /// 导出：明文写入用户选定的文本文件（此时已过系统认证）。
    fn export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.list.is_empty() {
            toast::push(window, cx, ToastKind::Info, tr("passwords.io.exportedEmpty"));
            return;
        }
        let sep = self.separator(cx);
        let rx = cx.prompt_for_new_path(&crate::paths::home_dir(), Some(&tr("passwords.io.exportFileName")));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(target))) = rx.await else { return };
            let _ = this.update_in(cx, |this, window, cx| this.run_export(target, sep, window, cx));
        })
        .detach();
    }

    fn run_export(&mut self, target: PathBuf, sep: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.io_busy = true;
        cx.notify();
        run_bg(
            window,
            cx,
            move || passwords::export_to_file(&target, sep.as_deref()),
            |this, r, window, cx| {
                this.io_busy = false;
                match r {
                    Ok(r) if r.skipped > 0 => toast::push(
                        window,
                        cx,
                        ToastKind::Ok,
                        tr_with(
                            "passwords.io.exportedSkipped",
                            &[("count", r.exported.to_string()), ("skipped", r.skipped.to_string())],
                        ),
                    ),
                    Ok(r) => toast::push(window, cx, ToastKind::Ok, tr_count("passwords.io.exported", r.exported as u64, &[])),
                    Err(e) => toast::push(
                        window,
                        cx,
                        ToastKind::Error,
                        tr_with("passwords.io.exportFailed", &[("message", format!("{e:#}"))]),
                    ),
                }
                cx.notify();
            },
        );
    }

    /// 导入：按分隔符切分文本文件，重复的密码自动跳过。
    fn import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let sep = self.separator(cx);
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr("passwords.io.importTitle").into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            let _ = this.update_in(cx, |this, window, cx| this.run_import(path, sep, window, cx));
        })
        .detach();
    }

    fn run_import(&mut self, path: PathBuf, sep: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.io_busy = true;
        cx.notify();
        run_bg(
            window,
            cx,
            move || passwords::import_from_file(&path, sep.as_deref()),
            |this, r, window, cx| {
                this.io_busy = false;
                match r {
                    Ok(r) if r.added == 0 => {
                        let text = if r.duplicated > 0 {
                            tr_with("passwords.io.importedNone", &[("duplicated", r.duplicated.to_string())])
                        } else {
                            tr("passwords.io.importedEmpty")
                        };
                        toast::push(window, cx, ToastKind::Info, text);
                    }
                    Ok(r) => {
                        let text = if r.duplicated > 0 {
                            tr_with(
                                "passwords.io.importedDuplicated",
                                &[("count", r.added.to_string()), ("duplicated", r.duplicated.to_string())],
                            )
                        } else {
                            tr_count("passwords.io.imported", r.added as u64, &[])
                        };
                        toast::push(window, cx, ToastKind::Ok, text);
                    }
                    Err(e) => toast::push(
                        window,
                        cx,
                        ToastKind::Error,
                        tr_with("passwords.io.importFailed", &[("message", format!("{e:#}"))]),
                    ),
                }
                this.refresh(window, cx);
            },
        );
    }

    // ---------------- 渲染 ----------------

    fn render_gate(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let denied = self.phase == Phase::Denied;
        let (title, hint) = if denied {
            (tr("passwords.auth.denied"), tr("passwords.auth.deniedHint"))
        } else {
            (tr("passwords.auth.checking"), tr("passwords.auth.checkingHint"))
        };
        v_flex()
            .gap_4()
            .child(
                v_flex()
                    .items_center()
                    .gap_2()
                    .py_6()
                    .child(
                        Icon::new(if denied { IconName::CircleX } else { IconName::CircleUser })
                            .size_8()
                            .text_color(if denied { theme.danger } else { theme.primary }),
                    )
                    .child(div().text_sm().text_center().child(title))
                    .child(div().text_xs().text_center().text_color(theme.muted_foreground).child(hint)),
            )
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(Button::new("pw-close").label(tr("common.close")).on_click(|_, window, cx| window.close_dialog(cx)))
                    .when(denied, |d| {
                        d.child(
                            Button::new("pw-retry")
                                .primary()
                                .label(tr("passwords.auth.retry"))
                                .brand_compact(true, cx)
                                .on_click(cx.listener(|this, _, window, cx| this.authenticate(window, cx))),
                        )
                    }),
            )
            .into_any_element()
    }

    fn render_row(&self, ix: usize, m: &PwMeta, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let last = self.list.len().saturating_sub(1);
        let shown: SharedString = if self.reveal {
            self.secrets.get(&m.id).cloned().unwrap_or_default().into()
        } else {
            "••••••••".into()
        };
        let drag = DragPw { id: m.id.clone(), text: m.label.clone().map(Into::into).unwrap_or_else(|| shown.clone()) };
        let (id_up, id_down, id_del) = (m.id.clone(), m.id.clone(), m.id.clone());
        let drop_bg = theme.primary.opacity(0.12);
        h_flex()
            .id(("pw-row", ix))
            .gap_2()
            .px(px(10.))
            .py(px(6.))
            .rounded(px(9.))
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .drag_over::<DragPw>(move |s, _, _, _| s.bg(drop_bg))
            .on_drop(cx.listener(move |this, d: &DragPw, window, cx| this.move_to(&d.id, ix, window, cx)))
            .child(
                div()
                    .id(("pw-handle", ix))
                    .px_1()
                    .cursor_grab()
                    .text_color(theme.muted_foreground)
                    .tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new(tr("passwords.dragToReorder")).build(window, cx))
                    .child("⇅")
                    .on_drag(drag, |d, _, _, cx| cx.new(|_| DragGhost(d.text.clone()))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .font_family(MONO_FONT)
                    .text_sm()
                    .child(shown),
            )
            .children(m.label.clone().map(|l| {
                div()
                    .max_w(px(180.))
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(l)
            }))
            .child(
                Button::new(("pw-up", ix))
                    .ghost()
                    .small()
                    .icon(IconName::ChevronUp)
                    .tooltip(tr("gpui.passwords.moveUp"))
                    .disabled(ix == 0)
                    .on_click(cx.listener(move |this, _, window, cx| this.move_to(&id_up, ix.saturating_sub(1), window, cx))),
            )
            .child(
                Button::new(("pw-down", ix))
                    .ghost()
                    .small()
                    .icon(IconName::ChevronDown)
                    .tooltip(tr("gpui.passwords.moveDown"))
                    .disabled(ix >= last)
                    .on_click(cx.listener(move |this, _, window, cx| this.move_to(&id_down, ix + 1, window, cx))),
            )
            .child(
                Button::new(("pw-del", ix))
                    .danger()
                    .small()
                    .label(tr("passwords.remove"))
                    .on_click(cx.listener(move |this, _, window, cx| this.remove(id_del.clone(), window, cx))),
            )
    }

    fn render_ready(&self, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        let has_new = !self.new_pw.read(cx).value().is_empty();
        let rows: Vec<AnyElement> =
            self.list.iter().enumerate().map(|(i, m)| self.render_row(i, m, cx).into_any_element()).collect();
        v_flex()
            .gap_3()
            .child(div().text_xs().text_color(muted).child(tr("passwords.hint")))
            .child(
                h_flex()
                    .gap_2()
                    .child(div().flex_1().child(Input::new(&self.new_pw)))
                    .child(div().flex_1().child(Input::new(&self.new_label)))
                    .child(
                        Button::new("pw-add")
                            .control()
                            .label(tr("passwords.add"))
                            .disabled(!has_new)
                            .on_click(cx.listener(|this, _, window, cx| this.add_password(window, cx))),
                    ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Checkbox::new("pw-reveal")
                            .checked(self.reveal)
                            .label(tr("passwords.reveal"))
                            .on_click(cx.listener(|this, on: &bool, window, cx| this.toggle_reveal(*on, window, cx))),
                    )
                    .child(div().flex_1())
                    .child(div().text_xs().text_color(muted).child(tr("passwords.io.separator")))
                    .child(div().w(px(96.)).child(Input::new(&self.sep))),
            )
            .child(div().text_xs().text_color(muted).child(tr("passwords.io.hint")))
            .child(
                v_flex()
                    .id("pw-list")
                    .gap_1()
                    .max_h(px(340.))
                    .overflow_y_scroll()
                    .when(rows.is_empty(), |d| d.child(div().py_3().text_sm().text_color(muted).child(tr("passwords.empty"))))
                    .children(rows),
            )
            .child(
                h_flex()
                    .gap_2()
                    .pt_1()
                    .child(
                        Button::new("pw-import")
                            .control()
                            .label(tr("passwords.io.import"))
                            .disabled(self.io_busy)
                            .on_click(cx.listener(|this, _, window, cx| this.import(window, cx))),
                    )
                    .child(
                        Button::new("pw-export")
                            .control()
                            .label(tr("passwords.io.export"))
                            .disabled(self.io_busy || self.list.is_empty())
                            .on_click(cx.listener(|this, _, window, cx| this.export(window, cx))),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("pw-done")
                            .primary()
                            .control()
                            .label(tr("common.done"))
                            .brand_compact(true, cx)
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    ),
            )
            .into_any_element()
    }
}

impl Render for PasswordManager {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.phase == Phase::Ready {
            self.render_ready(cx)
        } else {
            self.render_gate(cx)
        }
    }
}
