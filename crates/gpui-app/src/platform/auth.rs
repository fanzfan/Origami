//! 系统认证门面（Tauri 版 `system_auth_available` / `system_auth`）。
//!
//! 展示已保存的明文密码前调用：认证不可用时放行；失败或取消时不展示；认证机制
//! 本身出错时由调用方放行（不把用户锁在自己的密码外面），见 `dialogs::password_manager`。

use super::sysauth;
use gpui_kit::*;

/// 认证结果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthOutcome {
    /// 系统没有可用的本地认证（未配置 Windows Hello / Touch ID，或平台不支持），直接放行。
    Unavailable,
    /// 通过。
    Passed,
    /// 未通过或用户取消。
    Denied,
    /// 认证机制异常（调用方应放行，避免锁死）。
    Error,
}

impl AuthOutcome {
    /// 是否可以展示明文。
    pub fn allows(self) -> bool {
        !matches!(self, AuthOutcome::Denied)
    }
}

/// 当前平台是否有可用的系统认证。可能阻塞（WinRT 查询），宜在后台线程调用。
pub fn available() -> bool {
    sysauth::available()
}

/// 触发一次系统认证并阻塞到结束。`hwnd` 仅 Windows 用（把 Hello 对话框挂到该窗口上以保证前置）。
pub fn authenticate(reason: &str, hwnd: Option<isize>) -> anyhow::Result<bool> {
    sysauth::authenticate(reason, hwnd)
}

/// 在后台线程完成“检测可用性 + 认证”，结果交回前台。
pub fn authenticate_async(reason: String, window: &Window, cx: &App) -> Task<AuthOutcome> {
    let hwnd = super::window_hwnd(window);
    cx.background_executor().spawn(async move {
        if !available() {
            return AuthOutcome::Unavailable;
        }
        match authenticate(&reason, hwnd) {
            Ok(true) => AuthOutcome::Passed,
            Ok(false) => AuthOutcome::Denied,
            Err(_) => AuthOutcome::Error,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::AuthOutcome;

    #[test]
    fn only_denied_blocks() {
        assert!(AuthOutcome::Unavailable.allows());
        assert!(AuthOutcome::Passed.allows());
        assert!(AuthOutcome::Error.allows());
        assert!(!AuthOutcome::Denied.allows());
    }
}
