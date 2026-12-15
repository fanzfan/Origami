//! 新建压缩包对话框（Tauri 版 `CreateDialog`：格式、等级、线程、方法、密码、分卷、目标路径）。
//! 负责人：dialogs 模块。表单应做成可嵌入的组件，`ask` 窗口复用同一个表单。

use gpui_kit::*;
use std::path::PathBuf;

#[derive(Clone, Debug)]
pub struct CreateChoice {
    pub dest: PathBuf,
    /// "zip" / "7z" / "tar" / "tar.gz" / "tar.bz2" / "tar.xz" / "tar.zst"
    pub format: String,
    pub level: u32,
    /// 0 = 自动
    pub threads: u32,
    /// 压缩方法，空 = 默认（同 Tauri 版 `method`）
    pub method: String,
    pub password: Option<String>,
    /// 分卷大小（字节），0 = 不分卷
    pub volume_size: u64,
}

pub fn open(
    sources: Vec<PathBuf>,
    default_level: u8,
    on_confirm: impl Fn(CreateChoice, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let _ = (sources, default_level, on_confirm, window, cx);
}
