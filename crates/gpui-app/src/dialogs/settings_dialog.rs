//! 设置（Tauri 版 `SettingsDialog`）。负责人：dialogs 模块。
//! 直接读写 `crate::settings::AppSettings`，改动即时生效。
//!
//! 分三组：通用（语言）、外观（模式、主题、缩放、字体、窗口材质与亚克力透明度）、
//! 压缩与解压（默认等级、剔除垃圾文件、解压后打开目录）。


use super::extract::ui::{self, Opt, OptSelect};
use crate::i18n::{tr, tr_with, LANGUAGE_OPTIONS};
use crate::settings::{self as st, AppSettings, Settings};
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::select::{Select, SelectEvent};
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme, Sizable, WindowExt};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use crate::style::BrandButton;

/// 语言选项的显示名：跟随系统用文案，其余用各语言自称（同 Tauri 版 LANGUAGE_OPTIONS.nativeName）。
fn language_opt(value: &str) -> Opt {
    match value {
        "zh-CN" => Opt::text(value, "简体中文"),
        "en-US" => Opt::text(value, "English"),
        _ => Opt::key(value, "settings.language.system"),
    }
}

/// 默认压缩等级的显示值与说明键（同 Tauri 版 levelValue / levelHint）。
pub fn level_value_and_hint(level: u8) -> (String, &'static str) {
    match level {
        0 => (tr("settings.level.store"), "settings.level.storeHint"),
        9 => (format!("9{}", tr("settings.level.highest")), "settings.level.highestHint"),
        n => (n.to_string(), "settings.level.defaultHint"),
    }
}

/// 窗口材质设置只在 Windows 上提供三选一；其他平台是一个开关。
const IS_WINDOWS: bool = cfg!(target_os = "windows");

struct SettingsView {
    language: Entity<OptSelect>,
    font: Entity<OptSelect>,
    material: Entity<OptSelect>,
    scale: Entity<SliderState>,
    opacity: Entity<SliderState>,
    level: Entity<SliderState>,
    /// 对话框打开时先把焦点放在这里：组件库默认聚焦第一个控件（语言下拉框），
    /// 它会带着焦点高亮出现，看着像被盖了一层。
    focus: FocusHandle,
    _subs: Vec<Subscription>,
}

/// 选中值变化时写入设置。
fn on_select(
    f: fn(&mut Settings, String),
) -> impl FnMut(&mut SettingsView, &Entity<OptSelect>, &SelectEvent<Vec<Opt>>, &mut Window, &mut Context<SettingsView>) {
    move |_, _, ev, _, cx| {
        if let SelectEvent::Confirm(Some(v)) = ev {
            let v = v.clone();
            AppSettings::update(cx, |s| f(s, v));
        }
    }
}

/// 滑块拖动时写入设置。
fn on_slider(
    f: fn(&mut Settings, f32),
) -> impl FnMut(&mut SettingsView, &Entity<SliderState>, &SliderEvent, &mut Window, &mut Context<SettingsView>) {
    move |_, _, ev, _, cx| match ev {
        // 拖动过程中只改内存并应用，松手时再写盘。
        SliderEvent::Change(v) => {
            let v = v.start();
            AppSettings::update_transient(cx, |s| f(s, v));
        }
        SliderEvent::Release(v) => {
            let v = v.start();
            AppSettings::update(cx, |s| f(s, v));
        }
    }
}

impl SettingsView {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let s = AppSettings::get(cx).clone();
        let language = ui::select_state(LANGUAGE_OPTIONS.iter().map(|v| language_opt(v)).collect(), &s.language, window, cx);
        let font = ui::select_state(
            st::FONTS.iter().map(|(k, _)| Opt::key(*k, format!("settings.font.{k}"))).collect(),
            &s.font,
            window,
            cx,
        );
        let material = ui::select_state(
            st::MATERIALS.iter().map(|k| Opt::key(*k, format!("settings.material.{k}"))).collect(),
            &s.material,
            window,
            cx,
        );
        let scale = cx.new(|_| {
            SliderState::new().min(st::SCALE_MIN).max(st::SCALE_MAX).step(st::SCALE_STEP).default_value(s.scale)
        });
        // 界面上显示的是“透明度”= 100 - 色调不透明度，向右更透（同 Tauri 版）。
        let opacity = cx.new(|_| {
            SliderState::new()
                .min((100 - st::ACRYLIC_OPACITY_MAX) as f32)
                .max((100 - st::ACRYLIC_OPACITY_MIN) as f32)
                .step(1.)
                .default_value((100 - s.acrylic_opacity) as f32)
        });
        let level = cx.new(|_| SliderState::new().min(0.).max(9.).step(1.).default_value(s.level as f32));

        let subs = vec![
            cx.subscribe_in(&language, window, on_select(|s, v| s.language = v)),
            cx.subscribe_in(&font, window, on_select(|s, v| s.font = v)),
            cx.subscribe_in(&material, window, on_select(|s, v| s.material = v)),
            cx.subscribe_in(&scale, window, on_slider(|s, v| s.scale = st::clamp_scale(v))),
            cx.subscribe_in(&opacity, window, on_slider(|s, v| s.acrylic_opacity = 100 - v.round().clamp(0., 100.) as u8)),
            cx.subscribe_in(&level, window, on_slider(|s, v| s.level = v.round().clamp(0., 9.) as u8)),
            // 设置可能在别处改（主窗口 Ctrl+加减号缩放），这里跟着重绘。
            cx.observe_global::<AppSettings>(|_, cx| cx.notify()),
        ];
        Self { language, font, material, scale, opacity, level, focus: cx.focus_handle(), _subs: subs }
    }

    /// 让滑块位置跟上设置值（按钮、快捷键改了缩放时）。
    fn sync_sliders(&self, s: &Settings, window: &mut Window, cx: &mut Context<Self>) {
        let pairs = [
            (&self.scale, s.scale),
            (&self.opacity, (100 - s.acrylic_opacity) as f32),
            (&self.level, s.level as f32),
        ];
        for (slider, v) in pairs {
            if (slider.read(cx).value().start() - v).abs() > 0.001 {
                slider.update(cx, |st, cx| st.set_value(v, window, cx));
            }
        }
    }

    fn set_scale(v: f32, cx: &mut App) {
        AppSettings::update(cx, |s| s.scale = st::clamp_scale(v));
    }
}

/// 开关行：左侧标题 + 说明，右侧开关（`.toggle-row`）。
fn toggle_row(
    id: &'static str,
    checked: bool,
    label: String,
    hint: String,
    on_change: impl Fn(bool, &mut App) + 'static,
    cx: &App,
) -> Div {
    h_flex()
        .gap_3()
        .items_start()
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .child(div().text_sm().child(label))
                .child(ui::hint(hint, cx)),
        )
        .child(Switch::new(id).checked(checked).on_click(move |v: &bool, _, cx| on_change(*v, cx)))
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = AppSettings::get(cx).clone();
        self.sync_sliders(&s, window, cx);
        let theme = cx.theme();
        let (border, muted) = (theme.border, theme.muted_foreground);

        // ---- 外观模式：分段按钮（`.seg`：一体的描边框，选中项 accent-soft 底、accent-text 字）----
        let pal = crate::theme::palette(cx);
        let modes = st::MODES.len();
        let mode = h_flex()
            .h(px(34.))
            .rounded(px(9.))
            .border_1()
            .border_color(border)
            .bg(pal.bg_elev)
            .overflow_hidden()
            .children(st::MODES.iter().enumerate().map(|(i, key)| {
                let on = s.mode == *key;
                let key = key.to_string();
                div()
                    .id(SharedString::from(format!("mode-{key}")))
                    .flex_1()
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_sm()
                    .cursor_pointer()
                    .when(i + 1 < modes, |d| d.border_r_1().border_color(border))
                    .map(|d| {
                        if on {
                            d.bg(pal.accent_soft).text_color(pal.accent_text).font_weight(FontWeight::SEMIBOLD)
                        } else {
                            d.text_color(muted).hover(|d| d.bg(pal.bg_hover))
                        }
                    })
                    .child(tr(&format!("settings.mode.{key}")))
                    .on_click(move |_, _, cx| {
                        let key = key.clone();
                        AppSettings::update(cx, |s| s.mode = key);
                    })
            }));

        // ---- 主题色块（`.theme-swatch`：选中项强调色描边 + accent-soft 底）----
        let themes = div().grid().grid_cols(3).gap_2().children(st::THEMES.iter().map(|(key, a, b)| {
            let on = s.theme == *key;
            let k = key.to_string();
            h_flex()
                .id(SharedString::from(format!("theme-{key}")))
                .gap_2()
                .px(px(10.))
                .py(px(8.))
                .rounded(px(9.))
                .border_1()
                .border_color(if on { pal.accent } else { border })
                .map(|d| {
                    if on {
                        d.bg(pal.accent_soft).text_color(pal.accent_text).font_weight(FontWeight::SEMIBOLD)
                    } else {
                        d.bg(pal.bg).hover(|d| d.bg(pal.bg_hover))
                    }
                })
                .cursor_pointer()
                .on_click(move |_, _, cx| {
                    let k = k.clone();
                    AppSettings::update(cx, |s| s.theme = k);
                })
                .child(
                    div()
                        .size(px(16.))
                        .flex_none()
                        .rounded_full()
                        .border_2()
                        .border_color(pal.bg_elev.opacity(0.84))
                        .shadow(vec![BoxShadow::new(px(0.), px(0.), pal.text.opacity(0.16)).spread_radius(px(1.))])
                        .bg(linear_gradient(135., linear_color_stop(rgb(*a), 0.), linear_color_stop(rgb(*b), 1.))),
                )
                .child(div().text_size(px(12.)).child(tr(&format!("settings.theme.{key}"))))
        }));

        // ---- 缩放 ----
        let pct = (s.scale * 100.).round() as i32;
        let scale_row = h_flex()
            .gap_2()
            .child(Button::new("scale-down").small().outline().label("－").on_click({
                let v = s.scale - st::SCALE_STEP;
                move |_, _, cx| SettingsView::set_scale(v, cx)
            }))
            .child(div().flex_1().child(Slider::new(&self.scale)))
            .child(Button::new("scale-up").small().outline().label("＋").on_click({
                let v = s.scale + st::SCALE_STEP;
                move |_, _, cx| SettingsView::set_scale(v, cx)
            }))
            .child(
                Button::new("scale-reset")
                    .small()
                    .outline()
                    .label(tr("settings.scale.reset"))
                    .on_click(|_, _, cx| SettingsView::set_scale(1.0, cx)),
            );

        // ---- 窗口材质 ----
        let material = if IS_WINDOWS {
            ui::field(tr("settings.material.label"), Select::new(&self.material), cx)
                .child(ui::hint(tr("settings.material.windowsHint"), cx))
                .when(s.material == "acrylic", |d| {
                    d.child(
                        v_flex()
                            .pt_2()
                            .gap_1p5()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(muted)
                                    .child(tr_with(
                                        "settings.material.opacity",
                                        &[("percent", (100 - s.acrylic_opacity).to_string())],
                                    )),
                            )
                            .child(Slider::new(&self.opacity))
                            .child(ui::hint(tr("settings.material.opacityHint"), cx)),
                    )
                })
                .into_any_element()
        } else if crate::platform::material::supported() {
            toggle_row(
                "material-effect",
                s.material != "none",
                tr("settings.material.effect"),
                tr("settings.material.macHint"),
                |on, cx| AppSettings::update(cx, |s| s.material = if on { "acrylic" } else { "none" }.into()),
                cx,
            )
            .into_any_element()
        } else {
            // 其它平台没有窗口材质，不显示这一项。
            div().into_any_element()
        };

        let (level_value, level_hint) = level_value_and_hint(s.level);

        let body = v_flex()
            .gap_4()
            .pr_2()
            .child(ui::section(tr("settings.section.general"), cx))
            .child(
                ui::field(tr("settings.language.label"), Select::new(&self.language), cx)
                    .child(ui::hint(tr("settings.language.hint"), cx)),
            )
            .child(ui::section(tr("settings.section.appearance"), cx))
            .child(ui::field(tr("settings.appearanceMode"), mode, cx))
            .child(ui::field(tr("settings.themeLabel"), themes, cx))
            .child(
                ui::field(tr_with("settings.scale.label", &[("percent", pct.to_string())]), scale_row, cx)
                    .child(ui::hint(tr("settings.scale.hint"), cx)),
            )
            .child(ui::field(tr("settings.fontLabel"), Select::new(&self.font), cx))
            .child(material)
            .child(ui::section(tr("settings.section.archive"), cx))
            .child(
                ui::field(
                    tr_with("settings.level.label", &[("value", level_value)]),
                    Slider::new(&self.level),
                    cx,
                )
                .child(ui::hint(tr(level_hint), cx)),
            )
            .child(toggle_row(
                "exclude-junk",
                s.exclude_junk,
                tr("settings.excludeJunk.label"),
                tr("settings.excludeJunk.hint"),
                |on, cx| AppSettings::update(cx, |s| s.exclude_junk = on),
                cx,
            ))
            .child(toggle_row(
                "open-after-extract",
                s.open_after_extract,
                tr("settings.openAfterExtract.label"),
                tr("settings.openAfterExtract.hint"),
                |on, cx| AppSettings::update(cx, |s| s.open_after_extract = on),
                cx,
            ));

        let max_body = (window.viewport_size().height - px(200.)).max(px(200.));
        v_flex()
            .track_focus(&self.focus)
            .gap_3()
            .child(
                h_flex()
                    .pr_8()
                    .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child(tr("settings.title"))),
            )
            .child(div().id("settings-body").overflow_y_scroll().max_h(max_body).child(body))
            .child(
                ui::footer(cx).child(
                    Button::new("settings-done")
                        .primary()
                        .label(tr("common.done"))
                        .brand_compact(true, cx)
                        .on_click(|_, window, cx| window.close_dialog(cx)),
                ),
            )
    }
}

pub fn open(window: &mut Window, cx: &mut App) {
    let view = cx.new(|cx| SettingsView::new(window, cx));
    let first = std::cell::Cell::new(true);
    window.open_dialog(cx, move |dialog, window, cx| {
        // 自己先占住焦点，组件库就不会再把焦点挪到第一个控件上。
        if first.replace(false) {
            let focus = view.read(cx).focus.clone();
            focus.focus(window, cx);
        }
        crate::style::dialog_frame(dialog, cx).w(px(520.)).child(view.clone())
    });
}

#[cfg(test)]
mod tests {
    use super::{level_value_and_hint, st, tr};

    #[test]
    fn level_display() {
        crate::i18n::set_language("en-US");
        assert_eq!(level_value_and_hint(6), ("6".to_string(), "settings.level.defaultHint"));
        assert_eq!(level_value_and_hint(0).1, "settings.level.storeHint");
        assert!(level_value_and_hint(9).0.starts_with('9'));
        for k in st::MATERIALS {
            let key = format!("settings.material.{k}");
            assert_ne!(tr(&key), key);
        }
        for (k, _) in st::FONTS {
            let key = format!("settings.font.{k}");
            assert_ne!(tr(&key), key);
        }
        for (k, _, _) in st::THEMES {
            let key = format!("settings.theme.{k}");
            assert_ne!(tr(&key), key);
        }
    }
}
