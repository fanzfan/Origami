//! 列表里的系统文件图标（对应 Tauri 版 `icons.tsx` 的 `FileIcon` + `system_icon` 命令）。
//!
//! 仅 macOS：按扩展名取访达用的图标并缓存；没取到之前（以及其他平台）返回 None，
//! 由调用方显示单色线性图标。

use gpui_kit::*;
use std::sync::Arc;

/// 图标按类型缓存的键：文件夹共用一个，文件按小写扩展名；没有扩展名的共用 ""。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum IconKey {
    Dir,
    Ext(String),
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn icon_key(name: &str, is_dir: bool) -> IconKey {
    if is_dir {
        return IconKey::Dir;
    }
    // 太长的“扩展名”多半只是名字里的点，统一按未知类型处理，免得缓存无限增长。
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && ext.len() <= 12 => IconKey::Ext(ext.to_lowercase()),
        _ => IconKey::Ext(String::new()),
    }
}

#[cfg(target_os = "macos")]
pub fn system_icon(name: &str, is_dir: bool, cx: &App) -> Option<Arc<Image>> {
    use std::cell::RefCell;
    use std::collections::HashMap;
    thread_local! {
        /// 值为 None：正在取，或系统没给（不再重试）。只在界面线程访问。
        static CACHE: RefCell<HashMap<IconKey, Option<Arc<Image>>>> = RefCell::default();
    }

    let key = icon_key(name, is_dir);
    if let Some(hit) = CACHE.with_borrow(|c| c.get(&key).cloned()) {
        return hit;
    }
    CACHE.with_borrow_mut(|c| c.insert(key.clone(), None));
    // AppKit 要求在主线程取图标；放到前台任务里，不占用这一帧的渲染。
    cx.spawn(async move |cx: &mut AsyncApp| {
        let png = match &key {
            IconKey::Dir => super::sysicon::icon_png("", true),
            IconKey::Ext(ext) => super::sysicon::icon_png(ext, false),
        };
        if let Some(png) = png {
            CACHE.with_borrow_mut(|c| c.insert(key, Some(Arc::new(Image::from_bytes(ImageFormat::Png, png)))));
            cx.update(|cx| cx.refresh_windows());
        }
    })
    .detach();
    None
}

#[cfg(not(target_os = "macos"))]
pub fn system_icon(_name: &str, _is_dir: bool, _cx: &App) -> Option<Arc<Image>> {
    None
}

#[cfg(test)]
mod tests {
    use super::{icon_key, IconKey};

    #[test]
    fn keys_are_per_type() {
        assert_eq!(icon_key("a.tar.GZ", false), IconKey::Ext("gz".into()));
        assert_eq!(icon_key("src.d", true), IconKey::Dir);
        for no_ext in ["Makefile", ".gitignore", "v1.this is not an extension"] {
            assert_eq!(icon_key(no_ext, false), IconKey::Ext(String::new()), "{no_ext}");
        }
    }
}
