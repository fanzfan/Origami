//! 解压、新建压缩包、设置、输入密码几个对话框共用的小部件：下拉选项、字段标签、
//! 来源卡片、标题区等。外观参考 Tauri 版 `styles.css` 的 `.field`、`.task-source`、
//! `.modal-heading`、`.task-note`。

use crate::i18n::{tr, tr_count};
use crate::style::{tile_background, tile_border, tile_shadow, tinted_border};
use crate::theme::palette;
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
        .child(div().text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(cx.theme().muted_foreground).child(label.into()))
        .child(control)
}

/// 说明文字（`.hint`）。
pub fn hint(text: impl Into<SharedString>, cx: &App) -> Div {
    div().text_size(px(12.)).text_color(cx.theme().muted_foreground).child(text.into())
}

/// 设置里的分组标题（`.settings-section`）。
pub fn section(text: impl Into<SharedString>, cx: &App) -> Div {
    // `.settings-section`：12px、次要文字色、600 字重。
    div()
        .pt_2()
        .text_size(px(12.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
}

/// 强调色的提示条（`.task-note`）；`error` 为真时用危险色。
pub fn note(text: impl Into<SharedString>, error: bool, cx: &App) -> Div {
    // `.task-note`：accent-soft 底、accent-text 字；错误时换危险色。
    let p = palette(cx);
    let (bg, fg) = if error { (p.danger.opacity(0.1), p.danger) } else { (p.accent_soft, p.accent_text) };
    div()
        .px(px(11.))
        .py(px(9.))
        .rounded(px(10.))
        .bg(bg)
        .text_color(fg)
        .text_size(px(11.5))
        .line_height(relative(1.45))
        .child(text.into())
}

/// 圆角方块里的图标（`.modal-icon` / `.task-source-icon`）。
pub fn icon_badge(icon: impl Into<Icon>, size: Pixels, cx: &App) -> Div {
    // `.modal-icon`：柔和强调色渐变底、强调色调描边、淡强调色投影。
    let p = palette(cx);
    div()
        .size(size)
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(size * 0.29)
        .bg(tile_background(&p))
        .border_1()
        .border_color(tile_border(&p))
        .shadow(tile_shadow(&p))
        .text_color(p.accent_text)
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
    let p = palette(cx);
    h_flex()
        .items_center()
        .gap_3()
        // 右侧给对话框自带的关闭按钮留位置。
        .pr_8()
        .child(icon_badge(icon, px(38.), cx))
        .child(
            v_flex()
                .min_w_0()
                .gap_0p5()
                .children(eyebrow.map(|e| {
                    div().text_size(px(10.5)).font_weight(FontWeight::BOLD).text_color(p.accent_text).child(e)
                }))
                // `.modal-heading h2`：17px、680 字重。
                .child(div().text_size(px(17.)).font_weight(FontWeight(680.)).text_color(p.text).child(title.into()))
                .children(description.map(|d| {
                    div().mt(px(2.)).text_size(px(12.)).line_height(relative(1.45)).text_color(theme.muted_foreground).child(d)
                })),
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
    let p = palette(cx);
    // `.task-source`：accent-soft 42% 混入卡片底色、强调色调描边。
    h_flex()
        .gap(px(11.))
        .min_w_0()
        .px(px(12.))
        .py(px(10.))
        .rounded(px(12.))
        .border_1()
        .border_color(tinted_border(&p, 0.28))
        .bg(p.bg_elev.blend(p.accent_soft.opacity(0.42)))
        .child(
            div()
                .size(px(32.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(9.))
                .bg(p.bg_elev.opacity(0.76))
                .border_1()
                .border_color(p.border.opacity(0.72))
                .text_color(p.accent_text)
                .child(icon.into()),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(div().text_size(px(10.5)).font_weight(FontWeight::BOLD).text_color(p.accent_text).child(label.into()))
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
    // 底部和右侧各留几像素，给主按钮的投影位置（对话框内容区会裁掉越界部分）。
    h_flex()
        .pt(px(14.))
        .pb(px(6.))
        .pr(px(4.))
        .gap(px(10.))
        .justify_end()
        .border_t_1()
        .border_color(cx.theme().border.opacity(0.82))
}

/// 文件 / 目录名（取不到时返回整个路径）。
pub fn file_name(p: &std::path::Path) -> String {
    p.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| p.to_string_lossy().to_string())
}
