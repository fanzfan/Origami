//! 把设置里的外观（深浅模式、主题强调色、字体、缩放）应用到 gpui-component 的 Theme。
//! 由主窗口模块（shell）实现。

use crate::settings::Settings;
use gpui_kit::*;

/// 应用外观设置。`settings::apply` 在启动和每次设置变化时调用，之后会刷新所有窗口。
pub fn apply_theme(s: &Settings, cx: &mut App) {
    // TODO(shell)：mode → ThemeMode（system 跟随系统），theme → primary 等强调色，
    // font → font_family，scale → font_size / rem。
    let _ = (s, cx);
}
