//! 平台能力：密码库、系统认证、文件关联、右键菜单、窗口材质。负责人：platform 模块。
//!
//! 对外只暴露统一门面，不支持的平台返回安全默认值：
//! - [`auth`]：`available` / `authenticate`（展示明文密码前的系统认证）；
//! - [`shell_menu`]：`supported` / `installed` / `install` / `uninstall`；
//! - [`file_icon`]：列表里的系统文件图标（仅 macOS）；
//! - [`assoc`]：`supported` / `list` / `set`；
//! - [`material`]：`apply` / `root_background_alpha`；
//! - [`passwords`]：密码库（系统凭据库 + 本地索引）；
//! - [`window_drag`]：按住内容拖动窗口。
pub mod assoc;
pub mod auth;
pub mod file_icon;
pub mod material;
pub mod passwords;
pub mod shell_menu;
pub mod window_drag;

// ---- 各平台的实现，由上面的门面调用 ----

/// 系统认证（Touch ID / Windows Hello）。三个平台都编译（其它平台是放行的桩）。
mod sysauth;

#[cfg(target_os = "windows")]
#[allow(dead_code)]
mod winassoc;

#[cfg(target_os = "windows")]
mod winmenu;

#[cfg(target_os = "windows")]
#[allow(dead_code)]
mod winmat;

#[cfg(target_os = "macos")]
mod macassoc;

#[cfg(target_os = "macos")]
mod sysicon;

#[cfg(target_os = "macos")]
#[allow(dead_code)]
mod services;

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

/// 隐藏 macOS 的系统标题栏和红绿灯，窗口仍可缩放、有圆角（自带标题带或整窗卡片的小窗用）。
/// 其他平台由窗口选项决定，这里不做事。
pub fn hide_native_titlebar(window: &gpui_kit::Window) {
    #[cfg(target_os = "macos")]
    window.set_native_titlebar_visibility(false);
    #[cfg(not(target_os = "macos"))]
    let _ = window;
}
