//! 解压、新建压缩包、设置、输入密码几个对话框共用的小部件：下拉选项、字段标签、
//! 来源卡片、标题区等。外观参考 Tauri 版 `styles.css` 的 `.field`、`.task-source`、
//! `.modal-heading`、`.task-note`。

use crate::i18n::{tr, tr_count};
use gpui_kit::component::searchable_list::SearchableListItem;
use gpui_kit::component::select::SelectState;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme, Icon, IndexPath};
use gpui_kit::*;

/// 下拉项显示文字。存键而不是译文，切换语言后下拉框自动显示新语言。
#[derive(Clone, Debug)]
pub enum OptLabel {
    /// 文案键。
    Key(SharedString),
    /// 带 `{{count}}` 的复数文案键。
    KeyCount(SharedString, u64),
    /// 原样显示的文字（数字、语言自称等）。
    Text(SharedString),
}

/// 下拉框的一项：值 + 显示文字。
#[derive(Clone, Debug)]
pub struct Opt {
    pub value: String,
    pub label: OptLabel,
}

impl Opt {
    pub fn key(value: impl Into<String>, key: impl Into<SharedString>) -> Self {
        Self { value: value.into(), label: OptLabel::Key(key.into()) }
    }
    pub fn text(value: impl Into<String>, text: impl Into<SharedString>) -> Self {
        Self { value: value.into(), label: OptLabel::Text(text.into()) }
    }
    pub fn count(value: impl Into<String>, key: impl Into<SharedString>, n: u64) -> Self {
        Self { value: value.into(), label: OptLabel::KeyCount(key.into(), n) }
    }
}

impl SearchableListItem for Opt {
    type Value = String;

    fn title(&self) -> SharedString {
        match &self.label {
            OptLabel::Key(k) => tr(k).into(),
            OptLabel::KeyCount(k, n) => tr_count(k, *n, &[]).into(),
            OptLabel::Text(s) => s.clone(),
        }
    }

    fn value(&self) -> &Self::Value {
        &self.value
    }
}

pub type OptSelect = SelectState<Vec<Opt>>;

/// 建一个下拉框状态并选中 `selected`（找不到时选第一项）。
pub fn select_state(items: Vec<Opt>, selected: &str, window: &mut Window, cx: &mut App) -> Entity<OptSelect> {
    let ix = items.iter().position(|o| o.value == selected).unwrap_or(0);
    cx.new(|cx| SelectState::new(items, Some(IndexPath::new(ix)), window, cx))
}

/// 字段：上方小标签，下方控件（`.field`）。
pub fn field(label: impl Into<SharedString>, control: impl IntoElement, cx: &App) -> Div {
    v_flex()
        .gap_1p5()
        .child(div().text_xs().font_weight(FontWeight::MEDIUM).text_color(cx.theme().muted_foreground).child(label.into()))
        .child(control)
}

/// 说明文字（`.hint`）。
pub fn hint(text: impl Into<SharedString>, cx: &App) -> Div {
    div().text_xs().text_color(cx.theme().muted_foreground).child(text.into())
}

/// 设置里的分组标题（`.settings-section`）。
pub fn section(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .pt_2()
        .pb_1()
        .border_b_1()
        .border_color(cx.theme().border)
        .text_xs()
        .font_weight(FontWeight::BOLD)
        .text_color(cx.theme().primary)
        .child(text.into())
}

/// 强调色的提示条（`.task-note`）；`error` 为真时用危险色。
pub fn note(text: impl Into<SharedString>, error: bool, cx: &App) -> Div {
    let theme = cx.theme();
    let color = if error { theme.danger } else { theme.primary };
    div()
        .px_3()
        .py_2()
        .rounded(px(10.))
        .bg(color.opacity(0.1))
        .text_color(color)
        .text_xs()
        .child(text.into())
}

/// 圆角方块里的图标（`.modal-icon` / `.task-source-icon`）。
pub fn icon_badge(icon: impl Into<Icon>, size: Pixels, cx: &App) -> Div {
    let theme = cx.theme();
    div()
        .size(size)
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(size * 0.3)
        .bg(theme.primary.opacity(0.12))
        .border_1()
        .border_color(theme.primary.opacity(0.3))
        .text_color(theme.primary)
        .child(icon.into())
}

/// 对话框标题区：图标 + 小标题（eyebrow）+ 标题 + 描述（`.modal-heading`）。
pub fn header(
    icon: impl Into<Icon>,
    eyebrow: Option<String>,
    title: impl Into<SharedString>,
    description: Option<String>,
    cx: &App,
) -> Div {
    let theme = cx.theme();
    h_flex()
        .items_start()
        .gap_3()
        // 右侧给对话框自带的关闭按钮留位置。
        .pr_8()
        .child(icon_badge(icon, px(38.), cx))
        .child(
            v_flex()
                .min_w_0()
                .gap_0p5()
                .children(eyebrow.map(|e| {
                    div().text_size(px(10.)).font_weight(FontWeight::BOLD).text_color(theme.primary).child(e)
                }))
                .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child(title.into()))
                .children(description.map(|d| div().text_xs().text_color(theme.muted_foreground).child(d))),
        )
}

/// 来源卡片：图标 + 标签 + 名称 + 路径（`.task-source`）。
pub fn source_card(
    icon: impl Into<Icon>,
    label: impl Into<SharedString>,
    name: impl Into<SharedString>,
    path: impl Into<SharedString>,
    cx: &App,
) -> Div {
    let theme = cx.theme();
    h_flex()
        .gap_3()
        .min_w_0()
        .px_3()
        .py_2p5()
        .rounded(px(12.))
        .border_1()
        .border_color(theme.primary.opacity(0.28))
        .bg(theme.primary.opacity(0.06))
        .child(icon_badge(icon, px(32.), cx))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(div().text_size(px(10.)).font_weight(FontWeight::BOLD).text_color(theme.primary).child(label.into()))
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .child(name.into()),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .child(path.into()),
                ),
        )
}

/// 对话框底部按钮行（`.modal footer`）。
pub fn footer(cx: &App) -> Div {
    h_flex().pt_3().gap_2().justify_end().border_t_1().border_color(cx.theme().border)
}

/// 文件 / 目录名（取不到时返回整个路径）。
pub fn file_name(p: &std::path::Path) -> String {
    p.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| p.to_string_lossy().to_string())
}
