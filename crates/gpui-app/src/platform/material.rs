//! 窗口材质（Win11 亚克力 / 云母，macOS 毛玻璃）。负责人：platform 模块。

use crate::settings::Settings;
use gpui_kit::*;

/// 按设置给窗口施加材质；主窗口在创建后和设置变化时调用。
pub fn apply(s: &Settings, window: &mut Window, cx: &mut App) {
    let _ = (s, window, cx);
}
