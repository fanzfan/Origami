//! 界面文案。初版只有中英两种，按系统语言选择（`ORIGAMI_LANG=zh-CN|en-US` 可覆盖）。
//! 键名与 Tauri 版的 `src/i18n/locales/` 无关，后续阶段再统一资源。

use std::sync::OnceLock;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    Zh,
    En,
}

static LANG: OnceLock<Lang> = OnceLock::new();

pub fn lang() -> Lang {
    *LANG.get_or_init(|| {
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
    })
}

/// 取一条文案。未知键原样返回，便于发现遗漏。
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
