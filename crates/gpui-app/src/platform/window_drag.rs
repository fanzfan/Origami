//! 按住窗口内容拖动窗口。
//!
//! macOS 上不用 GPUI 的 `start_window_move`：它调用的 `performWindowDragWithEvent:` 在 macOS 27.3
//! 上不移动窗口（系统日志为 “Window move completed without beginning”，换成按下事件也一样）。
//! 这里改为自己跟随鼠标移动窗口，代价是拖到屏幕边缘不会触发系统的窗口平铺。

/// 在鼠标左键按下的事件处理里调用，之后窗口跟随鼠标直到松开。
/// 必须从按下开始：等到第一次移动时鼠标已经离开起点，快速拖动会丢掉位移。
/// 其他平台用 GPUI 自带的拖动，这里不做事。
pub fn start() {
    #[cfg(target_os = "macos")]
    macos::start();
}

/// 窗口左下角的新位置（屏幕坐标，y 向上）。`max_top` 是窗口顶边的上限，避免标题栏被拖到菜单栏下面。
#[cfg(any(target_os = "macos", test))]
fn moved_origin(origin: (f64, f64), from: (f64, f64), to: (f64, f64), height: f64, max_top: Option<f64>) -> (f64, f64) {
    let x = origin.0 + to.0 - from.0;
    let y = origin.1 + to.1 - from.1;
    (x, max_top.map_or(y, |top| y.min(top - height)))
}

#[cfg(target_os = "macos")]
mod macos {
    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::{NSPoint, NSRect};
    use std::cell::RefCell;

    // NSEventType
    const LEFT_DOWN: usize = 1;
    const LEFT_UP: usize = 2;
    const LEFT_DRAGGED: usize = 6;
    // NSWindowStyleMaskFullScreen
    const FULL_SCREEN: usize = 1 << 14;

    thread_local! {
        /// 正在进行的拖动的事件监视器；同一时间只有一个。
        static MONITOR: RefCell<Option<Retained<AnyObject>>> = const { RefCell::new(None) };
    }

    fn stop() {
        if let Some(monitor) = MONITOR.take() {
            // SAFETY: 由 addLocalMonitor… 返回，且取出后不会再次移除。
            let _: () = unsafe { msg_send![class!(NSEvent), removeMonitor: &*monitor] };
        }
    }

    fn mouse_location() -> NSPoint {
        // SAFETY: 无参数的类方法，返回屏幕坐标。
        unsafe { msg_send![class!(NSEvent), mouseLocation] }
    }

    /// 鼠标所在屏幕去掉菜单栏后的顶边。
    fn max_top(at: NSPoint) -> Option<f64> {
        // SAFETY: 在主线程调用；下标在 count 范围内。
        unsafe {
            let screens: Option<Retained<AnyObject>> = msg_send![class!(NSScreen), screens];
            let screens = screens?;
            let count: usize = msg_send![&*screens, count];
            for i in 0..count {
                let screen: Retained<AnyObject> = msg_send![&*screens, objectAtIndex: i];
                let f: NSRect = msg_send![&*screen, frame];
                let (right, top) = (f.origin.x + f.size.width, f.origin.y + f.size.height);
                if at.x >= f.origin.x && at.x <= right && at.y >= f.origin.y && at.y <= top {
                    let v: NSRect = msg_send![&*screen, visibleFrame];
                    return Some(v.origin.y + v.size.height);
                }
            }
        }
        None
    }

    pub fn start() {
        stop();
        // SAFETY: GPUI 在主线程同步派发鼠标事件，此时 currentEvent 就是触发它的原生事件。
        let (window, frame) = unsafe {
            let app: Retained<AnyObject> = msg_send![class!(NSApplication), sharedApplication];
            let event: Option<Retained<AnyObject>> = msg_send![&*app, currentEvent];
            let Some(event) = event else { return };
            let kind: usize = msg_send![&*event, type];
            if kind != LEFT_DOWN {
                return;
            }
            let window: Option<Retained<AnyObject>> = msg_send![&*event, window];
            let Some(window) = window else { return };
            let style: usize = msg_send![&*window, styleMask];
            if style & FULL_SCREEN != 0 {
                return;
            }
            let frame: NSRect = msg_send![&*window, frame];
            (window, frame)
        };
        let from = mouse_location();

        // 拖动事件由这里消费，不再交给 GPUI：组件库的标题栏收到后会再调用一次系统的拖动。
        let handler = RcBlock::new(move |event: *mut AnyObject| -> *mut AnyObject {
            // SAFETY: 监视器的回调在主线程执行，`event` 在回调期间有效。
            let kind: usize = unsafe { msg_send![event, type] };
            if kind != LEFT_DRAGGED {
                stop();
                return event;
            }
            let to = mouse_location();
            let (x, y) = super::moved_origin(
                (frame.origin.x, frame.origin.y),
                (from.x, from.y),
                (to.x, to.y),
                frame.size.height,
                max_top(to),
            );
            // SAFETY: `window` 由闭包持有。
            let _: () = unsafe { msg_send![&*window, setFrameOrigin: NSPoint::new(x, y)] };
            std::ptr::null_mut()
        });
        let mask: u64 = (1 << LEFT_DOWN) | (1 << LEFT_UP) | (1 << LEFT_DRAGGED);
        // SAFETY: 回调的签名与 NSEvent *(^)(NSEvent *) 一致，系统会复制并持有它。
        let monitor: Option<Retained<AnyObject>> = unsafe {
            msg_send![class!(NSEvent), addLocalMonitorForEventsMatchingMask: mask, handler: &*handler]
        };
        MONITOR.set(monitor);
    }
}

#[cfg(test)]
mod tests {
    use super::moved_origin;

    #[test]
    fn follows_the_mouse() {
        assert_eq!(moved_origin((100., 200.), (150., 250.), (170., 220.), 400., Some(900.)), (120., 170.));
        assert_eq!(moved_origin((100., 200.), (150., 250.), (170., 990.), 400., None), (120., 940.));
    }

    #[test]
    fn stays_below_the_menu_bar() {
        assert_eq!(moved_origin((100., 200.), (150., 250.), (150., 890.), 400., Some(900.)), (100., 500.));
    }
}
