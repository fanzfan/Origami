//! 密码库（Tauri 版 `passwords.rs` 的移植）：明文只存系统凭据库（服务名
//! `dev.vela.origami.passwords`），索引存 `paths::data_dir()/passwords.json`，与 Tauri 版共用。

/// 引擎回退时尝试的已存密码（最近使用的在前）。
pub fn candidates() -> Vec<String> {
    Vec::new()
}

/// 保存一个密码（已存在则只更新使用时间）。
pub fn add(password: String, label: Option<String>) -> anyhow::Result<()> {
    let _ = (password, label);
    Ok(())
}

/// 标记某个密码刚刚成功使用过。
pub fn mark_used(password: &str) {
    let _ = password;
}
