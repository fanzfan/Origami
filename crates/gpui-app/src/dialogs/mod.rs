//! 对话框（对应 Tauri 版 `components/dialogs.tsx`）。每个对话框一个模块，入口都是
//! `open(window, cx, …)`，结果通过回调交回调用方。
pub mod confirm;
pub mod conflict;
pub mod create;
pub mod extract;
pub mod file_assoc;
pub mod modal;
pub mod password_manager;
pub mod password_prompt;
pub mod settings_dialog;
pub mod shell_integration;
