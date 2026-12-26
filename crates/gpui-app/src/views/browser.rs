//! 归档浏览（对应 Tauri 版 `Browser.tsx` + `PathBar.tsx` + `useVirtualRows.ts` + `EntryProperties`）。
//! 负责人：browser 模块。
//!
//! 约定：
//! - `ArchiveBrowser::new(archive, window, cx)` 创建；换归档时主窗口重建一个新实例。
//! - 用户操作通过 `cx.emit(AppAction::…)` 交给主窗口（解压、测试、预览、外部打开、
//!   添加、删除、换编码、跳到真实目录、当前目录变化）。
//! - `set_loading` 由主窗口在重新读取（换编码 / 增删后刷新）时调用。
//!
//! 结构：
//! - `tree`：从扁平条目推导目录层级、排序、面包屑与格式化（纯逻辑，带单元测试）；
//! - `pathbar`：路径栏（面包屑 / 点击空白处编辑完整路径）；
//! - `menu`：行右键菜单；
//! - `drag_out`：把条目拖出到应用外（macOS）；
//! - `properties`：条目属性弹窗。
//!
//! 与 Tauri 版一致：双击目录进入，双击文件预览（`AppAction::Preview`）；
//! “用默认程序打开”在右键菜单里（`AppAction::OpenEntryExternal`）。

mod drag_out;
mod menu;
mod pathbar;
mod properties;
mod tree;

pub use tree::fmt_date;

use crate::i18n::{tr, tr_count, tr_with};
use crate::icons::UiIcon;
use crate::settings::AppSettings;
use crate::model::{AppAction, LoadedArchive};
use crate::style::{surface_shadow, BrandButton, ControlShape};
use crate::theme::palette;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{ContextMenuExt, DropdownMenu, PopupMenuItem};
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme, Disableable, Icon, IconName, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::collections::HashSet;
use tree::{Row, SortKey};

pub use tree::fmt_size;

/// 行高（Tauri 版 36px，原生界面略紧凑）。
const ROW_H: f32 = 36.;
const COL_SIZE: f32 = 90.;
const COL_PACKED: f32 = 90.;
const COL_RATIO: f32 = 64.;
const COL_MTIME: f32 = 140.;

/// 当前平台的主修饰键：macOS 用 Cmd，其它平台用 Ctrl。
fn mod_key(m: &Modifiers) -> bool {
    if cfg!(target_os = "macos") {
        m.platform
    } else {
        m.control
    }
}

/// 快捷键提示文字（⌘F / Ctrl+F）。
fn shortcut(key: &str) -> String {
    if cfg!(target_os = "macos") {
        format!("⌘{key}")
    } else {
        format!("Ctrl+{key}")
    }
}

fn search_placeholder() -> String {
    tr_with("gpui.browser.searchPlaceholder", &[("shortcut", shortcut("F"))])
}

pub struct ArchiveBrowser {
    archive: LoadedArchive,
    loading: bool,
    /// 包内当前目录：内部用 "" / "a/b"（不带结尾 `/`），对外见 `cwd()`。
    cwd: String,
    search: String,
    sort_key: SortKey,
    sort_asc: bool,
    /// 选中条目的包内路径（同 Tauri 版，用路径而不是行号，排序 / 搜索变化后仍有效）。
    selected: HashSet<String>,
    /// Shift 范围选择的锚点，也是方向键移动的起点。
    last_clicked: Option<String>,
    /// 当前目录（或搜索结果）的行，状态变化时重算。
    rows: Vec<Row>,
    /// 可增删条目：格式支持且不是分卷。
    editable: bool,
    focus_handle: FocusHandle,
    search_input: Entity<InputState>,
    path_input: Entity<InputState>,
    /// 路径栏处于编辑态（显示完整路径输入框）。
    path_editing: bool,
    /// 下一次渲染时把焦点给路径输入框。
    focus_path_input: bool,
    scroll: UniformListScrollHandle,
    /// 正在进行的拖出（见 `drag_out`），`drag_seq` 每次拖动加一。
    drag_stage: Option<drag_out::DragStage>,
    drag_seq: u64,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<AppAction> for ArchiveBrowser {}

impl Focusable for ArchiveBrowser {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl ArchiveBrowser {
    pub fn new(archive: LoadedArchive, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(search_placeholder())
        });
        let path_input = cx.new(|cx| InputState::new(window, cx));
        let mut lang = crate::i18n::lang();
        let subs = vec![
            // 占位文字存在输入框里，切换界面语言后要重新设置。
            cx.observe_global_in::<AppSettings>(window, move |this, window, cx| {
                let now = crate::i18n::lang();
                if now != lang {
                    lang = now;
                    this.search_input.update(cx, |s, cx| s.set_placeholder(search_placeholder(), window, cx));
                }
            }),
            cx.subscribe_in(&search_input, window, |this, state, ev: &InputEvent, _window, cx| {
                if let InputEvent::Change = ev {
                    this.search = state.read(cx).value().to_string();
                    this.recompute();
                    this.scroll_to_top();
                    cx.notify();
                }
            }),
            cx.subscribe_in(&path_input, window, |this, _, ev: &InputEvent, _window, cx| match ev {
                InputEvent::PressEnter { .. } => this.commit_path(cx),
                InputEvent::Blur => {
                    this.path_editing = false;
                    cx.notify();
                }
                _ => {}
            }),
        ];
        let editable = tree::is_editable_format(&archive.info.format) && archive.info.volumes.is_none();
        let mut this = Self {
            archive,
            loading: false,
            cwd: String::new(),
            search: String::new(),
            sort_key: SortKey::Name,
            sort_asc: true,
            selected: HashSet::new(),
            last_clicked: None,
            rows: Vec::new(),
            editable,
            focus_handle: cx.focus_handle(),
            search_input,
            path_input,
            path_editing: false,
            focus_path_input: false,
            scroll: UniformListScrollHandle::new(),
            drag_stage: None,
            drag_seq: 0,
            _subscriptions: subs,
        };
        this.recompute();
        // Tauri 版的快捷键挂在整个窗口上；这里键盘事件只在焦点位于视图内时到达，
        // 所以创建时先把焦点交给列表，打开归档后即可直接用方向键 / Ctrl+F 等。
        this.focus_handle.focus(window, cx);
        this
    }

    /// 同一个归档重新读取后（增删条目、换编码）换上新列表，保留当前目录、排序、搜索和
    /// 仍然存在的选中项（同 Tauri 版 `key={archivePath}`，只在换归档时重建视图）。
    pub fn replace_archive(&mut self, archive: LoadedArchive, cx: &mut Context<Self>) {
        // 一次性收集所有条目路径及其各级上级目录；逐项全表扫描在大归档全选后换编码时
        // 是“选中数 × 条目数”，会卡住界面。
        let present = present_paths(archive.info.entries.iter().map(|e| e.path.as_str()));
        let exists = |p: &str| present.contains(p);
        // 当前目录被删掉（或换编码后名字变了）就逐级回退到仍存在的上级。
        while !self.cwd.is_empty() && !exists(&self.cwd) {
            self.cwd = self.cwd.rsplit_once('/').map(|(parent, _)| parent.to_string()).unwrap_or_default();
        }
        self.selected.retain(|p| exists(p));
        if self.last_clicked.as_deref().is_some_and(|p| !exists(p)) {
            self.last_clicked = None;
        }
        self.editable = tree::is_editable_format(&archive.info.format) && archive.info.volumes.is_none();
        self.archive = archive;
        self.loading = false;
        self.recompute();
        cx.emit(AppAction::CwdChanged(self.cwd()));
        cx.notify();
    }

    pub fn set_loading(&mut self, loading: bool, cx: &mut Context<Self>) {
        self.loading = loading;
        cx.notify();
    }

    /// 包内当前目录（"" = 根，否则形如 "a/b/"）。
    pub fn cwd(&self) -> String {
        if self.cwd.is_empty() {
            String::new()
        } else {
            format!("{}/", self.cwd)
        }
    }

    // ---------------- 状态 ----------------

    fn recompute(&mut self) {
        self.rows = tree::build_rows(&self.archive.info.entries, &self.cwd, &self.search, self.sort_key, self.sort_asc);
    }

    fn scroll_to_top(&self) {
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
    }

    /// 列表顶部是否有“..”行：搜索时不显示（同 Tauri 版：包根也显示，用来回到所在文件夹）。
    fn has_parent_row(&self) -> bool {
        self.search.trim().is_empty()
    }

    /// 归档所在的真实目录与归档文件名。
    fn archive_parent(&self) -> (String, String) {
        tree::split_parent(&self.archive.path.to_string_lossy())
    }

    /// 选中项，按当前行顺序；不在当前行里的（例如搜索条件变了）排在后面。
    fn selected_paths(&self) -> Vec<String> {
        let mut out: Vec<String> =
            self.rows.iter().filter(|r| self.selected.contains(&r.path)).map(|r| r.path.clone()).collect();
        let mut rest: Vec<String> = self.selected.iter().filter(|p| !out.contains(p)).cloned().collect();
        rest.sort();
        out.extend(rest);
        out
    }

    /// 只选中一项时返回该行。
    fn single_selected_row(&self) -> Option<&Row> {
        if self.selected.len() != 1 {
            return None;
        }
        self.rows.iter().find(|r| self.selected.contains(&r.path))
    }

    fn select_only(&mut self, path: &str) {
        self.selected.clear();
        self.selected.insert(path.to_string());
        self.last_clicked = Some(path.to_string());
    }

    fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search.is_empty() {
            return;
        }
        self.search.clear();
        self.search_input.update(cx, |s, cx| s.set_value("", window, cx));
    }

    /// 进入包内目录（"" = 根）。清空搜索与选择，通知主窗口当前目录变化。
    fn enter_dir(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_search(window, cx);
        self.cwd = path;
        self.selected.clear();
        self.last_clicked = None;
        self.recompute();
        self.scroll_to_top();
        cx.emit(AppAction::CwdChanged(self.cwd()));
        cx.notify();
    }

    /// 返回上级：包根再往上就离开归档，回到归档所在的真实文件夹。
    fn go_up(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.cwd.is_empty() {
            let (parent, _) = self.archive_parent();
            cx.emit(AppAction::NavigateFs(parent));
        } else {
            let up = tree::parent_dir(&self.cwd);
            self.enter_dir(up, window, cx);
        }
    }

    /// 双击 / 回车：目录进入，文件预览。
    fn open_row(&mut self, row: &Row, window: &mut Window, cx: &mut Context<Self>) {
        if row.is_dir {
            self.enter_dir(row.path.clone(), window, cx);
        } else {
            cx.emit(AppAction::Preview(row.path.clone()));
        }
    }

    fn click_sort(&mut self, key: SortKey, cx: &mut Context<Self>) {
        if self.sort_key == key {
            self.sort_asc = !self.sort_asc;
        } else {
            self.sort_key = key;
            self.sort_asc = true;
        }
        self.recompute();
        cx.notify();
    }

    /// 单击：普通单选；Ctrl/Cmd 切换；Shift 从锚点到此行范围加选。
    fn click_row(&mut self, ix: usize, ev: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_handle.focus(window, cx);
        let Some(row) = self.rows.get(ix).cloned() else { return };
        if ev.click_count() >= 2 {
            self.select_only(&row.path);
            self.open_row(&row, window, cx);
            cx.notify();
            return;
        }
        let m = ev.modifiers();
        if mod_key(&m) {
            if !self.selected.remove(&row.path) {
                self.selected.insert(row.path.clone());
            }
            self.last_clicked = Some(row.path);
        } else if m.shift {
            let anchor = self.last_clicked.as_ref().and_then(|p| self.rows.iter().position(|r| &r.path == p));
            match anchor {
                Some(a) => {
                    let (lo, hi) = if a <= ix { (a, ix) } else { (ix, a) };
                    for r in &self.rows[lo..=hi] {
                        self.selected.insert(r.path.clone());
                    }
                }
                None => self.select_only(&row.path),
            }
        } else {
            self.select_only(&row.path);
        }
        cx.notify();
    }

    /// 右键：目标不在已选集合中时先单选它，再弹菜单（同 Tauri 版）。
    fn select_for_menu(&mut self, path: &str, cx: &mut Context<Self>) {
        if !self.selected.contains(path) {
            self.select_only(path);
            cx.notify();
        }
    }

    fn select_all(&mut self, cx: &mut Context<Self>) {
        self.selected = self.rows.iter().map(|r| r.path.clone()).collect();
        cx.notify();
    }

    fn invert_selection(&mut self, cx: &mut Context<Self>) {
        self.selected = self.rows.iter().filter(|r| !self.selected.contains(&r.path)).map(|r| r.path.clone()).collect();
        cx.notify();
    }

    fn extract_selected(&mut self, cx: &mut Context<Self>) {
        let sel = self.selected_paths();
        if !sel.is_empty() {
            cx.emit(AppAction::Extract(sel));
        }
    }

    fn remove_selected(&mut self, cx: &mut Context<Self>) {
        if !self.editable || self.selected.is_empty() {
            return;
        }
        // 主窗口确认后才真正删除；取消时保留选中项。
        cx.emit(AppAction::Remove(self.selected_paths()));
    }

    /// 方向键移动单选（Tauri 版没有，原生列表的常见操作）。
    fn move_selection(&mut self, delta: isize, extend: bool, cx: &mut Context<Self>) {
        if self.rows.is_empty() {
            return;
        }
        let cur = self.last_clicked.as_ref().and_then(|p| self.rows.iter().position(|r| &r.path == p));
        let next = match cur {
            Some(i) => (i as isize + delta).clamp(0, self.rows.len() as isize - 1) as usize,
            None if delta > 0 => 0,
            None => self.rows.len() - 1,
        };
        let path = self.rows[next].path.clone();
        if extend {
            self.selected.insert(path.clone());
            self.last_clicked = Some(path);
        } else {
            self.select_only(&path);
        }
        let offset = usize::from(self.has_parent_row());
        self.scroll.scroll_to_item(next + offset, ScrollStrategy::Nearest);
        cx.notify();
    }

    // ---------------- 键盘 ----------------

    fn on_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = ev.keystroke.key.as_str();
        let m = ev.keystroke.modifiers;
        let modk = mod_key(&m);
        let typing = self.search_input.focus_handle(cx).is_focused(window)
            || self.path_input.focus_handle(cx).is_focused(window);

        if key == "escape" {
            if self.path_editing {
                self.path_editing = false;
                self.focus_handle.focus(window, cx);
            } else if !self.search.is_empty() {
                self.clear_search(window, cx);
                self.recompute();
            } else if !self.selected.is_empty() {
                self.selected.clear();
            } else {
                return;
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if modk && key == "f" {
            self.search_input.update(cx, |s, cx| s.focus(window, cx));
            cx.stop_propagation();
            return;
        }
        if typing {
            return;
        }
        let handled = match key {
            "a" if modk => {
                self.select_all(cx);
                true
            }
            "backspace" if cfg!(target_os = "macos") && m.platform => {
                self.remove_selected(cx);
                true
            }
            "backspace" if !m.modified() => {
                self.go_up(window, cx);
                true
            }
            "delete" => {
                self.remove_selected(cx);
                true
            }
            "enter" => match self.single_selected_row().cloned() {
                Some(row) => {
                    self.open_row(&row, window, cx);
                    true
                }
                None => false,
            },
            "space" => match self.single_selected_row().cloned() {
                Some(row) if !row.is_dir => {
                    cx.emit(AppAction::Preview(row.path));
                    true
                }
                _ => false,
            },
            "up" => {
                self.move_selection(-1, m.shift, cx);
                true
            }
            "down" => {
                self.move_selection(1, m.shift, cx);
                true
            }
            _ => false,
        };
        if handled {
            cx.stop_propagation();
        }
    }

    // ---------------- 渲染 ----------------

    fn render_toolbar(&self, cx: &Context<Self>) -> impl IntoElement {
        let n = self.selected.len();
        let with_count = |key: &str| if n > 0 { format!("{} ({n})", tr(key)) } else { tr(key) };
        let weak = cx.entity().downgrade();
        let current = self.archive.encoding.clone();
        let enc_label = encoding_label(&current);
        h_flex()
            .flex_wrap()
            .gap_2()
            .px(px(14.))
            .pt(px(9.))
            .pb(px(10.))
            .child(
                Button::new("extract-all")
                    .primary()
                    .small()
                    .control()
                    .brand(true, cx)
                    .icon(UiIcon::Extract.icon())
                    .label(tr("gpui.browser.extractAll"))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(AppAction::Extract(Vec::new())))),
            )
            .child(
                Button::new("extract-selected")
                    .small()
                    .control()
                    .icon(UiIcon::Extract.icon())
                    .label(with_count("gpui.browser.extractSelected"))
                    .disabled(n == 0)
                    .on_click(cx.listener(|this, _, _, cx| this.extract_selected(cx))),
            )
            .child(
                Button::new("verify")
                    .small()
                    .control()
                    .icon(UiIcon::Verify.icon())
                    .label(tr("gpui.browser.verify"))
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(AppAction::Test))),
            )
            .when(self.editable, |bar| {
                bar.child(
                    Button::new("add")
                        .small()
                        .control()
                        .icon(UiIcon::Add.icon())
                        .label(tr("gpui.browser.add"))
                        .tooltip(tr("gpui.browser.addTitle"))
                        .on_click(cx.listener(|this, _, _, cx| cx.emit(AppAction::AddFiles { dir: this.cwd() }))),
                )
                .child(
                    Button::new("delete")
                        .small()
                        .control()
                        .danger_text(n > 0, cx)
                        .icon(UiIcon::Delete.icon())
                        .label(with_count("gpui.browser.delete"))
                        .tooltip(tr("gpui.browser.deleteTitle"))
                        .disabled(n == 0)
                        .on_click(cx.listener(|this, _, _, cx| this.remove_selected(cx))),
                )
            })
            .child(div().flex_1())
            .child(
                Button::new("encoding")
                    .small()
                    .control()
                    .outline()
                    .label(enc_label)
                    .dropdown_caret(true)
                    .tooltip(tr("gpui.browser.encodingTitle"))
                    .dropdown_menu(move |mut menu, _, _| {
                        for (value, _) in tree::ENCODINGS {
                            let weak = weak.clone();
                            menu = menu.item(
                                PopupMenuItem::new(encoding_label(value)).checked(value == current).on_click(
                                    move |_, _, cx| {
                                        let _ = weak.update(cx, |this, cx| {
                                            if this.archive.encoding != value {
                                                cx.emit(AppAction::EncodingChanged(value.to_string()));
                                            }
                                        });
                                    },
                                ),
                            );
                        }
                        menu
                    }),
            )
            .child(
                div().w(px(210.)).child(
                    Input::new(&self.search_input)
                        .h(crate::style::CONTROL_HEIGHT)
                        .rounded(crate::style::CONTROL_RADIUS)
                        .bg(palette(cx).bg_elev)
                        .cleanable(true)
                        .prefix(Icon::new(IconName::Search).small()),
                ),
            )
    }

    fn render_header(&self, cx: &Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let arrow = |k: SortKey| {
            if self.sort_key == k {
                if self.sort_asc {
                    " ↑"
                } else {
                    " ↓"
                }
            } else {
                ""
            }
        };
        let cell = |id: &'static str, label: String, key: Option<SortKey>| {
            div()
                .id(id)
                .whitespace_nowrap()
                .child(match key {
                    Some(k) => format!("{label}{}", arrow(k)),
                    None => label,
                })
                .when_some(key, |d, k| {
                    d.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| this.click_sort(k, cx)))
                })
        };
        let p = palette(cx);
        h_flex()
            .flex_none()
            .h(px(34.))
            .px_3()
            .gap_3()
            .text_size(px(12.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme.muted_foreground)
            // 表头：`color-mix(bg-elev 88%, accent-soft 12%)`。GPUI 的 overflow_hidden 只按矩形裁剪，
            // 不按圆角裁，表头底色得自己带上和卡片一致的顶部圆角（卡片 14px 减去 1px 描边）。
            .bg(p.bg_elev.blend(p.accent_soft.opacity(0.12)))
            .rounded_t(px(13.))
            .border_b_1()
            .border_color(theme.border)
            .child(cell("col-name", tr("gpui.browser.col.name"), Some(SortKey::Name)).flex_1().min_w_0())
            .child(cell("col-size", tr("gpui.browser.col.size"), Some(SortKey::Size)).w(px(COL_SIZE)).text_right())
            .child(cell("col-packed", tr("gpui.browser.col.packed"), None).w(px(COL_PACKED)).text_right())
            .child(cell("col-ratio", tr("gpui.browser.col.ratio"), Some(SortKey::Ratio)).w(px(COL_RATIO)).text_right())
            .child(cell("col-mtime", tr("gpui.browser.col.modified"), Some(SortKey::Mtime)).w(px(COL_MTIME)))
    }

    /// 顶部的“..”行：双击返回上级（包根时回到归档所在文件夹）。
    fn render_parent_row(&self, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let label = if self.cwd.is_empty() { tr("gpui.browser.parentFolder") } else { "..".to_string() };
        h_flex()
            .id("parent-row")
            .w_full()
            .h(px(ROW_H))
            .px_3()
            .gap_2()
            .text_sm()
            .border_b_1()
            .border_color(theme.border.opacity(0.45))
            .hover(|s| s.bg(theme.list_hover))
            .on_click(cx.listener(|this, ev: &ClickEvent, window, cx| {
                this.focus_handle.focus(window, cx);
                if ev.click_count() >= 2 {
                    this.go_up(window, cx);
                }
            }))
            .child(UiIcon::Up.icon().size(px(18.)).text_color(palette(cx).accent_text))
            .child(label)
            .into_any_element()
    }

    fn render_row(&self, ix: usize, row: &Row, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let selected = self.selected.contains(&row.path);
        let muted = theme.muted_foreground;
        let p = palette(cx);
        let accent = p.accent_text;
        let size = if row.is_dir && row.size == 0 { "—".to_string() } else { tree::fmt_size(row.size) };
        let packed = if row.compressed > 0 { tree::fmt_size(row.compressed) } else { "—".to_string() };
        let ratio = tree::ratio_of(row.size, row.compressed).map_or("—".to_string(), |r| format!("{r}%"));
        let fallback = if row.is_dir { UiIcon::Folder } else { UiIcon::File }.icon().text_color(accent);
        let icon = crate::style::file_icon(&row.name, row.is_dir, fallback, cx);
        let path_for_menu = row.path.clone();
        let weak = cx.entity().downgrade();
        let (drag_owner, payload_owner) = (weak.clone(), weak.clone());
        h_flex()
            .id(("row", ix))
            .when(drag_out::ENABLED, |d| {
                d.on_drag(drag_out::EntryDrag(row.path.clone()), move |drag, _, _, cx| {
                    let label = drag_owner.update(cx, |this, cx| this.begin_drag_out(&drag.0, cx)).unwrap_or_default();
                    cx.new(|_| crate::style::DragGhost(label))
                })
                .external_drag_payload(move |_: &drag_out::EntryDrag, _, cx| {
                    payload_owner.update(cx, |this, _| this.drag_out_payload()).ok().flatten()
                })
            })
            .w_full()
            .h(px(ROW_H))
            .relative()
            .px_3()
            .gap_3()
            .text_sm()
            .border_b_1()
            .border_color(theme.border.opacity(0.45))
            // 选中：淡强调色底 + 左侧 3px 强调色竖条（同 Tauri 版的 inset box-shadow）。
            .when(selected, |d| {
                d.bg(p.accent.opacity(0.11))
                    .child(div().absolute().left_0().top_0().bottom_0().w(px(3.)).bg(p.accent))
            })
            .when(!selected, |d| d.hover(|s| s.bg(theme.list_hover)))
            .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| this.click_row(ix, ev, window, cx)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _, window, cx| {
                    this.focus_handle.focus(window, cx);
                    this.select_for_menu(&path_for_menu, cx);
                }),
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .child(icon)
                    .child(div().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(row.name.clone()))
                    .when(row.encrypted, |d| {
                        d.child(
                            div()
                                .id(("lock", ix))
                                .flex_none()
                                .tooltip(|window, cx| Tooltip::new(tr("gpui.browser.encrypted")).build(window, cx))
                                .child(UiIcon::Lock.icon().size(px(13.)).text_color(accent)),
                        )
                    }),
            )
            .child(div().w(px(COL_SIZE)).flex_none().text_right().text_color(muted).child(size))
            .child(div().w(px(COL_PACKED)).flex_none().text_right().text_color(muted).child(packed))
            .child(div().w(px(COL_RATIO)).flex_none().text_right().text_color(muted).child(ratio))
            .child(div().w(px(COL_MTIME)).flex_none().whitespace_nowrap().text_color(muted).child(tree::fmt_date(row.mtime)))
            .context_menu(move |menu, window, cx| menu::build(weak.clone(), menu, window, cx))
            .into_any_element()
    }

    fn render_list(&self, cx: &Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let parent = self.has_parent_row();
        let body: AnyElement = if self.rows.is_empty() {
            let msg = if self.search.trim().is_empty() { tr("gpui.browser.emptyFolder") } else { tr("gpui.browser.noMatch") };
            v_flex()
                .flex_1()
                .when(parent, |d| d.child(self.render_parent_row(cx)))
                .child(div().py(px(30.)).w_full().text_center().text_sm().text_color(theme.muted_foreground).child(msg))
                .into_any_element()
        } else {
            let count = self.rows.len() + usize::from(parent);
            div()
                .id("rows-wrap")
                .relative()
                .flex_1()
                .min_h_0()
                .child(
                    uniform_list(
                        "archive-rows",
                        count,
                        cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                            range
                                .filter_map(|i| {
                                    if parent && i == 0 {
                                        return Some(this.render_parent_row(cx));
                                    }
                                    let ix = i - usize::from(parent);
                                    let row = this.rows.get(ix)?.clone();
                                    Some(this.render_row(ix, &row, cx))
                                })
                                .collect()
                        }),
                    )
                    .track_scroll(&self.scroll)
                    .size_full(),
                )
                .vertical_scrollbar(&self.scroll)
                .into_any_element()
        };
        v_flex()
            .flex_1()
            .min_h_0()
            .mx(px(14.))
            .mb(px(10.))
            .rounded(px(14.))
            .border_1()
            .border_color(theme.border)
            // 列表卡片：`.filelist` 的 bg-elev 96% 与 `--surface-shadow`。
            .bg(palette(cx).bg_elev.opacity(0.96))
            .shadow(surface_shadow(&palette(cx)))
            .overflow_hidden()
            .child(self.render_header(cx))
            .child(body)
    }

    fn render_status(&self, cx: &Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let info = &self.archive.info;
        let n = self.selected.len() as u64;
        let left = if n > 0 {
            let sel_rows: Vec<&Row> = self.rows.iter().filter(|r| self.selected.contains(&r.path)).collect();
            let mut s = tr_count("gpui.browser.status.selected", n, &[]);
            if sel_rows.iter().any(|r| !r.is_dir) {
                let bytes: u64 = sel_rows.iter().map(|r| r.size).sum();
                s.push_str(&format!(" · {}", tree::fmt_size(bytes)));
            }
            s
        } else {
            let mut s = tr_count(
                "gpui.browser.status.summary",
                info.entries.len() as u64,
                &[("size", tree::fmt_size(info.total_size)), ("packed", tree::fmt_size(info.total_compressed))],
            );
            if let Some(r) = tree::ratio_of(info.total_size, info.total_compressed) {
                s.push_str(" · ");
                s.push_str(&tr_with("gpui.browser.status.ratio", &[("ratio", r.to_string())]));
            }
            s
        };
        let volumes = info.volumes.as_ref().map(|v| {
            let incomplete = !v.missing.is_empty();
            let kind_key = match v.kind {
                origami_core::volume::VolumeKind::Numeric => "gpui.browser.volumeKind.numeric",
                origami_core::volume::VolumeKind::RarPart => "gpui.browser.volumeKind.rarPart",
                origami_core::volume::VolumeKind::RarOld => "gpui.browser.volumeKind.rarOld",
                origami_core::volume::VolumeKind::ZipSpanned => "gpui.browser.volumeKind.zipSpanned",
            };
            let mut tip = vec![tr(kind_key), tr_with("gpui.browser.volumeTotal", &[("size", tree::fmt_size(v.total_size))])];
            if incomplete {
                tip.push(tr_count("gpui.browser.volumeMissing", v.missing.len() as u64, &[("names", v.missing.join(", "))]));
            }
            let tip = tip.join("\n");
            let mut label = tr_count("gpui.browser.volumes", v.count as u64, &[]);
            if incomplete {
                label.push_str(&tr("gpui.browser.volumesIncomplete"));
            }
            h_flex()
                .id("status-volumes")
                .gap_1()
                .when(incomplete, |d| d.text_color(theme.danger))
                .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                .child(UiIcon::Layers.icon().size(px(13.)))
                .child(label)
        });
        let comment = info.comment.clone().filter(|c| !c.trim().is_empty()).map(|c| {
            h_flex()
                .id("status-comment")
                .gap_1()
                .tooltip(move |window, cx| Tooltip::new(c.clone()).build(window, cx))
                .child(UiIcon::Comment.icon().size(px(13.)))
                .child(tr("gpui.browser.hasComment"))
        });
        h_flex()
            .flex_none()
            .gap_4()
            .px_4()
            .pt(px(3.))
            .pb(px(10.))
            .text_size(px(12.))
            .text_color(theme.muted_foreground)
            .child(div().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(left))
            .child(div().flex_1())
            .children(volumes)
            .when(info.has_encrypted, |d| {
                d.child(
                    h_flex()
                        .gap_1()
                        .child(UiIcon::Lock.icon().size(px(13.)))
                        .child(tr("gpui.browser.hasEncrypted")),
                )
            })
            .children(comment)
            .child(info.format.clone())
    }
}

/// 编码选项的显示名。
fn encoding_label(value: &str) -> String {
    if value == "auto" {
        return tr("gpui.browser.encoding.auto");
    }
    tree::ENCODINGS
        .iter()
        .find(|(v, _)| *v == value)
        .map(|(_, l)| l.to_string())
        .unwrap_or_else(|| value.to_string())
}

impl Render for ArchiveBrowser {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.focus_path_input) {
            self.path_input.update(cx, |s, cx| s.focus(window, cx));
        }
        let theme = cx.theme();
        let loading = self.loading.then(|| {
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(theme.background.opacity(0.6))
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(tr("welcome.reading"))
        });
        v_flex()
            .id("archive-browser")
            .key_context("ArchiveBrowser")
            .track_focus(&self.focus_handle)
            .relative()
            .size_full()
            .min_h_0()
            .text_color(theme.foreground)
            .on_key_down(cx.listener(Self::on_key_down))
            .child(self.render_toolbar(cx))
            .child(self.render_pathbar(cx))
            .child(self.render_list(cx))
            .child(self.render_status(cx))
            .children(loading)
    }
}

/// 条目路径（去掉末尾 `/`）及其全部上级目录，例如 `a/b/c.txt` → `a`、`a/b`、`a/b/c.txt`。
fn present_paths<'a>(paths: impl Iterator<Item = &'a str>) -> HashSet<&'a str> {
    let mut set = HashSet::new();
    for path in paths {
        let mut p = path.trim_end_matches('/');
        // 上级已经在集合里，说明更上层也都在了。
        while !p.is_empty() && set.insert(p) {
            p = p.rsplit_once('/').map(|(parent, _)| parent).unwrap_or("");
        }
    }
    set
}

#[cfg(test)]
mod present_paths_tests {
    use super::present_paths;

    #[test]
    fn includes_every_ancestor() {
        let set = present_paths(["a/b/c.txt", "a/d/", "e"].into_iter());
        for p in ["a", "a/b", "a/b/c.txt", "a/d", "e"] {
            assert!(set.contains(p), "{p}");
        }
        assert!(!set.contains("a/b/c"));
        assert!(!set.contains("b"));
    }
}
