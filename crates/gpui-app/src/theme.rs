//! 把设置里的外观（深浅模式、主题配色、字体、缩放）应用到 gpui-component 的 Theme。
//!
//! 配色照搬 Tauri 版 `src/styles.css`：每个主题一套完整的浅色 / 深色调色板（背景、
//! 前景、边框、强调色等），不是只换强调色。`apply_theme` 先按深浅模式加载组件库的
//! 默认主题，再用调色板覆盖颜色，并设置字体、字号（rem 随缩放变化）与圆角。
//!
//! 视图需要组件库主题里没有的颜色（柔和强调底色、强调文字色、成功色等）时，
//! 读 [`palette`]。

use crate::settings::{AppSettings, Settings, FONTS};
use gpui_kit::component::{Colorize, Theme, ThemeColor, ThemeMode};
use gpui_kit::*;
use std::sync::OnceLock;

/// 一套界面配色（对应 styles.css 的 CSS 变量）。
#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub dark: bool,
    /// --bg：窗口背景
    pub bg: Hsla,
    /// --bg-elev：卡片 / 弹层背景
    pub bg_elev: Hsla,
    /// --bg-hover
    pub bg_hover: Hsla,
    /// --bg-active
    pub bg_active: Hsla,
    /// --border
    pub border: Hsla,
    /// --text
    pub text: Hsla,
    /// --text-dim：次要文字
    pub text_dim: Hsla,
    /// --accent：强调色
    pub accent: Hsla,
    /// --accent-alt：渐变第二色
    pub accent_alt: Hsla,
    /// --primary-start / --primary-end：主按钮渐变
    pub primary_start: Hsla,
    pub primary_end: Hsla,
    /// --accent-soft：柔和强调底色（选中、拖放区）
    pub accent_soft: Hsla,
    /// --accent-text：强调文字 / 图标色
    pub accent_text: Hsla,
    /// --danger
    pub danger: Hsla,
    /// --ok
    pub ok: Hsla,
}

/// 13 个颜色：bg, bg-elev, bg-hover, bg-active, border, text, text-dim, accent,
/// accent-alt, primary-start, primary-end, accent-soft, accent-text。
type Raw = [u32; 13];

/// 主题 key → (浅色, 深色)。与 `settings::THEMES` 的 key 一一对应。
const PALETTES: [(&str, Raw, Raw); 6] = [
    (
        "default",
        [0xf4f7fc, 0xffffff, 0xedf2f9, 0xe3eaf5, 0xdfe5f0, 0x182033, 0x70798e, 0x5b5fef, 0x2f8df4, 0x4c46d9, 0x176bc9, 0xeef0ff, 0x4d51d8],
        [0x111522, 0x191f2e, 0x222a3b, 0x2a3448, 0x2b354a, 0xf2f5ff, 0x9ba7bd, 0x7a7df7, 0x4da4ff, 0x514bd4, 0x176bc1, 0x272b50, 0xc1c3ff],
    ),
    (
        "ocean",
        [0xf2f8f9, 0xfbfdfd, 0xe7f1f3, 0xdae9ed, 0xd0e1e5, 0x17323a, 0x60767d, 0x147d92, 0x2f8fa3, 0x0e6f83, 0x277f95, 0xdcedf1, 0x0d6577],
        [0x0f1b20, 0x17262c, 0x20323a, 0x283e47, 0x2d444d, 0xedf7f8, 0x97adb4, 0x55b7c8, 0x78c6d3, 0x146a7b, 0x237587, 0x183944, 0x8cd5df],
    ),
    (
        "forest",
        [0xf4f7f2, 0xfcfdfb, 0xeaf0e6, 0xdfe8da, 0xd5e0d0, 0x263326, 0x687668, 0x507b4d, 0x7b8f45, 0x3e6c42, 0x657b37, 0xe2ecde, 0x3e673d],
        [0x151c15, 0x1d281e, 0x273329, 0x303f31, 0x394b3a, 0xf1f6ef, 0xa2b09f, 0x84b27c, 0xa6b96b, 0x497647, 0x64793a, 0x293d29, 0xb2d1aa],
    ),
    (
        "grape",
        [0xf8f5f8, 0xfefcfe, 0xf1eaf1, 0xeadfeb, 0xe4d9e4, 0x332a34, 0x7d6f7e, 0x875389, 0xaa657d, 0x704474, 0x8d526a, 0xf1e2ee, 0x744477],
        [0x1d171e, 0x281f29, 0x342837, 0x413244, 0x4d3b50, 0xfaf2fa, 0xb4a3b4, 0xc18abe, 0xd49aaa, 0x714d76, 0x89566b, 0x402c40, 0xddb5db],
    ),
    (
        "rose",
        [0xfbf5f3, 0xfffdfc, 0xf7eae7, 0xf0dedb, 0xead7d3, 0x382a2b, 0x886f70, 0xb85b6a, 0xc97861, 0xa94b5c, 0xae5c4c, 0xf7e1e3, 0x9f4858],
        [0x201717, 0x2c2020, 0x38292a, 0x463335, 0x523e3f, 0xfff3f1, 0xbaa5a4, 0xdc8a94, 0xe59c84, 0x864854, 0x995646, 0x482c31, 0xefb3ba],
    ),
    (
        "slate",
        [0xf4f6f7, 0xfdfefe, 0xeaf0f2, 0xdfe7ea, 0xd5dfe3, 0x273138, 0x68777f, 0x5d7280, 0x80939e, 0x485d6a, 0x667984, 0xe3eaed, 0x4c626f],
        [0x161b1e, 0x1f272c, 0x29343a, 0x344148, 0x3c4a52, 0xf1f5f6, 0xa5b0b6, 0x93a8b3, 0xb1bec4, 0x526772, 0x637780, 0x303d44, 0xc0d0d7],
    ),
];

/// 1rem 在 100% 缩放时的像素数。Tauri 版根字号 14px、正文 13px；GPUI 组件按 rem 排版，
/// 取 15px 让组件里 `text_sm` 一级的文字落在 13px 左右。
const BASE_REM: f32 = 15.0;

fn c(x: u32) -> Hsla {
    rgb(x).into()
}

/// 主题 key + 深浅 → 调色板；未知 key 退回默认主题。
pub fn palette_for(theme: &str, dark: bool) -> Palette {
    let (_, light, dark_raw) = PALETTES.iter().find(|p| p.0 == theme).unwrap_or(&PALETTES[0]);
    let r = if dark { dark_raw } else { light };
    Palette {
        dark,
        bg: c(r[0]),
        bg_elev: c(r[1]),
        bg_hover: c(r[2]),
        bg_active: c(r[3]),
        border: c(r[4]),
        text: c(r[5]),
        text_dim: c(r[6]),
        accent: c(r[7]),
        accent_alt: c(r[8]),
        primary_start: c(r[9]),
        primary_end: c(r[10]),
        accent_soft: c(r[11]),
        accent_text: c(r[12]),
        danger: c(0xe5484d),
        ok: c(0x30a46c),
    }
}

/// 当前生效的调色板（`apply_theme` 写入）。
struct ActivePalette(Palette);
impl Global for ActivePalette {}

/// 当前调色板。`apply_theme` 之前调用时按默认主题浅色返回。
pub fn palette(cx: &App) -> Palette {
    cx.try_global::<ActivePalette>().map(|p| p.0).unwrap_or_else(|| palette_for("default", false))
}

/// 设置里的模式是否解析为深色（system 跟随系统外观）。
pub fn is_dark(mode: &str, cx: &App) -> bool {
    match mode {
        "dark" => true,
        "light" => false,
        _ => matches!(cx.window_appearance(), WindowAppearance::Dark | WindowAppearance::VibrantDark),
    }
}

/// 本机已安装的字体名（只枚举一次）。
fn installed_fonts(cx: &App) -> &'static [String] {
    static FONTS_CACHE: OnceLock<Vec<String>> = OnceLock::new();
    FONTS_CACHE.get_or_init(|| cx.text_system().all_font_names())
}

/// 设置里的字体 key → 本机存在的第一个候选字体；`.SystemUIFont` 由 GPUI 映射到系统字体，总是可用。
pub fn resolve_font(key: &str, cx: &App) -> SharedString {
    let candidates = FONTS.iter().find(|f| f.0 == key).map(|f| f.1).unwrap_or(FONTS[0].1);
    for name in candidates {
        if name.starts_with('.') {
            return SharedString::from(*name);
        }
        if installed_fonts(cx).iter().any(|f| f.eq_ignore_ascii_case(name)) {
            return SharedString::from(*name);
        }
    }
    ".SystemUIFont".into()
}

/// 应用外观设置。`settings::apply` 在启动和每次设置变化时调用，之后会刷新所有窗口。
pub fn apply_theme(s: &Settings, cx: &mut App) {
    let dark = is_dark(&s.mode, cx);
    let p = palette_for(&s.theme, dark);
    cx.set_global(ActivePalette(p));

    // 组件库的内置文案（标题栏按钮提示、日期选择等）跟随界面语言。
    gpui_kit::component::set_locale(if crate::i18n::lang() == crate::i18n::Lang::Zh { "zh-CN" } else { "en" });

    // 先切换深浅模式（会重新加载组件库默认主题），再覆盖颜色与字体。
    Theme::change(if dark { ThemeMode::Dark } else { ThemeMode::Light }, None, cx);
    let font = resolve_font(&s.font, cx);
    let scale = crate::settings::clamp_scale(s.scale);
    Theme::update(cx, |t| {
        apply_palette(&mut t.colors, &p);
        t.font_family = font;
        t.font_size = px(BASE_REM * scale);
        // Tauri 版按钮、输入框 10px 圆角，对话框 16px。
        t.radius = crate::style::CONTROL_RADIUS;
        t.radius_lg = px(16.);
        // Tauri 版的滚动条在内容超出时一直可见，用户看得出下面还有内容。
        t.scrollbar_mode = gpui_kit::base::ScrollbarMode::Always;
    });
    // 组件库的窗口根节点会用这个 token 先铺一层不透明底色，把云母 / 亚克力整个盖住。
    // 各窗口的底色都由自己的根视图画（见 `material::root_background_alpha`），这里改成透明。
    // 不能写进上面的闭包：`Theme::update` 会把 token 的改动同步回 `colors.background`，
    // 而输入框、色调计算仍要用那个实色。
    Theme::global_mut(cx).tokens.background = gpui_kit::transparent_black().into();
}

fn apply_palette(t: &mut ThemeColor, p: &Palette) {
    let white = c(0xffffff);
    let primary = p.primary_start.mix_oklab(p.primary_end, 0.5);
    // 主按钮常态是渐变（style::BrandButton），悬停时组件库换成纯色；取渐变中间色略提亮，
    // 对应 Tauri 的 `filter: brightness(1.04)`。
    let primary_hover = primary.mix_oklab(white, 0.94);
    let primary_active = primary.mix_oklab(p.text, 0.88);

    t.background = p.bg;
    t.foreground = p.text;
    t.border = p.border;
    t.input = p.border;
    t.ring = p.accent;
    t.caret = p.accent;
    t.muted = p.bg_hover;
    t.muted_foreground = p.text_dim;
    // 菜单项、下拉项的高亮（`.ctxmenu button:hover`）。
    t.accent = p.accent_soft;
    t.accent_foreground = p.accent_text;
    t.link = p.accent_text;
    t.link_hover = p.accent;
    t.link_active = p.accent;
    t.selection = p.accent.opacity(0.28);

    t.primary = primary;
    t.primary_hover = primary_hover;
    t.primary_active = primary_active;
    t.primary_foreground = white;
    t.button_primary = primary;
    t.button_primary_hover = primary_hover;
    t.button_primary_active = primary_active;
    t.button_primary_foreground = white;

    t.secondary = p.bg_elev;
    t.secondary_hover = p.bg_hover;
    t.secondary_active = p.bg_active;
    t.secondary_foreground = p.text;
    t.button = p.bg_elev;
    t.button_hover = p.bg_hover;
    t.button_active = p.bg_active;
    t.button_foreground = p.text;
    t.button_secondary = p.bg_elev;
    t.button_secondary_hover = p.bg_hover;
    t.button_secondary_active = p.bg_active;
    t.button_secondary_foreground = p.text;

    t.danger = p.danger;
    t.success = p.ok;

    // 对话框遮罩：`.overlay` 的 `color-mix(#101425 42%, transparent)`。
    t.overlay = c(0x101425).opacity(0.42);
    t.popover = p.bg_elev;
    t.popover_foreground = p.text;
    t.title_bar = p.bg;
    t.title_bar_border = p.border.opacity(0.6);
    t.window_border = p.border;
    t.sidebar = p.bg;
    t.sidebar_border = p.border;
    t.sidebar_foreground = p.text;
    t.status_bar = p.bg;
    t.status_bar_border = p.border;

    t.list = p.bg_elev;
    t.list_hover = p.bg_hover;
    t.list_active = p.accent_soft;
    t.list_active_border = p.accent;
    t.list_even = p.bg_elev;
    t.list_head = p.bg;
    t.table = p.bg_elev;
    t.table_hover = p.bg_hover;
    t.table_active = p.accent_soft;
    t.table_active_border = p.accent;
    t.table_even = p.bg_elev;
    t.table_head = p.bg;
    t.table_head_foreground = p.text_dim;
    t.table_row_border = p.border.opacity(0.6);

    t.tab_bar = p.bg_hover;
    t.tab = p.bg_hover;
    t.tab_active = p.bg_elev;
    t.tab_active_foreground = p.text;
    t.tab_foreground = p.text_dim;

    t.progress_bar = p.accent;
    t.slider_bar = p.accent;
    t.slider_thumb = white;
    t.switch = p.bg_active;
    t.scrollbar_thumb = p.bg_active;
    t.scrollbar_thumb_hover = p.border;
    t.drag_border = p.accent;
    t.drop_target = p.accent.opacity(0.12);
}

/// 系统外观变化时调用：模式为“跟随系统”才重新应用。各窗口用
/// `cx.observe_window_appearance` 接到变化后调用它。
pub fn on_system_appearance_changed(cx: &mut App) {
    let s = AppSettings::get(cx).clone();
    if s.mode == "system" {
        let want_dark = is_dark("system", cx);
        if want_dark != palette(cx).dark {
            apply_theme(&s, cx);
            cx.refresh_windows();
        }
    }
}

#[cfg(test)]
mod tests {
    // 不能 `use super::*`：gpui_kit 的 glob 里有 GPUI 的 test 宏，会遮住内置 #[test]。
    use super::PALETTES;

    #[test]
    fn every_theme_has_a_palette() {
        for (key, _, _) in crate::settings::THEMES {
            assert!(PALETTES.iter().any(|p| p.0 == key), "主题 {key} 缺少调色板");
        }
    }
}
