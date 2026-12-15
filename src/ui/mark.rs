//! 1205d:app — знак nvkv «>_»: кадры из Blender (gem3d4), курсоры-подчаты вокруг шеврона.
//!
//! Кадры лежат листами PNG (assets/mark, готовит make.py), кадр выбирает
//! with_animation сдвигом листа внутри обрезающего квадрата. Анимированный
//! WebP/GIF, который img() крутит сам, не годится: ImageSource::Image декодирует
//! только первый кадр (gpui platform.rs, to_image_data), анимацию img() читает лишь
//! из ресурса через AssetSource, GIF теряет полупрозрачность, а темп и стоп-кадр
//! задаёт файл, не код. Лист декодируется один раз в фоне (use_asset) и живёт на
//! GPU одной текстурой.
//!
//! Все листы идут 30 к/с по одному кадру, без смешивания двух. Покой и ядро сняты
//! на полпериода и играют туда-обратно (Sheet::pp). Раскладка курсоров берёт
//! камеру и кольца из gem3d4/render/anim.py и gem3d4.html.
use std::cell::RefCell;
use std::collections::HashMap;
use std::f32::consts::{PI, TAU};
use std::sync::{Arc, OnceLock};
use gpui_component::ActiveTheme as _; // 1215:grey
use std::time::{Duration, Instant};

use gpui::{
    AnimationExt as _, AnyElement, App, Animation, BoxShadow, Div, ElementId, Hsla, Image, ImageFormat, RenderImage,
    IntoElement, ParentElement as _, Pixels, Styled, div, img, point, prelude::FluentBuilder as _, px,
};

use crate::ui::kit;
use crate::ui::theme::motion;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum Mood {
    #[default]
    Idle,
    Think,
    Orch,
    Done,
}

/// 1205d:app: что делает подчат.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum St {
    #[default]
    Work,
    Wait,
    Done,
}

/// 1205d:app: модель подчата; от неё размер курсора.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum Model {
    #[default]
    Unknown,
    Opus,
    Sonnet,
    Other,
}

impl Model {
    pub(crate) fn of(name: &str) -> Self {
        let n = name.to_ascii_lowercase();
        match () {
            _ if n.is_empty() => Self::Unknown,
            _ if n.contains("opus") => Self::Opus,
            _ if n.contains("sonnet") => Self::Sonnet,
            _ => Self::Other,
        }
    }

    fn scale(self) -> f32 {
        match self {
            Self::Opus => 1.25,
            Self::Sonnet | Self::Unknown => 1.,
            Self::Other => 0.8,
        }
    }
}

/// Один подчат при знаке оркестратора; parent — индекс родителя в том же срезе.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) struct Dot {
    pub(crate) st: St,
    pub(crate) parent: Option<usize>,
    pub(crate) model: Model,
}

// 1205d:app: Dot был перечислением; Dot::Work и др. у вызывающих остаются как есть.
#[allow(non_upper_case_globals)]
impl Dot {
    pub(crate) const Work: Dot = Dot { st: St::Work, parent: None, model: Model::Unknown };
    pub(crate) const Wait: Dot = Dot { st: St::Wait, parent: None, model: Model::Unknown };
    pub(crate) const Done: Dot = Dot { st: St::Done, parent: None, model: Model::Unknown };
}

const FPS: f32 = 30.;

/// Лист кадров: сетка cols в ширину, кадры квадратные, n кадров; pp — туда-обратно.
struct Sheet {
    png: &'static [u8],
    cols: u32,
    n: u32,
    pp: bool,
    image: OnceLock<Arc<Image>>,
}

impl Sheet {
    const fn new(png: &'static [u8], cols: u32, n: u32, pp: bool) -> Self {
        Self { png, cols, n, pp, image: OnceLock::new() }
    }

    /// Один Arc на лист: Image::from_bytes хэширует байты, а лист весит мегабайты.
    fn image(&self) -> Arc<Image> {
        self.image
            .get_or_init(|| Arc::new(Image::from_bytes(ImageFormat::Png, self.png.to_vec())))
            .clone()
    }

    fn secs(&self) -> f32 {
        match self.pp {
            true => 2. * (self.n - 1) as f32 / FPS,
            false => self.n as f32 / FPS,
        }
    }

    /// Кадр в момент t: по кругу или туда-обратно (отражение продолжает косинус качания без рывка).
    fn at(&self, t: f32) -> u32 {
        let x = t.max(0.) * FPS;
        if !self.pp {
            return x as u32 % self.n;
        }
        let m = (self.n - 1) as f32;
        let y = x.rem_euclid(2. * m);
        (if y > m { 2. * m - y } else { y }).round() as u32
    }
}

static IDLE: Sheet = Sheet::new(include_bytes!("../../assets/mark/idle.png"), 10, 91, true);
static THINK: Sheet = Sheet::new(include_bytes!("../../assets/mark/think.png"), 6, 36, false);
static CORE: Sheet = Sheet::new(include_bytes!("../../assets/mark/core.png"), 11, 121, true);
/// Курсор-подчат в 48 ракурсах по кольцу через 7,5°: обычный и работающий (со свечением).
static SAT: Sheet = Sheet::new(include_bytes!("../../assets/mark/sat.png"), 8, 48, false);
static SAT_GLOW: Sheet = Sheet::new(include_bytes!("../../assets/mark/sat-glow.png"), 8, 48, false);
/// Ближнее кольцо с ореолом ядра, кадр во весь квадрат сцены.
static RING: Sheet = Sheet::new(include_bytes!("../../assets/mark/ring.png"), 1, 1, false);
/// Переход дом → оркестратор (обратный — тот же лист с конца).
static ENTER: Sheet = Sheet::new(include_bytes!("../../assets/mark/orch-enter.png"), 6, 36, false);
static SMALL_HOME: Sheet = Sheet::new(include_bytes!("../../assets/mark/small-home.png"), 1, 1, false);
/// 1212:daisy — ромашка рисуется: 144 кадра, 7 лепестков по очереди (assets/mark/daisy-gen.py, gen.py).
static DAISY: Sheet = Sheet::new(include_bytes!("../../assets/mark/daisy-home.png"), 12, 144, false);
static DAISY_ORCH: Sheet = Sheet::new(include_bytes!("../../assets/mark/daisy-orch.png"), 12, 144, false);
/// false — вернуть старый 3D-знак.
const DAISY_HOME: bool = true;

/// 1212:shake — Глеб: «рисуется быстро и трясётся слева направо». Кадр брали сдвигом листа на
/// -side·col: при дробном side сдвиг округлялся по-разному и линия дрожала. Теперь лист один раз
/// режется на отдельные картинки, кадр рисуется на месте; рисование 2,6 с с плавным ходом.
/// 1212:fps — Глеб: «медленно, но мало FPS, начало слишком медленное»: 120 кадров (было 48),
/// ход ease-out — сразу бодро, к концу мягко.
/// 1212:end — Глеб: «в конце долго появляется кусками»: ease-out на воспроизведении растягивал
/// последние кадры до 90–180 мс. Ход теперь зашит в кадры (daisy-gen.py), играются ровно ~65 к/с.
const DAISY_SECS: f32 = 2.2;

/// 1215:grey — tint: кадры перекрашены в этот цвет с прежней прозрачностью (чёрно-белые обои).
fn daisy_frames(orch: bool, tint: Option<u32>) -> Arc<Vec<Arc<RenderImage>>> {
    type Frames = Arc<Vec<Arc<RenderImage>>>;
    static CACHE: std::sync::Mutex<Vec<((bool, Option<u32>), Frames)>> = std::sync::Mutex::new(Vec::new());
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, f)) = cache.iter().find(|(k, _)| *k == (orch, tint)) {
        return f.clone();
    }
    let s = if orch { &DAISY_ORCH } else { &DAISY };
    let frames: Frames = Arc::new((|| {
        // Без PNG туда-обратно: кадр сразу в BGRA для RenderImage, как в math_tex.rs.
        let Ok(sheet) = image::load_from_memory(s.png) else { return Vec::new() };
        let f = sheet.width() / s.cols;
        (0..s.n)
            .map(|i| {
                let mut rgba = sheet.crop_imm((i % s.cols) * f, (i / s.cols) * f, f, f).into_rgba8();
                for px in rgba.chunks_exact_mut(4) {
                    match tint {
                        // BGRA: синий, зелёный, красный
                        Some(t) => [px[0], px[1], px[2]] = [t as u8, (t >> 8) as u8, (t >> 16) as u8],
                        None => px.swap(0, 2),
                    }
                }
                Arc::new(RenderImage::new(smallvec::SmallVec::from_elem(image::Frame::new(rgba), 1)))
            })
            .collect()
    })());
    cache.push(((orch, tint), frames.clone()));
    frames
}

/// Ромашка один раз рисуется при показе и остаётся; без движения (Reduce Motion, батарея) — сразу целая.
fn daisy(id: ElementId, size: Pixels, orch: bool, tint: Option<u32>) -> AnyElement {
    let frames = daisy_frames(orch, tint);
    let side = px(f32::from(size).round());
    let Some(last) = frames.len().checked_sub(1) else { return div().size(side).into_any_element() };
    let at = move |i: usize| img(frames[i.min(last)].clone()).size(side);
    if !motion::on() {
        return div().size(side).child(at(last)).into_any_element();
    }
    let key = ElementId::NamedChild(Arc::new(id), format!("daisy-{orch}").into());
    div()
        .size(side)
        .with_animation(key, Animation::new(Duration::from_secs_f32(DAISY_SECS)), move |el, t| {
            // ход зашит в кадры: играть ровно
            el.child(at((t * last as f32).round() as usize))
        })
        .into_any_element()
}

static SMALL_ORCH: Sheet = Sheet::new(include_bytes!("../../assets/mark/small-orch.png"), 1, 1, false);

/// До этого размера знак — один стоп-кадр.
const SMALL: f32 = 40.;
const MAX_DOTS: usize = 12;
/// Оборот ближнего кольца; цикл сцены кратен ему, ядру (8 с) и дальнему кольцу (вдвое медленнее, навстречу).
const ORBIT_SECS: f32 = 12.;
const SCENE_SECS: f32 = 24.;

// Камера anim.py: смотрит из DIR, объектив 70 мм на кадре 36 мм. Дом снят с DH, оркестратор
// с DO, ядро с объективом 70·DO/4.4, спутник 70·DO/2.9 (в сцене он SAT_SCALE).
// Координаты сцены — доли квадрата сцены от его центра; сцена в zoom раз больше знака.
const DIR: [f32; 3] = [-0.24, -1., 0.3];
const LENS: f32 = 70. / 36.;
const DH: f32 = 5.3;
const DO: f32 = 7.8;
const CORE_CAM: f32 = 4.4;
const SAT_CAM: f32 = 2.9;
const SAT_SCALE: f32 = 0.62;
/// mark.js: кольца в координатах three.js — радиус, наклон по X и Z; центр ORB + UNDER; вся сцена ×MS.
const RINGS: [(f32, f32, f32); 2] = [(1.25, 0.34, -0.16), (1.75, 0.52, 0.2)];
const RING_C: [f32; 2] = [0.12, -0.18];
const MS: f32 = 1.15;
const PER_RING: usize = 6;
/// Ребёнок отстаёт от родителя на дальнем кольце, каждый следующий брат ещё на столько же.
const LAG: f32 = 0.34;
const WAIT_ALPHA: f32 = 0.4;
/// Сдавшие стоят под шевроном вложенным списком: по ROW в ряд, дети с новой строки со сдвигом.
const ROW: usize = 4;
const ROW_X: f32 = -0.165;
const ROW_Y: f32 = 0.33;
const ROW_STEP: f32 = 0.075;
const ROW_GAP: f32 = 0.11;
const ROW_SIZE: f32 = 0.12;
const ROW_VIEW: u32 = 12;
const ROW_DEPTH: usize = 2;
const TRACK_W: f32 = 1.;
const TRACK_ALPHA: f32 = 0.35;
const TRACK_STEPS: usize = 96;
const THREAD_W: f32 = 1.;
const THREAD_ALPHA: f32 = 0.55;
const THREAD_BEND: f32 = 0.03;
/// Кольца и спутники могут выходить за квадрат знака на эту долю стороны (ядро — нет): так сам «>_»
/// крупнее; вокруг знака у вызывающих есть отступ (шапка оркестратора: 16 px при знаке 88 px).
const SPILL: f32 = 0.14;
/// Смена числа подчатов меняет масштаб сцены за столько секунд.
const ZOOM_SECS: f32 = 0.6;
/// Курсор «_» в кадре покоя (центр x, y, ширина, высота в долях кадра; home-idle кадр 0).
const CUR: [f32; 4] = [0.713, 0.732, 0.33, 0.15];
const PULSE_SECS: f32 = 2.;
const PULSE_ALPHA: f32 = 0.5;

/// 1205d:app: по id знака: оркестратор ли он, номер смены, когда она случилась и масштаб сцены.
#[derive(Clone, Copy)]
struct Seen {
    orch: bool,
    flips: usize,
    since: Option<Instant>,
    /// масштаб, к которому приходит (или от которого уходит) переход ENTER
    z_enter: f32,
    z0: f32,
    z1: f32,
    z_at: Instant,
}

impl Seen {
    fn zoom(&self) -> f32 {
        self.z0 + (self.z1 - self.z0) * ssm(self.z_at.elapsed().as_secs_f32() / ZOOM_SECS)
    }
}

thread_local! {
    static SEEN: RefCell<HashMap<ElementId, Seen>> = Default::default();
}

fn ssm(x: f32) -> f32 {
    let x = x.clamp(0., 1.);
    x * x * x * (x * (6. * x - 15.) + 10.)
}

pub(crate) fn mark(id: impl Into<ElementId>, size: Pixels, mood: Mood, dots: &[Dot], cx: &App) -> AnyElement {
    let side = f32::from(size);
    let orch = matches!(mood, Mood::Orch | Mood::Done);
    if side <= SMALL {
        return mark_still(id, size, mood, cx);
    }
    let id: ElementId = id.into();
    // 1212:daisy — Глеб: вместо 3D-знака «>_» ромашка, лепестки рисуются по одному.
    if DAISY_HOME {
        // 1215:grey — на чёрно-белых обоях ромашка в цвет акцента, не синяя
        let tint = crate::ui::wallpaper::grey().then(|| crate::ui::wallpaper::hex(cx.theme().drag_border));
        return daisy(id, size, orch, tint);
    }
    let dots: Vec<Dot> = dots.iter().take(MAX_DOTS).copied().collect();
    let target = if orch { zoom(mood, &dots) } else { 1. };
    // смена дом ↔ оркестратор у того же знака играет лист ENTER; ключ анимации с номером смены
    let seen = SEEN.with_borrow_mut(|m| {
        let now = Instant::now();
        let e = m.entry(id.clone()).or_insert(Seen { orch, flips: 0, since: None, z_enter: target, z0: target, z1: target, z_at: now });
        if e.orch != orch {
            let z_enter = if orch { target } else { e.z1 };
            *e = Seen { orch, flips: e.flips + 1, since: Some(now), z_enter, z0: target, z1: target, z_at: now };
        } else if e.z1 != target {
            *e = Seen { z0: e.zoom(), z1: target, z_at: now, ..*e };
        }
        *e
    });
    let work = dots.iter().any(|d| d.st == St::Work);
    let sheet = if mood == Mood::Think { &THINK } else { &IDLE };
    let steady = move |t: f32, z: f32| match orch {
        true => scene(mood, &dots, t, side, z),
        false => home(sheet, t, side, work),
    };
    // Скрытое окно кадров не получает вовсе (gpui_macos гасит display link), Reduce Motion и батарея — здесь.
    if !motion::on() {
        return steady(0., seen.z1).into_any_element();
    }
    let period = if orch { SCENE_SECS } else { sheet.secs() };
    let enter = seen.since.filter(|at| at.elapsed().as_secs_f32() < ENTER.secs());
    let key = ElementId::NamedChild(Arc::new(id.clone()), format!("{mood:?}-{}", seen.flips).into());
    div()
        .size(size)
        .with_animation(key, Animation::new(Duration::from_secs_f32(period)).repeat(), move |el, t| {
            let e = enter.map_or(f32::INFINITY, |at| at.elapsed().as_secs_f32());
            el.child(match e < ENTER.secs() {
                true => {
                    let i = ((e * FPS) as u32).min(ENTER.n - 1);
                    enter_frame(if orch { i } else { ENTER.n - 1 - i }, side, seen.z_enter)
                }
                // t·period идёт вместе с e, поэтому цикл начинается с нулевого кадра сразу после перехода
                false => {
                    let z = SEEN.with_borrow(|m| m.get(&id).map_or(seen.z1, Seen::zoom));
                    steady((t * period - ENTER.secs()).rem_euclid(period), z)
                }
            })
        })
        .into_any_element()
}

/// 1205d:app: знак одним кадром, без анимации: фоновые места (знак у карточки лимитов) не гонят перерисовку окна.
pub(crate) fn mark_still(_id: impl Into<ElementId>, size: Pixels, mood: Mood, _cx: &App) -> AnyElement {
    let side = f32::from(size);
    let orch = matches!(mood, Mood::Orch | Mood::Done);
    match (side <= SMALL, orch) {
        (true, _) => cell(if orch { &SMALL_ORCH } else { &SMALL_HOME }, 0, side),
        (false, true) => scene(mood, &[], 0., side, zoom(mood, &[])),
        (false, false) => cell(if mood == Mood::Think { &THINK } else { &IDLE }, 0, side),
    }
    .into_any_element()
}

/// Кадр i листа в квадрате side.
fn cell(s: &'static Sheet, i: u32, side: f32) -> Div {
    let rows = s.n.div_ceil(s.cols);
    div().size(px(side)).overflow_hidden().child(
        img(s.image())
            .absolute()
            .left(px(-side * (i % s.cols) as f32))
            .top(px(-side * (i / s.cols) as f32))
            .w(px(side * s.cols as f32))
            .h(px(side * rows as f32)),
    )
}

/// Кадр в квадрате side с центром в центре знака (может выходить за знак).
fn centered(s: &'static Sheet, i: u32, frame: f32, side: f32) -> Div {
    cell(s, i, frame).absolute().left(px((side - frame) / 2.)).top(px((side - frame) / 2.))
}

/// Дом: «>_» без спутников; пока кто-то из подчатов работает, «_» мягко светится.
fn home(s: &'static Sheet, t: f32, side: f32, work: bool) -> Div {
    let el = div().size(px(side)).relative().child(cell(s, s.at(t), side).absolute());
    if !work {
        return el;
    }
    // целое число вдохов на цикл листа: на стыке цикла свечение не скачет
    let k = (s.secs() / PULSE_SECS).round().max(1.);
    let a = PULSE_ALPHA * (0.5 - 0.5 * (TAU * k * t / s.secs()).cos());
    let [x, y, w, h] = CUR;
    let glow = gpui::white().opacity(0.8);
    el.child(
        div()
            .absolute()
            .left(px((x - w / 2.) * side))
            .top(px((y - h / 2.) * side))
            .w(px(w * side))
            .h(px(h * side))
            .rounded(px(h * side / 2.))
            .bg(gpui::white().opacity(0.25))
            .shadow(vec![BoxShadow { color: glow, offset: point(px(0.), px(0.)), blur_radius: px(h * side), spread_radius: px(0.), inset: false }])
            .opacity(a),
    )
}

/// Кадр перехода: клип снят наездом камеры DH → DO; масштаб держит шеврон того же размера,
/// а к концу приводит кадр к квадрату сцены (zoom знака).
fn enter_frame(i: u32, side: f32, zoom: f32) -> Div {
    let e = ssm(i as f32 / (ENTER.n - 1) as f32);
    let frame = side * (DH + (DO - DH) * e) / DH * (1. + (zoom * DH / DO - 1.) * e);
    div().size(px(side)).relative().child(centered(&ENTER, i, frame, side))
}

/// Ядро, кольца, нити и курсоры в момент t: дальние курсоры за ядром, ближние перед ним.
fn scene(mood: Mood, dots: &[Dot], t: f32, side: f32, zoom: f32) -> Div {
    let w = side * zoom;
    let places = layout(mood, dots, TAU * t / ORBIT_SECS);
    let mut order: Vec<usize> = (0..places.len()).collect();
    order.sort_by(|&a, &b| places[a].size.total_cmp(&places[b].size));
    let at = |x: f32| side / 2. + x * w;
    let sat = |p: &Place| {
        let (sheet, alpha) = match p.st {
            St::Work => (&SAT_GLOW, 1.),
            St::Wait => (&SAT, WAIT_ALPHA),
            St::Done => (&SAT, 1.),
        };
        let s = p.size * w;
        cell(sheet, p.view, s).absolute().left(px(at(p.x) - s / 2.)).top(px(at(p.y) - s / 2.)).opacity(alpha)
    };
    let far_ring = places.iter().any(|p| p.ring == 1);
    let threads = |front: bool| -> Vec<[(f32, f32); 3]> {
        let c = project([RING_C[0] * MS, 0., RING_C[1] * MS]);
        places
            .iter()
            .filter_map(|p| Some((places.get(p.from?)?, p)))
            .filter(|(a, b)| (a.front || b.front) == front)
            .map(|(a, b)| {
                let (mx, my) = ((a.x + b.x) / 2., (a.y + b.y) / 2.);
                let l = (mx - c.0).hypot(my - c.1).max(1e-3);
                [(a.x, a.y), (mx + (mx - c.0) / l * THREAD_BEND, my + (my - c.1) / l * THREAD_BEND), (b.x, b.y)]
            })
            .collect()
    };
    let layer = |front: bool| order.iter().map(|&i| &places[i]).filter(move |p| p.front == front).map(|p| sat(p)).collect::<Vec<_>>();
    div()
        .size(px(side))
        .relative()
        .when(mood == Mood::Orch, |d| d.child(centered(&RING, 0, w, side)))
        .child(lines(far_ring, false, threads(false), side, w))
        .children(layer(false))
        .child(centered(&CORE, CORE.at(t), w * CORE_CAM / DO, side))
        .child(lines(far_ring, true, threads(true), side, w))
        .children(layer(true))
}

/// Дорожка дальнего кольца и нити родитель → ребёнок в проекции той же камеры; front = false рисует то, что за ядром.
fn lines(far_ring: bool, front: bool, threads: Vec<[(f32, f32); 3]>, side: f32, w: f32) -> impl IntoElement {
    let orch = Hsla::from(gpui::rgb(kit::ORCH));
    gpui::canvas(
        |_, _, _| {},
        move |b, _, window, _| {
            let at = |(x, y): (f32, f32)| point(b.origin.x + px(side / 2. + x * w), b.origin.y + px(side / 2. + y * w));
            if far_ring {
                let pts: Vec<_> = (0..=TRACK_STEPS).map(|k| project(ring_point(1, TAU * k as f32 / TRACK_STEPS as f32))).collect();
                let mut p = gpui::PathBuilder::stroke(px(TRACK_W));
                let (mut open, mut any) = (false, false);
                for s in pts.windows(2) {
                    let mine = ((s[0].2 + s[1].2) / 2. < DO) == front;
                    if mine {
                        if !open {
                            p.move_to(at((s[0].0, s[0].1)));
                        }
                        p.line_to(at((s[1].0, s[1].1)));
                        any = true;
                    }
                    open = mine;
                }
                if let Some(p) = any.then(|| p.build().ok()).flatten() {
                    window.paint_path(p, orch.opacity(TRACK_ALPHA));
                }
            }
            for [a, c, z] in &threads {
                let mut p = gpui::PathBuilder::stroke(px(THREAD_W));
                p.move_to(at(*a));
                p.curve_to(at(*z), at(*c));
                if let Ok(p) = p.build() {
                    window.paint_path(p, orch.opacity(THREAD_ALPHA));
                }
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size(px(side))
}

/// Курсор в долях квадрата сцены от его центра: сторона кадра, ракурс; ring 0/1 — орбита, 2 — строй.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Place {
    x: f32,
    y: f32,
    size: f32,
    view: u32,
    front: bool,
    ring: u8,
    st: St,
    /// место родителя в том же списке, если оба на орбите: от него идёт нить
    from: Option<usize>,
}

/// Прямые подчаты на ближнем кольце (до 6, лишние на дальнем), дети на дальнем в секторе родителя;
/// сдавшие (и все при Mood::Done) в строю под шевроном вложенным списком.
fn layout(mood: Mood, dots: &[Dot], phase: f32) -> Vec<Place> {
    let dots = &dots[..dots.len().min(MAX_DOTS)];
    let n = dots.len();
    let lined = |i: usize| mood == Mood::Done || dots[i].st == St::Done;
    let parent = |i: usize| dots[i].parent.filter(|&p| p < n && p != i);
    let mut ang: Vec<Option<(usize, f32)>> = vec![None; n];
    let direct: Vec<usize> = (0..n).filter(|&i| !lined(i) && parent(i).is_none()).collect();
    let n0 = direct.len().min(PER_RING);
    let over = direct.len() - n0;
    for (k, &i) in direct.iter().enumerate() {
        ang[i] = Some(match k < PER_RING {
            true => (0, phase + TAU * k as f32 / n0 as f32),
            // дальнее кольцо идёт навстречу вдвое медленнее, встаёт между курсорами ближнего
            false => (1, -phase / 2. + TAU * (k - PER_RING) as f32 / over as f32 + PI / 6.),
        });
    }
    let mut sibs = vec![0usize; n];
    for i in 0..n {
        let Some(p) = parent(i).filter(|_| !lined(i)) else { continue };
        sibs[p] += 1;
        let base = ang[p].map_or(-phase / 2., |(_, a)| a);
        ang[i] = Some((1, base - LAG * sibs[p] as f32));
    }
    let mut out = Vec::with_capacity(n);
    let mut slot = vec![None; n];
    for i in 0..n {
        let Some((ring, th)) = ang[i] else { continue };
        let (x, y, depth) = project(ring_point(ring, th));
        let view = ((th / TAU * SAT.n as f32).round() as i64).rem_euclid(SAT.n as i64) as u32;
        slot[i] = Some(out.len());
        let size = SAT_CAM * SAT_SCALE / depth * dots[i].model.scale();
        out.push(Place { x, y, size, view, front: depth < DO, ring: ring as u8, st: dots[i].st, from: None });
    }
    for i in 0..n {
        if let (Some(me), Some(p)) = (slot[i], parent(i).and_then(|p| slot[p])) {
            out[me].from = Some(p);
        }
    }
    // строй: обход в глубину, корни — те, чей родитель не в строю; циклы parent встают корнями
    let rowed: Vec<usize> = (0..n).filter(|&i| lined(i)).collect();
    let mut done = vec![false; n];
    let (mut line, mut col, mut ind) = (-1i32, ROW, usize::MAX);
    let roots = rowed.iter().copied().filter(|&i| !parent(i).is_some_and(lined)).chain(rowed.iter().copied());
    for root in roots.collect::<Vec<_>>() {
        let mut stack = vec![(root, 0usize)];
        while let Some((i, d)) = stack.pop() {
            if done[i] {
                continue;
            }
            done[i] = true;
            if col >= ROW || ind != d {
                (line, col, ind) = (line + 1, 0, d);
            }
            let x = ROW_X + (d.min(ROW_DEPTH) as f32 * 0.5 + col as f32) * ROW_GAP;
            out.push(Place { x, y: ROW_Y + line as f32 * ROW_STEP, size: ROW_SIZE, view: ROW_VIEW, front: true, ring: 2, st: St::Done, from: None });
            col += 1;
            stack.extend(rowed.iter().rev().filter(|&&k| parent(k) == Some(i) && !done[k]).map(|&k| (k, d + 1)));
        }
    }
    out
}

/// Во сколько раз квадрат сцены больше знака: всё, что сейчас есть, влезает в знак с запасом SPILL, но не крупнее
/// DO/DH — при нём шеврон оркестратора того же размера, что дома.
fn zoom(mood: Mood, dots: &[Dot]) -> f32 {
    let places = layout(mood, dots, 0.);
    let big = dots.iter().map(|d| d.model.scale()).fold(1., f32::max);
    let mut e = CORE_CAM / DO / 2.;
    for ring in 0..2 {
        if (ring == 0 && mood == Mood::Orch) || places.iter().any(|p| p.ring == ring as u8) {
            for k in 0..TRACK_STEPS {
                let (x, y, depth) = project(ring_point(ring, TAU * k as f32 / TRACK_STEPS as f32));
                let s = SAT_CAM * SAT_SCALE / depth * big / 2.;
                e = e.max(x.abs() + s).max(y.abs() + s);
            }
        }
    }
    for p in places.iter().filter(|p| p.ring == 2) {
        e = e.max(p.x.abs() + p.size / 2.).max(p.y.abs() + p.size / 2.);
    }
    let core = CORE_CAM / DO / 2.;
    ((0.5 + SPILL) / e).min(0.5 / core).min(DO / DH)
}

/// Точка кольца на угле th, как ringPt в gem3d4.html: Rz, затем Rx,
/// three.js (y вверх, z к зрителю) → Blender (x, −z, y).
fn ring_point(ring: usize, th: f32) -> [f32; 3] {
    let (r, tx, tz) = RINGS[ring];
    let (x0, z0) = (r * th.cos(), r * th.sin());
    let (sz, cz) = tz.sin_cos();
    let (x1, y1, z1) = (cz * x0, sz * x0, z0);
    let (sx, cx) = tx.sin_cos();
    let (x, y, z) = (x1, cx * y1 - sx * z1, sx * y1 + cx * z1);
    [(x + RING_C[0]) * MS, -z * MS, (y + RING_C[1]) * MS]
}

/// Камера Blender из DIR·DO в начало, верх кадра к мировой Z: сдвиг от центра кадра в долях и глубина.
fn project(p: [f32; 3]) -> (f32, f32, f32) {
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let l = dot(DIR, DIR).sqrt();
    let d = DIR.map(|v| v / l);
    let up = [-d[2] * d[0], -d[2] * d[1], 1. - d[2] * d[2]];
    let ul = dot(up, up).sqrt();
    let cy = up.map(|v| v / ul);
    let cx = [cy[1] * d[2] - cy[2] * d[1], cy[2] * d[0] - cy[0] * d[2], cy[0] * d[1] - cy[1] * d[0]];
    let r = [p[0] - d[0] * DO, p[1] - d[1] * DO, p[2] - d[2] * DO];
    let depth = -dot(r, d);
    let k = LENS / depth;
    (dot(r, cx) * k, -dot(r, cy) * k, depth)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inside(places: &[Place], z: f32, what: &str) {
        for (i, a) in places.iter().enumerate() {
            let r = a.size / 2.;
            assert!(
                (a.x.abs() + r) * z <= 0.5 + SPILL + 1e-4 && (a.y.abs() + r) * z <= 0.5 + SPILL + 1e-4,
                "{what}: {a:?} leaves the square at zoom {z}"
            );
            assert!(a.view < SAT.n);
            for b in &places[i + 1..] {
                if a.ring == b.ring {
                    assert!((a.x - b.x).hypot(a.y - b.y) > 0.05, "{what}: {a:?} on top of {b:?}");
                }
            }
        }
    }

    #[test]
    fn dots_are_apart_and_inside_the_square() {
        for n in [1, 4, 6, 7, 12] {
            for (mood, dot) in [(Mood::Orch, Dot::Work), (Mood::Orch, Dot::Wait), (Mood::Done, Dot::Work)] {
                let dots = vec![dot; n];
                let z = zoom(mood, &dots);
                for phase in [0., 1., 2.5, 4.] {
                    let places = layout(mood, &dots, phase);
                    assert_eq!(places.len(), n);
                    inside(&places, z, &format!("n={n} {mood:?} {dot:?} phase={phase}"));
                }
            }
        }
    }

    #[test]
    fn kids_follow_their_parent_on_the_far_ring() {
        let kid = |p| Dot { parent: Some(p), ..Dot::Work };
        let dots = [Dot::Work, Dot::Work, kid(0), kid(0), kid(1), Dot { model: Model::of("claude-opus-5-5"), ..Dot::Wait }];
        let places = layout(Mood::Orch, &dots, 0.3);
        assert_eq!(places.iter().filter(|p| p.ring == 0).count(), 3);
        assert_eq!(places.iter().filter(|p| p.ring == 1).count(), 3);
        assert_eq!(places.iter().filter(|p| p.from.is_some()).count(), 3);
        assert_eq!(places[2].from, Some(0));
        inside(&places, zoom(Mood::Orch, &dots), "kids");
        // родитель дальше по списку и цикл parent не ломают раскладку
        let odd = [kid(1), kid(0), kid(5)];
        assert_eq!(layout(Mood::Orch, &odd, 0.).len(), 3);
        assert_eq!(layout(Mood::Done, &odd, 0.).len(), 3);
    }

    #[test]
    fn done_rows_are_a_nested_list() {
        let kid = |p| Dot { parent: Some(p), ..Dot::Done };
        // прямые 0, 1, 2; у 0 двое детей, у ребёнка 3 свой ребёнок
        let dots = [Dot::Done, Dot::Done, Dot::Done, kid(0), kid(0), kid(3)];
        let rows = layout(Mood::Done, &dots, 0.);
        let ys: Vec<f32> = rows.iter().map(|p| p.y).collect();
        let xs: Vec<f32> = rows.iter().map(|p| p.x).collect();
        // строки: 0 | 3 | 5 | 4 | 1 2 — дети с новой строки со сдвигом, затем снова прямые
        assert_eq!(ys.iter().filter(|&&y| y == ys[0]).count(), 1);
        assert!(xs[1] > xs[0] && ys[1] > ys[0]);
        assert!(xs[2] > xs[1], "grandchild indents further");
        assert_eq!((xs[3], xs[4], ys[4]), (xs[1], xs[0], ys[5]));
        assert_eq!(layout(Mood::Orch, &[Dot::Work; 20], 0.).len(), MAX_DOTS);
    }

    #[test]
    fn old_callers_and_models() {
        assert_eq!(Dot::default(), Dot::Work);
        assert_eq!(Model::of("claude-opus-5-5").scale(), 1.25);
        assert_eq!(Model::of("sonnet").scale(), 1.);
        assert_eq!(Model::of("deepseek").scale(), 0.8);
    }

    #[test]
    fn ping_pong_reverses_without_a_step() {
        let f: Vec<u32> = (0..400).map(|k| IDLE.at(k as f32 / FPS)).collect();
        assert_eq!((f[0], f[90], f[180], f[270]), (0, 90, 0, 90));
        assert!(f.windows(2).all(|w| w[0].abs_diff(w[1]) <= 1));
        assert_eq!(THINK.at(36. / FPS), 0);
    }

    #[test]
    fn orch_header_mark_is_readable() {
        // знак 88 pt в шапке оркестратора с четырьмя подчатами: ядро не меньше 0,7 стороны знака (в gem3d3 было 0,52)
        let z = zoom(Mood::Orch, &[Dot::Work; 4]);
        let core = z * CORE_CAM / DO;
        eprintln!("orch zoom {z:.2}, core {core:.2} of the mark, empty {:.2}", zoom(Mood::Orch, &[]));
        assert!(core >= 0.7, "{core}");
    }

    #[test]
    fn sheets_match_their_grids() {
        for s in [&ENTER, &IDLE, &THINK, &CORE, &SAT, &SAT_GLOW, &RING, &SMALL_HOME, &SMALL_ORCH] {
            let (w, h) = (u32::from_be_bytes(s.png[16..20].try_into().unwrap()), u32::from_be_bytes(s.png[20..24].try_into().unwrap()));
            assert_eq!(w % s.cols, 0);
            assert_eq!(h / (w / s.cols), s.n.div_ceil(s.cols), "rows of a {w}x{h} sheet");
        }
    }
}

#[cfg(test)]
mod daisy_tests {
    use super::*;

    #[test]
    fn daisy_sheets_hold_all_frames() {
        for s in [&DAISY, &DAISY_ORCH] {
            let img = image::load_from_memory(s.png).expect("png");
            assert_eq!(img.width(), 300 * s.cols);
            assert!(img.height() >= 300 * s.n.div_ceil(s.cols));
        }
    }

    /// 1212:shake — кадры режутся из листа целиком: 144 штуки у дома и у оркестратора (1212: было 120).
    #[test]
    fn daisy_frames_cut_from_sheet() {
        assert_eq!(super::daisy_frames(false).len(), 144);
        assert_eq!(super::daisy_frames(true).len(), 144);
    }
}
