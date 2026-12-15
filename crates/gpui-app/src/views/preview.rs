//! 条目预览弹窗（对应 Tauri 版 dialogs.tsx 的 `PreviewModal`）。负责人：browser 模块。
//!
//! 约定：主窗口收到 `AppAction::Preview(entry)` 后调用 `open_preview`。
//! 引擎接口：`origami_core::preview::preview_entry`。

use gpui_kit::*;
use std::path::PathBuf;

pub fn open_preview(
    archive: PathBuf,
    entry: String,
    password: Option<String>,
    encoding: String,
    window: &mut Window,
    cx: &mut App,
) {
    let _ = (archive, entry, password, encoding, window, cx);
}
