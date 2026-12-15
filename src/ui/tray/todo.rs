//! 1211: окно todo у ромашки в строке меню, вместо меню. Лента из трёх частей:
//! «ждёт тебя» (просьбы из ~/.config/tty7/todo/needs и чаты, которые ждут ответа),
//! «идёт» (чаты в работе), «готово» (последние три). Стекло macOS под gpui.

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use gpui::{
    AnyWindowHandle, App, AppContext, Bounds, Context, FontWeight, Hsla, InteractiveElement,
    IntoElement, ParentElement, Render, StatefulInteractiveElement, Styled, Window, WindowBounds,
    WindowKind, WindowOptions, div, point, px, size,
};
use gpui_component::{ActiveTheme, h_flex, v_flex};

use super::{AgentRow, TrayAction, TraySnapshot};
use crate::core::cli_agent::AgentStatus;

const W: f32 = 352.;
const PAD: f32 = 14.;
const FONT: &str = "Golos Text";
const NEED_H: f32 = 54.;
const LIVE_H: f32 = 30.;
const DONE_H: f32 = 28.;
const MAX_DONE: usize = 3;
/// Готовое держится шесть часов.
const DONE_LIFE: u64 = 6 * 3600;
/// Откатить запущенное ▶ можно три минуты.
const UNDO_FOR: u64 = 180;
/// Шаги k/n старше трёх часов — забытые, не показываем.
const STEPS_LIFE: u64 = 3 * 3600;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Need {
    pub path: PathBuf,
    pub text: String,
    pub sub: String,
    pub cmd: Option<String>,
    pub undo: Option<String>,
}

pub(crate) fn needs_dir() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config/tty7/todo/needs")
}

/// Просьбы Глебу: файлы `*.json` с `text`, по желанию `cmd` (кнопка ▶) и `hint`.
pub(crate) fn read_needs(dir: &Path) -> Vec<Need> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out: Vec<Need> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .filter_map(|path| {
            let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).ok()?).ok()?;
            let s = |k: &str| v.get(k).and_then(|x| x.as_str()).map(str::trim).filter(|x| !x.is_empty()).map(String::from);
            let text = s("text")?;
            let cmd = s("cmd");
            let undo = s("undo");
            // 12.12: ▶ идёт через todo-ran (пишет, что Глеб нажал), а показываем саму команду — `show`.
            let sub = s("show").or_else(|| cmd.clone()).or_else(|| s("hint")).or_else(|| s("place")).unwrap_or_default();
            Some(Need { path, text, sub, cmd, undo })
        })
        .collect();
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

fn steps_dir() -> PathBuf {
    needs_dir().with_file_name("steps")
}

/// Шаги чата: `steps/<TTY7_PANE>.json` с `k`, `n`, по желанию `word` (что делает) и `t`.
pub(crate) fn read_steps(dir: &Path, pane: u64, now: u64) -> Option<(u32, u32, String)> {
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(dir.join(format!("{pane}.json"))).ok()?).ok()?;
    let k = v.get("k")?.as_u64()? as u32;
    let n = v.get("n")?.as_u64()? as u32;
    let t = v.get("t").and_then(|x| x.as_f64()).unwrap_or(0.) as u64;
    if n == 0 || k > n || now.saturating_sub(t) > STEPS_LIFE {
        return None;
    }
    let word = v.get("word").and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
    Some((k, n, word))
}

/// Запущенное из окна ▶: пока идёт — в «идёт», потом в «готово» с кодом.
struct Run {
    text: String,
    at: u64,
    undo: Option<String>,
    /// None — ещё идёт; Some(код выхода, -1 если не запустилось).
    code: std::sync::Arc<std::sync::Mutex<Option<i32>>>,
    undone: bool,
}

fn sh(cmd: String, code: std::sync::Arc<std::sync::Mutex<Option<i32>>>) {
    std::thread::spawn(move || {
        let c = std::process::Command::new("/bin/sh").arg("-c").arg(cmd).status().ok().and_then(|s| s.code()).unwrap_or(-1);
        if let Ok(mut g) = code.lock() {
            *g = Some(c);
        }
    });
}

pub(crate) fn count_needs() -> usize {
    read_needs(&needs_dir()).len()
}

thread_local! {
    static OPEN: RefCell<Option<AnyWindowHandle>> = const { RefCell::new(None) };
    /// Когда окно закрылось щелчком мимо: щелчок по ромашке его не откроет сразу снова.
    static SHUT_AT: RefCell<Option<std::time::Instant>> = const { RefCell::new(None) };
    /// Сделанное из окна (▶ и «сделал»): текст и время.
    static DONE: RefCell<Vec<(String, u64)>> = const { RefCell::new(Vec::new()) };
    static RUNS: RefCell<Vec<Run>> = const { RefCell::new(Vec::new()) };
}

fn now() -> u64 {
    crate::core::config::unix_now()
}

fn hhmm(secs: u64) -> String {
    let t = secs as libc::time_t;
    // SAFETY: localtime_r пишет только в tm.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&t, &mut tm) };
    format!("{:02}:{:02}", tm.tm_hour, tm.tm_min)
}

fn agent_name(a: &AgentRow) -> String {
    if !a.name.trim().is_empty() { a.name.clone() } else if !a.detail.is_empty() { a.detail.clone() } else { a.agent.display_name().to_string() }
}

#[derive(Clone, PartialEq)]
enum Ask {
    File(Need),
    Chat { leaf: u64, name: String, sub: String },
}

#[derive(Clone, PartialEq)]
struct Done {
    text: String,
    at: u64,
    leaf: Option<u64>,
    fresh: bool,
    /// Код ошибки запущенного ▶.
    fail: Option<i32>,
    /// Номер запуска и сколько секунд ещё можно откатить.
    undo: Option<(usize, u64)>,
}

#[derive(Clone, PartialEq)]
struct Live {
    leaf: Option<u64>,
    name: String,
    what: String,
    steps: Option<(u32, u32)>,
}

#[derive(Clone, PartialEq, Default)]
struct Feed {
    asks: Vec<Ask>,
    live: Vec<Live>,
    done: Vec<Done>,
}

fn feed(snap: &TraySnapshot, needs: Vec<Need>) -> Feed {
    let t = now();
    let mut asks: Vec<Ask> = needs.into_iter().map(Ask::File).collect();
    let mut live = Vec::new();
    let mut done: Vec<Done> = DONE.with(|d| d.borrow().iter().map(|(text, at)| Done { text: text.clone(), at: *at, leaf: None, fresh: false, fail: None, undo: None }).collect());
    RUNS.with(|r| {
        for (i, run) in r.borrow().iter().enumerate() {
            let code = run.code.lock().ok().and_then(|g| *g);
            let left = (run.at + UNDO_FOR).saturating_sub(t);
            match code {
                None => live.push(Live { leaf: None, name: run.text.clone(), what: "выполняется".into(), steps: None }),
                Some(c) => done.push(Done {
                    text: if run.undone { format!("{} · откатил", run.text) } else { run.text.clone() },
                    at: run.at,
                    leaf: None,
                    fresh: false,
                    fail: (c != 0).then_some(c),
                    undo: (run.undo.is_some() && !run.undone && left > 0).then_some((i, left)),
                }),
            }
        }
    });
    for a in &snap.agents {
        match a.status {
            AgentStatus::Waiting => asks.push(Ask::Chat {
                leaf: a.leaf_id,
                name: agent_name(a),
                sub: a.waited.clone().unwrap_or_default(),
            }),
            AgentStatus::Working => {
                let st = read_steps(&steps_dir(), a.pane, t);
                let what = st.as_ref().map(|s| s.2.clone()).filter(|w| !w.is_empty()).unwrap_or_else(|| a.detail.clone());
                live.push(Live { leaf: Some(a.leaf_id), name: agent_name(a), what, steps: st.map(|s| (s.0, s.1)) })
            }
            AgentStatus::Done => done.push(Done {
                text: agent_name(a),
                at: a.since_ms.map_or(t, |ms| ms / 1000),
                leaf: Some(a.leaf_id),
                fresh: a.unread,
                fail: None,
                undo: None,
            }),
            AgentStatus::Idle => {}
        }
    }
    let cut = t.saturating_sub(DONE_LIFE);
    done.retain(|d| d.at >= cut);
    done.sort_by(|a, b| b.at.cmp(&a.at));
    done.truncate(MAX_DONE);
    Feed { asks, live, done }
}

/// Высота окна под ленту: gpui не отдаёт размер разметки до показа.
fn height(f: &Feed) -> f32 {
    let mut h = PAD * 2. + 25.;
    h += if f.asks.is_empty() { 26. } else { f.asks.len() as f32 * (NEED_H + 6.) };
    if !f.live.is_empty() {
        h += 35. + f.live.len() as f32 * LIVE_H;
    }
    if !f.done.is_empty() {
        h += 35. + f.done.len() as f32 * DONE_H;
    }
    h
}

pub(crate) fn toggle(cx: &mut App) {
    if let Some(h) = OPEN.with(|o| o.borrow_mut().take()) {
        let _ = h.update(cx, |_, window, _| window.remove_window());
        return;
    }
    if SHUT_AT.with(|s| s.borrow().is_some_and(|t| t.elapsed().as_millis() < 400)) {
        return;
    }
    open(cx);
}

fn shut(window: &mut Window, by_click: bool) {
    OPEN.with(|o| *o.borrow_mut() = None);
    if by_click {
        SHUT_AT.with(|s| *s.borrow_mut() = Some(std::time::Instant::now()));
    }
    window.remove_window();
}

#[cfg(target_os = "macos")]
mod mac {
    use objc2::MainThreadMarker;
    use objc2::rc::Retained;
    use objc2_app_kit::{
        NSAutoresizingMaskOptions, NSEvent, NSGlassEffectView, NSGlassEffectViewStyle, NSScreen,
        NSView, NSWindow, NSWindowOrderingMode,
    };
    use objc2_foundation::{NSPoint, NSRect, NSSize};

    /// Где встать: под ромашкой (там, где мышь при щелчке), верх под строкой меню.
    pub(super) fn place(w: f64, h: f64) -> NSRect {
        let m = NSEvent::mouseLocation();
        let Some(mtm) = MainThreadMarker::new() else { return NSRect::new(m, NSSize::new(w, h)) };
        let screens = NSScreen::screens(mtm);
        let screen = screens.iter().find(|s| {
            let f = s.frame();
            m.x >= f.origin.x && m.x <= f.origin.x + f.size.width && m.y >= f.origin.y && m.y <= f.origin.y + f.size.height
        }).or_else(|| screens.firstObject());
        let Some(screen) = screen else { return NSRect::new(m, NSSize::new(w, h)) };
        let f = screen.frame();
        let vis = screen.visibleFrame();
        let top = vis.origin.y + vis.size.height - 6.;
        let x = (m.x - 24.).min(f.origin.x + f.size.width - w - 8.).max(f.origin.x + 8.);
        NSRect::new(NSPoint::new(x, top - h), NSSize::new(w, h))
    }

    /// Высота сменилась: верх стоит, низ едет.
    pub(super) fn resize(win: &NSWindow, h: f64) {
        let f = win.frame();
        if (f.size.height - h).abs() < 0.5 {
            return;
        }
        let top = f.origin.y + f.size.height;
        win.setFrame_display(NSRect::new(NSPoint::new(f.origin.x, top - h), NSSize::new(f.size.width, h)), true);
        win.invalidateShadow();
    }

    /// Нажата кнопка мыши вне окна.
    pub(super) fn clicked_outside(win: &NSWindow) -> bool {
        if NSEvent::pressedMouseButtons() == 0 {
            return false;
        }
        let m = NSEvent::mouseLocation();
        let f = win.frame();
        !(m.x >= f.origin.x && m.x <= f.origin.x + f.size.width && m.y >= f.origin.y && m.y <= f.origin.y + f.size.height)
    }

    /// Стекло под gpui; `None`, если система старше macOS 26.
    pub(super) fn glass(gpui_view: &NSView, radius: f64) -> Option<Retained<NSGlassEffectView>> {
        if !crate::ui::glass::available() {
            return None;
        }
        let mtm = MainThreadMarker::new()?;
        // SAFETY: на главном потоке, вид gpui жив, пока живо окно.
        let host = unsafe { gpui_view.superview() }?;
        let glass = NSGlassEffectView::new(mtm);
        glass.setStyle(NSGlassEffectViewStyle::Regular);
        glass.setCornerRadius(radius.into());
        glass.setFrame(host.bounds());
        glass.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable);
        host.addSubview_positioned_relativeTo(&glass, NSWindowOrderingMode::Below, None);
        Some(glass)
    }
}

fn open(cx: &mut App) {
    let snap = super::app_snapshot(cx);
    let f = feed(&snap, read_needs(&needs_dir()));
    let h = height(&f);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(0.), px(0.)), size(px(W), px(h))))),
        titlebar: None,
        focus: false,
        show: true,
        kind: WindowKind::PopUp,
        is_movable: false,
        window_background: gpui::WindowBackgroundAppearance::Transparent,
        ..Default::default()
    };
    let opened = cx.open_window(options, |window, cx| {
        let glass = {
            #[cfg(target_os = "macos")]
            {
                use raw_window_handle::{HasWindowHandle, RawWindowHandle};
                let mut g = None;
                if let Some(win) = crate::ui::miniature::native(window) {
                    win.setFrame_display(mac::place(W as f64, h as f64), false);
                    win.setHasShadow(true);
                    if let Ok(handle) = HasWindowHandle::window_handle(window)
                        && let RawWindowHandle::AppKit(handle) = handle.as_raw()
                    {
                        // SAFETY: вид gpui, жив вместе с окном.
                        let view = unsafe { handle.ns_view.cast::<objc2_app_kit::NSView>().as_ref() };
                        g = mac::glass(view, 22.);
                    }
                }
                g.is_some()
            }
            #[cfg(not(target_os = "macos"))]
            false
        };
        let view = cx.new(|cx| Todo::new(f, glass, cx));
        cx.new(|cx| gpui_component::Root::new(view, window, cx).bg(gpui::transparent_black()))
    });
    match opened {
        Ok(h) => OPEN.with(|o| *o.borrow_mut() = Some(h.into())),
        Err(e) => log::error!("todo window: {e}"),
    }
}

struct Todo {
    feed: Feed,
    glass: bool,
}

impl Todo {
    fn new(first: Feed, glass: bool, cx: &mut Context<Self>) -> Self {
        cx.spawn(async move |this, cx| {
            let mut tick = 0u32;
            loop {
                cx.background_executor().timer(std::time::Duration::from_millis(120)).await;
                tick += 1;
                let refresh = tick % 8 == 0 || (tick % 4 == 0 && RUNS.with(|r| !r.borrow().is_empty()));
                let next = if refresh {
                    let snap = cx.update(|cx| super::app_snapshot(cx));
                    Some(feed(&snap, read_needs(&needs_dir())))
                } else {
                    None
                };
                let alive = this.update(cx, |this, cx| {
                    if let Some(f) = next && f != this.feed {
                        this.feed = f;
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
                // щелчок мимо окна закрывает его, как меню
                let Some(handle) = OPEN.with(|o| *o.borrow()) else { break };
                let _ = handle.update(cx, |_, window, _| {
                    #[cfg(target_os = "macos")]
                    if let Some(w) = crate::ui::miniature::native(window)
                        && mac::clicked_outside(&w)
                    {
                        shut(window, true);
                    }
                });
            }
        })
        .detach();
        Self { feed: first, glass }
    }

    fn reveal(leaf: u64, window: &mut Window) {
        super::send_or_queue(TrayAction::RevealPane { leaf_id: leaf });
        shut(window, false);
    }

    fn finish(&mut self, need: &Need, cx: &mut Context<Self>) {
        let _ = std::fs::remove_file(&need.path);
        match need.cmd.clone() {
            Some(cmd) => {
                let code = std::sync::Arc::new(std::sync::Mutex::new(None));
                sh(cmd, code.clone());
                RUNS.with(|r| r.borrow_mut().push(Run { text: need.text.clone(), at: now(), undo: need.undo.clone(), code, undone: false }));
            }
            None => DONE.with(|d| d.borrow_mut().push((need.text.clone(), now()))),
        }
        self.refresh(cx);
    }

    fn undo(&mut self, i: usize, cx: &mut Context<Self>) {
        RUNS.with(|r| {
            if let Some(run) = r.borrow_mut().get_mut(i)
                && let Some(cmd) = run.undo.clone()
                && !run.undone
            {
                run.undone = true;
                let code = std::sync::Arc::new(std::sync::Mutex::new(None));
                sh(cmd, code.clone());
                run.code = code;
            }
        });
        self.refresh(cx);
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let snap = super::app_snapshot(cx);
        self.feed = feed(&snap, read_needs(&needs_dir()));
        cx.notify();
    }
}

struct Ink {
    ink: Hsla,
    sub: Hsla,
    mute: Hsla,
    raise: Hsla,
    raise2: Hsla,
    track: Hsla,
    acc: Hsla,
    on_acc: Hsla,
}

fn dot(color: Hsla, ring: Option<Hsla>, d: f32, top: f32) -> gpui::Div {
    let base = div().absolute().left(px(-16. + (10. - d) / 2.)).top(px(top - d / 2.)).size(px(d)).rounded_full();
    match ring {
        Some(r) => base.border_2().border_color(r).bg(color),
        None => base.bg(color),
    }
}

impl Render for Todo {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(target_os = "macos")]
        if let Some(w) = crate::ui::miniature::native(window) {
            mac::resize(&w, height(&self.feed) as f64);
        }
        let theme = cx.theme();
        let fg = theme.foreground;
        let k = Ink {
            ink: fg,
            sub: fg.opacity(0.68),
            mute: fg.opacity(0.45),
            raise: fg.opacity(0.075),
            raise2: fg.opacity(0.13),
            track: fg.opacity(0.14),
            acc: theme.drag_border,
            on_acc: theme.background,
        };
        let head = |t: &'static str, first: bool| {
            div().text_size(px(12.)).text_color(k.sub).ml(px(2.)).mt(px(if first { 2. } else { 12. })).mb(px(6.)).h(px(17.)).child(t)
        };
        let mut tl = v_flex().relative().pl(px(18.)).child(
            div().absolute().left(px(6.)).top(px(10.)).bottom(px(10.)).w(px(2.)).rounded(px(1.)).bg(k.track),
        );
        tl = tl.child(head("ждёт тебя", true));
        if self.feed.asks.is_empty() {
            tl = tl.child(div().h(px(26.)).px(px(2.)).text_size(px(12.5)).text_color(k.mute).child("ничего не ждёт"));
        }
        for (i, ask) in self.feed.asks.clone().into_iter().enumerate() {
            let (title, sub, mono) = match &ask {
                Ask::File(n) => (n.text.clone(), n.sub.clone(), n.cmd.is_some()),
                Ask::Chat { name, sub, .. } => (name.clone(), if sub.is_empty() { "ждёт ответа".into() } else { sub.clone() }, false),
            };
            let button = match &ask {
                Ask::File(n) if n.cmd.is_some() => {
                    let n = n.clone();
                    div().id(("go", i)).size(px(32.)).flex_none().rounded_full().bg(k.acc).text_color(k.on_acc)
                        .flex().items_center().justify_center().cursor_pointer().text_size(px(12.)).child("▶")
                        .on_click(cx.listener(move |this, _, _, cx| this.finish(&n, cx)))
                        .into_any_element()
                }
                Ask::File(n) => {
                    let n = n.clone();
                    div().id(("did", i)).flex_none().px(px(12.)).py(px(7.)).rounded(px(13.)).bg(k.raise2)
                        .text_size(px(12.5)).cursor_pointer().child("сделал")
                        .on_click(cx.listener(move |this, _, _, cx| this.finish(&n, cx)))
                        .into_any_element()
                }
                Ask::Chat { leaf, .. } => {
                    let leaf = *leaf;
                    div().id(("open", i)).flex_none().px(px(12.)).py(px(7.)).rounded(px(13.)).bg(k.raise2)
                        .text_size(px(12.5)).cursor_pointer().child("открыть")
                        .on_click(cx.listener(move |_, _, window, _| Todo::reveal(leaf, window)))
                        .into_any_element()
                }
            };
            let mut subline = div().text_size(px(12.)).text_color(k.sub).truncate().child(sub);
            if mono {
                subline = subline.font_family("Hack").text_size(px(11.5));
            }
            tl = tl.child(
                div().relative().h(px(NEED_H)).mb(px(6.)).child(dot(k.acc, None, 10., NEED_H / 2.)).child(
                    h_flex().size_full().gap(px(10.)).pl(px(12.)).pr(px(10.)).rounded(px(16.)).bg(k.raise)
                        .child(v_flex().flex_1().min_w_0().child(div().text_size(px(13.5)).font_weight(FontWeight::MEDIUM).truncate().child(title)).child(subline))
                        .child(button),
                ),
            );
        }
        if !self.feed.live.is_empty() {
            tl = tl.child(head("идёт", false));
            for (i, l) in self.feed.live.clone().into_iter().enumerate() {
                let mut row = h_flex().id(("live", i)).relative().h(px(LIVE_H)).gap(px(8.)).text_size(px(13.5))
                    .child(dot(gpui::transparent_black(), Some(k.acc), 10., LIVE_H / 2.))
                    .child(div().font_weight(FontWeight::MEDIUM).flex_none().max_w(px(150.)).truncate().child(l.name))
                    .child(div().flex_1().min_w_0().text_color(k.sub).truncate().child(l.what));
                if let Some((done_k, n)) = l.steps {
                    // точки шагов, не больше десяти; дальше только число
                    if n <= 10 {
                        let mut dots = h_flex().flex_none().gap(px(4.));
                        for j in 0..n {
                            dots = dots.child(div().size(px(7.)).rounded_full().bg(if j < done_k { k.acc } else { k.track }));
                        }
                        row = row.child(dots);
                    }
                    row = row.child(div().flex_none().w(px(34.)).text_right().font_family("Hack").text_size(px(11.5)).text_color(k.sub).child(format!("{done_k}/{n}")));
                }
                if let Some(leaf) = l.leaf {
                    row = row.cursor_pointer().on_click(cx.listener(move |_, _, window, _| Todo::reveal(leaf, window)));
                }
                tl = tl.child(row);
            }
        }
        if !self.feed.done.is_empty() {
            tl = tl.child(head("готово", false));
            for (i, d) in self.feed.done.clone().into_iter().enumerate() {
                let mut row = h_flex().id(("done", i)).relative().h(px(DONE_H)).gap(px(8.)).pl(px(2.)).text_size(px(13.))
                    .text_color(if d.fresh { k.ink } else { k.sub })
                    .child(dot(k.mute, None, 8., DONE_H / 2.))
                    .child(div().text_color(k.mute).text_size(px(12.)).child(if d.fail.is_some() { "✗" } else { "✓" }))
                    .child(div().flex_1().min_w_0().truncate().child(match d.fail {
                        Some(c) => format!("{} · ошибка {c}", d.text),
                        None => d.text.clone(),
                    }));
                row = match d.undo {
                    Some((run, left)) => row.child(
                        div().id(("undo", i)).flex_none().px(px(10.)).py(px(3.)).rounded(px(11.)).bg(k.raise2).text_size(px(12.))
                            .text_color(k.ink).cursor_pointer().child(format!("откатить · {}:{:02}", left / 60, left % 60))
                            .on_click(cx.listener(move |this, _, _, cx| this.undo(run, cx))),
                    ),
                    None => row.child(div().font_family("Hack").text_size(px(11.5)).text_color(k.mute).child(hhmm(d.at))),
                };
                if let Some(leaf) = d.leaf {
                    row = row.cursor_pointer().on_click(cx.listener(move |_, _, window, _| Todo::reveal(leaf, window)));
                }
                tl = tl.child(row);
            }
        }
        let fill = if self.glass { theme.background.opacity(0.22) } else { theme.background.opacity(0.96) };
        div().size_full().font_family(FONT).text_color(k.ink).rounded(px(22.)).bg(fill).p(px(PAD)).child(tl)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn needs_read_text_cmd_and_hint_and_skip_junk() {
        let dir = std::env::temp_dir().join(format!("todo-needs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("1.json"), r#"{"text":"Фикс сети","cmd":"sh /tmp/g.sh"}"#).unwrap();
        std::fs::write(dir.join("2.json"), r#"{"text":"Включи JS","hint":"руками"}"#).unwrap();
        std::fs::write(dir.join("3.json"), r#"{"cmd":"нет текста"}"#).unwrap();
        std::fs::write(dir.join("4.txt"), "не json").unwrap();
        std::fs::write(dir.join("5.json"), r#"{"text":"Кнопка","cmd":"todo-ran 5","show":"sh /tmp/g.sh"}"#).unwrap();
        let n = read_needs(&dir);
        assert_eq!(n.len(), 3);
        let b = n.iter().find(|x| x.text == "Кнопка").unwrap();
        assert_eq!((b.sub.as_str(), b.cmd.as_deref()), ("sh /tmp/g.sh", Some("todo-ran 5")));
        assert_eq!((n[0].text.as_str(), n[0].sub.as_str(), n[0].cmd.as_deref()), ("Фикс сети", "sh /tmp/g.sh", Some("sh /tmp/g.sh")));
        assert_eq!((n[1].sub.as_str(), n[1].cmd.is_none()), ("руками", true));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn steps_read_fresh_and_skip_stale_or_broken() {
        let dir = std::env::temp_dir().join(format!("todo-steps-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("7.json"), r#"{"k":2,"n":5,"word":"тесты","t":1000}"#).unwrap();
        std::fs::write(dir.join("8.json"), r#"{"k":6,"n":5,"t":1000}"#).unwrap();
        assert_eq!(read_steps(&dir, 7, 1000 + 60), Some((2, 5, "тесты".into())));
        assert_eq!(read_steps(&dir, 7, 1000 + STEPS_LIFE + 1), None);
        assert_eq!(read_steps(&dir, 8, 1000), None);
        assert_eq!(read_steps(&dir, 9, 1000), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_run_goes_live_then_done_with_undo_window() {
        RUNS.with(|r| r.borrow_mut().clear());
        let code = std::sync::Arc::new(std::sync::Mutex::new(None));
        RUNS.with(|r| r.borrow_mut().push(Run { text: "фикс".into(), at: now(), undo: Some("true".into()), code: code.clone(), undone: false }));
        let f = feed(&TraySnapshot::default(), Vec::new());
        assert_eq!((f.live.len(), f.done.len()), (1, 0));
        *code.lock().unwrap() = Some(3);
        let f = feed(&TraySnapshot::default(), Vec::new());
        assert_eq!(f.live.len(), 0);
        assert_eq!(f.done[0].fail, Some(3));
        assert!(f.done[0].undo.is_some_and(|(i, left)| i == 0 && left > 170));
        RUNS.with(|r| r.borrow_mut().clear());
    }

    #[test]
    fn height_grows_with_sections() {
        let empty = height(&Feed::default());
        let need = Need { path: "a".into(), text: "t".into(), sub: String::new(), cmd: None, undo: None };
        let one = height(&Feed { asks: vec![Ask::File(need)], ..Default::default() });
        assert!(one > empty);
        let live = height(&Feed { live: vec![Live { leaf: Some(1), name: "a".into(), what: "b".into(), steps: None }], ..Default::default() });
        assert_eq!(live, empty + 35. + LIVE_H);
    }
}
