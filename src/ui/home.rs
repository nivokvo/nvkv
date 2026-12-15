// nvkv: modified from upstream tty7 (Apache-2.0). See NOTICE and docs/CHANGES-FROM-TTY7.md.
use std::collections::HashMap;
use std::time::Duration;

use gpui::{
    Animation, AnimationExt as _, App, Context, Entity, KeyDownEvent, Keystroke, MouseButton,
    Subscription, div, prelude::*, px,
};
use gpui_component::input::{self, Input, InputEvent, InputState};
use gpui_component::kbd::Kbd;
use gpui_component::button::ButtonVariants as _; // 1205d:app
use gpui_component::menu::DropdownMenu as _; // 1205d:app
use gpui_component::{ActiveTheme as _, Icon, IconName, Sizable as _, Size, h_flex, v_flex};

use crate::core::cli_agent::CLIAgent; // 1205d:app
use crate::core::config::{Config, unix_now};
use crate::ui::kit;
use crate::ui::mark::{Dot, Mood};
use crate::core::chats::ChatStatus; // 1205d:app
use crate::ui::screen::Screen;

use crate::core::actions::{NewAgentTab, NewTab, ReopenClosedTab};
use crate::core::session::{SessionPane, SessionTab};
use crate::ui::app::Tty7App;
use crate::ui::i18n::{L10nKey, t, t_fmt, t_plural};

/// What a window with no tabs open can actually do. `SplitRight`/`SplitDown`
/// were listed here too, but both need a pane to split and return without a
/// word when there is none — the home page was advertising two chords that do
/// nothing from the only screen that offers them. `ReopenClosedTab` earns its
/// row only while something is on the closed stack.
const HOME_SHORTCUTS: [&str; 3] = ["NewAgentTab", "NewTab", "ReopenClosedTab"];

/// The shortcut list under the logo. Rows are the sidebar's 28px step rather
/// than the old 42px buttons: five of them stacked at that height read as a
/// wall of controls on a page whose only job is to say "press ⌘T".
const HOME_LIST_W: f32 = 340.;
const HOME_ROW_H: f32 = 28.;

/// A row's text inset: its hover fill bleeds this far past the label and the
/// cap on either side.
const HOME_ROW_PAD: f32 = 10.;

const CLOSED_LABEL_MAX: usize = 20;

fn closed_tab_label(tab: &SessionTab) -> Option<String> {
    if let Some(name) = tab.name.as_ref() {
        let name = name.trim();
        if !name.is_empty() {
            return Some(clamp_label(name));
        }
    }
    first_leaf_cwd(&tab.pane)
        .and_then(|p| p.file_name())
        .map(|s| clamp_label(&s.to_string_lossy()))
}

fn first_leaf_cwd(pane: &SessionPane) -> Option<&std::path::PathBuf> {
    match pane {
        SessionPane::Leaf { cwd, .. } => cwd.as_ref(),
        SessionPane::Split { a, b, .. } => first_leaf_cwd(a).or_else(|| first_leaf_cwd(b)),
    }
}

fn clamp_label(s: &str) -> String {
    if s.chars().count() > CLOSED_LABEL_MAX {
        format!("{}…", s.chars().take(CLOSED_LABEL_MAX).collect::<String>())
    } else {
        s.to_string()
    }
}

pub(crate) const PICKER_PATH_MAX: usize = 34;

pub(crate) fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

const DAY: u64 = 86_400;
const WEEK: u64 = 7 * DAY;
/// A twelfth of a year, not 30 days. Dividing by 30 would report "0 months
/// ago" for the five days between the last whole week and the first whole
/// 30-day month; a twelfth tiles the year with no such seam.
const MONTH: u64 = 31_536_000 / 12;
const YEAR: u64 = 365 * DAY;

pub(crate) fn relative_time(now: u64, then: u64) -> String {
    if then == 0 || then >= now {
        return t(L10nKey::HomeTimeJustNow).to_string();
    }
    let secs = now - then;
    match secs {
        s if s < 60 => t(L10nKey::HomeTimeJustNow).to_string(),
        s if s < 3_600 => t_plural(L10nKey::HomeTimeMinutesAgo, (s / 60) as usize, &[]),
        s if s < 7_200 => t(L10nKey::HomeTimeHourAgo).to_string(),
        s if s < DAY => t_plural(L10nKey::HomeTimeHoursAgo, (s / 3_600) as usize, &[]),
        s if s < 2 * DAY => t(L10nKey::HomeTimeYesterday).to_string(),
        s if s < WEEK => t_plural(L10nKey::HomeTimeDaysAgo, (s / DAY) as usize, &[]),
        // The ladder used to stop here, so a workspace last opened a year ago
        // and one opened eight days ago both read "over a week ago". In the
        // switcher, where recency is the whole reason the line is there, that
        // collapsed the interesting half of the range into one label.
        s if s < MONTH => t_plural(L10nKey::HomeTimeWeeksAgo, (s / WEEK) as usize, &[]),
        s if s < YEAR => t_plural(L10nKey::HomeTimeMonthsAgo, (s / MONTH) as usize, &[]),
        _ => t(L10nKey::HomeTimeOverYearAgo).to_string(),
    }
}

/// How long something has been going on, as short as a status line can take
/// it: `<1m`, `14m`, `2h`, `3d`. Whole minutes at the finest, so a label
/// built from it changes once a minute, not on every frame or tray poll.
pub(crate) fn compact_age(secs: u64) -> String {
    let unit = |key, n: u64| t_fmt(key, &[("count", &n.to_string())]);
    match secs {
        s if s < 60 => t(L10nKey::AgeUnderMinute).to_string(),
        s if s < 3_600 => unit(L10nKey::AgeMinutes, s / 60),
        s if s < DAY => unit(L10nKey::AgeHours, s / 3_600),
        s => unit(L10nKey::AgeDays, s / DAY),
    }
}

/// "waiting 3m": the line the tray and the switcher put beside an agent that
/// has been blocked on the user for `secs`.
pub(crate) fn waiting_for(secs: u64) -> String {
    t_fmt(L10nKey::AgentWaitingFor, &[("age", &compact_age(secs))])
}

/// `home` belongs to the machine the workspace is on — every row here can
/// name a directory on another one, and this machine's home says nothing
/// about those (#580). `None` shows the path in full.
pub(crate) fn display_path(path: &std::path::Path, home: Option<&std::path::Path>) -> String {
    let text = path.to_string_lossy();
    let text = crate::ui::path_display::readable_path(&text);
    // Same home-abbreviation the Info panel and tab strip use: separators
    // normalized, case folded (#544).
    let shortened = crate::ui::path_display::abbreviate_home(&text, home).into_owned();
    if shortened.chars().count() <= PICKER_PATH_MAX {
        return shortened;
    }
    let tail: String = shortened
        .chars()
        .skip(shortened.chars().count() - PICKER_PATH_MAX)
        .collect();
    format!("…{}", snap_to_separator(&tail))
}

/// Drops a leading half-component from a front-elided path.
///
/// Cutting at a character count lands mid-name as often as not, and the
/// remainder reads as a directory that exists: "…eeply/nested/projects" offers
/// "eeply" with the same weight as "nested". A partial name carries no
/// information the rest of the path does not, so it goes — unless it is the
/// longer half, which happens when a single component overruns the whole
/// budget and there is nothing else left to show.
fn snap_to_separator(tail: &str) -> &str {
    let Some(cut) = tail.find('/') else {
        return tail;
    };
    let (dropped, kept) = tail.split_at(cut);
    if dropped.is_empty() || dropped.chars().count() <= kept.chars().count() {
        kept
    } else {
        tail
    }
}

/// The first keystroke bound to `action`, as a `Keystroke`.
///
/// `key_hint` below formats one of these into text. Callers that hand the
/// chord to a `Tooltip` want the stroke itself: a `Kbd` built from it renders
/// as a shortcut — a step down in size and colour from the label — where a
/// formatted string can only be concatenated onto the end of one.
pub(crate) fn key_stroke(action: &str, cx: &App) -> Option<Keystroke> {
    let spec = crate::ui::keymap::effective_key(action, cx)?;
    let first = spec.split_whitespace().next()?;
    Keystroke::parse(first).ok()
}

/// The first stroke of `action`'s binding, one token per key.
fn key_tokens(action: &str, cx: &App) -> Option<Vec<String>> {
    let spec = crate::ui::keymap::effective_key(action, cx)?;
    let first = spec.split_whitespace().next()?;
    Some(crate::ui::keymap::key_tokens(first))
}

pub(crate) fn key_hint(action: &str, cx: &App) -> Option<String> {
    Some(Kbd::format(&key_stroke(action, cx)?))
}

fn home_shortcut_label(action: &str, closed: Option<&str>) -> String {
    let label = match action {
        "NewAgentTab" => "Новый чат Claude",
        "NewTab" => "Новый терминал",
        "ReopenClosedTab" => crate::ui::i18n::t(crate::ui::i18n::L10nKey::HomeReopenClosedTab),
        "ToggleSwitcher" => crate::ui::i18n::t(crate::ui::i18n::L10nKey::HomeSwitchWorkspace),
        "TogglePalette" => crate::ui::i18n::t(crate::ui::i18n::L10nKey::HomeSearchEverywhere),
        "SplitRight" => crate::ui::i18n::t(crate::ui::i18n::L10nKey::HomeSplitRight),
        "SplitDown" => crate::ui::i18n::t(crate::ui::i18n::L10nKey::HomeSplitDown),
        "OpenSettings" => crate::ui::i18n::t(crate::ui::i18n::L10nKey::HomeSettings),
        _ => action,
    };
    if action == "ReopenClosedTab" {
        if let Some(name) = closed {
            return t_fmt(L10nKey::HomeReopenNamed, &[("name", name)]);
        }
    }
    label.to_string()
}

/// 1205d:app — режим поля на доме: что уйдёт по Enter.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum StartMode {
    /// 0812: claude-free — Claude Code в духе Freehand: короткий промпт, один Bash, без скиллов и MCP.
    /// 1012 Глеб: два режима — «Чат» (это free) и оркестратор; обычный claude и терминал убраны.
    #[default]
    Free,
    Orch,
}

impl StartMode {
    const ALL: [StartMode; 2] = [StartMode::Free, StartMode::Orch];

    fn next(self) -> Self {
        match self {
            StartMode::Free => StartMode::Orch,
            StartMode::Orch => StartMode::Free,
        }
    }

    fn label(self) -> &'static str {
        match self {
            StartMode::Free => "Чат",
            StartMode::Orch => "Оркестратор",
        }
    }

    /// 1205d:app — подпись под режимами: что сделает Enter.
    fn hint(self) -> &'static str {
        match self {
            StartMode::Free => "Один разговор с Claude в выбранной папке",
            StartMode::Orch => "Разобьёт задачу на куски, раздаст подчатам и примет работу",
        }
    }

    fn placeholder(self) -> &'static str {
        match self {
            StartMode::Free => "Опишите задачу",
            StartMode::Orch => "Поставьте задачу оркестратору",
        }
    }
}

/// 1205d:app — состояние нового дома (поле ввода, режим).
#[derive(Default)]
pub(crate) struct StartState {
    input: Option<Entity<InputState>>,
    mode: StartMode,
    _sub: Option<Subscription>,
    // 1205d:app: что выбрано под полем: папка, модель и усилие нового чата; пусто — как раньше (авто)
    dir: Option<std::path::PathBuf>,
    model: &'static str,
    effort: &'static str,
    /// Вставленное карточками над полем; в задачу уходит путями.
    attach: Vec<Attach>,
}

/// Вложение поля дома: картинка превью, длинный вставленный текст или файл карточкой.
#[derive(Clone, Debug, PartialEq)]
struct Attach {
    path: std::path::PathBuf,
    kind: AttachKind,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum AttachKind {
    Image,
    /// Строк во вставленном тексте.
    Text(usize),
    File,
}

impl Attach {
    fn of(path: std::path::PathBuf) -> Self {
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        let image = matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp" | "heic" | "tif" | "tiff" | "bmp");
        Attach { path, kind: if image { AttachKind::Image } else { AttachKind::File } }
    }

    /// Как вложение уходит в задачу: путём (с пробелом в кавычках), текст с пометкой прочесть.
    fn word(&self) -> String {
        let p = self.path.display().to_string();
        let p = if p.contains(' ') { format!("\"{p}\"") } else { p };
        match self.kind {
            AttachKind::Text(_) => format!("(вставленный текст, прочти файл {p})"),
            _ => p,
        }
    }
}

/// Длинная вставка уходит карточкой, а не простынёй в поле.
fn long_paste(text: &str) -> bool {
    text.lines().count() > 5 || text.chars().count() > 600
}

/// Вставленный текст файлом рядом с картинками из буфера; имя по содержимому, повтор не плодит файлы.
fn write_pasted_text(text: &str) -> Option<std::path::PathBuf> {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    let dir = crate::terminal::view::paste_dir()?;
    let path = dir.join(format!("text-{:016x}.txt", h.finish()));
    std::fs::write(&path, text).ok()?;
    Some(path)
}

fn lines_word(n: usize) -> String {
    let w = match (n % 10, n % 100) {
        (1, r) if r != 11 => "строка",
        (2..=4, r) if !(12..=14).contains(&r) => "строки",
        _ => "строк",
    };
    format!("{n} {w}")
}

/// 1205d:app: модели нового чата: псевдонимы claude --model.
// 1212:auto — без «авто» (Глеб им не пользуется); Fable — в списке. Пусто = первая строка.
const START_MODELS: [(&str, &str); 4] = [("opus", "Opus"), ("fable", "Fable"), ("sonnet", "Sonnet"), ("haiku", "Haiku")];
/// 1212:auto — усилие по умолчанию, пока не выбрано другое.
const START_EFFORT: &str = "high";

fn start_model_key(m: &'static str) -> &'static str {
    if m.is_empty() { START_MODELS[0].0 } else { m }
}

fn start_effort_key(e: &'static str) -> &'static str {
    if e.is_empty() { START_EFFORT } else { e }
}

/// Флаги модели и усилия перед задачей: «claude -- 'x'» → «claude --model opus --effort high -- 'x'».
fn with_flags(line: String, model: &str, effort: &str) -> String {
    let mut flags = String::new();
    if !model.is_empty() {
        flags += &format!(" --model {model}");
    }
    if !effort.is_empty() {
        flags += &format!(" --effort {effort}");
    }
    match flags.is_empty() {
        true => line,
        false => line.replacen(" -- ", &format!("{flags} -- "), 1),
    }
}

/// 1205d:app — куда ведёт строка недавних: оркестратор в свой вид, чат в свой.
fn screen_of(r: &crate::ui::chats::RecentCard) -> Screen {
    match r.orch && !crate::ui::orch_graph::closed(&r.id) {
        true => Screen::Orch(r.id.clone()),
        false => Screen::Chat(r.id.clone()),
    }
}

/// 1205d:app — приставка к задаче оркестратора (решение 6).
// 1205d:app: первым ходом оркестратор рисует граф и задаёт вопросы, работу начинает после ответа
pub(crate) const ORCH_PREFIX: &str = "Режим: оркестратор nvkv. Сначала реши сам: граф нужен при 3+ независимых кусках по 30+ минут; меньше — делай сам как обычный чат, протокол не читай. Граф — тогда протокол целиком: cat ~/.config/claude-free/orch.md (подробности по ссылкам оттуда); первым ходом только шаги «Первый ход». Задача:";
const NICK: &str = "nivokvo";

/// 1205d:app — строка для шелла новой вкладки; `None`: в режиме чата пусто, слать нечего.
/// В режиме терминала пустая строка значит чистую вкладку.
/// 1212:agent — Глеб: все чаты по умолчанию во втором пользователе Mac (agent).
/// Строка запуска уходит в `nvkv-agent tty`, оболочкой агента. Выключатель: файл
/// ~/.config/tty7/local-chats — тогда чат идёт здесь, как раньше; без nvkv-agent тоже здесь.
fn in_agent_profile(line: String, cwd: Option<&std::path::Path>) -> String {
    let home = std::env::home_dir().unwrap_or_default();
    let bridge = home.join("bin/nvkv-agent");
    if home.join(".config/tty7/local-chats").exists() || !bridge.exists() {
        return line;
    }
    agent_line(&bridge.to_string_lossy(), &line, cwd.unwrap_or(&home))
}

fn sh_q(s: &str) -> String {
    format!("'{}'", s.replace('\'', r#"'\''"#))
}

fn agent_line(bridge: &str, line: &str, cwd: &std::path::Path) -> String {
    format!("{} tty --cwd {} -- /bin/zsh -lc {}", sh_q(bridge), sh_q(&cwd.to_string_lossy()), sh_q(line))
}

fn start_line(mode: StartMode, text: &str, overrides: &HashMap<String, String>) -> Option<String> {
    // Строка уходит в pty как набранная: Tab, ^C, ^D, перевод строки из вставки сработали бы как клавиши.
    let text: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let text = text.trim();
    let _ = overrides;
    let task = match mode {
        _ if text.is_empty() => return None,
        StartMode::Free => text.to_string(),
        StartMode::Orch => format!("{ORCH_PREFIX} {text}"),
    };
    // ~/bin/claude-free сам идёт через ~/bin/claude (прокси) со своими флагами;
    // 0812 Глеб: оркестратор тоже на free, протокол — короткий ~/.config/claude-free/orch.md
    let bin = "claude-free";
    // Задача — текст, не флаг и не путь: «--» перед ней, кавычки целиком (quote_for_shell оставил бы «~/» голым).
    #[cfg(unix)]
    let task = format!("'{}'", task.replace('\'', r"'\''"));
    #[cfg(not(unix))]
    let task = tty7_core::core::shell_quote::quote_for_shell(&task, None);
    Some(format!("{bin} -- {task}"))
}

fn greeting(hour: u32) -> &'static str {
    match hour {
        0..=4 => "Доброй ночи",
        5..=11 => "Доброе утро",
        12..=17 => "Добрый день",
        _ => "Добрый вечер",
    }
}

fn local_hour() -> u32 {
    #[cfg(unix)]
    {
        // SAFETY: localtime_r пишет только в переданный tm.
        unsafe {
            let now = libc::time(std::ptr::null_mut());
            let mut tm: libc::tm = std::mem::zeroed();
            if !libc::localtime_r(&now, &mut tm).is_null() {
                return tm.tm_hour as u32;
            }
        }
    }
    // shortcut: без unix берём час UTC, приветствие может сбиться на пояс.
    ((now_secs() / 3_600) % 24) as u32
}

impl Tty7App {
    /// 1205d:app — новый дом по v2/home.html: знак, приветствие, что сейчас идёт, поле, режимы, недавние.
    pub(crate) fn render_start(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let input = self.start_input(window, cx);
        let mode = self.start.mode;
        let cwd = self.start_cwd(window, cx);
        let all = self.recent_cards(usize::MAX);
        // Вернулись на дом, а фокус никуда не смотрит или стоит на самом доме: поле готово к набору.
        if window.focused(cx).is_none() || self.home_focus.is_focused(window) {
            self.focus_start(window, cx);
        }

        let theme = cx.theme();
        let dark = theme.mode.is_dark();
        let orch = mode == StartMode::Orch;
        let base = theme.drag_border;
        let violet: gpui::Hsla = kit::orch(cx); // 1215:grey
        let accent = if orch { violet } else { base };
        // --base-ink и --orch-ink прототипа: акцент текстом темнее (в тёмной теме светлее).
        let ink_of = |c: gpui::Hsla| match dark {
            true => c.blend(gpui::white().alpha(0.42)),
            false => c.blend(gpui::black().alpha(0.2)),
        };
        let (base_ink, orch_ink) = (ink_of(base), ink_of(violet));
        let ink = kit::ink(cx);
        let (t1, t2, t3) = (ink.opacity(kit::INK_T1), ink.opacity(kit::INK_T2), ink.opacity(kit::INK_T3));
        let (card, line) = (kit::card_fill(cx), kit::card_line(cx));
        let hair = ink.opacity(kit::HAIR);
        let solid = kit::on_glass(gpui::white().alpha(if dark { 0.13 } else { 0.78 }), cx);
        let hover = card.blend(ink.alpha(0.055));
        let family = crate::ui::chats::sidebar_family(cx);
        let focused = gpui::Focusable::focus_handle(input.read(cx), cx).is_focused(window);
        let blank = input.read(cx).value().trim().is_empty() && self.start.attach.is_empty();
        let medium = gpui::FontWeight(kit::W_MEDIUM);
        let semi = gpui::FontWeight(kit::W_STRONG);
        // Карточка на стекле: светлая кромка сверху и мягкая тень (inset 0 1px 0 --line, 0 1px 3px .05).
        let lift = |extra: Option<(f32, f32)>| {
            let sh = |inset: bool, color: gpui::Hsla, y: f32, blur: f32| gpui::BoxShadow {
                color,
                offset: gpui::point(px(0.), px(y)),
                blur_radius: px(blur),
                spread_radius: px(0.),
                inset,
            };
            let mut v = vec![sh(true, line, 1., 0.), sh(false, gpui::black().alpha(kit::SHADOW_SOFT), 1., 3.)];
            v.extend(extra.map(|(y, blur)| sh(false, gpui::black().alpha(0.04), y, blur)));
            v
        };

        // Что сейчас идёт: сколько работает и кто ждёт ответа; ждущие и работающие выше в «Недавних».
        let rank = |r: &crate::ui::chats::RecentCard| match r.status {
            Some(ChatStatus::Waiting) => 0,
            Some(ChatStatus::Busy | ChatStatus::Shell) => 1,
            _ => 2,
        };
        let working = all.iter().filter(|r| rank(r) == 1).count();
        let waiting = all.iter().filter(|r| rank(r) == 0).count();
        let first_wait = all.iter().find(|r| rank(r) == 0).map(|r| screen_of(r));
        let empty = all.is_empty();
        let mut recent = all;
        recent.sort_by_key(|r| rank(r)); // устойчивая: внутри ранга свежие выше, как пришли
        recent.truncate(3);

        let title = h_flex()
            .gap(px(9.))
            .text_size(px(kit::TEXT_DISPLAY))
            .line_height(px(kit::LH_DISPLAY))
            .font_weight(semi)
            .text_color(t1)
            .child(format!("{},", greeting(local_hour())))
            .child(div().text_color(if orch { orch_ink } else { base_ink }).child(NICK));

        let status = h_flex()
            .mt(px(6.))
            .h(px(kit::LH_BODY))
            .gap(px(kit::GAP))
            .text_size(px(kit::TEXT_BODY))
            .text_color(t2)
            .map(|s| match (empty, working) {
                (true, _) => s.child("Пока пусто: первая задача появится в списке слева"),
                (false, 0) => s.child("Сейчас ничего не запущено"),
                (false, n) => s
                    .child(div().size(px(6.)).rounded_full().bg(violet))
                    .child(format!("{n} в работе")),
            })
            .when_some(first_wait, |s, to| {
                s.child(div().text_color(t3).child("·")).child(
                    div()
                        .id("start-waiting")
                        .cursor_pointer()
                        .text_color(base_ink)
                        .hover(|d| d.underline())
                        .on_click(cx.listener(move |this, _, window, cx| this.go_screen(to.clone(), window, cx)))
                        .child(format!("{waiting} {} ответа", if waiting % 10 == 1 && waiting % 100 != 11 { "ждёт" } else { "ждут" })),
                )
            });

        let send = div()
            .id("start-send")
            .flex_none()
            .size(px(kit::BTN_H))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(accent)
            .when(blank, |d| d.opacity(0.55))
            .cursor_pointer()
            .on_click(cx.listener(|this, _, window, cx| this.submit_start(window, cx)))
            .child(Icon::new(IconName::ArrowUp).size(px(kit::ICON)).text_color(kit::on_fill(accent))); // 1215:grey

        // Поле карточкой, как .ask прототипа: текст сверху, под ним папка, Enter и отправка.
        let place = cwd.as_deref().map(|p| display_path(p, crate::ui::path_display::local_home().as_deref()));
        let ask = v_flex()
            .mt(px(26.))
            .w(px(640.))
            .max_w_full()
            .pt(px(14.))
            .pb(px(10.))
            .pl(px(18.))
            .pr(px(10.))
            .rounded(px(20.))
            .bg(card)
            .border_1()
            .border_color(if focused { accent.alpha(0.46) } else { gpui::transparent_black() })
            .shadow(lift(Some((8., 24.))))
            .capture_action(cx.listener(|this, _: &input::IndentInline, window, cx| {
                cx.stop_propagation();
                this.set_start_mode(this.start.mode.next(), window, cx);
            }))
            // Картинки, файлы и длинный текст поле само не берёт: они встают карточками над полем.
            .capture_action(cx.listener(|this, _: &input::Paste, _, cx| {
                let Some(item) = cx.read_from_clipboard() else { return };
                let mut got = Vec::new();
                for entry in item.entries() {
                    match entry {
                        gpui::ClipboardEntry::Image(img) => {
                            got.extend(crate::terminal::view::write_clipboard_image(img).map(Attach::of))
                        }
                        gpui::ClipboardEntry::ExternalPaths(p) => got.extend(p.paths().iter().cloned().map(Attach::of)),
                        _ => {}
                    }
                }
                if got.is_empty()
                    && let Some(text) = item.text().filter(|t| long_paste(t))
                {
                    got.extend(write_pasted_text(&text).map(|path| Attach { path, kind: AttachKind::Text(text.lines().count()) }));
                }
                if !got.is_empty() {
                    cx.stop_propagation();
                    this.start.attach.extend(got);
                    cx.notify();
                }
            }))
            .on_drop(cx.listener(|this, dropped: &gpui::ExternalPaths, _, cx| {
                this.start.attach.extend(dropped.paths().iter().cloned().map(Attach::of));
                cx.notify();
            }))
            .when(!self.start.attach.is_empty(), |d| d.child(self.start_attach(cx)))
            .child(
                div()
                    .pr(px(kit::GAP))
                    .child(Input::new(&input).appearance(false).with_size(Size::Size(px(kit::TEXT_LEAD / 0.875)))),
            )
            .child(
                h_flex()
                    .mt(px(10.))
                    .h(px(kit::BTN_H))
                    .gap(px(6.))
                    .children(place.map(|dir| self.start_folder(dir, cx)))
                    .child(self.start_model(cx)).child(self.start_effort(cx))
                    .child(div().flex_1())
                    .child(div().mr(px(4.)).child(crate::ui::dialog::keycap("⏎", cx)))
                    .child(send),
            );

        // Режимы одной сегментной плашкой (.seg): бегунок светлый, у оркестратора с фиолетовым налётом.
        let mut seg = h_flex()
            .mt(px(14.))
            .w(px(402.))
            .max_w_full()
            .p(px(3.))
            .rounded(px(12.))
            .bg(kit::on_glass(ink.alpha(0.055), cx));
        for m in StartMode::ALL {
            let on = m == mode;
            let icon = match m {
                StartMode::Free => Icon::empty().path("icons/rail-chats.svg"),
                StartMode::Orch => Icon::empty().path("icons/rail-spark.svg"),
            };
            seg = seg.child(
                h_flex()
                    .id(m.label())
                    .flex_1()
                    .h(px(30.))
                    .justify_center()
                    .gap(px(kit::GAP))
                    .rounded(px(9.))
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .text_size(px(13.))
                    .cursor_pointer()
                    .map(|b| match (on, m) {
                        (false, _) => b.text_color(t2).hover(move |b| b.text_color(t1)),
                        (true, StartMode::Orch) => b
                            .bg(solid.blend(violet.alpha(0.13)))
                            .border_color(violet.alpha(0.26))
                            .shadow(lift(None))
                            .font_weight(medium)
                            .text_color(orch_ink),
                        (true, StartMode::Free) => b.bg(solid).shadow(lift(None)).font_weight(medium).text_color(base_ink),
                    })
                    .on_click(cx.listener(move |this, _, window, cx| this.set_start_mode(m, window, cx)))
                    .child(icon.size(px(kit::ICON)))
                    .child(m.label()),
            );
        }

        let hint = h_flex()
            .mt(px(10.))
            .gap(px(kit::GAP))
            .text_size(px(kit::TEXT_SUB))
            .line_height(px(kit::LH_SUB))
            .text_color(t3)
            .child(mode.hint())
            .child(crate::ui::dialog::keycap("Tab", cx));

        // Недавние одним списком (.rec-l): ждущие ответа сверху, вторая строка говорит, что с чатом.
        let recents = (!recent.is_empty()).then(|| {
            let mut list = v_flex().p(px(4.)).rounded(px(14.)).bg(card).shadow(lift(None));
            for (i, r) in recent.into_iter().enumerate() {
                let to = screen_of(&r);
                let (sub, sub_color) = match rank(&r) {
                    0 => ("Ждёт вашего ответа".to_string(), if r.orch { orch_ink } else { base_ink }),
                    1 => ((if r.orch { "Работает" } else { "Отвечает" }).to_string(), t3),
                    _ => (r.said, t3),
                };
                let icon = match r.orch {
                    true => Icon::empty().path("icons/rail-spark.svg").text_color(orch_ink),
                    false => Icon::empty().path("icons/rail-chats.svg").text_color(t2),
                };
                if i > 0 {
                    list = list.child(div().mx(px(10.)).h(px(1.)).bg(hair));
                }
                list = list.child(
                    h_flex()
                        .id(gpui::SharedString::from(format!("start-recent-{}", r.id)))
                        .h(px(40.))
                        .pl(px(10.))
                        .pr(px(kit::GAP))
                        .gap(px(10.))
                        .rounded(px(kit::BTN_RADIUS))
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(move |this, _, window, cx| this.go_screen(to.clone(), window, cx)))
                        .child(h_flex().w(px(20.)).flex_none().justify_center().child(icon.size(px(kit::ICON))))
                        .child(div().max_w(px(300.)).min_w_0().truncate().font_weight(medium).text_color(t1).child(r.name))
                        .child(div().flex_1().min_w_0().truncate().text_size(px(kit::TEXT_SUB)).text_color(sub_color).child(sub))
                        .child(div().flex_none().text_size(px(kit::TEXT_SMALL)).text_color(t3).child(r.time)),
                );
            }
            v_flex()
                .mt(px(26.))
                .w(px(640.))
                .max_w_full()
                .child(div().pl(px(12.)).pb(px(6.)).text_size(px(kit::TEXT_SUB)).line_height(px(kit::LH_SUB)).text_color(t3).child("Недавние"))
                .child(list)
        });

        let failure = self.startup_error.clone().map(|text| {
            div()
                .mt(px(16.))
                .max_w(px(420.))
                .text_sm()
                .text_center()
                .text_color(cx.theme().danger)
                .child(text)
        });

        let (mood, dots): (Mood, &[Dot]) = match orch {
            true => (Mood::Orch, &[Dot::Wait; 4]), // как markState прототипа: четыре подчата ждут задачу
            false => (Mood::Idle, &[]),
        };
        v_flex()
            .id("start-page")
            .size_full()
            .items_center()
            .justify_center()
            .px(px(40.))
            .pt(px(20.))
            .pb(px(28.))
            .when_some(family, |d, f| d.font_family(f))
            // У кадров знака прозрачные поля: без отступа зазор до заголовка как в прототипе.
            .child(crate::ui::mark::mark("start-mark", px(150.), mood, dots, cx))
            .child(title)
            .child(status)
            .child(ask)
            .child(seg)
            .child(hint)
            .children(recents)
            .children(failure)
            .children(self.render_remote_status_strip(cx).map(|strip| v_flex().mt(px(16.)).w_full().items_center().child(strip))) // 1205d:app
            .into_any_element()
    }

    /// 1205d:app — поле дома, созданное при первом показе.
    fn start_input(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) -> Entity<InputState> {
        if let Some(input) = self.start.input.clone() {
            return input;
        }
        // 1205d:app — для снимков: NVKV_START_MODE=chat|orch|term задаёт режим при первом показе.
        self.start.mode = match std::env::var("NVKV_START_MODE").as_deref() {
            Ok("orch") => StartMode::Orch,
            Ok("free" | "chat") => StartMode::Free,
            _ => self.start.mode,
        };
        let mode = self.start.mode;
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(mode.placeholder()));
        self.start._sub = Some(cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { .. } = ev {
                this.submit_start(window, cx);
            }
        }));
        self.start.input = Some(input.clone());
        input
    }

    /// 1205d:app — фокус поля дома, если поле можно держать в фокусе (см. start_focus).
    /// Иначе фокус на самом доме: клавиши всё равно доходят до окна.
    pub(crate) fn focus_start(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        self.start_input(window, cx);
        match self.start_focus(window, cx) {
            Some(field) => window.focus(&field, cx),
            None => window.focus(&self.home_focus, cx),
        }
    }

    /// 1205d:app — ручка фокуса поля дома. Поле в фокусе пишет себя в gpui_component::Root
    /// при отрисовке и падает в окне, корень которого не Root (тестовые окна без него).
    pub(crate) fn start_focus(&self, window: &gpui::Window, cx: &App) -> Option<gpui::FocusHandle> {
        window.root::<gpui_component::Root>().flatten()?;
        Some(gpui::Focusable::focus_handle(self.start.input.as_ref()?.read(cx), cx))
    }

    /// Карточки вложений над полем: картинка превью, текст и файл подписью; крестик убирает.
    fn start_attach(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let ink = kit::ink(cx);
        let (t1, t3) = (ink.opacity(kit::INK_T1), ink.opacity(kit::INK_T3));
        let (edge, fill) = (kit::card_line(cx), ink.opacity(0.045));
        let cross = |i: usize, cx: &mut Context<Self>| {
            div()
                .id(("start-attach-x", i))
                .absolute()
                .top(px(4.))
                .right(px(4.))
                .size(px(18.))
                .rounded_full()
                .bg(gpui::black().opacity(0.55))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .child(Icon::new(IconName::Close).size(px(10.)).text_color(gpui::white()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if i < this.start.attach.len() {
                        this.start.attach.remove(i);
                    }
                    cx.notify();
                }))
        };
        let mut row = h_flex().flex_wrap().pr(px(kit::GAP)).pb(px(10.)).gap(px(8.));
        for (i, a) in self.start.attach.iter().enumerate() {
            let card = div().id(("start-attach", i)).relative().h(px(64.)).rounded(px(12.)).overflow_hidden().border_1().border_color(edge);
            row = row.child(match a.kind {
                AttachKind::Image => card
                    .w(px(64.))
                    .child(gpui::img(a.path.clone()).size_full().object_fit(gpui::ObjectFit::Cover))
                    .child(cross(i, cx)),
                kind => {
                    let (title, sub) = match kind {
                        AttachKind::Text(n) => ("Вставленный текст".to_string(), lines_word(n)),
                        _ => (
                            a.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
                            a.path.extension().map(|e| e.to_string_lossy().to_uppercase()).unwrap_or_else(|| "Файл".into()),
                        ),
                    };
                    card.w(px(176.))
                        .bg(fill)
                        .pl(px(12.))
                        .pr(px(28.))
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(Icon::new(IconName::File).size(px(18.)).text_color(t3))
                        .child(
                            v_flex()
                                .min_w_0()
                                .child(div().truncate().text_size(px(kit::TEXT_BODY)).text_color(t1).child(title))
                                .child(div().truncate().text_size(px(kit::TEXT_SUB)).text_color(t3).child(sub)),
                        )
                        .child(cross(i, cx))
                }
            });
        }
        row.into_any_element()
    }

    /// 1205d:app — смена режима: подсказка в поле и фокус обратно в поле.
    fn set_start_mode(&mut self, mode: StartMode, window: &mut gpui::Window, cx: &mut Context<Self>) {
        self.start.mode = mode;
        if let Some(input) = self.start.input.clone() {
            input.update(cx, |state, cx| {
                state.set_placeholder(mode.placeholder(), window, cx);
                state.focus(window, cx);
            });
        }
        cx.notify();
    }

    /// 1205d:app: папка под полем — меню: недавние папки чатов и «Другая папка…».
    fn start_folder(&self, dir: String, cx: &mut Context<Self>) -> gpui::AnyElement {
        let app = cx.entity().downgrade();
        let home = crate::ui::path_display::local_home();
        let dirs: Vec<std::path::PathBuf> = self.recent_dirs(8);
        gpui_component::button::Button::new("home-dir")
            .ghost()
            .small()
            .icon(IconName::Folder)
            .label(dir)
            .dropdown_menu(move |menu, _, _| {
                let mut menu = dirs.iter().fold(menu, |menu, d| {
                    let (app, d2) = (app.clone(), d.clone());
                    let label = display_path(d, home.as_deref());
                    menu.item(gpui_component::menu::PopupMenuItem::new(label).on_click(move |_, _, cx| {
                        let _ = app.update(cx, |t, cx| {
                            t.start.dir = Some(d2.clone());
                            cx.notify();
                        });
                    }))
                });
                let app = app.clone();
                menu = menu.separator().item(gpui_component::menu::PopupMenuItem::new("Другая папка…").on_click(move |_, _, cx| {
                    let _ = app.update(cx, |t, cx| t.pick_start_dir(cx));
                }));
                menu
            })
            .into_any_element()
    }

    fn pick_start_dir(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions { files: false, directories: true, multiple: false, prompt: None });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = this.update(cx, |t, cx| {
                    t.start.dir = Some(path);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// 1205d:app: модель нового чата (и главного чата оркестратора).
    fn start_model(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let app = cx.entity().downgrade();
        let model = start_model_key(self.start.model);
        let label = START_MODELS.iter().find(|m| m.0 == model).map_or(START_MODELS[0].1, |m| m.1);
        gpui_component::button::Button::new("home-model")
            .ghost()
            .small()
            .label(label)
            .dropdown_menu(move |menu, _, _| {
                START_MODELS.iter().fold(menu, |menu, &(key, name)| {
                    let app = app.clone();
                    menu.item(gpui_component::menu::PopupMenuItem::new(name).on_click(move |_, _, cx| {
                        let _ = app.update(cx, |t, cx| {
                            t.start.model = key;
                            cx.notify();
                        });
                    }))
                })
            })
            .into_any_element()
    }

    /// 1205d:app: усилие нового чата: claude --effort.
    fn start_effort(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let app = cx.entity().downgrade();
        let label = format!("Усилие: {}", start_effort_key(self.start.effort));
        gpui_component::button::Button::new("home-effort")
            .ghost()
            .small()
            .label(label)
            .dropdown_menu(move |menu, _, _| {
                crate::ui::orch_graph::EFFORTS.iter().filter(|e| !e.0.is_empty()).fold(menu, |menu, &(key, name)| {
                    let app = app.clone();
                    menu.item(gpui_component::menu::PopupMenuItem::new(name).on_click(move |_, _, cx| {
                        let _ = app.update(cx, |t, cx| {
                            t.start.effort = key;
                            cx.notify();
                        });
                    }))
                })
            })
            .into_any_element()
    }

    /// 1205d:app — каталог новой вкладки с дома: выбранный под полем, иначе активной вкладки, иначе домашний.
    fn start_cwd(&self, window: &mut gpui::Window, cx: &mut Context<Self>) -> Option<std::path::PathBuf> {
        if let Some(d) = self.start.dir.clone() {
            return Some(d);
        }
        self.tabs
            .get(self.active)
            .and_then(|t| {
                t.pane
                    .focused_or_first(window, cx)
                    .and_then(|leaf| leaf.read(cx).spawnable_cwd())
            })
            .or_else(crate::ui::path_display::local_home)
    }

    /// 1205d:app — Enter на доме: новая вкладка в каталоге активной (иначе домашнем)
    /// и в ней claude с задачей или команда; потом экран вкладок.
    fn submit_start(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        let Some(input) = self.start.input.clone() else {
            return;
        };
        let mode = self.start.mode;
        let text = input.read(cx).value().to_string();
        let text = match self.start.attach.is_empty() {
            true => text,
            false => {
                let words: Vec<String> = self.start.attach.iter().map(Attach::word).collect();
                format!("{} {}", text.trim(), words.join(" ")).trim().to_string()
            }
        };
        // 1205d:app: id сессии оркестратора задаём сами: по нему граф и экран оркестратора
        let sid = (mode == StartMode::Orch).then(|| uuid::Uuid::new_v4().to_string());
        let text = match &sid {
            Some(sid) if !text.trim().is_empty() => format!("{text} Граф: {}", crate::ui::orch_graph::path(sid).display()),
            _ => text,
        };
        let Some(mut line) = start_line(mode, &text, &cx.global::<Config>().agent_launch) else {
            return;
        };
        if let Some(sid) = &sid {
            line = line.replacen(" -- ", &format!(" --session-id {sid} -- "), 1);
        }
        line = with_flags(line, start_model_key(self.start.model), start_effort_key(self.start.effort));
        let cwd = self.start_cwd(window, cx);
        line = in_agent_profile(line, cwd.as_deref()); // 1212:agent
        // Вкладка не открылась: причина уже на экране, текст остаётся в поле.
        let Some(slot) = self.new_tab_slot(cwd, None, window, cx) else {
            return;
        };
        crate::ui::agent_launch::run_when_ready(&slot, line, cx);
        self.update_config(cx, |cfg| {
            cfg.agent_frecency
                .entry(CLIAgent::Claude.slug().to_string())
                .or_default()
                .last_used = unix_now();
        });
        input.update(cx, |state, cx| state.set_value("", window, cx));
        self.start.attach.clear();
        match sid {
            // 1205d:app: оркестратор сразу открывается своим экраном: граф слева, его чат справа
            Some(sid) => {
                if let crate::ui::pane::PaneSlot::Ready(view) = &slot {
                    self.orch_adopt_term(sid.clone(), view.clone());
                }
                self.open_screen(Screen::Orch(sid), cx);
            }
            None => self.open_screen(Screen::Tabs, cx),
        }
    }

    /// 1205d:app: чат открывается в своём терминале (вид чата убран), оркестратор — своим экраном.
    pub(crate) fn go_screen(&mut self, to: Screen, window: &mut gpui::Window, cx: &mut Context<Self>) {
        // 1205d:app: терминала у чата нет — открываем его (вкладкой за экраном) и остаёмся в своём разделе
        if let Screen::Chat(id) | Screen::Orch(id) = &to
            && crate::ui::chats::proto(cx)
            && self.chat_term(id, cx).is_none()
            && !self.orch_has_term(id)
        {
            self.open_chat(id, window, cx);
        }
        self.open_screen(to, cx);
    }

    #[allow(dead_code)] // 1205d:app — запасной старый дом, render_start его сменил
    pub(crate) fn render_home(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (muted, foreground) = (cx.theme().muted_foreground, cx.theme().foreground);
        let title = div()
            .text_size(px(26.))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(foreground)
            .child("nvkv");

        // In the order ⌘⇧T takes them: the machine's list first, where it
        // keeps one, then whatever this window kept itself.
        let next_closed = crate::ui::tree_sync::newest_remembered_close(cx, self.workspace)
            .or_else(|| self.closed.last().cloned());
        let closed_hint = next_closed.as_ref().and_then(closed_tab_label);
        let nothing_to_reopen = next_closed.is_none();
        // Rows on the sidebar's shape: no fill at rest, the window's hover
        // rung under the pointer, the chord in a faint cap at the far end.
        let hover = crate::ui::chats::ink_on_glass(0.06, cx);
        let mut list = v_flex()
            .gap(px(2.))
            .w(px(HOME_LIST_W))
            .text_size(gpui::rems(crate::ui::right_panel::TEXT))
            .text_color(foreground);
        for action in HOME_SHORTCUTS {
            if action == "ReopenClosedTab" && nothing_to_reopen {
                continue;
            }
            let label = home_shortcut_label(action, closed_hint.as_deref());
            list = list.child(
                h_flex()
                    .id(action)
                    .w_full()
                    .h(px(HOME_ROW_H))
                    .px(px(HOME_ROW_PAD))
                    .gap(px(12.))
                    .items_center()
                    .justify_between()
                    .rounded(crate::ui::rounding::ROW_RADIUS)
                    .cursor_pointer()
                    .hover(move |row| row.bg(hover))
                    .child(div().min_w_0().truncate().child(label))
                    .children(key_tokens(action, cx).map(|keys| crate::ui::dialog::chord(keys, cx)))
                    .on_click(move |_, window, cx| {
                        let command: Box<dyn gpui::Action> = match action {
                            "NewAgentTab" => Box::new(NewAgentTab),
                            "NewTab" => Box::new(NewTab),
                            "ReopenClosedTab" => Box::new(ReopenClosedTab),
                            _ => return,
                        };
                        window.dispatch_action(command, cx);
                    }),
            );
        }

        let row = |id: gpui::SharedString, label: gpui::SharedString| {
            h_flex()
                .id(id)
                .w_full()
                .h(px(HOME_ROW_H))
                .px(px(HOME_ROW_PAD))
                .items_center()
                .rounded(crate::ui::rounding::ROW_RADIUS)
                .cursor_pointer()
                .hover(move |row| row.bg(hover))
                .child(div().min_w_0().truncate().child(label))
        };
        list = list.child(
            row("home-folder".into(), "Открыть папку".into())
                .on_click(cx.listener(|this, _, _, cx| this.open_folder_as_group(cx))),
        );
        let recent = self.recent_chats(3);
        if !recent.is_empty() {
            list = list.child(
                div()
                    .px(px(HOME_ROW_PAD))
                    .pt(px(20.))
                    .pb(px(4.))
                    .text_xs()
                    .text_color(muted)
                    .child("Последние чаты"),
            );
        }
        for (id, name) in recent {
            list =
                list.child(row(format!("home-chat-{id}").into(), name).on_click(
                    cx.listener(move |this, _, window, cx| this.open_chat(&id, window, cx)),
                ));
        }
        let hint = key_hint("SelectWorkspace1", cx).map(|key| {
            div()
                .text_xs()
                .text_color(muted)
                .child(format!("{key}–9: рабочие области"))
        });
        let status = self.render_remote_status_strip(cx);
        let failure = self.startup_error.clone().map(|text| {
            div()
                .max_w(px(420.))
                .text_sm()
                .text_center()
                .text_color(cx.theme().danger)
                .child(text)
        });

        v_flex()
            .id("home-page")
            .track_focus(&self.home_focus)
            .size_full()
            .items_center()
            .justify_center()
            .gap(px(28.))
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if this.home_focus.is_focused(window)
                    && ev.keystroke.key == "enter"
                    && !ev.keystroke.modifiers.modified()
                {
                    this.new_tab(window, cx);
                }
            }))
            .child(title)
            .children(failure)
            .children(status)
            .child(list)
            .children(hint)
            .with_animation(
                "home-fade-in",
                Animation::new(Duration::from_millis(crate::ui::tab_strip::TRANSITION_MS))
                    .with_easing(gpui::ease_out_quint()),
                |page, delta| page.opacity(delta),
            )
    }

    fn render_remote_status_strip(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let machine = self.remote_machine_label(cx);
        let status = self.remote_status(cx)?;
        let message = status.strip_message(&machine)?;
        // An install in flight replaces both halves of the strip: its own line
        // instead of the complaint that is being answered, and no button, since
        // pressing Update Server again would start a second one on top of it.
        let installing = self.remote_strip_progress(cx);
        let action = installing
            .is_none()
            .then(|| self.remote_strip_action(&status, cx))
            .flatten();
        let message = match installing {
            Some(phase) => format!(
                "{machine} — {}",
                crate::ui::remote_workspace::install_phase_caption(phase)
            ),
            None => message,
        };
        Some(
            crate::ui::remote_workspace::status_card(cx)
                .child(
                    crate::ui::remote_workspace::status_row()
                        .child(gpui_component::Icon::new(IconName::Globe))
                        .child(crate::ui::remote_workspace::status_message(message))
                        .when_some(action, |this, (label, action)| {
                            this.child(
                                crate::ui::dialog::button(
                                    "home-remote-status-action",
                                    label,
                                    crate::ui::dialog::Tone::Secondary,
                                    true,
                                    crate::ui::dialog::popover_rungs(cx),
                                    cx,
                                    cx.listener(move |this, _, window, cx| {
                                        this.run_strip_action(action.clone(), window, cx);
                                    }),
                                )
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()),
                            )
                        }),
                )
                .when_some(installing, |this, phase| {
                    this.child(crate::ui::remote_workspace::install_progress_bar(phase, cx))
                }),
        )
    }
}

#[cfg(test)]
mod strip_layout_tests {
    use crate::core::session::{RemoteRef, RemoteTarget, WindowView, WindowViews, WorkspaceStore};
    use crate::daemon::install::{InstallPhase, InstallProgress as _};
    use crate::ui::remote_connect::HostChoice;
    use crate::ui::remote_workspace::ConnectFlow;
    use gpui::{TestAppContext, VisualTestContext, px, size};

    fn box_at(port: u16) -> RemoteTarget {
        RemoteTarget::Direct {
            user: "hw".into(),
            host: "build-box".into(),
            port,
        }
    }

    /// The home page on a remote workspace, sized to order, with the strip
    /// showing either an install in flight or a failure to explain.
    fn home_strip(
        cx: &mut TestAppContext,
        width: f32,
        installing: Option<InstallPhase>,
        failure: Option<&str>,
    ) -> VisualTestContext {
        let (app, mut vcx) = crate::ui::app::test_window::harness(cx);
        let workspace = app.read_with(&vcx, |app, _| app.workspace);
        // A port per case: the install progress table is a process-wide static
        // keyed by machine, and these tests share a process.
        let target = box_at(if installing.is_some() { 22 } else { 2222 });
        vcx.update(|_, cx| {
            WorkspaceStore::install_for_test(
                cx,
                WindowViews {
                    views: vec![WindowView {
                        id: workspace,
                        host: Some(RemoteRef::new(target.clone(), workspace)),
                        open: true,
                        ..Default::default()
                    }],
                    active: Some(workspace),
                },
            );
        });
        if let Some(phase) = installing {
            crate::ui::remote_connect::GuiInstallProgress.report(&target.connection_key(), phase);
        }
        if let Some(error) = failure {
            app.update_in(&mut vcx, |app, _, _| {
                app.connect = Some(ConnectFlow::Failed {
                    choice: HostChoice {
                        target: target.clone(),
                        label: "build-box".into(),
                        detail: String::new(),
                    },
                    error: error.to_string(),
                });
            });
        }
        vcx.simulate_resize(size(px(width), px(900.)));
        app.update_in(&mut vcx, |_, _, cx| cx.notify());
        vcx.run_until_parked();
        vcx
    }

    /// #774's first screenshot shows a copy bar running from inside a
    /// quarter-width card to the window's right edge. That escape does not
    /// reproduce here — `w_full` resolved against the card in every window
    /// width tried, before the fix as well as after — so this is a guard on the
    /// property, not the reproduction of a failure. It holds by construction
    /// now that the card has a width of its own; it did not before.
    #[gpui::test]
    fn the_copy_bar_stays_inside_the_home_strip(cx: &mut TestAppContext) {
        let full = InstallPhase::Uploading {
            done: 9_227_468,
            total: 9_227_468,
        };
        for width in [1440.0, 900.0, 480.0] {
            let mut vcx = home_strip(cx, width, Some(full), None);
            let card = vcx
                .debug_bounds("remote-status-card")
                .expect("an install in flight draws the strip");
            let bar = vcx.debug_bounds("remote-install-bar").expect("and its bar");
            assert!(
                bar.left() >= card.left() && bar.right() <= card.right(),
                "at {width}px the bar {bar:?} left its card {card:?}"
            );
            assert!(
                card.left() >= px(0.) && card.right() <= px(width),
                "and the card stays in the window: {card:?}"
            );
        }
    }

    /// A startup failure now carries the far end's own words, so the strip's
    /// message is a paragraph rather than a phrase. Laid out in one row it
    /// stretched the card until both ran off the right of the window, taking
    /// the retry button with them — #774's second and third screenshots.
    #[gpui::test]
    fn a_long_failure_wraps_instead_of_stretching_the_card(cx: &mut TestAppContext) {
        let long = "the remote tty7-server did not start: \
                    /home/hw/.local/share/tty7/bin/tty7-server-c8p6 exited with status 1 before \
                    it answered on the control socket; last probe said: no control server at \
                    /home/hw/.config/tty7/control.sock";

        let mut short = home_strip(cx, 1440.0, None, Some("connection refused"));
        let short_card = short
            .debug_bounds("remote-status-card")
            .expect("strip drawn");
        let short_message = short
            .debug_bounds("remote-status-message")
            .expect("message drawn");

        let mut wide = home_strip(cx, 1440.0, None, Some(long));
        let long_card = wide
            .debug_bounds("remote-status-card")
            .expect("strip drawn");
        let long_message = wide
            .debug_bounds("remote-status-message")
            .expect("message drawn");

        assert_eq!(
            short_card.size.width, long_card.size.width,
            "the card's width is the card's, not the message's"
        );
        assert!(
            long_card.right() <= px(1440.),
            "and it stays in the window: {long_card:?}"
        );
        assert!(
            long_message.size.height > short_message.size.height,
            "a message that does not fit gets taller, not wider: \
             {long_message:?} against {short_message:?}"
        );
        assert!(
            long_message.right() <= long_card.right(),
            "and never reaches past the card: {long_message:?} in {long_card:?}"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 1205d:app
    #[cfg(unix)]
    #[test]
    fn the_start_line_quotes_the_task_and_prefixes_the_orchestrator() {
        let none = HashMap::new();
        // 1205d:app: управляющие символы — пробелы, задача после «--» и целиком в кавычках
        assert_eq!(
            start_line(StartMode::Free, " it's\nok\t\u{3} ", &none).as_deref(),
            Some("claude-free -- 'it'\\''s ok'")
        );
        assert_eq!(
            start_line(StartMode::Orch, "go", &none).as_deref(),
            Some(format!("claude-free -- '{ORCH_PREFIX} go'").as_str())
        );
        assert_eq!(with_flags("claude -- 'a -- b'".into(), "opus", "high"), "claude --model opus --effort high -- 'a -- b'");
        assert_eq!(with_flags("claude -- 'x'".into(), "", ""), "claude -- 'x'");
        assert_eq!(
            with_flags("claude -- 'x'".into(), "", "low"),
            "claude --effort low -- 'x'"
        );
        assert_eq!(start_line(StartMode::Free, "-p x", &none).as_deref(), Some("claude-free -- '-p x'"));
        assert_eq!(
            with_flags(start_line(StartMode::Free, "x", &none).unwrap(), "opus", "medium"),
            "claude-free --model opus --effort medium -- 'x'"
        );
        assert_eq!(start_line(StartMode::Free, "~/proj", &none).as_deref(), Some("claude-free -- '~/proj'"));
        assert_eq!(start_line(StartMode::Free, "  ", &none), None);
        assert_eq!(start_line(StartMode::Orch, "", &none), None);
    }

    #[test]
    fn attachments_go_as_paths_and_long_text_as_a_card() {
        use super::{Attach, AttachKind, lines_word, long_paste};
        assert_eq!(Attach::of("/t/a.PNG".into()).kind, AttachKind::Image);
        assert_eq!(Attach::of("/t/a.pdf".into()).kind, AttachKind::File);
        assert_eq!(Attach::of("/t/my shot.png".into()).word(), "\"/t/my shot.png\"");
        let text = Attach { path: "/t/x.txt".into(), kind: AttachKind::Text(9) };
        assert_eq!(text.word(), "(вставленный текст, прочти файл /t/x.txt)");
        assert!(long_paste("1\n2\n3\n4\n5\n6") && long_paste(&"a".repeat(601)) && !long_paste("short"));
        assert_eq!([lines_word(1), lines_word(3), lines_word(11), lines_word(25)], ["1 строка", "3 строки", "11 строк", "25 строк"]);
    }

    #[test]
    fn tab_walks_the_modes_round_and_the_greeting_follows_the_clock() {
        let mut mode = StartMode::Free;
        assert_eq!(mode.next(), StartMode::Orch);
        for _ in 0..2 {
            mode = mode.next();
        }
        assert_eq!(mode, StartMode::Free);
        assert_eq!(
            [0, 4, 5, 11, 12, 17, 18, 23].map(greeting),
            ["Доброй ночи", "Доброй ночи", "Доброе утро", "Доброе утро", "Добрый день", "Добрый день", "Добрый вечер", "Добрый вечер"]
        );
    }
    use crate::ui::i18n::set_locale;
    use std::path::PathBuf;

    fn leaf(cwd: Option<&str>) -> SessionPane {
        SessionPane::Leaf {
            shell: None,
            cwd: cwd.map(PathBuf::from),
            pane_id: None,
            ssh_spec: None,
            agent: None,
            agent_session_id: None,
            agent_launch_argv: None,
        }
    }

    #[test]
    fn closed_tab_label_prefers_the_user_set_name() {
        let tab = SessionTab {
            name: Some("build".into()),
            tree_id: None,
            group: None,
            last_auto: None,
            hibernated: false,
            asleep_view: None,
            pane: leaf(Some("/work/getty")),
        };
        assert_eq!(closed_tab_label(&tab).as_deref(), Some("build"));
    }

    #[test]
    fn closed_tab_label_falls_back_to_the_first_leaf_cwd_dir_name() {
        let tab = SessionTab {
            name: None,
            tree_id: None,
            group: None,
            last_auto: None,
            hibernated: false,
            asleep_view: None,
            pane: leaf(Some("/work/getty")),
        };
        assert_eq!(closed_tab_label(&tab).as_deref(), Some("getty"));

        let tab = SessionTab {
            name: Some("   ".into()),
            tree_id: None,
            group: None,
            last_auto: None,
            hibernated: false,
            asleep_view: None,
            pane: leaf(Some("/work/getty")),
        };
        assert_eq!(closed_tab_label(&tab).as_deref(), Some("getty"));
    }

    #[test]
    fn closed_tab_label_searches_splits_for_the_first_cwd() {
        let tab = SessionTab {
            name: None,
            tree_id: None,
            group: None,
            last_auto: None,
            hibernated: false,
            asleep_view: None,
            pane: SessionPane::Split {
                axis: crate::core::session::SessionAxis::Horizontal,
                ratio: 0.5,
                a: Box::new(leaf(None)),
                b: Box::new(leaf(Some("/tmp/demo"))),
            },
        };
        assert_eq!(closed_tab_label(&tab).as_deref(), Some("demo"));
    }

    #[test]
    fn closed_tab_label_is_none_when_nothing_is_known() {
        let unnamed = SessionTab {
            name: None,
            tree_id: None,
            group: None,
            last_auto: None,
            hibernated: false,
            asleep_view: None,
            pane: leaf(None),
        };
        assert_eq!(closed_tab_label(&unnamed), None);
        let root = SessionTab {
            name: None,
            tree_id: None,
            group: None,
            last_auto: None,
            hibernated: false,
            asleep_view: None,
            pane: leaf(Some("/")),
        };
        assert_eq!(closed_tab_label(&root), None);
    }

    #[test]
    fn closed_tab_label_clamps_runaway_names() {
        let tab = SessionTab {
            name: Some("a".repeat(40)),
            tree_id: None,
            group: None,
            last_auto: None,
            hibernated: false,
            asleep_view: None,
            pane: leaf(None),
        };
        let label = closed_tab_label(&tab).unwrap();
        assert_eq!(label.chars().count(), CLOSED_LABEL_MAX + 1);
        assert!(label.ends_with('…'));
    }

    #[test]
    fn relative_time_reads_coarsely_across_the_ranges() {
        set_locale("en");
        let now = 10_000_000u64;
        assert_eq!(relative_time(now, now), "just now");
        assert_eq!(relative_time(now, now - 30), "just now");
        assert_eq!(relative_time(now, now - 120), "2 min ago");
        assert_eq!(relative_time(now, now - 3600), "1 hour ago");
        assert_eq!(relative_time(now, now - 4 * 3600), "4 hours ago");
        assert_eq!(relative_time(now, now - 90_000), "yesterday");
        assert_eq!(relative_time(now, now - 3 * 86_400), "3 days ago");
        assert_eq!(relative_time(now, now - 10 * 86_400), "1 week ago");
        assert_eq!(relative_time(now, now - 31 * 86_400), "1 month ago");

        set_locale("zh-CN");
        assert_eq!(relative_time(now, now - 30), "刚刚");
        assert_eq!(relative_time(now, now - 120), "2 分钟前");
        assert_eq!(relative_time(now, now - 3600), "1 小时前");
        assert_eq!(relative_time(now, now - 90_000), "昨天");
    }

    /// Every step of the ladder has to hand off to the next one without
    /// leaving a gap that rounds down to zero — "0 months ago" is the kind of
    /// label a coarser boundary produces and nobody notices until it ships.
    #[test]
    fn relative_time_never_counts_down_to_zero_between_ranges() {
        set_locale("en");
        // Far enough from the epoch that subtracting years stays positive.
        let now = 400_000_000u64;
        for days in 7..=400u64 {
            let label = relative_time(now, now - days * 86_400);
            assert!(
                !label.starts_with('0'),
                "{days} days ago rendered as {label:?}"
            );
        }
        // The handoffs themselves, spelled out.
        assert_eq!(relative_time(now, now - 6 * 86_400), "6 days ago");
        assert_eq!(relative_time(now, now - 7 * 86_400), "1 week ago");
        // Weeks run to a twelfth of a year, so day 30 is still four weeks.
        assert_eq!(relative_time(now, now - 30 * 86_400), "4 weeks ago");
        assert_eq!(relative_time(now, now - 31 * 86_400), "1 month ago");
        assert_eq!(relative_time(now, now - 364 * 86_400), "11 months ago");
        assert_eq!(relative_time(now, now - 365 * 86_400), "over a year ago");
        assert_eq!(relative_time(now, now - 3_000 * 86_400), "over a year ago");
    }

    #[test]
    fn waiting_age_reads_in_whole_units() {
        set_locale("en");
        assert_eq!(waiting_for(0), "waiting <1m");
        assert_eq!(waiting_for(59), "waiting <1m");
        assert_eq!(waiting_for(60), "waiting 1m");
        assert_eq!(waiting_for(3 * 60 + 59), "waiting 3m");
        assert_eq!(waiting_for(3_600), "waiting 1h");
        assert_eq!(waiting_for(26 * 3_600), "waiting 1d");

        set_locale("zh-CN");
        assert_eq!(waiting_for(180), "已等待 3 分钟");
    }

    #[test]
    fn relative_time_never_renders_a_negative_age() {
        set_locale("en");
        let now = 1_000_000u64;
        assert_eq!(relative_time(now, 0), "just now");
        assert_eq!(relative_time(now, now + 5_000), "just now");
    }

    #[test]
    fn display_path_collapses_home_and_elides_from_the_front() {
        // The home is handed in rather than set in the environment: the row
        // being drawn may belong to a workspace on another machine, so the
        // caller names the home and nothing here reads `$HOME` (#580).
        let home = Some(std::path::Path::new("/Users/tester"));
        let shown = |p: &str| display_path(std::path::Path::new(p), home);

        assert_eq!(shown("/Users/tester/repo/tty7"), "~/repo/tty7");
        assert_eq!(shown("/opt/work"), "/opt/work");

        let long = shown("/Users/tester/very/deeply/nested/projects/area/thing");
        assert!(long.starts_with('…'), "{long} should be front-elided");
        assert!(long.ends_with("thing"), "{long} must keep the tail");
        // Snapping to a separator can only shorten what the char budget kept.
        assert!(long.chars().count() <= PICKER_PATH_MAX + 1);

        // A cut that lands mid-name drops the fragment rather than passing it
        // off as a directory.
        let midname = shown("/Users/tester/verylongish/deeply/nested/projects/area/thing");
        assert_eq!(midname, "…/deeply/nested/projects/area/thing");
    }

    /// A workspace on another machine is elided the same way, but only its
    /// own host's home may put a `~` on it (#580).
    #[test]
    fn display_path_does_not_measure_another_machine_by_this_one() {
        let remote = std::path::Path::new("/home/deploy/app");
        assert_eq!(
            display_path(remote, Some(std::path::Path::new("/home/deploy"))),
            "~/app"
        );
        assert_eq!(
            display_path(remote, Some(std::path::Path::new("/Users/tester"))),
            "/home/deploy/app"
        );
        // No link to that host yet, so nothing here knows what `~` is there.
        assert_eq!(display_path(remote, None), "/home/deploy/app");
    }

    /// The fragment only goes when the rest of the path can stand without it.
    #[test]
    fn a_path_that_is_one_huge_name_keeps_what_it_can() {
        // Nothing to snap to.
        assert_eq!(snap_to_separator("abcdefghij"), "abcdefghij");
        // The fragment is the longer half, so dropping it would leave almost
        // nothing — better a partial name than "…/ui".
        assert_eq!(
            snap_to_separator("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/ui"),
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/ui"
        );
        // Already on a boundary: nothing is dropped.
        assert_eq!(snap_to_separator("/src/ui/i18n"), "/src/ui/i18n");
    }

    #[test]
    fn every_home_shortcut_ships_with_a_chord_to_show() {
        let defaults = crate::ui::keymap::default_bindings();
        for action in HOME_SHORTCUTS {
            let key = defaults
                .iter()
                .find(|(a, _)| *a == action)
                .unwrap_or_else(|| panic!("{action} is not a bindable action"))
                .1;
            assert!(
                !key.is_empty(),
                "{action} has no default chord, so its home row would read as a bare label"
            );
        }
    }

    #[test]
    fn the_home_list_leaves_out_what_an_empty_window_cannot_do() {
        for action in ["SplitRight", "SplitDown", "CloseActiveTab", "RenameTab"] {
            assert!(
                !HOME_SHORTCUTS.contains(&action),
                "{action} needs a pane, and the home page is what a window shows without one"
            );
        }
    }
}

#[cfg(test)]
mod start_defaults_tests {
    use super::*;

    #[test]
    fn home_has_no_auto_and_has_fable() {
        assert!(START_MODELS.iter().all(|m| !m.0.is_empty() && !m.1.contains("авто")));
        assert!(START_MODELS.iter().any(|m| m.0 == "fable"));
        assert_eq!(start_model_key(""), "opus");
        assert_eq!(start_effort_key(""), "high");
        assert_eq!(start_effort_key("max"), "max");
    }
}

#[cfg(test)]
mod agent_line_tests {
    use super::agent_line;

    #[test]
    fn line_runs_in_agent_shell_with_quotes_kept() {
        let line = r#"claude-free --model opus -- 'it'\''s a "test"'"#;
        let l = agent_line("/Users/me/bin/nvkv-agent", line, std::path::Path::new("/Users/me/my dir"));
        assert!(l.starts_with("'/Users/me/bin/nvkv-agent' tty --cwd '/Users/me/my dir' -- /bin/zsh -lc "));
        // zsh разбирает обёрнутую строку обратно в исходную
        let out = std::process::Command::new("/bin/zsh")
            .args(["-fc", &format!("print -r -- {}", &l[l.find(" -lc ").unwrap() + 5..])])
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim_end(), line);
    }
}
