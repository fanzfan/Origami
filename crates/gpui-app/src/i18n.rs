//! 界面文案。
//!
//! 资源与 Tauri 版共用同一套键：`locales/*.json` 由 `src/i18n/locales/*.ts` 扁平化生成
//! （键为 `a.b.c`），改文案时两边同步。用法：
//! - `tr("welcome.openArchive")`：普通文案；
//! - `tr_with("app.error.open", &[("message", msg)])`：`{{message}}` 插值；
//! - `tr_count("app.success.added", n, &[])`：复数，按 i18next 规则先找 `key_one` / `key_other`，
//!   再退回 `key`，并自动提供 `{{count}}`。
//!
//! 找不到的键先退回英文，再原样返回键名，便于发现遗漏。
//!
//! `t()` 是初版遗留的小词表（键名与 Tauri 版无关），迁移完成后删除；新代码一律用 `tr*`。

use serde_json::Value;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::OnceLock;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    Zh,
    En,
}

/// 设置里的语言偏好：跟随系统 / 简体中文 / English。与 Tauri 版的取值一致。
pub const LANGUAGE_OPTIONS: [&str; 3] = ["system", "zh-CN", "en-US"];

/// 0 = 未初始化，1 = 中文，2 = 英文。
static CURRENT: AtomicU8 = AtomicU8::new(0);

fn system_lang() -> Lang {
    let tag = std::env::var("ORIGAMI_LANG")
        .ok()
        .or_else(sys_locale::get_locale)
        .unwrap_or_default()
        .to_ascii_lowercase();
    if tag.starts_with("zh") {
        Lang::Zh
    } else {
        Lang::En
    }
}

/// 把设置里的偏好（"system" / "zh-CN" / "en-US"）解析成实际语言。
pub fn resolve_language(pref: &str) -> Lang {
    match pref {
        "zh-CN" => Lang::Zh,
        "en-US" => Lang::En,
        _ => system_lang(),
    }
}

/// 切换界面语言（设置变化时调用，之后重绘即生效）。
pub fn set_language(pref: &str) {
    let v = match resolve_language(pref) {
        Lang::Zh => 1,
        Lang::En => 2,
    };
    CURRENT.store(v, Ordering::Relaxed);
}

pub fn lang() -> Lang {
    match CURRENT.load(Ordering::Relaxed) {
        1 => Lang::Zh,
        2 => Lang::En,
        _ => {
            let l = system_lang();
            CURRENT.store(if l == Lang::Zh { 1 } else { 2 }, Ordering::Relaxed);
            l
        }
    }
}

type Table = HashMap<String, String>;

fn load(raw: &str) -> Table {
    let v: Value = serde_json::from_str(raw).expect("locales/*.json 格式错误");
    v.as_object()
        .map(|m| m.iter().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect())
        .unwrap_or_default()
}

fn zh() -> &'static Table {
    static T: OnceLock<Table> = OnceLock::new();
    T.get_or_init(|| load(include_str!("../locales/zh-CN.json")))
}

fn en() -> &'static Table {
    static T: OnceLock<Table> = OnceLock::new();
    T.get_or_init(|| load(include_str!("../locales/en-US.json")))
}

fn lookup(key: &str) -> Option<&'static str> {
    let primary = if lang() == Lang::Zh { zh() } else { en() };
    primary.get(key).or_else(|| en().get(key)).map(String::as_str)
}

fn interpolate(s: &str, args: &[(&str, String)]) -> String {
    let mut out = s.to_string();
    for (k, v) in args {
        out = out.replace(&format!("{{{{{k}}}}}"), v);
    }
    out
}

/// 取一条文案；找不到返回键名。
pub fn tr(key: &str) -> String {
    lookup(key).map(str::to_string).unwrap_or_else(|| key.to_string())
}

/// 带 `{{name}}` 插值的文案。
pub fn tr_with(key: &str, args: &[(&str, String)]) -> String {
    interpolate(lookup(key).unwrap_or(key), args)
}

/// 复数文案：英文 `count == 1` 用 `key_one`，其余用 `key_other`；中文只有 `key_other`。
/// 都没有时退回 `key`。`{{count}}` 自动填入。
pub fn tr_count(key: &str, count: u64, args: &[(&str, String)]) -> String {
    let suffix = if lang() == Lang::En && count == 1 { "one" } else { "other" };
    let s = lookup(&format!("{key}_{suffix}"))
        .or_else(|| lookup(&format!("{key}_other")))
        .or_else(|| lookup(key))
        .unwrap_or(key);
    let mut all: Vec<(&str, String)> = vec![("count", count.to_string())];
    all.extend(args.iter().cloned());
    interpolate(s, &all)
}

/// 把引擎的哨兵错误翻成人话，其余原样返回（同 Tauri 版 `explainError`）。
pub fn explain_error(message: &str) -> String {
    if let Some(rest) = message.strip_prefix("MISSING_VOLUMES:") {
        return tr_with("app.error.reason.missingVolumes", &[("names", rest.trim().to_string())]);
    }
    match message {
        "SPANNED_ZIP_UNSUPPORTED" => tr("app.error.reason.spannedZip"),
        "RAR_VOLUME_REQUIRED" => tr("app.error.reason.rarVolumeRequired"),
        "SPLIT_ARCHIVE_READONLY" => tr("app.error.reason.splitReadonly"),
        m if m.starts_with("RAR_PREVIEW_TOO_LARGE:") => tr("app.error.reason.rarPreviewTooLarge"),
        m => m.to_string(),
    }
}

/// 初版遗留词表（键名与 Tauri 版无关）。迁移完成后删除，新代码用 `tr*`。
pub fn t(key: &'static str) -> &'static str {
    let zh = lang() == Lang::Zh;
    match key {
        "app.title" => "Origami",
        "toolbar.open" => if zh { "打开归档…" } else { "Open Archive…" },
        "toolbar.extract_all" => if zh { "全部解压到…" } else { "Extract All To…" },
        "toolbar.extract_here" => if zh { "智能解压到同目录" } else { "Smart Extract Here" },
        "toolbar.extract_selected" => if zh { "解压所选到…" } else { "Extract Selected To…" },
        "toolbar.compress_files" => if zh { "压缩文件…" } else { "Compress Files…" },
        "toolbar.compress_folder" => if zh { "压缩文件夹…" } else { "Compress Folder…" },
        "toolbar.test" => if zh { "测试完整性" } else { "Test Archive" },
        "empty.title" => if zh { "把归档文件拖到这里" } else { "Drop an archive here" },
        "empty.hint" => if zh {
            "支持 ZIP、7Z、RAR、TAR 及 GZ/BZ2/XZ/ZST，也可以点上方「打开归档…」"
        } else {
            "ZIP, 7Z, RAR, TAR and GZ/BZ2/XZ/ZST are supported. You can also use Open Archive… above."
        },
        "col.name" => if zh { "名称" } else { "Name" },
        "col.size" => if zh { "大小" } else { "Size" },
        "col.packed" => if zh { "压缩后" } else { "Packed" },
        "col.modified" => if zh { "修改时间" } else { "Modified" },
        "header.entries" => if zh { "项" } else { "items" },
        "header.encrypted" => if zh { "已加密" } else { "Encrypted" },
        "header.missing_volumes" => if zh { "缺少分卷：" } else { "Missing volumes: " },
        "pw.title" => if zh { "这个归档需要密码" } else { "This archive needs a password" },
        "pw.wrong" => if zh { "密码不对，请重新输入" } else { "Wrong password, try again" },
        "pw.placeholder" => if zh { "输入密码后按回车" } else { "Type the password and press Enter" },
        "pw.ok" => if zh { "确定" } else { "OK" },
        "status.loading" => if zh { "正在读取…" } else { "Reading…" },
        "status.extracting" => if zh { "正在解压" } else { "Extracting" },
        "status.compressing" => if zh { "正在压缩" } else { "Compressing" },
        "status.testing" => if zh { "正在测试" } else { "Testing" },
        "status.extracted" => if zh { "已解压到" } else { "Extracted to" },
        "status.created" => if zh { "已创建" } else { "Created" },
        "status.test_ok" => if zh { "测试通过，没有发现错误" } else { "Test passed, no errors found" },
        "status.cancelled" => if zh { "已取消" } else { "Cancelled" },
        "status.not_archive" => if zh { "不是支持的归档文件" } else { "Not a supported archive" },
        "status.failed" => if zh { "出错了：" } else { "Error: " },
        "status.selected" => if zh { "已选" } else { "selected" },
        "btn.cancel" => if zh { "取消" } else { "Cancel" },
        "btn.reveal" => if zh { "在资源管理器中显示" } else { "Show in Folder" },
        "btn.close" => if zh { "关闭" } else { "Close" },
        "btn.open_main" => if zh { "在 Origami 中打开" } else { "Open in Origami" },
        "prompt.pick_archive" => if zh { "选择归档" } else { "Choose Archive" },
        "prompt.pick_dest" => if zh { "解压到这里" } else { "Extract Here" },
        "prompt.pick_sources" => if zh { "压缩" } else { "Compress" },
        "mini.extract" => if zh { "正在解压" } else { "Extracting" },
        "mini.compress" => if zh { "正在压缩" } else { "Compressing" },
        "mini.preparing" => if zh { "准备中…" } else { "Preparing…" },
        "err.missing_volumes" => if zh { "分卷不全，缺少：" } else { "Some volumes are missing: " },
        "err.spanned_zip" => if zh { "暂不支持 ZIP 跨盘分卷（.z01）" } else { "Spanned ZIP (.z01) is not supported" },
        "err.split_readonly" => if zh { "分卷归档不能修改" } else { "Split archives are read-only" },
        "err.password" => if zh { "需要密码" } else { "Password required" },
        _ => key,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locales_have_same_keys() {
        let mut a: Vec<_> = zh().keys().collect();
        let mut b: Vec<_> = en().keys().collect();
        a.sort();
        b.sort();
        // 英文多出的只能是复数形式 `_one`。
        let extra: Vec<_> = b.iter().filter(|k| !a.contains(k) && !k.ends_with("_one")).collect();
        assert!(extra.is_empty(), "只有英文有的键：{extra:?}");
    }

    #[test]
    fn interpolation_and_plural() {
        set_language("en-US");
        assert_eq!(tr_count("extractDialog.selected", 1, &[]), "Extract 1 selected item");
        assert_eq!(tr_count("extractDialog.selected", 3, &[]), "Extract 3 selected items");
        assert!(tr_with("preview.failed", &[("message", "boom".into())]).ends_with("boom"));
        assert_eq!(tr("no.such.key"), "no.such.key");
    }
}
