//! 1205d:app — строка ponytail band этого чата: цена, ходы, время агента, тесты.
//! Band пишет её после каждого хода в ~/.config/ponytail/band/<проект>.csv; здесь только чтение.
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Band {
    pub cost: f64,
    pub turns: u32,
    pub minutes: f64,
    pub tests: String,
}

fn dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| crate::core::agent_history::home().map(|h| h.join(".config")))?;
    Some(base.join("ponytail/band"))
}

/// Последняя строка band для сессии с этим id (ключ строки — первые 8 знаков id и время старта).
pub(crate) fn read(session: &str) -> Option<Band> {
    let prefix = format!("{}-", session.get(..8)?);
    let mut best: Option<(String, Band)> = None;
    for entry in std::fs::read_dir(dir()?).ok()?.flatten() {
        if entry.path().extension().is_none_or(|e| e != "csv") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(entry.path()) else { continue };
        let mut lines = text.lines();
        let head = fields(lines.next().unwrap_or(""));
        let col = |name: &str| head.iter().position(|h| h == name);
        let (Some(key), Some(started), Some(cost), Some(turns), Some(minutes), Some(tests)) =
            (col("key"), col("started"), col("cost_usd"), col("turns"), col("agent_minutes"), col("tests"))
        else {
            continue;
        };
        for line in lines.filter(|l| l.starts_with(&prefix)) {
            let f = fields(line);
            let get = |i: usize| f.get(i).map(String::as_str).unwrap_or("");
            if !get(key).starts_with(&prefix) || best.as_ref().is_some_and(|(s, _)| s.as_str() >= get(started)) {
                continue;
            }
            best = Some((get(started).to_string(), Band {
                cost: get(cost).parse().unwrap_or(0.),
                turns: get(turns).parse().unwrap_or(0),
                minutes: get(minutes).parse().unwrap_or(0.),
                tests: get(tests).to_string(),
            }));
        }
    }
    best.map(|(_, b)| b)
}

/// Поля строки CSV: запятые внутри кавычек не делят, "" — кавычка.
fn fields(line: &str) -> Vec<String> {
    let (mut out, mut cur, mut quoted) = (Vec::new(), String::new(), false);
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match (c, quoted) {
            ('"', true) if chars.peek() == Some(&'"') => {
                cur.push('"');
                chars.next();
            }
            ('"', _) => quoted = !quoted,
            (',', false) => out.push(std::mem::take(&mut cur)),
            _ => cur.push(c),
        }
    }
    out.push(cur);
    out
}

impl Band {
    /// «$7.25 · 21 ход · 9 ч 22 мин · ✓ 2635» и тон тестов: Some(true) прошли, Some(false) упали.
    pub(crate) fn line(&self) -> (String, Option<(String, bool)>) {
        let turns = match (self.turns % 10, self.turns % 100) {
            (1, n) if n != 11 => "ход",
            (2..=4, n) if !(12..=14).contains(&n) => "хода",
            _ => "ходов",
        };
        let m = self.minutes.round() as u64;
        let time = match m / 60 {
            0 => format!("{m} мин"),
            h => format!("{h} ч {} мин", m % 60),
        };
        let mut parts = vec![format!("${:.2}", self.cost)];
        if self.turns > 0 {
            parts.push(format!("{} {turns}", self.turns));
        }
        if m > 0 {
            parts.push(time);
        }
        let num = |word: &str| self.tests.split_whitespace().zip(self.tests.split_whitespace().skip(1)).find(|(_, w)| w.trim_end_matches(',') == word).map(|(n, _)| n.to_string());
        let tests = num("failed").map(|n| (format!("✗ {n}"), false)).or_else(|| num("passed").map(|n| (format!("✓ {n}"), true)));
        (parts.join(" · "), tests)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoted_fields_and_line() {
        let f = fields(r#"de09bd73-1,2026-12-04 22:03,laptop,"<p id=""d7"">, x",7.25,21,562.1"#);
        assert_eq!(f[3], r#"<p id="d7">, x"#);
        assert_eq!(f[4], "7.25");
        let b = Band { cost: 7.25, turns: 21, minutes: 562.1, tests: "2635 passed".into() };
        assert_eq!(b.line(), ("$7.25 · 21 ход · 9 ч 22 мин".into(), Some(("✓ 2635".into(), true))));
        let b = Band { cost: 0.5, turns: 3, minutes: 4., tests: "2 failed, 10 passed".into() };
        assert_eq!(b.line(), ("$0.50 · 3 хода · 4 мин".into(), Some(("✗ 2".into(), false))));
        assert_eq!(Band { tests: "not run".into(), ..b }.line().1, None);
    }
}
