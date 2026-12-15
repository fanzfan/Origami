//! 平台能力：密码库、系统认证、文件关联、右键菜单、窗口材质。负责人：platform 模块。
//!
//! 与 Tauri 无关的模块直接用 `#[path]` 引用 `src-tauri/src/` 下的同一份源码，不复制；
//! 依赖 `tauri::AppHandle` 的（passwords）在这里改写为用 `crate::paths`。
pub mod material;
pub mod passwords;
