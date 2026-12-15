//! 应用的资源来源：品牌图标 + 组件库附带的完整 Lucide 图标集。
//!
//! 组件库默认的 `Assets` 只含它自己用到的约百个图标；这里改用 `AllAssets`，
//! 各视图可以直接用 `gpui_kit::assets::IconName` 里的任意图标（archive、file-archive、
//! key-round 等），不用再各自登记。图标是编译进程序的 SVG，未使用的不会占内存。

use gpui_kit::assets::AllAssets;
use gpui_kit::*;
use std::borrow::Cow;

/// 品牌图标（256×256，复用 Tauri 版的应用图标）。用 `img(LOGO)` 显示。
pub const LOGO: &str = "brand/logo.png";
const LOGO_BYTES: &[u8] = include_bytes!("../../../../src-tauri/icons/128x128@2x.png");

pub struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if path == LOGO {
            return Ok(Some(Cow::Borrowed(LOGO_BYTES)));
        }
        AllAssets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut out = AllAssets.list(path)?;
        if LOGO.starts_with(path) {
            out.push(LOGO.into());
        }
        Ok(out)
    }
}
