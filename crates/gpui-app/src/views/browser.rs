//! 归档浏览（对应 Tauri 版 `Browser.tsx` + `PathBar.tsx` + `useVirtualRows.ts` + `EntryProperties`）。
//! 负责人：browser 模块。
//!
//! 约定：
//! - `ArchiveBrowser::new(archive, window, cx)` 创建；换归档时主窗口重建一个新实例。
//! - 用户操作通过 `cx.emit(AppAction::…)` 交给主窗口（解压、测试、预览、外部打开、
//!   添加、删除、换编码、跳到真实目录、当前目录变化）。
//! - `set_loading` 由主窗口在重新读取（换编码 / 增删后刷新）时调用。

use crate::model::{AppAction, LoadedArchive};
use gpui_kit::*;

pub struct ArchiveBrowser {
    archive: LoadedArchive,
    loading: bool,
    cwd: String,
}

impl EventEmitter<AppAction> for ArchiveBrowser {}

impl ArchiveBrowser {
    pub fn new(archive: LoadedArchive, _window: &mut Window, _cx: &mut Context<Self>) -> Self {
        Self { archive, loading: false, cwd: String::new() }
    }

    pub fn set_loading(&mut self, loading: bool, cx: &mut Context<Self>) {
        self.loading = loading;
        cx.notify();
    }

    /// 包内当前目录（"" = 根，否则形如 "a/b/"）。
    pub fn cwd(&self) -> String {
        self.cwd.clone()
    }

    pub fn archive(&self) -> &LoadedArchive {
        &self.archive
    }
}

impl Render for ArchiveBrowser {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(format!("TODO browser: {} entries", self.archive.info.entries.len()))
    }
}
