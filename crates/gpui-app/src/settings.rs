//! 应用设置：字段、取值范围与默认值同 Tauri 版 `src/settings.ts`，持久化为 JSON。
//!
//! 文件在 `paths::config_dir()/gpui-settings.json`（Tauri 版存在 WebView 的 localStorage
//! 里，读不到，所以两边各存一份）。最近打开列表也放在这里。
//!
//! 设置是 GPUI 全局状态：读 `AppSettings::get(cx)`，改 `AppSettings::update(cx, |s| …)`，
//! 后者会夹紧取值、写盘、调用 `apply` 把语言 / 主题 / 字体 / 缩放应用到界面并刷新所有窗口。

use gpui_kit::*;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const MODES: [&str; 3] = ["system", "light", "dark"];
pub const MATERIALS: [&str; 3] = ["acrylic", "mica", "none"];
/// 字体族 key → 实际字体名（按平台挑第一个存在的，见 `apply`）。
pub const FONTS: [(&str, &[&str]); 4] = [
    ("system", &[".SystemUIFont", "Segoe UI", "Microsoft YaHei UI", "PingFang SC"]),
    ("sans", &["Helvetica Neue", "Arial", "Microsoft YaHei", "PingFang SC"]),
    ("serif", &["Georgia", "Songti SC", "SimSun", "Times New Roman"]),
    ("mono", &["SF Mono", "JetBrains Mono", "Menlo", "Consolas", "Courier New"]),
];
/// 主题 key → 渐变两端色（与 Tauri 版 THEMES 一致；第一个色作为强调色）。
pub const THEMES: [(&str, u32, u32); 6] = [
    ("default", 0x5b5fef, 0x2f8df4),
    ("ocean", 0x147d92, 0x78c6d3),
    ("forest", 0x507b4d, 0xa6b96b),
    ("grape", 0x875389, 0xd49aaa),
    ("rose", 0xb85b6a, 0xe59c84),
    ("slate", 0x5d7280, 0xb1bec4),
];

pub const SCALE_MIN: f32 = 0.7;
pub const SCALE_MAX: f32 = 1.8;
pub const SCALE_STEP: f32 = 0.1;
pub const ACRYLIC_OPACITY_MIN: u8 = 10;
pub const ACRYLIC_OPACITY_MAX: u8 = 95;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    /// "system" / "zh-CN" / "en-US"
    pub language: String,
    /// 界面整体缩放，1.0 = 100%
    pub scale: f32,
    /// FONTS 的 key
    pub font: String,
    /// THEMES 的 key
    pub theme: String,
    /// MODES 之一
    pub mode: String,
    /// MATERIALS 之一
    pub material: String,
    /// 亚克力色调不透明度 10..=95（仅 Windows 亚克力）
    pub acrylic_opacity: u8,
    /// 默认压缩等级 0..=9
    pub level: u8,
    /// 压缩时剔除 .DS_Store / __MACOSX / Thumbs.db 等
    pub exclude_junk: bool,
    /// 解压完成后打开目标目录
    pub open_after_extract: bool,
    /// 最近打开的归档（最多 8 个，新的在前）
    pub recent: Vec<PathBuf>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            language: "system".into(),
            scale: 1.0,
            font: "system".into(),
            theme: "default".into(),
            mode: "system".into(),
            material: "acrylic".into(),
            acrylic_opacity: 90,
            level: 6,
            exclude_junk: true,
            open_after_extract: true,
            recent: Vec::new(),
        }
    }
}

pub fn clamp_scale(s: f32) -> f32 {
    ((s * 10.0).round() / 10.0).clamp(SCALE_MIN, SCALE_MAX)
}

impl Settings {
    /// 把越界或未知的取值改回合法值。
    pub fn sanitize(&mut self) {
        let d = Settings::default();
        if !crate::i18n::LANGUAGE_OPTIONS.contains(&self.language.as_str()) {
            self.language = d.language;
        }
        self.scale = clamp_scale(if self.scale.is_finite() { self.scale } else { 1.0 });
        if !FONTS.iter().any(|f| f.0 == self.font) {
            self.font = d.font;
        }
        if !THEMES.iter().any(|t| t.0 == self.theme) {
            self.theme = d.theme;
        }
        if !MODES.contains(&self.mode.as_str()) {
            self.mode = d.mode;
        }
        if !MATERIALS.contains(&self.material.as_str()) {
            self.material = d.material;
        }
        self.acrylic_opacity = self.acrylic_opacity.clamp(ACRYLIC_OPACITY_MIN, ACRYLIC_OPACITY_MAX);
        self.level = self.level.min(9);
        self.recent.truncate(8);
    }

    fn file() -> PathBuf {
        crate::paths::config_dir().join("gpui-settings.json")
    }

    pub fn load() -> Self {
        let mut s = std::fs::read(Self::file())
            .ok()
            .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
            .map(Self::from_json_lenient)
            .unwrap_or_default();
        s.sanitize();
        s
    }

    /// 按字段读取：某个字段类型不对只回退这一项（同 Tauri 版 `loadSettings` 逐项回退），
    /// 不因为一处损坏把所有设置都重置掉。
    fn from_json_lenient(v: serde_json::Value) -> Self {
        if let Ok(s) = serde_json::from_value::<Settings>(v.clone()) {
            return s;
        }
        let serde_json::Value::Object(file) = v else { return Settings::default() };
        let mut merged = serde_json::to_value(Settings::default()).unwrap_or_default();
        for (key, value) in file {
            let mut trial = merged.clone();
            if let Some(obj) = trial.as_object_mut() {
                obj.insert(key, value);
            }
            if serde_json::from_value::<Settings>(trial.clone()).is_ok() {
                merged = trial;
            }
        }
        serde_json::from_value(merged).unwrap_or_default()
    }

    pub fn save(&self) {
        let path = Self::file();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(json) = serde_json::to_vec_pretty(self) {
            let _ = std::fs::write(path, json);
        }
    }

    /// 记一条最近打开。
    pub fn push_recent(&mut self, path: PathBuf) {
        self.recent.retain(|p| p != &path);
        self.recent.insert(0, path);
        self.recent.truncate(8);
    }
}

/// GPUI 全局设置；第二项表示内存里有尚未写盘的改动（见 `update_transient`）。
pub struct AppSettings(pub Settings, bool);

impl Global for AppSettings {}

impl AppSettings {
    /// 启动时调用一次：读盘并应用。
    pub fn init(cx: &mut App) {
        let s = Settings::load();
        cx.set_global(AppSettings(s, false));
        apply(cx);
    }

    pub fn get(cx: &App) -> &Settings {
        &cx.global::<AppSettings>().0
    }

    /// 修改设置：夹紧取值、有变化时写盘，并应用到界面、刷新所有窗口。
    pub fn update(cx: &mut App, f: impl FnOnce(&mut Settings)) {
        Self::update_with(cx, true, f);
    }

    /// 同 [`update`](Self::update)，但不写盘：滑块拖动过程中每一步都会调用，
    /// 只在松手时（或下一次 `update`）写一次。
    pub fn update_transient(cx: &mut App, f: impl FnOnce(&mut Settings)) {
        Self::update_with(cx, false, f);
    }

    fn update_with(cx: &mut App, persist: bool, f: impl FnOnce(&mut Settings)) {
        let g = cx.global_mut::<AppSettings>();
        let before = g.0.clone();
        f(&mut g.0);
        g.0.sanitize();
        let changed = before != g.0;
        let dirty = &mut g.1;
        *dirty |= changed;
        if persist && *dirty {
            g.0.save();
            g.1 = false;
        }
        if changed {
            apply(cx);
        }
    }
}

/// 把当前设置应用到界面：语言、深浅模式、强调色、字体、缩放，然后刷新所有窗口。
///
/// 主题细节见 `theme::apply_theme`。窗口材质（亚克力 / 云母）依赖具体窗口，
/// 由主窗口观察本全局的变化后调 `platform::material::apply`（见 `main_window`）。
pub fn apply(cx: &mut App) {
    let s = AppSettings::get(cx).clone();
    let before = crate::i18n::lang();
    crate::i18n::set_language(&s.language);
    // 菜单栏文字跟随界面语言（只在语言变化时重建，拖动滑块每一步都会走到这里）。
    if cfg!(target_os = "macos") && crate::i18n::lang() != before {
        crate::shell::refresh_menus(cx);
    }
    crate::theme::apply_theme(&s, cx);
    cx.refresh_windows();
}

#[cfg(test)]
mod tests {
    use super::Settings;

    #[test]
    fn bad_field_falls_back_alone() {
        let v = serde_json::json!({ "theme": "forest", "scale": "big", "level": 3, "recent": 5 });
        let s = Settings::from_json_lenient(v);
        assert_eq!(s.theme, "forest");
        assert_eq!(s.level, 3);
        assert_eq!(s.scale, Settings::default().scale);
        assert!(s.recent.is_empty());
    }
}
