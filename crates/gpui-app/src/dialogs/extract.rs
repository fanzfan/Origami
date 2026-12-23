//! 解压对话框（Tauri 版 `ExtractDialog`）。负责人：dialogs 模块。
//! 表单应做成可嵌入的组件，`ask` 窗口复用同一个表单。
//!
//! - `ExtractForm`：可嵌入的表单实体，确认 / 取消通过 `ExtractFormEvent` 发出；
//! - `open`：把表单放进 gpui-component 的对话框。


pub mod ui;

use crate::i18n::{tr, tr_count};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::{v_flex, Disableable, WindowExt};
use gpui_kit::*;
use crate::dialogs::modal::Modal;
use crate::icons::UiIcon;
use crate::style::{BrandButton, ControlShape};
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// 默认解压目录，规则同 Tauri 版 `default_extract_dir`：归档所在目录。
/// 是否再套一层同名文件夹由“智能解压”决定（多个顶层项时自动建文件夹）。
pub fn default_extract_dir(archive: &Path) -> PathBuf {
    match archive.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        Some(_) => PathBuf::from("."),
        None => archive.to_path_buf(),
    }
}

/// 表单发出的事件。
#[derive(Clone, Debug)]
pub enum ExtractFormEvent {
    Confirm { dest: PathBuf, smart: bool },
    Cancel,
}

/// 解压表单：来源归档、目标目录（可编辑 + 浏览）、智能解压开关。
pub struct ExtractForm {
    archive: PathBuf,
    entry_count: usize,
    dest: Entity<InputState>,
    smart: bool,
    /// 铺满父元素（ask 窗口）；对话框里为 false。
    pub fill: bool,
    _subs: Vec<Subscription>,
}

impl EventEmitter<ExtractFormEvent> for ExtractForm {}

impl ExtractForm {
    /// `entry_count == 0` 表示全部解压。
    pub fn new(archive: PathBuf, entry_count: usize, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let initial = default_extract_dir(&archive).to_string_lossy().to_string();
        let dest = cx.new(|cx| InputState::new(window, cx).default_value(initial));
        let sub = cx.subscribe_in(&dest, window, |this, _, ev: &InputEvent, _, cx| match ev {
            InputEvent::PressEnter { .. } => this.confirm(cx),
            _ => cx.notify(),
        });
        Self { archive, entry_count, dest, smart: true, fill: true, _subs: vec![sub] }
    }

    pub fn archive(&self) -> &Path {
        &self.archive
    }

    fn dest_value(&self, cx: &App) -> String {
        self.dest.read(cx).value().trim().to_string()
    }

    fn browse(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(tr("extractDialog.destination").into()),
        });
        let input = self.dest.clone();
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                if let Some(p) = paths.into_iter().next() {
                    let _ = input.update_in(cx, |s, window, cx| s.set_value(p.to_string_lossy().to_string(), window, cx));
                    let _ = this.update(cx, |_, cx| cx.notify());
                }
            }
        })
        .detach();
    }

    /// 校验后发出 `Confirm`（与点“开始解压”相同）。
    pub fn confirm(&mut self, cx: &mut Context<Self>) {
        let d = self.dest_value(cx);
        if d.is_empty() {
            return;
        }
        cx.emit(ExtractFormEvent::Confirm { dest: PathBuf::from(d), smart: self.smart });
    }

    fn toggle_smart(&mut self, cx: &mut Context<Self>) {
        self.smart = !self.smart;
        cx.notify();
    }
}

impl Render for ExtractForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = if self.entry_count > 0 {
            tr_count("extractDialog.selected", self.entry_count as u64, &[])
        } else {
            tr("extractDialog.all")
        };
        let archive_name = ui::file_name(&self.archive);
        let archive_path = self.archive.to_string_lossy().to_string();
        let can_start = !self.dest_value(cx).is_empty();
        let p = crate::theme::palette(cx);
        let dest_row = gpui_kit::component::h_flex()
            .gap(px(10.))
            .child(div().flex_1().min_w_0().child(ui::input(&self.dest, cx)))
            .child(
                Button::new("extract-browse")
                    .control()
                    .icon(UiIcon::FolderOpen)
                    .label(tr("extractDialog.browse"))
                    .on_click(cx.listener(|this, _, window, cx| this.browse(window, cx))),
            );

        // `.smart-option`
        let smart = gpui_kit::component::h_flex()
            .id("extract-smart-option")
            .items_start()
            .gap(px(10.))
            .px(px(12.))
            .py(px(11.))
            .rounded(px(12.))
            .border_1()
            .border_color(p.border)
            .bg(p.bg_elev.blend(p.bg.opacity(0.52)))
            .hover(|s| s.bg(p.bg_hover).border_color(crate::style::tinted_border(&p, 0.45)))
            .child(
                div().pt_0p5().child(
                    Checkbox::new("extract-smart")
                        .checked(self.smart)
                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                            this.smart = *checked;
                            cx.notify();
                        })),
                ),
            )
            .child(
                v_flex()
                    .id("extract-smart-copy")
                    .flex_1()
                    .min_w_0()
                    .gap_0p5()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_smart(cx)))
                    .child(div().text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).child(tr("extractDialog.smart")))
                    .child(div().text_size(px(11.)).line_height(relative(1.4)).text_color(p.text_dim).child(tr("extractDialog.smartHint"))),
            );

        let body = v_flex()
            .child(ui::source_card(UiIcon::FileArchive, tr("extractDialog.source"), archive_name, archive_path, cx))
            .child(ui::field(tr("extractDialog.destination"), dest_row, cx))
            .child(smart);
        let footer = vec![
            Button::new("extract-cancel")
                .control()
                .min_w(px(96.))
                .label(tr("common.cancel"))
                .on_click(cx.listener(|_, _, _, cx| cx.emit(ExtractFormEvent::Cancel)))
                .into_any_element(),
            Button::new("extract-start")
                .primary()
                .control()
                .min_w(px(96.))
                .icon(UiIcon::Extract)
                .label(tr("extractDialog.start"))
                .disabled(!can_start)
                .brand(can_start, cx)
                .on_click(cx.listener(|this, _, _, cx| this.confirm(cx)))
                .into_any_element(),
        ];
        Modal::new(title, cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(ExtractFormEvent::Cancel)))
            .icon(UiIcon::Extract)
            .eyebrow(tr("extractDialog.eyebrow"))
            .description(tr("extractDialog.description"))
            .compact()
            .fill(self.fill)
            .render(body, footer, window, cx)
    }
}

/// `entry_count == 0` 表示全部解压。确认时回调 `(目标目录, 是否智能解压)`。
pub fn open(
    archive: PathBuf,
    entry_count: usize,
    on_confirm: impl Fn(PathBuf, bool, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let form = cx.new(|cx| ExtractForm::new(archive, entry_count, window, cx));
    form.update(cx, |f, _| f.fill = false);
    let on_confirm = Rc::new(on_confirm);
    window
        .subscribe(&form, cx, move |_, ev: &ExtractFormEvent, window, cx| match ev {
            ExtractFormEvent::Confirm { dest, smart } => {
                window.close_dialog(cx);
                on_confirm(dest.clone(), *smart, window, cx);
            }
            ExtractFormEvent::Cancel => window.close_dialog(cx),
        })
        .detach();
    window.open_dialog(cx, move |dialog, _, cx| crate::style::dialog_frame(dialog, cx).w(px(520.)).child(form.clone()));
}

#[cfg(test)]
mod tests {
    use super::default_extract_dir;
    use std::path::{Path, PathBuf};

    #[test]
    fn default_dir_is_archive_parent() {
        let p = Path::new("/data/files/a.zip");
        assert_eq!(default_extract_dir(p), PathBuf::from("/data/files"));
        assert_eq!(default_extract_dir(Path::new("a.zip")), PathBuf::from("."));
    }
}
