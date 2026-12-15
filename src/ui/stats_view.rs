//! 1205d:app — экран статистики нового вида: периоды слева, плитки и графики.
//! Данные: поле periods в ~/.config/tty7/stats.json (пишет ~/bin/nvkv-stats,
//! формат в orchestration/STATS-SPEC.md).
use std::time::{Duration, SystemTime};

use gpui::{AnyElement, Context, FontWeight, Hsla, Window, div, prelude::*, px, relative};
use gpui_component::{ActiveTheme as _, Icon, h_flex, v_flex};
use serde_json::Value;

use crate::ui::app::Tty7App;
use crate::ui::kit;

const NO_DATA: &str = "нет данных за период";
/// Старше этого файл статистики показан приглушённым.
const STALE: Duration = Duration::from_secs(180);
const CHART_H: f32 = 160.;

#[derive(Default)]
pub(crate) struct State {
    period: usize,
    /// 1205d:app: разобранный файл и его mtime; nvkv-stats запускает rail.rs (sync_rail_stats), здесь только чтение.
    cache: Option<(Option<SystemTime>, Vec<Period>)>,
}

/// Один период: «Сегодня», «Вчера», «Эта неделя», «Прошлая неделя», месяц.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Period {
    pub(crate) key: String,
    pub(crate) title: String,
    pub(crate) tokens: Option<f64>,
    pub(crate) chats: Option<f64>,
    pub(crate) subchats: Option<f64>,
    pub(crate) limit: Option<f64>,
    pub(crate) days_active: Option<f64>,
    /// Токены по часам (24) или по дням; пусто, если ряда нет.
    pub(crate) bars: Vec<f64>,
    pub(crate) hourly: bool,
    /// Текущий час или день, он рисуется акцентом.
    pub(crate) cur: Option<usize>,
    /// Доли моделей по убыванию.
    pub(crate) models: Vec<(String, f64)>,
}

/// Разбор stats.json. Нет поля periods (старый скрипт): два периода из today
/// и week без графиков. Нет и их или файла: пустой список, никогда не падает.
pub(crate) fn parse_periods(text: Option<&str>) -> Vec<Period> {
    let v: Value = text.and_then(|t| serde_json::from_str(t).ok()).unwrap_or_default();
    let num = |o: &Value, k: &str| o.get(k).and_then(Value::as_f64);
    if let Some(list) = v.get("periods").and_then(Value::as_array) {
        return list
            .iter()
            .filter(|p| p.is_object())
            .map(|p| {
                let series = |k: &str| p.get(k).and_then(Value::as_array).map(|a| a.iter().map(|x| x.as_f64().unwrap_or(0.)).collect::<Vec<_>>());
                let hourly = series("by_hour");
                let mut models: Vec<(String, f64)> = p
                    .get("by_model")
                    .and_then(Value::as_object)
                    .map(|m| m.iter().filter_map(|(k, v)| Some((k.clone(), v.as_f64()?))).collect())
                    .unwrap_or_default();
                models.sort_by(|a, b| b.1.total_cmp(&a.1));
                Period {
                    key: p.get("key").and_then(Value::as_str).unwrap_or_default().into(),
                    title: p.get("title").and_then(Value::as_str).unwrap_or("—").into(),
                    tokens: num(p, "tokens"),
                    chats: num(p, "chats"),
                    subchats: num(p, "subchats"),
                    limit: num(p, "limit_pct"),
                    days_active: num(p, "days_active"),
                    hourly: hourly.is_some(),
                    bars: hourly.or_else(|| series("by_day")).unwrap_or_default(),
                    cur: p.get("cur").and_then(Value::as_u64).map(|c| c as usize),
                    models,
                }
            })
            .collect();
    }
    let limits = v.get("limits").cloned().unwrap_or_default();
    [("today", "Сегодня", "five_hour_pct"), ("week", "7 дней", "week_pct")]
        .into_iter()
        .filter_map(|(key, title, lim)| {
            let o = v.get(key).filter(|o| o.is_object())?;
            Some(Period {
                key: key.into(),
                title: title.into(),
                tokens: num(o, "tokens"),
                chats: num(o, "chats"),
                limit: num(&limits, lim),
                ..Default::default()
            })
        })
        .collect()
}

/// 1834567 → «1,8 млн», 182838558 → «183 млн», 950000 → «950 тыс».
fn millions(n: f64) -> String {
    let short = |x: f64, unit: &str| {
        let s = format!("{x:.1}");
        format!("{} {unit}", s.trim_end_matches(".0").replace('.', ","))
    };
    match n {
        // 1205d:app — от 10 млн без дроби: «565,3 млн» не влезал в плитку.
        n if n >= 9_950_000. => format!("{:.0} млн", n / 1e6),
        n if n >= 999_950. => short(n / 1e6, "млн"),
        n if n >= 1_000. => format!("{:.0} тыс", n / 1e3),
        n => format!("{n:.0}"),
    }
}

fn days(n: f64) -> String {
    let n = n as u64;
    let word = match (n % 10, n % 100) {
        (_, 11..=14) => "дней",
        (1, _) => "день",
        (2..=4, _) => "дня",
        _ => "дней",
    };
    format!("{n} {word}")
}

fn opt(v: Option<f64>, f: impl Fn(f64) -> String) -> String {
    v.map_or("—".into(), f)
}

impl Period {
    fn month(&self) -> bool {
        self.key == "month"
    }

    /// Правая цифра в списке и четвёртая плитка: лимит, у месяца дни работы.
    fn limit_text(&self) -> String {
        match self.month() {
            true => opt(self.days_active, days),
            false => opt(self.limit, |p| format!("{p:.0} %")),
        }
    }

    fn axis(&self) -> Vec<&'static str> {
        match (self.hourly, self.bars.len()) {
            (true, _) => vec!["00:00", "06:00", "12:00", "18:00"],
            (false, 7) => vec!["пн", "вт", "ср", "чт", "пт", "сб", "вс"],
            _ => vec!["1", "8", "15", "22", "29"],
        }
    }
}

impl Tty7App {
    /// 1205d:app — периоды статистики стоят в сайдбаре вместо списка чатов, как в прототипе (crit 5).
    pub(crate) fn stats_period_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let periods = self.stats_view.cache.as_ref().map(|(_, p)| p.clone()).unwrap_or_default();
        let sel = self.stats_view.period.min(periods.len().saturating_sub(1));
        let accent = cx.theme().drag_border;
        let ink = kit::ink(cx);
        let (t1, t2, t3) = (ink.alpha(kit::INK_T1), ink.alpha(kit::INK_T2), ink.alpha(kit::INK_T3));
        let (picked, hover) = (kit::on_glass(accent.alpha(0.15), cx), kit::on_glass(ink.alpha(kit::FILL_HOVER), cx));
        let tnum = || gpui::FontFeatures(std::sync::Arc::new(vec![("tnum".to_string(), 1)]));
        let list = v_flex()
            .id("stats-periods")
            .flex_shrink_0()
            .h_full()
            .overflow_y_scroll()
            .px(px(kit::CARD_PAD))
            .py(px(kit::CARD_PAD))
            .gap(px(2.))
            .child(div().px(px(kit::ROW_PAD)).pt(px(12.)).pb(px(4.)).text_size(px(kit::TEXT_SUB)).text_color(t3).child("Период"))
            .children(periods.iter().enumerate().map(|(i, p)| {
                h_flex()
                    .id(("stats-period", i))
                    .h(px(kit::ROW_TALL))
                    .flex_shrink_0()
                    .px(px(kit::ROW_PAD))
                    .gap(px(kit::GAP))
                    .rounded(px(kit::ROW_TALL_RADIUS))
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .when(i == sel, |r| r.bg(picked).border_color(accent.alpha(0.16)))
                    .when(i != sel, |r| r.hover(move |s| s.bg(hover)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.stats_view.period = i;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .w(px(kit::ROW_ICON_BOX))
                            .flex_shrink_0()
                            .flex()
                            .justify_center()
                            .child(Icon::empty().path("icons/calendar.svg").size(px(kit::ICON_RAIL)).text_color(t2)),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .text_size(px(kit::TEXT_BODY))
                                    .line_height(px(kit::LH_BODY))
                                    .font_weight(FontWeight(kit::W_MEDIUM))
                                    .text_color(t1)
                                    .truncate()
                                    .child(p.title.clone()),
                            )
                            .child(
                                div()
                                    .text_size(px(kit::TEXT_SUB))
                                    .line_height(px(kit::LH_SUB))
                                    .text_color(t3)
                                    .truncate()
                                    .child(opt(p.tokens, |t| format!("{} токенов", millions(t)))),
                            ),
                    )
                    .child(
                        div()
                            .self_start()
                            .pt(px(9.))
                            .text_size(px(kit::TEXT_SMALL))
                            .text_color(t3)
                            .font_features(tnum())
                            .child(p.limit_text()),
                    )
            }));
        list.into_any_element()
    }

    pub(crate) fn render_stats_view(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        // 1205d:app: в кадре только stat(); читаем и разбираем, когда файл сменился
        let st = &mut self.stats_view;
        let path = crate::core::config::config_path("stats.json");
        let mtime = path.as_ref().and_then(|p| std::fs::metadata(p).ok()?.modified().ok());
        if st.cache.as_ref().is_none_or(|(m, _)| *m != mtime) {
            let text = path.as_ref().and_then(|p| std::fs::read_to_string(p).ok());
            st.cache = Some((mtime, parse_periods(text.as_deref())));
            cx.notify(); // 1205d:app — сайдбар с периодами мог отрисоваться раньше
        }
        let stale = mtime.and_then(|m| SystemTime::now().duration_since(m).ok()).is_some_and(|age| age > STALE);
        let periods = st.cache.as_ref().map(|(_, p)| p.clone()).unwrap_or_default();
        let sel = st.period.min(periods.len().saturating_sub(1));

        // 1205d:app — по прототипу: чернила оттенка обоев в трёх ролях, светлые стеклянные карточки с кромкой сверху
        let accent = cx.theme().drag_border;
        let ink = kit::ink(cx);
        let (t1, t2, t3) = (ink.alpha(kit::INK_T1), ink.alpha(kit::INK_T2), ink.alpha(kit::INK_T3));
        let (fill, line) = (kit::card_fill(cx), kit::card_line(cx));

        let figure = if stale { t2 } else { t1 };
        let semi = FontWeight(kit::W_STRONG);
        let tnum = || gpui::FontFeatures(std::sync::Arc::new(vec![("tnum".to_string(), 1)]));
        let card = |radius: f32| {
            v_flex()
                .min_w_0()
                .rounded(px(radius))
                .bg(fill)
                // inset 0 1px 0 var(--line) и 0 1px 3px rgb(0 0 0 / .05) прототипа
                .shadow(vec![
                    gpui::BoxShadow {
                        color: line,
                        offset: gpui::point(px(0.), px(1.)),
                        blur_radius: px(0.),
                        spread_radius: px(0.),
                        inset: true,
                    },
                    gpui::BoxShadow {
                        color: gpui::black().alpha(kit::SHADOW_SOFT),
                        offset: gpui::point(px(0.), px(1.)),
                        blur_radius: px(3.),
                        spread_radius: px(0.),
                        inset: false,
                    },
                ])
        };
        let head = |t: String| div().text_size(px(kit::TEXT_BODY)).line_height(px(kit::LH_BODY)).font_weight(semi).text_color(t1).child(t);
        let none = || div().py(px(kit::GAP)).text_size(px(kit::TEXT_BODY)).text_color(t3).child(NO_DATA);
        let title = |t: String| {
            div().text_size(px(kit::TEXT_TITLE)).line_height(px(kit::LH_TITLE)).font_weight(semi).text_color(t1).child(t)
        };

        let mut page = v_flex()
            .id("stats-page")
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .px(px(kit::PAGE_PAD_X))
            .py(px(kit::PAGE_PAD_Y))
            .gap(px(kit::PAGE_GAP));
        let Some(p) = periods.get(sel) else {
            page = page.child(title("Статистика".into())).child(none());
            return h_flex().size_full().child(page).into_any_element();
        };

        let heading = h_flex()
            .items_baseline()
            .gap(px(12.))
            .child(title(p.title.clone()))
            .when(stale, |t| t.child(div().text_size(px(kit::TEXT_SUB)).text_color(t3).child("данные устарели")));

        let count = |n: f64| format!("{n:.0}");
        let tiles = [
            ("Токенов", opt(p.tokens, millions)),
            ("Чатов", opt(p.chats, count)),
            ("Подчатов", opt(p.subchats, count)),
            (if p.month() { "Дней работы" } else { "Лимит" }, match p.month() {
                true => opt(p.days_active, count),
                false => p.limit_text(),
            }),
        ];
        let kpis = h_flex().gap(px(kit::CARD_GAP)).children(tiles.map(|(label, value)| {
            card(kit::CARD_RADIUS)
                .flex_1()
                .px(px(kit::CARD_PAD_L))
                .py(px(14.))
                .child({
                    // «565 млн» не влезал в узкую плитку («565…»): единица уходит в подпись, «Токенов, млн»
                    let (num, label) = match value.rsplit_once(' ') {
                        Some((n, u)) if u.chars().all(char::is_alphabetic) => (n.to_string(), format!("{label}, {u}")),
                        _ => (value, label.to_string()),
                    };
                    v_flex()
                        .child(div().text_size(px(kit::TEXT_SUB)).line_height(px(kit::LH_SUB)).text_color(t3).truncate().child(label))
                        .child(
                            div()
                                .text_size(px(kit::TEXT_HERO))
                                .line_height(px(kit::LH_HERO))
                                .font_weight(semi)
                                .text_color(figure)
                                .font_features(tnum())
                                .truncate()
                                .child(num),
                        )
                })
        }));

        let chart_card = || card(kit::CHART_RADIUS).px(px(kit::CARD_PAD_L)).pt(px(kit::CARD_PAD_L)).pb(px(12.));
        let top = p.bars.iter().copied().fold(0., f64::max);
        let mut chart = chart_card().flex_1().child(head(format!("Расход {}", if p.hourly { "по часам" } else { "по дням" })));
        chart = match top > 0. {
            false => chart.child(none()),
            true => chart
                .child(
                    h_flex().items_end().h(px(CHART_H)).mt(px(12.)).gap(px(4.)).children(p.bars.iter().enumerate().map(|(n, &h)| {
                        let c: Hsla = if p.cur == Some(n) { accent } else { ink.alpha(0.14) };
                        div()
                            .flex_1()
                            .min_w_0()
                            .h(relative(((h / top) as f32).max(0.02)))
                            .rounded_t(px(4.))
                            .rounded_b(px(2.))
                            .bg(c)
                    })),
                )
                .child(
                    h_flex()
                        .mt(px(6.))
                        .text_size(px(kit::TEXT_SMALL))
                        .text_color(t3)
                        .font_features(tnum())
                        .children(p.axis().into_iter().map(|a| div().flex_1().child(a))),
                ),
        };

        let mut models = chart_card().w(relative(0.38)).flex_shrink_0().child(head("По моделям".into()));
        if p.models.is_empty() {
            models = models.child(none());
        }
        for (i, (name, share)) in p.models.iter().enumerate() {
            models = models.child(
                h_flex()
                    .mt(px(12.))
                    .gap(px(12.))
                    .text_size(px(13.))
                    .child(div().w(px(64.)).flex_shrink_0().text_color(figure).truncate().child(name.clone()))
                    .child(
                        div().flex_1().min_w(px(32.)).h(px(kit::BAR)).rounded(px(2.)).bg(ink.alpha(0.14)).child(
                            div()
                                .h_full()
                                .w(relative(share.clamp(0., 1.) as f32))
                                .rounded(px(2.))
                                .bg(if i == 0 { accent } else { t2 }),
                        ),
                    )
                    .child(
                        div()
                            .w(px(40.))
                            .flex_shrink_0()
                            .text_right()
                            .text_color(t2)
                            .font_features(tnum())
                            .child(format!("{:.0} %", share * 100.)),
                    ),
            );
        }

        page = page
            .child(heading)
            .child(kpis)
            .child(h_flex().items_start().gap(px(kit::CARD_GAP)).child(chart).child(models));
        h_flex().size_full().child(page).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn periods_parse_spec_example() {
        let p = parse_periods(Some(
            r##"{"periods":[
              {"key":"today","title":"Сегодня","tokens":1840000,"chats":7,"subchats":12,"limit_pct":62,
               "days_active":1,"cur":20,"by_hour":[4,2,0,0,0,0,3,8,22,41,37,18,26,52,61,48,33,44,70,88,64,30,0,0],
               "by_model":{"Sonnet":0.31,"Opus":0.58,"DeepSeek":0.11}},
              {"key":"month","title":"Декабрь","tokens":31200000,"chats":96,"subchats":180,"limit_pct":null,
               "days_active":5,"cur":4,"by_day":[70,88,62,81,58,0,0],"by_model":{}}
            ]}"##,
        ));
        assert_eq!(p.len(), 2);
        assert_eq!((p[0].title.as_str(), p[0].hourly, p[0].bars.len(), p[0].cur), ("Сегодня", true, 24, Some(20)));
        assert_eq!(p[0].models[0], ("Opus".into(), 0.58));
        assert_eq!(p[0].limit_text(), "62 %");
        assert_eq!(millions(p[0].tokens.unwrap()), "1,8 млн");
        assert_eq!((millions(565_300_000.), millions(9_960_000.)), ("565 млн".into(), "10 млн".into())); // 1205d:app
        assert!(!p[1].hourly && p[1].models.is_empty());
        assert_eq!(p[1].limit_text(), "5 дней");
    }

    #[test]
    fn old_file_gives_today_and_week_without_charts() {
        let p = parse_periods(Some(r#"{"today":{"chats":31,"tokens":181018672},"week":{"chats":67},"limits":{"five_hour_pct":30,"week_pct":null}}"#));
        assert_eq!(p.len(), 2);
        assert_eq!((p[0].chats, p[0].limit_text().as_str()), (Some(31.), "30 %"));
        assert!(p[0].bars.is_empty() && p[1].tokens.is_none() && p[1].limit_text() == "—");
        for text in [None, Some("не json"), Some("[]"), Some("{}")] {
            assert!(parse_periods(text).is_empty());
        }
        assert_eq!((days(1.), days(3.), days(11.), days(21.)), ("1 день".into(), "3 дня".into(), "11 дней".into(), "21 день".into()));
    }
}
