//! The sidebar and the workspace as windows that hold on to each other.
//!
//! Together they are one window. Taking the sidebar by its top and shaking it,
//! or moving it with Option held, makes it a window of its own. Brought near
//! the workspace's left edge it sticks; let go of there, the two are one again.

use std::time::{Duration, Instant};

use gpui::{AnyWindowHandle, Bounds, Context, Pixels, Point, Window, point, px, size};

use crate::ui::app::Tty7App;

/// How near the edges must come to stick, and how far to be able to again.
const REACH: f32 = 14.;
const REARM: f32 = 40.;
/// How far the sidebar jumps as it lets go.
const POP: f32 = 22.;
/// The spring runs this long, then the last of it is folded away; the callers
/// wait for it and then change the windows' frames, so it must stand on its mark.
const GLIDE: Duration = Duration::from_millis(320);
/// The spring's response, and the hand's speed from which a throw overshoots a little.
const RESPONSE: f32 = 0.35;
const FLING: f32 = 900.;
const MAX_FLING: f32 = 2500.;
const OVERSHOOT: f32 = 8.;
/// Longer than anything in the sidebar takes to appear.
const HUSH: Duration = Duration::from_millis(500);
const MIN_WORK: f32 = 420.;

/// How far from its mark a spring that started `d` away, at `v` px/s, is at `t`
/// seconds. Closed form, so it does not depend on the frame rate.
fn spring(d: f32, v: f32, z: f32, t: f32) -> f32 {
    let w = std::f32::consts::TAU / RESPONSE;
    let c = v + z * w * d;
    let decay = (-z * w * t).exp();
    if z >= 1. {
        return (d + c * t) * decay;
    }
    let wd = w * (1. - z * z).sqrt();
    (d * (wd * t).cos() + c / wd * (wd * t).sin()) * decay
}

/// The spring over the glide: what it has left at the end is folded away
/// smoothly, it goes no further past the mark than `OVERSHOOT`, and it ends on it.
fn lag(d: f32, v: f32, z: f32, t: f32) -> f32 {
    let end = GLIDE.as_secs_f32();
    if t >= end {
        return 0.;
    }
    let e = spring(d, v, z, t) - spring(d, v, z, end) * (t / end).powi(3);
    e.clamp(d.min(0.) - OVERSHOOT, d.max(0.) + OVERSHOOT)
}

/// The hand's speed from its last two moves, kept within what a throw may be.
fn hand(old: (f32, f32), step: (f32, f32), dt: f32) -> (f32, f32) {
    let v = if dt > 0.1 { (0., 0.) } else { (step.0 / dt, step.1 / dt) };
    let (x, y) = ((old.0 + v.0) / 2., (old.1 + v.1) / 2.);
    let k = (MAX_FLING / x.hypot(y)).min(1.);
    (x * k, y * k)
}

/// How far the sidebar is from its place beside the workspace, or `None`
/// when the two are not side by side at all.
fn off(rail: Bounds<Pixels>, work: Bounds<Pixels>, gap: f32) -> Option<f32> {
    let shared = rail.bottom().min(work.bottom()) - rail.top().max(work.top());
    (shared >= px(60.)).then(|| (work.left() - px(gap) - rail.right()).abs().as_f32())
}

/// The one window the two make, within `room`'s sides.
fn joined(
    rail: Bounds<Pixels>,
    work: Bounds<Pixels>,
    gap: f32,
    room: Bounds<Pixels>,
) -> Bounds<Pixels> {
    let beside = rail.size.width + px(gap);
    let left = work.left().max(room.left() + beside);
    let width = work.size.width.min(room.right() - left).max(px(MIN_WORK));
    Bounds::new(
        point(left - beside, work.top()),
        size(width + beside, work.size.height),
    )
}

/// Tells a shake from a move: a few quick turns, each after a real stroke.
#[derive(Default)]
struct Shake {
    /// The furthest point of the stroke under way, and its direction.
    far: Option<f32>,
    way: f32,
    turns: Vec<Instant>,
}

const STROKE: f32 = 10.;
const TURNS: usize = 3;
const WITHIN: Duration = Duration::from_millis(900);

impl Shake {
    fn feed(&mut self, x: f32, now: Instant) -> bool {
        let far = *self.far.get_or_insert(x);
        let d = x - far;
        if self.way != 0. && d * self.way >= 0. {
            self.far = Some(x);
        } else if d.abs() >= STROKE {
            if self.way != 0. {
                self.turns.push(now);
            }
            self.way = d.signum();
            self.far = Some(x);
        }
        self.turns.retain(|t| now.duration_since(*t) <= WITHIN);
        self.turns.len() >= TURNS
    }
}

struct Drag {
    from: Point<Pixels>,
    /// Where the window being carried was at `from`.
    origin: Point<Pixels>,
    /// It is the sidebar's own window.
    rail: bool,
    begun: bool,
    shake: Shake,
    /// The hand's speed in px/s, and where and when it was last seen.
    vel: (f32, f32),
    seen: Option<(Point<Pixels>, Instant)>,
}

#[derive(Default)]
pub(crate) struct Panes {
    /// The workspace's window, while the sidebar has one of its own.
    home: Option<AnyWindowHandle>,
    /// The sidebar is drawn in its own window, not in the workspace's.
    out: bool,
    /// One window is becoming two, or two one.
    busy: bool,
    drag: Option<Drag>,
    /// The magnet may catch.
    armed: bool,
    /// The sidebar sticks to the workspace, still in the hand.
    stuck: bool,
    /// The pane in front, which only the workspace's window can tell.
    pub(crate) front: Option<u64>,
    /// When the sidebar last went from one window to the other.
    moved: Option<Instant>,
    #[cfg(target_os = "macos")]
    rail: Option<mac::Rail>,
}

impl Panes {
    pub(crate) fn home(&self) -> Option<AnyWindowHandle> {
        self.home
    }

    pub(crate) fn out(&self) -> bool {
        self.out
    }

    /// The sidebar is only drawn anew, so nothing in it has come or gone.
    pub(crate) fn moved_house(&self) -> bool {
        self.moved.is_some_and(|t| t.elapsed() < HUSH)
    }

    /// There are two windows, or about to be, or only just not.
    pub(crate) fn two(&self) -> bool {
        self.home.is_some()
    }
}

impl Tty7App {
    /// Whether what was asked for in the sidebar's own window goes on in the
    /// workspace's, where the panes are.
    pub(crate) fn sent_home(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> bool {
        let Some(home) = self
            .panes
            .home
            .filter(|h| self.panes.out && *h != window.window_handle())
        else {
            return false;
        };
        let app = cx.entity();
        cx.defer(move |cx| {
            let _ = home.update(cx, |_, window, cx| {
                window.activate_window();
                app.update(cx, |this, cx| f(this, window, cx));
            });
        });
        true
    }
}

#[cfg(target_os = "macos")]
pub(crate) mod mac {
    use super::*;
    use gpui::{
        AppContext as _, DispatchPhase, Entity, InteractiveElement as _, IntoElement, MouseButton,
        ParentElement as _, Render, Styled as _, Subscription, WeakEntity, WindowBounds,
        WindowOptions,
    };
    use gpui_component::{ActiveTheme as _, TitleBar};
    use objc2::MainThreadMarker;
    use objc2::rc::Retained;
    use objc2_app_kit::{
        NSEvent, NSEventModifierFlags, NSScreen, NSWindow, NSWindowButton, NSWindowStyleMask,
    };
    use objc2_foundation::{NSPoint, NSRect, NSSize};

    use crate::ui::app::TITLE_BAR_HEIGHT;
    use crate::ui::miniature::native;

    const FRAME: Duration = Duration::from_millis(8);
    const LOOK: Duration = Duration::from_millis(60);
    /// Until a frame of another size, still on its way, has been shown.
    const FLIGHT: Duration = Duration::from_millis(50);
    /// Until a new window has drawn itself.
    const DRAWN: Duration = Duration::from_millis(140);

    pub(super) struct Rail {
        handle: AnyWindowHandle,
        win: Retained<NSWindow>,
        home: Retained<NSWindow>,
        /// Which of the rail's glides is the one to finish.
        glide: u64,
        /// The chat's window it sticks to, rather than to the workspace's.
        on: Option<Retained<NSWindow>>,
        /// It holds on to that window, and the two move as one.
        held: bool,
        /// Where the chats' windows were, to tell one that was moved.
        were: Vec<(Retained<NSWindow>, Bounds<Pixels>)>,
    }

    impl Rail {
        fn let_go(&mut self) {
            if let Some(on) = self.on.take().filter(|_| self.held) {
                on.removeChildWindow(&self.win);
            }
            self.held = false;
        }

        /// Its place beside a window.
        fn beside(&self, b: Bounds<Pixels>, gap: f32) -> Bounds<Pixels> {
            let width = from_native(self.win.frame()).size.width;
            Bounds::new(
                point(b.left() - px(gap) - width, b.top()),
                size(width, b.size.height),
            )
        }
    }

    fn screen_top() -> f64 {
        MainThreadMarker::new()
            .and_then(|mtm| NSScreen::screens(mtm).firstObject())
            .map_or(0., |s| s.frame().size.height)
    }

    pub(crate) fn from_native(r: NSRect) -> Bounds<Pixels> {
        let y = screen_top() - r.origin.y - r.size.height;
        Bounds::new(
            point(px(r.origin.x as f32), px(y as f32)),
            size(px(r.size.width as f32), px(r.size.height as f32)),
        )
    }

    pub(crate) fn to_native(b: Bounds<Pixels>) -> NSRect {
        let h = b.size.height.as_f32() as f64;
        NSRect::new(
            NSPoint::new(
                b.left().as_f32() as f64,
                screen_top() - b.top().as_f32() as f64 - h,
            ),
            NSSize::new(b.size.width.as_f32() as f64, h),
        )
    }

    pub(crate) fn mouse() -> Point<Pixels> {
        let p = NSEvent::mouseLocation();
        point(px(p.x as f32), px((screen_top() - p.y) as f32))
    }

    pub(crate) fn pressed() -> bool {
        NSEvent::pressedMouseButtons() & 1 != 0
    }

    /// Option turns the magnet off for as long as it is held.
    fn loose() -> bool {
        NSEvent::modifierFlags_class().contains(NSEventModifierFlags::Option)
    }

    pub(crate) fn room(w: &NSWindow) -> Bounds<Pixels> {
        w.screen()
            .map_or(from_native(w.frame()), |s| from_native(s.visibleFrame()))
    }

    pub(crate) fn on_a_screen(b: Bounds<Pixels>) -> bool {
        MainThreadMarker::new().is_none_or(|mtm| {
            NSScreen::screens(mtm)
                .iter()
                .any(|s| from_native(s.visibleFrame()).intersects(&b))
        })
    }

    pub(crate) fn put(w: &NSWindow, at: Point<Pixels>) {
        let b = Bounds::new(at, from_native(w.frame()).size);
        w.setFrameOrigin(to_native(b).origin);
    }

    /// Takes a window away. What gpui thinks was last drawn there it would
    /// think is nowhere, so all of that goes back to the workspace's window.
    pub(crate) fn drop_window(
        gone: AnyWindowHandle,
        home: AnyWindowHandle,
        app: &WeakEntity<Tty7App>,
        cx: &mut gpui::App,
    ) {
        let _ = gone.update(cx, |_, window, _| window.remove_window());
        let _ = home.update(cx, |_, window, cx| {
            app.update(cx, |this, cx| {
                cx.defer_in(window, |_, _, _| {});
                for tab in 0..this.tabs.len() {
                    if this.tab_floats(tab) {
                        continue;
                    }
                    for view in this.tabs[tab].pane.terminals() {
                        view.update(cx, |_, cx| cx.defer_in(window, |_, _, _| {}));
                    }
                    this.settle_leaves(tab, window, cx);
                }
            })
        });
    }

    impl Tty7App {
        /// Notes which pane is in front, for the sidebar's window.
        pub(crate) fn tend_panes(&mut self, window: &Window, cx: &mut Context<Self>) {
            if !self.panes.out || self.floats.last.is_some() {
                return;
            }
            self.panes.front = self
                .tabs
                .get(self.active)
                .and_then(|t| t.pane.focused_or_first(window, cx))
                .map(|leaf| leaf.read(cx).pane_id);
        }

        fn drop_rail(&mut self, cx: &mut Context<Self>) {
            let home = self.panes.home;
            if let (Some(mut rail), Some(home)) = (std::mem::take(&mut self.panes).rail, home) {
                rail.let_go();
                let app = cx.weak_entity();
                cx.defer(move |cx| drop_window(rail.handle, home, &app, cx));
            }
        }

        /// Takes the presses on the sidebar's top before anything under them.
        pub(crate) fn pane_grip(
            &self,
            rail: f32,
            gap: f32,
            cx: &mut Context<Self>,
        ) -> gpui::AnyElement {
            let app = cx.entity().downgrade();
            gpui::canvas(
                |_, _, _| {},
                move |_, _, window, _| {
                    let (press, carry, drop) = (app.clone(), app.clone(), app.clone());
                    window.on_mouse_event(move |ev: &gpui::MouseDownEvent, phase, window, cx| {
                        if phase == DispatchPhase::Capture
                            && ev.button == MouseButton::Left
                            && ev.click_count == 1
                            && ev.position.x < px(rail)
                            && ev.position.y < px(TITLE_BAR_HEIGHT)
                        {
                            let _ = press.update(cx, |this, _| this.grab_pane(window));
                        }
                    });
                    window.on_mouse_event(move |_: &gpui::MouseMoveEvent, phase, window, cx| {
                        if phase == DispatchPhase::Capture
                            && carry
                                .update(cx, |this, cx| {
                                    this.pull_chat(window, cx)
                                        || this.carry_pane(gap, rail, window, cx)
                                })
                                .unwrap_or(false)
                        {
                            cx.stop_propagation();
                        }
                    });
                    window.on_mouse_event(move |_: &gpui::MouseUpEvent, phase, _, cx| {
                        if phase == DispatchPhase::Capture {
                            let _ = drop.update(cx, |this, cx| this.drop_pane_held(gap, cx));
                        }
                    });
                },
            )
            .absolute()
            .size_full()
            .into_any_element()
        }

        pub(super) fn grab_pane(&mut self, window: &Window) {
            let Some(w) = native(window) else { return };
            if self.panes.busy {
                return;
            }
            self.panes.drag = Some(Drag {
                from: mouse(),
                origin: from_native(w.frame()).origin,
                rail: self.panes.out,
                begun: false,
                shake: Shake::default(),
                vel: (0., 0.),
                seen: None,
            });
        }

        /// Whether the pointer is carrying a window, and so nothing else.
        pub(super) fn carry_pane(
            &mut self,
            gap: f32,
            width: f32,
            window: &Window,
            cx: &mut Context<Self>,
        ) -> bool {
            if self.panes.drag.is_some() && !pressed() {
                self.drop_pane_held(gap, cx);
                return false;
            }
            let chats = self.float_windows();
            let Panes {
                drag: Some(drag),
                busy,
                rail,
                armed,
                stuck,
                ..
            } = &mut self.panes
            else {
                return false;
            };
            if *busy {
                return true;
            }
            let at = mouse();
            let d = at - drag.from;
            if !drag.begun && d.x.abs().max(d.y.abs()) < px(4.) {
                return true;
            }
            drag.begun = true;
            let now = Instant::now();
            let tick = Duration::from_millis(4);
            if let Some((was, when)) = drag.seen.filter(|s| now.duration_since(s.1) > tick) {
                let step = ((at.x - was.x).as_f32(), (at.y - was.y).as_f32());
                drag.vel = hand(drag.vel, step, now.duration_since(when).as_secs_f32());
            }
            if drag.seen.is_none_or(|s| now.duration_since(s.1) > tick) {
                drag.seen = Some((at, now));
            }
            let vel = drag.vel;
            let mut to = drag.origin + d;
            if let Some(rail) = rail.as_mut().filter(|r| drag.rail && r.held)
                && let Some(on) = rail.on.clone()
            {
                if drag.shake.feed(at.x.as_f32(), Instant::now()) || loose() {
                    rail.let_go();
                    *armed = false;
                    drag.from = at;
                    drag.origin = from_native(rail.win.frame()).origin;
                    drag.shake = Shake::default();
                } else {
                    let by = to - from_native(rail.win.frame()).origin;
                    let to = from_native(on.frame()).origin + by;
                    cx.spawn(async move |_, _| put(&on, to)).detach();
                }
                return true;
            }
            let Some(rail) = rail.as_mut().filter(|_| drag.rail) else {
                if drag.shake.feed(at.x.as_f32(), Instant::now()) || loose() {
                    self.part(gap, width, window, cx);
                } else if let Some(w) = native(window) {
                    cx.spawn(async move |_, _| put(&w, to)).detach();
                }
                return true;
            };
            let w = rail.win.clone();
            let room = room(&w);
            to.y = to.y.clamp(
                room.top(),
                (room.bottom() - px(TITLE_BAR_HEIGHT)).max(room.top()),
            );
            let free = Bounds::new(to, from_native(w.frame()).size);
            // The nearest window here it could hold on to.
            let near = std::iter::once(rail.home.clone())
                .chain(chats)
                .filter(|n| n.isOnActiveSpace() && n.isVisible())
                .filter_map(|n| Some((off(free, from_native(n.frame()), gap)?, n)))
                .min_by(|a, b| a.0.total_cmp(&b.0));
            *armed |= near.as_ref().is_none_or(|n| n.0 > REARM);
            let hold = near.filter(|n| !loose() && *armed && n.0 < REACH);
            rail.glide += 1;
            match (hold, *stuck) {
                (Some(_), true) => {}
                (Some((_, on)), false) => {
                    let to = rail.beside(from_native(on.frame()), gap).origin;
                    rail.on = (on != rail.home).then_some(on);
                    self.panes.stuck = true;
                    self.glide_rail(to, vel, cx);
                }
                // Out of the magnet's hold it is under the pointer at once.
                _ => {
                    *stuck = false;
                    rail.on = None;
                    cx.spawn(async move |_, _| put(&w, to)).detach();
                }
            }
            true
        }

        pub(super) fn drop_pane_held(&mut self, gap: f32, cx: &mut Context<Self>) {
            if self.panes.busy || self.panes.drag.take().is_none() {
                return;
            }
            if std::mem::take(&mut self.panes.stuck) {
                match self.panes.rail.as_ref().is_some_and(|r| r.on.is_some()) {
                    true => self.hold_on(gap, cx),
                    false => self.join(gap, cx),
                }
            }
        }

        /// Has the sidebar hold on to the chat's window it sticks to.
        fn hold_on(&mut self, gap: f32, cx: &mut Context<Self>) {
            let Some(rail) = &self.panes.rail else { return };
            let Some(on) = rail.on.clone() else { return };
            let to = rail.beside(from_native(on.frame()), gap);
            self.glide_rail(to.origin, (0., 0.), cx);
            let n = self.panes.rail.as_ref().map(|r| r.glide);
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(GLIDE + FLIGHT).await;
                let _ = this.update(cx, |this, _| {
                    let Some(rail) = &mut this.panes.rail else { return };
                    // Taken away again meanwhile, or the window is gone.
                    if Some(rail.glide) != n || rail.on.as_ref() != Some(&on) {
                        return;
                    }
                    let to = rail.beside(from_native(on.frame()), gap);
                    rail.win.setFrame_display(to_native(to), true);
                    // SAFETY: both are up, and neither holds the other yet.
                    unsafe {
                        on.addChildWindow_ordered(
                            &rail.win,
                            objc2_app_kit::NSWindowOrderingMode::Above,
                        )
                    };
                    rail.held = true;
                });
            })
            .detach();
        }

        /// A chat's window is closing: the sidebar stays where it is.
        pub(crate) fn leave_window(&mut self, win: &NSWindow) {
            if let Some(rail) = &mut self.panes.rail {
                if rail.on.as_deref().is_some_and(|on| std::ptr::eq(on, win)) {
                    rail.let_go();
                    self.panes.stuck = false;
                }
                rail.were.retain(|(w, _)| !std::ptr::eq(&**w, win));
            }
        }

        /// Moves the sidebar's window there on a spring, off at the hand's speed.
        fn glide_rail(&mut self, to: Point<Pixels>, vel: (f32, f32), cx: &mut Context<Self>) {
            let Some(rail) = &mut self.panes.rail else {
                return;
            };
            rail.glide += 1;
            let (n, w) = (rail.glide, rail.win.clone());
            cx.spawn(async move |this, cx| {
                let (from, start) = (from_native(w.frame()).origin, Instant::now());
                let d = ((from.x - to.x).as_f32(), (from.y - to.y).as_f32());
                // A throw may overshoot a little, a slow hand lands softly.
                let z = if vel.0.hypot(vel.1) > FLING { 0.82 } else { 1. };
                loop {
                    let t = match crate::ui::glass::reduce_motion() {
                        true => GLIDE.as_secs_f32(),
                        false => start.elapsed().as_secs_f32(),
                    };
                    // While stuck, the hand's small moves do not stop it.
                    let mine = this
                        .read_with(cx, |this, _| {
                            this.panes.stuck
                                || this.panes.rail.as_ref().is_some_and(|r| r.glide == n)
                        })
                        .unwrap_or(false);
                    if !mine {
                        return;
                    }
                    let (mut x, y) = (lag(d.0, vel.0, z, t), lag(d.1, vel.1, z, t));
                    // The sidebar is left of its mark, and never over what is right of it.
                    if d.0 <= 0. {
                        x = x.min(0.);
                    }
                    put(&w, point(to.x + px(x), to.y + px(y)));
                    if t >= GLIDE.as_secs_f32() {
                        return;
                    }
                    cx.background_executor().timer(FRAME).await;
                }
            })
            .detach();
        }

        /// Makes the sidebar a window of its own, where it is.
        fn part(&mut self, gap: f32, width: f32, window: &Window, cx: &mut Context<Self>) {
            let Some(home) = native(window) else { return };
            let handle = window.window_handle();
            let all = from_native(home.frame());
            let beside = px(width + gap);
            let at = Bounds::new(all.origin, size(px(width), all.size.height));
            let work = Bounds::new(
                point(all.left() + beside, all.top()),
                size(all.size.width - beside, all.size.height),
            );
            let jump = match loose() {
                true => px(0.),
                false => px(POP).min(all.left() - room(&home).left()).max(px(0.)),
            };
            self.panes.busy = true;
            self.panes.home = Some(handle);
            self.panes.moved = Some(Instant::now());
            cx.spawn(async move |this, cx| {
                let opened = cx.update(|cx| open(&this, at, gap, cx));
                let Some((rail, win)) = opened else {
                    let _ = this.update(cx, |this, _| this.panes = Panes::default());
                    return;
                };
                cx.background_executor().timer(DRAWN).await;
                let ok = this.update(cx, |this, cx| {
                    this.panes.rail = Some(Rail {
                        handle: rail,
                        win,
                        home: home.clone(),
                        glide: 0,
                        on: None,
                        held: false,
                        were: Vec::new(),
                    });
                    this.panes.out = true;
                    this.panes.moved = Some(Instant::now());
                    this.panes.armed = false;
                    cx.notify();
                });
                if ok.is_err() {
                    let _ = rail.update(cx, |_, window, _| window.remove_window());
                    return;
                }
                home.setFrame_display(to_native(work), true);
                let _ = this.update(cx, |this, cx| {
                    this.panes.busy = false;
                    let to = point(at.left() - jump, at.top());
                    if let Some(drag) = &mut this.panes.drag {
                        drag.rail = true;
                        drag.from = mouse();
                        drag.origin = to;
                    }
                    this.glide_rail(to, (0., 0.), cx);
                    this.watch_home(gap, cx);
                    cx.notify();
                });
            })
            .detach();
        }

        /// Makes one window of the two.
        fn join(&mut self, gap: f32, cx: &mut Context<Self>) {
            let Some(rail) = &mut self.panes.rail else { return };
            rail.let_go();
            let (win, home, handle) = (rail.win.clone(), rail.home.clone(), rail.handle);
            let all = joined(
                from_native(win.frame()),
                from_native(home.frame()),
                gap,
                room(&home),
            );
            let back = self.panes.home;
            self.panes.busy = true;
            self.panes.drag = None;
            self.glide_rail(all.origin, (0., 0.), cx);
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(GLIDE + FLIGHT).await;
                let up = this.update(cx, |this, cx| {
                    let up = this.panes.out;
                    this.panes.out = false;
                    this.panes.moved = Some(Instant::now());
                    cx.notify();
                    up
                });
                // The sidebar was hidden meanwhile.
                if up.ok() != Some(true) {
                    return;
                }
                home.setFrame_display(to_native(all), true);
                cx.background_executor().timer(DRAWN).await;
                if let Some(back) = back {
                    cx.update(|cx| drop_window(handle, back, &this, cx));
                }
                let _ = this.update(cx, |this, cx| {
                    this.panes = Panes {
                        moved: Some(Instant::now()),
                        ..Default::default()
                    };
                    cx.notify();
                });
            })
            .detach();
        }

        /// The workspace, carried by its own title bar, sticks as well.
        fn watch_home(&mut self, gap: f32, cx: &mut Context<Self>) {
            let Some(home) = self.panes.rail.as_ref().map(|r| r.home.clone()) else {
                return;
            };
            cx.spawn(async move |this, cx| {
                let mut was = from_native(home.frame());
                let mut moved = false;
                loop {
                    cx.background_executor().timer(LOOK).await;
                    let up = this.update(cx, |this, cx| {
                        if !this.panes.out || this.panes.rail.is_none() {
                            return false;
                        }
                        // Hidden, or with no room for it. The workspace may be
                        // on another desktop, where it draws nothing.
                        let full = home.styleMask().contains(NSWindowStyleMask::FullScreen);
                        if !this.panes.busy && (full || !this.left_panel_open(cx)) {
                            this.drop_rail(cx);
                            cx.notify();
                            return false;
                        }
                        let chats = this.float_windows();
                        let Some(rail) = this.panes.rail.as_mut() else { return false };
                        // It keeps beside the window it holds, as that is resized.
                        if let Some(on) = rail.on.as_ref().filter(|_| rail.held) {
                            if !on.isMiniaturized() {
                                let to = rail.beside(from_native(on.frame()), gap);
                                if from_native(rail.win.frame()) != to {
                                    rail.win.setFrame_display(to_native(to), true);
                                }
                            }
                            was = from_native(home.frame());
                            return true;
                        }
                        // A chat's window carried to it sticks as well.
                        let now: Vec<_> = chats
                            .into_iter()
                            .map(|w| (from_native(w.frame()), w))
                            .map(|(b, w)| (w, b))
                            .collect();
                        let came = now.iter().find(|(w, b)| {
                            rail.were.iter().any(|(x, old)| {
                                x == w && old.origin != b.origin && old.size == b.size
                            }) && w.isOnActiveSpace()
                                && off(from_native(rail.win.frame()), *b, gap)
                                    .is_some_and(|d| d < REACH)
                        });
                        let came = came.map(|(w, _)| w.clone());
                        // Until the button is up, what was moved stays moved.
                        if !pressed() || rail.were.len() != now.len() {
                            rail.were = now;
                        }
                        if let Some(on) = came
                            && this.panes.drag.is_none()
                            && !this.panes.busy
                            && this.panes.armed
                            && !pressed()
                            && !loose()
                        {
                            if let Some(rail) = this.panes.rail.as_mut() {
                                rail.on = Some(on);
                            }
                            this.hold_on(gap, cx);
                            return true;
                        }
                        let Some(rail) = this.panes.rail.as_ref() else { return false };
                        let together = home.isOnActiveSpace() && rail.win.isOnActiveSpace();
                        let now = from_native(home.frame());
                        let off = off(from_native(rail.win.frame()), now, gap);
                        moved |= now.origin != was.origin && now.size == was.size;
                        was = now;
                        if this.panes.drag.is_none() && !this.panes.busy {
                            this.panes.armed |= off.is_none_or(|d| d > REARM);
                            if !pressed() && std::mem::take(&mut moved) {
                                let near = off.is_some_and(|d| d < REACH);
                                if near && together && this.panes.armed && !loose() {
                                    this.join(gap, cx);
                                }
                            }
                        }
                        true
                    });
                    if up.ok() != Some(true) {
                        return;
                    }
                }
            })
            .detach();
        }

        /// Leaves the sidebar's window when nothing in it wants the keys.
        fn keys_home(&self, window: &Window, cx: &mut Context<Self>) {
            let (Some(home), here) = (self.panes.home, window.window_handle()) else {
                return;
            };
            cx.spawn(async move |_, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(120))
                    .await;
                let wants = here.update(cx, |_, window, cx| {
                    !window.is_window_active() || window.focused(cx).is_some()
                });
                if wants.ok() == Some(false) {
                    let _ = home.update(cx, |_, window, _| window.activate_window());
                }
            })
            .detach();
        }
    }

    /// The sidebar, in a window that borrows the workspace's app to draw it.
    struct RailWindow {
        app: WeakEntity<Tty7App>,
        glass: Option<crate::ui::glass::Glass>,
        gap: f32,
        _observe: Subscription,
        _release: Subscription,
    }

    fn open(
        app: &WeakEntity<Tty7App>,
        at: Bounds<Pixels>,
        gap: f32,
        cx: &mut gpui::App,
    ) -> Option<(AnyWindowHandle, Retained<NSWindow>)> {
        let app = app.upgrade()?;
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(at)),
            focus: false,
            titlebar: Some(TitleBar::title_bar_options()),
            is_minimizable: false,
            window_background: crate::ui::theme::background_appearance(cx),
            window_min_size: Some(size(px(200.), px(260.))),
            ..Default::default()
        };
        let mut win = None;
        let handle = cx
            .open_window(options, |window, cx| {
                win = native(window);
                if let Some(w) = &win {
                    // It closes by going back, so it has no lights of its own.
                    for b in [
                        NSWindowButton::CloseButton,
                        NSWindowButton::MiniaturizeButton,
                        NSWindowButton::ZoomButton,
                    ] {
                        if let Some(b) = w.standardWindowButton(b) {
                            b.setHidden(true);
                        }
                    }
                    w.setFrame_display(to_native(at), false);
                }
                let view = cx.new(|cx| RailWindow::new(&app, gap, window, cx));
                cx.new(|cx| {
                    gpui_component::Root::new(view, window, cx).bg(gpui::transparent_black())
                })
            })
            .map_err(|e| log::error!("failed to open the sidebar's window: {e}"))
            .ok()?;
        Some((handle.into(), win?))
    }

    impl RailWindow {
        fn new(
            app: &Entity<Tty7App>,
            gap: f32,
            window: &mut Window,
            cx: &mut Context<Self>,
        ) -> Self {
            let weak = app.downgrade();
            window.on_window_should_close(cx, move |_, cx| {
                let _ = weak.update(cx, |this, cx| this.join(gap, cx));
                false
            });
            Self {
                app: app.downgrade(),
                glass: None,
                gap,
                _observe: cx.observe(app, |_, _, cx| cx.notify()),
                _release: cx
                    .observe_release_in(app, window, |_, _, window, _| window.remove_window()),
            }
        }
    }

    impl Render for RailWindow {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let cfg = cx.global::<crate::core::config::Config>();
            window.set_rem_size(px(cfg.ui_font_size));
            let wanted = crate::ui::theme::glass_wanted(cx);
            crate::ui::glass::sync(&mut self.glass, wanted, None, self.gap, window);
            let gap = self.gap;
            let width = window.viewport_size().width.as_f32();
            let drawn = self
                .app
                .update(cx, |this, cx| {
                    if this.panes.out {
                        this.sidebar_width.set(width);
                    }
                    let grip = this.pane_grip(width, gap, cx);
                    (grip, this.tab_sidebar(window, cx).into_any_element())
                })
                .ok();
            // gpui takes the window drawn last for the app's own. That has to
            // stay the workspace's, where its panes and its tasks are.
            let home = self.app.read_with(cx, |this, _| this.panes.home).ok();
            if let Some(home) = home.flatten() {
                cx.defer(move |cx| {
                    let _ = home.update(cx, |_, window, cx| window.draw(cx).clear());
                });
            }
            let app = self.app.clone();
            gpui::div()
                // The root's id, so that what is in it stays what it was.
                .id("tty7-root")
                .size_full()
                .relative()
                .text_color(cx.theme().foreground)
                .capture_any_mouse_up(move |_, window, cx| {
                    let _ = app.update(cx, |this, cx| {
                        this.keys_home(window, cx);
                        // A drag that ended here is finished in its render.
                        cx.notify();
                    });
                })
                .children(drawn.map(|(grip, sidebar)| {
                    gpui::div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .w(px(width))
                        .h(window.viewport_size().height)
                        .child(grip)
                        .child(sidebar)
                }))
                .children(gpui_component::Root::render_notification_layer(window, cx))
        }
    }
}

#[cfg(not(target_os = "macos"))]
impl Tty7App {
    pub(crate) fn tend_panes(&mut self, _: &Window, _: &mut Context<Self>) {}
    pub(crate) fn pane_grip(&self, _: f32, _: f32, _: &mut Context<Self>) -> gpui::AnyElement {
        gpui::IntoElement::into_any_element(gpui::div())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(w), px(h)))
    }

    #[test]
    fn a_shake_lets_go_and_a_move_does_not() {
        let start = Instant::now();
        let run = |xs: &[f32], step: u64| {
            let mut s = Shake::default();
            xs.iter()
                .enumerate()
                .any(|(i, x)| s.feed(*x, start + Duration::from_millis(step * i as u64)))
        };
        assert!(run(&[0., 30., 0., 30., 0.], 80));
        assert!(!run(&[0., 100., 300., 500., 480., 700.], 80), "a move");
        assert!(!run(&[0., 5., 0., 5., 0., 5., 0.], 20), "a tremble");
        assert!(!run(&[0., 30., 0., 30., 0.], 1000), "slow turns");
    }

    #[test]
    fn the_spring_lands_on_its_mark() {
        let end = GLIDE.as_secs_f32();
        for (d, v, z) in [(-300., 0., 1.), (-14., 2500., 0.82), (200., -2500., 0.82)] {
            assert_eq!(lag(d, v, z, 0.), d);
            assert_eq!(lag(d, v, z, end), 0.);
            for i in 0..=100 {
                let e = lag(d, v, z, end * i as f32 / 100.);
                assert!(e * d >= 0. || e.abs() <= OVERSHOOT, "{e}");
            }
        }
        let (x, y) = hand((0., 0.), (500., 0.), 0.01);
        assert_eq!((x, y), (2500., 0.));
    }

    #[test]
    fn near_edges_join_inside_the_screen() {
        let room = at(0., 30., 1400., 900.);
        let rail = at(90., 140., 272., 500.);
        let work = at(370., 100., 900., 700.);
        assert_eq!(off(rail, work, 1.), Some(7.));
        assert_eq!(joined(rail, work, 1., room), at(97., 100., 1173., 700.));
        // Not past the screen's edges.
        let wide = at(100., 100., 1300., 700.);
        assert_eq!(joined(rail, wide, 1., room), at(0., 100., 1400., 700.));
        assert_eq!(off(at(90., 900., 272., 500.), work, 1.), None);
    }
}
