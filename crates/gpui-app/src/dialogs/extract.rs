//! 解压对话框（Tauri 版 `ExtractDialog`）。负责人：dialogs 模块。
//! 表单应做成可嵌入的组件，`ask` 窗口复用同一个表单。

use gpui_kit::*;
use std::path::PathBuf;

/// `entry_count == 0` 表示全部解压。确认时回调 `(目标目录, 是否智能解压)`。
pub fn open(
    archive: PathBuf,
    entry_count: usize,
    on_confirm: impl Fn(PathBuf, bool, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let _ = (archive, entry_count, on_confirm, window, cx);
}
