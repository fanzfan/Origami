//! 右键菜单集成门面（Tauri 版 `install_shell_menu` / `uninstall_shell_menu` /
//! `shell_menu_installed`）。
//!
//! - Windows：经典右键菜单，写 HKCU 注册表（`winmenu.rs`，命令行指向当前 exe）；
//! - macOS：Finder 快速操作（`services.rs`，经 `origami://` 深链唤起应用）；
//! - 其它平台：不支持。

/// 当前平台是否支持在应用内安装右键菜单。
pub fn supported() -> bool {
    cfg!(any(target_os = "windows", target_os = "macos"))
}

/// 是否已安装。只读检测，不改动系统。
pub fn installed() -> bool {
    #[cfg(target_os = "windows")]
    {
        super::winmenu::installed()
    }
    #[cfg(target_os = "macos")]
    {
        super::services::installed()
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        false
    }
}

pub fn install() -> anyhow::Result<()> {
    #[cfg(target_os = "windows")]
    {
        super::winmenu::install()
    }
    #[cfg(target_os = "macos")]
    {
        super::services::install()
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        anyhow::bail!("{}", crate::i18n::tr("gpui.shell.unsupported"))
    }
}

pub fn uninstall() -> anyhow::Result<()> {
    #[cfg(target_os = "windows")]
    {
        super::winmenu::uninstall()
    }
    #[cfg(target_os = "macos")]
    {
        super::services::uninstall()
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        anyhow::bail!("{}", crate::i18n::tr("gpui.shell.unsupported"))
    }
}
