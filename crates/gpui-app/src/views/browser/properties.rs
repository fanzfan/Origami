//! 条目属性弹窗（对应 Tauri 版 dialogs.tsx 的 `EntryProperties`）。

use super::tree::{self, Row};
use crate::i18n::{tr, tr_with};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme, WindowExt};
use gpui_kit::*;
use crate::style::BrandButton;

/// 属性表的 (标签, 值)。
fn rows(e: &Row) -> Vec<(String, String)> {
    let mut rows = vec![
        (tr("gpui.properties.name"), e.name.clone()),
        (tr("gpui.properties.path"), e.path.clone()),
        (
            tr("gpui.properties.type"),
            tr(if e.is_dir { "gpui.properties.folder" } else { "gpui.properties.file" }),
        ),
        (
            tr("gpui.properties.size"),
            tr_with(
                "gpui.properties.bytes",
                &[("size", tree::fmt_size(e.size)), ("bytes", tree::group_digits(e.size))],
            ),
        ),
    ];
    if !e.is_dir {
        let packed = if e.compressed > 0 { tree::fmt_size(e.compressed) } else { "—".into() };
        let ratio = tree::ratio_of(e.size, e.compressed).map_or("—".into(), |r| format!("{r}%"));
        let crc = e.crc.map_or("—".into(), |c| format!("{c:08X}"));
        rows.push((tr("gpui.properties.packed"), packed));
        rows.push((tr("gpui.properties.ratio"), ratio));
        rows.push(("CRC32".into(), crc));
    }
    rows.push((tr("gpui.properties.modified"), tree::fmt_date(e.mtime)));
    rows.push((
        tr("gpui.properties.encrypted"),
        tr(if e.encrypted { "gpui.properties.yes" } else { "gpui.properties.no" }),
    ));
    rows
}

pub(super) fn open(row: Row, window: &mut Window, cx: &mut App) {
    let items = rows(&row);
    window.open_dialog(cx, move |dialog, _, cx| {
        let muted = cx.theme().muted_foreground;
        let table = v_flex().gap_1().text_sm().children(items.iter().map(|(k, v)| {
            h_flex()
                .items_start()
                .gap(px(14.))
                .py(px(4.))
                .child(div().w(px(84.)).flex_none().whitespace_nowrap().text_color(muted).child(k.clone()))
                .child(div().flex_1().min_w_0().child(v.clone()))
        }));
        crate::style::dialog_frame(dialog, cx)
            .title(tr("gpui.properties.title"))
            .w(px(460.))
            .child(table)
            .footer(
                DialogFooter::new().child(
                    Button::new("props-close")
                        .primary()
                        .label(tr("common.close"))
                        .brand(true, cx)
                        .on_click(|_, window, cx| window.close_dialog(cx)),
                ),
            )
    });
}
