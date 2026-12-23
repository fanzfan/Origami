//! 界面用的单色线性图标，与 Tauri 版 `src/icons.tsx` 的 `UiIcon` 逐个对应（同名、同路径、
//! 1.8 描边）。全应用统一用这一套，不与组件库自带的 lucide 图标混用，粗细才一致。
//!
//! 直接内嵌 SVG 数据（`Icon::data`），不经过 AssetSource。颜色继承文字色。

use gpui_kit::component::Icon;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiIcon {
    Home,
    Integration,
    Link,
    Key,
    Settings,
    Close,
    Archive,
    FolderOpen,
    FileArchive,
    FolderArchive,
    Extract,
    Verify,
    Add,
    Delete,
    Up,
    Lock,
    Layers,
    Comment,
    Folder,
    File,
}

macro_rules! svg {
    ($body:literal) => {
        concat!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">"#,
            $body,
            "</svg>"
        )
        .as_bytes()
    };
}

impl UiIcon {
    fn data(self) -> &'static [u8] {
        match self {
            UiIcon::Home => svg!(r#"<path d="m3 11 9-7.5 9 7.5"/><path d="M5.5 9.5V21h13V9.5M9.5 21v-6h5v6"/>"#),
            UiIcon::Integration => svg!(r#"<path d="M9.2 3.5H4.5v5a2.5 2.5 0 1 1 0 5v5h5a2.5 2.5 0 1 0 5 0h5v-5a2.5 2.5 0 1 0 0-5v-5h-5a2.5 2.5 0 1 1-5 0Z"/>"#),
            UiIcon::Link => svg!(r#"<path d="m9.5 14.5 5-5"/><path d="m7.2 17.8-1.1 1.1a3.5 3.5 0 0 1-5-5l3.3-3.3a3.5 3.5 0 0 1 5 0"/><path d="m16.8 6.2 1.1-1.1a3.5 3.5 0 0 1 5 5l-3.3 3.3a3.5 3.5 0 0 1-5 0"/>"#),
            UiIcon::Key => svg!(r#"<circle cx="8" cy="9" r="4.5"/><path d="m11.2 12.2 8.3 8.3m-3-3 2.2-2.2m-5.2-.8 2.2-2.2"/>"#),
            UiIcon::Settings => svg!(r#"<circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.7 1.7 0 0 0 .3 1.9l.1.1-2.8 2.8-.1-.1a1.7 1.7 0 0 0-1.9-.3 1.7 1.7 0 0 0-1 1.6v.2h-4V21a1.7 1.7 0 0 0-1-1.6 1.7 1.7 0 0 0-1.9.3l-.1.1L4.2 17l.1-.1a1.7 1.7 0 0 0 .3-1.9A1.7 1.7 0 0 0 3 14H2.8v-4H3a1.7 1.7 0 0 0 1.6-1 1.7 1.7 0 0 0-.3-1.9L4.2 7 7 4.2l.1.1a1.7 1.7 0 0 0 1.9.3A1.7 1.7 0 0 0 10 3V2.8h4V3a1.7 1.7 0 0 0 1 1.6 1.7 1.7 0 0 0 1.9-.3l.1-.1L19.8 7l-.1.1a1.7 1.7 0 0 0-.3 1.9 1.7 1.7 0 0 0 1.6 1h.2v4H21a1.7 1.7 0 0 0-1.6 1Z"/>"#),
            UiIcon::Close => svg!(r#"<path d="m6 6 12 12M18 6 6 18"/>"#),
            UiIcon::Archive => svg!(r#"<path d="M4 7.5h16V21H4zM3 3h18v4.5H3z"/><path d="M10 11h4"/>"#),
            UiIcon::FolderOpen => svg!(r#"<path d="M3 19.5V5h7l2 2h9v3"/><path d="M3 19.5h16l2.5-9.5h-16Z"/>"#),
            UiIcon::FileArchive => svg!(r#"<path d="M6 2.5h8l4 4V21H6zM14 2.5v4h4"/><path d="M12 9v8m-2-6h2m0 3h2"/>"#),
            UiIcon::FolderArchive => svg!(r#"<path d="M3 19.5V5h7l2 2h9v12.5Z"/><path d="M15 10v7m-2-5h2m0 3h2"/>"#),
            UiIcon::Extract => svg!(r#"<path d="M4 12V5h16v7M4 16v5h16v-5"/><path d="M12 3v13m-4-4 4 4 4-4"/>"#),
            UiIcon::Verify => svg!(r#"<circle cx="12" cy="12" r="9"/><path d="m8 12.2 2.6 2.6 5.7-6"/>"#),
            UiIcon::Add => svg!(r#"<path d="M4 19.5V5h7l2 2h7v12.5Z"/><path d="M12 10v6m-3-3h6"/>"#),
            UiIcon::Delete => svg!(r#"<path d="M4 7h16M9 3.5h6L16 7H8zM6.5 7l1 14h9l1-14M10 11v6m4-6v6"/>"#),
            UiIcon::Up => svg!(r#"<path d="m5 11 7-7 7 7"/><path d="M12 4v16"/>"#),
            UiIcon::Lock => svg!(r#"<rect x="5" y="10" width="14" height="11" rx="2"/><path d="M8 10V7a4 4 0 0 1 8 0v3"/>"#),
            UiIcon::Layers => svg!(r#"<path d="m12 3 8.5 4.5L12 12 3.5 7.5 12 3Z"/><path d="m4 12 8 4.2 8-4.2m-16 4.8 8 4.2 8-4.2"/>"#),
            UiIcon::Comment => svg!(r#"<path d="M4 4h16v13H9l-5 4z"/>"#),
            UiIcon::Folder => svg!(r#"<path d="M3 19.5V5h7l2 2h9v12.5Z"/>"#),
            UiIcon::File => svg!(r#"<path d="M6 2.5h8l4 4V21H6zM14 2.5v4h4"/><path d="M9 11h6m-6 4h6"/>"#),
        }
    }

    /// 生成可放进按钮、行内的 `Icon`；尺寸与颜色由调用方用 `Sizable` / `text_color` 调整。
    pub fn icon(self) -> Icon {
        Icon::default().data(self.data())
    }
}

impl From<UiIcon> for Icon {
    fn from(icon: UiIcon) -> Self {
        icon.icon()
    }
}
