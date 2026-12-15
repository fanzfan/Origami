//! 欢迎页（Tauri 版 `Welcome.tsx`）：打开归档、浏览文件、压缩文件 / 文件夹、最近打开、拖放提示。
//! 负责人：shell 模块。操作通过 `cx.emit(AppAction::…)` 交给主窗口。

use crate::model::AppAction;
use gpui_kit::*;

pub struct Welcome {
    pub loading: bool,
    pub drag_over: bool,
}

impl EventEmitter<AppAction> for Welcome {}

impl Welcome {
    pub fn new(_cx: &mut Context<Self>) -> Self {
        Self { loading: false, drag_over: false }
    }
}

impl Render for Welcome {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child("TODO welcome")
    }
}
