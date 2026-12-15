//! 平台能力：密码库、系统认证、文件关联、右键菜单、窗口材质。负责人：platform 模块。
//!
//! 与 Tauri 无关的模块直接用 `#[path]` 引用 `src-tauri/src/` 下的同一份源码，不复制；
//! 依赖 `tauri::AppHandle` 的（passwords）在这里改写为用 `crate::paths`。
//!
//! 对外只暴露统一门面，不支持的平台返回安全默认值：
//! - [`auth`]：`available` / `authenticate`（展示明文密码前的系统认证）；
//! - [`shell_menu`]：`supported` / `installed` / `install` / `uninstall`；
//! - [`assoc`]：`supported` / `list` / `set`；
//! - [`material`]：`apply` / `root_background_alpha`；
//! - [`passwords`]：密码库（索引与 Tauri 版共用）。
//!
//! `#[path]` 以本文件所在目录（`crates/gpui-app/src/platform/`）为基准。
pub mod assoc;
pub mod auth;
pub mod material;
pub mod passwords;
pub mod shell_menu;

// ---- 直接复用 Tauri 版的平台源码 ----

/// 系统认证（Touch ID / Windows Hello）。三个平台都编译（其它平台是放行的桩）。
#[path = "../../../../src-tauri/src/sysauth.rs"]
mod sysauth;

#[cfg(target_os = "windows")]
#[path = "../../../../src-tauri/src/winassoc.rs"]
#[allow(dead_code)]
mod winassoc;

#[cfg(target_os = "windows")]
#[path = "../../../../src-tauri/src/winmenu.rs"]
mod winmenu;

#[cfg(target_os = "windows")]
#[path = "../../../../src-tauri/src/winmat.rs"]
#[allow(dead_code)]
mod winmat;

#[cfg(target_os = "macos")]
#[path = "../../../../src-tauri/src/macassoc.rs"]
mod macassoc;

#[cfg(target_os = "macos")]
#[path = "../../../../src-tauri/src/services.rs"]
#[allow(dead_code)]
mod services;

/// 当前操作系统："windows" / "macos" / "linux" …（同 Tauri 版 `app_platform`）。
pub fn os() -> &'static str {
    std::env::consts::OS
}

/// 在后台线程跑一段阻塞工作（凭据库、注册表、文件 IO），完成后回到该视图所在窗口收尾。
/// 视图已关闭时结果被丢弃。
pub fn run_bg<V: 'static, R: Send + 'static>(
    window: &gpui_kit::Window,
    cx: &mut gpui_kit::Context<V>,
    work: impl FnOnce() -> R + Send + 'static,
    done: impl FnOnce(&mut V, R, &mut gpui_kit::Window, &mut gpui_kit::Context<V>) + 'static,
) {
    let task = cx.background_executor().spawn(async move { work() });
    cx.spawn_in(window, async move |this, cx| {
        let r = task.await;
        let _ = this.update_in(cx, |this, window, cx| done(this, r, window, cx));
    })
    .detach();
}

/// 从 GPUI 窗口取原生句柄（Windows 为 HWND）。其它平台返回 None。
///
/// GPUI 的 `Window` 实现了 `raw_window_handle::HasWindowHandle`。
pub fn window_hwnd(window: &gpui_kit::Window) -> Option<isize> {
    #[cfg(target_os = "windows")]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        // `Window` 自己也有同名的 `window_handle()`（返回 GPUI 句柄），这里显式走 trait。
        match HasWindowHandle::window_handle(window).ok()?.as_raw() {
            RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
            _ => None,
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = window;
        None
    }
}
