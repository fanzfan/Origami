//! macOS 的打开请求（对应 Tauri 版 `RunEvent::Opened`）。
//!
//! 访达双击关联文件、拖到 Dock 图标、`open -a`，以及快速操作 / FinderSync 扩展发出的
//! `origami://` 深链，都不走命令行，而是由系统以 URL 形式交给已在运行（或刚启动）的应用。
//! GPUI 的回调里拿不到 `App`，所以先放进队列，由 `main.rs` 里收单实例转发的同一个轮询取走，
//! 并换算成等价的命令行参数，后面的分派只有一套。
//!
//! 冷启动时回调可能早于 `run` 的启动闭包，队列在此之前就已建好，不会漏。
//!
//! 只有 macOS 会注册回调；换算逻辑在所有平台上编译，便于测试。

use std::sync::{Arc, Mutex};

/// 系统交来、还没处理的 URL。克隆共享同一个队列。
#[derive(Clone, Default)]
pub struct OpenUrls(Arc<Mutex<Vec<String>>>);

impl OpenUrls {
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub fn push(&self, urls: Vec<String>) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).extend(urls);
    }

    /// 取走全部，换算成若干组命令行参数。
    pub fn take(&self) -> Vec<Vec<String>> {
        let urls = std::mem::take(&mut *self.0.lock().unwrap_or_else(|e| e.into_inner()));
        to_args(&urls)
    }
}

/// 每条深链单独一组（各有各的格式 / 方式）；`file://` 合成一组，按“一次打开多个文件”处理。
/// 其他 URL 忽略。
fn to_args(urls: &[String]) -> Vec<Vec<String>> {
    let mut out = Vec::new();
    let mut files = Vec::new();
    for u in urls {
        if u.starts_with("origami://") {
            out.push(vec![u.clone()]);
        } else if let Some(p) = file_url_path(u) {
            files.push(p);
        }
    }
    if !files.is_empty() {
        out.push(files);
    }
    out
}

/// `file:///a%20b/` → `/a b`。去掉主机名（空或 localhost）和目录结尾的 `/`。
fn file_url_path(url: &str) -> Option<String> {
    let rest = url.strip_prefix("file://")?;
    let path = percent_decode(&rest[rest.find('/')?..])?;
    let trimmed = path.trim_end_matches('/');
    Some(if trimmed.is_empty() { "/".into() } else { trimmed.into() })
}

/// 百分号解码；转义不完整或结果不是 UTF-8 时返回 None。
fn percent_decode(s: &str) -> Option<String> {
    let mut out = Vec::with_capacity(s.len());
    let mut it = s.bytes();
    while let Some(b) = it.next() {
        if b != b'%' {
            out.push(b);
            continue;
        }
        let hi = (it.next()? as char).to_digit(16)?;
        let lo = (it.next()? as char).to_digit(16)?;
        out.push((hi * 16 + lo) as u8);
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_urls_become_paths() {
        let p = |u: &str| file_url_path(u);
        assert_eq!(p("file:///Users/me/a%20b.zip").as_deref(), Some("/Users/me/a b.zip"));
        assert_eq!(p("file:///%E6%95%B0%E6%8D%AE/100%25.7z").as_deref(), Some("/数据/100%.7z"));
        // 文件夹带结尾斜杠；加号不是空格。
        assert_eq!(p("file://localhost/tmp/a+b/").as_deref(), Some("/tmp/a+b"));
        assert_eq!(p("file:///").as_deref(), Some("/"));
        assert_eq!(p("file:///bad%2"), None);
        assert_eq!(p("https://example.com/a.zip"), None);
    }

    #[test]
    fn deep_links_stay_separate_and_files_merge() {
        let q = OpenUrls::default();
        q.push(vec!["file:///a.zip".into(), "origami://extract?mode=here&p=eA".into()]);
        q.push(vec!["origami://create?format=zip&p=eQ".into(), "file:///b".into(), "mailto:x".into()]);
        assert_eq!(
            q.take(),
            vec![
                vec!["origami://extract?mode=here&p=eA".to_string()],
                vec!["origami://create?format=zip&p=eQ".to_string()],
                vec!["/a.zip".to_string(), "/b".to_string()],
            ]
        );
        assert!(q.take().is_empty());
    }
}
