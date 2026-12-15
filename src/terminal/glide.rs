//! 1206:glide — плавная прокрутка Claude в полноэкранном виде.
//!
//! Claude прокручивает свой текст только целыми строками и сам. Поэтому окно Claude делаем на OVER
//! строк выше видимого: лишние строки сверху Claude рисует настоящим текстом, а мы их не показываем.
//! Колесо двигает картинку внутри этого запаса попиксельно и сразу, а Claude мы тихо догоняем
//! сообщениями колеса так, чтобы запас всегда был: его сдвиг на k строк гасим сдвигом картинки
//! на те же k строк в том же кадре — шва не видно. Остановиться можно где угодно: картинка просто
//! остаётся сдвинутой на дробь строки. Ничего не дорисовываем по догадке — только то, что нарисовал Claude.

use std::hash::Hasher;
use std::time::{Duration, Instant};

use super::element::RenderCell;

/// Строк над видимым окном, которые Claude рисует для нас.
pub(super) const OVER: usize = 12;
/// Доля оставшегося пути за кадр 16 мс (как у плавной прокрутки истории).
const SMOOTH: f32 = 0.4;
const FRAME: Duration = Duration::from_millis(16);
/// Claude молчит дольше — упёрлись в верх или низ разговора.
const GIVE_UP: Duration = Duration::from_millis(250);
/// Без ввода дольше — направление забыто, запас выравниваем на покой.
const CALM: Duration = Duration::from_millis(150);
/// Без ввода и движения дольше — кадры анимации больше не нужны.
const IDLE: Duration = Duration::from_millis(300);
/// Не больше стольких сообщений колеса за кадр.
const BURST: i32 = 24;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Shift {
    pub top: usize,
    pub bottom: usize,
    pub k: usize,
}

pub(super) fn row_hashes(buf: &[RenderCell], cols: usize) -> Vec<u64> {
    if cols == 0 {
        return Vec::new();
    }
    buf.chunks(cols)
        .map(|row| {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            for c in row {
                c.hash_look(&mut h);
            }
            h.finish()
        })
        .collect()
}

/// Сдвиг `prev` → `new`: `down` — текст уехал вниз (колесо вверх). Самая длинная полоса, где строки
/// нового кадра — это строки прошлого, сдвинутые на k; пустые и неподвижные строки не в счёт.
pub(super) fn detect(prev: &[u64], new: &[u64], down: bool, max_k: usize) -> Option<Shift> {
    let rows = prev.len().min(new.len());
    let mut best: Option<(usize, Shift)> = None;
    for k in 1..=max_k.min(rows.saturating_sub(2)) {
        let src = |r: usize| if down { r.checked_sub(k) } else { (r + k < rows).then_some(r + k) };
        let mut run: Option<(usize, usize)> = None; // начало, сколько реально сдвинулось
        for r in 0..=rows {
            let hit = r < rows && src(r).is_some_and(|p| new[r] == prev[p]);
            match (hit, run) {
                (true, None) => run = Some((r, usize::from(new[r] != prev[r]))),
                (true, Some((s, m))) => run = Some((s, m + usize::from(new[r] != prev[r]))),
                (false, Some((s, moved))) => {
                    if moved >= 2 && r - s >= 3 && best.is_none_or(|(m, b)| moved > m || (moved == m && k < b.k)) {
                        let (top, bottom) = if down { (s.saturating_sub(k), r) } else { (s, (r + k).min(rows)) };
                        best = Some((moved, Shift { top, bottom, k }));
                    }
                    run = None;
                }
                (false, None) => {}
            }
        }
    }
    best.map(|(_, s)| s)
}

/// Верхняя линия поля ввода Claude («────» во всю ширину): от неё отсчитываем низ полосы текста.
pub(super) fn input_rule(buf: &[RenderCell], cols: usize) -> Option<usize> {
    if cols < 8 {
        return None;
    }
    let rules: Vec<usize> = buf
        .chunks(cols)
        .enumerate()
        .filter(|(_, row)| row.iter().filter(|c| c.ch() == '─').count() * 10 >= cols * 9)
        .map(|(r, _)| r)
        .collect();
    match rules.len() {
        0 => None,
        1 => Some(rules[0]),
        n => Some(rules[n - 2]),
    }
}

pub(super) struct Over {
    /// Картинка и куда ей надо: строк вверх от места, где стоял Claude, когда это началось.
    pub pos: f32,
    target: f32,
    /// Сдвиг Claude, подтверждённый его кадрами, и отправленный, но ещё не нарисованный (+ вверх).
    claude: i32,
    pending: i32,
    gesture: bool,
    vel: f32,
    dir: i8,
    /// Верх и низ разговора, когда в них упёрлись: дальше Claude не едет.
    floor: Option<i32>,
    ceil: Option<i32>,
    prev: Vec<u64>,
    /// Низ полосы текста = линия поля ввода минус gap (строка статуса и пустая между ними).
    gap: usize,
    last: Instant,
    input: Instant,
    waiting_since: Option<Instant>,
}

impl Over {
    pub(super) fn new() -> Self {
        let now = Instant::now();
        Self {
            pos: 0.,
            target: 0.,
            claude: 0,
            pending: 0,
            gesture: false,
            vel: 0.,
            dir: 0,
            floor: None,
            ceil: None,
            prev: Vec::new(),
            gap: 2,
            last: now,
            input: now - IDLE,
            waiting_since: None,
        }
    }

    /// Колесо: `lines` > 0 — вверх (к старому). Трекпад ведёт картинку сразу, колесо — анимацией.
    pub(super) fn input(&mut self, lines: f32, gesture: bool) {
        let now = Instant::now();
        let dt = now.duration_since(self.input).as_secs_f32().max(0.004);
        let v = lines.abs() * FRAME.as_secs_f32() / dt;
        self.vel = if dt > 0.1 { v } else { 0.5 * self.vel + 0.5 * v };
        let dir = if lines > 0. { 1 } else { -1 };
        if dir != self.dir {
            // поворот: недокрученное в старую сторону выбрасываем
            self.target = self.pos;
        }
        self.dir = dir;
        self.target += lines;
        if let Some(f) = self.floor {
            self.target = self.target.max(f as f32);
        }
        if let Some(c) = self.ceil {
            self.target = self.target.min((c + OVER as i32) as f32);
        }
        if dir < 0 {
            self.ceil = None;
        } else {
            self.floor = None;
        }
        self.gesture = gesture;
        self.input = now;
    }

    /// Пишут в Claude или жмут мышью: он может прыгнуть сам, картинку ставим ровно на его кадр.
    pub(super) fn settle(&mut self) {
        self.pos = self.claude as f32;
        self.target = self.pos;
        self.dir = 0;
    }

    /// Насколько строк полосу текста рисовать ниже кадра Claude (0..=OVER).
    pub(super) fn shift(&self) -> f32 {
        (self.pos - self.claude as f32).clamp(0., OVER as f32)
    }

    /// Низ полосы текста в этом кадре.
    pub(super) fn band_bottom(&self, buf: &[RenderCell], cols: usize) -> Option<usize> {
        input_rule(buf, cols).and_then(|r| r.checked_sub(self.gap)).filter(|&b| b > OVER)
    }

    /// Кадр: `fresh` — сетка собрана заново. `send(up)` отправляет Claude одну строку колеса.
    /// Возвращает `true`, пока нужны кадры анимации.
    pub(super) fn frame(&mut self, buf: &[RenderCell], rows: usize, cols: usize, fresh: bool, send: &mut dyn FnMut(bool)) -> bool {
        let now = Instant::now();
        if fresh && buf.len() == rows * cols {
            let hashes = row_hashes(buf, cols);
            if self.pending != 0 && self.prev.len() == hashes.len() {
                let up = self.pending > 0;
                if let Some(s) = detect(&self.prev, &hashes, up, rows.saturating_sub(5)) {
                    // больше отправленного Claude не сдвигает: лишнее — недорисованный кадр, посчитанный дважды
                    let k = (s.k as i32).min(self.pending.abs());
                    let sign = if up { 1 } else { -1 };
                    self.claude += sign * k;
                    self.pending -= sign * k;
                    self.waiting_since = (self.pending != 0).then_some(now);
                    // плашка «Jump to bottom» в последней строке обрывает полосу раньше: берём наименьший зазор
                    if s.top == 0 && let Some(rule) = input_rule(buf, cols) && rule > s.bottom {
                        self.gap = self.gap.min(rule - s.bottom).max(1);
                    }
                }
            }
            self.prev = hashes;
        }
        // Claude не сдвигается: упёрлись в верх или низ разговора
        if self.pending != 0 && self.waiting_since.is_some_and(|t| now.duration_since(t) > GIVE_UP) {
            if self.pending > 0 {
                self.ceil = Some(self.claude);
                self.target = self.target.min((self.claude + OVER as i32) as f32);
            } else {
                self.floor = Some(self.claude);
                self.target = self.target.max(self.claude as f32);
            }
            self.pending = 0;
            self.waiting_since = None;
        }
        let quiet = now.duration_since(self.input);
        if self.gesture && quiet > Duration::from_millis(80) {
            self.gesture = false;
        }
        // картинка
        let frames = (now.duration_since(self.last).as_secs_f32() / FRAME.as_secs_f32()).clamp(0.1, 8.);
        self.last = now;
        if self.gesture {
            self.pos = self.target;
        } else {
            self.pos += (self.target - self.pos) * (1. - (1. - SMOOTH).powf(frames));
            if (self.target - self.pos).abs() < 0.01 {
                self.pos = self.target;
            }
        }
        // только то, что Claude уже нарисовал: от его кадра до OVER строк выше
        let lo = self.claude as f32;
        let hi = (self.claude + OVER as i32) as f32;
        self.pos = self.pos.clamp(lo, hi);
        if quiet > CALM && !self.gesture && (self.target - self.pos).abs() < 0.01 {
            self.dir = 0;
        }
        // куда вести Claude: вверх — держим его под картинкой, вниз — с запасом в OVER строк, в покое — на целой строке под ней
        let at = self.pos.min(self.target);
        let mut want = match self.dir {
            1 => self.pos.floor() as i32,
            -1 => at.ceil() as i32 - OVER as i32 + 1,
            _ => self.pos.floor() as i32,
        };
        // и не дальше, чем картинка может отъехать от его кадра
        want = want.clamp(self.pos.ceil() as i32 - OVER as i32, self.pos.floor() as i32);
        if let Some(f) = self.floor {
            want = want.max(f);
        }
        if let Some(c) = self.ceil {
            want = want.min(c);
        }
        let diff = (want - (self.claude + self.pending)).clamp(-BURST, BURST);
        if diff != 0 && (self.pending == 0 || (diff > 0) == (self.pending > 0)) {
            for _ in 0..diff.abs() {
                send(diff > 0);
            }
            if self.pending == 0 {
                self.waiting_since = Some(now);
            }
            self.pending += diff;
        }
        self.pending != 0 || (self.target - self.pos).abs() > 0.001 || quiet < IDLE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_band_and_leaves_the_footer() {
        let prev = vec![1, 2, 3, 4, 5, 6, 90, 91];
        let new = vec![7, 8, 1, 2, 3, 4, 90, 91];
        assert_eq!(detect(&prev, &new, true, 4), Some(Shift { top: 0, bottom: 6, k: 2 }));
        assert_eq!(detect(&prev, &new, false, 4), None);
        let up = vec![2, 3, 4, 5, 6, 9, 90, 91];
        assert_eq!(detect(&prev, &up, false, 4), Some(Shift { top: 0, bottom: 6, k: 1 }));
        assert_eq!(detect(&prev, &[1, 2, 3, 4, 5, 7, 90, 91], true, 4), None);
        assert_eq!(detect(&[0; 6], &[0; 6], true, 3), None);
        // как у Claude: в нижней строке полосы плашка «Jump to bottom», она не сдвиг
        let prev = vec![1, 2, 3, 4, 5, 6, 7, 80, 90];
        let new = vec![0, 1, 2, 3, 4, 5, 6, 81, 90];
        assert_eq!(detect(&prev, &new, true, 4), Some(Shift { top: 0, bottom: 7, k: 1 }));
    }

    /// Настоящие кадры Claude Code 2.1.337 (40×110, ускорение колеса выключено): каждый щелчок — строка,
    /// кадры склеивают по 1–24 щелчка. Сумма найденных сдвигов должна совпасть с числом щелчков,
    /// а линия поля ввода — найтись на своём месте.
    #[test]
    fn real_claude_frames_add_up() {
        let fix: std::collections::HashMap<String, Vec<Vec<String>>> =
            serde_json::from_str(include_str!("testdata/claude_wheel.json")).unwrap();
        for (name, want) in [("up_med", 30), ("up_fast", 40), ("down_fast", 40)] {
            let frames = &fix[name];
            let cells: Vec<(Vec<RenderCell>, usize)> = frames
                .iter()
                .map(|f| {
                    let cols = f[0].chars().count();
                    (f.iter().flat_map(|row| row.chars().map(RenderCell::with_char)).collect(), cols)
                })
                .collect();
            let hashes: Vec<Vec<u64>> = cells.iter().map(|(c, cols)| row_hashes(c, *cols)).collect();
            let up = name.starts_with("up");
            let got: usize = hashes.windows(2).filter_map(|w| detect(&w[0], &w[1], up, w[0].len() - 5)).map(|s| s.k).sum();
            assert_eq!(got, want, "{name}");
            for (c, cols) in &cells {
                assert_eq!(input_rule(c, *cols), Some(35), "{name}");
            }
        }
    }

    /// Claude-двойник: разговор из 400 строк, полоса текста и низ «статус, пусто, линия, ввод, линия».
    struct Fake {
        c: i32,
        pending: i32,
    }
    const BAND: usize = OVER + 20;
    const ROWS: usize = BAND + 5;
    const COLS: usize = 10;
    impl Fake {
        fn frame(&self) -> Vec<RenderCell> {
            let mut out = Vec::new();
            for r in 0..ROWS {
                let ch = if r < BAND {
                    char::from_u32(0x4e00 + (400 - self.c as usize - BAND + r) as u32).unwrap()
                } else if r == BAND + 2 || r == BAND + 4 {
                    '─'
                } else if r == BAND {
                    '●'
                } else {
                    ' '
                };
                out.extend((0..COLS).map(|_| RenderCell::with_char(ch)));
            }
            out
        }
        fn take(&mut self, sends: &[bool]) {
            for &up in sends {
                self.pending += if up { 1 } else { -1 };
            }
        }
        fn apply(&mut self) -> bool {
            let moved = self.pending != 0;
            self.c = (self.c + self.pending).clamp(0, 300);
            self.pending = 0;
            moved
        }
    }

    /// Гоняет кадры: `script[f]` — ввод на кадре f. Возвращает видимое положение (строк вверх) по кадрам.
    fn run(o: &mut Over, fake: &mut Fake, script: &[(usize, f32, bool)], frames: usize) -> Vec<f32> {
        let mut shown = Vec::new();
        for f in 0..frames {
            for &(at, l, g) in script {
                if at == f {
                    o.input(l, g);
                }
            }
            let fresh = fake.apply() || f == 0;
            let buf = fake.frame();
            o.last -= FRAME;
            o.input -= FRAME;
            if let Some(t) = o.waiting_since.as_mut() {
                *t -= FRAME;
            }
            let mut sends = Vec::new();
            o.frame(&buf, ROWS, COLS, fresh, &mut |up| sends.push(up));
            fake.take(&sends);
            // что видно: Claude стоит на c, полоса нарисована ниже на shift
            assert_eq!(o.claude, fake.c, "кадр {f}: счёт Claude разошёлся");
            assert_eq!(o.band_bottom(&buf, COLS), Some(BAND));
            let s = o.shift();
            assert!((0. ..=OVER as f32).contains(&s));
            shown.push(fake.c as f32 + s);
        }
        shown
    }

    fn smooth(shown: &[f32], max_step: f32) {
        for w in shown.windows(2) {
            assert!((w[1] - w[0]).abs() <= max_step + 1e-3, "скачок {:?}", shown);
        }
    }

    #[test]
    fn a_notch_starts_at_once_and_can_rest_between_lines() {
        let (mut o, mut fake) = (Over::new(), Fake { c: 0, pending: 0 });
        let shown = run(&mut o, &mut fake, &[(1, 2.5, false)], 50);
        // трогается в том же кадре, без ожидания Claude
        assert!(shown[1] > 0.5, "{shown:?}");
        smooth(&shown, 2.5 * 0.5);
        assert!(shown.windows(2).all(|w| w[1] >= w[0] - 1e-4));
        // встала между строк, Claude на целой строке под ней
        assert!((shown.last().unwrap() - 2.5).abs() < 1e-3, "{shown:?}");
        assert_eq!(fake.c, 2);
    }

    #[test]
    fn fast_wheel_both_ways_has_no_jumps() {
        let (mut o, mut fake) = (Over::new(), Fake { c: 0, pending: 0 });
        let mut script: Vec<(usize, f32, bool)> = (0..20).map(|i| (1 + i, 3., false)).collect();
        script.extend((0..20).map(|i| (40 + i, -3., false)));
        let shown = run(&mut o, &mut fake, &script, 100);
        smooth(&shown, 3.1);
        assert!(shown.iter().cloned().fold(0., f32::max) > 50., "{shown:?}");
        assert!(shown.last().unwrap().abs() < 1e-3, "{shown:?}");
    }

    #[test]
    fn trackpad_follows_the_finger_both_ways() {
        let (mut o, mut fake) = (Over::new(), Fake { c: 50, pending: 0 });
        o.claude = 50;
        o.pos = 50.;
        o.target = 50.;
        let mut script: Vec<(usize, f32, bool)> = (0..30).map(|i| (1 + i, 0.37, true)).collect();
        script.extend((0..30).map(|i| (40 + i, -0.41, true)));
        let shown = run(&mut o, &mut fake, &script, 90);
        // палец ведёт картинку кадр в кадр, без ступенек
        for f in 2..30 {
            assert!((shown[f] - shown[f - 1] - 0.37).abs() < 1e-3, "кадр {f}: {shown:?}");
        }
        for f in 42..70 {
            assert!((shown[f] - shown[f - 1] + 0.41).abs() < 1e-3, "кадр {f}: {shown:?}");
        }
    }

    #[test]
    fn the_bottom_of_the_talk_stops_the_picture() {
        let (mut o, mut fake) = (Over::new(), Fake { c: 0, pending: 0 });
        let shown = run(&mut o, &mut fake, &[(1, -5., false)], 40);
        assert!(shown.iter().all(|&s| s.abs() < 1e-3), "{shown:?}");
    }
}
