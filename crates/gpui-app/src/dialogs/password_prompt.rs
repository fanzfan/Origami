//! 输入密码（Tauri 版 `PasswordPrompt`）。负责人：dialogs 模块。

use gpui_kit::*;

/// 用户确认时回调 `Some(密码)`，取消时回调 `None`。
pub fn open(on_result: impl Fn(Option<String>, &mut Window, &mut App) + 'static, window: &mut Window, cx: &mut App) {
    let _ = (on_result, window, cx);
}
