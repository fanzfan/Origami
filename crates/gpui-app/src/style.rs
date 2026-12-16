//! 视觉样式助手：把 Tauri 版 `styles.css` 里反复出现的阴影、渐变、卡片和对话框外框
//! 集中在这里，各视图调用同一套取值，避免各写各的。
//!
//! 对应关系：
//! - [`surface_shadow`] ↔ `--surface-shadow`（卡片、列表、浮起面板）；
//! - [`overlay_shadow`] ↔ `--shadow`（对话框、右键菜单、提示条）；
//! - [`primary_background`] ↔ `.btn.primary` 的 135° 渐变，[`BrandButton::brand`] 再加上带强调色的投影；
//! - [`dialog_frame`] ↔ `.modal`（16px 圆角、强调色调的描边、`--shadow`）。
//!
//! GPUI 没有元素级的 `backdrop-filter`，毛玻璃只能靠窗口材质；这里用半透明底色加投影近似。

use crate::theme::{palette, Palette};
use gpui_kit::component::button::Button;
use gpui_kit::component::dialog::Dialog;
use gpui_kit::*;

/// 按钮、输入框的圆角（`.btn` / `input` 的 10px）。
pub const CONTROL_RADIUS: Pixels = px(10.);
/// 工具栏按钮高度（`.btn` 的 `min-height: 34px`，略收到 32 以适配 GPUI 的行高）。
pub const CONTROL_HEIGHT: Pixels = px(32.);

/// 主色调的阴影色：浅色主题取 `rgba(48, 61, 98, a)` 一类的蓝灰，深色主题取纯黑。
fn shade(p: &Palette, light_alpha: f32, dark_alpha: f32) -> Hsla {
    if p.dark {
        hsla(0., 0., 0., dark_alpha)
    } else {
        // rgb(46, 58, 95) ≈ Tauri 各处阴影的蓝灰色。
        let c: Hsla = rgb(0x2e3a5f).into();
        c.opacity(light_alpha)
    }
}

/// `--surface-shadow`：`0 12px 34px rgba(48,61,98,.08)`（深色 `0 12px 36px rgba(0,0,0,.24)`）。
pub fn surface_shadow(p: &Palette) -> Vec<BoxShadow> {
    vec![BoxShadow::new(px(0.), px(12.), shade(p, 0.08, 0.24)).blur_radius(px(if p.dark { 36. } else { 34. }))]
}

/// `--shadow`：`0 18px 56px rgba(44,56,92,.14)`（深色 `0 18px 58px rgba(0,0,0,.52)`）。
/// 另加一层贴边的细阴影，让浮层边缘在浅色背景上也清楚。
pub fn overlay_shadow(p: &Palette) -> Vec<BoxShadow> {
    vec![
        BoxShadow::new(px(0.), px(18.), shade(p, 0.14, 0.52)).blur_radius(px(if p.dark { 58. } else { 56. })),
        BoxShadow::new(px(0.), px(2.), shade(p, 0.06, 0.3)).blur_radius(px(6.)),
    ]
}

/// 面包屑一类的轻浮起：`0 5px 18px color-mix(text 4%)`。
pub fn soft_shadow(p: &Palette) -> Vec<BoxShadow> {
    vec![BoxShadow::new(px(0.), px(5.), p.text.opacity(if p.dark { 0.12 } else { 0.04 })).blur_radius(px(18.))]
}

/// 主按钮的强调色投影：`0 7px 18px color-mix(accent 25%)`。
pub fn accent_glow(p: &Palette) -> Vec<BoxShadow> {
    vec![BoxShadow::new(px(0.), px(6.), p.accent.opacity(if p.dark { 0.32 } else { 0.25 })).blur_radius(px(16.))]
}

/// 对话框内容区里的主按钮用的紧凑投影：组件库的对话框内容区会裁掉超出边界的部分，
/// 大范围的投影会被切出一道硬边。
pub fn accent_glow_compact(p: &Palette) -> Vec<BoxShadow> {
    vec![BoxShadow::new(px(0.), px(2.), p.accent.opacity(if p.dark { 0.32 } else { 0.24 })).blur_radius(px(6.))]
}

/// 小图标底块的投影：`0 5px 14px color-mix(accent 10%)`。
pub fn tile_shadow(p: &Palette) -> Vec<BoxShadow> {
    vec![BoxShadow::new(px(0.), px(5.), p.accent.opacity(0.10)).blur_radius(px(14.))]
}

/// `.btn.primary` 的背景：`linear-gradient(135deg, primary-start, primary-end)`。
pub fn primary_background(p: &Palette) -> Background {
    linear_gradient(135., linear_color_stop(p.primary_start, 0.), linear_color_stop(p.primary_end, 1.))
}

/// 进度条、滑块的强调渐变：`linear-gradient(90deg, accent, accent-alt)`。
pub fn accent_background(p: &Palette) -> Background {
    linear_gradient(90., linear_color_stop(p.accent, 0.), linear_color_stop(p.accent_alt, 1.))
}

/// `.modal-icon` 一类图标底块的背景：柔和强调色到卡片色的渐变。
pub fn tile_background(p: &Palette) -> Background {
    linear_gradient(145., linear_color_stop(p.accent_soft, 0.), linear_color_stop(p.accent_soft.blend(p.bg_elev.opacity(0.42)), 1.))
}

/// 图标底块的描边色：`color-mix(border 62%, accent 38%)`。
pub fn tile_border(p: &Palette) -> Hsla {
    p.border.blend(p.accent.opacity(0.38))
}

/// 卡片描边：`color-mix(border, accent)`，`accent` 为强调色占比。
pub fn tinted_border(p: &Palette, accent: f32) -> Hsla {
    p.border.blend(p.accent.opacity(accent))
}

/// 按钮的统一外形：Tauri 的 10px 圆角与 32px 高度。
pub trait ControlShape: Styled + Sized {
    fn control(self) -> Self {
        self.h(CONTROL_HEIGHT).px(px(12.)).rounded(CONTROL_RADIUS)
    }
}
impl ControlShape for Button {}

/// 主按钮加渐变与强调色投影。
///
/// Button 渲染时会用调用方的样式覆盖默认背景，所以渐变能生效；但禁用态也会被覆盖，
/// 因此只在可用时加，禁用时保持组件库的灰色禁用样式。悬停时组件库换成纯色的
/// `button_primary_hover`，主题里把它设成渐变的中间色，切换不突兀。
pub trait BrandButton: Styled + Sized {
    fn brand(self, enabled: bool, cx: &App) -> Self {
        if !enabled {
            return self;
        }
        let p = palette(cx);
        self.bg(primary_background(&p)).shadow(accent_glow(&p)).font_weight(FontWeight::SEMIBOLD)
    }

    /// 同 [`BrandButton::brand`]，投影换成紧凑版，用在对话框内容区里（见 [`accent_glow_compact`]）。
    fn brand_compact(self, enabled: bool, cx: &App) -> Self {
        if !enabled {
            return self;
        }
        let p = palette(cx);
        self.bg(primary_background(&p)).shadow(accent_glow_compact(&p)).font_weight(FontWeight::SEMIBOLD)
    }
}
impl BrandButton for Button {}

/// 对话框外框（`.modal`）：16px 圆角、带强调色调的描边、`--shadow` 投影。
pub fn dialog_frame(dialog: Dialog, cx: &App) -> Dialog {
    let p = palette(cx);
    dialog
        .rounded(px(16.))
        .border_color(tinted_border(&p, 0.26))
        .bg(p.bg_elev)
        .shadow(overlay_shadow(&p))
}

/// 窗口右上角的强调色光晕（`.app` 背景里的 `radial-gradient(circle at 88% -12%, accent-alt 10%)`）。
///
/// GPUI 没有径向渐变，用一个放在窗口外上方的圆、只画它的大范围模糊投影来近似。
/// 绝对定位、无事件处理，不挡点击。
pub fn corner_glow(p: &Palette) -> impl IntoElement {
    let size = px(520.);
    div()
        .absolute()
        .top(-size * 0.85)
        .right(-size * 0.2)
        .size(size)
        .rounded_full()
        .shadow(vec![BoxShadow::new(px(0.), px(0.), p.accent_alt.opacity(if p.dark { 0.16 } else { 0.13 }))
            .blur_radius(px(260.))
            .spread_radius(px(40.))])
}

/// 主窗口标题栏高度。Tauri 版是 48px；GPUI 的窗口控制按钮宽度固定 34px，取 44px 比例更协调。
pub const TITLE_BAR_HEIGHT: Pixels = px(44.);
