//! 任务进度卡片（Tauri 版 `TaskProgress.tsx` 与 dialogs.tsx 的 `ProgressModal`）。
//!
//! 主窗口的模态进度层和快捷任务小窗共用这一张卡片：图标、小标题、标题、百分比、
//! 进度条（总量未知时为来回滑动的不定进度）、已处理大小与当前文件、右下角按钮。

use crate::jobs::Snapshot;
use crate::theme::palette;
use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex, Icon, Sizable};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tone {
    Running,
    Done,
    Error,
}

/// 卡片内容。
pub struct TaskCard {
    pub id: SharedString,
    pub icon: IconName,
    pub tone: Tone,
    /// 小标题（“快捷任务” / “执行任务”）
    pub eyebrow: String,
    pub title: String,
    /// 0..=1；None 且仍在运行时显示不定进度。
    pub fraction: Option<f32>,
    /// 底部第一行（已处理大小 / “准备中…” / 错误信息 / “任务已完成”）。
    pub detail: String,
    /// 底部第二行（当前文件），可为空。
    pub file: String,
    /// 右下角按钮（取消 / 关闭）。
    pub button: Option<AnyElement>,
}

impl TaskCard {
    /// 由进度快照填好 fraction / detail / file。
    pub fn with_snapshot(mut self, snap: &Snapshot) -> Self {
        self.fraction = snap.fraction();
        if snap.reported {
            self.detail = snap.size_text();
            self.file = snap.file.clone();
        } else {
            self.detail = crate::i18n::tr("common.preparing");
            self.file.clear();
        }
        self
    }
}

/// 进度条：总量已知时按比例填充渐变，否则一段 30% 的滑块来回移动。
pub fn progress_bar(id: impl Into<ElementId>, fraction: Option<f32>, cx: &App) -> AnyElement {
    let p = palette(cx);
    let fill = crate::style::accent_background(&p);
    let track = div().relative().h(px(7.)).w_full().rounded_full().bg(p.bg_active).overflow_hidden();
    match fraction {
        Some(f) => track
            .child(div().h_full().rounded_full().bg(fill).w(relative(f.clamp(0.0, 1.0))))
            .into_any_element(),
        None => track
            .child(
                div()
                    .absolute()
                    .top_0()
                    .h_full()
                    .w(relative(0.3))
                    .rounded_full()
                    .bg(fill)
                    .with_animation(
                        id,
                        Animation::new(Duration::from_millis(1200)).repeat().with_easing(ease_in_out),
                        |el, t| el.left(relative(-0.3 + 1.3 * t)),
                    ),
            )
            .into_any_element(),
    }
}

/// 卡片本体（不含外层定位）。宽度由调用方决定。
pub fn render_task_card(card: TaskCard, cx: &App) -> Div {
    let p = palette(cx);
    let (tone_color, icon_bg, icon_border) = match card.tone {
        Tone::Running => (p.accent_text, p.accent_soft, p.border.blend(p.accent.opacity(0.38))),
        Tone::Done => (p.ok, p.bg_elev.blend(p.ok.opacity(0.10)), p.border.blend(p.ok.opacity(0.38))),
        Tone::Error => (p.danger, p.bg_elev.blend(p.danger.opacity(0.10)), p.border.blend(p.danger.opacity(0.38))),
    };
    let percent = match card.tone {
        Tone::Error => "!".to_string(),
        Tone::Done => "100%".to_string(),
        Tone::Running => card.fraction.map_or("—".to_string(), |f| format!("{:.0}%", f * 100.0)),
    };
    let fraction = match card.tone {
        Tone::Running => card.fraction,
        _ => Some(1.0),
    };
    let icon = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(38.))
        .rounded(px(11.))
        .border_1()
        .border_color(icon_border)
        .bg(icon_bg)
        .when(card.tone == Tone::Running, |d| d.bg(crate::style::tile_background(&p)).shadow(crate::style::tile_shadow(&p)))
        .text_color(tone_color)
        .child(Icon::new(card.icon).with_size(px(20.)));
    let head = h_flex()
        .gap_3()
        .min_w_0()
        .child(icon)
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(2.))
                .child(
                    div()
                        .text_size(rems(0.7))
                        .font_weight(FontWeight::BOLD)
                        .text_color(p.accent_text)
                        .child(card.eyebrow),
                )
                .child(
                    div()
                        .text_size(rems(1.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.text)
                        .truncate()
                        .child(card.title),
                ),
        )
        .child(
            div()
                .min_w(px(48.))
                .text_right()
                .font_weight(FontWeight::BOLD)
                .text_color(tone_color)
                .child(percent),
        );
    let detail_color = if card.tone == Tone::Error { p.danger } else { p.text_dim };
    let detail = v_flex()
        .flex_1()
        .min_w_0()
        .gap(px(3.))
        .text_size(rems(0.8))
        .text_color(detail_color)
        .child(
            div()
                .when(card.tone != Tone::Error, |d| d.truncate())
                .when(card.tone == Tone::Running && !card.file.is_empty(), |d| d.text_color(p.text))
                .child(card.detail),
        )
        .when(!card.file.is_empty() && card.tone == Tone::Running, |d| {
            d.child(div().truncate().child(card.file))
        });
    v_flex()
        .gap(px(14.))
        .p(px(18.))
        .px(px(20.))
        .rounded(px(16.))
        .border_1()
        .border_color(p.border.blend(p.accent.opacity(0.3)))
        .bg(p.bg_elev)
        .text_color(p.text)
        .shadow(crate::style::overlay_shadow(&p))
        .child(head)
        .child(progress_bar(ElementId::Name(card.id), fraction, cx))
        .child(h_flex().gap(px(10.)).min_h(px(28.)).child(detail).children(card.button))
}

