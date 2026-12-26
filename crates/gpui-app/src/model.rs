//! 各模块共用的数据类型与视图事件。
//!
//! 视图（欢迎页、文件浏览、归档浏览）都是 `Entity`，通过 `EventEmitter<AppAction>`
//! 把用户意图交给主窗口（`main_window`）统一处理：打开、解压、压缩、增删、预览等
//! 都在主窗口里调引擎、管任务进度和密码重试。视图自己只管展示和选择。

use crate::dialogs::password_prompt::PromptAnswer;
use origami_core::ArchiveInfo;
use std::path::PathBuf;

/// 已打开的归档。
#[derive(Clone, Debug)]
pub struct LoadedArchive {
    pub path: PathBuf,
    pub info: ArchiveInfo,
    /// 打开时用过、确认有效的密码。
    pub password: Option<String>,
    /// 密码是刚输入的、用户勾选了保存，但还没有验证过；第一次用它成功后再存。
    pub save_password: bool,
    /// 文件名编码："auto" / "gbk" / "big5" / "shift_jis" …（同 Tauri 版取值）。
    pub encoding: String,
}

impl LoadedArchive {
    /// 当前密码，连同是否还要保存。
    pub fn prompt_answer(&self) -> Option<PromptAnswer> {
        self.password.clone().map(|password| PromptAnswer { password, save: self.save_password })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastKind {
    Ok,
    Error,
    Info,
}

/// 视图发给主窗口的动作。
#[derive(Clone, Debug)]
pub enum AppAction {
    // ---- 欢迎页 / 通用 ----
    /// 弹文件选择框选一个归档打开。
    PickArchive,
    /// 打开这个归档。
    OpenArchive(PathBuf),
    /// 弹文件选择框选文件压缩。
    PickCompressFiles,
    /// 弹文件夹选择框压缩。
    PickCompressFolder,
    /// 进入文件系统视图；None = 主目录，Some("") = 此电脑（驱动器列表）。
    BrowseFs(Option<String>),
    /// 用系统默认程序打开真实文件。
    OpenFile(PathBuf),
    /// 为这些真实路径打开“新建压缩包”对话框。
    Compress(Vec<PathBuf>),

    // ---- 归档浏览 ----
    /// 打开解压对话框；空 = 全部。
    Extract(Vec<String>),
    /// 测试完整性。
    Test,
    /// 预览条目（文本 / 图片）。
    Preview(String),
    /// 解压到临时目录后用默认程序打开。
    OpenEntryExternal(String),
    /// 选文件添加到包内 `dir` 目录（"" = 根）。
    AddFiles { dir: String },
    /// 从包里删除这些条目（目录条目以 `/` 结尾时连同其下内容）。
    Remove(Vec<String>),
    /// 换文件名编码后重新打开。
    EncodingChanged(String),
    /// 从归档路径栏跳到真实目录（离开归档，进入文件系统视图）。"" = 此电脑。
    NavigateFs(String),
    /// 归档内当前目录变化（拖入添加文件时作为目标目录）。
    CwdChanged(String),

    /// 拖出条目需要密码：主窗口询问后记住，提示用户再拖一次。
    DragNeedsPassword,
    /// 拖出的条目已成功解压，说明当前密码有效。
    DragExtracted,

    /// 让主窗口弹一条提示。
    Toast(ToastKind, String),
}
