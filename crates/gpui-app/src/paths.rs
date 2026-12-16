//! 应用数据目录，与 Tauri 版 `app_data_dir` / `app_cache_dir` 位置一致（标识符
//! `dev.vela.origami`），这样密码索引等数据两个版本共用。
//!
//! - Windows：`%APPDATA%\dev.vela.origami`、`%LOCALAPPDATA%\dev.vela.origami`
//! - macOS：`~/Library/Application Support/dev.vela.origami`、`~/Library/Caches/dev.vela.origami`
//! - Linux：`$XDG_DATA_HOME|~/.local/share/dev.vela.origami`、`$XDG_CACHE_HOME|~/.cache/dev.vela.origami`

use std::path::PathBuf;

const IDENT: &str = "dev.vela.origami";

fn home() -> PathBuf {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
}

/// 持久数据（设置、密码索引）。
pub fn data_dir() -> PathBuf {
    #[cfg(windows)]
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| home().join("AppData/Roaming"));
    #[cfg(target_os = "macos")]
    let base = home().join("Library/Application Support");
    #[cfg(not(any(windows, target_os = "macos")))]
    let base = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| home().join(".local/share"));
    base.join(IDENT)
}

/// 设置文件所在目录（与 data_dir 相同）。
pub fn config_dir() -> PathBuf {
    data_dir()
}

/// 可随时清掉的缓存（双击打开条目的临时解压、预览等）。
pub fn cache_dir() -> PathBuf {
    #[cfg(windows)]
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|| home().join("AppData/Local"));
    #[cfg(target_os = "macos")]
    let base = home().join("Library/Caches");
    #[cfg(not(any(windows, target_os = "macos")))]
    let base = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).unwrap_or_else(|| home().join(".cache"));
    base.join(IDENT)
}

pub fn home_dir() -> PathBuf {
    home()
}
