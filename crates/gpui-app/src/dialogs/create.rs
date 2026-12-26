//! 新建压缩包对话框（Tauri 版 `CreateDialog`：格式、等级、线程、方法、密码、分卷、目标路径）。
//! 负责人：dialogs 模块。表单应做成可嵌入的组件，`ask` 窗口复用同一个表单。
//!
//! - `CreateForm`：可嵌入的表单实体，确认 / 取消通过 `CreateFormEvent` 发出；
//! - `open`：把表单放进 gpui-component 的对话框。


use super::extract::ui::{self, Opt, OptSelect};
use crate::i18n::{tr, tr_count, tr_with};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::select::SelectEvent;
use gpui_kit::component::slider::{SliderEvent, SliderState};
use gpui_kit::component::{h_flex, v_flex, Disableable, WindowExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use crate::dialogs::confirm;
use crate::dialogs::modal::Modal;
use crate::icons::UiIcon;
use crate::style::{BrandButton, ControlShape};
use std::path::{Path, PathBuf};
use std::rc::Rc;

#[derive(Clone, Debug)]
pub struct CreateChoice {
    pub dest: PathBuf,
    /// "zip" / "7z" / "tar" / "tar.gz" / "tar.bz2" / "tar.xz" / "tar.zst"
    pub format: String,
    pub level: u32,
    /// 0 = 自动
    pub threads: u32,
    /// 压缩方法，空 = 默认（同 Tauri 版 `method`）
    pub method: String,
    pub password: Option<String>,
    /// 分卷大小（字节），0 = 不分卷
    pub volume_size: u64,
}

// ---------------- 选项表（同 Tauri 版 FORMATS / METHODS / VOLUMES） ----------------

/// (取值, 文案键后缀, 是否支持加密)
pub const FORMATS: [(&str, &str, bool); 7] = [
    ("zip", "zip", true),
    ("7z", "sevenZip", true),
    ("tar.gz", "tarGz", false),
    ("tar.xz", "tarXz", false),
    ("tar.bz2", "tarBz2", false),
    ("tar.zst", "tarZst", false),
    ("tar", "tar", false),
];

/// 某格式可选的压缩方法：(取值, 文案键后缀)。空表示该格式没有方法选项。
pub fn methods_for(format: &str) -> &'static [(&'static str, &'static str)] {
    match format {
        "zip" => &[("", "default"), ("bzip2", "bzip2"), ("zstd", "zstd"), ("xz", "xz"), ("ppmd", "ppmd")],
        "7z" => &[("", "default"), ("bzip2", "bzip2"), ("zstd", "zstd"), ("ppmd", "ppmd"), ("copy", "copy")],
        _ => &[],
    }
}

const MB: u64 = 1024 * 1024;

/// 分卷预设：(下拉取值, 文案键后缀, 字节数)。"custom" 由旁边的输入框决定大小。
pub const VOLUMES: [(&str, &str, u64); 8] = [
    ("0", "none", 0),
    ("10m", "tenMb", 10 * MB),
    ("100m", "hundredMb", 100 * MB),
    ("700m", "cdMb", 700 * MB),
    ("1g", "oneGb", 1024 * MB),
    ("dvd", "dvdGb", 4480 * MB),
    ("fat32", "fat32", 4 * 1024 * MB - 1),
    ("custom", "custom", 0),
];

/// 自定义分卷下限（KB），与引擎 `create::MIN_VOLUME_SIZE` 一致。
pub const MIN_VOLUME_KB: u64 = origami_core::create::MIN_VOLUME_SIZE / 1024;

/// 按分卷下拉的取值与自定义输入（MB）算出每卷字节数。`None` 表示自定义大小不合法。
pub fn volume_bytes(choice: &str, custom_mb: &str) -> Option<u64> {
    if choice == "custom" {
        let mb: f64 = custom_mb.trim().parse().ok()?;
        let bytes = (mb * MB as f64).round();
        if !bytes.is_finite() || bytes < (MIN_VOLUME_KB * 1024) as f64 {
            return None;
        }
        return Some(bytes as u64);
    }
    Some(VOLUMES.iter().find(|v| v.0 == choice).map(|v| v.2).unwrap_or(0))
}

/// 等级说明的文案键（同 Tauri 版 levelLabel）。
pub fn level_label_key(level: u8) -> &'static str {
    match level {
        0 => "app.dialog.create.level.store",
        1..=3 => "app.dialog.create.level.fast",
        4..=6 => "app.dialog.create.level.balanced",
        7..=8 => "app.dialog.create.level.small",
        _ => "app.dialog.create.level.highest",
    }
}

/// 线程说明的文案键（同 Tauri 版 threadHint）。
pub fn thread_hint_key(format: &str, has_password: bool, method: &str) -> &'static str {
    match format {
        "zip" if has_password => "app.dialog.create.threads.encryptedZip",
        "zip" => "app.dialog.create.threads.zip",
        "7z" if !method.is_empty() => "app.dialog.create.threads.serial",
        "7z" => "app.dialog.create.threads.sevenZip",
        "tar.xz" | "tar.zst" => "app.dialog.create.threads.tarXzZst",
        _ => "app.dialog.create.threads.serial",
    }
}

/// 把路径末尾的归档扩展名换成 `ext`（同 Tauri 版格式切换时的正则替换）；没有已知扩展名时直接追加。
pub fn replace_archive_ext(dest: &str, ext: &str) -> String {
    const KNOWN: [&str; 7] = [".tar.gz", ".tar.xz", ".tar.bz2", ".tar.zst", ".tar", ".zip", ".7z"];
    let lower = dest.to_ascii_lowercase();
    let base = KNOWN
        .iter()
        .find(|k| lower.ends_with(*k))
        .map(|k| &dest[..dest.len() - k.len()])
        .unwrap_or(dest);
    format!("{base}.{ext}")
}

/// 分卷文件名示例用的基础名：第一个源去掉最后一个扩展名（同 Tauri 版 defName）。
pub fn default_base_name(sources: &[PathBuf]) -> String {
    let name = sources.first().and_then(|p| p.file_name()).map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let stem = match name.rfind('.') {
        Some(i) if i > 0 => name[..i].to_string(),
        _ => name,
    };
    if stem.is_empty() {
        "archive".into()
    } else {
        stem
    }
}

/// 本机可选的最大线程数（逻辑核数，上限 64）。
pub fn max_threads() -> u32 {
    std::thread::available_parallelism().map(|n| n.get() as u32).unwrap_or(1).clamp(1, 64)
}

// ---------------- 表单 ----------------

/// 表单发出的事件。
#[derive(Clone, Debug)]
pub enum CreateFormEvent {
    Confirm(CreateChoice),
    Cancel,
}

pub struct CreateForm {
    sources: Vec<PathBuf>,
    format: String,
    method: String,
    level: u8,
    threads: u32,
    volume: String,
    dest: Entity<InputState>,
    /// 目标路径仍是自动生成的默认值（用户没改过）：切换格式时按新扩展名重新生成。
    dest_auto: bool,
    /// 系统的保存对话框返回的路径：重名时系统已经问过是否替换。
    replace_ok: Option<PathBuf>,
    password: Entity<InputState>,
    custom_mb: Entity<InputState>,
    format_sel: Entity<OptSelect>,
    volume_sel: Entity<OptSelect>,
    method_sel: Entity<OptSelect>,
    threads_sel: Entity<OptSelect>,
    level_slider: Entity<SliderState>,
    /// 铺满父元素（ask 窗口）；对话框里为 false，按窗口高度限制正文。
    fill: bool,
    _subs: Vec<Subscription>,
}

impl EventEmitter<CreateFormEvent> for CreateForm {}

fn method_opts(format: &str) -> Vec<Opt> {
    methods_for(format)
        .iter()
        .map(|(v, k)| Opt::key(*v, format!("app.dialog.create.methods.{format}.{k}")))
        .collect()
}

impl CreateForm {
    pub fn new(sources: Vec<PathBuf>, default_level: u8, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let format = "zip".to_string();
        let level = default_level.min(9);
        let max_threads = max_threads();

        let initial_dest = crate::jobs::default_create_dest(&sources, &format)
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default();
        let dest = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr("app.dialog.create.chooseLocation")).default_value(initial_dest)
        });
        let password = cx.new(|cx| {
            InputState::new(window, cx).masked(true).placeholder(tr("app.dialog.create.password.placeholder"))
        });
        let custom_mb = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr("app.dialog.create.customVolumePlaceholder")).default_value("50")
        });

        let format_opts =
            FORMATS.iter().map(|(v, k, _)| Opt::key(*v, format!("app.dialog.create.formats.{k}"))).collect();
        let format_sel = ui::select_state(format_opts, &format, window, cx);
        let volume_opts =
            VOLUMES.iter().map(|(v, k, _)| Opt::key(*v, format!("app.dialog.create.volumes.{k}"))).collect();
        let volume_sel = ui::select_state(volume_opts, "0", window, cx);
        let method_sel = ui::select_state(method_opts(&format), "", window, cx);
        let mut thread_opts = vec![Opt::count("0", "app.dialog.create.threads.auto", max_threads as u64)];
        thread_opts.extend((1..=max_threads).map(|n| Opt::text(n.to_string(), n.to_string())));
        let threads_sel = ui::select_state(thread_opts, "0", window, cx);
        let level_slider = cx.new(|_| SliderState::new().min(0.).max(9.).step(1.).default_value(level as f32));

        let subs = vec![
            cx.subscribe_in(&dest, window, |this, _, ev: &InputEvent, _, cx| {
                if let InputEvent::Change = ev {
                    this.dest_auto = false;
                }
                cx.notify();
            }),
            cx.subscribe_in(&password, window, |_, _, _: &InputEvent, _, cx| cx.notify()),
            cx.subscribe_in(&custom_mb, window, |_, _, _: &InputEvent, _, cx| cx.notify()),
            cx.subscribe_in(&format_sel, window, |this, _, ev: &SelectEvent<Vec<Opt>>, window, cx| {
                let SelectEvent::Confirm(Some(v)) = ev else { return };
                this.set_format(v.clone(), window, cx);
            }),
            cx.subscribe_in(&volume_sel, window, |this, _, ev: &SelectEvent<Vec<Opt>>, _, cx| {
                if let SelectEvent::Confirm(Some(v)) = ev {
                    this.volume = v.clone();
                    cx.notify();
                }
            }),
            cx.subscribe_in(&method_sel, window, |this, _, ev: &SelectEvent<Vec<Opt>>, _, cx| {
                if let SelectEvent::Confirm(Some(v)) = ev {
                    this.method = v.clone();
                    cx.notify();
                }
            }),
            cx.subscribe_in(&threads_sel, window, |this, _, ev: &SelectEvent<Vec<Opt>>, _, cx| {
                if let SelectEvent::Confirm(Some(v)) = ev {
                    this.threads = v.parse().unwrap_or(0);
                    cx.notify();
                }
            }),
            cx.subscribe_in(&level_slider, window, |this, _, ev: &SliderEvent, _, cx| {
                let (SliderEvent::Change(v) | SliderEvent::Release(v)) = ev;
                this.level = v.start().round().clamp(0., 9.) as u8;
                cx.notify();
            }),
        ];

        Self {
            sources,
            format,
            method: String::new(),
            level,
            threads: 0,
            volume: "0".into(),
            dest,
            dest_auto: true,
            replace_ok: None,
            password,
            custom_mb,
            format_sel,
            volume_sel,
            method_sel,
            threads_sel,
            level_slider,
            fill: true,
            _subs: subs,
        }
    }

    pub fn sources(&self) -> &[PathBuf] {
        &self.sources
    }

    fn supports_encryption(&self) -> bool {
        FORMATS.iter().any(|f| f.0 == self.format && f.2)
    }

    fn set_format(&mut self, format: String, window: &mut Window, cx: &mut Context<Self>) {
        if format == self.format {
            return;
        }
        self.format = format;
        self.method.clear();
        let items = method_opts(&self.format);
        self.method_sel.update(cx, |s, cx| {
            s.set_items(items, window, cx);
            s.set_selected_value(&String::new(), window, cx);
        });
        // 目标路径跟着换扩展名：仍是默认值时重新生成（避免重名），否则只替换扩展名。
        let current = self.dest.read(cx).value().to_string();
        let next = if self.dest_auto {
            crate::jobs::default_create_dest(&self.sources, &self.format).map(|p| p.to_string_lossy().to_string())
        } else if current.trim().is_empty() {
            None
        } else {
            Some(replace_archive_ext(&current, &self.format))
        };
        if let Some(next) = next {
            self.dest.update(cx, |s, cx| s.set_value(next, window, cx));
        }
        cx.notify();
    }

    fn browse(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let current = PathBuf::from(self.dest.read(cx).value().trim().to_string());
        let dir = current
            .parent()
            .filter(|p| p.is_dir())
            .map(Path::to_path_buf)
            .or_else(|| self.sources.first().and_then(|p| p.parent()).map(Path::to_path_buf))
            .unwrap_or_else(crate::paths::home_dir);
        let name = current
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| format!("{}.{}", default_base_name(&self.sources), self.format));
        let rx = cx.prompt_for_new_path(&dir, Some(&name));
        let input = self.dest.clone();
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(p))) = rx.await {
                let _ = input.update_in(cx, |s, window, cx| s.set_value(p.to_string_lossy().to_string(), window, cx));
                let _ = this.update(cx, |this, cx| {
                    this.dest_auto = false;
                    this.replace_ok = Some(p);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn custom_text(&self, cx: &App) -> String {
        self.custom_mb.read(cx).value().to_string()
    }

    /// 当前分卷字节数；自定义大小不合法时为 None。
    fn volume_size(&self, cx: &App) -> Option<u64> {
        volume_bytes(&self.volume, &self.custom_text(cx))
    }

    fn can_start(&self, cx: &App) -> bool {
        !self.dest.read(cx).value().trim().is_empty() && self.volume_size(cx).is_some()
    }

    /// 校验后发出 `Confirm`（与点“开始压缩”相同）。
    pub fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_start(cx) {
            return;
        }
        let password = self.password.read(cx).value().to_string();
        let choice = CreateChoice {
            dest: PathBuf::from(self.dest.read(cx).value().trim().to_string()),
            format: self.format.clone(),
            level: self.level as u32,
            threads: self.threads,
            method: self.method.clone(),
            password: (self.supports_encryption() && !password.is_empty()).then_some(password),
            volume_size: self.volume_size(cx).unwrap_or(0),
        };
        // 手输的路径可能已有文件；从系统的保存对话框选的，系统已经问过。
        let existing = existing_output(&choice.dest, choice.volume_size)
            .filter(|p| choice.volume_size > 0 || self.replace_ok.as_ref() != Some(p));
        let Some(existing) = existing else {
            cx.emit(CreateFormEvent::Confirm(choice));
            return;
        };
        let weak = cx.entity().downgrade();
        confirm::open(
            confirm::Confirm {
                title: tr("gpui.replaceArchive.title"),
                icon: UiIcon::FileArchive,
                message: tr_with("gpui.replaceArchive.message", &[("name", ui::file_name(&existing))]),
                items: Vec::new(),
                cancel: tr("common.cancel"),
                buttons: vec![(tr("gpui.replaceArchive.confirm"), confirm::Tone::Danger)],
            },
            move |ok, _, cx| {
                if ok.is_some() {
                    let _ = weak.update(cx, |_, cx| cx.emit(CreateFormEvent::Confirm(choice.clone())));
                }
            },
            window,
            cx,
        );
    }

    fn render_body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let n = self.sources.len();
        let first = self.sources.first();
        let source_name = first.map(|p| ui::file_name(p)).unwrap_or_else(|| tr("app.dialog.create.sourceUnknown"));
        let mut source_path = first.map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
        if n > 1 {
            source_path.push_str(" · ");
            source_path.push_str(&tr_count("app.dialog.create.sourceMore", (n - 1) as u64, &[]));
        }
        let source_label = if n > 1 {
            tr_count("app.dialog.create.sourceMultiple", n as u64, &[])
        } else {
            tr("app.dialog.create.source")
        };
        let p = crate::theme::palette(cx);

        let dest_row = h_flex()
            .gap(px(10.))
            .child(div().flex_1().min_w_0().child(ui::input(&self.dest, cx)))
            .child(
                Button::new("create-browse")
                    .control()
                    .icon(UiIcon::FolderOpen)
                    .label(tr("app.dialog.create.browse"))
                    .on_click(cx.listener(|this, _, window, cx| this.browse(window, cx))),
            );

        let level_label = tr(level_label_key(self.level));
        let level_name = tr("app.dialog.create.level.label");
        let level_slider = ui::range(&self.level_slider, level_name.clone(), true, window, cx).into_any_element();
        let level_field = v_flex()
            .gap(px(6.))
            .child(
                h_flex()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.text_dim)
                            .child(level_name),
                    )
                    // `.value-pill`
                    .child(
                        div()
                            .px(px(8.))
                            .py(px(3.))
                            .rounded_full()
                            .bg(p.accent_soft)
                            .text_color(p.accent_text)
                            .text_size(px(10.))
                            .line_height(relative(1.2))
                            .font_weight(FontWeight::BOLD)
                            .child(format!("{} · {level_label}", self.level)),
                    ),
            )
            .child(level_slider)
            .child(
                h_flex()
                    .mt(px(-3.))
                    .justify_between()
                    .text_size(px(10.))
                    .text_color(p.text_dim)
                    .child(tr("app.dialog.create.level.fast"))
                    .child(tr("app.dialog.create.level.small")),
            );

        let has_password = !self.password.read(cx).value().is_empty();
        let thread_hint = tr(thread_hint_key(&self.format, has_password, &self.method));
        let volume = self.volume_size(cx);
        let base = default_base_name(&self.sources);

        v_flex()
            .child(ui::source_card(
                if n > 1 { UiIcon::FolderArchive } else { UiIcon::FileArchive },
                source_label,
                source_name,
                source_path,
                cx,
            ))
            .child(ui::field(tr("app.dialog.create.saveAs"), dest_row, cx))
            .child(
                h_flex()
                    .items_start()
                    .gap(px(10.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(ui::field(tr("app.dialog.create.format"), ui::select(&self.format_sel, cx), cx)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(ui::field(tr("app.dialog.create.volume"), ui::select(&self.volume_sel, cx), cx)),
                    ),
            )
            .when(self.volume == "custom", |this| {
                this.child(ui::field(tr("app.dialog.create.customVolumeLabel"), ui::input(&self.custom_mb, cx), cx))
            })
            .when(!methods_for(&self.format).is_empty(), |this| {
                this.child(ui::field(tr("app.dialog.create.method"), ui::select(&self.method_sel, cx), cx))
            })
            .child(level_field)
            .child(
                ui::field(tr("app.dialog.create.threads.label"), ui::select(&self.threads_sel, cx), cx)
                    .child(ui::hint(thread_hint, cx)),
            )
            .when(self.supports_encryption(), |this| {
                let encryption =
                    tr(if self.format == "zip" { "app.dialog.create.password.zip" } else { "app.dialog.create.password.sevenZip" });
                this.child(ui::field(
                    tr_with("app.dialog.create.password.label", &[("encryption", encryption)]),
                    ui::input(&self.password, cx).mask_toggle(),
                    cx,
                ))
            })
            .map(|this| match volume {
                None => this.child(ui::note(
                    tr_with("app.dialog.create.volumeInvalid", &[("size", MIN_VOLUME_KB.to_string())]),
                    true,
                    cx,
                )),
                Some(size) if size > 0 => this.child(ui::note(
                    tr_with(
                        "app.dialog.create.volumeNote",
                        &[
                            ("pattern", format!("{base}.{}.001 / .002 …", self.format)),
                            ("size", crate::jobs::human_size(size)),
                        ],
                    ),
                    false,
                    cx,
                )),
                _ => this,
            })
    }

    fn render_form(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let title = tr_count("app.dialog.create.title", self.sources.len() as u64, &[]);
        let can_start = self.can_start(cx);
        let body = self.render_body(window, cx);
        let footer = vec![
            Button::new("create-cancel")
                .control()
                .min_w(px(96.))
                .label(tr("common.cancel"))
                .on_click(cx.listener(|_, _, _, cx| cx.emit(CreateFormEvent::Cancel)))
                .into_any_element(),
            Button::new("create-start")
                .primary()
                .control()
                .min_w(px(96.))
                .icon(UiIcon::Archive)
                .label(tr("app.dialog.create.start"))
                .disabled(!can_start)
                .brand(can_start, cx)
                .on_click(cx.listener(|this, _, window, cx| this.confirm(window, cx)))
                .into_any_element(),
        ];
        Modal::new(title, cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(CreateFormEvent::Cancel)))
            .icon(UiIcon::Archive)
            .eyebrow(tr("app.dialog.create.eyebrow"))
            .description(tr("app.dialog.create.description"))
            .compact()
            .fill(self.fill)
            .render(body, footer, window, cx)
    }
}

impl Render for CreateForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_form(window, cx)
    }
}

/// 写到 `dest` 会替换掉的已有文件；分卷时看第一卷（单卷装得下时则是 `dest` 本身）。
fn existing_output(dest: &Path, volume_size: u64) -> Option<PathBuf> {
    let first = PathBuf::from(format!("{}.001", dest.to_string_lossy()));
    [(volume_size > 0).then_some(first), Some(dest.to_path_buf())].into_iter().flatten().find(|p| p.exists())
}

pub fn open(
    sources: Vec<PathBuf>,
    default_level: u8,
    on_confirm: impl Fn(CreateChoice, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let form = cx.new(|cx| CreateForm::new(sources, default_level, window, cx));
    let on_confirm = Rc::new(on_confirm);
    window
        .subscribe(&form, cx, move |_, ev: &CreateFormEvent, window, cx| match ev {
            CreateFormEvent::Confirm(choice) => {
                window.close_dialog(cx);
                on_confirm(choice.clone(), window, cx);
            }
            CreateFormEvent::Cancel => window.close_dialog(cx),
        })
        .detach();
    form.update(cx, |f, _| f.fill = false);
    window.open_dialog(cx, move |dialog, _, cx| crate::style::dialog_frame(dialog, cx).w(px(520.)).child(form.clone()));
}

#[cfg(test)]
mod tests {
    use super::{
        default_base_name, level_label_key, max_threads, methods_for, replace_archive_ext, thread_hint_key, volume_bytes,
        FORMATS, MB, VOLUMES,
    };
    use std::path::PathBuf;

    #[test]
    fn volume_presets_and_custom() {
        assert_eq!(volume_bytes("0", ""), Some(0));
        assert_eq!(volume_bytes("10m", ""), Some(10 * MB));
        assert_eq!(volume_bytes("fat32", ""), Some(4 * 1024 * MB - 1));
        assert_eq!(volume_bytes("custom", "50"), Some(50 * MB));
        assert_eq!(volume_bytes("custom", " 1.5 "), Some((1.5 * MB as f64) as u64));
        // 64 KB 是下限。
        assert_eq!(volume_bytes("custom", "0.0625"), Some(64 * 1024));
        assert_eq!(volume_bytes("custom", "0.01"), None);
        assert_eq!(volume_bytes("custom", "abc"), None);
        assert_eq!(volume_bytes("custom", ""), None);
        assert_eq!(volume_bytes("custom", "-5"), None);
    }

    #[test]
    fn replaces_archive_extension() {
        assert_eq!(replace_archive_ext("C:/a/b.zip", "7z"), "C:/a/b.7z");
        assert_eq!(replace_archive_ext("/a/b.TAR.GZ", "zip"), "/a/b.zip");
        assert_eq!(replace_archive_ext("/a/b.tar", "tar.zst"), "/a/b.tar.zst");
        assert_eq!(replace_archive_ext("/a/b (1).7z", "tar.xz"), "/a/b (1).tar.xz");
        assert_eq!(replace_archive_ext("/a/b.txt", "zip"), "/a/b.txt.zip");
    }

    #[test]
    fn labels_and_hints() {
        assert_eq!(level_label_key(0), "app.dialog.create.level.store");
        assert_eq!(level_label_key(3), "app.dialog.create.level.fast");
        assert_eq!(level_label_key(6), "app.dialog.create.level.balanced");
        assert_eq!(level_label_key(8), "app.dialog.create.level.small");
        assert_eq!(level_label_key(9), "app.dialog.create.level.highest");
        assert_eq!(thread_hint_key("zip", true, ""), "app.dialog.create.threads.encryptedZip");
        assert_eq!(thread_hint_key("7z", false, "ppmd"), "app.dialog.create.threads.serial");
        assert_eq!(thread_hint_key("7z", false, ""), "app.dialog.create.threads.sevenZip");
        assert_eq!(thread_hint_key("tar.zst", false, ""), "app.dialog.create.threads.tarXzZst");
        assert_eq!(thread_hint_key("tar.gz", false, ""), "app.dialog.create.threads.serial");
    }

    #[test]
    fn base_name_and_methods() {
        assert_eq!(default_base_name(&[PathBuf::from("/x/report.pdf")]), "report");
        assert_eq!(default_base_name(&[PathBuf::from("/x/.hidden")]), ".hidden");
        assert_eq!(default_base_name(&[]), "archive");
        assert_eq!(methods_for("zip").len(), 5);
        assert!(methods_for("tar.gz").is_empty());
        assert!(max_threads() >= 1);
    }

    #[test]
    fn all_option_keys_exist() {
        crate::i18n::set_language("en-US");
        for (_, k, _) in FORMATS {
            let key = format!("app.dialog.create.formats.{k}");
            assert_ne!(crate::i18n::tr(&key), key);
        }
        for (_, k, _) in VOLUMES {
            let key = format!("app.dialog.create.volumes.{k}");
            assert_ne!(crate::i18n::tr(&key), key);
        }
        for f in ["zip", "7z"] {
            for (_, k) in methods_for(f) {
                let key = format!("app.dialog.create.methods.{f}.{k}");
                assert_ne!(crate::i18n::tr(&key), key);
            }
        }
    }
}
