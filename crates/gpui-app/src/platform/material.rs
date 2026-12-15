//! 窗口材质（Win11 亚克力 / 云母，macOS 毛玻璃）。负责人：platform 模块。
//!
//! 对应 Tauri 版 `settings.ts` 的 `applyWindowEffects` + 后端 `set_acrylic`：
//! - Windows 亚克力：先把 GPUI 窗口切到透明背景，再用 `winmat::apply_acrylic` 走旧版
//!   accent 通道施加可调透明度的亚克力（色调取主题背景色，alpha = 设置的不透明度）；
//! - Windows 云母：GPUI 自带 `WindowBackgroundAppearance::MicaBackdrop`（DWM 系统背景）；
//! - macOS：亚克力 / 云母统一为毛玻璃（`Blurred`）；
//! - 无，或其它平台：不透明。
//!
//! 注意：窗口背景透明后，界面根节点自己的背景也必须半透明才看得到材质。
//! 由 shell 在根节点用 [`root_background`]（或 [`root_background_alpha`]）上色。

use crate::settings::Settings;
use gpui_kit::component::ActiveTheme;
use gpui_kit::*;

/// 当前平台是否支持窗口材质（设置界面据此决定是否显示材质选项）。
pub fn supported() -> bool {
    cfg!(any(target_os = "windows", target_os = "macos"))
}

/// 材质是否生效（设置开启且平台支持）。
pub fn effects_on(s: &Settings) -> bool {
    supported() && s.material != "none"
}

/// 根节点背景的不透明度：材质生效时与 Tauri 版 CSS 一致取 88%（`.app` 的
/// `color-mix(var(--bg) 88%, transparent)`），否则 1.0。
pub fn root_background_alpha(s: &Settings) -> f32 {
    if effects_on(s) {
        0.88
    } else {
        1.0
    }
}

/// 根节点应使用的背景色：主题背景色乘上 [`root_background_alpha`]。
pub fn root_background(s: &Settings, cx: &App) -> Hsla {
    cx.theme().background.opacity(root_background_alpha(s))
}

/// 亚克力不透明度（10..=95，单位 %）→ 0..=255，同 Tauri 版 `Math.round(v / 100 * 255)`。
pub fn acrylic_alpha(opacity_percent: u8) -> u8 {
    let v = opacity_percent.clamp(crate::settings::ACRYLIC_OPACITY_MIN, crate::settings::ACRYLIC_OPACITY_MAX);
    ((v as f32 / 100.0) * 255.0).round() as u8
}

/// 按设置给窗口施加材质；主窗口在创建后和设置变化时调用。
pub fn apply(s: &Settings, window: &mut Window, cx: &mut App) {
    #[cfg(target_os = "windows")]
    {
        let hwnd = super::window_hwnd(window);
        match s.material.as_str() {
            "acrylic" => {
                // GPUI 只有“透明”能保证合成时带 alpha；随后覆盖为自定义色调的 accent 亚克力。
                window.set_background_appearance(WindowBackgroundAppearance::Transparent);
                if let Some(h) = hwnd {
                    let bg: Rgba = cx.theme().background.into();
                    let to8 = |c: f32| (c.clamp(0.0, 1.0) * 255.0).round() as u8;
                    let alpha = acrylic_alpha(s.acrylic_opacity);
                    if super::winmat::apply_acrylic(h, to8(bg.r), to8(bg.g), to8(bg.b), alpha).is_err() {
                        // 旧系统没有该接口：保持不透明。
                        window.set_background_appearance(WindowBackgroundAppearance::Opaque);
                    }
                }
            }
            "mica" => {
                // 先撤掉可能残留的 accent 亚克力，再交给 DWM 的云母。
                if let Some(h) = hwnd {
                    let _ = super::winmat::clear_acrylic(h);
                }
                window.set_background_appearance(WindowBackgroundAppearance::MicaBackdrop);
            }
            _ => {
                if let Some(h) = hwnd {
                    let _ = super::winmat::clear_acrylic(h);
                }
                window.set_background_appearance(WindowBackgroundAppearance::Opaque);
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        let _ = cx;
        window.set_background_appearance(if s.material == "none" {
            WindowBackgroundAppearance::Opaque
        } else {
            WindowBackgroundAppearance::Blurred
        });
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let _ = (s, window, cx);
    }
}

/// 把窗口的 Win11 系统描边染成 `color` 并确保圆角（Tauri 版 `set_window_border_color`，
/// 用于铺满整窗的无装饰卡片窗口）。其它平台为空操作。
pub fn set_border_color(color: Hsla, window: &Window) {
    #[cfg(target_os = "windows")]
    {
        if let Some(h) = super::window_hwnd(window) {
            let c: Rgba = color.into();
            let to8 = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
            super::winmat::apply_rounded_frame(h, to8(c.r), to8(c.g), to8(c.b));
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (color, window);
    }
}

#[cfg(test)]
mod tests {
    use super::acrylic_alpha;

    #[test]
    fn acrylic_alpha_matches_tauri() {
        assert_eq!(acrylic_alpha(90), 230);
        assert_eq!(acrylic_alpha(10), 26);
        assert_eq!(acrylic_alpha(0), 26); // 夹到下限 10%
        assert_eq!(acrylic_alpha(100), 242); // 夹到上限 95%
    }
}
