//! 文件关联（Tauri 版 `FileAssociations`）。负责人：platform 模块。
//!
//! 列出可接管的扩展名及当前默认程序，分“压缩格式 / 分卷首卷”两组勾选；“全选”只作用于
//! 压缩格式（`.001` 之类别的切分工具也在用，接管与否让用户自己点）。点“应用更改”后
//! 只提交有变化的项。读写注册表 / Launch Services 都在后台线程进行。

use crate::i18n::{tr, tr_count, tr_with};
use crate::model::ToastKind;
use crate::platform::assoc::{self, AssocEntry, AssocKind};
use crate::platform::run_bg;
use crate::toast;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme, Disableable, WindowExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use crate::dialogs::modal::Modal;
use crate::style::{BrandButton, ControlShape};
use crate::theme::palette;
use std::collections::HashMap;

pub fn open(window: &mut Window, cx: &mut App) {
    let view = cx.new(|_| FileAssociations::new());
    view.update(cx, |v, cx| v.refresh(window, cx));
    window.open_dialog(cx, move |dialog, _, cx| crate::style::dialog_frame(dialog, cx).w(px(480.)).child(view.clone()));
}

pub struct FileAssociations {
    /// None = 加载中。
    list: Option<Vec<AssocEntry>>,
    /// 用户勾选的目标状态。
    desired: HashMap<String, bool>,
    busy: bool,
}

impl FileAssociations {
    fn new() -> Self {
        Self { list: None, desired: HashMap::new(), busy: false }
    }

    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        run_bg(window, cx, assoc::list, |this, rows, _, cx| {
            this.desired = rows.iter().map(|r| (r.ext.clone(), r.associated)).collect();
            this.list = Some(rows);
            cx.notify();
        });
    }

    fn baseline(&self, ext: &str) -> bool {
        self.list.as_ref().and_then(|l| l.iter().find(|r| r.ext == ext)).is_some_and(|r| r.associated)
    }

    fn wanted(&self, ext: &str) -> bool {
        self.desired.get(ext).copied().unwrap_or(false)
    }

    fn dirty(&self) -> bool {
        self.list.iter().flatten().any(|r| self.wanted(&r.ext) != r.associated)
    }

    /// “全选 / 全不选”只作用于压缩格式。
    fn set_all(&mut self, v: bool, cx: &mut Context<Self>) {
        for r in self.list.iter().flatten().filter(|r| r.kind == AssocKind::Archive) {
            self.desired.insert(r.ext.clone(), v);
        }
        cx.notify();
    }

    fn apply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rows = self.list.clone().unwrap_or_default();
        let to_assoc: Vec<String> =
            rows.iter().filter(|r| self.wanted(&r.ext) && !self.baseline(&r.ext)).map(|r| r.ext.clone()).collect();
        let to_remove: Vec<String> =
            rows.iter().filter(|r| !self.wanted(&r.ext) && self.baseline(&r.ext)).map(|r| r.ext.clone()).collect();
        let changed = (to_assoc.len() + to_remove.len()) as u64;
        self.busy = true;
        cx.notify();
        run_bg(
            window,
            cx,
            move || -> anyhow::Result<Vec<AssocEntry>> {
                if !to_assoc.is_empty() {
                    assoc::set(&to_assoc, true)?;
                }
                if !to_remove.is_empty() {
                    assoc::set(&to_remove, false)?;
                }
                Ok(assoc::list())
            },
            move |this, r, window, cx| {
                this.busy = false;
                match r {
                    Ok(rows) => {
                        this.desired = rows.iter().map(|r| (r.ext.clone(), r.associated)).collect();
                        this.list = Some(rows);
                        toast::push(window, cx, ToastKind::Ok, tr_count("gpui.assoc.updated", changed, &[]));
                    }
                    Err(e) => {
                        toast::push(
                            window,
                            cx,
                            ToastKind::Error,
                            tr_with("gpui.assoc.updateFailed", &[("message", format!("{e:#}"))]),
                        );
                        // 失败时以系统实际状态为准重新读取。
                        this.refresh(window, cx);
                    }
                }
                cx.notify();
            },
        );
    }

    fn render_item(&self, r: &AssocEntry, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let current = if r.associated {
            tr("gpui.assoc.currentOrigami")
        } else if let Some(app) = &r.current_app {
            tr_with("gpui.assoc.currentApp", &[("app", app.clone())])
        } else {
            tr("gpui.assoc.currentSystem")
        };
        let ext = r.ext.clone();
        // `.assoc-item`：一行一项，右侧为当前默认程序。
        h_flex()
            .w_full()
            .gap(px(10.))
            .px(px(10.))
            .py(px(6.))
            .rounded(px(8.))
            .hover(|s| s.bg(palette(cx).bg_hover))
            .child(
                Checkbox::new(SharedString::from(format!("assoc-{}", r.ext)))
                    .checked(self.wanted(&r.ext))
                    .label(format!(".{}", r.ext))
                    .on_click(cx.listener(move |this, v: &bool, _, cx| {
                        this.desired.insert(ext.clone(), *v);
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_right()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_size(px(12.))
                    .text_color(muted)
                    .child(current),
            )
    }

    fn render_group(&self, kind: AssocKind, cx: &mut Context<Self>) -> impl IntoElement {
        let items: Vec<AnyElement> = self
            .list
            .iter()
            .flatten()
            .filter(|r| r.kind == kind)
            .map(|r| self.render_item(r, cx).into_any_element())
            .collect();
        v_flex().gap(px(2.)).children(items)
    }
}

impl Render for FileAssociations {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let supported = assoc::supported();
        let has_volumes = self.list.iter().flatten().any(|r| r.kind == AssocKind::Volume);
        let ready = !self.busy && self.dirty() && supported;
        let footer = vec![
            Button::new("assoc-close")
                .control()
                .label(tr("common.close"))
                .on_click(|_, window, cx| window.close_dialog(cx))
                .into_any_element(),
            Button::new("assoc-apply")
                .primary()
                .control()
                .label(tr("gpui.assoc.apply"))
                .loading(self.busy)
                .disabled(!ready)
                .brand(ready, cx)
                .on_click(cx.listener(|this, _, window, cx| this.apply(window, cx)))
                .into_any_element(),
        ];
        let modal = Modal::new(tr("app.title.fileAssociations"), |_, window, cx| window.close_dialog(cx));
        if !supported {
            let body = v_flex().child(div().text_size(px(12.)).text_color(muted).child(tr("gpui.assoc.unsupported")));
            return modal.render(body, footer, window, cx);
        }
        let note = if cfg!(target_os = "windows") { tr("gpui.assoc.windowsNote") } else { tr("gpui.assoc.macNote") };
        let body = v_flex()
            .child(div().text_size(px(12.)).text_color(muted).child(tr("gpui.assoc.hint")))
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("assoc-all")
                            .control_small()
                            .label(tr("gpui.assoc.selectAll"))
                            .disabled(self.list.is_none())
                            .on_click(cx.listener(|this, _, _, cx| this.set_all(true, cx))),
                    )
                    .child(
                        Button::new("assoc-none")
                            .control_small()
                            .label(tr("gpui.assoc.selectNone"))
                            .disabled(self.list.is_none())
                            .on_click(cx.listener(|this, _, _, cx| this.set_all(false, cx))),
                    ),
            )
            .when(self.list.is_none(), |d| d.child(div().text_size(px(12.)).text_color(muted).child(tr("gpui.assoc.loading"))))
            .child(self.render_group(AssocKind::Archive, cx))
            .when(has_volumes, |d| {
                d.child(
                    v_flex()
                        .gap_1()
                        .child(div().text_size(px(12.)).text_color(muted).child(tr("gpui.assoc.volumeHint")))
                        .child(div().text_size(px(12.)).text_color(muted.opacity(0.8)).child(tr("gpui.assoc.volumeWarning"))),
                )
                .child(self.render_group(AssocKind::Volume, cx))
            })
            .child(div().text_size(px(12.)).text_color(muted.opacity(0.8)).child(note));
        modal.render(body, footer, window, cx)
    }
}
