//! 各对话框共用的小部件：下拉选项、字段标签、输入框、滑块、勾选行、来源卡片等。
//! 外观参考 Tauri 版 `styles.css` 的 `.field`、`input`、`.level-range`、`.toggle-row`、
//! `.task-source`、`.task-note`。对话框外壳（标题带、正文、页脚）见 `dialogs::modal`。

use crate::i18n::{tr, tr_count};
use crate::style::{accent_background, tile_background, tile_border, tile_shadow, tinted_border};
use crate::theme::palette;
use gpui_kit::base::{Slider as BaseSlider, SliderIndicator, SliderThumb, SliderTrack};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::searchable_list::SearchableListItem;
use gpui_kit::component::select::{Select, SelectState};
use gpui_kit::component::slider::SliderState;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme, Icon, IndexPath};
use gpui_kit::prelude::FluentBuilder;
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
        .gap(px(6.))
        .child(div().text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(cx.theme().muted_foreground).child(label.into()))
        .child(control)
}

/// 表单输入框、下拉框的高度（`input` 的 8px 上下内边距加一行 13px 文字）。
const FIELD_HEIGHT: Pixels = px(36.);

/// 单行输入框，底色 bg-elev（组件库默认用窗口底色，在卡片上发灰）。
pub fn input(state: &Entity<InputState>, cx: &App) -> Input {
    // `Input` 自带的 `h()` 只对多行输入生效，这里要的是样式上的高度。
    Styled::h(Input::new(state), FIELD_HEIGHT).bg(palette(cx).bg_elev)
}

/// 下拉框，外形同 [`input`]。
pub fn select(state: &Entity<OptSelect>, cx: &App) -> Select<Vec<Opt>> {
    Select::new(state).h(FIELD_HEIGHT).bg(palette(cx).bg_elev)
}

/// 滑块。`gradient` 为真时用 `.level-range` 的样式（强调渐变填充、白边圆钮），
/// 否则是普通的强调色滑块（`accent-color`）。
///
/// 组件库的滑块只能改填充色，这里用它的底层部件自己画；键盘操作与无障碍由底层提供。
pub fn range(
    state: &Entity<SliderState>,
    label: impl Into<SharedString>,
    gradient: bool,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement {
    let p = palette(cx);
    let end = state.read(cx).percentage().end;
    let focus = window
        .use_keyed_state(("range-focus", state.entity_id()), cx, |_, cx| cx.focus_handle())
        .read(cx)
        .clone();
    let focused = focus.is_focused(window);
    let fill: Background = if gradient { accent_background(&p) } else { p.accent.into() };
    let thumb = SliderThumb::new(state)
        .absolute()
        .top(px(-5.5))
        .left(relative(end))
        // 与原生 range 一致：圆钮始终落在滑轨内，两端不探出（否则会被正文区裁掉）。
        .ml(px(-16. * end))
        .size(px(16.))
        .rounded_full()
        .map(|d| {
            if gradient {
                d.bg(p.accent_alt).border(px(3.)).border_color(p.bg_elev).shadow(vec![
                    BoxShadow::new(px(0.), px(0.), tinted_border(&p, 0.45)).spread_radius(px(1.)),
                    BoxShadow::new(px(0.), px(3.), p.accent.opacity(0.28)).blur_radius(px(8.)),
                ])
            } else {
                d.bg(p.accent)
            }
        })
        .when(focused, |d| {
            d.shadow(vec![BoxShadow::new(px(0.), px(0.), p.accent.opacity(0.3)).spread_radius(px(3.))])
        });
    BaseSlider::new(state)
        .track_focus(&focus.tab_index(0).tab_stop(true))
        .accessibility_label(label)
        .w_full()
        .child(
            SliderTrack::new(state).flex().items_center().h(px(18.)).w_full().child(
                SliderIndicator::new(state)
                    .relative()
                    .w_full()
                    .h(px(5.))
                    .rounded_full()
                    .bg(p.bg_active)
                    .child(div().absolute().left_0().top_0().h_full().w(relative(end)).rounded_full().bg(fill))
                    .child(thumb),
            ),
        )
}

/// 勾选行（`.toggle-row`）：左侧复选框，右侧标题与说明，整行可点。
pub fn check_row(
    id: &'static str,
    checked: bool,
    label: impl Into<SharedString>,
    hint_text: impl Into<SharedString>,
    on_change: impl Fn(bool, &mut App) + 'static,
    cx: &App,
) -> impl IntoElement {
    let on_change = std::rc::Rc::new(on_change);
    let on_box = on_change.clone();
    h_flex()
        .gap(px(10.))
        .child(Checkbox::new(id).checked(checked).on_click(move |v: &bool, _, cx| on_box(*v, cx)))
        .child(
            v_flex()
                .id(SharedString::from(format!("{id}-label")))
                .flex_1()
                .min_w_0()
                .gap(px(2.))
                .cursor_pointer()
                .on_click(move |_, _, cx| on_change(!checked, cx))
                .child(div().text_size(px(14.)).child(label.into()))
                .child(hint(hint_text, cx)),
        )
}

/// 说明文字（`.hint`）。
pub fn hint(text: impl Into<SharedString>, cx: &App) -> Div {
    div().text_size(px(12.)).text_color(cx.theme().muted_foreground).child(text.into())
}

/// 设置里的分组标题（`.settings-section`）。
pub fn section(text: impl Into<SharedString>, cx: &App) -> Div {
    // `.settings-section`：12px、次要文字色、600 字重。
    div()
        .pt(px(8.))
        .mb(px(-3.))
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
        .text_size(px(11.))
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
                .child(div().text_size(px(10.)).font_weight(FontWeight::BOLD).text_color(p.accent_text).child(label.into()))
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .child(name.into()),
                )
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(theme.muted_foreground)
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .child(path.into()),
                ),
        )
}

/// 文件 / 目录名（取不到时返回整个路径）。
pub fn file_name(p: &std::path::Path) -> String {
    p.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| p.to_string_lossy().to_string())
}
