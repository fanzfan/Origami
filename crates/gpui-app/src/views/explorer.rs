//! 文件系统浏览（对应 Tauri 版 `FileExplorer.tsx`、`PathBar.tsx` 与后端 `list_dir`）。负责人：explorer 模块。
//!
//! 约定：
//! - `FileExplorer::new(window, cx)` 创建；`navigate(path)` 进入目录：None = 主目录，
//!   Some("") = 此电脑（Windows 驱动器列表；其他平台为 "/"）。创建后由主窗口调用一次 `navigate`。
//! - 打开归档 / 打开文件 / 压缩所选 通过 `cx.emit(AppAction::…)` 交给主窗口；
//!   读目录失败时 emit `AppAction::Toast`（保持停留在原目录，同 Tauri 版）。
//! - `current_path()` 供主窗口显示标题；`refresh` 在新建压缩包后由主窗口调用。
//!
//! 交互（同 Tauri 版）：单击选中，Ctrl/⌘ 加选，Shift 连选；双击目录进入、双击归档打开、
//! 双击其它文件先按内容探测，是归档就打开，否则用默认程序打开；右键菜单：压缩、
//! 在 Origami 中打开、用默认程序打开、打开文件夹、复制路径。键盘：Backspace 上级、
//! Enter 打开、Esc 取消选择、Ctrl/⌘+A 全选。
//! 地址栏平时显示面包屑，点击空白处切换为可编辑输入框，回车跳转、Esc / 失焦取消。
//!
//! 拖出到应用外只在 macOS 上启用。GPUI 0.3 的 `external_drag_payload` 在 macOS 与
//! Linux Wayland 上已实现，官方的 Windows 后端还没有，需要自己调 `SHDoDragDrop`。

mod fs;

pub use fs::{DirListing, FsEntry};

use crate::i18n::{tr, tr_count, tr_with};
use crate::icons::UiIcon;
use crate::model::{AppAction, ToastKind};
use fs::SortKey;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{ContextMenuExt, PopupMenu, PopupMenuItem};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme, Disableable, Icon, IconName, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use crate::style::{soft_shadow, surface_shadow, BrandButton, ControlShape};
use crate::theme::palette;
use std::collections::HashSet;
use std::ops::Range;
use std::path::PathBuf;

const ROW_H: f32 = 36.;
const SIZE_W: f32 = 110.;
const DATE_W: f32 = 160.;

/// 平台主修饰键：macOS 为 ⌘，其它为 Ctrl。
fn secondary(m: &Modifiers) -> bool {
    if cfg!(target_os = "macos") {
        m.platform
    } else {
        m.control
    }
}

pub struct FileExplorer {
    listing: DirListing,
    /// 排好序的条目（渲染与连选都以它为准）。
    rows: Vec<FsEntry>,
    loading: bool,
    /// 每次 navigate 自增；后台读取完成时只接受最新一次的结果。
    load_seq: u64,
    sort_key: SortKey,
    sort_asc: bool,
    selected: HashSet<String>,
    last_clicked: Option<String>,
    editing_path: bool,
    path_input: Entity<InputState>,
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
    _subscriptions: Vec<Subscription>,
}

/// 拖动的值：按下的行号。实际拖哪些由当时的选中项决定。
struct FsDrag(usize);

impl EventEmitter<AppAction> for FileExplorer {}

impl Focusable for FileExplorer {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl FileExplorer {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let path_input = cx.new(|cx| InputState::new(window, cx));
        let sub = cx.subscribe_in(&path_input, window, |this, _, ev: &InputEvent, window, cx| match ev {
            InputEvent::PressEnter { .. } => this.commit_path(window, cx),
            InputEvent::Blur => {
                if this.editing_path {
                    this.editing_path = false;
                    cx.notify();
                }
            }
            _ => {}
        });
        Self {
            listing: DirListing { path: fs::home_path(), parent: None, entries: Vec::new() },
            rows: Vec::new(),
            loading: false,
            load_seq: 0,
            sort_key: SortKey::Name,
            sort_asc: true,
            selected: HashSet::new(),
            last_clicked: None,
            editing_path: false,
            path_input,
            focus: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
            _subscriptions: vec![sub],
        }
    }

    /// 进入目录：None = 主目录，Some("") = 此电脑。目录在后台线程读取。
    pub fn navigate(&mut self, path: Option<String>, cx: &mut Context<Self>) {
        self.load(path, false, cx);
    }

    /// 重新读取当前目录，尽量保留选择（新建压缩包后由主窗口调用）。
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let path = self.listing.path.clone();
        self.load(Some(path), true, cx);
    }

    /// 当前目录；"" = 此电脑。
    pub fn current_path(&self) -> String {
        self.listing.path.clone()
    }

    fn load(&mut self, path: Option<String>, keep_selection: bool, cx: &mut Context<Self>) {
        self.load_seq += 1;
        let seq = self.load_seq;
        self.loading = true;
        cx.notify();
        let task = cx.background_executor().spawn(async move { fs::list_dir(path) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.load_seq != seq {
                    return; // 已有更新的跳转，丢弃旧结果
                }
                this.loading = false;
                match result {
                    Ok(listing) => this.apply_listing(listing, keep_selection),
                    Err(message) => {
                        cx.emit(AppAction::Toast(
                            ToastKind::Error,
                            tr_with("app.error.browseDirectory", &[("message", message)]),
                        ));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn apply_listing(&mut self, listing: DirListing, keep_selection: bool) {
        let same_dir = listing.path == self.listing.path;
        self.listing = listing;
        self.rows = self.listing.entries.clone();
        fs::sort_entries(&mut self.rows, self.sort_key, self.sort_asc);
        if keep_selection && same_dir {
            let alive: HashSet<&str> = self.rows.iter().map(|r| r.path.as_str()).collect();
            self.selected.retain(|p| alive.contains(p.as_str()));
        } else {
            self.selected.clear();
            self.last_clicked = None;
        }
        if !same_dir {
            self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        }
    }

    fn go_parent(&mut self, cx: &mut Context<Self>) {
        if let Some(parent) = self.listing.parent.clone() {
            self.navigate(Some(parent), cx);
        }
    }

    fn click_sort(&mut self, key: SortKey, cx: &mut Context<Self>) {
        if self.sort_key == key {
            self.sort_asc = !self.sort_asc;
        } else {
            self.sort_key = key;
            self.sort_asc = true;
        }
        fs::sort_entries(&mut self.rows, self.sort_key, self.sort_asc);
        cx.notify();
    }

    // ---------------- 选择 ----------------

    fn click_row(&mut self, ix: usize, modifiers: Modifiers, cx: &mut Context<Self>) {
        let Some(path) = self.rows.get(ix).map(|r| r.path.clone()) else { return };
        if secondary(&modifiers) {
            if !self.selected.remove(&path) {
                self.selected.insert(path.clone());
            }
        } else if modifiers.shift && self.last_clicked.is_some() {
            let anchor = self.last_clicked.as_ref().and_then(|p| self.rows.iter().position(|r| &r.path == p));
            match anchor {
                Some(a) => {
                    let (lo, hi) = (a.min(ix), a.max(ix));
                    for r in &self.rows[lo..=hi] {
                        self.selected.insert(r.path.clone());
                    }
                }
                None => self.select_only(&path),
            }
            // Shift 连选不移动锚点之外的语义同 Tauri 版：锚点更新为本次点击。
        } else {
            self.select_only(&path);
        }
        self.last_clicked = Some(path);
        cx.notify();
    }

    fn select_only(&mut self, path: &str) {
        self.selected.clear();
        self.selected.insert(path.to_string());
    }

    /// 右键：未选中的行先单选它。
    fn ensure_selected(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(path) = self.rows.get(ix).map(|r| r.path.clone()) else { return };
        if !self.selected.contains(&path) {
            self.select_only(&path);
            self.last_clicked = Some(path);
            cx.notify();
        }
    }

    /// 开始拖动第 `ix` 行：未选中则先选中它。返回跟随指针的文字。
    fn begin_drag_out(&mut self, ix: usize, cx: &mut Context<Self>) -> SharedString {
        self.ensure_selected(ix, cx);
        let mut names = self.rows.iter().filter(|r| self.selected.contains(&r.path)).map(|r| &r.name);
        match (names.next(), names.count()) {
            (Some(one), 0) => one.clone().into(),
            (_, more) => tr_count("app.drag.items", more as u64 + 1, &[]).into(),
        }
    }

    fn drag_out_payload(&self) -> ExternalDragPayload {
        let picked = self.rows.iter().filter(|r| self.selected.contains(&r.path));
        ExternalDragPayload::Files(FileDragPaths::new(picked.map(|r| (r.path.clone().into(), r.is_dir))))
    }

    /// 选中项（按列表顺序）。
    fn selected_paths(&self) -> Vec<String> {
        self.rows.iter().filter(|r| self.selected.contains(&r.path)).map(|r| r.path.clone()).collect()
    }

    fn selected_bytes(&self) -> u64 {
        self.rows.iter().filter(|r| self.selected.contains(&r.path)).map(|r| r.size).sum()
    }

    // ---------------- 动作 ----------------

    fn open_entry(&mut self, entry: FsEntry, cx: &mut Context<Self>) {
        if entry.is_dir {
            self.navigate(Some(entry.path), cx);
            return;
        }
        let path = PathBuf::from(&entry.path);
        if fs::is_archive(&entry.path) {
            cx.emit(AppAction::OpenArchive(path));
            return;
        }
        // 扩展名不像压缩包时按内容再确认一次：没后缀或后缀写错的包也能直接打开，
        // 确实不是压缩包才交给系统默认程序。
        let probe = cx.background_executor().spawn({
            let path = path.clone();
            async move { origami_core::detect_format(&path).is_ok() }
        });
        cx.spawn(async move |this, cx| {
            let is_archive = probe.await;
            let _ = this.update(cx, |_, cx| {
                cx.emit(if is_archive { AppAction::OpenArchive(path) } else { AppAction::OpenFile(path) });
            });
        })
        .detach();
    }

    fn open_selected(&mut self, cx: &mut Context<Self>) {
        let paths = self.selected_paths();
        if let [one] = paths.as_slice() {
            if let Some(entry) = self.rows.iter().find(|r| &r.path == one).cloned() {
                self.open_entry(entry, cx);
            }
        }
    }

    fn compress(&mut self, paths: Vec<String>, cx: &mut Context<Self>) {
        if !paths.is_empty() {
            cx.emit(AppAction::Compress(paths.into_iter().map(PathBuf::from).collect()));
        }
    }

    // ---------------- 地址栏 ----------------

    fn start_edit_path(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editing_path = true;
        let full = self.listing.path.clone();
        self.path_input.update(cx, |s, cx| {
            s.set_value(full, window, cx);
            s.focus(window, cx);
        });
        cx.notify();
    }

    fn cancel_edit_path(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editing_path = false;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn commit_path(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.editing_path {
            return;
        }
        let v = self.path_input.read(cx).value().trim().to_string();
        self.cancel_edit_path(window, cx);
        if !v.is_empty() && v != self.listing.path {
            self.navigate(Some(v), cx);
        }
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // 只处理焦点就在列表本身时的按键（地址栏输入框有自己的焦点）。
        if !self.focus.is_focused(window) {
            return;
        }
        let ks = &ev.keystroke;
        match ks.key.as_str() {
            "backspace" if !secondary(&ks.modifiers) => self.go_parent(cx),
            "enter" => self.open_selected(cx),
            "escape" => {
                self.selected.clear();
                cx.notify();
            }
            "a" if secondary(&ks.modifiers) => {
                self.selected = self.rows.iter().map(|r| r.path.clone()).collect();
                cx.notify();
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    // ---------------- 渲染 ----------------

    fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self.selected.len();
        let compress_label =
            if count > 0 { tr_with("gpui.explorer.compressCount", &[("count", count.to_string())]) } else { tr("gpui.explorer.compress") };
        h_flex()
            .gap_2()
            .px(px(14.))
            .pt(px(9.))
            .pb(px(10.))
            .child(
                Button::new("fs-up")
                    .small()
                    .control()
                    .icon(UiIcon::Up)
                    .label(tr("gpui.explorer.up"))
                    .tooltip(tr("gpui.explorer.upTooltip"))
                    .disabled(self.listing.parent.is_none())
                    .on_click(cx.listener(|this, _, _, cx| this.go_parent(cx))),
            )
            .child(
                Button::new("fs-compress")
                    .small()
                    .primary()
                    .control()
                    .brand(count > 0, cx)
                    .icon(UiIcon::FolderArchive)
                    .label(compress_label)
                    .tooltip(tr("gpui.explorer.compressTooltip"))
                    .disabled(count == 0)
                    .on_click(cx.listener(|this, _, _, cx| {
                        let paths = this.selected_paths();
                        this.compress(paths, cx);
                    })),
            )
            .child(div().flex_1())
            .child(
                Button::new("fs-refresh")
                    .small()
                    .ghost()
                    .size(crate::style::CONTROL_HEIGHT)
                    .rounded(crate::style::CONTROL_RADIUS)
                    .icon(IconName::RefreshCw)
                    .tooltip(tr("gpui.explorer.refresh"))
                    .loading(self.loading)
                    .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
            )
    }

    fn render_path_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let p = palette(cx);
        // 与归档视图的面包屑同款（`.breadcrumb`）。
        let bar = h_flex()
            .id("fs-pathbar")
            .flex_none()
            .mx(px(14.))
            .mb(px(10.))
            .min_h(px(40.))
            .px(px(10.))
            .gap(px(2.))
            .rounded(px(11.))
            .border_1()
            .border_color(theme.border)
            .bg(p.bg_elev.opacity(0.9))
            .shadow(soft_shadow(&p))
            .text_sm();
        if self.editing_path {
            return bar
                .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                    if ev.keystroke.key == "escape" {
                        this.cancel_edit_path(window, cx);
                        cx.stop_propagation();
                    }
                }))
                .child(Input::new(&self.path_input).small().appearance(false).w_full())
                .into_any_element();
        }
        let crumbs = fs::breadcrumbs(&self.listing.path);
        let last = crumbs.len() - 1;
        let (muted, fg, hover) = (theme.muted_foreground, theme.foreground, theme.secondary_hover);
        let mut row = bar;
        for (i, c) in crumbs.into_iter().enumerate() {
            if i > 0 {
                row = row.child(div().text_color(muted).opacity(0.6).px_0p5().child("›"));
            }
            let is_this_pc = c.path.is_empty() && i == 0;
            let label = if is_this_pc { tr("app.title.thisComputer") } else { c.label.clone() };
            let target = c.path.clone();
            row = row.child(
                h_flex()
                    .id(("crumb", i))
                    .gap_1()
                    .px_2()
                    .py(px(3.))
                    .rounded(px(6.))
                    .flex_shrink_0()
                    .cursor_pointer()
                    .text_color(if i == last { fg } else { muted })
                    .when(i == last, |d| d.font_weight(FontWeight::SEMIBOLD))
                    .hover(move |s| s.bg(hover))
                    .when(is_this_pc, |d| d.child("💻"))
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.navigate(Some(target.clone()), cx);
                    })),
            );
        }
        row.child(
            div()
                .id("fs-pathspace")
                .flex_1()
                .h_full()
                .cursor_text()
                .tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new(tr("gpui.explorer.editPathHint")).build(window, cx))
                .on_click(cx.listener(|this, _, window, cx| this.start_edit_path(window, cx))),
        )
        .into_any_element()
    }

    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let arrow = |k: SortKey| {
            if self.sort_key == k {
                if self.sort_asc { " ↑" } else { " ↓" }
            } else {
                ""
            }
        };
        let cell = |id: &'static str, key: SortKey, label: String| {
            div()
                .id(id)
                .cursor_pointer()
                .hover(|s| s.text_color(theme.foreground))
                .child(format!("{label}{}", arrow(key)))
                .on_click(cx.listener(move |this, _, _, cx| this.click_sort(key, cx)))
        };
        let p = palette(cx);
        h_flex()
            .flex_none()
            .px_3()
            .h(px(34.))
            .text_size(px(12.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme.muted_foreground)
            .bg(p.bg_elev.blend(p.accent_soft.opacity(0.12)))
            // 卡片的顶部圆角（见归档视图表头的说明）。
            .rounded_t(px(13.))
            .border_b_1()
            .border_color(theme.border)
            .child(cell("fs-h-name", SortKey::Name, tr("gpui.explorer.column.name")).flex_1().min_w_0())
            .child(cell("fs-h-size", SortKey::Size, tr("gpui.explorer.column.size")).w(px(SIZE_W)).text_right().pr_4())
            .child(cell("fs-h-mtime", SortKey::Mtime, tr("gpui.explorer.column.modified")).w(px(DATE_W)))
    }

    /// 列表行：`ix` 为显示序号（有上级行时 0 号是 ".."）。
    fn render_rows(&mut self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let has_parent = self.listing.parent.is_some();
        let theme = cx.theme();
        let p = palette(cx);
        let (sel_bg, hover_bg, muted, accent) = (p.accent.opacity(0.11), p.bg_hover, theme.muted_foreground, p.accent_text);
        let (row_border, sel_bar) = (theme.border.opacity(0.45), p.accent);
        let weak = cx.entity().downgrade();
        let mut out = Vec::with_capacity(range.len());
        for display_ix in range {
            if has_parent && display_ix == 0 {
                let parent = self.listing.parent.clone().unwrap_or_default();
                out.push(
                    h_flex()
                        .id("fs-parent-row")
                        .w_full()
                        .h(px(ROW_H))
                        .px_3()
                        .gap_2()
                        .text_sm()
                        .border_b_1()
                        .border_color(row_border)
                        .hover(|s| s.bg(hover_bg))
                        .child(UiIcon::Up.icon().size(px(18.)).text_color(accent))
                        .child("..")
                        .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                            if ev.click_count() >= 2 {
                                this.navigate(Some(parent.clone()), cx);
                            }
                        }))
                        .into_any_element(),
                );
                continue;
            }
            let ix = display_ix - usize::from(has_parent);
            let Some(r) = self.rows.get(ix) else { continue };
            let selected = self.selected.contains(&r.path);
            let is_drive = r.is_dir && self.listing.path.is_empty();
            let icon = if is_drive {
                Icon::new(IconName::HardDrive).size(px(18.)).flex_none().text_color(muted).into_any_element()
            } else {
                let fallback = if r.is_dir { UiIcon::Folder } else { UiIcon::File }.icon().text_color(accent);
                crate::style::file_icon(&r.name, r.is_dir, fallback, cx)
            };
            let row_path = r.path.clone();
            let entry = r.clone();
            let menu_owner = weak.clone();
            let (drag_owner, payload_owner) = (weak.clone(), weak.clone());
            out.push(
                h_flex()
                    .id(("fs-row", ix))
                    // 已经是真实文件，指针离开窗口时直接交给系统。
                    .when(cfg!(target_os = "macos"), |d| {
                        d.on_drag(FsDrag(ix), move |drag, _, _, cx| {
                            let label = drag_owner.update(cx, |this, cx| this.begin_drag_out(drag.0, cx)).unwrap_or_default();
                            cx.new(|_| crate::style::DragGhost(label))
                        })
                        .external_drag_payload(move |_: &FsDrag, _, cx| {
                            payload_owner.update(cx, |this, _| this.drag_out_payload()).ok()
                        })
                    })
                    .w_full()
                    .h(px(ROW_H))
                    .relative()
                    .px_3()
                    .gap_2()
                    .text_sm()
                    .border_b_1()
                    .border_color(row_border)
                    // 选中：淡强调色底 + 左侧 3px 强调色竖条（同归档视图）。
                    .when(selected, |d| {
                        d.bg(sel_bg).child(div().absolute().left_0().top_0().bottom_0().w(px(3.)).bg(sel_bar))
                    })
                    .when(!selected, |d| d.hover(|s| s.bg(hover_bg)))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, _, window, cx| {
                            window.focus(&this.focus, cx);
                            this.ensure_selected(ix, cx);
                        }),
                    )
                    .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                        window.focus(&this.focus, cx);
                        if ev.click_count() >= 2 {
                            this.open_entry(entry.clone(), cx);
                        } else {
                            this.click_row(ix, ev.modifiers(), cx);
                        }
                    }))
                    .child(icon)
                    .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(r.name.clone()))
                    .child(
                        div()
                            .w(px(SIZE_W))
                            .pr_4()
                            .text_right()
                            .text_color(muted)
                            .child(if r.is_dir { "—".to_string() } else { fs::fmt_size(r.size) }),
                    )
                    .child(div().w(px(DATE_W)).text_color(muted).whitespace_nowrap().child(fs::fmt_date(r.mtime)))
                    .context_menu(move |menu, _, cx| build_menu(menu, &menu_owner, &row_path, cx))
                    .into_any_element(),
            );
        }
        out
    }

    fn render_status(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let n = self.selected.len();
        let left = if n > 0 {
            let bytes = self.selected_bytes();
            let mut s = tr_count("gpui.explorer.selected", n as u64, &[]);
            if bytes > 0 {
                s.push_str(" · ");
                s.push_str(&fs::fmt_size(bytes));
            }
            s
        } else {
            tr_count("gpui.explorer.items", self.listing.entries.len() as u64, &[])
        };
        let right = if self.listing.path.is_empty() { tr("app.title.thisComputer") } else { self.listing.path.clone() };
        h_flex()
            .flex_none()
            .px_4()
            .pt(px(3.))
            .pb(px(10.))
            .gap_4()
            .text_size(px(12.))
            .text_color(theme.muted_foreground)
            .child(left)
            .child(div().flex_1())
            .child(div().min_w_0().overflow_hidden().text_ellipsis().whitespace_nowrap().child(right))
    }
}

/// 右键菜单（对应 Tauri 版 FileExplorer 的 ctxmenu）。`row_path` 是被右键的行；
/// 若它不在选择里，按单选它处理（行的右键按下事件也会同步更新选择）。
fn build_menu(menu: PopupMenu, owner: &WeakEntity<FileExplorer>, row_path: &str, cx: &mut Context<PopupMenu>) -> PopupMenu {
    let Some(ent) = owner.upgrade() else { return menu };
    let (paths, row) = {
        let this = ent.read(cx);
        let paths = if this.selected.contains(row_path) { this.selected_paths() } else { vec![row_path.to_string()] };
        let row = if paths.len() == 1 { this.rows.iter().find(|r| r.path == paths[0]).cloned() } else { None };
        (paths, row)
    };
    let n = paths.len();
    let compress_label = if n > 1 {
        tr_with("gpui.explorer.menu.compressSelected", &[("count", n.to_string())])
    } else {
        tr("gpui.explorer.menu.compress")
    };
    let mut menu = menu.item(PopupMenuItem::new(compress_label).on_click({
        let ent = ent.clone();
        let paths = paths.clone();
        move |_, _, cx| ent.update(cx, |this, cx| this.compress(paths.clone(), cx))
    }));
    if let Some(row) = row {
        let path = PathBuf::from(&row.path);
        if !row.is_dir && fs::is_archive(&row.name) {
            let (ent, path) = (ent.clone(), path.clone());
            menu = menu.item(
                PopupMenuItem::new(tr("gpui.explorer.menu.openInOrigami"))
                    .on_click(move |_, _, cx| ent.update(cx, |_, cx| cx.emit(AppAction::OpenArchive(path.clone())))),
            );
        }
        if !row.is_dir {
            let (ent, path) = (ent.clone(), path.clone());
            menu = menu.item(
                PopupMenuItem::new(tr("gpui.explorer.menu.openDefault"))
                    .on_click(move |_, _, cx| ent.update(cx, |_, cx| cx.emit(AppAction::OpenFile(path.clone())))),
            );
        } else {
            let (ent, p) = (ent.clone(), row.path.clone());
            menu = menu.item(
                PopupMenuItem::new(tr("gpui.explorer.menu.openFolder"))
                    .on_click(move |_, _, cx| ent.update(cx, |this, cx| this.navigate(Some(p.clone()), cx))),
            );
        }
    }
    let copy_label = if n > 1 {
        tr_with("gpui.explorer.menu.copyPathCount", &[("count", n.to_string())])
    } else {
        tr("gpui.explorer.menu.copyPath")
    };
    menu.separator().item(PopupMenuItem::new(copy_label).on_click(move |_, _, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(paths.join("\n")));
    }))
}

impl Render for FileExplorer {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let count = self.rows.len() + usize::from(self.listing.parent.is_some());
        let empty_text = (self.rows.is_empty()).then(|| {
            if self.loading {
                tr("gpui.explorer.loading")
            } else {
                tr("gpui.explorer.empty")
            }
        });
        let muted = theme.muted_foreground;
        let pal = palette(cx);
        let card_border = theme.border;
        v_flex()
            .id("file-explorer")
            .key_context("FileExplorer")
            .track_focus(&self.focus)
            .size_full()
            .min_h_0()
            .on_key_down(cx.listener(Self::on_key))
            .child(self.render_toolbar(cx))
            .child(self.render_path_bar(cx))
            .child(
                v_flex()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .mx(px(14.))
                    .mb(px(10.))
                    .rounded(px(14.))
                    .border_1()
                    .border_color(card_border)
                    .bg(pal.bg_elev.opacity(0.96))
                    .shadow(surface_shadow(&pal))
                    .overflow_hidden()
                    .child(self.render_header(cx))
                    .child(
                        uniform_list("fs-rows", count, cx.processor(|this, range: Range<usize>, _window, cx| this.render_rows(range, cx)))
                            .track_scroll(&self.scroll)
                            .flex_1(),
                    )
                    .children(empty_text.map(|t| {
                        div().absolute().top(px(34. + ROW_H * 1.5)).left_0().right_0().flex().justify_center().text_sm().text_color(muted).child(t)
                    })),
            )
            .child(self.render_status(cx))
    }
}
