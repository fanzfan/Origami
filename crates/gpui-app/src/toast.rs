//! 右下角提示（对应 Tauri 版 App 的 toasts），用 gpui-component 的 notification 实现。
//!
//! 约定：任何模块要提示用户都调 `toast::push(window, cx, kind, text)`。提示挂在调用时
//! 的窗口上；成功 / 失败 / 信息分别用组件库的 success / error / info 样式。
//!
//! 组件库自带的自动隐藏固定为 5 秒，这里关掉它，自己按 Tauri 版的 4.2 秒计时关闭。

use crate::model::ToastKind;
use gpui_kit::component::notification::Notification;
use gpui_kit::component::WindowExt;
use gpui_kit::*;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// 提示停留时长（同 Tauri 版 `toast` 的 4200ms）。
const TOAST_DURATION: Duration = Duration::from_millis(4200);

/// 提示的 id 类型标记，配合序号唯一标识每条提示，便于到时关闭。
struct OrigamiToast;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// 弹一条提示，约 4 秒后自动消失。
pub fn push(window: &mut Window, cx: &mut App, kind: ToastKind, text: impl Into<String>) {
    let text: SharedString = text.into().into();
    let note = match kind {
        ToastKind::Ok => Notification::success(text),
        ToastKind::Error => Notification::error(text),
        ToastKind::Info => Notification::info(text),
    };
    let key = SharedString::from(format!("toast-{}", NEXT_ID.fetch_add(1, Ordering::Relaxed)));
    window.push_notification(
        note.id1::<OrigamiToast>(key.clone()).autohide(false).placement(Anchor::BottomRight),
        cx,
    );
    window
        .spawn(cx, async move |cx| {
            cx.background_executor().timer(TOAST_DURATION).await;
            let _ = cx.update(|window, cx| window.remove_notification1::<OrigamiToast>(key, cx));
        })
        .detach();
}
