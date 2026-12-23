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
#[cfg(target_os = "windows")]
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

/// 根节点背景的不透明度，没有材质时为 1.0。
///
/// 这里有意与 Tauri 版不同：它的 `.app` 不论哪种材质都再铺一层 88% 的底色，和材质自己的
/// 色调叠加后几乎不透明（默认设置下合计约 99%），材质看不出来，透明度滑块也不起作用。
/// - Windows 亚克力：窗口色调已经按「不透明度」设置混入主题底色，根节点不再上底色，
///   滑块的数值就是最终效果；
/// - Windows 云母：系统给的是按壁纸着色的底，铺半层主题底色保留主题色相；
/// - macOS 毛玻璃：GPUI 的 `Blurred` 去掉了系统材质自带的底色和增饱和，只剩模糊，色调全靠
///   这一层。88% 几乎看不出模糊，取 75%；这个值没有在真机上看过，需要时在这里调。
pub fn root_background_alpha(s: &Settings) -> f32 {
    if !effects_on(s) {
        1.0
    } else if !cfg!(target_os = "windows") {
        0.75
    } else if s.material == "mica" {
        0.5
    } else {
        0.0
    }
}

/// 亚克力不透明度（10..=95，单位 %）→ 0..=255，同 Tauri 版 `Math.round(v / 100 * 255)`。
/// 只有 Windows 亚克力用到；其他平台仅测试调用。
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn acrylic_alpha(opacity_percent: u8) -> u8 {
    let v = opacity_percent.clamp(crate::settings::ACRYLIC_OPACITY_MIN, crate::settings::ACRYLIC_OPACITY_MAX);
    ((v as f32 / 100.0) * 255.0).round() as u8
}

/// 按设置给窗口施加材质；主窗口在创建后和设置变化时调用。
pub fn apply(s: &Settings, window: &mut Window, cx: &mut App) {
    #[cfg(target_os = "windows")]
    {
        let hwnd = super::window_hwnd(window);
        if let Some(h) = hwnd {
            dwm::set_dark_mode(h, crate::theme::palette(cx).dark);
        }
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
                    // GPUI 切回不透明时不会撤掉云母的系统背景。
                    dwm::clear_backdrop(h);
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

/// GPUI 没有代劳的两个 DWM 窗口属性；旧系统不认识时返回错误，忽略即可。
#[cfg(target_os = "windows")]
mod dwm {
    use std::ffi::c_void;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWINDOWATTRIBUTE,
    };

    fn set(hwnd: isize, attr: DWMWINDOWATTRIBUTE, value: u32) {
        // SAFETY: 两个属性都是 4 字节（BOOL / 枚举），指针在调用期间有效。
        unsafe {
            let _ = DwmSetWindowAttribute(
                HWND(hwnd as *mut c_void),
                attr,
                &value as *const u32 as *const c_void,
                std::mem::size_of::<u32>() as u32,
            );
        }
    }

    /// 云母的明暗跟随这个属性，而 GPUI 只按系统外观设置它；应用里单独选了浅色 / 深色时要改过来。
    pub fn set_dark_mode(hwnd: isize, dark: bool) {
        set(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, dark as u32);
    }

    /// 撤掉系统背景（DWMSBT_NONE）。
    pub fn clear_backdrop(hwnd: isize) {
        set(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, 1);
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
