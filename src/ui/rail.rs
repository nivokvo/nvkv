//! Колонка режимов слева: выезжает, когда указатель подходит к краю окна,
//! и меняет, что показывает сайдбар: всё, только чаты, только терминалы или
//! статистику из ~/.config/tty7/stats.json (его пишет ~/bin/nvkv-stats).

use std::cell::RefCell;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

use gpui::{
    Animation, AnimationExt as _, AnyElement, Context, FontWeight, Task,
    Window, div, prelude::*, px,
};
use gpui_component::tooltip::Tooltip;
use gpui_component::{ActiveTheme as _, Icon, h_flex, v_flex};
use serde_json::Value;

use crate::ui::app::Tty7App;
use crate::ui::screen::Screen;

use crate::ui::kit;

pub(crate) const WIDTH: f32 = kit::RAIL_WIDTH;
// 1205c:rail: числа в kit
const EDGE: f32 = kit::RAIL_EDGE;
const INSET: f32 = kit::RAIL_INSET;
const OPEN_DELAY: Duration = kit::RAIL_OPEN_DELAY;
const HIDE_DELAY: Duration = kit::RAIL_HIDE_DELAY;
/// Насколько растёт рамка окна: колонка с полями слева, полоса сверху.
pub(crate) const GROW_X: f32 = kit::RAIL_COL;
/// Светофор стоит на TITLE_STRIP_CENTRE от верха окна: полоса вдвое выше, и он по её центру.
const GROW_Y: f32 = kit::RAIL_STRIP;
const REFRESH: Duration = Duration::from_secs(60);
/// Старше этого файл статистики показан приглушённым.
const STALE: Duration = Duration::from_secs(180);
const NO_DATA: &str = "нет данных";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Mode {
    #[default]
    All,
    Chats,
    Terminals,
}

impl Mode {
    pub(crate) fn chats(self) -> bool {
        self != Mode::Terminals
    }

    pub(crate) fn terminals(self) -> bool {
        self != Mode::Chats
    }

    fn key(self) -> &'static str {
        match self {
            Mode::All => "all",
            Mode::Chats => "chats",
            Mode::Terminals => "terminals",
        }
    }

    fn parse(text: &str) -> Self {
        let v: Value = serde_json::from_str(text).unwrap_or_default();
        match v.get("mode").and_then(Value::as_str) {
            Some("chats") => Mode::Chats,
            Some("terminals") => Mode::Terminals,
            _ => Mode::All,
        }
    }
}

/// Когда колонка на экране. Каждое изменение наведения отменяет таймер,
/// заведённый раньше: у таймера номер, и сработает только последний.
#[derive(Debug, Default)]
pub(crate) struct Reveal {
    open: bool,
    edge: bool,
    panel: bool,
    epoch: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Part {
    Edge,
    Panel,
}

impl Reveal {
    /// Таймер, который надо завести: через сколько и с каким номером.
    pub(crate) fn hover(&mut self, part: Part, on: bool) -> Option<(Duration, u64)> {
        match part {
            Part::Edge => self.edge = on,
            Part::Panel => self.panel = on,
        }
        self.epoch += 1;
        match (self.edge || self.panel, self.open) {
            (true, false) => Some((OPEN_DELAY, self.epoch)),
            (false, true) => Some((HIDE_DELAY, self.epoch)),
            _ => None,
        }
    }

    /// Таймер сработал. true, если колонка поменяла видимость.
    pub(crate) fn fire(&mut self, epoch: u64) -> bool {
        let want = self.edge || self.panel;
        if epoch != self.epoch || want == self.open {
            return false;
        }
        self.open = want;
        true
    }

    pub(crate) fn is_open(&self) -> bool {
        self.open
    }

    /// Для отладки: открыть или закрыть без указателя.
    fn force(&mut self, open: bool) {
        self.epoch += 1;
        self.open = open;
    }
}

pub(crate) struct Rail {
    pub(crate) mode: Mode,
    pub(crate) stats: bool,
    /// Настройки открыты из колонки: рисуются в основной области.
    pub(crate) settings_here: bool,
    /// 1205d:app: экран из NVKV_SCREEN; восстановление вкладок не уводит с него до первого ввода.
    pub(crate) hold_screen: bool,
    boot: Option<String>,
    reveal: Reveal,
    /// Сколько раз колонка выезжала или уезжала: ключ анимации.
    flips: usize,
    /// 1205c:rail: где колонка стоит сейчас и откуда поехала в последний раз:
    /// прерванный выезд продолжается с места, а не прыгает к краю.
    slide_x: std::rc::Rc<std::cell::Cell<f32>>,
    slide_from: f32,
    /// NVKV_RAIL_OPEN=1 держит колонку открытой; =stats и =settings открывают страницу (для снимков).
    pinned: bool,
    cache: RefCell<Option<(Instant, Stats)>>,
    refresher: Option<Task<()>>,
    frame: Frame,
    grow: bool,
    /// Ширина сайдбара, когда он показан: рама обнимает только его.
    pub side: Option<f32>,
    /// 1205c:rail: сайдбар и терминал склеены одним стеклом (панели не разведены).
    pub glued: bool,
    /// 1205d:app: новый вид: колонка стоит всегда, слева от сайдбара; окно не растёт.
    pub(crate) still: bool,
}

/// Рамка окна, выросшая под колонку. base — размер содержимого до роста:
/// он не меняется, поэтому сетка терминала не пересчитывается.
// 1205d:app: доля раскрытия рамы для тех, кто красит с ней в тон (полоса сверху)
impl Rail {
    pub(crate) fn frame_p(&self) -> f32 {
        if self.still { 1. } else { self.frame.p.clamp(0., 1.) }
    }
}

#[derive(Default)]
struct Frame {
    p: f32,
    anchor: Option<[f64; 4]>,
    base: Option<(f32, f32)>,
    task: Option<Task<()>>,
}

thread_local! {
    /// Рост рамки по окнам: при запоминании геометрии он вычитается.
    static GROWN: RefCell<std::collections::HashMap<gpui::WindowId, (f32, f32)>> =
        RefCell::default();
    /// 1205d:app: окна, где колонка стоит всегда: рама раскрыта, но рамку окна не растили,
    /// поэтому в GROWN их нет и запоминаемая геометрия не урезается.
    static STILL: RefCell<std::collections::HashSet<gpui::WindowId>> = RefCell::default();
}

/// Скругление карточки сайдбара: в раскрытой раме оно меньше рамы.
pub(crate) fn card_radius(base: f32, p: f32) -> f32 {
    base + (kit::RAIL_CARD_RADIUS - base) * p.clamp(0., 1.)
}

/// Насколько раскрыта рама у этого окна, от 0 до 1.
pub(crate) fn grown(window: &Window) -> f32 {
    let id = window.window_handle().window_id();
    if STILL.with(|s| s.borrow().contains(&id)) {
        return 1.; // 1205d:app
    }
    GROWN.with(|m| m.borrow().get(&id).map_or(0., |(dx, _)| dx / GROW_X))
}

/// Геометрия окна без колонки: расширенную рамку не запоминаем.
pub(crate) fn unexpand(window: &Window, mut b: gpui::Bounds<gpui::Pixels>) -> gpui::Bounds<gpui::Pixels> {
    let id = window.window_handle().window_id();
    if let Some((dx, dy)) = GROWN.with(|m| m.borrow().get(&id).copied()) {
        b.origin.x += px(dx);
        b.origin.y += px(dy);
        b.size.width -= px(dx);
        b.size.height -= px(dy);
    }
    b
}

// 1205c:rail3: углы прежней области (tl, tr, br, bl) внутри тела со скруглением r, сдвинутой на dx, dy.
/// Правый и нижний края у неё общие с телом; угол, который попадает в скругление
/// тела, скруглён так, чтобы касаться его изнутри: ни прямого угла, ни второго контура.
pub(crate) fn inner_radii(r: f32, dx: f32, dy: f32) -> [f32; 4] {
    [kit::RAIL_INNER_RADIUS.max(r - dx.min(dy)), (r - dy).max(0.), r, (r - dx).max(0.)]
}

// 1205c:rail3: светофор: в закрытом окне на своём месте, в раме по центру полосы и левым краем на плитках колонки.
pub(crate) fn lights_at(p: f32) -> gpui::Point<gpui::Pixels> {
    let home = crate::ui::theme::traffic_light_position();
    let p = p.clamp(0., 1.);
    let to = (kit::RAIL_LIGHTS_X, (GROW_Y - crate::ui::theme::TRAFFIC_LIGHT_BUTTON_H) / 2.);
    gpui::point(home.x + px((to.0 - home.x.as_f32()) * p), home.y + px((to.1 - home.y.as_f32()) * p))
}

// 1205d:app: в новом виде светофор над значками, по центру колонки, как в прототипе (.lights).
// На снимке macOS 26 кнопки идут с шагом 23, а не 20: видимый светофор шириной 60, не TRAFFIC_LIGHTS_W.
const LIGHTS_SEEN_W: f32 = 60.;
fn still_lights() -> gpui::Point<gpui::Pixels> {
    gpui::point(
        px((kit::RAIL_COL - LIGHTS_SEEN_W) / 2.),
        px((GROW_Y - crate::ui::theme::TRAFFIC_LIGHT_BUTTON_H) / 2.),
    )
}

// 1205d:app: где светофор стоит в покое: над колонкой в новом виде, иначе на месте по умолчанию.
pub(crate) fn lights_home(window: &gpui::Window) -> gpui::Point<gpui::Pixels> {
    let id = window.window_handle().window_id();
    match STILL.with(|s| s.borrow().contains(&id)) {
        true => still_lights(),
        false => crate::ui::theme::traffic_light_position(),
    }
}

// 1205d:app: колонка нового вида по прототипу (.rb): плитка 40; первый значок на 64 от верха окна
// (отступ 18, светофор 20, поле 22 и gap 4 колонки).
const STILL_TILE: f32 = 46.; // 1205d:app — плитки и значки крупнее, как в эталоне
const STILL_ICON: f32 = 22.;
const STILL_GAP: f32 = 10.;
const SIDE_LIFT: f32 = 0.3;
const STILL_TOP: f32 = 64.;

/// Рамка окна в координатах экрана, если слева и сверху есть место расти.
#[cfg(target_os = "macos")]
fn room(window: &Window) -> Option<[f64; 4]> {
    if window.is_fullscreen() {
        return None;
    }
    let w = crate::ui::miniature::native(window)?;
    // В Stage Manager окно стоит в сцене, и рамку двигать не надо.
    let stage = objc2_foundation::NSUserDefaults::initWithSuiteName(
        <objc2_foundation::NSUserDefaults as objc2::AnyThread>::alloc(),
        Some(objc2_foundation::ns_string!("com.apple.WindowManager")),
    )
    .is_some_and(|d| d.boolForKey(objc2_foundation::ns_string!("GloballyEnabled")));
    if w.isZoomed() || stage {
        return None;
    }
    // 1205c:rail: видимая область того экрана, где окно (мониторов может быть несколько)
    let (f, v) = (w.frame(), w.screen()?.visibleFrame());
    let (f, v) = (
        [f.origin.x, f.origin.y, f.size.width, f.size.height],
        [v.origin.x, v.origin.y, v.size.width, v.size.height],
    );
    fits(f, v).then_some(f)
}

#[cfg(not(target_os = "macos"))]
fn room(_: &Window) -> Option<[f64; 4]> {
    None
}

/// NVKV_SLOWMO=10: движение рамки в 10 раз медленнее, для кадров.
fn slowmo() -> f32 {
    std::env::var("NVKV_SLOWMO").ok().and_then(|v| v.parse().ok()).unwrap_or(1f32).max(1.)
}

#[cfg(target_os = "macos")]
type Native = objc2::rc::Retained<objc2_app_kit::NSWindow>;
#[cfg(not(target_os = "macos"))]
type Native = ();

#[cfg(target_os = "macos")]
fn native(window: &Window) -> Option<Native> {
    crate::ui::miniature::native(window)
}

#[cfg(not(target_os = "macos"))]
fn native(_: &Window) -> Option<Native> {
    None
}

/// Вне update: setFrame синхронно зовёт resize gpui, а тот берёт App.
#[cfg(target_os = "macos")]
fn set_frame(w: &Native, a: [f64; 4], p: f32) {
    use objc2_foundation::{NSPoint, NSRect, NSSize};
    // Правый и нижний края стоят: x уходит влево, высота растёт вверх.
    let g = grown_frame(a, p);
    w.setFrame_display(NSRect::new(NSPoint::new(g[0], g[1]), NSSize::new(g[2], g[3])), true);
}

#[cfg(not(target_os = "macos"))]
fn set_frame(_: &Native, _: [f64; 4], _: f32) {}

impl Rail {
    pub(crate) fn load() -> Self {
        let pin = std::env::var("NVKV_RAIL_OPEN").unwrap_or_default();
        let text = state_path().and_then(|p| std::fs::read_to_string(p).ok());
        let mode = text.as_deref().map_or(Mode::All, Mode::parse);
        Self {
            mode,
            grow: wants_grow(std::env::var("NVKV_RAIL_GROW").ok().as_deref(), text.as_deref()), // 1205c:rail
            stats: false,
            settings_here: false,
            hold_screen: false,
            boot: Some(pin.clone())
                .filter(|p| p == "stats" || p == "settings")
                .or_else(|| std::env::var("NVKV_SCREEN").ok()) // 1205d:rail
                .or_else(|| std::env::var("NVKV_RAIL_DEBUG").ok().filter(|v| v == "1").map(|_| "debug".into())),
            reveal: Reveal::default(),
            flips: 0,
            slide_x: std::rc::Rc::new(std::cell::Cell::new(-kit::RAIL_WIDTH - kit::RAIL_HIDE_GAP)), // 1205c:rail
            slide_from: -kit::RAIL_WIDTH - kit::RAIL_HIDE_GAP,
            pinned: pin == "1",
            cache: RefCell::new(None),
            refresher: None,
            frame: Frame::default(),
            side: None,
            glued: true,
            still: false,
        }
    }

    fn open(&self) -> bool {
        self.pinned || self.reveal.is_open()
    }

    fn stats_now(&self) -> Stats {
        let mut cache = self.cache.borrow_mut();
        if let Some((at, s)) = cache.as_ref()
            && at.elapsed() < Duration::from_secs(2)
        {
            return s.clone();
        }
        let path = stats_path();
        let text = path.as_ref().and_then(|p| std::fs::read_to_string(p).ok());
        let mut s = parse_stats(text.as_deref());
        s.stale = path
            .and_then(|p| std::fs::metadata(p).ok()?.modified().ok())
            .and_then(|m| SystemTime::now().duration_since(m).ok())
            .is_some_and(|age| age > STALE);
        *cache = Some((Instant::now(), s.clone()));
        s
    }
}

fn state_path() -> Option<PathBuf> {
    crate::core::config::config_path("rail.json")
}

/// rail.json {"grow": true}: окно растёт под колонку; иначе колонка выезжает поверх.
/// 1205c:rail: рама включена, пока rail.json не скажет "grow": false (или NVKV_RAIL_GROW=0).
fn wants_grow(env: Option<&str>, file: Option<&str>) -> bool {
    if let Some(e) = env {
        return e != "0";
    }
    let off = file
        .and_then(|t| serde_json::from_str::<Value>(t).ok())
        .is_some_and(|v| v.get("grow") == Some(&Value::Bool(false)));
    !off
}

/// 1205c:rail: хватает ли места расти влево и вверх (f — окно, v — видимая область его экрана).
fn fits(f: [f64; 4], v: [f64; 4]) -> bool {
    f[0] - GROW_X as f64 >= v[0]
        && f[1] + f[3] + GROW_Y as f64 <= v[1] + v[3]
}

/// Рамка окна, выросшая на долю p: правый и нижний края стоят.
fn grown_frame(a: [f64; 4], p: f32) -> [f64; 4] {
    let (gx, gy) = ((GROW_X * p) as f64, (GROW_Y * p) as f64);
    [a[0] - gx, a[1], a[2] + gx, a[3] + gy]
}

/// Обратно: рамка без роста по текущей. Окно успели двигать, и закрытие
/// возвращает его туда, где оно стоит, а не туда, где оно было.
fn without_growth(cur: [f64; 4], p: f32) -> [f64; 4] {
    let (gx, gy) = ((GROW_X * p) as f64, (GROW_Y * p) as f64);
    [cur[0] + gx, cur[1], cur[2] - gx, cur[3] - gy]
}

fn stats_path() -> Option<PathBuf> {
    crate::core::config::config_path("stats.json")
}

// --- stats.json ---

/// Плитка «Сегодня»: крупная цифра, подпись, неделя мелко.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Tile {
    pub(crate) label: &'static str,
    pub(crate) value: String,
    pub(crate) week: String,
}

/// Строка с полосой: лимит или чат. frac от 0 до 1.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Bar {
    pub(crate) label: String,
    pub(crate) frac: f32,
    pub(crate) note: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Stats {
    pub(crate) tiles: Vec<Tile>,
    pub(crate) tokens: String,
    pub(crate) limits: Vec<Bar>,
    pub(crate) chats: Vec<Bar>,
    pub(crate) board: Vec<(String, String)>,
    /// «10:30» из поля updated.
    pub(crate) updated: Option<String>,
    pub(crate) stale: bool,
}

/// Разбор stats.json (формат: orchestration/STATS-SPEC.md). Нет файла, раздела
/// или поля: «—» и «нет данных», никогда не падает.
pub(crate) fn parse_stats(text: Option<&str>) -> Stats {
    let v: Value = text
        .and_then(|t| serde_json::from_str(t).ok())
        .filter(Value::is_object)
        .unwrap_or_default();
    let num = |o: Option<&Value>, k: &str| o?.get(k)?.as_f64();
    let (today, week) = (v.get("today"), v.get("week"));
    let tiles = [
        ("Расход", "usd", dollars as fn(f64) -> String, round_dollars as fn(f64) -> String),
        ("Агенты", "agent_seconds", hours, hours),
        ("Чаты", "chats", count, count),
        ("Ходы", "turns", count, count),
    ]
    .map(|(label, key, big, small)| Tile {
        label,
        value: num(today, key).map_or("—".into(), big),
        week: format!("за неделю: {}", num(week, key).map_or(NO_DATA.into(), small)),
    })
    .into();
    let tokens = format!(
        "Токены: {} сегодня, {} за неделю",
        num(today, "tokens").map_or(NO_DATA.into(), millions),
        num(week, "tokens").map_or(NO_DATA.into(), millions),
    );
    let l = v.get("limits");
    let limit = |pct: &str, reset: &str, label: &str, day: bool| {
        let p = num(l, pct);
        let note = match (p, num(l, reset).and_then(|r| clock(r as i64, day))) {
            (None, _) => "—".to_string(),
            (Some(p), Some(at)) => format!("{p:.0} % · до {at}"),
            (Some(p), None) => format!("{p:.0} %"),
        };
        Bar { label: label.into(), frac: (p.unwrap_or(0.) / 100.).clamp(0., 1.) as f32, note }
    };
    let limits = match l.is_some_and(Value::is_object) {
        true => vec![
            limit("five_hour_pct", "five_hour_reset", "5 часов", false),
            limit("week_pct", "week_reset", "Неделя", true),
        ],
        false => vec![],
    };
    let list = |key: &str| v.get(key).and_then(Value::as_array).cloned().unwrap_or_default();
    let top: Vec<(String, f64)> = list("by_chat")
        .iter()
        .filter_map(|c| {
            let title = c.get("title")?.as_str()?.trim_start_matches("# ").to_string();
            Some((title, num(Some(c), "minutes").unwrap_or(0.)))
        })
        .take(10)
        .collect();
    let most = top.iter().map(|(_, m)| *m).fold(0., f64::max);
    let chats = top
        .into_iter()
        .map(|(label, m)| Bar {
            label,
            frac: if most > 0. { (m / most) as f32 } else { 0. },
            note: hours(m * 60.),
        })
        .collect();
    let board = list("board")
        .iter()
        .filter_map(|b| {
            let value = match b.get("value")? {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            Some((b.get("name")?.as_str()?.to_string(), value))
        })
        .collect();
    let updated = v
        .get("updated")
        .and_then(Value::as_str)
        .and_then(|s| s.get(11..16))
        .map(str::to_string);
    Stats { tiles, tokens, limits, chats, board, updated, stale: false }
}

fn round_dollars(n: f64) -> String {
    format!("${n:.0}")
}

fn count(n: f64) -> String {
    format!("{n:.0}")
}

/// 182838558 → «182,8 млн», 950000 → «950 тыс».
fn millions(n: f64) -> String {
    let short = |x: f64, unit: &str| {
        let s = format!("{x:.1}");
        format!("{} {unit}", s.trim_end_matches(".0").replace('.', ","))
    };
    match n {
        n if n >= 999_950. => short(n / 1e6, "млн"),
        n if n >= 1_000. => format!("{:.0} тыс", n / 1e3),
        n => format!("{n:.0}"),
    }
}

/// 26696 → «7 ч 24 м», 600 → «10 м».
fn hours(secs: f64) -> String {
    let m = (secs / 60.).round() as i64;
    match m / 60 {
        0 => format!("{m} м"),
        h => format!("{h} ч {} м", m % 60),
    }
}

fn dollars(n: f64) -> String {
    format!("${n:.2}").replace('.', ",")
}

/// «13:20», для недели «вс 13:20». Прошедший сброс не показываем.
fn clock(at: i64, day: bool) -> Option<String> {
    const DAYS: [&str; 7] = ["вс", "пн", "вт", "ср", "чт", "пт", "сб"];
    if at <= crate::core::config::unix_now() as i64 {
        return None;
    }
    let (d, h, m) = crate::core::chats::local_time(at)?;
    Some(match (day, DAYS.get(d)) {
        (true, Some(d)) => format!("{d} {h}:{m:02}"),
        _ => format!("{h}:{m:02}"),
    })
}

// --- колонка ---

/// 1205d:rail: четыре раздела колонки: какой экран открывают и какой фильтр ставят списку.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Section {
    Agents,
    Terminal,
    Stats,
    Settings,
}

const SECTIONS: [(Section, &str, &str, &str); 4] = [
    (Section::Agents, "rail-agents", "Чаты и оркестраторы", "icons/rail-spark.svg"), // 1205d:app
    (Section::Terminal, "rail-terminal", "Терминал", "icons/rail-term.svg"),
    (Section::Stats, "rail-stats", "Статистика", "icons/rail-bars.svg"),
    (Section::Settings, "rail-settings", "Настройки", "icons/rail-settings.svg"),
];

impl Section {
    /// Чья плитка горит на этом экране.
    pub(crate) fn of(screen: &Screen) -> Self {
        match screen {
            Screen::Home | Screen::Chat(_) | Screen::Orch(_) => Section::Agents,
            Screen::Tabs => Section::Terminal,
            Screen::Stats => Section::Stats,
            Screen::Settings => Section::Settings,
        }
    }

    fn screen(self) -> Screen {
        match self {
            Section::Agents => Screen::Home,
            Section::Terminal => Screen::Tabs,
            Section::Stats => Screen::Stats,
            Section::Settings => Screen::Settings,
        }
    }

    fn mode(self) -> Option<Mode> {
        match self {
            Section::Agents => Some(Mode::Chats),
            Section::Terminal => Some(Mode::Terminals),
            Section::Stats | Section::Settings => None,
        }
    }
}

/// Значки колонки, подключены в assets.rs.
pub(crate) fn icon(path: &str) -> Option<&'static [u8]> {
    Some(match path {
        "icons/rail-all.svg" => include_bytes!("../../assets/icons/rail-all.svg"),
        "icons/rail-chats.svg" => include_bytes!("../../assets/icons/rail-chats.svg"),
        "icons/rail-stats.svg" => include_bytes!("../../assets/icons/rail-stats.svg"),
        "icons/rail-settings.svg" => include_bytes!("../../assets/icons/rail-settings.svg"),
        "icons/nvkv-mark.svg" => include_bytes!("../../assets/icons/nvkv-mark.svg"), // 1205c:rail3
        // 1212:daisy — значок оркестратора; без строки здесь иконка рисовалась пустой
        "icons/orch-daisy.svg" => include_bytes!("../../assets/icons/orch-daisy.svg"),
        "icons/orch-graph.svg" => include_bytes!("../../assets/icons/orch-graph.svg"),
        // 1205d:app: «spark» и «bars» прототипа
        "icons/rail-spark.svg" => br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><path d="M12 3c.6 4.6 3.4 7.4 9 9-5.6 1.6-8.4 4.4-9 9-.6-4.6-3.4-7.4-9-9 5.6-1.6 8.4-4.4 9-9Z"/></svg>"#,
        "icons/rail-term.svg" => br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><polyline points="4 17 10 11 4 5"/><line x1="12" x2="20" y1="19" y2="19"/></svg>"#,
        "icons/rail-bars.svg" => br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><line x1="18" x2="18" y1="20" y2="10"/><line x1="12" x2="12" y1="20" y2="4"/><line x1="6" x2="6" y1="20" y2="14"/></svg>"#,
        _ => return None,
    })
}

/// 1205b:fix: потолок на один запуск nvkv-stats.
const STATS_CAP: Duration = Duration::from_secs(30);

/// 1205b:fix: запустить и ждать не дольше `cap`; не уложился: убит, `None`.
fn run_capped(cmd: &mut std::process::Command, cap: Duration) -> Option<std::process::ExitStatus> {
    let mut child = cmd.spawn().ok()?;
    let end = std::time::Instant::now() + cap;
    loop {
        if let Ok(Some(status)) = child.try_wait() {
            return Some(status);
        }
        if std::time::Instant::now() >= end {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

impl Tty7App {
    pub(crate) fn set_rail_mode(&mut self, mode: Mode, cx: &mut Context<Self>) {
        if self.rail.mode != mode {
            self.rail.mode = mode;
            if let Some(p) = state_path() {
                // Остальные ключи (grow) сохраняем.
                let mut v: Value = std::fs::read_to_string(&p)
                    .ok()
                    .and_then(|t| serde_json::from_str(&t).ok())
                    .filter(Value::is_object)
                    .unwrap_or_else(|| serde_json::json!({}));
                v["mode"] = mode.key().into();
                let _ = std::fs::write(p, format!("{v}\n"));
            }
        }
        self.reveal_sidebar(cx);
        cx.notify();
    }

    pub(crate) fn toggle_rail_stats(&mut self, cx: &mut Context<Self>) {
        // 1205d:rail: статистика — экран; повторно закрывает домой
        let to = if self.screen == Screen::Stats { Screen::Home } else { Screen::Stats };
        self.open_screen(to, cx);
    }

    /// 1205d:rail: плитка колонки: фильтр списка и экран.
    pub(crate) fn rail_go(&mut self, section: Section, window: &mut Window, cx: &mut Context<Self>) {
        if section == Section::Settings {
            return self.open_settings_here(window, cx);
        }
        if let Some(mode) = section.mode() {
            self.set_rail_mode(mode, cx);
        }
        // 1205d:app: вкладок нет — терминал открывает первую, иначе экран вкладок пуст и показан дом
        if section == Section::Terminal && self.tabs.is_empty() {
            return self.new_tab(window, cx);
        }
        self.open_screen(section.screen(), cx);
    }

    /// 1205d:rail: зовёт open_screen: обновление статистики идёт, только пока её экран открыт.
    pub(crate) fn sync_rail_stats(&mut self, on: bool, cx: &mut Context<Self>) {
        if !on {
            self.rail.stats = false;
            self.rail.refresher = None;
        } else if self.rail.refresher.is_none() {
            self.rail.stats = true;
            self.rail.refresher = Some(self.refresh_stats(cx));
        }
    }

    /// 1205b:fix: страница закрыта любым путём: фоновое обновление стоит.
    pub(crate) fn close_rail_stats(&mut self) {
        self.rail.stats = false;
        self.rail.refresher = None;
        if self.screen == Screen::Stats {
            self.screen = Screen::Tabs; // 1205d:rail
        }
    }

    fn reveal_sidebar(&mut self, cx: &mut Context<Self>) {
        if !self.left_panel_open(cx) && !self.tabs.is_empty() {
            self.toggle_left_panel(cx);
        }
    }

    /// Пока вид на экране: nvkv-stats сразу и раз в минуту. Нет скрипта или
    /// он упал: остаётся старый файл.
    fn refresh_stats(&self, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |app, cx| {
            loop {
                let ran = cx
                    .background_executor()
                    .spawn(async {
                        let script = std::env::home_dir()?.join("bin/nvkv-stats");
                        let mut cmd = std::process::Command::new(script);
                        cmd.stdout(std::process::Stdio::null())
                            .stderr(std::process::Stdio::null());
                        run_capped(&mut cmd, STATS_CAP) // 1205b:fix
                    })
                    .await;
                let gone = app
                    .update(cx, |app, cx| {
                        if ran.is_some() {
                            app.rail.cache.replace(None);
                            cx.notify();
                        }
                    })
                    .is_err();
                if gone {
                    return;
                }
                cx.background_executor().timer(REFRESH).await;
            }
        })
    }

    fn rail_hover(&mut self, part: Part, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.rail.still {
            return; // 1205d:app: колонка и так на месте
        }
        let Some((delay, epoch)) = self.rail.reveal.hover(part, on) else {
            return;
        };
        cx.spawn_in(window, async move |app, cx| {
            cx.background_executor().timer(delay).await;
            let _ = app.update_in(cx, |app, window, cx| {
                if app.rail.reveal.fire(epoch) {
                    app.rail_flip(window, cx);
                }
            });
        })
        .detach();
    }

    /// Колонка открылась или закрылась: рамка растёт, если есть куда, иначе
    /// колонка выезжает поверх края сайдбара.
    fn rail_flip(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.rail.reveal.is_open();
        let f = &mut self.rail.frame;
        let side = self.rail.side.is_some();
        if open && self.rail.grow && side && f.base.is_none() && f.task.is_none() {
            if let Some(anchor) = room(window) {
                let v = window.viewport_size();
                f.anchor = Some(anchor);
                f.base = Some((v.width.as_f32(), v.height.as_f32()));
            }
        }
        match f.base.is_some() {
            true => self.rail_grow(if open { 1. } else { 0. }, window, cx),
            false => {
                self.rail.slide_from = self.rail.slide_x.get(); // 1205c:rail
                self.rail.flips += 1;
            }
        }
        cx.notify();
    }

    fn rail_grow(&mut self, to: f32, window: &mut Window, cx: &mut Context<Self>) {
        let from = self.rail.frame.p;
        // 1205c:rail: окно успели подвинуть: закрытие возвращает его туда, где оно стоит.
        #[cfg(target_os = "macos")]
        if let (Some(w), true) = (native(window), self.rail.frame.anchor.is_some()) {
            let c = w.frame();
            self.rail.frame.anchor =
                Some(without_growth([c.origin.x, c.origin.y, c.size.width, c.size.height], from));
        }
        // Под NVKV_SLOWMO движение видно и на батарее: это для кадров.
        let calm = (crate::ui::glass::reduce_motion() || !crate::ui::power::now().animate)
            && slowmo() == 1.;
        let start = Instant::now();
        self.rail.frame.task = Some(cx.spawn_in(window, async move |app, cx| {
            loop {
                let t = match calm {
                    true => 1.,
                    // Закрытие короче раскрытия.
                    false => {
                        let span = if to == 0. { kit::FAST } else { kit::RAIL_OPEN };
                        start.elapsed().as_secs_f32() / (span.as_secs_f32() * slowmo())
                    }
                };
                // 1205c:rail: раскрытие с мягкой пружиной, закрытие без перелёта
                let e = if to == 0. { kit::ease(t) } else { kit::spring(t) };
                let p = from + (to - from) * e;
                let done = t >= 1.;
                let step = app.update_in(cx, |app, window, cx| {
                    #[cfg(target_os = "macos")]
                    window.set_traffic_light_position(lights_at(p)); // 1205c:rail3
                    let f = &mut app.rail.frame;
                    f.p = p;
                    let at = f.anchor.zip(native(window));
                    let id = window.window_handle().window_id();
                    GROWN.with(|m| m.borrow_mut().insert(id, (GROW_X * p, GROW_Y * p)));
                    if done {
                        f.task = None;
                        if to == 0. {
                            *f = Frame::default();
                            GROWN.with(|m| m.borrow_mut().remove(&id));
                        }
                    }
                    cx.notify();
                    at
                });
                let Ok(at) = step else { return };
                if let Some((a, w)) = at {
                    set_frame(&w, a, p);
                }
                if done {
                    return;
                }
                cx.background_executor().timer(kit::RAIL_TICK).await;
            }
        }));
    }

    /// Насколько содержимое сдвинуто от угла окна: живой размер минус базовый,
    /// так содержимое стоит на месте даже кадром раньше рамки.
    pub(crate) fn rail_inset(&mut self, window: &Window, cx: &App) -> (f32, f32) {
        // 1205d:app: новый вид: колонка стоит всегда, содержимое сдвинуто на её ширину
        let still = crate::ui::chats::proto(cx);
        if still != self.rail.still {
            self.rail.still = still;
            let id = window.window_handle().window_id();
            STILL.with(|s| match still {
                true => s.borrow_mut().insert(id),
                false => s.borrow_mut().remove(&id),
            });
            #[cfg(target_os = "macos")]
            if !still {
                window.set_traffic_light_position(lights_at(self.rail.frame.p));
            }
        }
        if still {
            // каждый кадр: смена темы ставит светофор на прежнее место (theme.rs)
            #[cfg(target_os = "macos")]
            window.set_traffic_light_position(still_lights());
            // 1205d:app: Г — колонка слева и полоса сверху, высотой со светофор
            return (GROW_X, GROW_Y);
        }
        let Some((w, h)) = self.rail.frame.base else {
            return (0., 0.);
        };
        let v = window.viewport_size();
        // Окно тянут руками: рама просто закрывается, окно остаётся как есть.
        let f = &self.rail.frame;
        let (ex, ey) = (v.width.as_f32() - w - GROW_X, v.height.as_f32() - h - GROW_Y);
        if f.task.is_none() && f.p == 1. && (ex.abs() > 1. || ey.abs() > 1.) {
            self.rail.frame = Frame::default();
            let id = window.window_handle().window_id();
            GROWN.with(|m| m.borrow_mut().remove(&id));
            self.rail.reveal.force(false);
            #[cfg(target_os = "macos")]
            window.set_traffic_light_position(lights_at(0.)); // 1205c:rail3
            return (0., 0.);
        }
        // 1205c:rail3: окно растёт только влево и вверх, правый и нижний края стоят
        ((v.width.as_f32() - w).max(0.), (v.height.as_f32() - h).max(0.))
    }

    // 1205c:rail3: насколько поднят верх панели терминала: на всю полосу, пока панели склеены.
    pub(crate) fn rail_lift(&self, window: &Window) -> f32 {
        match (self.rail.glued, self.rail.frame.base) {
            (true, Some((_, h))) => (window.viewport_size().height.as_f32() - h).max(0.),
            _ => 0.,
        }
    }

    // 1205c:rail3: поиск едет из строки вкладок в центр полосы над терминалом вместе с ростом.
    pub(crate) fn rail_search_shift(&self, window: &Window) -> f32 {
        let lift = self.rail_lift(window);
        lift / GROW_Y * (crate::ui::app::TITLE_STRIP_CENTRE + lift / 2.)
    }

    /// Полоска у левого края и сама колонка, поверх всего окна.
    pub(crate) fn rail_overlay(
        &self,
        (dx, dy): (f32, f32),
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let top = crate::ui::app::TITLE_BAR_HEIGHT;
        let open = self.rail.open();
        let theme = cx.theme();
        let accent = theme.drag_border;
        let still = self.rail.still; // 1205d:app
        let grown = self.rail.frame.base.is_some() || still;
        let p = if still { 1. } else { self.rail.frame.p };
        // 1205d:rail: в раме значки крупнее и реже: плитка 36, шаг 48; поверх сайдбара прежние 32
        let (col, tile_px, icon_px, gap_px, radius) = match grown {
            true if still => (GROW_X, STILL_TILE, STILL_ICON, STILL_GAP, kit::CARD_RADIUS),
            true => (GROW_X, kit::RAIL_ACTIVE_TILE, kit::RAIL_ICON, kit::RAIL_PITCH - kit::RAIL_ACTIVE_TILE, kit::RAIL_ACTIVE_RADIUS),
            false => (WIDTH, kit::RAIL_TILE, kit::ICON_RAIL, kit::RAIL_GAP, kit::ROW_RADIUS),
        };
        let ink = theme.foreground.alpha(kit::INK_RAIL);
        let hover = theme.foreground.alpha(kit::RAIL_HOVER_FILL);
        let lit = accent.alpha(kit::RAIL_ACTIVE_FILL);
        // 1205d:app: в новом виде выбранный раздел залит акцентом, значок белый; у оркестратора фиолетовый
        let solid: gpui::Hsla = match self.shown_screen() {
            Screen::Orch(_) => kit::orch(cx), // 1215:grey
            _ => accent,
        };
        // Значки проявляются каскадом сверху вниз.
        let step = kit::RAIL_STAGGER.as_millis() as f32 / kit::RAIL_OPEN.as_millis() as f32;
        let fade = move |i: usize| match grown {
            true => ((p - step * i as f32) / (1. - step * i as f32)).clamp(0., 1.),
            false => 1.,
        };
        // Строка на всю ширину колонки: слева у края черта акцента, посередине плитка.
        let tile = |id: &'static str, tip: &'static str, path: &'static str, on: bool| {
            div()
                .id(id)
                .relative()
                .w(px(col))
                .h(px(tile_px))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .when(on && grown && !still, |row| {
                    row.child(
                        div()
                            .absolute()
                            .left_0()
                            .top(px((tile_px - kit::RAIL_BAR_H) / 2.))
                            .w(px(kit::RAIL_BAR_W))
                            .h(px(kit::RAIL_BAR_H))
                            .rounded(px(kit::RAIL_BAR_W / 2.))
                            .bg(accent),
                    )
                })
                .child(
                    div()
                        .size(px(tile_px))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(radius))
                        .when(on && grown && !still, |t| t.bg(lit))
                        .when(!(on && still), |t| t.hover(move |s| s.bg(hover)))
                        .when(on && still, |t| t.bg(solid))
                        .child(
                            Icon::empty()
                                .path(path)
                                .size(px(icon_px))
                                .text_color(match (on, still) {
                                    (true, true) => kit::on_fill(solid), // 1215:grey
                                    (true, false) => accent,
                                    _ => ink,
                                }),
                        ),
                )
                .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx))
        };
        // 1205d:rail: горит раздел экрана, который виден; настройки внизу колонки
        let here = Section::of(&self.shown_screen());
        let mut items = v_flex().gap(px(gap_px)).items_center().when(grown, |s| s.flex_1());
        for (i, (section, id, tip, path)) in SECTIONS.into_iter().enumerate() {
            if section == Section::Settings {
                items = items.child(match grown {
                    true => div().flex_1(),
                    false => div()
                        .w(px(kit::RAIL_ICON))
                        .h(px(1.))
                        .bg(theme.foreground.alpha(kit::RAIL_RULE_INK)),
                });
            }
            items = items.child(tile(id, tip, path, here == section).opacity(fade(i)).on_click(
                cx.listener(move |this, _, window, cx| this.rail_go(section, window, cx)),
            ));
        }
        let dark = theme.mode.is_dark();
        let panel = v_flex()
            .id("rail-panel")
            .occlude()
            .absolute()
            .top(px(top + kit::RAIL_LIST_TOP))
            .w(px(col))
            .items_center()
            // 1205c:rail: в раме значки стоят прямо на ней, поверх сайдбара они на своей карточке
            .when(!grown, |s| {
                s.py(px(kit::RAIL_PAD_Y))
                    .rounded(px(kit::CARD_RADIUS))
                    .bg(theme.background.alpha(if dark { kit::RAIL_FILL_DARK } else { kit::RAIL_FILL_LIGHT }))
                    .border_1()
                    .border_color(theme.foreground.alpha(kit::CARD_BORDER))
            })
            .on_hover(cx.listener(|this, on: &bool, window, cx| {
                this.rail_hover(Part::Panel, *on, window, cx)
            }))
            .child(items);
        let shown = INSET;
        let hidden = -WIDTH - kit::RAIL_HIDE_GAP;
        let calm = crate::ui::glass::reduce_motion() || !crate::ui::power::now().animate;
        let panel = if grown {
            // В выросшей рамке колонка едет вместе с ней, той же кривой.
            panel
                .top(px(if still { STILL_TOP } else { dy + kit::RAIL_FIRST_TOP }))
                .bottom(px(kit::RAIL_LIGHTS_X)) // 1205d:rail: до низа, чтобы настройки встали внизу
                .left(px(dx - GROW_X))
                .opacity(p.min(1.))
                .into_any_element()
        } else if calm || self.rail.flips == 0 {
            let x = if open { shown } else { hidden };
            self.rail.slide_x.set(x); // 1205c:rail
            panel.left(px(x)).into_any_element()
        } else {
            // 1205c:rail: едет от того места, где стояла; прячется быстрее, чем выезжает.
            let (from, to) = (self.rail.slide_from, if open { shown } else { hidden });
            let at = self.rail.slide_x.clone();
            let span = if open { kit::BASE } else { kit::FAST };
            panel
                .with_animation(
                    ("rail-slide", self.rail.flips),
                    Animation::new(span).with_easing(kit::ease),
                    move |el, t| {
                        let x = from + (to - from) * t;
                        at.set(x);
                        el.left(px(x))
                    },
                )
                .into_any_element()
        };
        let _ = window;
        // В выросшей рамке зона держит колонку на всей левой полосе.
        let (edge_top, edge_w) = match grown {
            true => (0., dx + EDGE),
            false => (top, EDGE),
        };
        div()
            .absolute()
            .top_0()
            .left_0()
            .bottom_0()
            .when(!still, |d| d.child(
                div()
                    .id("rail-edge")
                    .absolute()
                    .top(px(edge_top))
                    .bottom_0()
                    .left_0()
                    .w(px(edge_w))
                    .on_hover(cx.listener(|this, on: &bool, window, cx| {
                        this.rail_hover(Part::Edge, *on, window, cx)
                    })),
            ))
            .child(panel)
            .into_any_element()
    }

    /// 1205c:rail3: сайдбар в раме — одно тело: колонка слева, полоса сверху, тот же
    /// контур и та же заливка, что у закрытого сайдбара. Прежнюю область внутри
    /// отмечает сам сайдбар (светлее, см. inner_fill); вторых контуров и теней нет.
    pub(crate) fn rail_frame(&self, (dx, dy): (f32, f32), window: &Window, cx: &Context<Self>) -> AnyElement {
        let side = dx + self.rail.side.unwrap_or(0.);
        let gap = crate::ui::glass::gap(window, cx);
        let p = if self.rail.still { 1. } else { self.rail.frame.p.clamp(0., 1.) }; // 1205d:app
        let r = card_radius(crate::ui::glass::pane_radius(gap), p);
        let brand_x = kit::RAIL_LIGHTS_X + crate::ui::theme::TRAFFIC_LIGHTS_W + kit::RAIL_BRAND_GAP;
        let dark = cx.theme().mode.is_dark();
        let ink = cx.theme().foreground;
        // Справа и снизу край области — край тела: между ними нет полоски обводки другого тона.
        let (ix, iy) = (dx, dy);
        let [tl, tr, br, bl] = inner_radii(r, ix, iy);
        // 1205d:app: правый нижний угол сайдбара прямой: к нему встык карточка терминала
        let rb = if crate::ui::chats::proto(cx) { 0. } else { r };
        let br = br.min(rb);
        let mut area = div()
            .absolute()
            .left(px(ix))
            .top(px(iy))
            .w(px((side - ix).max(0.)))
            .bottom_0()
            .when(dark, |s| s.bg(ink.alpha(kit::RAIL_TINT_DARK * p)))
            // 1205d:app — сайдбар светлее колонки белым стеклом, как карточка лимитов, без серого налёта
            .when(!dark && self.rail.still, |s| s.bg(kit::on_glass(gpui::white().alpha(SIDE_LIFT), cx)));
        let c = &mut area.style().corner_radii;
        (c.top_left, c.top_right, c.bottom_right, c.bottom_left) =
            (Some(px(tl).into()), Some(px(tr).into()), Some(px(br).into()), Some(px(bl).into()));
        // Светлая тема: налёт на Г — контур тела по часовой, контур области против (кольцо).
        let tint = ink.alpha(kit::RAIL_TINT_LIGHT * p);
        let shade = gpui::canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let at = |x: f32, y: f32| gpui::point(bounds.origin.x + px(x), bounds.origin.y + px(y));
                let h = bounds.size.height.as_f32();
                let (iw, ih) = (side, h);
                let turn = |pb: &mut gpui::PathBuilder, rad: f32, cw: bool, to| match rad > 0. {
                    true => pb.arc_to(gpui::point(px(rad), px(rad)), px(0.), false, cw, to),
                    false => pb.line_to(to),
                };
                let mut pb = gpui::PathBuilder::fill();
                pb.move_to(at(r, 0.));
                pb.line_to(at(side - r, 0.));
                turn(&mut pb, r, true, at(side, r));
                pb.line_to(at(side, h - rb));
                turn(&mut pb, rb, true, at(side - rb, h));
                pb.line_to(at(r, h));
                turn(&mut pb, r, true, at(0., h - r));
                pb.line_to(at(0., r));
                turn(&mut pb, r, true, at(r, 0.));
                pb.move_to(at(ix + tl, iy));
                turn(&mut pb, tl, false, at(ix, iy + tl));
                pb.line_to(at(ix, ih - bl));
                turn(&mut pb, bl, false, at(ix + bl, ih));
                pb.line_to(at(iw - br, ih));
                turn(&mut pb, br, false, at(iw, ih - br));
                pb.line_to(at(iw, iy + tr));
                turn(&mut pb, tr, false, at(iw - tr, iy));
                pb.close();
                if let Ok(path) = pb.build() {
                    window.paint_path(path, tint);
                }
            },
        )
        .absolute()
        .inset_0();
        div()
            .absolute()
            .inset_0()
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(px(side))
                    .when(gap > 0., |s| {
                        s.rounded(px(r)).border_1().border_color(crate::ui::glass::edge(window, cx))
                    })
                    .bg(crate::ui::theme::rail_surface_color(window, cx)),
            )
            .when(!dark && !self.rail.still, |d| d.child(shade)) // 1205d:app — без серого налёта на колонке
            .child(area)
            // 1205d:app: в новом виде колонку от сайдбара отделяет волосяная линия, как в прототипе (.side)
            // 1205d:app — по отзыву Глеба линии нет: колонка и сайдбар — одно стекло
            .when(false && self.rail.still && self.rail.side.is_some(), |d| {
                d.child(div().absolute().left(px(dx)).top_0().bottom_0().w(px(1.)).bg(ink.alpha(kit::CARD_BORDER)))
            })
            // 1205d:app: без полосы сверху (новый вид) знак и «nvkv» стоят в сайдбаре
            .when(dy > 0., |d| d.child(
                // Светофор, знак и слово на одной оси: центр полосы.
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .w(px(side))
                    .h(px(dy))
                    .opacity(p)
                    .flex()
                    .items_center()
                    .pl(px(brand_x))
                    .text_size(px(kit::TEXT_LEAD + 4.)) // 1205d:app: крупнее, по просьбе Глеба
                    .font_weight(FontWeight(kit::W_STRONG))
                    .when_some(crate::ui::chats::sidebar_family(cx), |s, f| s.font_family(f))
                    .text_color(cx.theme().foreground.alpha(kit::INK_ROW))
                    .child(
                        // 1205d:rail: «nvkv» ведёт домой и показывает весь список
                        h_flex()
                            .id("rail-brand")
                            .gap(px(kit::GAP))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.set_rail_mode(Mode::All, cx);
                                this.open_screen(Screen::Home, cx);
                            }))
                            .child(
                                Icon::empty()
                                    .path("icons/nvkv-mark.svg")
                                    .size(px(kit::RAIL_MARK + 16.))
                                    .text_color(cx.theme().drag_border),
                            )
                            .child("nvkv"),
                    ),
            ))
            .into_any_element()
    }

    /// Страница «Статистика» поверх основной области: терминал под ней живёт
    /// и не меняет размер.
    pub(crate) fn rail_stats_page(&self, window: &Window, cx: &App) -> AnyElement {
        let s = self.rail.stats_now();
        let theme = cx.theme();
        let (muted, accent) = (theme.muted_foreground, theme.drag_border);
        let ink = if s.stale { muted } else { theme.foreground };
        let glass = theme.foreground.alpha(kit::CARD_FILL);
        let edge = theme.foreground.alpha(kit::CARD_BORDER);
        let bar_ink = |frac: f32| match frac {
            f if f >= kit::DANGER => theme.danger,
            f if f >= kit::WARN => theme.warning,
            _ => accent,
        };
        let side = if self.sidebar_open(cx) { self.sidebar_px(window, cx) } else { 0. };
        let wide = window.viewport_size().width.as_f32() - side >= 820.;
        let tnum = || gpui::FontFeatures(std::sync::Arc::new(vec![("tnum".to_string(), 1)]));
        let head = |title: &'static str| {
            h_flex()
                .h(px(24.))
                .text_size(px(kit::TEXT_SMALL))
                .font_weight(FontWeight::MEDIUM)
                .text_color(muted)
                .child(title)
        };
        let small = |text: String| div().text_size(px(kit::TEXT_SMALL)).text_color(muted).truncate().child(text);
        let row = |label: String, note: String| {
            h_flex()
                .h(px(28.))
                .px_2()
                .gap(px(kit::GAP))
                .text_size(px(kit::TEXT_BODY))
                .text_color(ink)
                .child(div().flex_1().min_w_0().truncate().child(label))
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(kit::TEXT_SMALL))
                        .text_color(muted)
                        .font_features(tnum())
                        .child(note),
                )
        };
        let none = || row(NO_DATA.into(), String::new()).text_color(muted);
        let card = || {
            v_flex()
                .flex_1()
                .min_w_0()
                .p(px(kit::CARD_PAD))
                .rounded(px(kit::CARD_RADIUS))
                .bg(glass)
                .border_1()
                .border_color(edge)
        };

        let tile = |t: Tile| {
            card()
                .gap(px(4.))
                .child(div().text_size(px(kit::TEXT_SMALL)).text_color(muted).child(t.label))
                .child(
                    div()
                        .text_size(px(kit::TEXT_HERO))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(ink)
                        .font_features(tnum())
                        .truncate()
                        .child(t.value),
                )
                .child(small(t.week))
        };
        let per_row = if wide { 4 } else { 2 };
        let mut tiles = v_flex().gap(px(kit::GAP));
        let mut it = s.tiles.into_iter().peekable();
        while it.peek().is_some() {
            tiles = tiles.child(h_flex().gap(px(kit::GAP)).children(it.by_ref().take(per_row).map(tile)));
        }

        let mut limits = card().gap(px(4.)).child(head("Лимиты"));
        if s.limits.is_empty() {
            limits = limits.child(none());
        }
        for b in s.limits {
            limits = limits.child(
                v_flex()
                    .py(px(6.))
                    .gap(px(6.))
                    .child(row(b.label, b.note).px_0().h(px(20.)))
                    .child(
                        div().h(px(kit::BAR)).w_full().rounded_full().bg(edge).child(
                            div()
                                .h_full()
                                .w(gpui::relative(b.frac))
                                .rounded_full()
                                .bg(bar_ink(b.frac)),
                        ),
                    ),
            );
        }

        let mut chats = card().child(head("Чаты сегодня"));
        if s.chats.is_empty() {
            chats = chats.child(none());
        }
        for b in s.chats {
            chats = chats.child(
                div()
                    .relative()
                    .rounded(px(6.))
                    .overflow_hidden()
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .left_0()
                            .w(gpui::relative(b.frac))
                            .bg(accent.alpha(0.12)),
                    )
                    .child(row(b.label, b.note)),
            );
        }
        let middle = match wide {
            true => h_flex().items_start().gap(px(kit::GAP)).child(limits).child(chats),
            false => v_flex().gap(px(kit::GAP)).child(limits).child(chats),
        };

        let half = s.board.len().div_ceil(2);
        let column = |rows: Vec<(String, String)>| {
            v_flex().flex_1().min_w_0().children(rows.into_iter().map(|(n, v)| row(n, v)))
        };
        let mut board = card().child(head("Доска"));
        if s.board.is_empty() {
            board = board.child(none());
        } else {
            let (left, right) = (s.board[..half].to_vec(), s.board[half..].to_vec());
            board = board.child(match wide {
                true => h_flex().items_start().gap(px(24.)).child(column(left)).child(column(right)),
                false => v_flex().child(column(left)).child(column(right)),
            });
        }

        let updated = s.updated.map(|at| match s.stale {
            true => format!("обновлено в {at}, устарело"),
            false => format!("обновлено в {at}"),
        });
        let title = h_flex()
            .items_baseline()
            .gap(px(12.))
            .child(
                div()
                    .text_size(px(20.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.foreground)
                    .child("Статистика"),
            )
            .child(div().flex_1())
            .children(updated.map(small));
        div()
            .id("rail-stats-page")
            .absolute()
            .inset_0()
            .occlude()
            // Углы как у панели под страницей, чтобы подложка не торчала из скругления.
            .rounded_t(px(kit::CARD_RADIUS))
            .rounded_b(px(crate::ui::glass::pane_radius(crate::ui::glass::gap(window, cx))))
            .bg(crate::ui::theme::overlay_background(cx))
            .overflow_y_scroll()
            .child(
                v_flex()
                    .w_full()
                    .max_w(px(960.))
                    .mx_auto()
                    .px(px(32.))
                    .py(px(28.))
                    .gap(px(kit::GAP * 2.))
                    .child(title)
                    .child(tiles)
                    .child(small(s.tokens))
                    .child(middle)
                    .child(board),
            )
            .into_any_element()
    }

    /// Раз в кадр: настройки из колонки закрылись, отладочный запуск.
    pub(crate) fn rail_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Ждём первую вкладку: её открытие само закрывает страницу.
        if self.tabs.is_empty() {
            return;
        }
        if let Some(boot) = self.rail.boot.take() {
            if boot == "debug" {
                // NVKV_RAIL_DEBUG=1: открыть через 1,5 с и закрыть ещё через 2,5 с, для кадров.
                cx.spawn_in(window, async move |app, cx| {
                    for (wait, open) in [(1500, true), (2500, false)] {
                        cx.background_executor().timer(Duration::from_millis(wait)).await;
                        let _ = app.update_in(cx, |app, window, cx| {
                            app.rail.reveal.force(open);
                            app.rail_flip(window, cx);
                        });
                    }
                })
                .detach();
                return;
            }
            cx.defer_in(window, move |this, window, cx| match boot.as_str() {
                "stats" => this.toggle_rail_stats(cx),
                "settings" => this.open_settings_here(window, cx),
                // 1205d:rail: NVKV_SCREEN
                other => {
                    if let Some(screen) = Screen::parse(other) {
                        this.rail.hold_screen = true; // 1205d:app
                        this.open_screen(screen, cx);
                    }
                }
            });
        }
    }
}

use gpui::App;

#[cfg(test)]
mod tests {
    use super::*;

    // 1205b:fix
    #[test]
    fn a_hung_script_is_killed_at_the_cap() {
        let t = std::time::Instant::now();
        let mut slow = std::process::Command::new("sleep");
        slow.arg("5");
        assert!(run_capped(&mut slow, Duration::from_millis(200)).is_none());
        assert!(t.elapsed() < Duration::from_secs(3));
        let mut quick = std::process::Command::new("true");
        assert!(run_capped(&mut quick, Duration::from_secs(5)).is_some_and(|s| s.success()));
    }

    // 1205c:rail
    #[test]
    fn grows_by_default_and_only_the_file_or_env_turns_it_off() {
        assert!(wants_grow(None, None));
        assert!(wants_grow(None, Some(r#"{"mode":"all"}"#)));
        assert!(wants_grow(None, Some("мусор")));
        assert!(wants_grow(None, Some(r#"{"grow":true}"#)));
        assert!(!wants_grow(None, Some(r#"{"mode":"all","grow":false}"#)));
        assert!(!wants_grow(Some("0"), None));
        assert!(wants_grow(Some("1"), Some(r#"{"grow":false}"#)));
    }

    #[test]
    fn frame_grows_left_and_up_only_where_there_is_room() {
        let screen = [0., 0., 1440., 900.];
        // нормальное окно: места слева и сверху хватает
        assert!(fits([200., 100., 800., 600.], screen));
        // у левого края экрана
        assert!(!fits([GROW_X as f64 - 1., 100., 800., 600.], screen));
        // под строкой меню: верх окна упирается в видимую область
        assert!(!fits([200., 100., 800., 800. - GROW_Y as f64 + 1.], screen));
        // второй монитор слева: видимая область начинается с отрицательного x
        assert!(fits([-1440. + 100., 100., 800., 600.], [-1440., 0., 1440., 900.]));
        assert!(!fits([-1440. + 10., 100., 800., 600.], [-1440., 0., 1440., 900.]));
    }

    #[test]
    fn growth_keeps_right_and_bottom_edges_and_comes_back_exactly() {
        let a = [300., 120., 900., 600.];
        let g = grown_frame(a, 1.);
        // 1205c:rail3: слева на колонку, сверху на полосу; правый и нижний края не двигаются ни на пиксель
        assert_eq!(g[0] + g[2], a[0] + a[2]);
        assert_eq!(g[1], a[1]);
        assert_eq!(g[0], a[0] - GROW_X as f64);
        assert_eq!(g[1] + g[3], a[1] + a[3] + GROW_Y as f64);
        assert_eq!(grown_frame(a, 0.), a);
        for p in [0.25_f32, 0.5, 1.] {
            assert_eq!(without_growth(grown_frame(a, p), p), a);
        }
        // окно подвинули, пока рама раскрыта: возврат идёт от нового места
        let moved = [g[0] + 40., g[1] + 25., g[2], g[3]];
        let back = without_growth(moved, 1.);
        assert_eq!((back[0], back[1]), (a[0] + 40., a[1] + 25.));
        assert_eq!((back[2], back[3]), (a[2], a[3]));
    }

    // 1205c:rail3
    #[test]
    fn inner_area_has_one_inward_corner_and_never_pokes_out_of_the_body() {
        let r = kit::RAIL_CARD_RADIUS;
        // раскрыто: угол внутрь Г 14, справа сверху и слева снизу прямые на прямых краях тела, справа снизу как у тела
        assert_eq!(inner_radii(r, GROW_X, GROW_Y), [kit::RAIL_INNER_RADIUS, 0., r, 0.]);
        // закрыто: все углы как у тела, контур один
        assert_eq!(inner_radii(r, 0., 0.), [r, r, r, r]);
        // середина движения: каждый угол внутри скругления тела (касание изнутри, а не выступ)
        for i in 0..=100 {
            let p = i as f32 / 100. * kit::SPRING_MAX;
            let (dx, dy) = (GROW_X * p, GROW_Y * p);
            let [tl, tr, br, bl] = inner_radii(r, dx, dy);
            // в системе координат угла тела (у каждого угла своя): точки дуги угла области лежат в теле
            let body = |x: f32, y: f32| {
                x >= -1e-3 && y >= -1e-3 && (x >= r || y >= r || ((x - r).powi(2) + (y - r).powi(2)).sqrt() <= r + 1e-3)
            };
            let inside = |(x0, y0): (f32, f32), rad: f32| {
                (0..=16).all(|k| {
                    let a = k as f32 / 16. * std::f32::consts::FRAC_PI_2;
                    body(x0 + rad - rad * a.cos(), y0 + rad - rad * a.sin())
                })
            };
            assert!(inside((dx, dy), tl), "tl at {p}");
            assert!(inside((0., dy), tr), "tr at {p}");
            assert!(inside((dx, 0.), bl), "bl at {p}");
            assert_eq!(br, r);
        }
    }

    // 1205c:rail3
    #[test]
    fn lights_leave_home_only_with_the_frame() {
        assert_eq!(lights_at(0.), crate::ui::theme::traffic_light_position());
        let at = lights_at(1.);
        assert_eq!(at.x.as_f32(), (kit::RAIL_COL - kit::RAIL_ACTIVE_TILE) / 2.);
        // центр кнопок на центре полосы
        assert_eq!(at.y.as_f32() + crate::ui::theme::TRAFFIC_LIGHT_BUTTON_H / 2., GROW_Y / 2.);
        assert_eq!(lights_at(1.02), at);
    }

    #[test]
    fn modes_pick_sections() {
        assert!(Mode::All.chats() && Mode::All.terminals());
        assert!(Mode::Chats.chats() && !Mode::Chats.terminals());
        assert!(!Mode::Terminals.chats() && Mode::Terminals.terminals());
        for m in [Mode::All, Mode::Chats, Mode::Terminals] {
            assert_eq!(Mode::parse(&format!("{{\"mode\":\"{}\"}}", m.key())), m);
        }
        assert_eq!(Mode::parse("мусор"), Mode::All);
    }

    // 1205d:rail
    #[test]
    fn tiles_lead_to_screens() {
        for (section, ..) in SECTIONS {
            assert_eq!(Section::of(&section.screen()), section);
        }
        assert_eq!(Section::Agents.screen(), Screen::Home);
        assert_eq!(Section::Terminal.screen(), Screen::Tabs);
        // чат и оркестратор живут в разделе звезды
        assert_eq!(Section::of(&Screen::Chat("a".into())), Section::Agents);
        assert_eq!(Section::of(&Screen::Orch("a".into())), Section::Agents);
        assert_eq!(Section::Agents.mode(), Some(Mode::Chats));
        assert_eq!(Section::Terminal.mode(), Some(Mode::Terminals));
        assert_eq!(Section::Stats.mode(), None);
        // настройки последней плиткой: под ними распорка ставит их вниз
        assert_eq!(SECTIONS[3].0, Section::Settings);
        // 1205d:app: значки прототипа зашиты в icon()
        for (_, _, _, path) in SECTIONS {
            assert!(icon(path).is_some(), "{path}");
        }
    }

    #[test]
    fn edge_opens_after_delay_and_leaving_hides() {
        let mut r = Reveal::default();
        let (d, g) = r.hover(Part::Edge, true).unwrap();
        assert_eq!(d, OPEN_DELAY);
        assert!(r.fire(g) && r.is_open());
        // Колонка накрыла полоску: край ушёл, колонка под указателем.
        let (d, stale) = r.hover(Part::Edge, false).unwrap();
        assert_eq!(d, HIDE_DELAY);
        assert_eq!(r.hover(Part::Panel, true), None);
        assert!(!r.fire(stale) && r.is_open());
        let (_, g) = r.hover(Part::Panel, false).unwrap();
        assert!(r.fire(g) && !r.is_open());
    }

    #[test]
    fn a_pass_over_the_edge_does_not_open() {
        let mut r = Reveal::default();
        let (_, g) = r.hover(Part::Edge, true).unwrap();
        assert_eq!(r.hover(Part::Edge, false), None);
        assert!(!r.fire(g) && !r.is_open());
    }

    #[test]
    fn coming_back_in_time_keeps_it_open() {
        let mut r = Reveal::default();
        let (_, g) = r.hover(Part::Panel, true).unwrap();
        r.fire(g);
        let (_, hide) = r.hover(Part::Panel, false).unwrap();
        assert_eq!(r.hover(Part::Panel, true), None);
        assert!(!r.fire(hide) && r.is_open());
    }

    #[test]
    fn stats_parse_spec_example() {
        let s = parse_stats(Some(
            r##"{"updated":"2026-12-05T10:30:51+0300",
            "today":{"chats":31,"turns":63,"tokens":182838558,"agent_seconds":26696,"usd":12.40},
            "week":{"chats":67,"usd":80.00},
            "limits":{"five_hour_pct":null,"week_pct":33,"five_hour_reset":null,"week_reset":1},
            "board":[{"name":"ponytail: расход","value":"$327.50"}],
            "by_chat":[{"title":"# ТЗ: ревью","tokens":4537717,"minutes":120.0},
                       {"title":"b","minutes":30.0}],
            "errors":[],"_cache":{"files":{}}}"##,
        ));
        assert_eq!(s.updated.as_deref(), Some("10:30"));
        let t = |i: usize| (s.tiles[i].value.as_str(), s.tiles[i].week.as_str());
        assert_eq!(t(0), ("$12,40", "за неделю: $80"));
        assert_eq!(t(1), ("7 ч 25 м", "за неделю: нет данных"));
        assert_eq!(t(2), ("31", "за неделю: 67"));
        assert_eq!(s.tokens, "Токены: 182,8 млн сегодня, нет данных за неделю");
        assert_eq!(s.limits[0].note, "—");
        assert_eq!((s.limits[1].note.as_str(), s.limits[1].frac), ("33 %", 0.33));
        assert_eq!(s.chats[0], Bar { label: "ТЗ: ревью".into(), frac: 1., note: "2 ч 0 м".into() });
        assert_eq!(s.chats[1].frac, 0.25);
        assert_eq!(s.board[0], ("ponytail: расход".into(), "$327.50".into()));
    }

    #[test]
    fn stats_without_file_or_sections_say_no_data() {
        for text in [None, Some("не json"), Some("[]"), Some("{}")] {
            let s = parse_stats(text);
            assert_eq!(s.tiles.len(), 4);
            assert!(s.tiles.iter().all(|t| t.value == "—" && t.week.ends_with(NO_DATA)));
            assert!(s.limits.is_empty() && s.chats.is_empty() && s.board.is_empty());
        }
        assert_eq!(millions(950_000.), "950 тыс");
        assert_eq!(millions(2_000_000.), "2 млн");
        assert_eq!(hours(600.), "10 м");
    }
}

#[cfg(test)]
mod orch_icon_tests {
    #[test]
    fn orch_icons_are_registered() {
        for p in ["icons/orch-daisy.svg", "icons/orch-graph.svg", "icons/rail-chats.svg"] {
            assert!(super::icon(p).is_some_and(|b| b.starts_with(b"<svg")), "{p}");
        }
    }
}
