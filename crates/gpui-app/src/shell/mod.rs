//! 主窗口外壳的辅助部件：资源（品牌图标 + 全套 Lucide 图标）、全局快捷键、
//! 任务进度卡片（主窗口的进度层与快捷任务小窗共用）。
pub mod actions;
pub mod assets;
#[cfg(target_os = "macos")]
pub mod menu;
pub mod progress;

/// 按当前界面语言重建菜单栏；只有 macOS 有菜单栏。
pub fn refresh_menus(cx: &mut gpui_kit::App) {
    #[cfg(target_os = "macos")]
    menu::install(cx);
    #[cfg(not(target_os = "macos"))]
    let _ = cx;
}
