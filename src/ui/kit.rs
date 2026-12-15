//! 1205b:design — единый дизайн-код nvkv: размеры, кегли и времена, общие для
//! сайдбара, колонки режимов, карточки лимитов и страницы статистики.
//! Цвета здесь не живут: акцент это cx.theme().drag_border (тот же, что у
//! выделенной строки), приглушённый текст это muted_foreground, заливка
//! карточки это чернила по стеклу с долей CARD_FILL. Правила: orchestration/DESIGN-1205.md.
#![allow(dead_code)]
use std::time::Duration;

use gpui_component::ActiveTheme as _;

/// Карточка на стекле: лимиты, плитки статистики, колонка режимов.
pub(crate) const CARD_RADIUS: f32 = 14.; // 1205d:app: было 12, в прототипе плитка 14
pub(crate) const CARD_PAD: f32 = 12.;
pub(crate) const CARD_FILL: f32 = 0.06;
pub(crate) const CARD_BORDER: f32 = 0.08;
/// Шаг сетки: все отступы кратны 4, между карточками GAP.
pub(crate) const GAP: f32 = 8.;

/// Кегли: крупная цифра плитки, ведущая строка карточки, обычный текст, подпись.
pub(crate) const TEXT_HERO: f32 = 24.; // 1205d:app: 22 → 24 (.kpi .big)
pub(crate) const TEXT_LEAD: f32 = 15.; // 1205d:app: 14 → 15, текст чата и поле ввода
pub(crate) const TEXT_BODY: f32 = 14.; // 1205d:app: 13 → 14, body прототипа
pub(crate) const TEXT_SMALL: f32 = 11.;

/// Значки: в строке, в колонке режимов.
pub(crate) const ICON: f32 = 16.;
pub(crate) const ICON_RAIL: f32 = 18.;
pub(crate) const RAIL_WIDTH: f32 = 44.;

/// Полосы: главная и второстепенная; цвет акцента до WARN, дальше warning, от DANGER danger.
pub(crate) const BAR_HERO: f32 = 8.;
pub(crate) const BAR: f32 = 4.;
pub(crate) const WARN: f32 = 0.70;
pub(crate) const DANGER: f32 = 0.90;

/// Времена. По действию человека ничего не длится дольше SLOW.
pub(crate) const FAST: Duration = Duration::from_millis(160);
pub(crate) const BASE: Duration = Duration::from_millis(200);
pub(crate) const SLOW: Duration = Duration::from_millis(240);
/// 1205c:side — строки сайдбара: чаты, папки, заголовки, переключатель областей.
pub(crate) const ROW_H: f32 = 30.;
pub(crate) const ROW_RADIUS: f32 = 8.;
pub(crate) const ROW_PAD: f32 = 8.;
pub(crate) const MARK: f32 = 14.;
pub(crate) const FOLDER_TEXT: f32 = 12.;
pub(crate) const CHEVRON: f32 = 12.;
pub(crate) const FOLDER_INDENT: f32 = 12.;
/// Доли цвета текста: строка, папка, тихий текст (заголовки, время, метки), значок простоя.
pub(crate) const INK_ROW: f32 = 0.92;
pub(crate) const INK_FOLDER: f32 = 0.64;
pub(crate) const INK_QUIET: f32 = 0.44;
pub(crate) const INK_IDLE: f32 = 0.35;
pub(crate) const FILL_SELECTED: f32 = 0.14;
pub(crate) const FILL_HOVER: f32 = 0.05;
/// Начертания переменного Onest.
pub(crate) const W_ROW: f32 = 500.;
pub(crate) const W_ACTIVE: f32 = 600.;
pub(crate) const W_STRONG: f32 = 600.;
/// Переключатель областей: пилюля, скругление в половину высоты; внутри бегунок с отступом PILL_INSET.
pub(crate) const PILL_H: f32 = 28.;
pub(crate) const PILL_INSET: f32 = 2.;
pub(crate) const PILL_RADIUS: f32 = PILL_H / 2.;
pub(crate) const PILL_INNER_RADIUS: f32 = PILL_RADIUS - PILL_INSET;
/// Значок смотрящего.
pub(crate) const ICON_EYE: f32 = 14.;

/// 1205c:rail — колонка режимов и выросшая рама.
pub(crate) const RAIL_TILE: f32 = 32.;
pub(crate) const RAIL_GAP: f32 = 4.;
pub(crate) const RAIL_PAD_Y: f32 = 6.;
pub(crate) const RAIL_INSET: f32 = 6.;
pub(crate) const RAIL_EDGE: f32 = 6.;
/// Насколько колонка спрятана за краем сверх своей ширины.
pub(crate) const RAIL_HIDE_GAP: f32 = 8.;
/// Выезжает быстро, прячется не сразу: случайный проход мимо края не открывает.
pub(crate) const RAIL_OPEN_DELAY: Duration = Duration::from_millis(80);
pub(crate) const RAIL_HIDE_DELAY: Duration = Duration::from_millis(300);
/// Значки колонки проявляются каскадом.
pub(crate) const RAIL_STAGGER: Duration = Duration::from_millis(35);
/// Раскрытие рамы длиннее закрытия, но не дольше SLOW; закрытие FAST.
pub(crate) const RAIL_OPEN: Duration = SLOW;
/// Группа значков стоит на уровне начала списка чатов: отступ от верха карточки сайдбара.
pub(crate) const RAIL_LIST_TOP: f32 = 56.;
/// Вогнутая дуга у стыка рамы и сайдбара.
pub(crate) const RAIL_FILLET: f32 = 8.;
/// Перелёт пружины раскрытия, не больше 2 %: параметр easeOutBack. // 1205c:rail3
pub(crate) const SPRING_BACK: f32 = 0.74;
pub(crate) const SPRING_MAX: f32 = 1.02;
/// Шаг перерисовки рамы окна.
pub(crate) const RAIL_TICK: Duration = Duration::from_millis(8);
/// Заливка колонки: тёмная и светлая тема.
pub(crate) const RAIL_FILL_DARK: f32 = 0.97;
pub(crate) const RAIL_FILL_LIGHT: f32 = 0.96;
/// 1205c:rail3 — светофор в полосе рамы: левый край на левом крае плиток колонки, центр на центре полосы.
pub(crate) const RAIL_LIGHTS_X: f32 = (RAIL_COL - RAIL_ACTIVE_TILE) / 2.;
/// От зелёной кнопки до знака nvkv.
pub(crate) const RAIL_BRAND_GAP: f32 = 20.;
/// Знак nvkv и его подпись.
pub(crate) const RAIL_MARK: f32 = 16.;
/// Прежняя область сайдбара внутри выросшей панели: угол внутрь Г. Разница с телом —
/// налёт цвета текста поверх заливки, не зависит от её прозрачности (стекло или материал):
/// в светлой теме чуть темнее становится сама Г (колонка и полоса), в тёмной светлеет область,
/// чтобы Г не стала чёрным провалом. Видимая разница ~5 % и ~7 % по светлоте.
pub(crate) const RAIL_INNER_RADIUS: f32 = 14.;
pub(crate) const RAIL_TINT_LIGHT: f32 = 0.07;
pub(crate) const RAIL_TINT_DARK: f32 = 0.09;

/// 1205c:rail — «водичка»: мягкий перелёт к концу (до 2 %), без дребезга.
pub(crate) fn spring(t: f32) -> f32 {
    let u = t.clamp(0., 1.) - 1.;
    1. + (SPRING_BACK + 1.) * u * u * u + SPRING_BACK * u * u
}

/// 1205d:rail — рама по ориентиру: колонка 64, полоса 56, карточки скруглены на 20, между и по краям 8.
pub(crate) const RAIL_COL: f32 = 80.; // 1205d:app — светофор (60 видимых) с полями по 10, как в эталоне Глеба
pub(crate) const RAIL_STRIP: f32 = 56.;
pub(crate) const RAIL_CARD_RADIUS: f32 = 20.;
/// Значки колонки в раме: размер, шаг, плитка, скругление, доля цвета текста.
pub(crate) const RAIL_ICON: f32 = 20.;
pub(crate) const RAIL_PITCH: f32 = 48.;
pub(crate) const RAIL_ACTIVE_TILE: f32 = 36.;
pub(crate) const RAIL_ACTIVE_RADIUS: f32 = 10.;
pub(crate) const INK_RAIL: f32 = 0.70;
pub(crate) const RAIL_ACTIVE_FILL: f32 = 0.12;
pub(crate) const RAIL_HOVER_FILL: f32 = 0.06;
pub(crate) const RAIL_BAR_W: f32 = 2.;
pub(crate) const RAIL_BAR_H: f32 = 16.;
pub(crate) const RAIL_RULE_INK: f32 = 0.10;
/// Первый значок стоит на уровне переключателя областей: отступ от верха карточки до верха плитки.
pub(crate) const RAIL_FIRST_TOP: f32 = 48.;

/// Один цикл дыхания работающего чата.
pub(crate) const BREATH: Duration = Duration::from_millis(1800);

// 1205d:app — новый вид (макет nvkv-proto): фиолетовый оркестратора постоянный, не из обоев.
pub(crate) const ORCH: u32 = 0x7a4be0;
/// Строка списка по дням: значок типа, имя, последняя фраза; справа время и точка.
pub(crate) const ROW_TALL: f32 = 52.;
pub(crate) const ROW_TALL_RADIUS: f32 = 12.;
pub(crate) const ROW_ICON_BOX: f32 = 28.;
pub(crate) const TEXT_SUB: f32 = 12.;
pub(crate) const UNREAD_DOT: f32 = 7.;
/// Карточка лимитов «Claude · Max»: крупный процент, срок до сброса, кнопка недели.
pub(crate) const LIM_RADIUS: f32 = 16.;
pub(crate) const LIM_BIG: f32 = 25.;
pub(crate) const LIM_MED: f32 = 15.;
pub(crate) const LIM_WEEK_H: f32 = 36.;
/// Знак выглядывает из-за правого края карточки: размер, вылет за край, отступ сверху.
pub(crate) const LIM_MARK: f32 = 68.;
pub(crate) const LIM_MARK_OUT: f32 = 40.;
pub(crate) const LIM_MARK_TOP: f32 = 26.;
/// На столько знак выезжает из-за карточки при наведении, за FAST. // 1205d:app
pub(crate) const LIM_MARK_SHIFT: f32 = 6.;
/// Верх сайдбара: «nvkv», квадратная кнопка, поле поиска. // 1205d:app
pub(crate) const BRAND_TEXT: f32 = 19.;
pub(crate) const SIDE_BTN: f32 = 28.;
pub(crate) const SEARCH_H: f32 = 36.;
/// usage.json моложе этого: «Активен», старше: «нет данных».
pub(crate) const LIM_FRESH_SECS: i64 = 10 * 60;


// 1205d:app — дизайн-проход по прототипу nvkv-proto/index.html: общие размеры экранов нового вида.
/// Заголовок экрана (h2 прототипа) и приветствие дома (h1): кегль и интерлиньяж.
pub(crate) const TEXT_TITLE: f32 = 20.;
pub(crate) const LH_TITLE: f32 = 28.;
pub(crate) const TEXT_DISPLAY: f32 = 32.;
pub(crate) const LH_DISPLAY: f32 = 40.;
/// Интерлиньяж: текст 14/20, подпись 12/16, крупная цифра 24/32, чтение в чате 15/25.
pub(crate) const LH_BODY: f32 = 20.;
pub(crate) const LH_SUB: f32 = 16.;
pub(crate) const LH_HERO: f32 = 32.;
pub(crate) const LH_READ: f32 = 25.;
pub(crate) const W_BODY: f32 = 400.;
pub(crate) const W_MEDIUM: f32 = 500.;
/// Три роли текста, доли чернил (--t1, --t2, --t3 прототипа); волосяная линия как CARD_BORDER.
pub(crate) const INK_T1: f32 = 0.92;
pub(crate) const INK_T2: f32 = 0.64;
pub(crate) const INK_T3: f32 = 0.44;
pub(crate) const HAIR: f32 = 0.08;
/// Стеклянная карточка светлеет, а не темнеет: белая заливка и светлая кромка сверху (--card, --line).
pub(crate) const CARD_WHITE_LIGHT: f32 = 0.44;
pub(crate) const CARD_WHITE_DARK: f32 = 0.075;
pub(crate) const LINE_LIGHT: f32 = 0.62;
pub(crate) const LINE_DARK: f32 = 0.10;
/// Крупная карточка (плитка, график): поле 16, скругление графика как у карточки лимитов.
pub(crate) const CARD_PAD_L: f32 = 16.;
pub(crate) const CHART_RADIUS: f32 = 16.;
/// Страница экрана: поля 32 по бокам и 28 сверху, между блоками 24, между карточками 12.
pub(crate) const PAGE_PAD_X: f32 = 32.;
pub(crate) const PAGE_PAD_Y: f32 = 28.;
pub(crate) const PAGE_GAP: f32 = 24.;
pub(crate) const CARD_GAP: f32 = 12.;
/// Кнопки: обычная 32 (скругление 10), поле поиска и кнопка недели 36 (10), режим 36 (пилюля), поле ввода дома 52 (пилюля).
pub(crate) const BTN_H: f32 = 32.;
pub(crate) const BTN_RADIUS: f32 = 10.;
pub(crate) const MODE_H: f32 = 36.;
pub(crate) const ASK_H: f32 = 52.;
/// Тень у поднятых карточек: 0 1 3, чёрный 5 %; у окна 0 30 80, 22 %.
pub(crate) const SHADOW_SOFT: f32 = 0.05;
pub(crate) const SHADOW_WINDOW: f32 = 0.22;

/// Чернила текста: тёмный тон оттенка обоев (rgb 40 24 32 у розовых), в тёмной теме светлый.
/// Серый акцент (обои не прочлись) оставляет цвет темы. // 1205d:app
pub(crate) fn ink(cx: &gpui::App) -> gpui::Hsla {
    let t = cx.theme();
    match t.drag_border.s < 0.1 {
        true => t.foreground,
        false => gpui::hsla(t.drag_border.h, 0.25, if t.mode.is_dark() { 0.95 } else { 0.125 }, 1.),
    }
}

/// Цвет поверх стекла сплошным: gpui складывает альфу заливок над стеклом, и полупрозрачная
/// заливка выходит серой (см. chats::ink_on_glass). // 1205d:app
pub(crate) fn on_glass(c: gpui::Hsla, cx: &gpui::App) -> gpui::Hsla {
    cx.theme().background.alpha(1.).blend(c)
}

/// 1215:grey — фиолетовый оркестратора; на чёрно-белых обоях вместо него акцент темы.
pub(crate) fn orch(cx: &gpui::App) -> gpui::Hsla {
    match crate::ui::wallpaper::grey() {
        true => cx.theme().drag_border,
        false => gpui::rgb(ORCH).into(),
    }
}

/// 1215:grey — значок на залитой кнопке: на светлой заливке тёмный, на тёмной белый.
pub(crate) fn on_fill(fill: gpui::Hsla) -> gpui::Hsla {
    let c = gpui::Rgba::from(fill);
    match 0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b > 0.6 {
        true => gpui::rgb(0x1c1c1c).into(),
        false => gpui::white(),
    }
}

/// Заливка и верхняя кромка стеклянной карточки. // 1205d:app
pub(crate) fn card_fill(cx: &gpui::App) -> gpui::Hsla {
    on_glass(gpui::white().alpha(if cx.theme().mode.is_dark() { CARD_WHITE_DARK } else { CARD_WHITE_LIGHT }), cx)
}

pub(crate) fn card_line(cx: &gpui::App) -> gpui::Hsla {
    gpui::white().alpha(if cx.theme().mode.is_dark() { LINE_DARK } else { LINE_LIGHT })
}

/// Одна кривая на всё: быстро вышел, мягко встал.
pub(crate) fn ease(t: f32) -> f32 {
    1. - (1. - t.clamp(0., 1.)).powi(3)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_a_person_triggers_outlasts_slow() {
        assert!(FAST < BASE && BASE < SLOW && SLOW <= Duration::from_millis(260));
        assert_eq!((ease(0.), ease(1.)), (0., 1.));
    }

    // 1205c:rail
    #[test]
    fn spring_overshoots_under_two_percent_and_lands_on_one() {
        let peak = (0..=1000).map(|i| spring(i as f32 / 1000.)).fold(0., f32::max);
        assert!(peak > 1. && peak <= SPRING_MAX, "peak {peak}");
        assert_eq!((spring(0.), spring(1.)), (0., 1.));
        assert!(RAIL_OPEN <= SLOW && FAST < RAIL_OPEN);
    }

    // 1205c:side
    #[test]
    fn the_pill_is_round_and_the_runner_inside_it_is_concentric() {
        assert_eq!(PILL_RADIUS * 2., PILL_H);
        assert_eq!(PILL_INNER_RADIUS, (PILL_H - 2. * PILL_INSET) / 2.);
        assert!(INK_QUIET < INK_FOLDER && INK_FOLDER < INK_ROW && INK_IDLE < INK_QUIET);
        assert!(INK_T3 < INK_T2 && INK_T2 < INK_T1 && HAIR == CARD_BORDER); // 1205d:app
        assert!(W_ROW < W_ACTIVE && W_ACTIVE <= W_STRONG);
    }
}
