//! 对话框外壳（Tauri 版 `dialogs.tsx` 的 `Modal`）：标题带、可滚动正文、页脚三段。
//!
//! 主窗口里的对话框和 `ask` 独立窗口共用：前者放在 [`crate::style::dialog_frame`] 里，
//! 正文按窗口高度限高；后者用 [`Modal::fill`] 铺满整窗，标题带兼作拖动区。

use crate::dialogs::extract::ui::icon_badge;
use crate::i18n::tr;
use crate::icons::UiIcon;
use crate::style::DragsWindow;
use crate::theme::palette;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{h_flex, v_flex, Sizable, WindowExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::cell::Cell;
use std::rc::Rc;

/// 对话框内缘圆角：外框 16px 减去 1px 描边。GPUI 的 `overflow_hidden` 只按矩形裁剪，
/// 标题带和页脚的底色得自己带圆角。
const INNER_RADIUS: Pixels = px(15.);

type CloseFn = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

pub struct Modal {
    title: SharedString,
    icon: Option<UiIcon>,
    eyebrow: Option<SharedString>,
    description: Option<SharedString>,
    on_close: CloseFn,
    fill: bool,
    compact: bool,
}

impl Modal {
    /// `on_close` 是右上角关闭按钮的动作。
    pub fn new(title: impl Into<SharedString>, on_close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        Self {
            title: title.into(),
            icon: None,
            eyebrow: None,
            description: None,
            on_close: Box::new(on_close),
            fill: false,
            compact: false,
        }
    }

    pub fn icon(mut self, icon: UiIcon) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn eyebrow(mut self, text: impl Into<SharedString>) -> Self {
        self.eyebrow = Some(text.into());
        self
    }

    pub fn description(mut self, text: impl Into<SharedString>) -> Self {
        self.description = Some(text.into());
        self
    }

    /// 铺满父元素（`ask` 独立窗口）。
    pub fn fill(mut self, fill: bool) -> Self {
        self.fill = fill;
        self
    }

    /// 压缩 / 解压表单的紧凑正文（`.create-dialog .body`）。
    pub fn compact(mut self) -> Self {
        self.compact = true;
        self
    }

    fn header(self, cx: &App) -> Stateful<Div> {
        let p = palette(cx);
        // `.modal-header`：右上角一抹强调色。GPUI 没有径向渐变，用斜向线性渐变近似。
        let base = p.bg_elev.blend(p.accent_soft.opacity(0.04));
        let glow = base.blend(p.accent_alt.opacity(0.11));
        // 只有一行标题时与右侧的关闭按钮对齐中线。
        let single_line = self.eyebrow.is_none() && self.description.is_none() && self.icon.is_none();
        let on_close = self.on_close;
        h_flex()
            .id("modal-header")
            .flex_none()
            .map(|d| if single_line { d.items_center() } else { d.items_start() })
            .gap(px(14.))
            .pt(px(18.))
            .px(px(20.))
            .pb(px(16.))
            .border_b_1()
            .border_color(p.border.opacity(0.8))
            .bg(linear_gradient(68., linear_color_stop(base, 0.5), linear_color_stop(glow, 1.)))
            .when(!self.fill, |d| d.rounded_t(INNER_RADIUS))
            // 无系统标题栏的独立窗口靠标题带拖动。
            .when(self.fill, |d| d.drags_window())
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(12.))
                    .children(self.icon.map(|i| icon_badge(i.icon().size(px(20.)), px(38.), cx)))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .children(self.eyebrow.map(|e| {
                                div()
                                    .mb(px(3.))
                                    .text_size(px(10.))
                                    .line_height(relative(1.2))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(p.accent_text)
                                    .child(e)
                            }))
                            .child(
                                div()
                                    .text_size(px(17.))
                                    .line_height(relative(1.3))
                                    .font_weight(FontWeight(680.))
                                    .text_color(p.text)
                                    .truncate()
                                    .child(self.title),
                            )
                            .children(self.description.map(|d| {
                                div()
                                    .mt(px(4.))
                                    .text_size(px(12.))
                                    .line_height(relative(1.45))
                                    .text_color(p.text_dim)
                                    .child(d)
                            })),
                    ),
            )
            .child(
                // 遮住下面的拖动区，否则 Windows 上按钮收不到点击（同主窗口标题栏）。
                div().flex_none().occlude().child(
                    Button::new("modal-close")
                        .ghost()
                        .icon(UiIcon::Close)
                        .with_size(px(17. / 0.75))
                        .size(px(32.))
                        .rounded(px(9.))
                        .text_color(p.text_dim)
                        .tooltip(tr("common.close"))
                        .on_click(on_close),
                ),
            )
    }

    /// 组装三段。`footer` 为页脚里的按钮（靠右排列）。
    pub fn render(self, body: Div, footer: Vec<AnyElement>, window: &Window, cx: &App) -> Div {
        let p = palette(cx);
        let (fill, compact) = (self.fill, self.compact);
        // 整个对话框不超过窗口高度的 85%（`max-height: 85vh`），减去标题带与页脚后留给正文。
        let header_h = if self.eyebrow.is_some() || self.description.is_some() { px(94.) } else { px(67.) };
        let max_body = (window.viewport_size().height * 0.85 - header_h - px(65.)).max(px(120.));
        let (pad_y, gap) = if compact { (px(14.), px(11.)) } else { (px(18.), px(14.)) };
        v_flex()
            .w_full()
            .text_size(px(14.))
            .text_color(p.text)
            .when(fill, |d| d.size_full())
            .child(self.header(cx))
            .child(
                div()
                    .min_h_0()
                    .map(|d| if fill { d.flex_1() } else { d.max_h(max_body) })
                    .overflow_y_scrollbar()
                    .child(body.flex().flex_col().px(px(20.)).py(pad_y).gap(gap)),
            )
            .child(
                // `.modal footer`
                h_flex()
                    .flex_none()
                    .pt(px(14.))
                    .px(px(20.))
                    .pb(px(16.))
                    .gap(px(10.))
                    .justify_end()
                    .border_t_1()
                    .border_color(p.border.opacity(0.82))
                    .bg(p.bg_elev.blend(p.bg.opacity(0.38)))
                    .when(!fill, |d| d.rounded_b(INNER_RADIUS))
                    .children(footer),
            )
    }
}

/// [`open_once`] 的视图发出的回答；None 表示取消。
pub struct Answer<A>(pub Option<A>);

/// 打开一个只回答一次的对话框：按钮、右上角关闭、Esc 任一先到为准，且一定会回调。
pub fn open_once<V, A>(
    view: Entity<V>,
    width: Pixels,
    on_result: impl Fn(Option<A>, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) where
    V: Render + EventEmitter<Answer<A>>,
    A: Clone + 'static,
{
    let on_result = Rc::new(on_result);
    let done = Rc::new(Cell::new(false));
    {
        let (on_result, done) = (on_result.clone(), done.clone());
        window
            .subscribe(&view, cx, move |_, ev: &Answer<A>, window, cx| {
                if !done.replace(true) {
                    window.close_dialog(cx);
                    on_result(ev.0.clone(), window, cx);
                }
            })
            .detach();
    }
    window.open_dialog(cx, move |dialog, _, cx| {
        let (on_result, done) = (on_result.clone(), done.clone());
        crate::style::dialog_frame(dialog, cx)
            .w(width)
            .overlay_closable(false)
            // 默认的回车会直接关掉对话框而不给出回答；必须明确点按钮。
            .on_ok(|_, _, _| false)
            .on_cancel(move |_, window, cx| {
                if !done.replace(true) {
                    // 等对话框关掉再回调，免得回调里新开的对话框被这次关闭误关。
                    let on_result = on_result.clone();
                    window.defer(cx, move |window, cx| on_result(None, window, cx));
                }
                true
            })
            .child(view.clone())
    });
}
