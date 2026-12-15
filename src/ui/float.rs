//! Chats in windows of their own.
//!
//! A chat pulled out of the sidebar is drawn in its own window from the same
//! tab: nothing in it restarts, and closing the window gives it back.

use gpui::{AnyWindowHandle, Bounds, Context, Pixels, Window, point, px, size};
use serde::{Deserialize, Serialize};
use tty7_core::core::machine::TabId;

use crate::ui::app::Tty7App;

/// A tab that has a window, and where that window is.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Place {
    tab: TabId,
    at: [f32; 4],
}

impl Place {
    fn new(tab: TabId, b: Bounds<Pixels>) -> Self {
        let at = [b.left(), b.top(), b.size.width, b.size.height].map(|p| p.as_f32());
        Self { tab, at }
    }

    fn bounds(&self) -> Bounds<Pixels> {
        let [x, y, w, h] = self.at;
        Bounds::new(point(px(x), px(y)), size(px(w), px(h)))
    }
}

/// Places kept for tabs that are not here, most recent last.
const KEPT: usize = 32;

fn keep(places: &mut Vec<Place>, tab: TabId, at: Option<Bounds<Pixels>>) {
    places.retain(|p| p.tab != tab);
    places.extend(at.map(|b| Place::new(tab, b)));
    let extra = places.len().saturating_sub(KEPT);
    places.drain(..extra);
}

/// Fast off, slow to rest.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn ease_out_cubic(t: f32) -> f32 {
    1. - (1. - t.clamp(0., 1.)).powi(3)
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn ease_out_quad(t: f32) -> f32 {
    1. - (1. - t.clamp(0., 1.)).powi(2)
}

/// The share of the way to the target covered in `dt`, for a time constant `tau`.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn follow(dt: f32, tau: f32) -> f32 {
    1. - (-dt / tau).exp()
}

/// `len` along the line from one point to another; none if they are the same.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn toward(from: (f32, f32), to: (f32, f32), len: f32) -> (f32, f32) {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let d = dx.hypot(dy);
    if d < 1e-3 { (0., 0.) } else { (dx / d * len, dy / d * len) }
}

struct Float {
    tab: TabId,
    /// Fading out; its window closes when that is done.
    leaving: bool,
    /// None while the window is being opened.
    handle: Option<AnyWindowHandle>,
    #[cfg(target_os = "macos")]
    win: Option<objc2::rc::Retained<objc2_app_kit::NSWindow>>,
}

pub(crate) struct Floats {
    places: Vec<Place>,
    open: Vec<Float>,
    /// The chat's window in use more recently than the workspace's.
    pub(crate) last: Option<AnyWindowHandle>,
    /// The workspace's window.
    home: Option<AnyWindowHandle>,
    #[cfg(target_os = "macos")]
    home_win: Option<objc2::rc::Retained<objc2_app_kit::NSWindow>>,
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    save: Option<gpui::Task<()>>,
}

fn load() -> Vec<Place> {
    // The test window must not read the developer's own windows.
    if cfg!(test) {
        return Vec::new();
    }
    crate::core::config::config_path("floats.json")
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// Read again each time: another workspace's window keeps its own there.
fn store(tab: TabId, at: Option<Bounds<Pixels>>) {
    if cfg!(test) {
        return;
    }
    let mut all = load();
    keep(&mut all, tab, at);
    if let Some(path) = crate::core::config::config_path("floats.json")
        && let Ok(text) = serde_json::to_vec_pretty(&all)
        && let Err(e) = crate::core::config::write_atomic_private(&path, &text)
    {
        log::error!("saving floats.json failed: {e}");
    }
}

impl Default for Floats {
    fn default() -> Self {
        Self {
            places: load(),
            open: Vec::new(),
            last: None,
            home: None,
            #[cfg(target_os = "macos")]
            home_win: None,
            save: None,
        }
    }
}

impl Tty7App {
    /// Whether a tab is in a window of its own.
    pub(crate) fn tab_floats(&self, index: usize) -> bool {
        self.tabs
            .get(index)
            .is_some_and(|t| self.floats.open.iter().any(|f| f.tab == t.tree_id.get()))
    }

    /// Brings a tab's own window forward, if it has one.
    pub(crate) fn raise_float(&self, index: usize, cx: &mut Context<Self>) -> bool {
        let Some(f) = self
            .tabs
            .get(index)
            .and_then(|t| self.floats.open.iter().find(|f| f.tab == t.tree_id.get()))
        else {
            return false;
        };
        if let Some(handle) = f.handle {
            cx.defer(move |cx| {
                let _ = handle.update(cx, |_, window, _| window.activate_window());
            });
        }
        true
    }

    /// The panes of a tab follow the window they are drawn in.
    pub(crate) fn settle_leaves(&self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(index) else {
            return;
        };
        for view in tab.pane.terminals() {
            if view.update(cx, |v, cx| v.settle_in(window, cx)) {
                let handle = view.read(cx).focus_handle.clone();
                crate::ui::app::watch_pane_focus(&handle, view.entity_id(), window, cx);
            }
        }
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use super::*;
    use std::time::{Duration, Instant};

    use gpui::{
        Animation, AnimationExt as _, AppContext as _, Entity, InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString, Styled as _, Subscription, WeakEntity, WindowBounds, WindowOptions,
        prelude::FluentBuilder as _,
    };
    use gpui_component::{ActiveTheme as _, TitleBar};
    use objc2::rc::Retained;
    use objc2_app_kit::NSWindow;

    use crate::core::actions::{CloseActiveTab, CloseWindow, NewTab};
    use crate::ui::app::TITLE_BAR_HEIGHT;
    use crate::ui::apart::mac::{drop_window, from_native, mouse, on_a_screen, pressed, put, room, to_native};
    use crate::ui::miniature::native;

    /// How far past the window's edge a chat comes out.
    const PULL: f32 = 24.;
    const MIN: (f32, f32) = (420., 260.);
    const FRAME: Duration = Duration::from_millis(8);
    const SAVE: Duration = Duration::from_millis(600);
    /// Where in the new window's title bar the pointer holds it.
    const HOLD: (f32, f32) = (160., 20.);
    /// A window comes into view after its first frame, so no bare glass shows.
    const PAUSE: Duration = Duration::from_millis(60);
    const FADE: Duration = Duration::from_millis(180);
    /// How fast a window pulled out catches up with the pointer.
    const CATCH: Duration = Duration::from_millis(60);
    const LEAVE: Duration = Duration::from_millis(160);
    /// How far a window drifts toward the sidebar as it goes.
    const AWAY: f32 = 40.;
    const SWAP: Duration = Duration::from_millis(140);

    impl Tty7App {
        /// The windows the sidebar can hold on to, besides the workspace's.
        pub(crate) fn float_windows(&self) -> Vec<Retained<NSWindow>> {
            self.floats
                .open
                .iter()
                .filter_map(|f| f.win.clone())
                .collect()
        }

        /// A chat carried out of the window comes out of the sidebar.
        pub(crate) fn pull_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
            if !cx.has_active_drag() || !pressed() || !self.carrying_chat() {
                return false;
            }
            let Some(w) = native(window) else {
                return false;
            };
            if from_native(w.frame()).dilate(px(PULL)).contains(&mouse()) {
                return false;
            }
            let Some(id) = self.take_carried_chat() else {
                return false;
            };
            cx.stop_active_drag(window);
            let home = self.panes.home().unwrap_or_else(|| window.window_handle());
            let app = cx.entity();
            cx.defer(move |cx| {
                let _ = home.update(cx, |_, window, cx| {
                    app.update(cx, |this, cx| this.float_chat(&id, window, cx));
                });
            });
            true
        }

        fn float_chat(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
            let before = self.tabs.get(self.active).map(|t| t.tree_id.get());
            let Some(tab) = self.chat_tab(id, window, cx) else {
                return;
            };
            self.float_tab(tab, before, window, cx);
        }

        fn float_tab(
            &mut self,
            tab: TabId,
            before: Option<TabId>,
            window: &mut Window,
            cx: &mut Context<Self>,
        ) {
            if self.floats.open.iter().any(|f| f.tab == tab) {
                return;
            }
            let Some(w) = native(window) else { return };
            let all = from_native(w.frame());
            let beside = match self.sidebar_open(cx) {
                true => px(self.sidebar_px(window, cx)),
                false => px(0.),
            };
            let at = Bounds::new(
                mouse() - point(px(HOLD.0), px(HOLD.1)),
                size((all.size.width - beside).max(px(MIN.0)), all.size.height),
            );
            self.give_window(tab, at, true, window, cx);
            // What was on screen stays there, or a neighbour takes its place.
            let next = before
                .filter(|b| *b != tab)
                .and_then(|b| self.tab_index_of(b))
                .filter(|&i| !self.tab_floats(i))
                .or_else(|| (0..self.tabs.len()).find(|&i| !self.tab_floats(i)));
            if let Some(next) = next {
                self.activate(next, window, cx);
            } else {
                self.focus_active(window, cx);
            }
        }

        /// The tab a chat is in, opening it if it is in none.
        fn chat_tab(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> Option<TabId> {
            if let Some(index) = self.chat_index(id, cx) {
                return Some(self.tabs[index].tree_id.get());
            }
            let before = self.tabs.len();
            self.floats.last = None;
            self.open_chat(id, window, cx);
            (self.tabs.len() > before).then(|| self.tabs[self.active].tree_id.get())
        }

        /// Shows a chat in the window in use, if that is a chat's own.
        pub(crate) fn open_in_float(&mut self, id: &str, window: &Window, cx: &mut Context<Self>) -> bool {
            let Some(last) = self.floats.last else {
                return false;
            };
            if !self.floats.open.iter().any(|f| f.handle == Some(last) && !f.leaving) {
                self.floats.last = None;
                return false;
            }
            let home = self.panes.home().unwrap_or_else(|| window.window_handle());
            let (app, id) = (cx.entity(), id.to_string());
            cx.defer(move |cx| {
                let _ = home.update(cx, |_, window, cx| {
                    app.update(cx, |this, cx| {
                        let before = this.tabs.get(this.active).map(|t| t.tree_id.get());
                        let Some(tab) = this.chat_tab(&id, window, cx) else {
                            return;
                        };
                        let Some(f) = this
                            .floats
                            .open
                            .iter_mut()
                            .find(|f| f.handle == Some(last))
                        else {
                            return;
                        };
                        let was = std::mem::replace(&mut f.tab, tab);
                        let at = f.win.as_ref().map(|w| from_native(w.frame()));
                        for (tab, at) in [(was, None), (tab, at)] {
                            keep(&mut this.floats.places, tab, at);
                            store(tab, at);
                        }
                        // The workspace cannot draw a tab that is elsewhere.
                        let back = before.filter(|b| *b != tab).unwrap_or(was);
                        let back = this.tab_index_of(back).filter(|&i| !this.tab_floats(i));
                        if let Some(i) = back.or_else(|| this.tab_index_of(was)) {
                            this.activate(i, window, cx);
                        }
                        this.floats.last = Some(last);
                        cx.notify();
                    });
                });
                let _ = last.update(cx, |_, window, _| window.activate_window());
            });
            true
        }

        /// Opens the windows of the tabs that had one, and drops the ones
        /// whose tab is gone.
        pub(crate) fn tend_floats(&mut self, window: &mut Window, cx: &mut Context<Self>) {
            self.floats.home = Some(window.window_handle());
            // A test's window is backed by nothing native.
            if !cfg!(test) {
                self.floats.home_win = native(window);
            }
            if window.is_window_active() {
                self.floats.last = None;
            }
            let gone: Vec<TabId> = self
                .floats
                .open
                .iter()
                .map(|f| f.tab)
                .filter(|t| self.tab_index_of(*t).is_none())
                .collect();
            for tab in gone {
                self.close_float(tab, cx);
            }
            let wanted: Vec<Place> = self
                .floats
                .places
                .iter()
                .filter(|p| !self.floats.open.iter().any(|f| f.tab == p.tab))
                .copied()
                .collect();
            for place in wanted {
                let Some(index) = self.tab_index_of(place.tab) else {
                    continue;
                };
                if !self.wake_tab(index, window, cx) {
                    keep(&mut self.floats.places, place.tab, None);
                    continue;
                }
                self.give_window(place.tab, place.bounds(), false, window, cx);
                if index == self.active
                    && let Some(next) = (0..self.tabs.len()).find(|&i| !self.tab_floats(i))
                {
                    self.activate(next, window, cx);
                }
            }
        }

        fn give_window(
            &mut self,
            tab: TabId,
            at: Bounds<Pixels>,
            held: bool,
            window: &Window,
            cx: &mut Context<Self>,
        ) {
            // Back on a screen that may have changed since.
            let at = match native(window).map(|w| room(&w)) {
                Some(r) if !held && !on_a_screen(at) => Bounds::new(r.origin, at.size),
                _ => at,
            };
            self.floats.open.push(Float {
                tab,
                leaving: false,
                handle: None,
                win: None,
            });
            keep(&mut self.floats.places, tab, Some(at));
            store(tab, Some(at));
            cx.spawn(async move |this, cx| {
                let Some((handle, win)) = cx.update(|cx| open(&this, tab, at, cx)) else {
                    let _ = this.update(cx, |this, cx| {
                        this.floats.open.retain(|f| f.tab != tab);
                        keep(&mut this.floats.places, tab, None);
                        store(tab, None);
                        cx.notify();
                    });
                    return;
                };
                let known = this.update(cx, |this, cx| {
                    cx.notify();
                    match this.floats.open.iter_mut().find(|f| f.tab == tab) {
                        Some(f) => {
                            f.handle = Some(handle);
                            f.win = Some(win.clone());
                            true
                        }
                        None => false,
                    }
                });
                // Its tab went while it was opening.
                if known.ok() != Some(true) {
                    let home = this.read_with(cx, |this, _| this.floats.home).ok().flatten();
                    cx.update(|cx| match home {
                        Some(home) => drop_window(handle, home, &this, cx),
                        None => {
                            let _ = handle.update(cx, |_, window, _| window.remove_window());
                        }
                    });
                    return;
                }
                let calm = crate::ui::glass::reduce_motion();
                if !calm {
                    cx.background_executor().timer(PAUSE).await;
                }
                let start = Instant::now();
                let (mut at, mut last, mut caught) = (from_native(win.frame()).origin, start, calm);
                loop {
                    let down = held && pressed();
                    let t = match calm {
                        true => 1.,
                        false => (start.elapsed().as_secs_f32() / FADE.as_secs_f32()).min(1.),
                    };
                    if down {
                        let to = mouse() - point(px(HOLD.0), px(HOLD.1));
                        let now = Instant::now();
                        let k = follow((now - last).as_secs_f32(), CATCH.as_secs_f32());
                        last = now;
                        let (dx, dy) = (to.x.as_f32() - at.x.as_f32(), to.y.as_f32() - at.y.as_f32());
                        caught |= dx.hypot(dy) < 1.;
                        at = match caught {
                            true => to,
                            false => point(at.x + px(dx * k), at.y + px(dy * k)),
                        };
                        put(&win, at);
                    }
                    win.setAlphaValue(f64::from(ease_out_cubic(t)));
                    if !down && t >= 1. {
                        break;
                    }
                    cx.background_executor().timer(FRAME).await;
                }
                if held {
                    let _ = handle.update(cx, |_, window, _| window.activate_window());
                }
            })
            .detach();
            cx.notify();
        }

        fn close_float(&mut self, tab: TabId, cx: &mut Context<Self>) {
            let Some(i) = self.floats.open.iter().position(|f| f.tab == tab) else {
                return;
            };
            let f = self.floats.open.remove(i);
            if let Some(win) = &f.win {
                self.leave_window(win);
            }
            if self.floats.last == f.handle {
                self.floats.last = None;
            }
            if let (Some(handle), Some(home)) = (f.handle, self.floats.home) {
                let app = cx.weak_entity();
                cx.defer(move |cx| drop_window(handle, home, &app, cx));
            }
            cx.notify();
        }

        /// Gives a chat back to the workspace's window.
        fn give_back(&mut self, tab: TabId, cx: &mut Context<Self>) {
            // Already on its way out.
            if self.floats.open.iter().any(|f| f.tab == tab && f.leaving) {
                return;
            }
            keep(&mut self.floats.places, tab, None);
            store(tab, None);
            let win = self.floats.open.iter().find(|f| f.tab == tab).and_then(|f| f.win.clone());
            match win {
                Some(win) if !crate::ui::glass::reduce_motion() && self.tab_index_of(tab).is_some() => {
                    self.fade_out(tab, win, cx)
                }
                _ => self.finish_back(tab, cx),
            }
        }

        /// The window fades and drifts toward the sidebar, then goes.
        fn fade_out(&mut self, tab: TabId, win: Retained<NSWindow>, cx: &mut Context<Self>) {
            if let Some(f) = self.floats.open.iter_mut().find(|f| f.tab == tab) {
                f.leaving = true;
            }
            // The sidebar stays where it is, not following the window out.
            self.leave_window(&win);
            let home = self.floats.home_win.clone();
            cx.spawn(async move |this, cx| {
                let from = from_native(win.frame());
                let c = from.center();
                let aim = home.map_or(c, |h| from_native(h.frame()).center());
                let by = toward((c.x.as_f32(), c.y.as_f32()), (aim.x.as_f32(), aim.y.as_f32()), AWAY);
                let start = Instant::now();
                loop {
                    let t = (start.elapsed().as_secs_f32() / LEAVE.as_secs_f32()).min(1.);
                    let k = ease_out_quad(t);
                    put(&win, point(from.origin.x + px(by.0 * k), from.origin.y + px(by.1 * k)));
                    win.setAlphaValue(f64::from(1. - k));
                    // Its tab went meanwhile: close at once.
                    let alive = this
                        .read_with(cx, |this, _| this.tab_index_of(tab).is_some())
                        .unwrap_or(false);
                    if t >= 1. || !alive {
                        break;
                    }
                    cx.background_executor().timer(FRAME).await;
                }
                let _ = this.update(cx, |this, cx| this.finish_back(tab, cx));
            })
            .detach();
        }

        /// The tab goes back to the workspace's window.
        fn finish_back(&mut self, tab: TabId, cx: &mut Context<Self>) {
            self.close_float(tab, cx);
            let empty = self.tab_floats(self.active) || self.tabs.get(self.active).is_none();
            if empty && let Some(i) = self.tab_index_of(tab) {
                self.active = i;
            }
        }

        fn float_at(&self, handle: AnyWindowHandle) -> Option<TabId> {
            self.floats
                .open
                .iter()
                .find(|f| f.handle == Some(handle))
                .map(|f| f.tab)
        }

        fn note_places(&mut self, cx: &mut Context<Self>) {
            self.floats.save = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(SAVE).await;
                let _ = this.update(cx, |this, _| {
                    // A window on its way out keeps no place.
                    let now: Vec<_> = this
                        .floats
                        .open
                        .iter()
                        .filter(|f| !f.leaving)
                        .filter_map(|f| Some((f.tab, from_native(f.win.as_ref()?.frame()))))
                        .collect();
                    for (tab, at) in now {
                        keep(&mut this.floats.places, tab, Some(at));
                        store(tab, Some(at));
                    }
                });
            }));
        }
    }

    struct FloatWindow {
        app: WeakEntity<Tty7App>,
        /// The tab it opened with, until the app knows the window.
        tab: TabId,
        focused: Option<TabId>,
        /// What is drawn, taken from the app when that changes. Drawing must
        /// not read the app: gpui would take this window for the app's own.
        pane: Option<crate::ui::pane::Pane>,
        title: String,
        /// How often its chat changed, so each change fades in once.
        swaps: u32,
        glass: Option<crate::ui::glass::Glass>,
        _subs: Vec<Subscription>,
    }

    fn open(
        app: &WeakEntity<Tty7App>,
        tab: TabId,
        at: Bounds<Pixels>,
        cx: &mut gpui::App,
    ) -> Option<(AnyWindowHandle, Retained<NSWindow>)> {
        let app = app.upgrade()?;
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(at)),
            focus: false,
            titlebar: Some(gpui::TitlebarOptions {
                traffic_light_position: Some(crate::ui::theme::traffic_light_position()),
                ..TitleBar::title_bar_options()
            }),
            window_background: crate::ui::theme::background_appearance(cx),
            window_min_size: Some(size(px(MIN.0), px(MIN.1))),
            ..Default::default()
        };
        let mut win = None;
        let handle = cx
            .open_window(options, |window, cx| {
                win = native(window);
                if let Some(w) = &win {
                    w.setFrame_display(to_native(at), false);
                    // Comes into view once its first frame is there.
                    if !crate::ui::glass::reduce_motion() {
                        w.setAlphaValue(0.);
                    }
                }
                let view = cx.new(|cx| FloatWindow::new(&app, tab, window, cx));
                cx.new(|cx| {
                    gpui_component::Root::new(view, window, cx).bg(gpui::transparent_black())
                })
            })
            .map_err(|e| log::error!("failed to open a chat's window: {e}"))
            .ok()?;
        Some((handle.into(), win?))
    }

    impl FloatWindow {
        fn new(
            app: &Entity<Tty7App>,
            tab: TabId,
            window: &mut Window,
            cx: &mut Context<Self>,
        ) -> Self {
            let weak = app.downgrade();
            window.on_window_should_close(cx, move |window, cx| {
                let handle = window.window_handle();
                let _ = weak.update(cx, |this, cx| {
                    let tab = this.float_at(handle).unwrap_or(tab);
                    this.give_back(tab, cx);
                });
                // give_back takes the window away itself.
                false
            });
            let subs = vec![
                cx.observe_in(app, window, |this, _, window, cx| this.take(window, cx)),
                cx.observe_release_in(app, window, |_, _, window, _| window.remove_window()),
                cx.observe_window_activation(window, |this, window, cx| {
                    this.take(window, cx);
                    // The sidebar marks the chat in front.
                    let _ = this.app.update(cx, |_, cx| cx.notify());
                }),
                cx.observe_window_bounds(window, |this, _, cx| {
                    let _ = this.app.update(cx, |app, cx| app.note_places(cx));
                }),
            ];
            let mut this = Self {
                app: app.downgrade(),
                tab,
                focused: None,
                pane: None,
                title: String::new(),
                swaps: 0,
                glass: None,
                _subs: subs,
            };
            this.take(window, cx);
            this
        }

        fn take(&mut self, window: &mut Window, cx: &mut Context<Self>) {
            let handle = window.window_handle();
            let (mut tab, focused) = (self.tab, self.focused);
            let taken = self.app.update(cx, |this, cx| {
                tab = this.float_at(handle).unwrap_or(tab);
                let index = this.tab_index_of(tab)?;
                this.settle_leaves(index, window, cx);
                let pane = this.tabs[index].pane.shallow_clone();
                if focused != Some(tab)
                    && let Some(leaf) = pane.first_leaf()
                {
                    let focus = leaf.focus_handle(cx);
                    window.focus(&focus, cx);
                }
                if window.is_window_active() {
                    this.floats.last = Some(handle);
                    this.panes.front = pane
                        .focused_or_first(window, cx)
                        .map(|leaf| leaf.read(cx).pane_id);
                }
                let title = this.tab_label(&this.tabs[index], index, Some(window), cx);
                Some((pane, title))
            });
            self.tab = tab;
            match taken.ok().flatten() {
                Some((pane, title)) => {
                    if self.focused.is_some_and(|f| f != tab) {
                        self.swaps += 1;
                    }
                    self.focused = Some(tab);
                    self.pane = Some(pane);
                    if self.title != title {
                        window.set_window_title(&title);
                        self.title = title;
                    }
                }
                None => self.pane = None,
            }
            cx.notify();
        }
    }

    impl Render for FloatWindow {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let cfg = cx.global::<crate::core::config::Config>();
            window.set_rem_size(px(cfg.ui_font_size));
            let dim = cfg.dim_inactive_panes;
            let glass = crate::ui::theme::glass_wanted(cx);
            let gap = crate::ui::glass::gap(window, cx);
            crate::ui::glass::sync(&mut self.glass, glass, None, gap, window);
            let edge = crate::ui::glass::edge(window, cx);
            let bg = crate::ui::theme::window_background(window, cx);
            let body = self.pane.as_ref().map(|pane| {
                let chrome = crate::ui::pane::PaneChrome {
                    dim_inactive: dim && pane.leaves().len() > 1,
                    rearrangeable: false,
                    hovered: Default::default(),
                    lifted: None,
                    drag: Default::default(),
                };
                pane.render(&chrome, window, cx)
            });
            let (tab, title) = (self.tab, self.title.clone());
            // The first chat of a window is not swapped in.
            let fade = self.swaps > 0 && !crate::ui::glass::reduce_motion();
            let swap = SharedString::from(format!("float-swap-{tab}-{}", self.swaps));
            let (back, close, new) = (self.app.clone(), self.app.clone(), self.app.clone());
            gpui::div()
                .id("tty7-root")
                .size_full()
                .relative()
                .flex()
                .flex_col()
                .text_color(cx.theme().foreground)
                .on_action(move |_: &CloseActiveTab, _, cx| {
                    let _ = back.update(cx, |this, cx| this.give_back(tab, cx));
                })
                .on_action(move |_: &CloseWindow, _, cx| {
                    let _ = close.update(cx, |this, cx| this.give_back(tab, cx));
                })
                .on_action(move |_: &NewTab, _, cx| {
                    let home = new.read_with(cx, |this, _| this.floats.home).ok().flatten();
                    let new = new.clone();
                    cx.defer(move |cx| {
                        let Some(home) = home else { return };
                        let _ = home.update(cx, |_, window, cx| {
                            window.activate_window();
                            new.update(cx, |this, cx| this.new_tab(window, cx))
                        });
                    });
                })
                .child(
                    gpui::div()
                        .absolute()
                        .inset_0()
                        .rounded(px(crate::ui::glass::pane_radius(gap)))
                        .when(gap > 0., |s| s.border_1().border_color(edge))
                        .bg(bg),
                )
                .child(
                    TitleBar::new()
                        .h(px(TITLE_BAR_HEIGHT))
                        .bg(cx.theme().transparent)
                        .border_color(cx.theme().transparent)
                        .child(
                            gpui::div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_center()
                                .text_sm()
                                .pr(px(80.))
                                .child(title),
                        ),
                )
                .child(
                    gpui::div()
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .overflow_hidden()
                        .when(gap > 0., |s| s.px(px(6.)))
                        .children(body)
                        .with_animation(
                            swap,
                            Animation::new(SWAP).with_easing(gpui::ease_out_quint()),
                            move |page, delta| page.opacity(if fade { delta } else { 1. }),
                        ),
                )
                .children(gpui_component::Root::render_notification_layer(window, cx))
        }
    }
}

#[cfg(not(target_os = "macos"))]
impl Tty7App {
    pub(crate) fn tend_floats(&mut self, _: &mut Window, _: &mut Context<Self>) {}
    pub(crate) fn open_in_float(&mut self, _: &str, _: &Window, _: &mut Context<Self>) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tab_has_one_place_and_old_ones_go() {
        let at = |x: f32| Bounds::new(point(px(x), px(2.)), size(px(300.), px(400.)));
        let tabs: Vec<TabId> = (0..KEPT + 3).map(|_| TabId::new()).collect();
        let mut places = Vec::new();
        for t in &tabs {
            keep(&mut places, *t, Some(at(1.)));
        }
        assert_eq!(places.len(), KEPT);
        let last = tabs[KEPT + 2];
        keep(&mut places, last, Some(at(9.)));
        assert_eq!(places.iter().filter(|p| p.tab == last).count(), 1);
        assert_eq!(places.last().map(Place::bounds), Some(at(9.)));
        keep(&mut places, last, None);
        assert!(!places.iter().any(|p| p.tab == last));
    }

    #[test]
    fn motion_starts_at_rest_and_lands_exactly() {
        for ease in [ease_out_cubic, ease_out_quad] {
            assert_eq!((ease(0.), ease(1.), ease(2.)), (0., 1., 1.));
            assert!(ease(0.5) > 0.5);
        }
        let k = follow(0.06, 0.06);
        assert!((k - 0.632).abs() < 1e-3 && follow(0., 0.06) == 0.);
        let (x, y) = toward((0., 0.), (30., 40.), 10.);
        assert!((x - 6.).abs() < 1e-4 && (y - 8.).abs() < 1e-4);
        assert_eq!(toward((1., 1.), (1., 1.), 40.), (0., 0.));
    }
}
