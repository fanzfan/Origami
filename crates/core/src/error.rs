//! 引擎对外的错误类型。
//!
//! 内部实现仍以 `anyhow::Result` 传递（大量第三方库错误要逐层加上下文），
//! 需要调用方分流的情况用 [`Error`] 的变体抛出；公开函数在返回前经
//! [`Error::classify`] 收拢成枚举，调用方按变体匹配，不必再比较字符串。
//!
//! 每个变体的 `Display` 与拆分前的字符串标记完全一致（`PASSWORD_REQUIRED`、
//! `CANCELLED`、`MISSING_VOLUMES: …` 等），前端仍按这些标记判断，行为不变。

/// 归档引擎的错误。
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// 归档加密，所给密码（以及回退密码）都打不开。
    #[error("PASSWORD_REQUIRED")]
    PasswordRequired,
    /// 任务被 [`crate::CancelToken`] 取消。
    #[error("CANCELLED")]
    Cancelled,
    /// 分卷不全；附带缺失的卷文件名。
    #[error("MISSING_VOLUMES: {}", .0.join(", "))]
    MissingVolumes(Vec<String>),
    /// ZIP 跨盘分卷（`.z01` …），不支持。
    #[error("SPANNED_ZIP_UNSUPPORTED")]
    SpannedZipUnsupported,
    /// 分卷归档不支持增删条目。
    #[error("SPLIT_ARCHIVE_READONLY")]
    SplitArchiveReadonly,
    /// 解压已完成，但这些符号链接指向目标文件夹之外，没有创建。
    #[error("UNSAFE_LINKS: {}", .0.join(", "))]
    UnsafeLinks(Vec<String>),
    /// 其他错误，保留完整的上下文链（`{:#}` 输出整条链）。
    #[error(transparent)]
    Other(anyhow::Error),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

impl Error {
    /// 把内部的 `anyhow::Error` 收拢成 [`Error`]。
    ///
    /// - 错误链上任何一处是「需要密码」或「已取消」，就归为对应变体。除了按类型
    ///   识别，也按消息文本识别：第三方库（zip、sevenz 等）会把我们塞进 `io::Error`
    ///   的取消信号转成自己的错误甚至字符串，类型信息在那里丢失，但文本还在。
    ///   「需要密码」优先。
    /// - 其余带类型的变体只在它本身就是最外层错误时才取出；外面若被加了上下文，
    ///   就整体保留为 [`Error::Other`]，这样输出给前端的文本与拆分前逐字一致。
    pub fn classify(e: anyhow::Error) -> Self {
        if chain_has(&e, |x| matches!(x, Error::PasswordRequired), "PASSWORD_REQUIRED") {
            return Error::PasswordRequired;
        }
        if chain_has(&e, |x| matches!(x, Error::Cancelled), "CANCELLED") {
            return Error::Cancelled;
        }
        if e.chain().count() == 1 {
            return match e.downcast::<Error>() {
                Ok(typed) => typed,
                Err(e) => Error::Other(e),
            };
        }
        Error::Other(e)
    }

    /// 是否为「已取消」。
    pub fn is_cancelled(&self) -> bool {
        matches!(self, Error::Cancelled)
    }

    /// 是否为「需要密码」。
    pub fn is_password_required(&self) -> bool {
        matches!(self, Error::PasswordRequired)
    }

    /// 包成 `io::Error`，用于在 `Read`/`Write` 实现里传递取消等信号。
    pub(crate) fn into_io(self) -> std::io::Error {
        std::io::Error::other(self)
    }
}

impl From<anyhow::Error> for Error {
    fn from(e: anyhow::Error) -> Self {
        Error::classify(e)
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::classify(e.into())
    }
}

fn as_engine_error<'a>(e: &'a (dyn std::error::Error + 'static)) -> Option<&'a Error> {
    if let Some(x) = e.downcast_ref::<Error>() {
        return Some(x);
    }
    e.downcast_ref::<std::io::Error>()
        .and_then(|io| io.get_ref())
        .and_then(|inner| inner.downcast_ref::<Error>())
}

fn chain_has(e: &anyhow::Error, pred: impl Fn(&Error) -> bool, token: &str) -> bool {
    // `downcast_ref` 能看到用 `.context(Error::X)` 挂上的上下文层。
    if e.downcast_ref::<Error>().is_some_and(&pred) {
        return true;
    }
    if e.chain().any(|x| as_engine_error(x).is_some_and(&pred)) {
        return true;
    }
    format!("{e:#}").contains(token)
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Context;

    #[test]
    fn cancelled_found_inside_io_error() {
        let io = Error::Cancelled.into_io();
        let e = anyhow::Error::new(io).context("写入失败");
        assert!(Error::classify(e).is_cancelled());
    }

    #[test]
    fn cancelled_found_by_text_when_type_is_lost() {
        let e = anyhow::anyhow!("sevenz: io error: CANCELLED");
        assert!(Error::classify(e).is_cancelled());
    }

    #[test]
    fn password_wins_over_cancelled() {
        let e = anyhow::Error::from(Error::Cancelled).context(Error::PasswordRequired);
        assert!(Error::classify(e).is_password_required());
    }

    #[test]
    fn password_context_keeps_detail() {
        let e = anyhow::anyhow!("bad mac").context(Error::PasswordRequired);
        assert_eq!(format!("{e:#}"), "PASSWORD_REQUIRED: bad mac");
        assert!(Error::classify(e).is_password_required());
    }

    #[test]
    fn top_level_typed_variant_is_kept() {
        let e: anyhow::Error = Error::MissingVolumes(vec!["a.7z.002".into(), "a.7z.003".into()]).into();
        let c = Error::classify(e);
        assert!(matches!(c, Error::MissingVolumes(ref v) if v.len() == 2));
        assert_eq!(c.to_string(), "MISSING_VOLUMES: a.7z.002, a.7z.003");
    }

    #[test]
    fn wrapped_typed_variant_keeps_full_text() {
        let r: anyhow::Result<()> = Err(Error::SpannedZipUnsupported.into());
        let e = r.context("打开文件失败").unwrap_err();
        let c = Error::classify(e);
        assert!(matches!(c, Error::Other(_)));
        assert_eq!(format!("{c:#}"), "打开文件失败: SPANNED_ZIP_UNSUPPORTED");
    }
}
