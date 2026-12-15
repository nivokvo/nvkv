//! While an agent works on the user's screen, the window becomes a small clear
//! picture of itself in the corner. Only the picture shrinks: the terminal
//! keeps its size, so nothing is laid out again. A key, or coming back to the
//! app, brings it back at once.

#[cfg(target_os = "macos")]
mod mac {
    use std::cell::Cell;
    use std::rc::Rc;
    use std::time::{Duration, Instant};

    use gpui::{App, Window};
    use objc2::rc::Retained;
    use objc2_app_kit::{
        NSFloatingWindowLevel, NSNormalWindowLevel, NSView, NSWindow, NSWindowStyleMask,
    };
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    const SCALE: f64 = 0.34;
    const ALPHA: f64 = 0.8;
    const MARGIN: f64 = 16.;
    const GLIDE: Duration = Duration::from_millis(420);
    const FRAME: Duration = Duration::from_millis(8);
    const LOOK: Duration = Duration::from_millis(150);

    #[repr(C)]
    struct Transform([f64; 6]);

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGSMainConnectionID() -> i32;
        fn CGSSetWindowTransform(connection: i32, window: i32, t: Transform) -> i32;
    }

    pub(crate) fn native(window: &Window) -> Option<Retained<NSWindow>> {
        let handle = HasWindowHandle::window_handle(window).ok()?;
        let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
            return None;
        };
        // SAFETY: gpui's own view, alive for as long as its window is.
        unsafe { handle.ns_view.cast::<NSView>().as_ref() }.window()
    }

    fn windows(cx: &mut App) -> Vec<Retained<NSWindow>> {
        let handles = cx.windows();
        handles
            .into_iter()
            .filter_map(|h| h.update(cx, |_, window, _| native(window)).ok().flatten())
            .filter(|w| w.isVisible() && !w.styleMask().contains(NSWindowStyleMask::FullScreen))
            .collect()
    }

    /// `to` is 0 for the window itself and 1 for its picture.
    fn place(window: &NSWindow, to: f64) {
        let Some(screen) = window.screen() else {
            return;
        };
        let mtm = objc2::MainThreadMarker::from(window);
        let top = objc2_app_kit::NSScreen::screens(mtm)
            .firstObject()
            .map_or(0., |s| s.frame().size.height);
        let (f, room) = (window.frame(), screen.visibleFrame());
        let (x0, y0) = (f.origin.x, top - f.origin.y - f.size.height);
        let x1 = room.origin.x + room.size.width - f.size.width * SCALE - MARGIN;
        let y1 = top - room.origin.y - f.size.height * SCALE - MARGIN;
        let mix = |a: f64, b: f64| a + (b - a) * to;
        let (s, x, y) = (mix(1., SCALE), mix(x0, x1), mix(y0, y1));
        // SAFETY: our own window's number; the map goes from screen to window.
        unsafe {
            CGSSetWindowTransform(
                CGSMainConnectionID(),
                window.windowNumber() as i32,
                Transform([1. / s, 0., 0., 1. / s, -x / s, -y / s]),
            );
        }
        window.setAlphaValue(mix(1., ALPHA));
    }

    pub(super) fn ease(t: f64) -> f64 {
        let t = t.clamp(0., 1.);
        if t < 0.5 {
            4. * t * t * t
        } else {
            1. - (2. - 2. * t).powi(3) / 2.
        }
    }

    async fn glide(windows: &[Retained<NSWindow>], from: f64, to: f64, cx: &mut gpui::AsyncApp) {
        let start = Instant::now();
        let long = match crate::ui::glass::reduce_motion() {
            true => Duration::ZERO,
            false => GLIDE,
        };
        while start.elapsed() < long {
            let t = ease(start.elapsed().as_secs_f64() / long.as_secs_f64());
            windows
                .iter()
                .for_each(|w| place(w, from + (to - from) * t));
            cx.background_executor().timer(FRAME).await;
        }
        windows.iter().for_each(|w| place(w, to));
    }

    pub(crate) fn watch(cx: &mut App) {
        let pressed = Rc::new(Cell::new(false));
        let key = pressed.clone();
        cx.observe_keystrokes(move |_, _, _| key.set(true)).detach();
        cx.spawn(async move |cx| {
            let mut small: Vec<Retained<NSWindow>> = Vec::new();
            // Called back by the user: stay whole until the work is over.
            let mut dismissed = false;
            let mut was_active = true;
            loop {
                cx.background_executor().timer(LOOK).await;
                let busy = cx
                    .background_executor()
                    .spawn(async { tty7_core::core::agent_screen::busy() })
                    .await;
                let active = cx.update(|cx| cx.active_window().is_some());
                let back = pressed.take() || active && !was_active;
                was_active = active;
                dismissed = busy && (dismissed || back && !small.is_empty());
                let want = busy && !dismissed;
                if want && small.is_empty() {
                    small = cx.update(windows);
                    for w in &small {
                        w.setIgnoresMouseEvents(true);
                        w.setLevel(NSFloatingWindowLevel);
                    }
                    glide(&small, 0., 1., cx).await;
                } else if !want && !small.is_empty() {
                    let whole = std::mem::take(&mut small);
                    glide(&whole, 1., 0., cx).await;
                    for w in &whole {
                        w.setIgnoresMouseEvents(false);
                        w.setLevel(NSNormalWindowLevel);
                    }
                }
            }
        })
        .detach();
    }
}

#[cfg(target_os = "macos")]
pub(crate) use mac::{native, watch};

#[cfg(not(target_os = "macos"))]
pub(crate) fn watch(_: &mut gpui::App) {}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    #[test]
    fn the_glide_starts_and_lands_exactly() {
        assert_eq!(super::mac::ease(0.), 0.);
        assert_eq!(super::mac::ease(1.), 1.);
        assert_eq!(super::mac::ease(7.), 1.);
        assert!((super::mac::ease(0.5) - 0.5).abs() < 1e-9);
    }
}
