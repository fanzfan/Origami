//! 右下角提示（对应 Tauri 版 App 的 toasts）。由主窗口模块负责实现外观。
//!
//! 约定：任何模块要提示用户都调 `toast::push(window, cx, kind, text)`。

use crate::model::ToastKind;
use gpui_kit::*;

/// 弹一条提示，约 4 秒后自动消失。
pub fn push(window: &mut Window, cx: &mut App, kind: ToastKind, text: impl Into<String>) {
    // TODO(shell)：用 gpui-component 的 notification 实现。
    let _ = (window, cx);
    eprintln!("[toast {kind:?}] {}", text.into());
}
