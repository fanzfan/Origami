//! macOS 菜单栏。
//!
//! GPUI 不提供默认菜单；没有菜单时 ⌘Q、⌘H、⌘W、⌘M 都不起作用。条目对应 Tauri 自动生成的
//! 默认菜单，另加「设置…」。快捷键在 `actions.rs` 里绑定，系统据此显示在菜单右侧。

use super::actions::{About, CloseWindow, Hide, HideOthers, Minimize, OpenSettings, Quit, ShowAll, ToggleFullScreen, Zoom};
use crate::i18n::tr;
use gpui_kit::component::input::{Copy, Cut, Paste, Redo, SelectAll, Undo};
use gpui_kit::*;

/// 按当前界面语言（重新）设置菜单栏；启动时和切换语言后调用。
pub fn install(cx: &mut App) {
    let item = MenuItem::separator;
    cx.set_menus([
        Menu::new("Origami").items([
            MenuItem::action(tr("gpui.menu.about"), About),
            item(),
            MenuItem::action(tr("gpui.menu.settings"), OpenSettings),
            item(),
            MenuItem::os_submenu(tr("gpui.menu.services"), SystemMenuType::Services),
            item(),
            MenuItem::action(tr("gpui.menu.hide"), Hide),
            MenuItem::action(tr("gpui.menu.hideOthers"), HideOthers),
            MenuItem::action(tr("gpui.menu.showAll"), ShowAll),
            item(),
            MenuItem::action(tr("gpui.menu.quit"), Quit),
        ]),
        Menu::new(tr("gpui.menu.file")).items([MenuItem::action(tr("gpui.menu.closeWindow"), CloseWindow)]),
        Menu::new(tr("gpui.menu.edit")).items([
            MenuItem::os_action(tr("gpui.menu.undo"), Undo, OsAction::Undo),
            MenuItem::os_action(tr("gpui.menu.redo"), Redo, OsAction::Redo),
            item(),
            MenuItem::os_action(tr("gpui.menu.cut"), Cut, OsAction::Cut),
            MenuItem::os_action(tr("gpui.menu.copy"), Copy, OsAction::Copy),
            MenuItem::os_action(tr("gpui.menu.paste"), Paste, OsAction::Paste),
            MenuItem::os_action(tr("gpui.menu.selectAll"), SelectAll, OsAction::SelectAll),
        ]),
        Menu::new(tr("gpui.menu.view")).items([MenuItem::action(tr("gpui.menu.fullScreen"), ToggleFullScreen)]),
        // 系统按名字「Window」认出窗口菜单并自动补条目；中文下只是普通菜单，不影响使用。
        Menu::new(tr("gpui.menu.window")).items([
            MenuItem::action(tr("gpui.menu.minimize"), Minimize),
            MenuItem::action(tr("gpui.menu.zoom"), Zoom),
        ]),
    ]);
}

/// 注册菜单动作（「设置…」由主窗口处理，「编辑」由输入框处理；没有接手者时系统自动置灰）。
pub fn init(cx: &mut App) {
    fn on_active_window(cx: &mut App, f: impl FnOnce(&mut Window) + 'static) {
        // 动作可能正由这个窗口派发，等派发结束再动它。
        cx.defer(move |cx| {
            if let Some(w) = cx.active_window() {
                let _ = w.update(cx, |_, window, _| f(window));
            }
        });
    }
    cx.on_action(|_: &About, _| show_about_panel());
    cx.on_action(|_: &Hide, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
    cx.on_action(|_: &Quit, cx| crate::request_quit(cx));
    cx.on_action(|_: &CloseWindow, cx| on_active_window(cx, |w| w.remove_window()));
    cx.on_action(|_: &Minimize, cx| on_active_window(cx, |w| w.minimize_window()));
    cx.on_action(|_: &Zoom, cx| on_active_window(cx, |w| w.zoom_window()));
    cx.on_action(|_: &ToggleFullScreen, cx| on_active_window(cx, |w| w.toggle_fullscreen()));
    install(cx);
}

/// 系统标准的“关于”面板，名称、版本、图标取自 Info.plist。
fn show_about_panel() {
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    // SAFETY: 菜单动作在主线程上派发；两个方法都是 NSApplication 的公开接口，参数可以为 nil。
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let _: () = msg_send![app, orderFrontStandardAboutPanel: std::ptr::null_mut::<AnyObject>()];
    }
}
