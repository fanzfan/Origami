//! 行右键菜单（对应 Tauri 版 `Browser.tsx` 里的 `ctxmenu`）。
//!
//! 菜单项按当前选择动态生成：只选中一个文件时有“用默认程序打开 / 预览”；
//! 单选时有“复制名称 / 属性”；可编辑归档才有“从压缩包删除”。
//! 行的右键按下处理先于菜单构建执行（见 `ArchiveBrowser::select_for_menu`），
//! 所以这里读到的选择已包含被右键的那一行。

use super::{properties, ArchiveBrowser};
use crate::i18n::tr;
use crate::model::AppAction;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::*;

/// “标签 (n)”：多选时附带数量。
fn counted(key: &str, n: usize) -> String {
    if n > 1 {
        format!("{} ({n})", tr(key))
    } else {
        tr(key)
    }
}

pub(super) fn build(
    browser: WeakEntity<ArchiveBrowser>,
    mut menu: PopupMenu,
    _window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let Some(entity) = browser.upgrade() else { return menu };
    let (target, selected, editable) = {
        let b = entity.read(cx);
        (b.single_selected_row().cloned(), b.selected_paths(), b.editable)
    };
    if selected.is_empty() {
        return menu;
    }
    let n = selected.len();

    // 对选中项发一个动作。
    let emit = |action: AppAction| {
        let browser = browser.clone();
        move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
            let action = action.clone();
            let _ = browser.update(cx, |_, cx| cx.emit(action));
        }
    };

    if let Some(row) = target.as_ref().filter(|r| !r.is_dir) {
        menu = menu
            .item(PopupMenuItem::new(tr("gpui.browser.menu.openDefault")).on_click(emit(AppAction::OpenEntryExternal(row.path.clone()))))
            .item(PopupMenuItem::new(tr("gpui.browser.menu.preview")).on_click(emit(AppAction::Preview(row.path.clone()))))
            .separator();
    }

    let extract_label = if n > 1 { counted("gpui.browser.menu.extractSelected", n) } else { tr("gpui.browser.menu.extract") };
    menu = menu.item(PopupMenuItem::new(extract_label).on_click(emit(AppAction::Extract(selected.clone())))).separator();

    if let Some(row) = target.as_ref() {
        let name = row.name.clone();
        menu = menu.item(
            PopupMenuItem::new(tr("gpui.browser.menu.copyName"))
                .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(name.clone()))),
        );
    }
    let paths = selected.join("\n");
    menu = menu.item(
        PopupMenuItem::new(counted("gpui.browser.menu.copyPath", n))
            .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(paths.clone()))),
    );
    if let Some(row) = target {
        menu = menu.item(
            PopupMenuItem::new(tr("gpui.browser.menu.properties"))
                .on_click(move |_, window, cx| properties::open(row.clone(), window, cx)),
        );
    }

    if editable {
        let browser = browser.clone();
        menu = menu.separator().item(
            PopupMenuItem::new(counted("gpui.browser.menu.remove", n)).danger().on_click(move |_, _, cx| {
                let _ = browser.update(cx, |b, cx| b.remove_selected(cx));
            }),
        );
    }
    menu
}
