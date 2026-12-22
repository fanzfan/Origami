//! 归档浏览用的单色线性图标，路径取自 Tauri 版 `src/icons.tsx` 的 `UiIcon`。
//!
//! gpui-component 默认图标集里没有锁、分卷、解压等图标，而补图标要改应用的 AssetSource
//! （归主窗口模块管），所以这里直接内嵌 SVG 数据（`Icon::data`）。颜色继承文字色。

use gpui_kit::component::Icon;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiIcon {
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
