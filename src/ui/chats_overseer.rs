//! 1205c:side — the watcher of the chats (`~/bin/overseer`) as the sidebar
//! sees it: who watches, who is watched, and what the watcher last told each.
//! The script writes `overseer.json`; no file, no watcher, nothing is drawn.
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::Value;

/// The file is small, but nobody needs it fresher than this.
const EVERY: Duration = Duration::from_secs(5);
const SHORT_DAYS: [&str; 7] = ["вс", "пн", "вт", "ср", "чт", "пт", "сб"];

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Watched {
    pub(crate) prio: String,
    pub(crate) order: Option<String>,
    pub(crate) live: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Overseer {
    /// Session id of the chat that watches.
    pub(crate) id: String,
    /// Where the 5-hour window should be by now, in percent.
    pub(crate) target: Option<f32>,
    pub(crate) chats: HashMap<String, Watched>,
}

impl Overseer {
    /// Read leniently: the script is another program's, a missing key is not a reason to draw nothing.
    pub(crate) fn parse(text: &str) -> Option<Self> {
        let v: Value = serde_json::from_str(text).ok()?;
        let id = v.get("overseer")?.as_str()?.to_string();
        if id.is_empty() {
            return None;
        }
        let chats = v
            .get("chats")
            .and_then(Value::as_object)
            .map(|m| {
                m.iter()
                    .map(|(k, c)| {
                        let text = |f: &str| c.get(f).and_then(Value::as_str).map(str::to_string);
                        let w = Watched {
                            prio: text("prio").unwrap_or_default(),
                            order: text("order"),
                            live: c.get("live").and_then(Value::as_bool).unwrap_or(true),
                        };
                        (k.clone(), w)
                    })
                    .collect()
            })
            .unwrap_or_default();
        Some(Self { id, target: v.get("target").and_then(Value::as_f64).map(|t| t as f32), chats })
    }

    /// How many chats it watches now.
    pub(crate) fn watching(&self) -> usize {
        self.chats.values().filter(|w| w.live).count()
    }

    pub(crate) fn tip(&self) -> String {
        let n = self.watching();
        let chats = match (n % 10, n % 100) {
            (1, r) if r != 11 => "чатом",
            _ => "чатами",
        };
        format!("Смотрящий: следит за {n} {chats}")
    }
}

/// The file as it was read at most `EVERY` ago: the sidebar asks once a second.
pub(crate) fn read() -> Option<Overseer> {
    static LAST: Mutex<Option<(Instant, Option<Overseer>)>> = Mutex::new(None);
    let mut last = LAST.lock().ok()?;
    if let Some((_, seen)) = last.as_ref().filter(|(at, _)| at.elapsed() < EVERY) {
        return seen.clone();
    }
    let seen = crate::core::config::config_path("overseer.json")
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| Overseer::parse(crate::core::config::strip_bom(&t)));
    *last = Some((Instant::now(), seen.clone()));
    seen
}

/// The quiet word at a watched chat's edge, and whether it is a warning.
/// "keep" is the norm and says nothing.
pub(crate) fn order_label(order: Option<&str>) -> Option<(&'static str, bool)> {
    match order? {
        "slow" => Some(("сбавь", false)),
        "pause" => Some(("пауза", true)),
        "stop" => Some(("стоп", true)),
        "go" => Some(("быстрее", false)),
        "burn" => Some(("остаток", false)),
        _ => None,
    }
}

/// When a limit resets, as the card tells it: "до 18:20" today, "до вт 09:00"
/// on another day. `at` gives weekday (0 is Sunday), hour and minute of a Unix time.
pub(crate) fn reset_label(
    reset: i64,
    now: i64,
    at: impl Fn(i64) -> Option<(usize, i32, i32)>,
) -> String {
    if reset <= 0 {
        return String::new();
    }
    let Some((day, h, m)) = at(reset) else {
        return String::new();
    };
    let today = reset - now < 24 * 3600 && at(now).is_some_and(|(d, _, _)| d == day);
    match (today, SHORT_DAYS.get(day)) {
        (false, Some(d)) => format!("до {d} {h:02}:{m:02}"),
        _ => format!("до {h:02}:{m:02}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // A fixed clock: 1970-01-01 was a Thursday (4); no zone, so the hour is the UTC one.
    fn utc(t: i64) -> Option<(usize, i32, i32)> {
        Some((((t / 86400 + 4) % 7) as usize, (t % 86400 / 3600) as i32, (t % 3600 / 60) as i32))
    }

    #[test]
    fn chats_the_norm_says_nothing_and_the_rest_one_word() {
        assert_eq!(order_label(None), None);
        assert_eq!(order_label(Some("keep")), None);
        assert_eq!(order_label(Some("slow")), Some(("сбавь", false)));
        assert_eq!(order_label(Some("go")), Some(("быстрее", false)));
        assert_eq!(order_label(Some("burn")), Some(("остаток", false)));
        assert_eq!(order_label(Some("pause")), Some(("пауза", true)));
        assert_eq!(order_label(Some("stop")), Some(("стоп", true)));
        assert_eq!(order_label(Some("новое")), None);
    }

    #[test]
    fn limits_reset_is_the_time_today_and_a_day_with_it_otherwise() {
        let day = 86400;
        let now = 3 * day + 10 * 3600; // Sunday 10:00
        assert_eq!(reset_label(now + 8 * 3600 + 20 * 60, now, utc), "до 18:20");
        assert_eq!(reset_label(now + 2 * day - 3600, now, utc), "до вт 09:00");
        // The same weekday a week on is not today.
        assert_eq!(reset_label(now + 7 * day, now, utc), "до вс 10:00");
        assert_eq!(reset_label(0, now, utc), "");
        assert_eq!(reset_label(now + 100, now, |_| None), "");
    }

    #[test]
    fn chats_the_watcher_file_is_read_leniently() {
        assert_eq!(Overseer::parse("{"), None);
        assert_eq!(Overseer::parse(r#"{"overseer": ""}"#), None);
        let o = Overseer::parse(
            r#"{"overseer":"a","target":63,"chats":{"b":{"name":"B","prio":"main","order":"slow","live":true},"c":{"order":null,"live":false}}}"#,
        )
        .unwrap();
        assert_eq!((o.id.as_str(), o.target, o.watching()), ("a", Some(63.), 1));
        assert_eq!(o.chats["b"].order.as_deref(), Some("slow"));
        assert_eq!(o.chats["c"].order, None);
        assert_eq!(o.tip(), "Смотрящий: следит за 1 чатом");
    }
}
