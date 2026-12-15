//! Liquid Glass under the workspace, on macOS 26 and later.
//!
//! Two panes of AppKit glass lie below gpui's view, one under the sidebar and
//! one under the workspace, with the desktop between them. gpui paints one
//! translucent fill over each, the sidebar's the denser.

#[cfg(target_os = "macos")]
mod mac {
    use gpui::Window;

    use objc2::MainThreadMarker;
    use objc2::rc::Retained;
    use objc2::runtime::AnyClass;
    use objc2_app_kit::{
        NSAutoresizingMaskOptions, NSGlassEffectView, NSGlassEffectViewStyle, NSView,
        NSWindowOrderingMode,
    };
    use objc2_foundation::{NSPoint, NSRect, NSSize};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    /// The glass shades what is around it, and the window cuts that shade off
    /// in a straight line. The holder cuts it along the pane.
    struct Pane {
        holder: Retained<NSView>,
        glass: Retained<NSGlassEffectView>,
    }

    pub(crate) struct Glass {
        rail: Pane,
        work: Pane,
        // 1205b:rail: сдвиг панелей внутрь выросшего окна
        inset: (f32, f32),
        /// 1205c:rail3: на сколько поднят верх панели терминала (панели склеены)
        lift: f32,
        laid: (NSRect, Option<f32>, f32, (f32, f32), f32),
    }

    /// The class is new in macOS 26. Tests draw no window to lay it under.
    pub(crate) fn available() -> bool {
        !cfg!(test) && AnyClass::get(c"NSGlassEffectView").is_some()
    }

    /// Whether the system asks for less motion.
    pub(crate) fn reduce_motion() -> bool {
        !cfg!(test)
            && objc2_app_kit::NSWorkspace::sharedWorkspace()
                .accessibilityDisplayShouldReduceMotion()
    }

    /// The system's light line along the top of the title bar, which would run
    /// across the gap between the panes.
    fn hide_decoration(view: &NSView) {
        for sub in view.subviews().iter() {
            // AppKit may have put a class of its own before the name.
            let name = sub.class().name().to_string_lossy();
            if name.ends_with("TitlebarDecorationView") {
                sub.setHidden(true);
            } else if name.ends_with("NSTitlebarContainerView") {
                hide_decoration(&sub);
            }
        }
    }

    impl Glass {
        fn new(window: &Window) -> Option<Self> {
            let mtm = MainThreadMarker::new()?;
            let handle = HasWindowHandle::window_handle(window).ok()?;
            let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
                return None;
            };
            // SAFETY: gpui's own view, alive for as long as its window is.
            let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
            // SAFETY: read on the main thread, as `mtm` shows.
            let host = unsafe { view.superview() }?;
            let [rail, work] = [0, 1].map(|_| {
                let holder = NSView::new(mtm);
                holder.setWantsLayer(true);
                holder.setClipsToBounds(true);
                let glass = NSGlassEffectView::new(mtm);
                glass.setStyle(NSGlassEffectViewStyle::Regular);
                glass.setAutoresizingMask(
                    NSAutoresizingMaskOptions::ViewWidthSizable
                        | NSAutoresizingMaskOptions::ViewHeightSizable,
                );
                holder.addSubview(&glass);
                host.addSubview_positioned_relativeTo(&holder, NSWindowOrderingMode::Below, None);
                Pane { holder, glass }
            });
            rail.holder
                .setAutoresizingMask(NSAutoresizingMaskOptions::ViewHeightSizable);
            work.holder.setAutoresizingMask(
                NSAutoresizingMaskOptions::ViewWidthSizable
                    | NSAutoresizingMaskOptions::ViewHeightSizable,
            );
            // The system's own shade under the title bar shows on glass as a band.
            if let Some(window) = host.window() {
                // SAFETY: NSTitlebarSeparatorStyleNone, on a window that is up.
                unsafe { objc2::msg_send![&*window, setTitlebarSeparatorStyle: 1isize] }
                // Its shadow draws a rim along the window, not along the panes.
                window.setHasShadow(false);
            }
            Some(Self {
                rail,
                work,
                inset: (0., 0.),
                lift: 0.,
                laid: (NSRect::ZERO, None, -1., (0., 0.), 0.),
            })
        }

        /// The sidebar is `rail` wide; without one the workspace has it all.
        fn lay(&mut self, rail: Option<f32>, gap: f32) {
            // SAFETY: on the main thread, where the views were made.
            let Some(host) = (unsafe { self.work.holder.superview() }) else {
                return;
            };
            let whole = host.bounds();
            if self.laid == (whole, rail, gap, self.inset, self.lift) {
                return;
            }
            self.laid = (whole, rail, gap, self.inset, self.lift);
            // 1205b:rail: панели внутри выросшего окна
            let (ix, iy, lift) = (self.inset.0 as f64, self.inset.1 as f64, self.lift as f64);
            let flipped = host.isFlipped();
            let all = NSRect::new(
                NSPoint::new(whole.origin.x + ix, whole.origin.y + if flipped { iy } else { 0. }),
                NSSize::new((whole.size.width - ix).max(0.), (whole.size.height - iy).max(0.)),
            );
            // SAFETY: as above. Full screen makes the title bar anew.
            if let Some(frame) = unsafe { host.superview() } {
                hide_decoration(&frame);
            }
            let radius = super::pane_radius(gap).into();
            let width = rail.unwrap_or(0.) as f64;
            let left = rail.map_or(0., |w| (w + gap) as f64);
            self.rail.holder.setHidden(rail.is_none());
            let high = all.size.height;
            // 1205c:rail3: сайдбар растёт влево и вверх одним телом, терминал вверх, пока склеен
            let beside = [
                (-ix, if flipped { -iy } else { 0. }, width + ix, high + iy),
                (left, if flipped { -lift } else { 0. }, (all.size.width - left).max(0.), high + lift),
            ];
            // 1205b:rail: в раскрытой раме карточка сайдбара скруглена меньше рамы
            let side = crate::ui::rail::card_radius(radius as f32, (ix as f32) / crate::ui::rail::GROW_X);
            // 1205d:app — без зазора (новый вид) панели — одно окно: скруглены только внешние углы
            let one = gap == 0. && ix > 0.;
            for ((pane, (x, y, w, h)), outer) in [&self.rail, &self.work].into_iter().zip(beside).zip([5usize, 10]) {
                let radius = if ix > 0. { side.into() } else { radius }; // 1205d:rail: обе карточки одного скругления
                pane.glass.setCornerRadius(if one { 0.0.into() } else { radius });
                // SAFETY: the holder asked for a layer, and these are its own.
                unsafe {
                    let layer: *mut objc2::runtime::AnyObject =
                        objc2::msg_send![&*pane.holder, layer];
                    if !layer.is_null() {
                        let _: () = objc2::msg_send![layer, setCornerRadius: radius];
                        let _: () = objc2::msg_send![layer, setMasksToBounds: true];
                        // CACornerMask: 5 — левые углы, 10 — правые, 15 — все
                        let _: () = objc2::msg_send![layer, setMaskedCorners: if one { outer } else { 15usize }];
                    }
                }
                pane.holder.setFrame(NSRect::new(
                    NSPoint::new(all.origin.x + x, all.origin.y + y),
                    NSSize::new(w, h),
                ));
                pane.glass.setFrame(pane.holder.bounds());
            }
        }
    }

    impl Drop for Glass {
        fn drop(&mut self) {
            if let Some(window) = self.work.holder.window() {
                window.setHasShadow(true);
            }
            self.rail.holder.removeFromSuperview();
            self.work.holder.removeFromSuperview();
        }
    }

    /// 1205b:rail: на сколько окно выросло влево и вверх и насколько поднят терминал.
    pub(crate) fn set_inset(glass: &mut Option<Glass>, inset: (f32, f32), lift: f32) {
        if let Some(glass) = glass {
            glass.inset = inset;
            glass.lift = lift;
        }
    }

    pub(crate) fn sync(
        glass: &mut Option<Glass>,
        wanted: bool,
        rail: Option<f32>,
        gap: f32,
        window: &Window,
    ) {
        if !wanted {
            *glass = None;
            return;
        }
        if glass.is_none() {
            *glass = Glass::new(window);
        }
        if let Some(glass) = glass {
            glass.lay(rail, gap);
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod mac {
    pub(crate) struct Glass;

    pub(crate) fn available() -> bool {
        false
    }

    pub(crate) fn reduce_motion() -> bool {
        false
    }

    pub(crate) fn sync(_: &mut Option<Glass>, _: bool, _: Option<f32>, _: f32, _: &gpui::Window) {}

    pub(crate) fn set_inset(_: &mut Option<Glass>, _: (f32, f32), _: f32) {}
}

pub(crate) use mac::{Glass, available, reduce_motion, set_inset, sync};

/// The clear strip between the sidebar and the workspace.
pub(crate) fn gap(window: &gpui::Window, cx: &gpui::App) -> f32 {
    // 1205d:app — в новом виде окно одно: без зазора и скруглённых панелей внутри
    match crate::ui::theme::glass_wanted(cx) && !window.is_fullscreen() && !crate::ui::chats::proto(cx) {
        // 1205c:rail3: зазор между панелями в раме тот же, что без неё
        true => 1.,
        false => 0.,
    }
}

/// A pane's corners: square where there is no gap to see them from.
pub(crate) fn pane_radius(gap: f32) -> f32 {
    if gap > 0. { 24. } else { 0. }
}

/// The light edge of a pane.
pub(crate) fn edge(window: &gpui::Window, cx: &gpui::App) -> gpui::Hsla {
    use gpui_component::ActiveTheme as _;
    let full = match cx.theme().mode.is_dark() {
        true => 0.4,
        false => 1.,
    };
    gpui::white().opacity(full * (0.25 + 0.2 * crate::ui::theme::focus_level(window, cx)))
}
