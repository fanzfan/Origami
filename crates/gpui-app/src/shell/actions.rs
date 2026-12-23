//! 全局快捷键（同 Tauri 版 App.tsx）：Cmd/Ctrl+, 打开设置，Cmd/Ctrl + = / - / 0 缩放。
//! macOS 用 Cmd，其他平台用 Ctrl。缩放是应用级动作，任何窗口都生效；
//! 打开设置由主窗口处理（它的根元素注册了 `OpenSettings`）。

use crate::settings::{clamp_scale, AppSettings, SCALE_STEP};
use gpui_kit::*;

gpui_kit::actions!(origami, [OpenSettings, ZoomIn, ZoomOut, ZoomReset]);
// 菜单栏动作，只在 macOS 上有（见 `menu.rs`）。
#[cfg(target_os = "macos")]
gpui_kit::actions!(
    origami,
    [About, Hide, HideOthers, ShowAll, Quit, CloseWindow, Minimize, Zoom, ToggleFullScreen]
);

pub fn init(cx: &mut App) {
    #[cfg(target_os = "macos")]
    cx.bind_keys([
        KeyBinding::new("cmd-,", OpenSettings, None),
        KeyBinding::new("cmd-=", ZoomIn, None),
        KeyBinding::new("cmd-+", ZoomIn, None),
        KeyBinding::new("cmd-shift-=", ZoomIn, None),
        KeyBinding::new("cmd--", ZoomOut, None),
        KeyBinding::new("cmd-_", ZoomOut, None),
        KeyBinding::new("cmd-0", ZoomReset, None),
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("cmd-h", Hide, None),
        KeyBinding::new("cmd-alt-h", HideOthers, None),
        KeyBinding::new("cmd-w", CloseWindow, None),
        KeyBinding::new("cmd-m", Minimize, None),
        KeyBinding::new("ctrl-cmd-f", ToggleFullScreen, None),
    ]);
    #[cfg(not(target_os = "macos"))]
    cx.bind_keys([
        KeyBinding::new("ctrl-,", OpenSettings, None),
        KeyBinding::new("ctrl-=", ZoomIn, None),
        KeyBinding::new("ctrl-+", ZoomIn, None),
        KeyBinding::new("ctrl-shift-=", ZoomIn, None),
        KeyBinding::new("ctrl--", ZoomOut, None),
        KeyBinding::new("ctrl-_", ZoomOut, None),
        KeyBinding::new("ctrl-0", ZoomReset, None),
    ]);
    cx.on_action(|_: &ZoomIn, cx| AppSettings::update(cx, |s| s.scale = clamp_scale(s.scale + SCALE_STEP)));
    cx.on_action(|_: &ZoomOut, cx| AppSettings::update(cx, |s| s.scale = clamp_scale(s.scale - SCALE_STEP)));
    cx.on_action(|_: &ZoomReset, cx| AppSettings::update(cx, |s| s.scale = 1.0));
}
