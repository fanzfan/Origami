//! 独立的“压缩 / 解压设置”窗口（Tauri 版 `AskDialog.tsx`），由 `--compress=ask` /
//! `--extract=ask` 启动。负责人：dialogs 模块（复用 extract / create 表单）。

use gpui_kit::*;
use std::path::PathBuf;

#[derive(Clone, Debug)]
pub enum AskTask {
    /// 每个归档逐个解压到用户选的位置。
    Extract(Vec<PathBuf>),
    /// 把这些文件压缩成一个归档。
    Compress(Vec<PathBuf>),
}

/// 打开 ask 窗口；确认后在窗口内显示进度，完成后关闭（最后一个窗口关闭时应用退出）。
pub fn open_ask_window(task: AskTask, cx: &mut App) {
    let _ = (task, cx);
}
