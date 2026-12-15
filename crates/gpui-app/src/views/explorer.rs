//! 文件系统浏览（对应 Tauri 版 `FileExplorer.tsx` 与后端 `list_dir`）。负责人：explorer 模块。
//!
//! 约定：
//! - `FileExplorer::new(window, cx)` 创建；`navigate(path)` 进入目录：None = 主目录，
//!   Some("") = 此电脑（Windows 驱动器列表；其他平台为 "/"）。
//! - 打开归档 / 打开文件 / 压缩所选 通过 `cx.emit(AppAction::…)` 交给主窗口。
//! - `current_path()` 供主窗口显示标题；`refresh` 在新建压缩包后由主窗口调用。

use crate::model::AppAction;
use gpui_kit::*;

pub struct FileExplorer {
    path: String,
}

impl EventEmitter<AppAction> for FileExplorer {}

impl FileExplorer {
    pub fn new(_window: &mut Window, _cx: &mut Context<Self>) -> Self {
        Self { path: String::new() }
    }

    pub fn navigate(&mut self, path: Option<String>, cx: &mut Context<Self>) {
        self.path = path.unwrap_or_else(|| crate::paths::home_dir().to_string_lossy().to_string());
        cx.notify();
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        cx.notify();
    }

    /// 当前目录；"" = 此电脑。
    pub fn current_path(&self) -> String {
        self.path.clone()
    }
}

impl Render for FileExplorer {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(format!("TODO explorer: {}", self.path))
    }
}
