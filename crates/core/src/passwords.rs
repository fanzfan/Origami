//! 回退密码的惰性提供者。
//!
//! 调用方提供一个闭包（Tauri 版从系统凭据库读取），引擎只在显式密码失败、
//! 确实需要回退时才调用它，打开普通归档不会触发钥匙串等系统提示。

use std::sync::{Arc, OnceLock};

/// 惰性回退密码集合：首次 [`LazyPasswords::get`] 时才执行 provider，并缓存结果。
#[derive(Clone)]
pub struct LazyPasswords(Arc<LazyInner>);

struct LazyInner {
    provider: Box<dyn Fn() -> Vec<String> + Send + Sync>,
    cache: OnceLock<Vec<String>>,
}

impl LazyPasswords {
    pub fn new(f: impl Fn() -> Vec<String> + Send + Sync + 'static) -> Self {
        Self(Arc::new(LazyInner { provider: Box::new(f), cache: OnceLock::new() }))
    }
    /// 空集合（无回退密码）。
    pub fn none() -> Self {
        Self::new(Vec::new)
    }
    /// 读取并缓存——首次调用才真正执行 provider（可能读凭据库）。
    pub fn get(&self) -> &[String] {
        self.0.cache.get_or_init(|| (self.0.provider)())
    }
}
