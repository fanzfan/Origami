//! 条目预览弹窗（对应 Tauri 版 dialogs.tsx 的 `PreviewModal`）。负责人：browser 模块。
//!
//! 约定：主窗口收到 `AppAction::Preview(entry)` 后调用 `open_preview`。
//! 引擎接口：`origami_core::preview::preview_entry`。
//!
//! 弹窗先显示“加载中”，后台线程读出条目后换成内容：
//! - 文本：较小的用只读多行输入框（可选中、复制），很大的改用虚拟列表按行显示，
//!   避免一次排版数 MB 文字；都用等宽字体；
//! - 图片：base64 解码后交给 GPUI 的 `img` 显示，过大时等比缩小；
//! - 二进制：提示无法预览；
//! - 出错：显示 `preview.failed`，引擎的哨兵错误先经 `explain_error` 翻成人话。

use crate::i18n::{explain_error, tr, tr_with};
use base64::Engine as _;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{v_flex, ActiveTheme, WindowExt};
use gpui_kit::*;
use crate::dialogs::modal::Modal;
use crate::style::{BrandButton, ControlShape};
use origami_core::preview::Preview;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// 预览区最大高度占窗口高度的比例（`.preview-body` 的 `max-height: 55vh`）。
const BODY_VH: f32 = 0.55;
/// 超过这个字节数的文本改用按行的虚拟列表显示。
const EDITOR_LIMIT: usize = 512 * 1024;
/// 虚拟列表模式下，长行按这个字符数折成多行（等宽字体下近似自动换行）。
const WRAP_COLS: usize = 160;

enum Body {
    Text(Entity<TextareaState>),
    Lines(Arc<Vec<SharedString>>),
    Image(Arc<Image>),
    Binary,
}

enum State {
    Loading,
    Failed(String),
    Ready { size: u64, truncated: bool, body: Body },
}

struct PreviewView {
    state: State,
    scroll: UniformListScrollHandle,
}

impl PreviewView {
    fn set_result(&mut self, r: Result<Preview, String>, window: &mut Window, cx: &mut Context<Self>) {
        self.state = match r {
            Err(e) => State::Failed(e),
            Ok(p) => {
                let body = make_body(&p, window, cx);
                State::Ready { size: p.size, truncated: p.truncated, body }
            }
        };
        cx.notify();
    }
}

fn make_body(p: &Preview, window: &mut Window, cx: &mut Context<PreviewView>) -> Body {
    match p.kind.as_str() {
        "text" => {
            let text = p.text.clone().unwrap_or_default();
            if text.len() <= EDITOR_LIMIT {
                let state = cx.new(|cx| TextareaState::new(window, cx).soft_wrap(true));
                state.update(cx, |s, cx| s.set_value(text, window, cx));
                Body::Text(state)
            } else {
                Body::Lines(Arc::new(wrap_lines(&text, WRAP_COLS)))
            }
        }
        "image" => {
            let decoded = p
                .data
                .as_deref()
                .and_then(|d| base64::engine::general_purpose::STANDARD.decode(d).ok());
            let format = p.mime.as_deref().and_then(ImageFormat::from_mime_type);
            match (decoded, format) {
                (Some(bytes), Some(format)) => Body::Image(Arc::new(Image::from_bytes(format, bytes))),
                _ => Body::Binary,
            }
        }
        _ => Body::Binary,
    }
}

/// 拆行：去掉 `\r`，制表符换成 4 个空格，超过 `cols` 个字符的行折开。
fn wrap_lines(text: &str, cols: usize) -> Vec<SharedString> {
    let mut out = Vec::new();
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line).replace('\t', "    ");
        if line.is_empty() {
            out.push(SharedString::default());
            continue;
        }
        let chars: Vec<char> = line.chars().collect();
        for chunk in chars.chunks(cols) {
            out.push(chunk.iter().collect::<String>().into());
        }
    }
    out
}

impl Render for PreviewView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let (size, truncated, body) = match &self.state {
            State::Loading => {
                return v_flex().text_sm().text_color(muted).child(tr("preview.loading")).into_any_element();
            }
            State::Failed(e) => {
                return v_flex()
                    .text_sm()
                    .text_color(theme.danger)
                    .child(tr_with("preview.failed", &[("message", explain_error(e))]))
                    .into_any_element();
            }
            State::Ready { size, truncated, body } => (*size, *truncated, body),
        };
        let mut hint = crate_fmt_size(size);
        if truncated {
            hint.push_str(" · ");
            hint.push_str(&tr("preview.truncated"));
        }
        let mono = theme.mono_font_family.clone();
        let frame = div()
            .w_full()
            .h(window.viewport_size().height * BODY_VH)
            .rounded(px(8.))
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .overflow_hidden();
        let content: AnyElement = match body {
            Body::Text(state) => frame
                .child(Textarea::new(state).readonly(true).bordered(false).h_full().font_family(mono).text_xs())
                .into_any_element(),
            Body::Lines(lines) => {
                let lines = lines.clone();
                frame
                    .child(
                        div()
                            .id("preview-lines-wrap")
                            .relative()
                            .size_full()
                            .child(
                                uniform_list("preview-lines", lines.len(), move |range, _, _| {
                                    range
                                        .map(|i| {
                                            div()
                                                .px_3()
                                                .h(px(18.))
                                                .whitespace_nowrap()
                                                .child(lines[i].clone())
                                        })
                                        .collect()
                                })
                                .track_scroll(&self.scroll)
                                .py_2()
                                .size_full()
                                .font_family(mono)
                                .text_xs(),
                            )
                            .vertical_scrollbar(&self.scroll),
                    )
                    .into_any_element()
            }
            Body::Image(image) => frame
                .flex()
                .items_center()
                .justify_center()
                .p_2()
                .child(img(image.clone()).size_full().object_fit(ObjectFit::ScaleDown))
                .into_any_element(),
            Body::Binary => frame
                .p_3()
                .text_xs()
                .font_family(mono)
                .text_color(muted)
                .child(tr("preview.binary"))
                .into_any_element(),
        };
        v_flex()
            .gap_2()
            .child(div().text_xs().text_color(muted).child(hint))
            .child(content)
            .into_any_element()
    }
}

/// 与列表一致的大小格式（复用归档浏览的实现）。
fn crate_fmt_size(n: u64) -> String {
    crate::views::browser::fmt_size(n)
}

fn entry_name(entry: &str) -> String {
    entry.trim_end_matches('/').rsplit('/').next().unwrap_or(entry).to_string()
}

pub fn open_preview(
    archive: PathBuf,
    entry: String,
    password: Option<String>,
    encoding: String,
    window: &mut Window,
    cx: &mut App,
) {
    let view = cx.new(|_| PreviewView { state: State::Loading, scroll: UniformListScrollHandle::new() });
    let title = entry_name(&entry);

    let task = cx.background_executor().spawn(async move {
        load(&archive, &entry, password, &encoding)
    });
    let weak = view.downgrade();
    window
        .spawn(cx, async move |cx| {
            let result = task.await;
            let _ = weak.update_in(cx, |v, window, cx| v.set_result(result, window, cx));
        })
        .detach();

    window.open_dialog(cx, move |dialog, window, cx| {
        let close = Button::new("preview-close")
            .primary()
            .control()
            .label(tr("common.close"))
            .brand(true, cx)
            .on_click(|_, window, cx| window.close_dialog(cx));
        let content = Modal::new(title.clone(), |_, window, cx| window.close_dialog(cx)).render(
            v_flex().child(view.clone()),
            vec![close.into_any_element()],
            window,
            cx,
        );
        crate::style::dialog_frame(dialog, cx).w(px(720.)).child(content)
    });
}

fn load(archive: &Path, entry: &str, password: Option<String>, encoding: &str) -> Result<Preview, String> {
    origami_core::preview::preview_entry(archive, entry, password, crate::jobs::lazy_passwords(), encoding)
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    // 不用 `super::*`：那会把 gpui 的 `test` 宏一起引进来，遮住标准库的 `#[test]`。
    use super::{entry_name, wrap_lines};

    #[test]
    fn wraps_long_lines() {
        let lines = wrap_lines("ab\r\n\tc\n\nxyzxyz", 4);
        let lines: Vec<&str> = lines.iter().map(|s| s.as_ref()).collect();
        assert_eq!(lines, ["ab", "    ", "c", "", "xyzx", "yz"]);
        assert_eq!(entry_name("a/b/c.txt"), "c.txt");
        assert_eq!(entry_name("c.txt"), "c.txt");
    }
}
