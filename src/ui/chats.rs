//! Claude chats in the sidebar.
//!
//! The sidebar answers two questions with two lists: which conversations there
//! are (here, open or not, filed in folders) and which plain terminals are
//! open (the tab list below). A tab moves between the two by itself: it is a
//! chat's for as long as a Claude runs in one of its panes.
//!
//! shortcut: the words here are Russian only; move them into i18n before this
//! ships to anyone else.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    Animation, AnimationExt as _, AnyElement, App, AppContext as _, Bounds, Context, Entity,
    EntityId, FontWeight, Hsla, MouseButton, Pixels, Point, Render, SharedString, Subscription, Task,
    WeakEntity, Window, div, ease_in_out, ease_out_quint, prelude::*, px,
};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::menu::{DropdownMenu as _, ContextMenuExt as _, PopupMenu, PopupMenuItem};
use gpui_component::tooltip::Tooltip;
use gpui_component::{
    ActiveTheme as _, Icon, IconName, Sizable as _, WindowExt as _, h_flex, v_flex,
};

use crate::core::agent_history::{Chat, PastSession, claude_chats, search_claude_chats, search_pi_chats};
use crate::core::chats::{
    Arrangement, Card, ChatStatus, Filed, Limit, LiveChat, Progress, SubChat, Usage, closed_chats,
    filed_chats, filed_live, live_chats, local_time, nest_folded, run_progress, sub_chats,
    under_counts,
};
use crate::core::cli_agent::{CLIAgent, launch_program};
use crate::core::config::{Config, config_path};
use crate::core::machine::TabId;
use crate::core::session::WorkspaceId;
use crate::terminal::view::TerminalView;
use crate::ui::agent_launch::run_when_ready;
use crate::ui::app::Tty7App;
use crate::ui::pane::Dir;
use crate::ui::pane_drag::{self, DropZone};
use crate::ui::chats_overseer::{self, Overseer};
use crate::ui::kit;
use crate::ui::screen::Screen; // 1205d:app
use std::sync::{LazyLock, Mutex};
// 1205c:side: the row's corner and height come from the one design code.
const ROW_RADIUS: Pixels = px(kit::ROW_RADIUS);
use crate::ui::theme::motion;
use crate::ui::search::{CommandKind, Item, SearchView};

const ROW: f32 = kit::ROW_H;
const HEADER: f32 = 28.;
/// Row metadata and section heads: small and quiet.
const SMALL: f32 = 11.;
const FOLDER_GAP: f32 = 2.;
const FOLD_MS: u64 = 340;
const POLL: Duration = Duration::from_secs(1);
/// How long a chat must be idle before it is closed to free its memory.
const REST: Duration = Duration::from_secs(60 * 60);
/// Chats listed per folder before the rest wait behind search.
const PER_FOLDER: usize = 12;

/// A chat being dragged.
#[derive(Clone)]
pub(crate) struct DragChat {
    id: String,
    held: Held,
}

/// A folder being dragged.
#[derive(Clone)]
pub(crate) struct DragFolder {
    name: String,
    held: Held,
}

/// A row in the air: the row itself, under the pointer where it was taken.
#[derive(Clone)]
struct Held {
    title: SharedString,
    folder: bool,
    width: f32,
    indent: f32,
}

impl Render for Held {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .w(px(self.width))
            .h(px(if self.folder { HEADER } else { ROW }))
            .pl(px(self.indent))
            .pr_2()
            .gap_1p5()
            .items_center()
            .rounded(ROW_RADIUS)
            .bg(cx.theme().popover.opacity(0.92))
            .shadow_lg()
            .text_sm()
            .text_color(cx.theme().foreground)
            .when(self.folder, |s| {
                s.child(
                    Icon::new(IconName::ChevronRight)
                        .size(px(12.))
                        .flex_shrink_0(),
                )
            })
            .when(!self.folder, |s| {
                s.child(div().flex_shrink_0().size(px(7.)))
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(self.title.clone()),
            )
    }
}

/// Where the rows of the last frame lay, for what is held over them.
#[derive(Default)]
struct Laid {
    /// The top of the folders, and each folder's box.
    top: f32,
    boxes: HashMap<String, Bounds<Pixels>>,
    /// The list's corner, and each chat's row: where the selection glides.
    origin: Point<Pixels>,
    rows: HashMap<String, Bounds<Pixels>>,
}

/// The folder in the air: the order letting go would keep, and where each of
/// the others was last drawn, so one that has to move over can slide.
#[derive(Default)]
struct Lift {
    order: Option<Vec<String>>,
    /// Its place among the others.
    at: Option<usize>,
    starts: HashMap<String, f32>,
    slides: HashMap<String, (f32, u64)>,
}

enum Renamed {
    Chat(String),
    Folder(String),
}

struct Rename {
    what: Renamed,
    input: Entity<InputState>,
    _subs: Vec<Subscription>,
}

struct Snapshot {
    chats: Option<Vec<Chat>>,
    live: HashMap<String, LiveChat>,
    subs: HashMap<String, Vec<SubChat>>,
    filed: HashMap<String, Filed>,
    /// How far each task graph has come, by run name.
    progress: HashMap<String, Progress>,
    closed: Option<HashSet<String>>,
    usage: Usage,
    overseer: Option<Overseer>, // 1205c:side
    /// 1205d:app: the last thing Claude said in each chat on top, read with a scan.
    said: Option<HashMap<String, String>>,
}

const RING_MS: u64 = 420;
/// How often a working chat's mark is redrawn while it breathes.
const BREATH_TICK: Duration = Duration::from_millis(83);
/// The same, in a window that is not in front: it is seen at the edge of the eye, and
/// every frame costs the window server too. Motion is for the front window elsewhere as well.
const BREATH_TICK_BACK: Duration = Duration::from_millis(200);

/// How often a spinner is redrawn: 30 a second turns smoothly, where a plain repeating
/// animation redraws the window at the screen's rate (60 to 120 a second).
const SPIN_TICK: Duration = Duration::from_millis(33);
/// A mark or spinner counts as on screen if it was built this recently: longer than the
/// slowest tick, or one late timer would end the motion for good.
const AMBIENT_SEEN: Duration = Duration::from_millis(600);
/// How often to look whether a mark came on screen while a chat is working.
const AMBIENT_WATCH: Duration = Duration::from_millis(250);
/// The look-out with nothing working: a spinner that appears turns within half a second.
const AMBIENT_IDLE: Duration = Duration::from_millis(500);

/// When a working chat's breathing mark was last built.
pub(crate) static BREATH_SEEN: crate::ui::power::Seen = crate::ui::power::Seen::new();
/// When a tab's blinking "working" dot (tab strip, switcher) was last built.
pub(crate) static DOT_SEEN: crate::ui::power::Seen = crate::ui::power::Seen::new();
/// When a spinner (a working node, a connecting pane) was last built.
pub(crate) static SPIN_SEEN: crate::ui::power::Seen = crate::ui::power::Seen::new();

/// What the clock of ambient motion does next: whether to redraw the window now, and
/// how long to sleep. Only a mark or spinner that was on screen on the last frames
/// asks for a redraw: with the sidebar shut or the chat out of the list nothing breathes.
fn ambient_step(animate: bool, active: bool, busy: bool, breath: bool, spin: bool) -> (bool, Duration) {
    match (animate, spin, breath, busy) {
        (false, ..) => (false, Duration::from_secs(1)),
        (_, true, ..) => (true, if active { SPIN_TICK } else { BREATH_TICK }),
        (_, _, true, _) => (true, if active { BREATH_TICK } else { BREATH_TICK_BACK }),
        (_, _, _, true) => (false, AMBIENT_WATCH),
        _ => (false, AMBIENT_IDLE),
    }
}

/// Where a working chat's breath is now, 0.25 to 1: one clock for every mark.
fn breath_now() -> f32 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    let cycle = crate::ui::kit::BREATH.as_secs_f32();
    let t = START.get_or_init(Instant::now).elapsed().as_secs_f32() % cycle / cycle;
    0.25 + 0.75 * ease_in_out(1. - (2. * t - 1.).abs())
}

/// Opacity of a waiting dot over one breath: 0.55 up to 1 and back, eased.
fn breath(t: f32) -> f32 {
    0.55 + 0.45 * ease_in_out(1. - (2. * t - 1.).abs())
}

#[cfg(test)]
mod look_tests {
    use super::*;

    #[test]
    fn read_when_shown_in_active_window() {
        use ChatStatus::*;
        let late = Duration::from_secs(2);
        // on screen, window active: read at once at turn end, or after a second
        assert!(is_read(Some(Idle), true, Duration::MAX));
        assert!(is_read(Some(Idle), true, late));
        assert!(!is_read(Some(Idle), true, Duration::from_millis(300)));
        // on screen but window inactive, or not on screen: stays unread
        assert!(!is_read(Some(Idle), false, late));
        // waiting on an answer: never read this way
        assert!(!is_read(Some(Waiting), true, late));
        assert!(!is_read(Some(Waiting), true, Duration::MAX));
    }

    // 1205b:fix
    #[test]
    fn a_covered_terminal_is_not_shown() {
        assert!(!covers(false, false, false, false));
        assert!(covers(true, false, false, false), "editor or diff over it");
        assert!(!covers(true, true, false, false), "docked beside it");
        assert!(covers(false, false, true, false) && covers(false, true, false, true));
        // Not shown: its clock never runs, so nothing reads it.
        assert!(!is_read(Some(ChatStatus::Idle), false, Duration::MAX));
    }

    #[test]
    fn two_minutes_without_input_is_away() {
        assert!(!away(0.) && !away(119.));
        assert!(away(120.) && away(3600.));
    }

    #[test]
    fn a_chat_that_waits_on_you_outshouts_everything() {
        use ChatStatus::*;
        assert_eq!(look(Some(Waiting), true, false, false), Look::Waiting);
        assert_eq!(look(Some(Busy), false, true, false), Look::Waiting);
        assert_eq!(look(None, false, false, true), Look::Waiting);
        assert_eq!(look(Some(Busy), true, false, false), Look::Working);
        assert_eq!(look(Some(Shell), true, false, false), Look::Unread);
        assert_eq!(look(Some(Shell), false, false, false), Look::Working);
        assert_eq!(look(None, true, false, false), Look::Unread);
        assert_eq!(look(Some(Idle), false, false, false), Look::Open);
        assert_eq!(look(None, false, false, false), Look::Closed);
    }

    #[test]
    fn the_card_bars_come_only_from_readings() {
        let l = |pct, reset| Limit { pct, reset };
        let reset = 100_000;
        let start = reset - WINDOW;
        let mut trail = Vec::new();
        note_sample(&mut trail, l(5., reset), start + 60);
        note_sample(&mut trail, l(6., reset), start + 90); // too soon
        note_sample(&mut trail, l(9., reset), start + 60 + SAMPLE_EVERY);
        assert_eq!(trail.len(), 2);
        assert!(usage_bars(&trail, Some(reset)).is_empty(), "two readings draw nothing");
        note_sample(&mut trail, l(20., reset), start + 3 * WINDOW / BARS as i64 + 10);
        assert_eq!(usage_bars(&trail, Some(reset)), vec![9., 9., 9., 20.]);
        // The window turned over: what it gathered goes with it.
        note_sample(&mut trail, l(1., reset), reset + 1);
        assert!(trail.is_empty());
    }

    #[test]
    fn a_row_says_one_thing_at_its_edge() {
        assert_eq!(row_meta(true, Some((2, 3)), Some(90), true), Some(("ждёт".into(), true)));
        assert_eq!(row_meta(false, Some((2, 3)), Some(90), true), Some(("2/3".into(), false)));
        assert_eq!(row_meta(false, None, Some(360), true), Some(("6м".into(), false)));
        assert_eq!(row_meta(false, None, None, true), Some(("готово".into(), false)));
        assert_eq!(row_meta(false, None, None, false), None);
    }
}

#[cfg(test)]
mod ambient_tests {
    use super::*;

    #[test]
    fn only_what_is_on_screen_asks_for_frames() {
        // nothing built on the last frames: a working chat is only watched, no redraw
        assert_eq!(ambient_step(true, true, true, false, false), (false, AMBIENT_WATCH));
        assert_eq!(ambient_step(true, true, false, false, false), (false, AMBIENT_IDLE));
        // a breathing mark or a spinner was built: redraw, the spinner faster
        assert_eq!(ambient_step(true, true, true, true, false), (true, BREATH_TICK));
        assert_eq!(ambient_step(true, true, true, true, true), (true, SPIN_TICK));
        assert_eq!(ambient_step(true, true, false, false, true), (true, SPIN_TICK));
        // a window that is not in front moves slower
        assert_eq!(ambient_step(true, false, true, true, false), (true, BREATH_TICK_BACK));
        assert_eq!(ambient_step(true, false, true, true, true), (true, BREATH_TICK));
        // a hidden window or low power: no frames whatever was built
        assert_eq!(ambient_step(false, true, true, true, true), (false, Duration::from_secs(1)));
    }
}

#[cfg(test)]
mod breath_tests {
    use super::breath;

    #[test]
    fn breath_spans_055_to_1() {
        assert!((breath(0.) - 0.55).abs() < 1e-5);
        assert!((breath(0.5) - 1.).abs() < 1e-5);
        assert!((breath(1.) - 0.55).abs() < 1e-5);
    }
}

/// 1205d:app — недавний чат для дома: имя, последняя фраза, время строки, оркестратор ли.
pub(crate) struct RecentCard {
    pub(crate) id: String,
    pub(crate) name: SharedString,
    pub(crate) said: String,
    pub(crate) time: String,
    pub(crate) orch: bool,
    pub(crate) status: Option<ChatStatus>, // 1205d:app — дом: в работе / ждёт ответа
}

#[derive(Default)]
pub(crate) struct Chats {
    filed: HashMap<String, Filed>,
    /// How far each task graph has come, by run name.
    progress: HashMap<String, Progress>,
    /// Subchats put away by `subchat close`.
    closed: HashSet<String>,
    /// Chats to close once their turn is over, since when, and whether the
    /// Trash is where they go then.
    leaving: HashMap<String, (bool, Instant)>,
    /// What is on disk, and the same with chats too new to be there.
    scanned: Vec<Chat>,
    list: Vec<Chat>,
    live: HashMap<String, LiveChat>,
    subs: HashMap<String, Vec<SubChat>>,
    usage: Usage,
    /// 1205c:side: who watches the chats, if anyone does.
    overseer: Option<Overseer>,
    arr: Arrangement,
    /// Why `chats.json` could not be read. While set, nothing is written
    /// over it.
    broken: Option<String>,
    home: PathBuf,
    claude: PathBuf,
    unread: HashSet<String>,
    /// Подчат, к которому хоткей «кто ждёт» перенёс в прошлый раз: повторное нажатие идёт к следующему.
    waited: Option<String>,
    // 1205b:read since when the chat has been on screen in an active window
    shown: Option<(String, Instant)>,
    /// When each running chat was last seen to start and to end a turn.
    turns: HashMap<String, (Instant, Instant)>,
    /// Chats whose Claude has not come up yet, and the tab each starts in.
    opening: HashMap<String, (Instant, TabId)>,
    blink: bool,
    /// How many turns each chat has finished, and when the last one did.
    rang: HashMap<String, (u32, Instant)>,
    show_archive: bool,
    /// 1205b:folders: a snapshot has been taken in, so a chat new in the next
    /// one was started now, not found running at launch.
    primed: bool,
    rename: Option<Rename>,
    search: Option<Task<()>>,
    /// The folder in the air, shut for as long as it is.
    lifted: Rc<RefCell<Option<String>>>,
    /// Whether each folder was drawn open, and how many times that changed.
    drawn: RefCell<HashMap<String, (bool, u64)>>,
    laid: Rc<RefCell<Laid>>,
    lift: RefCell<Lift>,
    carried: Rc<RefCell<Option<String>>>,
    landing: Cell<Option<DropZone<EntityId>>>,
    /// The chat row under the pointer.
    hovered: Option<String>,
    poll: Option<Task<()>>,
    breath: Option<Task<()>>,
    /// The 5-hour limit as it was read, every few minutes, this window only:
    /// what the card's bars are drawn from.
    trail: Vec<(i64, f32)>,
    /// 1205d:app: the last thing Claude said, by chat: the row's second line.
    said: HashMap<String, String>,
    /// 1205d:app: pointer over the limits card, and how many times that changed: keys the mark's slide.
    lim_hover: (bool, usize),
    /// 1205d:app: «Раньше» shown whole, past EARLIER rows.
    earlier_all: bool,
    /// The workspace this window shows: its archive is the one in force.
    pub(crate) space: String,
    /// Chats whose tab is on its way here from another workspace.
    moving: HashSet<String>,
    /// The chat whose right-click menu was opened last, and that menu: A or Cmd+A archives it.
    menu_chat: Option<(String, WeakEntity<PopupMenu>)>,
}

impl Chats {
    /// 1207: оркестратор: у чата есть подчаты или граф работы.
    pub(crate) fn is_orch(&self, id: &str) -> bool {
        // 1212: подчаты в архиве не делают чат оркестратором (Глеб: «пишет, что ты оркестратор», а подчат давно в архиве).
        self.filed.iter().any(|(k, f)| f.parent == id && !self.archived(k))
            || self.arr.parents.iter().any(|(k, p)| *p == id && !self.archived(k))
            || crate::ui::orch_graph::has_graph(id)
    }

    pub(crate) fn new(window: &mut Window, cx: &mut Context<Tty7App>) -> Self {
        let mut this = Self::default();
        // The test window must not read the developer's own chats.
        if cfg!(test) {
            return this;
        }
        let Some(home) = crate::core::agent_history::home() else {
            return this;
        };
        this.claude = home.join(".claude");
        this.home = home;
        if let Some(path) = config_path("chats.json") {
            match Arrangement::load(&path) {
                Ok(arr) => this.arr = arr,
                Err(e) => {
                    log::error!("chats.json cannot be read, leaving it alone: {e}");
                    this.broken = Some(e);
                }
            }
        }
        let claude = this.claude.clone();
        let sweep = this.home.join("bin/subchat");
        this.poll = Some(cx.spawn_in(window, async move |app, cx| {
            let mut panes = HashMap::new();
            let mut tick = 0u64;
            loop {
                let root = claude.clone();
                let scan = tick.is_multiple_of(5);
                // Subchats that reported and went quiet are put away by their
                // own tool, on a thread of its own so a slow one holds nothing up.
                if tick % 300 == 30 && sweep.is_file() {
                    let sweep = sweep.clone();
                    std::thread::spawn(move || {
                        let _ = std::process::Command::new(sweep)
                            .arg("sweep")
                            .stdin(std::process::Stdio::null())
                            .stdout(std::process::Stdio::null())
                            .stderr(std::process::Stdio::null())
                            .status();
                    });
                }
                let (back, snap) = cx
                    .background_executor()
                    .spawn(async move {
                        let snap = take_snapshot(&root, scan, &mut panes);
                        (panes, snap)
                    })
                    .await;
                panes = back;
                tick += 1;
                let adopted = app.update_in(cx, |app, window, cx| {
                    let shown = app.shown_chat(window, cx); // 1205b:read
                    app.adopt_chats(snap, shown, cx);
                    app.see_chats_out(window, cx);
                    app.attend(window, cx); // 1205:o2
                    // 1207: чат стал оркестратором (orch-hook кладёт graph.json на просьбу) — открытый чат сам уходит в граф;
                    // кнопка «Чат» сверху ставит метку closed, тогда остаёмся в чате
                    let flip = match &app.screen {
                        Screen::Chat(id) if proto(cx) && crate::ui::orch_graph::has_graph(id) && !crate::ui::orch_graph::closed(id) => Some(id.clone()),
                        _ => None,
                    };
                    if let Some(id) = flip {
                        app.go_screen(Screen::Orch(id), window, cx);
                    }
                    if tick.is_multiple_of(60) {
                        app.rest_chats(window, cx);
                    }
                });
                if adopted.is_err() {
                    return;
                }
                // 1205:o7 скрытое окно опрашиваем реже
                let poll = cx.update(|_, _| crate::ui::power::now().chats_poll).unwrap_or(POLL);
                cx.background_executor().timer(poll).await;
            }
        }));
        // A working chat's mark breathes on a clock of its own, ~12 frames a
        // second: smooth for a 1.8 s fade at a fifth of what an animation
        // redraws. Nothing at work, a hidden window or a low battery: it rests.
        this.breath = Some(cx.spawn_in(window, async move |app, cx| {
            loop {
                let active = cx.update(|window, _| window.is_window_active()).unwrap_or(true);
                let step = app.update(cx, |app, cx| {
                    let busy = app.chats.live.values().any(|l| {
                        matches!(l.status, ChatStatus::Busy | ChatStatus::Shell)
                    });
                    let (redraw, wait) = ambient_step(
                        crate::ui::power::now().animate,
                        active,
                        busy,
                        BREATH_SEEN.within(AMBIENT_SEEN),
                        SPIN_SEEN.within(AMBIENT_SEEN),
                    );
                    if redraw {
                        cx.notify();
                    }
                    wait
                });
                let Ok(wait) = step else { return };
                cx.background_executor().timer(wait).await;
            }
        }));
        this
    }

    fn chat(&self, id: &str) -> Option<&Chat> {
        self.list.iter().find(|c| c.session.id == id)
    }

    fn name(&self, chat: &Chat) -> SharedString {
        let s = &chat.session;
        let name = self.arr.names.get(&s.id).unwrap_or(&s.title);
        name.split_whitespace().collect::<Vec<_>>().join(" ").into()
    }

    fn parent(&self, id: &str) -> Option<&str> {
        self.arr.parent_of(id, self.chat(id)?.parent.as_deref())
    }

    /// The chats a chat is under, nearest first.
    fn above(&self, id: &str) -> Vec<String> {
        // Bounded, in case two chats name each other.
        std::iter::successors(self.parent(id), |p| self.parent(p))
            .take(8)
            .map(String::from)
            .collect()
    }

    /// The chats under a chat that do not follow its folder by themselves.
    fn under(&self, id: &str) -> Vec<(String, Option<PathBuf>)> {
        self.list
            .iter()
            .filter(|c| {
                let own = &c.session.id;
                self.arr.parents.contains_key(own) && self.above(own).iter().any(|a| a == id)
            })
            .map(|c| (c.session.id.clone(), c.session.cwd.clone()))
            .collect()
    }

    /// A subchat is in its parent's folder, wherever it works.
    fn group(&self, chat: &Chat) -> String {
        let mut chat = chat;
        // Bounded, in case two files name each other.
        for _ in 0..8 {
            let id = &chat.session.id;
            // 1205b:auto: its own cwd makes no folder, unless the user filed it there.
            if self.arr.assign.contains_key(id) || !self.is_sub(id) {
                break;
            }
            let Some(parent) = self.parent(id).and_then(|p| self.chat(p)) else { break };
            chat = parent;
        }
        let s = &chat.session;
        self.arr.group_of(&s.id, s.cwd.as_deref(), &self.home)
    }

    // 1205b:auto: a chat started by another one (`subchat`, or under it here),
    // not a fork: a fork is the user's own and keeps its folder.
    fn is_sub(&self, id: &str) -> bool {
        self.filed.get(id).is_some_and(|f| !f.parent.is_empty())
            || self.arr.parents.get(id).is_some_and(|p| !p.is_empty())
    }

    // 1205b:auto: a subchat whose parent is not listed has nowhere to be: it is
    // not shown rather than bringing its own folder back.
    fn stray(&self, id: &str) -> bool {
        self.is_sub(id)
            && !self.arr.assign.contains_key(id)
            && self.parent(id).and_then(|p| self.chat(p)).is_none()
    }

    // 1205b:fix: a chat the archive shows as a row: put away by hand, or a
    // subchat whose parent is gone. It makes no folder and cannot leave it.
    fn archive_row(&self, id: &str) -> bool {
        (self.archived(id) && self.shelved(id)) || self.stray(id)
    }

    /// 1211: chats to put away now: not touched for three days, or made by an
    /// agent (a subchat, a run of the graph) and no longer running. Each only
    /// once, so one brought back by hand stays; pinned and open ones never.
    fn to_sweep(&self, now: u64) -> Vec<String> {
        if !self.primed || self.broken.is_some() {
            return Vec::new();
        }
        // ~/.config/tty7/agent-made.txt: id чатов, которые завели subchat и граф (по строке).
        let made_list = std::fs::read_to_string(self.home.join(".config/tty7/agent-made.txt")).unwrap_or_default();
        let made_ids: std::collections::HashSet<&str> = made_list.lines().map(str::trim).collect();
        self.list
            .iter()
            .filter(|c| {
                let id = &c.session.id;
                let made = self.is_sub(id)
                    || made_ids.contains(id.as_str())
                    || c.session.cwd.as_ref().is_some_and(|d| d.to_string_lossy().contains("/real-runs"));
                sweep_due(c.session.updated, now, made)
                    && !self.arr.swept.contains(id)
                    && !self.arr.pinned.contains(id)
                    && !self.archived(id)
                    && self.live.get(id).is_none_or(|l| l.pane.is_none())
            })
            .map(|c| c.session.id.clone())
            .collect()
    }

    /// 1211: имя, которое Глеб дал чату в сайдбаре.
    pub(crate) fn renamed(&self, id: &str) -> Option<String> {
        self.arr.names.get(id).cloned()
    }

    /// 1214: статус Claude в панели по `~/.claude/sessions` — тот же, что «работает» в сайдбаре.
    pub(crate) fn live_status(&self, pane: u64) -> Option<ChatStatus> {
        self.live.values().find(|l| l.pane == Some(pane)).map(|l| l.status)
    }

    /// Whether chat `id` is in this workspace's archive.
    fn archived(&self, id: &str) -> bool {
        self.arr.is_archived(id, &self.space)
    }

    fn label(&self, group: &str) -> SharedString {
        self.arr
            .labels
            .get(group)
            .cloned()
            .unwrap_or_else(|| group.to_string())
            .into()
    }

    /// 1205d:app: папки последних чатов, без повторов, новые первыми.
    pub(crate) fn dirs(&self, n: usize) -> Vec<std::path::PathBuf> {
        let mut list: Vec<&Chat> = self.list.iter().collect();
        list.sort_by_key(|c| std::cmp::Reverse(c.session.updated));
        let mut out: Vec<std::path::PathBuf> = Vec::new();
        for d in list.iter().filter_map(|c| c.session.cwd.clone()) {
            if !out.contains(&d) {
                out.push(d);
            }
            if out.len() == n {
                break;
            }
        }
        out
    }

    fn folders(&self) -> Vec<String> {
        self.arr.ordered(
            self.list
                .iter()
                .filter(|c| !self.shelved(&c.session.id) && !self.stray(&c.session.id)) // 1205b:auto
                .map(|c| self.group(c)),
        )
    }

    /// Whether the Claude in `pane` is one the chats list shows; `None` when it
    /// has not said which chat it is. An archived one stays a terminal, so its
    /// tab is never in neither list.
    fn owns_pane(&self, pane: u64) -> Option<bool> {
        self.live
            .iter()
            .find(|(_, l)| l.pane == Some(pane))
            .map(|_| true)
    }

    /// Whether a chat is out of sight: archived, or under a chat that is. One
    /// that runs in a pane never is: its tab would pass for a plain terminal.
    fn shelved(&self, id: &str) -> bool {
        let away = self.archived(id) || self.above(id).iter().any(|a| self.archived(a));
        away && self.live.get(id).is_none_or(|l| l.pane.is_none())
    }

    // 1205b:folders
    /// The chats each folder shows in `space`, in the list and in the archive:
    /// a folder archived there keeps all but the chats brought back from it.
    /// Chats archived one by one, and the subchats under them, are in neither.
    /// 12.12 Глеб: чат лежит в своём пространстве (chat-title решает учёба/работа/рандом), в других его нет.
    /// Закреплённый виден везде. Живые — нет: сегодня живы почти все, и они были везде.
    pub(crate) fn elsewhere(&self, id: &str) -> bool {
        !self.space.is_empty()
            && !self.arr.pinned.contains(id)
            && crate::core::agent_history::smart_space(id).is_some_and(|s| s != self.space)
    }

    fn by_folder(&self, space: &str) -> (HashMap<String, Vec<usize>>, HashMap<String, Vec<usize>>) {
        let (mut list, mut away) = (HashMap::new(), HashMap::new());
        for (i, chat) in self.list.iter().enumerate() {
            let id = &chat.session.id;
            if self.shelved(id) || self.stray(id) {
                // 1205b:auto: stray
                continue;
            }
            if self.elsewhere(id) {
                continue;
            }
            let group = self.group(chat);
            let side = if self.arr.in_archive(&group, id, space) { &mut away } else { &mut list };
            side.entry(group).or_insert_with(Vec::new).push(i);
        }
        (list, away)
    }

    // 1205b:folders: taken out of `chat_folders` for the archive to draw too.
    /// A folder's rows, nested; `count` is set for one drawn in the archive.
    fn folder(&self, key: String, mut members: Vec<usize>, count: Option<usize>) -> Folder {
        let c = self;
        members.sort_by_key(|&i| !c.arr.pinned.contains(&c.list[i].session.id));
        let at: HashMap<&str, usize> = members
            .iter()
            .enumerate()
            .map(|(n, &i)| (c.list[i].session.id.as_str(), n))
            .collect();
        let parents: Vec<Option<usize>> = members
            .iter()
            .map(|&i| {
                let chat = &c.list[i];
                let parent = c.arr.parent_of(&chat.session.id, chat.parent.as_deref())?;
                at.get(parent).copied()
            })
            .collect();
        let (mut rows, kids): (Vec<(usize, usize)>, HashMap<usize, usize>) = {
            let shut: Vec<bool> = members
                .iter()
                .map(|&i| {
                    let id = &c.list[i].session.id;
                    c.arr.folded_chats.contains(id)
                })
                .collect();
            let kids: HashMap<usize, usize> = under_counts(&parents)
                .into_iter()
                .enumerate()
                .filter(|&(_, n)| n > 0)
                .map(|(n, count)| (members[n], count))
                .collect();
            let rows = nest_folded(&parents, &shut)
                .into_iter()
                .map(|(n, depth)| (members[n], depth))
                .collect();
            (rows, kids)
        };
        // Open chats are always in reach, however old they are.
        let mut n = 0;
        rows.retain(|(i, _)| {
            n += 1;
            let id = &c.list[*i].session.id;
            n <= PER_FOLDER || c.live.contains_key(id) || c.arr.pinned.contains(id)
        });
        Folder { key, rows, kids, count }
    }
}

/// `scanned`, led by the running chats that have said nothing yet and so have
/// no history on disk.
fn with_new_chats(
    scanned: &[Chat],
    live: &HashMap<String, LiveChat>,
    filed: &HashMap<String, Filed>,
    closed: &HashSet<String>,
) -> Vec<Chat> {
    let mut fresh: Vec<Chat> = live
        .iter()
        .filter(|(id, _)| filed.get(*id).is_none_or(Filed::is_claude))
        .filter(|(id, l)| l.pane.is_some() && !scanned.iter().any(|c| c.session.id == **id))
        .map(|(id, l)| Chat {
            session: PastSession {
                agent: CLIAgent::Claude,
                id: id.clone(),
                cwd: l.cwd.clone(),
                title: "Новый чат".to_string(),
                branch: None,
                updated: 0,
            },
            parent: None,
        })
        .collect();
    fresh.sort_by(|a, b| a.session.id.cmp(&b.session.id));
    // A subchat that was closed is done with; its report is in its parent.
    fresh.extend(
        scanned
            .iter()
            .filter(|c| !closed.contains(&c.session.id) || live.contains_key(&c.session.id))
            .cloned(),
    );
    let mut pi: Vec<&Filed> = filed
        .values()
        .filter(|f| !f.is_claude())
        // A graph leaves dozens of nodes behind; only those at work are listed.
        .filter(|f| f.run.is_none() || live.contains_key(&f.id))
        .collect();
    pi.sort_by(|a, b| a.id.cmp(&b.id));
    for f in pi {
        let chat = Chat {
            session: PastSession {
                agent: CLIAgent::Pi,
                id: f.id.clone(),
                cwd: Some(f.cwd.clone()),
                title: f.name.clone(),
                branch: None,
                updated: f.updated,
            },
            parent: None,
        };
        // Claude's own chats come newest first; a chat of Pi's own joins them.
        let at = match f.parent.is_empty() {
            true => fresh
                .iter()
                .position(|c| c.session.updated != 0 && c.session.updated < f.updated),
            false => None,
        };
        fresh.insert(at.unwrap_or(fresh.len()), chat);
    }
    for chat in &mut fresh {
        if let Some(f) = filed.get(&chat.session.id) {
            chat.session.title = f.name.clone();
            chat.parent = Some(f.parent.clone()).filter(|p| !p.is_empty());
        }
    }
    fresh
}

/// Когда чат агента запущен (секунды), из его sessions/<pid>.json.
fn agent_started(claude: &std::path::Path, pid: u32) -> Option<u64> {
    let t = std::fs::read_to_string(claude.join("sessions").join(format!("{pid}.json"))).ok()?;
    let v: serde_json::Value = serde_json::from_str(&t).ok()?;
    v.get("startedAt")?.as_u64().map(|ms| ms / 1000)
}

/// Остановить чат агента, который висит без вкладки: HUP, через 2 с KILL.
/// Процесс чужого пользователя — через мост nvkv-agent (agentd).
fn reap_agent_chat(pid: u32) {
    let cmd = format!("kill -HUP {pid} 2>/dev/null; sleep 2; kill -0 {pid} 2>/dev/null && kill -9 {pid}; true");
    let _ = std::process::Command::new(std::env::home_dir().unwrap_or_default().join("bin/nvkv-agent"))
        .args(["run", &cmd, "--timeout", "10"])
        .output();
}

/// Клиенты `nvkv-agent tty` во вкладках Глеба: (старт в секундах, папка, вкладка).
fn agent_clients() -> Vec<(u64, String, u64)> {
    let Ok(out) = std::process::Command::new("/bin/ps")
        .args(["-x", "-ww", "-E", "-o", "etime=,command="])
        .output()
    else {
        return Vec::new();
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    parse_agent_clients(&String::from_utf8_lossy(&out.stdout), now)
}

fn parse_agent_clients(ps: &str, now: u64) -> Vec<(u64, String, u64)> {
    ps.lines()
        .filter_map(|line| {
            let line = line.trim_start();
            let (etime, rest) = line.split_once(' ')?;
            let at = rest.find("nvkv-agent tty --cwd ")?;
            let after = &rest[at + "nvkv-agent tty --cwd ".len()..];
            let cwd = after.split(" -- ").next()?.split(" TTY7").next()?.trim().to_string();
            let pane = rest
                .split_whitespace()
                .find_map(|w| w.strip_prefix("TTY7_PANE=")?.parse().ok())?;
            Some((now.saturating_sub(etime_secs(etime)?), cwd, pane))
        })
        .collect()
}

/// `ps` etime: [[dd-]hh:]mm:ss.
fn etime_secs(e: &str) -> Option<u64> {
    let (days, hms) = match e.split_once('-') {
        Some((d, r)) => (d.parse::<u64>().ok()?, r),
        None => (0, e),
    };
    let mut s = 0;
    for part in hms.split(':') {
        s = s * 60 + part.parse::<u64>().ok()?;
    }
    Some(days * 86400 + s)
}

/// Вкладка чата агента: клиент с той же папкой, запущенный последним
/// не позже чем через 10 с после чата.
fn match_agent_pane(
    clients: &[(u64, String, u64)],
    cwd: Option<&std::path::Path>,
    started: Option<u64>,
) -> Option<u64> {
    let cwd = cwd?.to_str()?;
    let started = started?;
    clients
        .iter()
        .filter(|(at, dir, _)| dir == cwd && *at <= started + 10)
        .max_by_key(|(at, ..)| *at)
        .map(|(.., pane)| *pane)
}

#[cfg(test)]
mod agent_pane_tests {
    use super::*;

    #[test]
    fn finds_pane_by_cwd_and_start() {
        let ps = "  03:54:04 /usr/bin/Python /Users/me/bin/nvkv-agent tty --cwd /Users/me -- /bin/zsh -lc 'claude-free' TERM=x TTY7_PANE=1533 HOME=/Users/me\n\
                  1-02:00:00 /usr/bin/Python /Users/me/bin/nvkv-agent tty --cwd /tmp -- zsh TTY7_PANE=7\n\
                  00:10 /bin/zsh -l TTY7_PANE=9\n";
        let now = 100_000;
        let c = parse_agent_clients(ps, now);
        assert_eq!(c.len(), 2);
        assert_eq!(c[0], (now - (3 * 3600 + 54 * 60 + 4), "/Users/me".into(), 1533));
        assert_eq!(c[1].0, now - (86400 + 7200));
        let p = std::path::Path::new("/Users/me");
        assert_eq!(match_agent_pane(&c, Some(p), Some(c[0].0 + 2)), Some(1533));
        // чат старше клиента в этой папке — не его вкладка
        assert_eq!(match_agent_pane(&c, Some(p), Some(c[0].0 - 100)), None);
        assert_eq!(match_agent_pane(&c, Some(std::path::Path::new("/x")), Some(now)), None);
    }
}

fn take_snapshot(
    root: &std::path::Path,
    scan: bool,
    panes: &mut HashMap<u32, Option<u64>>,
) -> Snapshot {
    let mut live = live_chats(root, panes);
    // Пилот 12.12: живые чаты агента (второй пользователь Mac) — со статусом.
    if let Some(agent) = crate::core::agent_history::agent_claude() {
        // Свой кэш: общий `panes` чистится под чаты Глеба и терял бы эти pid.
        static AGENT_PANES: std::sync::Mutex<Option<HashMap<u32, Option<u64>>>> =
            std::sync::Mutex::new(None);
        let mut guard = AGENT_PANES.lock().unwrap_or_else(|e| e.into_inner());
        let cache = guard.get_or_insert_with(HashMap::new);
        let mut clients = None;
        for (id, mut l) in live_chats(&agent, cache) {
            // Env чужого процесса не прочесть: вкладку ищем по клиенту
            // `nvkv-agent tty --cwd DIR` у Глеба — та же папка, запущен чуть раньше.
            if l.pane.is_none() {
                let started = agent_started(&agent, l.pid);
                let c = clients.get_or_insert_with(agent_clients);
                l.pane = match_agent_pane(c, l.cwd.as_deref(), started);
                if l.pane.is_some() {
                    cache.insert(l.pid, l.pane);
                }
            }
            live.entry(id).or_insert(l);
        }
    }
    let store = config_path("subchats").unwrap_or_default();
    let filed = filed_chats(&store);
    for f in filed.values().filter(|f| !f.is_claude()) {
        live.extend(filed_live(&store, f).map(|l| (f.id.clone(), l)));
    }
    // A graph is read once per snapshot, not per row: its state file is small
    // and changes while the sidebar is open.
    let progress = filed
        .values()
        .filter_map(|f| f.run.as_deref())
        .filter_map(|run| Some((run.to_string(), run_progress(&store, run)?)))
        .collect();
    let now = crate::core::config::unix_now() as u64;
    let subs = live
        .iter()
        .filter(|(_, l)| l.pane.is_some())
        .map(|(id, _)| (id.clone(), sub_chats(root, id, now)))
        .filter(|(_, subs)| !subs.is_empty())
        .collect();
    let chats = scan.then(|| {
        let mut c = claude_chats(root);
        // Пилот 11.12: чаты агента из второго пользователя Mac — в том же списке.
        if let Some(agent) = crate::core::agent_history::agent_claude() {
            c.extend(crate::core::agent_history::agent_chats_in(&agent));
            c.sort_by_key(|c| std::cmp::Reverse(c.session.updated));
        }
        c
    });
    let said = chats.as_deref().map(|c| last_words(root, c)); // 1205d:app
    Snapshot {
        subs,
        closed: scan.then(|| closed_chats(&store)),
        filed,
        progress,
        chats,
        said,
        live,
        usage: config_path("usage.json")
            .map(|p| Usage::load(&p))
            .unwrap_or_default(),
        overseer: chats_overseer::read(), // 1205c:side
    }
}

gpui::actions!(nvkv_chats, [ArchiveMenuChat]);

impl Tty7App {
    /// A or Cmd+A with a chat's right-click menu open: the chat goes to the archive, the menu shuts.
    pub(crate) fn archive_menu_chat(&mut self, _: &ArchiveMenuChat, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.chats.menu_chat.take().and_then(|(id, menu)| {
            let menu = menu.upgrade()?;
            gpui::Focusable::focus_handle(menu.read(cx), cx).contains_focused(window, cx).then_some((id, menu))
        });
        let Some((id, menu)) = open else {
            cx.propagate();
            return;
        };
        menu.update(cx, |_, cx| cx.emit(gpui::DismissEvent));
        self.archive_chat(&id, window, cx);
    }
}

impl Tty7App {
    fn adopt_chats(&mut self, snap: Snapshot, shown: Option<String>, cx: &mut Context<Self>) {
        // A Claude that stopped to ask something before it has a session is
        // still opening; one that never came up is not.
        let starting: HashSet<TabId> = self
            .tabs
            .iter()
            .filter(|t| t.agent(cx) == Some(CLIAgent::Claude))
            .map(|t| t.tree_id.get())
            .collect();
        // 1205b:fix: no sidebar, or no chats section in it: nothing to breathe.
        let visible = self.left_panel_open(cx) && self.rail.mode.chats();
        let c = &mut self.chats;
        let mut changed = c.live != snap.live
            || c.usage != snap.usage
            || c.overseer != snap.overseer
            || c.subs != snap.subs
            || c.progress != snap.progress;
        for (id, was) in &c.live {
            let done = was.status == ChatStatus::Busy
                && snap
                    .live
                    .get(id)
                    .is_some_and(|l| matches!(l.status, ChatStatus::Idle | ChatStatus::Shell));
            if done {
                // 1205b:read a turn that ends in front of the user is read at once
                if !is_read(snap.live.get(id).map(|l| l.status), shown.as_deref() == Some(id), Duration::MAX) {
                    c.unread.insert(id.clone());
                }
                let r = c.rang.entry(id.clone()).or_insert((0, Instant::now()));
                *r = (r.0 + 1, Instant::now());
            }
        }
        let now = Instant::now();
        // 1205b:read what stays on screen long enough is read without a click
        match (&shown, &c.shown) {
            (Some(id), Some((was, _))) if id == was => {}
            (Some(id), _) => c.shown = Some((id.clone(), now)),
            (None, _) => c.shown = None,
        }
        if let Some((id, since)) = &c.shown
            && is_read(snap.live.get(id).map(|l| l.status), true, since.elapsed())
            && c.unread.remove(id)
        {
            changed = true;
        }
        c.turns.retain(|id, _| snap.live.contains_key(id));
        c.rang.retain(|id, _| snap.live.contains_key(id));
        for (id, l) in &snap.live {
            let busy = l.status != ChatStatus::Idle;
            let was_busy = c.live.get(id).is_some_and(|l| l.status != ChatStatus::Idle);
            let turn = c.turns.entry(id.clone()).or_insert((now, now));
            if busy {
                turn.1 = now;
                if !was_busy {
                    turn.0 = now;
                }
            }
        }
        // 1205b:folders: chats that came up in a pane since the last look, not
        // ones opened from the list.
        let started: Vec<String> = snap
            .live
            .iter()
            .filter(|_| c.primed)
            .filter(|(id, l)| {
                l.pane.is_some()
                    && c.live.get(*id).is_none_or(|was| was.pane.is_none())
                    && !c.opening.contains_key(*id)
            })
            .map(|(id, _)| id.clone())
            .collect();
        c.primed = true;
        c.opening.retain(|id, (at, tab)| {
            !snap.live.contains_key(id)
                && (at.elapsed() < Duration::from_secs(10) || starting.contains(tab))
        });
        c.live = snap.live;
        c.subs = snap.subs;
        c.filed = snap.filed;
        c.progress = snap.progress;
        c.usage = snap.usage;
        c.overseer = snap.overseer;
        if let Some(l) = c.usage.five_hour {
            note_sample(&mut c.trail, l, crate::core::config::unix_now() as i64);
        }
        if let Some(said) = snap.said.filter(|s| *s != c.said) {
            // 1205d:app
            c.said = said;
            changed = true;
        }
        if let Some(chats) = snap.chats {
            c.scanned = chats;
        }
        if let Some(closed) = snap.closed {
            c.closed = closed;
        }
        let list = with_new_chats(&c.scanned, &c.live, &c.filed, &c.closed);
        if list != c.list {
            c.list = list;
            changed = true;
        }
        // A pulse of one frame a second instead of an animation, which would
        // redraw the whole window sixty times a second while Claude works.
        if visible
            && (c.live
            .values()
            .any(|l| l.pane.is_some() && l.status == ChatStatus::Busy)
            || c.filed.keys().any(|id| {
                c.live
                    .get(id)
                    .is_some_and(|l| l.status == ChatStatus::Busy)
            })
            || c.subs.values().flatten().any(|s| s.running))
        {
            // 1205:o7 скрытое окно не пульсирует: одна перерисовка в «светлое» и стоп
            if crate::ui::power::now().blink || !c.blink {
                c.blink = !c.blink;
                changed = true;
            }
        }
        if changed {
            cx.notify();
        }
        self.place_new_folders(&started, cx);
        // 1211: чаты, которыми Глеб 3 дня не пользуется, и сделанные агентом — в архив, один раз.
        let now_s = crate::core::config::unix_now();
        static LAST_SWEEP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let away = if now_s >= LAST_SWEEP.load(std::sync::atomic::Ordering::Relaxed) + 60 {
            LAST_SWEEP.store(now_s, std::sync::atomic::Ordering::Relaxed);
            self.chats.to_sweep(now_s)
        } else {
            Vec::new()
        };
        if !away.is_empty() {
            self.arrange_chats(cx, |a| {
                for id in away {
                    a.archived.insert(id.clone());
                    a.swept.insert(id);
                }
            });
        }
    }

    /// A folder nobody has placed yet is kept where its chat runs, rather than
    /// turning up in every workspace.
    // 1205b:folders: and starts in the archive of every other workspace; a
    // 1205b:fix: workspace seen later is only noted, nothing moves; a chat
    // the user starts in a folder archived here brings it out, here only.
    fn place_new_folders(&mut self, started: &[String], cx: &mut Context<Self>) {
        let c = &self.chats;
        if c.broken.is_some() {
            return;
        }
        let spaces: Vec<String> = crate::core::session::WorkspaceStore::all(cx)
            .numbered()
            .filter(|entry| entry.host_id().is_local())
            .map(|entry| entry.id.to_string())
            .collect();
        let folders = c.folders();
        let new: Vec<(String, String)> = folders
            .iter()
            .cloned()
            .filter(|key| !c.arr.spaces.contains_key(key))
            .map(|key| {
                let space = c
                    .list
                    .iter()
                    .filter(|chat| c.group(chat) == key)
                    .filter_map(|chat| c.live.get(&chat.session.id)?.pane)
                    .find_map(|pane| crate::ui::machine_mirror::place_of_pane(cx, pane))
                    .map_or(self.workspace, |(space, _)| space);
                (key, space.to_string())
            })
            .collect();
        let out: Vec<(String, String)> = started
            .iter()
            .filter(|id| !c.is_sub(id) && !c.stray(id))
            .filter_map(|id| {
                let pane = c.live.get(id)?.pane?;
                let (space, _) = crate::ui::machine_mirror::place_of_pane(cx, pane)?;
                let key = c.group(c.chat(id)?);
                let space = space.to_string();
                c.arr.is_away(&key, &space).then_some((key, space))
            })
            .collect();
        let meet = spaces.iter().any(|s| !c.arr.met.contains(s));
        if !new.is_empty() || !out.is_empty() || meet {
            self.arrange_chats(cx, |a| {
                a.meet_spaces(&spaces); // 1205b:fix
                for (key, born) in new {
                    a.place_folder(&key, &born, &spaces);
                }
                for (key, space) in out {
                    a.unshelve(&key, &space);
                }
            });
        }
    }

    /// Close a chat's pane without asking: whoever calls has decided.
    fn shut_chat(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some((index, _)) = self.chat_place(id, cx) else {
            return;
        };
        if self.tabs[index].pane.leaves().len() == 1 {
            self.close_tab_inner(index, true, window, cx);
        } else {
            self.close_chat(id, window, cx);
        }
    }

    /// Finish what was asked of chats that were still open: put away the
    /// archived ones whose turn is over, delete the ones that have closed.
    fn see_chats_out(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for (id, (trash, since)) in self.chats.leaving.clone() {
            let live = self.chats.live.get(&id).map(|l| l.status);
            let opening = self.chats.opening.contains_key(&id);
            match (live, trash) {
                (None, true) if !opening => {
                    self.chats.leaving.remove(&id);
                    self.trash_chat(&id, window, cx);
                }
                // Its pane was not closed after all: the chat is kept.
                (_, true) if since.elapsed() > Duration::from_secs(30) => {
                    self.chats.leaving.remove(&id);
                    window.push_notification("Чат не закрылся, не удаляю", cx);
                }
                (None, false) => {
                    self.chats.leaving.remove(&id);
                }
                (Some(ChatStatus::Idle), false) => {
                    self.chats.leaving.remove(&id);
                    if self.chats.archived(&id) {
                        self.shut_chat(&id, window, cx);
                    }
                }
                _ => {}
            }
        }
    }

    fn arrange_chats(&mut self, cx: &mut Context<Self>, edit: impl FnOnce(&mut Arrangement)) {
        if let Some(e) = &self.chats.broken {
            log::error!("not changing chats.json, it cannot be read: {e}");
            return;
        }
        edit(&mut self.chats.arr);
        if let Some(path) = config_path("chats.json")
            && let Err(e) = self.chats.arr.save(&path)
        {
            log::error!("saving chats.json failed: {e}");
        }
        cx.notify();
    }

    pub(crate) fn knows_chat(&self, id: &str) -> bool {
        self.chats.chat(id).is_some()
    }

    /// A chat of the subchat store: it opens by its own `resume.sh`.
    pub(crate) fn is_filed_chat(&self, id: &str) -> bool {
        self.chats.filed.contains_key(id)
    }

    /// Has the search look through what was said in the chats, a moment after
    /// its query stops changing.
    pub(crate) fn search_what_was_said(
        &mut self,
        view: &Entity<SearchView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let app = cx.weak_entity();
        let into = view.downgrade();
        let handle = window.window_handle();
        let ask = move |query: &str, cx: &mut App| {
            let query = query.trim().to_string();
            let (app, into) = (app.clone(), into.clone());
            // The query arrives while the search is being updated.
            cx.defer(move |cx| {
                let _ = app.update(cx, |this, cx| {
                    this.ask_what_was_said(query, into, handle, cx)
                });
            });
        };
        view.update(cx, |view, cx| view.set_text_query(Rc::new(ask), window, cx));
    }

    fn ask_what_was_said(
        &mut self,
        query: String,
        into: WeakEntity<SearchView>,
        handle: gpui::AnyWindowHandle,
        cx: &mut Context<Self>,
    ) {
        self.chats.search = None;
        if query.chars().count() < 3 || cfg!(test) {
            return;
        }
        let root = self.chats.claude.clone();
        let listed: std::collections::HashSet<String> =
            self.chats.list.iter().map(|c| c.session.id.clone()).collect();
        let pi: Vec<PathBuf> = root
            .parent()
            .map(|h| vec![h.join(".pi/deepseek"), h.join(".pi/agent"), h.join(".omp/agent")])
            .unwrap_or_default();
        self.chats.search = Some(cx.spawn(async move |app, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(200))
                .await;
            let needle = query.clone();
            let mut hits = cx
                .background_executor()
                .spawn(async move {
                    let mut hits = search_claude_chats(&root, &needle);
                    hits.extend(search_pi_chats(&pi, &listed, &needle));
                    hits
                })
                .await;
            let items = app.read_with(cx, |app, _| {
                let c = &app.chats;
                c.list
                    .iter()
                    .filter_map(|chat| {
                        let s = &chat.session;
                        let words = hits.remove(&s.id)?;
                        let kind = CommandKind::ResumeSession {
                            agent: s.agent,
                            session_id: s.id.clone(),
                            cwd: s.cwd.clone(),
                        };
                        Some(Item::new(c.name(chat).to_string(), kind).with_subtitle(words))
                    })
                    .collect::<Vec<_>>()
            });
            let Ok(items) = items else { return };
            let _ = handle.update(cx, |_, window, cx| {
                into.update(cx, |view, cx| view.set_said(query, items, window, cx))
            });
        }));
    }

    /// The tab and pane a chat runs in, when it runs in this window.
    pub(crate) fn chat_place(&self, id: &str, cx: &App) -> Option<(usize, Entity<TerminalView>)> {
        if let Some(&(_, tab)) = self.chats.opening.get(id) {
            let i = self.tabs.iter().position(|t| t.tree_id.get() == tab)?;
            return Some((i, self.tabs[i].pane.terminals().into_iter().next()?));
        }
        let pane = self.chats.live.get(id)?.pane?;
        self.tabs.iter().enumerate().find_map(|(i, tab)| {
            tab.pane
                .terminals()
                .into_iter()
                .find(|l| l.read(cx).pane_id == pane)
                .map(|l| (i, l))
        })
    }

    /// Whether a tab is shown among the chats rather than the terminals.
    pub(crate) fn tab_is_chat(&self, index: usize, cx: &App) -> bool {
        self.tabs[index].pane.terminals().iter().any(|l| {
            let l = l.read(cx);
            self.chats
                .owns_pane(l.pane_id)
                .unwrap_or_else(|| {
                    l.agent() == Some(CLIAgent::Claude)
                        // 1212:term — Claude behind a wrapper (nvkv-agent tty, ctx-run, sudo) is not
                        // seen as a process, but it still names its pane with its own glyph.
                        || l.stated_title().is_some_and(claude_title)
                })
        })
    }

    /// Tabs whose Claude has not said which chat it is and was not opened from
    /// one: they have no row of their own to be found by.
    fn nameless_chats(&self, cx: &App) -> Vec<usize> {
        let named = |i: usize| {
            let tab = &self.tabs[i];
            let id = tab.tree_id.get();
            self.chats.opening.values().any(|&(_, t)| t == id)
                || tab
                    .pane
                    .terminals()
                    .iter()
                    .any(|l| self.chats.owns_pane(l.read(cx).pane_id) == Some(true))
        };
        (0..self.tabs.len())
            .filter(|&i| self.tab_is_chat(i, cx) && !named(i))
            .collect()
    }

    /// The tabs the chat list has a row for, top to bottom. Without `folded`,
    /// only the rows no shut folder hides.
    pub(crate) fn chat_tabs(&self, folded: bool, cx: &App) -> Vec<usize> {
        let mut tabs = self.nameless_chats(cx);
        for folder in self.chat_folders(cx) {
            if !folded && self.chats.arr.folded.contains(&folder.key) {
                continue;
            }
            for (i, _) in folder.rows {
                if let Some((tab, _)) = self.chat_place(&self.chats.list[i].session.id, cx)
                    && !tabs.contains(&tab)
                {
                    tabs.push(tab);
                }
            }
        }
        tabs
    }

    /// The chats last written to, for a window with nothing open.
    pub(crate) fn recent_chats(&self, n: usize) -> Vec<(String, SharedString)> {
        let c = &self.chats;
        let mut list: Vec<&Chat> = c
            .list
            .iter()
            .filter(|x| !c.shelved(&x.session.id) && !c.elsewhere(&x.session.id))
            .collect();
        list.sort_by_key(|x| std::cmp::Reverse(x.session.updated));
        list.into_iter()
            .take(n)
            .map(|x| (x.session.id.clone(), c.name(x)))
            .collect()
    }

    /// 1205d:app — недавние чаты карточками на доме, как в списке по дням: без подчатов и архива.
    /// 1205d:app: папки последних чатов для выбора папки на доме.
    pub(crate) fn recent_dirs(&self, n: usize) -> Vec<std::path::PathBuf> {
        self.chats.dirs(n)
    }

    pub(crate) fn recent_cards(&self, n: usize) -> Vec<RecentCard> {
        let c = &self.chats;
        let today = day_start(crate::core::config::unix_now() as i64);
        let mut list: Vec<&Chat> = c
            .list
            .iter()
            .filter(|x| !c.is_sub(&x.session.id) && !c.shelved(&x.session.id))
            .filter(|x| !c.elsewhere(&x.session.id)) // 12.12: «Недавние» — только этого пространства
            .collect();
        list.sort_by_key(|x| std::cmp::Reverse(x.session.updated));
        list.into_iter()
            .take(n)
            .map(|x| {
                let id = x.session.id.clone();
                RecentCard {
                    orch: c.is_orch(&id),
                    status: c.live.get(&id).map(|l| l.status), // 1205d:app
                    // Вторая строка как в списке слева: последняя фраза, иначе каталог.
                    said: c
                        .said
                        .get(&id)
                        .cloned()
                        .or_else(|| c.filed.get(&id).and_then(|f| f.card.as_ref()).map(|k| k.last.clone()))
                        .filter(|s| !s.is_empty())
                        .or_else(|| Some(x.session.cwd.as_ref()?.file_name()?.to_string_lossy().into_owned()))
                        .unwrap_or_default(),
                    time: row_time(x.session.updated as i64, today),
                    name: c.name(x),
                    id,
                }
            })
            .collect()
    }

    /// The chat in front, when the window is the one in use: the one the user sees.
    fn shown_chat(&self, window: &Window, cx: &App) -> Option<String> {
        // 1205b:fix: under an editor, a diff, settings or the stats page the pane is not seen.
        let covered = covers(
            self.tabs
                .get(self.active)
                .is_some_and(|t| t.code.is_some() || t.diff_overlay.is_some()),
            self.document_dock_px(window, cx).is_some(),
            self.active_settings().is_some(),
            self.rail.stats,
        );
        // 1205b:fix: nobody at the machine (screen locked, walked away) sees nothing either.
        (window.is_window_active() && !covered && !away(idle_secs()))
            .then(|| self.front_chat(window, cx))
            .flatten()
    }

    /// The chat in the pane in front of the user.
    pub(crate) fn front_chat(&self, window: &Window, cx: &App) -> Option<String> {
        let leaf = self
            .tabs
            .get(self.active)?
            .pane
            .focused_or_first(window, cx)?;
        let apart = self.panes.out() || self.floats.last.is_some();
        let pane = match self.panes.front.filter(|_| apart) {
            Some(front) => front,
            None => leaf.read(cx).pane_id,
        };
        self.chats
            .live
            .iter()
            .find(|(_, l)| l.pane == Some(pane))
            .map(|(id, _)| id.clone())
    }

    /// Хоткей: к подчату, который спросил или сдал и не прочитан, по всем подчатам; повторно — к следующему по кругу.
    pub(crate) fn focus_waiting_subchat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let c = &self.chats;
        let Some(id) = tty7_core::core::orch::next_waiting(&c.filed, &c.closed, c.waited.as_deref()) else {
            window.push_notification("Никто не ждёт", cx);
            return;
        };
        self.chats.waited = Some(id.clone());
        self.open_screen(Screen::Tabs, cx);
        self.open_chat(&id, window, cx);
    }

    pub(crate) fn open_chat(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.close_rail_stats(); // 1205b:fix
        if let Some((index, _)) = self.chat_place(id, cx)
            && self.raise_float(index, cx)
        {
            self.chats.unread.remove(id);
            return;
        }
        if self.open_in_float(id, window, cx) {
            return;
        }
        let it = id.to_string();
        if self.sent_home(window, cx, move |this, window, cx| {
            this.open_chat(&it, window, cx)
        }) {
            return;
        }
        self.chats.unread.remove(id);
        if let Some((index, leaf)) = self.chat_place(id, cx) {
            self.activate(index, window, cx);
            let handle = leaf.read(cx).focus_handle.clone();
            window.focus(&handle, cx);
            return;
        }
        if self.chats.moving.contains(id) {
            return;
        }
        if let Some(pane) = self.chats.live.get(id).and_then(|l| l.pane)
            && let Some((space, tab)) = crate::ui::machine_mirror::place_of_pane(cx, pane)
        {
            // Open in a workspace no window shows: its tab comes here, running, rather
            // than the window going there.
            let unshown = space != self.workspace && crate::ui::windows::WindowRegistry::window_for(cx, space).is_none();
            if !(unshown && self.bring_chat_tab(id, space, tab, window, cx)) {
                self.go_to_tab(space, tab, false, window, cx);
                if proto(cx) {
                    self.open_screen(Screen::Chat(id.to_string()), cx); // 12.12: чат, а не терминал
                }
            }
            return;
        }
        // Two processes writing one history would tear it.
        // A node of a graph has no window, and its script only shows it.
        let node = self.chats.filed.get(id).is_some_and(|f| f.run.is_some());
        // 12.12: чат агента идёт у него в профиле, а вкладки у Глеба нет
        // (закрыл окно, мост умер, вкладку не нашли) — его никто не видит.
        // Не «открыт в другом окне», а остановить висящий процесс и открыть заново.
        if !node
            && let Some(pid) = self.chats.live.get(id).map(|l| l.pid)
            && crate::core::agent_history::agent_claude()
                .is_some_and(|a| crate::core::agent_history::is_agent_chat_in(&a, id))
        {
            // moving: open_chat выше уже ждёт, пока он не уйдёт.
            self.chats.moving.insert(id.to_string());
            let it = id.to_string();
            cx.spawn_in(window, async move |this, cx| {
                cx.background_executor()
                    .spawn(async move { reap_agent_chat(pid) })
                    .await;
                let _ = this.update_in(cx, |app, window, cx| {
                    app.chats.moving.remove(&it);
                    app.chats.live.remove(&it);
                    app.open_chat(&it, window, cx);
                });
            })
            .detach();
            return;
        }
        if !node && self.chats.live.contains_key(id) {
            window.push_notification("Этот чат уже открыт в другом окне", cx);
            return;
        }
        if self.chats.opening.contains_key(id) {
            return;
        }
        let Some(cwd) = self.chats.chat(id).map(|c| c.session.cwd.clone()) else {
            return;
        };
        let agent = crate::core::agent_history::agent_claude()
            .filter(|a| crate::core::agent_history::is_agent_chat_in(a, id));
        if let Some(dir) = cwd.as_ref().filter(|d| agent.is_none() && !d.is_dir()) {
            window.push_notification(format!("Папки чата больше нет: {}", dir.display()), cx);
            return;
        }
        if self.chats.filed.contains_key(id) {
            let Some(script) = config_path(&format!("subchats/{id}.resume.sh")) else {
                return;
            };
            let Some(slot) = self.new_tab_slot(cwd, None, window, cx) else {
                return;
            };
            let tab = self.tabs[self.active].tree_id.get();
            self.chats
                .opening
                .insert(id.to_string(), (Instant::now(), tab));
            let script = script.display().to_string().replace('\'', "'\\''");
            run_when_ready(&slot, format!("zsh '{script}'"), cx);
            return;
        }
        let launch = CLIAgent::Claude.launch_command(&cx.global::<Config>().agent_launch);
        // The launcher is what carries Claude's traffic where it must go, so a
        // missing one stops the chat rather than falling through to another.
        let program = launch_program(&launch).unwrap_or_default();
        if program.starts_with('/') && !std::path::Path::new(&program).is_file() {
            window.push_notification(format!("Нет {program}: Claude не запускаю"), cx);
            return;
        }
        let Some(slot) = self.new_tab_slot(cwd.clone().filter(|d| d.is_dir()), None, window, cx) else {
            return;
        };
        let tab = self.tabs[self.active].tree_id.get();
        self.chats
            .opening
            .insert(id.to_string(), (Instant::now(), tab));
        let line = match (&agent, &cwd) {
            // Чат агента продолжается в его профиле: терминал агента через мост nvkv-agent.
            (Some(_), dir) => {
                let dir = dir.as_ref().map(|d| d.display().to_string()).unwrap_or_else(|| "~".into());
                format!("nvkv-agent tty --cwd '{}' -- claude-free --resume {id}", dir.replace('\'', "'\\''"))
            }
            _ => crate::ui::agent_launch::free_or(CLIAgent::Claude, id, format!("{launch} --resume {id}")),
        };
        run_when_ready(&slot, line, cx);
    }

    /// Move the tab of chat `id` from workspace `space` into this one, its panes running.
    /// False when the machine cannot be asked: the caller goes there instead.
    fn bring_chat_tab(&mut self, id: &str, space: WorkspaceId, tab: TabId, window: &mut Window, cx: &mut Context<Self>) -> bool {
        use tty7_core::daemon::control::{ControlRequest, ReplyOk};
        let (Some((client, from)), Some((_, into))) = (
            crate::ui::tree_sync::closed_tabs_link(cx, space),
            crate::ui::tree_sync::closed_tabs_link(cx, self.workspace),
        ) else {
            return false;
        };
        let id = id.to_string();
        self.chats.moving.insert(id.clone());
        cx.spawn_in(window, async move |this, cx| {
            let answer = cx
                .background_executor()
                .spawn(async move {
                    let handed = client.call(ControlRequest::TabHandOver { workspace: from, tab, into })?;
                    let back = client.call(ControlRequest::TabReopen { workspace: into, tab: Some(tab) });
                    Ok::<_, std::io::Error>((handed, back))
                })
                .await;
            let _ = this.update_in(cx, |app, window, cx| {
                app.chats.moving.remove(&id);
                let host = crate::core::session::WorkspaceStore::host_of(cx, app.workspace);
                let reopened = match answer {
                    Err(e) => {
                        // Not handed over: it is still there.
                        log::warn!("could not hand chat tab {tab} over: {e}");
                        app.go_to_tab(space, tab, false, window, cx);
                        return;
                    }
                    Ok((_, back)) => {
                        crate::ui::machine_mirror::MachineMirrors::note_workspace_op(
                            cx,
                            host,
                            &ControlRequest::TabHandOver { workspace: from, tab, into },
                        );
                        back
                    }
                };
                match reopened {
                    Ok(ReplyOk::ReopenedTab(Some(reopened))) => {
                        crate::ui::machine_mirror::MachineMirrors::note_reopened(cx, host, into, reopened.tab.id);
                        let st = crate::ui::tree_sync::session_tab_from_reopened(&reopened);
                        match app.put_back_closed_tab(st, window, cx) {
                            Ok(()) => {
                                app.open_chat(&id, window, cx);
                                // 12.12 Глеб: «чаты показываются как терминалы» — вкладку чата из другого
                                // пространства перенесли сюда, и она ставила экран вкладок поверх экрана чата.
                                if proto(cx) {
                                    app.open_screen(Screen::Chat(id.clone()), cx);
                                }
                            }
                            Err(_) => window.push_notification("Чат не перенёсся: верни вкладку ⌘⇧T", cx),
                        }
                    }
                    other => {
                        log::warn!("chat tab {tab} handed over, reopen answered {other:?}");
                        window.push_notification("Чат не перенёсся: верни вкладку ⌘⇧T", cx);
                    }
                }
            });
        })
        .detach();
        true
    }

    pub(crate) fn carrying_chat(&self) -> bool {
        self.chats.carried.borrow().is_some()
    }

    /// Takes the chat out of the hand, so that letting go does nothing more.
    pub(crate) fn take_carried_chat(&self) -> Option<String> {
        self.chats.landing.take();
        self.chats.carried.borrow_mut().take()
    }

    /// 1205d:app: состояние главного чата словом для графа: working | asking | waiting.
    pub(crate) fn chat_stage(&self, id: &str) -> &'static str {
        match self.chats.live.get(id).map(|l| l.status) {
            Some(ChatStatus::Busy | ChatStatus::Shell) => "working",
            Some(ChatStatus::Waiting) => "asking",
            _ => "waiting",
        }
    }

    pub(crate) fn chat_index(&self, id: &str, cx: &App) -> Option<usize> {
        self.chat_place(id, cx).map(|(index, _)| index)
    }

    fn close_chat(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let it = id.to_string();
        if self.sent_home(window, cx, move |this, window, cx| {
            this.close_chat(&it, window, cx)
        }) {
            return;
        }
        let Some((index, leaf)) = self.chat_place(id, cx) else {
            return;
        };
        if self.tabs[index].pane.leaves().len() == 1 {
            self.close_tab(index, window, cx);
        } else if self.raise_float(index, cx) {
            // Its pane is in another window; closing the one in front here
            // would end somebody else's.
        } else {
            self.activate(index, window, cx);
            let handle = leaf.read(cx).focus_handle.clone();
            window.focus(&handle, cx);
            self.close_pane(window, cx);
        }
    }

    /// What the last frame of a chat's drag left to do, once it is over.
    pub(crate) fn finish_chat_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let lifted = self.chats.lifted.borrow_mut().take(); // 1205b:folders
        if lifted.is_some()
            && let Some(order) = self.chats.lift.take().order
        {
            self.arrange_chats(cx, |a| a.order = order);
        }
        // 1205b:folders: a folder taken out of the archive and let go of
        // anywhere but the archive comes back to the list.
        if let Some(key) = lifted.filter(|k| self.chats.arr.is_away(k, &self.workspace.to_string())) {
            self.unshelve_folder(&key, cx);
        }
        let Some(id) = self.chats.carried.borrow_mut().take() else {
            return;
        };
        let Some(zone) = self.chats.landing.take() else {
            return;
        };
        let Some(host) = self.tabs.get(self.active).map(|t| t.tree_id.get()) else {
            return;
        };
        let source = match self.chat_place(&id, cx) {
            Some((index, _)) => self.tabs[index].tree_id.get(),
            // Open in another workspace: opening it would only go there.
            None if self.chats.live.contains_key(&id) => return,
            None => {
                let before = self.tabs.len();
                self.open_chat(&id, window, cx);
                if self.tabs.len() == before {
                    return;
                }
                let opened = self.tabs[self.active].tree_id.get();
                self.activate_tree_tab(host, window, cx);
                opened
            }
        };
        self.merge_tab(source, zone, window, cx);
    }

    /// Where a chat held over the panes would go, lit up.
    pub(crate) fn chat_landing(&self, window: &Window, cx: &App) -> Option<AnyElement> {
        self.chats.landing.set(None);
        // The pointer is in the sidebar's own window, not over the panes.
        if self.panes.out() || !cx.has_active_drag() {
            return None;
        }
        let id = self.chats.carried.borrow().clone()?;
        let area = self.pane_area.get()?;
        let (zone, rect) = match self.chat_place(&id, cx) {
            Some((index, _)) => self.tab_landing_rect(self.tabs[index].tree_id.get(), window)?,
            None => self.fresh_landing(area, window)?,
        };
        self.chats.landing.set(Some(zone));
        let accent = cx.theme().drag_border;
        Some(
            div()
                .absolute()
                .left(rect.origin.x - area.origin.x)
                .top(rect.origin.y - area.origin.y)
                .w(rect.size.width)
                .h(rect.size.height)
                .rounded(px(6.))
                .border_2()
                .border_color(accent)
                .bg(accent.opacity(0.15))
                .into_any_element(),
        )
    }

    /// Where a chat that is not open yet would land. Its pane does not exist
    /// to be tried out, so the highlight is half of what it splits.
    fn fresh_landing(
        &self,
        area: Bounds<Pixels>,
        window: &Window,
    ) -> Option<(DropZone<EntityId>, Bounds<Pixels>)> {
        if self.maximized.is_some() {
            return None;
        }
        let host = self.tabs.get(self.active)?;
        let leaves = host.pane.leaves();
        let bounds = pane_drag::leaf_bounds(&host.pane, area);
        let zone = pane_drag::tab_zone_at(area, &bounds, window.mouse_position())?;
        let (within, dir) = match zone {
            DropZone::Edge(dir) => (area, dir),
            DropZone::Side(i, dir) => (*bounds.get(i)?, dir),
            DropZone::Swap(i) => (*bounds.get(i)?, Dir::Right),
        };
        let pinned = zone.map(|i| leaves.get(i).map(|l| l.entity_id()))?;
        Some((pinned, half(within, dir)))
    }
}

/// 1205c:side: the sidebar's own face, or nothing to keep the chrome's.
pub(crate) fn sidebar_family(cx: &App) -> Option<SharedString> {
    cx.global::<Config>()
        .sidebar_font_family
        .clone()
        .filter(|f| !f.trim().is_empty())
        .map(SharedString::from)
}

/// The fill of the row in front. Solid: gpui adds up the alpha of fills that
/// overlap, so a tint over glass comes out grey.
pub(crate) fn selected(cx: &App) -> Hsla {
    cx.theme()
        .background
        .alpha(1.)
        .blend(cx.theme().drag_border.opacity(0.14))
}

/// The foreground at `strength` over the sidebar, solid for the same reason.
pub(crate) fn ink_on_glass(strength: f32, cx: &App) -> Hsla {
    cx.theme()
        .background
        .alpha(1.)
        .blend(cx.theme().foreground.opacity(strength))
}

fn half(b: Bounds<Pixels>, dir: Dir) -> Bounds<Pixels> {
    let mut out = b;
    match dir {
        Dir::Left => out.size.width = b.size.width / 2.,
        Dir::Right => {
            out.size.width = b.size.width / 2.;
            out.origin.x += out.size.width;
        }
        Dir::Up => out.size.height = b.size.height / 2.,
        Dir::Down => {
            out.size.height = b.size.height / 2.;
            out.origin.y += out.size.height;
        }
    }
    out
}

fn item(
    label: impl Into<SharedString>,
    app: &WeakEntity<Tty7App>,
    act: impl Fn(&mut Tty7App, &mut Window, &mut Context<Tty7App>) + 'static,
) -> PopupMenuItem {
    let app = app.clone();
    PopupMenuItem::new(label.into()).on_click(move |_, window, cx| {
        let _ = app.update(cx, |this, cx| act(this, window, cx));
    })
}

/// The workspaces, in the order their hotkeys count them.
pub(crate) fn named_spaces(cx: &App) -> Vec<(WorkspaceId, SharedString)> {
    crate::ui::windows::menu_order(cx)
        .into_iter()
        .map(|(id, _)| {
            let name = crate::ui::machine_mirror::display_name_for(cx, id);
            (id, name.unwrap_or_else(|| "nvkv".to_string()).into())
        })
        .collect()
}

/// The chat rows a folder draws, with how deep each is nested.
struct Folder {
    key: String,
    rows: Vec<(usize, usize)>,
    /// How many chats sit under each row, by index in `Chats::list`.
    kids: HashMap<usize, usize>,
    /// 1205b:folders: drawn in the archive, with how many chats it holds.
    count: Option<usize>,
}

impl Tty7App {
    /// The selection's run to the chat in front, and whether it is still on
    /// its way: not on a workspace switch, where the rows themselves change.
    fn chat_glide(&self, front: Option<&str>, cx: &Context<Self>) -> (motion::Glide, bool) {
        let laid = self.chats.laid.borrow();
        let glide = motion::glide(cx.entity_id(), front, |id| {
            laid.rows.get(id).map(|b| b.origin.y.as_f32())
        });
        let gliding = motion::on()
            && glide.n > 0
            && glide.from != 0.
            && !self.panes.moved_house()
            && glide.start.elapsed() < motion::slow(motion::CHAT)
            && motion::space(cx.entity_id(), self.space_index(cx)).start.elapsed()
                > motion::slow(motion::LIST);
        (glide, gliding)
    }

    /// This window's workspace among the pills, for the way a switch runs.
    pub(crate) fn space_index(&self, cx: &App) -> usize {
        crate::ui::windows::menu_order(cx)
            .iter()
            .position(|(id, _)| *id == self.workspace)
            .unwrap_or(0)
    }

    fn chat_folders(&self, cx: &App) -> Vec<Folder> {
        let c = &self.chats;
        let space = self.workspace.to_string();
        let (mut by_folder, _) = c.by_folder(&space); // 1205b:folders
        let open: HashSet<u64> = self
            .tabs
            .iter()
            .flat_map(|t| t.pane.terminals())
            .map(|l| l.read(cx).pane_id)
            .collect();
        let spaces: HashSet<String> = crate::core::session::WorkspaceStore::all(cx)
            .numbered()
            .map(|w| w.id.to_string())
            .collect();
        c.folders()
            .into_iter()
            // 1205b:folders: one in the archive here shows only with the chats
            // brought back from it one by one.
            .filter(|key| !c.arr.is_away(key, &space) || by_folder.contains_key(key))
            .filter(|key| {
                // A chat open here has to be in
                // reach whatever workspace its folder is kept in.
                in_space(c.arr.spaces.get(key), &space, &spaces)
                    || by_folder.get(key).is_some_and(|rows| {
                        // 1205b:auto: a subchat's tab here does not pull its folder in.
                        rows.iter().filter(|&&i| !c.is_sub(&c.list[i].session.id)).any(|&i| {
                            c.live
                                .get(&c.list[i].session.id)
                                .and_then(|l| l.pane)
                                .is_some_and(|p| open.contains(&p))
                        })
                    })
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|key| {
                let members = by_folder.remove(&key).unwrap_or_default();
                c.folder(key, members, None)
            })
            .collect()
    }

    /// The chats list.
    pub(crate) fn chats_section(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let front = self.front_chat(window, cx);
        if proto(cx) && matches!(self.shown_screen(), crate::ui::screen::Screen::Stats) {
            return self.stats_period_list(cx); // 1205d:app — на экране статистики в сайдбаре периоды
        }
        if proto(cx) {
            // 1205d:app
            let app = cx.entity().downgrade();
            return self.day_list(front.as_deref(), &app, window, cx);
        }
        let mut folders = self.chat_folders(cx);
        let dragging = cx.has_active_drag();
        let lifted = self.chats.lifted.borrow().clone().filter(|_| dragging);
        let laid = self.chats.laid.take();
        let pointer = window.mouse_position();
        if let Some(name) = &lifted {
            self.make_room(&mut folders, name, &laid, pointer.y.as_f32());
        }
        // The folder a chat in the air would go to: the one under it, or else
        // the one it is from.
        let carried = self
            .chats
            .carried
            .borrow()
            .clone()
            .filter(|_| dragging)
            .map(|id| {
                let over = laid
                    .boxes
                    .iter()
                    .find(|(_, b)| b.contains(&pointer))
                    .map(|(key, _)| key.clone());
                (id, over)
            });

        let c = &self.chats;
        let calling = c
            .list
            .iter()
            .map(|chat| chat.session.id.as_str())
            .filter(|id| !c.archived(id))
            .filter(|id| {
                c.live.get(*id).is_some_and(|l| l.status == ChatStatus::Waiting)
                    || c.unread.contains(*id)
            })
            .count();
        let head = self.head_calling(
            "Чаты",
            calling,
            "chats-new",
            "Новая папка",
            cx.listener(|this, _, window, cx| this.new_folder(window, cx)),
            cx,
        );
        let app = cx.entity().downgrade();
        let top = self.chats.laid.clone();
        let mut list = v_flex()
            .relative()
            .w_full()
            .gap(px(FOLDER_GAP))
            .child(
                gpui::canvas(
                    move |b, _, _| {
                        let mut l = top.borrow_mut();
                        l.top = b.origin.y.as_f32() + HEADER + FOLDER_GAP;
                        l.origin = b.origin;
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(head);
        let (glide, gliding) = self.chat_glide(front.as_deref(), cx);
        let laid = self.chats.laid.borrow();
        let to = glide.to.as_deref().and_then(|id| laid.rows.get(id)).copied();
        if let Some(b) = to.filter(|_| gliding) {
            let (x, y) = ((b.origin.x - laid.origin.x).as_f32(), (b.origin.y - laid.origin.y).as_f32());
            list = list.child(
                div()
                    .absolute()
                    .left(px(x))
                    .w(b.size.width)
                    .h(b.size.height)
                    .rounded(ROW_RADIUS)
                    .bg(selected(cx))
                    .with_animation(
                        ("chat-glider", glide.n),
                        Animation::new(motion::slow(motion::CHAT)),
                        move |el, t| {
                            el.top(px(y + glide.offset(t))).opacity(if t < 1. { 1. } else { 0. })
                        },
                    ),
            );
        }
        drop(laid);
        for index in self.nameless_chats(cx) {
            list = list.child(self.nameless_row(index, cx));
        }
        for folder in folders {
            list = list.child(self.chat_folder(
                folder,
                front.as_deref(),
                lifted.as_deref(),
                carried.as_ref(),
                &app,
                window,
                cx,
            ));
        }
        list = list.child(self.archive(front.as_deref(), lifted.as_deref(), &app, window, cx)); // 1205b:folders
        // Another workspace's folders come in from the side it lies on.
        let mv = motion::space(cx.entity_id(), self.space_index(cx));
        // A list drawn anew later (the sidebar shown again) does not replay it.
        let still = !motion::on()
            || mv.n == 0
            || self.panes.moved_house()
            || mv.start.elapsed() > motion::slow(motion::LIST);
        let list = list.with_animation(
            ("chats-of", mv.n),
            Animation::new(motion::slow(motion::LIST)),
            move |el, t| {
                let t = if still { 1. } else { motion::out_cubic(t) };
                el.left(px(mv.dir * motion::LIST_SHIFT * (1. - t)))
                    .opacity(motion::LIST_FROM + (1. - motion::LIST_FROM) * t)
            },
        );
        list.into_any_element()
    }

    pub(crate) fn section_head(
        &self,
        title: &'static str,
        id: &'static str,
        tip: &'static str,
        on_add: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
        cx: &App,
    ) -> AnyElement {
        self.head_calling(title, 0, id, tip, on_add, cx)
    }

    /// A section head with how many of its chats wait on you, in the accent.
    fn head_calling(
        &self,
        title: &'static str,
        calling: usize,
        id: &'static str,
        tip: &'static str,
        on_add: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
        cx: &App,
    ) -> AnyElement {
        h_flex()
            .w_full()
            .h(px(HEADER))
            .px_2()
            .gap(px(6.))
            .items_center()
            .text_size(px(SMALL))
            .font_weight(FontWeight(kit::W_STRONG))
            .text_color(cx.theme().foreground.opacity(kit::INK_QUIET))
            .child(title)
            .children((calling > 0).then(|| {
                div()
                    .id("chats-calling")
                    .text_color(cx.theme().drag_border)
                    .font_features(gpui::FontFeatures(std::sync::Arc::new(vec![(
                        "tnum".to_string(),
                        1,
                    )])))
                    .tooltip(|window, cx| {
                        Tooltip::new("Ждут ответа или с непрочитанным итогом").build(window, cx)
                    })
                    .child(calling.to_string())
            }))
            .child(div().flex_1())
            .child(
                Button::new(id)
                    .icon(IconName::Plus)
                    .ghost()
                    .xsmall()
                    .accessible_label(tip)
                    .tooltip(tip)
                    .on_click(on_add),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn chat_folder(
        &self,
        folder: Folder,
        front: Option<&str>,
        lifted: Option<&str>,
        carried: Option<&(String, Option<String>)>,
        app: &WeakEntity<Self>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Folder { key, mut rows, kids, count } = folder;
        let up = lifted == Some(key.as_str());
        // A chat in the air is not in the list: the room it would take is.
        let mut slot = None;
        if let Some((id, over)) = carried {
            let at = rows
                .iter()
                .position(|&(i, _)| self.chats.list[i].session.id == *id);
            if let Some(at) = at {
                rows.remove(at);
            }
            slot = match over {
                Some(over) => (*over == key).then(|| at.unwrap_or(0)),
                None => at,
            };
        }
        let open = !self.chats.arr.folded.contains(&key) && !up;
        let (generation, was) = {
            let mut drawn = self.chats.drawn.borrow_mut();
            let entry = drawn.entry(key.clone()).or_insert((open, 0));
            if entry.0 != open {
                *entry = (open, entry.1 + 1);
            }
            (entry.1, entry.0)
        };
        debug_assert_eq!(was, open);

        let subs: usize = rows
            .iter()
            .filter_map(|&(i, _)| self.chats.subs.get(&self.chats.list[i].session.id))
            .map(Vec::len)
            .sum();
        let height = (rows.len() + subs + usize::from(slot.is_some())) as f32 * (ROW + 1.);
        let still = crate::ui::glass::reduce_motion() || self.panes.moved_house();
        // A folder that was shut all along has nothing to animate from.
        let body = (open || generation > 0).then(|| {
            let mut children: Vec<AnyElement> = rows
                .iter()
                .enumerate()
                .map(|(at, &(i, depth))| {
                    let after = &rows[at + 1..];
                    let last = !after
                        .iter()
                        .take_while(|r| r.1 >= depth)
                        .any(|r| r.1 == depth);
                    let nests = after.first().is_some_and(|r| r.1 > depth);
                    let under = kids.get(&i).copied().unwrap_or(0);
                    // The first chat under another hangs from that one's mark,
                    // unless its subagents already carry the line down.
                    let first = at > 0
                        && rows[at - 1].1 < depth
                        && !self
                            .chats
                            .subs
                            .contains_key(&self.chats.list[rows[at - 1].0].session.id);
                    let row = self.chat_row(i, depth, last, first, under, front, app, window, cx);
                    let subs = self.chats.subs.get(&self.chats.list[i].session.id);
                    let Some(subs) = subs else {
                        return row;
                    };
                    let end = subs.len() - 1;
                    v_flex()
                        .w_full()
                        .flex_shrink_0()
                        .gap(px(1.))
                        .child(row)
                        .children(
                            subs.iter()
                                .enumerate()
                                .map(|(n, sub)| {
                                    self.sub_row(sub, depth, n == 0, n == end && !nests, cx)
                                }),
                        )
                        .into_any_element()
                })
                .collect();
            if open && generation > 0 && !still {
                // One after another, as the folder opens.
                children = children
                    .into_iter()
                    .enumerate()
                    .map(|(n, row)| {
                        let wait = 45. * n.min(8) as f32;
                        let all = wait + 260.;
                        div()
                            .w_full()
                            .flex_shrink_0()
                            .child(row)
                            .with_animation(
                                SharedString::from(format!("chat-in-{key}-{generation}-{n}")),
                                Animation::new(Duration::from_millis(all as u64)),
                                move |el, t| el.opacity(((t * all - wait) / 260.).clamp(0., 1.)),
                            )
                            .into_any_element()
                    })
                    .collect();
            }
            if let Some(at) = slot {
                children.insert(
                    at.min(children.len()),
                    div()
                        .w_full()
                        .h(px(ROW))
                        .flex_shrink_0()
                        .rounded(ROW_RADIUS)
                        .bg(ink_on_glass(0.06, cx))
                        .into_any_element(),
                );
            }
            let body = v_flex()
                .w_full()
                .flex_shrink_0()
                .overflow_hidden()
                .gap(px(1.))
                .children(children);
            if generation == 0 || (still && open) {
                return body.into_any_element();
            }
            if still {
                return div().into_any_element();
            }
            body.with_animation(
                SharedString::from(format!("chat-fold-{key}-{generation}")),
                Animation::new(Duration::from_millis(FOLD_MS)).with_easing(ease_out_quint()),
                move |el, t| {
                    let shown = if open { t } else { 1. - t };
                    el.h(px(height * shown)).opacity(shown)
                },
            )
            .into_any_element()
        });

        let title = self.chats.label(&key);
        let renaming = self
            .chats
            .rename
            .as_ref()
            .filter(|r| matches!(&r.what, Renamed::Folder(k) if *k == key))
            .map(|r| r.input.clone());
        let held = Held {
            title: title.clone(),
            folder: true,
            width: self.sidebar_row_px(window, cx),
            indent: 8.,
        };
        let header = h_flex()
            .id(SharedString::from(format!("chat-folder-{key}")))
            .w_full()
            .h(px(HEADER))
            .px_2()
            .gap_1p5()
            .items_center()
            .rounded(ROW_RADIUS)
            .text_size(px(kit::FOLDER_TEXT))
            .font_weight(FontWeight(kit::W_STRONG))
            .text_color(cx.theme().foreground.opacity(kit::INK_FOLDER))
            .cursor_pointer()
            .hover(|s| s.bg(ink_on_glass(kit::FILL_HOVER, cx)))
            .child(
                div().size(px(kit::CHEVRON)).flex_shrink_0().child(
                    Icon::new(IconName::ChevronRight)
                        .size(px(kit::CHEVRON))
                        .with_animation(
                            SharedString::from(format!("chat-chevron-{key}-{generation}")),
                            Animation::new(Duration::from_millis(FOLD_MS))
                                .with_easing(ease_out_quint()),
                            move |icon, t| {
                                let t = if generation == 0 || still { 1. } else { t };
                                let turn = if open { t } else { 1. - t };
                                icon.rotate(gpui::radians(turn * std::f32::consts::FRAC_PI_2))
                            },
                        ),
                ),
            )
            .child(match renaming {
                Some(input) => div()
                    .flex_1()
                    .child(Input::new(&input).appearance(false).xsmall())
                    .into_any_element(),
                None => div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(title.clone())
                    .into_any_element(),
            })
            // 1205b:folders: a folder in the archive says how many chats it holds.
            .children(count.map(|n| {
                div()
                    .text_size(px(SMALL))
                    .font_weight(FontWeight(kit::W_ROW))
                    .text_color(cx.theme().foreground.opacity(kit::INK_QUIET))
                    .child(n.to_string())
            }))
            .child(new_chat_button(
                SharedString::from(format!("chat-folder-new-{key}")),
                Where {
                    folder: key.clone(),
                    parent: None,
                    cwd: rows
                        .first()
                        .and_then(|&(i, _)| self.chats.list[i].session.cwd.clone()),
                },
                app,
            ))
            .when(up, |s| s.opacity(0.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener({
                let key = key.clone();
                move |this, _, _, cx| {
                    this.arrange_chats(cx, |a| {
                        if !a.folded.remove(&key) {
                            a.folded.insert(key.clone());
                        }
                    })
                }
            }))
            .on_drag(
                DragFolder {
                    name: key.clone(),
                    held,
                },
                {
                    let lifted = self.chats.lifted.clone();
                    move |drag, _, _, cx| {
                        cx.stop_propagation();
                        *lifted.borrow_mut() = Some(drag.name.clone());
                        cx.new(|_| drag.held.clone())
                    }
                },
            )
            .context_menu({
                let app = app.clone();
                let key = key.clone();
                let custom = self.chats.arr.groups.contains(&key);
                let cwd = rows
                    .first()
                    .and_then(|&(i, _)| self.chats.list[i].session.cwd.clone());
                let away = count.is_some(); // 1205b:folders
                move |menu, window, cx| {
                    folder_menu(menu, &key, custom, away, cwd.clone(), &app, window, cx)
                }
            });

        let accent = cx.theme().drag_border;
        let zone = key.clone();
        let laid = self.chats.laid.clone();
        let slide = self.chats.lift.borrow().slides.get(&key).copied();
        let shut = !open;
        let room = ink_on_glass(0.06, cx);
        let folder = v_flex()
            .id(SharedString::from(format!("chat-folder-box-{key}")))
            .relative()
            .w_full()
            .rounded(ROW_RADIUS)
            .when(up, |s| s.bg(room))
            // An open folder shows the room it makes; a shut one can only light up.
            .when(shut, |s| {
                s.drag_over::<DragChat>(move |s, _, _, _| s.bg(accent.opacity(0.08)))
            })
            .on_drop(cx.listener(move |this, drag: &DragChat, _, cx| {
                this.file_chat(&drag.id, &zone, cx);
            }))
            .child(
                gpui::canvas(
                    {
                        let key = key.clone();
                        move |b, _, _| {
                            laid.borrow_mut().boxes.insert(key, b);
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(header)
            .children(body);
        match slide.filter(|_| lifted.is_some() && !still) {
            Some((from, n)) => folder
                .with_animation(
                    SharedString::from(format!("chat-slide-{key}-{n}")),
                    Animation::new(Duration::from_millis(FOLD_MS)).with_easing(ease_out_quint()),
                    move |el, t| el.top(px(from * (1. - t))),
                )
                .into_any_element(),
            None => folder.into_any_element(),
        }
    }

    /// Order the folders as letting go of `name` at `y` would, and note which
    /// have to slide there.
    fn make_room(&self, folders: &mut [Folder], name: &str, laid: &Laid, y: f32) {
        let height = |key: &str| match laid.boxes.get(key) {
            Some(b) if key != name => b.size.height.as_f32(),
            _ => HEADER,
        };
        let sizes: Vec<(String, f32)> = folders
            .iter()
            .map(|f| (f.key.clone(), height(&f.key)))
            .collect();
        let mut lift = self.chats.lift.borrow_mut();
        let order = carried_order(&sizes, name, y - laid.top, lift.at);
        folders.sort_by_key(|f| order.iter().position(|k| *k == f.key));
        lift.at = order.iter().position(|k| k == name);
        let mut start = 0.;
        for key in &order {
            if key != name
                && let Some(was) = lift.starts.insert(key.clone(), start)
                && (was - start).abs() > 0.5
            {
                let n = lift.slides.get(key).map_or(0, |s| s.1 + 1);
                lift.slides.insert(key.clone(), (was - start, n));
            }
            start += height(key) + FOLDER_GAP;
        }
        lift.order = Some(reseat(self.chats.folders(), &order));
    }

    fn sidebar_row_px(&self, window: &Window, cx: &App) -> f32 {
        self.sidebar_px(window, cx) - 2. * crate::ui::tab_sidebar::RAIL_INSET
    }

    /// A Claude that is up but has not started its chat, such as one asking
    /// whether to trust the folder.
    fn nameless_row(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let tab = self.tabs[index].tree_id.get();
        let at = move |this: &Self| this.tabs.iter().position(|t| t.tree_id.get() == tab);
        let sf = cx.global::<crate::ui::presets::Surfaces>().rail;
        let active = index == self.active;
        let badge = self.tab_badge(index);
        h_flex()
            .id(SharedString::from(format!("chat-nameless-{index}")))
            .group("chat-nameless")
            .w_full()
            .h(px(ROW))
            .px_2()
            .gap(px(7.))
            .items_center()
            .rounded(ROW_RADIUS)
            .text_sm()
            .cursor_pointer()
            .when(active, |s| s.bg(selected(cx)))
            .when(!active, |s| s.hover(|s| s.bg(gpui::rgb(sf.hover))))
            .tooltip(|window, cx| {
                Tooltip::new("Claude запущен, чат ещё не начат").build(window, cx)
            })
            .child(mark(CLIAgent::Claude, cx.theme().warning))
            .child(div().flex_1().min_w_0().truncate().child("Новый чат"))
            .children(badge.map(|n| crate::ui::hints::digit_cap(n, cx)))
            .when(badge.is_none(), |row| {
                row.child(
                    div()
                        .opacity(0.)
                        .group_hover("chat-nameless", |s| s.opacity(1.))
                        .child(
                            Button::new(SharedString::from(format!("chat-nameless-close-{index}")))
                                .icon(IconName::Close)
                                .ghost()
                                .xsmall()
                                .accessible_label("Закрыть чат")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    if let Some(i) = at(this) {
                                        this.close_tab(i, window, cx);
                                    }
                                })),
                        ),
                )
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                if let Some(i) = at(this) {
                    this.activate(i, window, cx);
                }
            }))
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn chat_row(
        &self,
        index: usize,
        depth: usize,
        last: bool,
        first: bool,
        under: usize,
        front: Option<&str>,
        app: &WeakEntity<Self>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = &self.chats;
        let chat = &c.list[index];
        let id = chat.session.id.clone();
        // A chat with subchats can fold them away under its own row.
        let shut = under > 0 && c.arr.folded_chats.contains(&id);
        let toggle = {
            let id = id.clone();
            move |this: &mut Tty7App,
                  _: &gpui::ClickEvent,
                  _: &mut Window,
                  cx: &mut Context<Tty7App>| {
                cx.stop_propagation();
                // Kept in chats.json, so the tree comes back as it was left.
                this.arrange_chats(cx, |a| {
                    if !a.folded_chats.remove(&id) {
                        a.folded_chats.insert(id.clone());
                    }
                });
            }
        };
        let (fold_arrow, fold_mark) = (cx.listener(toggle.clone()), cx.listener(toggle));
        let title = c.name(chat);
        let live = c.live.get(&id);
        let opening = c.opening.get(&id).map(|(at, _)| at.elapsed());
        let here = opening.is_some() || live.is_some_and(|l| l.pane.is_some());
        let place = self.chat_place(&id, cx).map(|(tab, _)| tab);
        let shown = place.is_some();
        let badge = place.and_then(|tab| self.tab_badge(tab));
        let elsewhere = live.is_some() && !here;
        // 1205d:app — новый вид: строка 52 px, значок типа, последняя фраза, время, точка.
        let proto = proto(cx);
        let orch = proto && c.is_orch(&id);
        let violet: Hsla = kit::orch(cx); // 1215:grey
        let row_h = if proto { kit::ROW_TALL } else { ROW };
        let radius = if proto { px(kit::ROW_TALL_RADIUS) } else { ROW_RADIUS };
        let bx = if proto { kit::ROW_ICON_BOX } else { MARK };
        let active = match &self.screen {
            Screen::Chat(s) | Screen::Orch(s) if proto => *s == id,
            _ => front == Some(id.as_str()),
        };
        let muted = cx.theme().muted_foreground;
        let ink = cx.theme().foreground;
        let quiet = ink.opacity(kit::INK_QUIET);
        let watch = c.overseer.as_ref(); // 1205c:side
        // What the chat itself filed away, and how far the graph under it has
        // come: both off files the terminal does not read for anything else.
        let sub = c.filed.get(&id).filter(|_| depth > 0);
        let card = sub.and_then(|f| f.card.as_ref());
        let graph = graph_under(&c.filed, &c.progress, &id);
        let status = live.map(|l| l.status);
        let stuck = status.is_none() && opening.is_some_and(|t| t > Duration::from_secs(3));
        // An ask is answered by the parent chat, not by a turn of this one: the
        // chat sits idle and would otherwise read as merely open.
        let asking = card.is_some_and(Card::asking) && !active;
        let unread = c.unread.contains(&id);
        let look = look(status, unread, asking, stuck);
        let word = match (look, status) {
            (Look::Waiting, Some(ChatStatus::Waiting)) => Some("ждёт ответа"),
            (Look::Waiting, _) if asking => Some("ждёт главного"),
            (Look::Waiting, _) => Some("не запустился, нужен ответ в окне"),
            (Look::Working, Some(ChatStatus::Shell)) => Some("фоновая команда"),
            (Look::Working, _) => Some("работает"),
            (Look::Unread, _) => Some("есть ответ"),
            (Look::Open, _) => Some("открыт"),
            (Look::Closed, _) => None,
        };
        let accent = crate::ui::theme::needs_you(cx);
        let dot = match look {
            Look::Waiting => Some(accent),
            Look::Unread | Look::Working => Some(cx.theme().drag_border),
            Look::Open | Look::Closed => Some(ink.opacity(kit::INK_IDLE)),
        };
        // 1205:o7: on battery or hidden, no frame-by-frame animation either.
        let still = crate::ui::glass::reduce_motion()
            || self.panes.moved_house()
            || !crate::ui::power::now().animate;
        let waiting = look == Look::Waiting;
        // The ring plays only in the 420 ms after a turn ends, so a rebuilt
        // or scrolled row does not replay it; the turn number keys it.
        let ring = c
            .rang
            .get(&id)
            .filter(|(_, at)| !still && at.elapsed() < Duration::from_millis(RING_MS))
            .zip(dot.or(Some(accent)));
        let dot_el = div()
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .size(px(bx))
            // Whose chat it is; what it is doing is in the mark's colour. One
            // waiting on you trades the mark for a solid dot of the same box.
            .when(!waiting && !proto, |s| {
                s.child(mark(chat.session.agent, dot.unwrap_or(muted.opacity(0.6))))
            })
            .when(!waiting && proto, |s| {
                // 1205d:app: what the row is, in the colour of what it does.
                let tint = match look {
                    _ if orch => violet,
                    Look::Open | Look::Closed => ink.opacity(kit::INK_T2),
                    _ => dot.unwrap_or(muted),
                };
                s.child(kind_icon(chat.session.agent, orch, tint))
            })
            .when(waiting, |s| s.child(div().size(px(8.)).rounded_full().bg(accent)))
            .when_some(ring, |s, (&(n, _), dot)| {
                s.child(
                    div()
                        .absolute()
                        .size(px(7.))
                        .rounded_full()
                        .border_1()
                        .border_color(dot)
                        .with_animation(
                            SharedString::from(format!("ring-{id}-{n}")),
                            Animation::new(Duration::from_millis(RING_MS))
                                .with_easing(ease_out_quint()),
                            move |el, t| {
                                let d = 7. + 12. * t;
                                el.size(px(d))
                                    .left(px((bx - d) / 2.))
                                    .top(px((bx - d) / 2.))
                                    .opacity(0.6 * (1. - t))
                            },
                        ),
                )
            });
        // The mark folds the subchats too; the row itself still opens the chat.
        let dot_el = dot_el.id(SharedString::from(format!("chat-mark-{id}")));
        let dot_el = if under > 0 {
            dot_el
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(fold_mark)
        } else {
            dot_el
        };
        // A few breaths, then still: every frame of it redraws the window,
        // and a chat can wait for hours.
        let dot_el = match (look, still) {
            (Look::Waiting, false) => dot_el
                .with_animation(
                    "waiting-breath",
                    Animation::new(Duration::from_millis(1800 * 5)),
                    |el, t| el.opacity(breath((t * 5. + 0.5).fract())),
                )
                .into_any_element(),
            // At work: one slow, even breath on the clock above; deeper than
            // the waiting dot's, a grey mark at 0.55 hardly moves.
            (Look::Working, false) => {
                BREATH_SEEN.touch();
                dot_el.opacity(breath_now()).into_any_element()
            }
            (Look::Working, true) => dot_el.opacity(0.8).into_any_element(),
            _ => dot_el.into_any_element(),
        };
        let renaming = c
            .rename
            .as_ref()
            .filter(|r| matches!(&r.what, Renamed::Chat(k) if *k == id))
            .map(|r| r.input.clone());
        // 1205d:app: the second line: what it is doing now, else the last it said;
        // an orchestrator leads with how many subchats it runs.
        let kids = match orch {
            true => {
                let mut k: HashSet<&str> = c.filed.iter().filter(|(k, f)| f.parent == id && !c.archived(k)).map(|(k, _)| k.as_str()).collect();
                k.extend(c.arr.parents.iter().filter(|(k, p)| **p == id && !c.archived(k)).map(|(k, _)| k.as_str()));
                k.len()
            }
            false => 0,
        };
        let done = c.filed.get(&id).and_then(|f| f.card.as_ref()).is_some_and(|k| k.stage == "done");
        let state = match look {
            Look::Waiting | Look::Working => word.clone().map(|w| w.to_string()),
            _ if done => Some("сдал".to_string()),
            Look::Unread => Some("есть ответ".to_string()),
            _ => None,
        };
        let state_ink = match look {
            Look::Waiting => accent,
            Look::Working | Look::Unread => ink.opacity(kit::INK_T2),
            _ => quiet,
        };
        let sub_line = match (proto, state) {
            (false, _) => String::new(),
            (_, Some(s)) if kids > 0 => format!("{} · {s}", subchats(kids)),
            (_, Some(s)) => s,
            _ if kids > 0 => subchats(kids),
            _ => c
                .said
                .get(&id)
                .cloned()
                .or_else(|| c.filed.get(&id).and_then(|f| f.card.as_ref()).map(|k| k.last.clone()))
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    let dir = chat.session.cwd.as_ref()?.file_name()?;
                    Some(dir.to_string_lossy().into_owned())
                })
                .unwrap_or_default(),
        };
        let label = match renaming {
            Some(input) => Input::new(&input)
                .appearance(false)
                .xsmall()
                .into_any_element(),
            None => v_flex()
                .w_full()
                .child(
                    div()
                        .w_full()
                        .truncate()
                        .when(proto, |s| s.font_weight(FontWeight::MEDIUM))
                        .when(active, |s| s.font_weight(FontWeight(kit::W_ACTIVE)))
                        .when(look == Look::Unread, |s| s.font_weight(FontWeight(kit::W_STRONG)))
                        .child(title.clone()),
                )
                .when(proto, |s| {
                    s.child(
                        div()
                            .w_full()
                            .truncate()
                            .text_size(px(kit::TEXT_SUB))
                            .line_height(px(16.))
                            .font_weight(FontWeight(kit::W_ROW))
                            .text_color(state_ink)
                            .child(sub_line),
                    )
                })
                .into_any_element(),
        };
        let indent = kit::ROW_PAD + kit::FOLDER_INDENT + 14. * depth.min(4) as f32;
        let held = Held {
            title: title.clone(),
            folder: false,
            width: self.sidebar_row_px(window, cx),
            indent,
        };
        let worked = sub.and(c.turns.get(&id)).and_then(|(from, _)| {
            (look == Look::Working).then(|| from.elapsed().as_secs())
        });
        let finished = sub.is_some()
            && matches!(look, Look::Open | Look::Unread | Look::Closed)
            && (card.is_some_and(|k| k.stage == "done") || c.rang.contains_key(&id));
        let meta = row_meta(waiting, graph.map(|(_, p)| (p.done, p.total)), worked, finished);
        let word = match (word, worked) {
            (Some("работает"), Some(s)) => Some(SharedString::from(format!("работает уже {}", took(s)))),
            (Some("работает"), None) => Some(SharedString::from(
                eta_word(&id, crate::core::config::unix_now() as u64).unwrap_or_else(|| "работает".into()),
            )),
            (w, _) => w.map(SharedString::from),
        };
        let node = sub.is_some_and(|f| f.run.is_some());
        let lit = cx.theme().drag_border.opacity(0.18);
        let hovered = c.hovered.as_deref() == Some(id.as_str());
        let whose = match chat.session.agent {
            CLIAgent::Pi => "pi",
            _ => "Claude",
        };
        // The tooltip carries the whole card: the last word, the graph, its
        // price. The row itself only has room for the short of it.
        let tip = SharedString::from(
            [
                Some(title.clone().into()),
                Some(SharedString::from(whose)),
                word,
                watch
                    .and_then(|o| o.chats.get(&id))
                    .filter(|w| w.prio == "main")
                    .map(|_| SharedString::from("главный")),
                (elsewhere && !node).then(|| SharedString::from("открыт в другом окне")),
                card.map(|k| k.last.clone())
                    .filter(|s| !s.is_empty())
                    .map(SharedString::from),
            ]
            .into_iter()
            .flatten()
            .chain(graph_details(graph))
            .collect::<Vec<_>>()
            .join(" · "),
        );
        h_flex()
            .id(SharedString::from(format!("chat-row-{id}")))
            .role(gpui::Role::Tab)
            .aria_label(tip.clone())
            .aria_selected(active)
            .relative()
            .w_full()
            .h(px(row_h))
            .flex_shrink_0()
            .items_center()
            .gap(px(kit::ROW_PAD))
            .pl(px(if proto { kit::ROW_PAD } else { indent }))
            .pr(px(kit::ROW_PAD))
            .rounded(radius)
            .text_size(px(kit::TEXT_BODY))
            .font_weight(FontWeight(kit::W_ROW))
            .cursor_pointer()
            .when(active, |s| {
                // While the selection glides over the list, the row's own
                // fill waits for it; both swap on the same last frame.
                let (glide, gliding) = self.chat_glide(front, cx);
                // 1205d:app: the day list has no glider to wait for.
                let gliding = gliding && !proto;
                // 1205d:app: the day list's selection is a tint with a hairline ring, violet for an orchestrator.
                let tone = if orch { violet } else { cx.theme().drag_border };
                let fill = if proto && orch {
                    cx.theme().background.alpha(1.).blend(violet.opacity(0.14))
                } else {
                    selected(cx)
                };
                s.text_color(ink).child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded(radius)
                        .bg(fill)
                        .when(proto, |s| s.border_1().border_color(tone.opacity(0.18)))
                        .with_animation(
                            ("chat-selection", glide.n),
                            Animation::new(motion::slow(motion::CHAT)),
                            move |el, t| el.opacity(if gliding && t < 1. { 0. } else { 1. }),
                        ),
                )
            })
            .child({
                let laid = self.chats.laid.clone();
                let id = id.clone();
                gpui::canvas(
                    move |b, _, _| {
                        laid.borrow_mut().rows.insert(id, b);
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full()
            })
            .when(!active, |s| {
                s.text_color(ink.opacity(if proto { kit::INK_T1 } else { kit::INK_ROW })) // 1205d:app
                    .hover(|s| s.bg(ink_on_glass(kit::FILL_HOVER, cx)))
            })
            // 1205d:app: a closed chat in the day list is still a whole row, not a faded one.
            .when(!here && !proto, |s| s.opacity(0.8))
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener({
                let id = id.clone();
                move |this, ev: &gpui::ClickEvent, window, cx| {
                    cx.stop_propagation();
                    if ev.click_count() >= 2 {
                        this.rename_in_sidebar(Renamed::Chat(id.clone()), window, cx);
                    } else if proto {
                        // 1205d:app: the chat opens in its own view; its terminal is a button there.
                        this.chats.unread.remove(&id);
                        // 1207: закрытая оркестрация открывается чатом, граф — кнопкой «Оркестрация» сверху
                        let to = if orch && !crate::ui::orch_graph::closed(&id) { Screen::Orch(id.clone()) } else { Screen::Chat(id.clone()) };
                        this.go_screen(to, window, cx); // 1205d:app: чат — в его терминал
                    } else {
                        this.open_chat(&id, window, cx);
                    }
                }
            }))
            .on_drag(
                DragChat {
                    id: id.clone(),
                    held,
                },
                {
                    let carried = c.carried.clone();
                    move |drag, _, _, cx| {
                        cx.stop_propagation();
                        *carried.borrow_mut() = Some(drag.id.clone());
                        cx.new(|_| drag.held.clone())
                    }
                },
            )
            .on_hover(cx.listener({
                let id = id.clone();
                move |this, over: &bool, _, cx| {
                    let at = &mut this.chats.hovered;
                    if *over {
                        *at = Some(id.clone());
                    } else if at.as_ref() == Some(&id) {
                        *at = None;
                    }
                    cx.notify();
                }
            }))
            .drag_over::<DragChat>(move |s, _, _, _| s.bg(lit))
            .on_drop(cx.listener({
                let id = id.clone();
                move |this, drag: &DragChat, window, cx| {
                    this.chats.carried.borrow_mut().take();
                    this.nest_chat(&drag.id, &id, window, cx);
                }
            }))
            .when(depth > 0, |row| {
                let line = muted.opacity(0.35);
                // Under the middle of the mark of the chat above.
                let x = indent - 14. + MARK / 2.;
                let up = hang(first);
                row.child(
                    div()
                        .absolute()
                        .left(px(x))
                        .top(px(-up))
                        .w(px(1.))
                        .h(px(if last { ROW / 2. } else { ROW } + up))
                        .bg(line),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(x))
                        .top(px(ROW / 2.))
                        .w(px(14. - MARK / 2. - 3.))
                        .h(px(1.))
                        .bg(line),
                )
            })
            // The mark comes first in every row, so the line of the subchats hangs
            // from it and the titles line up.
            .child(dot_el)
            .child(div().flex_1().min_w_0().child(label))
            // A chat with subchats folds them away by the arrow after its title.
            .when(under > 0, |row| {
                row.child(
                    div()
                        .id(SharedString::from(format!("chat-fold-{id}")))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(MARK))
                        .cursor_pointer()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(fold_arrow)
                        .child(
                            Icon::new(IconName::ChevronRight)
                                .size(px(10.))
                                .flex_shrink_0()
                                .text_color(muted)
                                .rotate(gpui::radians(if shut {
                                    0.
                                } else {
                                    std::f32::consts::FRAC_PI_2
                                })),
                        ),
                )
            })
            // Folded away: how many are waiting under this row.
            .children(shut.then(|| {
                div()
                    .flex_shrink_0()
                    .text_xs()
                    .text_color(muted)
                    .child(under.to_string())
            }))
            // 1205d:app: when it last spoke, and a dot while unread.
            .when(proto, |row| {
                let today = day_start(crate::core::config::unix_now() as i64);
                row.child(
                    v_flex()
                        .flex_shrink_0()
                        .h_full()
                        .pt(px(9.))
                        .gap(px(6.))
                        .items_end()
                        .text_size(px(SMALL))
                        .text_color(quiet)
                        .font_features(gpui::FontFeatures(std::sync::Arc::new(vec![("tnum".to_string(), 1)])))
                        .child(row_time(chat.session.updated as i64, today))
                        .when(unread, |s| {
                            s.child(
                                div()
                                    .size(px(kit::UNREAD_DOT))
                                    .rounded_full()
                                    .bg(if orch { violet } else { cx.theme().drag_border }),
                            )
                        }),
                )
            })
            // One word at the right edge; the tooltip tells the rest.
            .children(meta.filter(|_| !proto).map(|(text, calls)| {
                div()
                    .flex_shrink_0()
                    .text_size(px(SMALL))
                    .font_features(gpui::FontFeatures(std::sync::Arc::new(vec![(
                        "tnum".to_string(),
                        1,
                    )])))
                    .text_color(if calls { accent } else { quiet })
                    .when(calls, |s| s.font_weight(FontWeight(kit::W_STRONG)))
                    .child(text)
            }))
            // 1205c:side: the watcher's eye, or its quiet word for a chat under it.
            .when(watch.is_some_and(|o| o.id == id), |row| {
                let tip = SharedString::from(watch.map(Overseer::tip).unwrap_or_default());
                row.child(
                    div()
                        .id(SharedString::from(format!("chat-eye-{id}")))
                        .flex_shrink_0()
                        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                        .child(Icon::empty().path("icons/eye-watch.svg").size(px(kit::ICON_EYE)).text_color(quiet)),
                )
            })
            .children(
                watch
                    .and_then(|o| o.chats.get(&id))
                    .and_then(|w| chats_overseer::order_label(w.order.as_deref()))
                    .map(|(word, warn)| {
                        div()
                            .flex_shrink_0()
                            .text_size(px(SMALL))
                            .text_color(if warn { cx.theme().warning } else { quiet })
                            .child(word)
                    }),
            )
            .when(c.arr.pinned.contains(&id), |row| {
                row.child(
                    Icon::empty()
                        .path("icons/pin.svg")
                        .size(px(11.))
                        .text_color(muted),
                )
            })
            .children(badge.map(|n| crate::ui::hints::digit_cap(n, cx)))
            .when(badge.is_none(), |row| {
                row.child(
                    h_flex()
                        .flex_shrink_0()
                        // Always there, so an open menu keeps its button, but
                        // only a row under the pointer gives it room.
                        .when(!hovered, |s| s.absolute().right_2().opacity(0.))
                        .when(!node, |s| {
                            s.child(new_chat_button(
                                SharedString::from(format!("chat-new-{id}")),
                                Where {
                                    folder: c.group(chat),
                                    parent: Some(id.clone()),
                                    cwd: chat.session.cwd.clone(),
                                },
                                app,
                            ))
                        })
                        .when(shown, |s| {
                            let id = id.clone();
                            s.child(
                                Button::new(SharedString::from(format!("chat-close-{id}")))
                                    .icon(IconName::Close)
                                    .ghost()
                                    .xsmall()
                                    .accessible_label("Закрыть чат")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        cx.stop_propagation();
                                        this.close_chat(&id, window, cx);
                                    })),
                            )
                        }),
                )
            })
            .context_menu({
                let app = app.clone();
                move |menu, window, cx| chat_menu(menu, &id, &app, window, cx)
            })
            .into_any_element()
    }

    /// A subagent under its chat, hung on a line from the chat's dot.
    fn sub_row(
        &self,
        sub: &SubChat,
        depth: usize,
        first: bool,
        last: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let up = hang(first);
        let indent = 20. + 14. * depth.min(4) as f32;
        let sf = cx.global::<crate::ui::presets::Surfaces>().rail;
        let muted = cx.theme().muted_foreground;
        let line = muted.opacity(0.35);
        let dot = match sub.running {
            true => muted.opacity(if self.chats.blink { 0.9 } else { 0.35 }),
            false => cx.theme().success,
        };
        let end = match sub.running {
            true => crate::core::config::unix_now() as u64,
            false => sub.heard,
        };
        let spent = took(end.saturating_sub(sub.began));
        let mut told = format!("{} {spent}", if sub.running { "работает уже" } else { "работал" });
        if sub.tokens > 0 {
            told = format!("{told} · {} ток", tokens_short(sub.tokens as f32));
        }
        // The row says one thing: time while it runs, then that it is done.
        let edge = if sub.running { spent } else { "готово".to_string() };
        let tip = SharedString::from(
            [sub.title.as_str(), &sub.model, &told]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" · "),
        );
        let path = sub.path.clone();
        let title = sub.title.clone();
        h_flex()
            .id(SharedString::from(format!(
                "sub-row-{}",
                sub.path.display()
            )))
            .role(gpui::Role::Button)
            .aria_label(tip.clone())
            .relative()
            .w_full()
            .h(px(ROW))
            .flex_shrink_0()
            .items_center()
            .gap(px(7.))
            .pl(px(indent + 18.))
            .pr_2()
            .rounded(ROW_RADIUS)
            .text_sm()
            .text_color(gpui::rgb(sf.text_resting))
            .cursor_pointer()
            .hover(|s| s.bg(gpui::rgb(sf.hover)))
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.open_sub(&path, window, cx);
            }))
            .child(
                div()
                    .absolute()
                    .left(px(indent + MARK / 2.))
                    .top(px(-up))
                    .w(px(1.))
                    .h(px(if last { ROW / 2. } else { ROW } + up))
                    .bg(line),
            )
            .child(
                div()
                    .absolute()
                    .left(px(indent + MARK / 2.))
                    .top(px(ROW / 2.))
                    .w(px(16. - MARK / 2.))
                    .h(px(1.))
                    .bg(line),
            )
            .child(div().flex_shrink_0().size(px(6.)).rounded_full().bg(dot))
            .child(div().flex_1().min_w_0().truncate().child(title))
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(SMALL))
                    .text_color(muted)
                    .font_features(gpui::FontFeatures(std::sync::Arc::new(vec![(
                        "tnum".to_string(),
                        1,
                    )])))
                    .child(edge),
            )
            .into_any_element()
    }

    /// What a subagent says, followed in a tab of its own.
    fn open_sub(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let it = path.to_path_buf();
        if self.sent_home(window, cx, move |this, window, cx| {
            this.open_sub(&it, window, cx)
        }) {
            return;
        }
        let path = path.display().to_string().replace('\'', "'\\''");
        let Some(slot) = self.new_tab_slot(None, None, window, cx) else {
            return;
        };
        run_when_ready(&slot, format!("nvkv sub '{path}'"), cx);
    }

    // 1205b:folders: a folder put away whole lies here as a folder, with its
    // chats nested as in the list; chats put away one by one lie loose.
    fn archive(
        &self,
        front: Option<&str>,
        lifted: Option<&str>,
        app: &WeakEntity<Self>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = &self.chats;
        let members: Vec<&Chat> = c
            .list
            .iter()
            .filter(|chat| c.archive_row(&chat.session.id)) // 1205b:fix
            .collect();
        let space = self.workspace.to_string();
        let (shown, mut held) = c.by_folder(&space);
        // Only folders that still hold something here, or that never held
        // anything (made by hand): one whose chats are all gone or all brought
        // back would sit in the archive for good.
        let away: Vec<Folder> = c
            .folders()
            .into_iter()
            .filter(|key| c.arr.is_away(key, &space))
            .filter_map(|key| {
                let rows = held.remove(&key).unwrap_or_default();
                (!rows.is_empty() || !shown.contains_key(&key)).then(|| {
                    let n = rows.len();
                    c.folder(key, rows, Some(n))
                })
            })
            .collect();
        let chats = members.len() + away.iter().map(|f| f.count.unwrap_or(0)).sum::<usize>();
        // Something in the air has to see where the archive is.
        let taking =
            cx.has_active_drag() && (c.lifted.borrow().is_some() || c.carried.borrow().is_some());
        if members.is_empty() && away.is_empty() && !taking {
            return div().into_any_element();
        }
        let muted = cx.theme().muted_foreground;
        let lit = cx.theme().drag_border.opacity(0.14);
        let mut out = v_flex()
            .id("chat-archive-box")
            .w_full()
            .rounded(ROW_RADIUS)
            .drag_over::<DragFolder>(move |s, _, _, _| s.bg(lit))
            .drag_over::<DragChat>(move |s, _, _, _| s.bg(lit))
            .on_drop(cx.listener(|this, drag: &DragFolder, _, cx| {
                this.chats.lifted.borrow_mut().take();
                this.chats.lift.take();
                this.shelve_folder(&drag.name, cx);
            }))
            .on_drop(cx.listener(|this, drag: &DragChat, window, cx| {
                this.chats.carried.borrow_mut().take();
                this.archive_chat(&drag.id, window, cx);
            }))
            .child(
                h_flex()
                    .id("chat-archive")
                    .w_full()
                    .h(px(HEADER))
                    .px_2()
                    .gap_1p5()
                    .items_center()
                    .text_sm()
                    .text_color(muted)
                    .cursor_pointer()
                    .child(
                        Icon::new(if c.show_archive {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        })
                        .size(px(12.)),
                    )
                    .child(div().flex_1().child("Архив"))
                    .child(div().text_xs().child(chats.to_string()))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.chats.show_archive = !this.chats.show_archive;
                        cx.notify();
                    }))
                    .context_menu({
                        let app = app.clone();
                        move |menu, _, _| {
                            menu.item(item(
                                "Очистить архив: чаты в Корзину",
                                &app,
                                |this, window, cx| this.empty_archive(window, cx),
                            ))
                        }
                    }),
            );
        if c.show_archive {
            for folder in away {
                out = out.child(self.chat_folder(folder, front, lifted, None, app, window, cx));
            }
            for chat in members {
                let id = chat.session.id.clone();
                let stray = c.stray(&id); // 1205b:fix: nowhere to come back to
                let menu_app = app.clone();
                out = out.child(
                    h_flex()
                        .id(SharedString::from(format!("chat-archived-{id}")))
                        .w_full()
                        .h(px(ROW))
                        .pl(px(20.))
                        .pr_2()
                        .items_center()
                        .text_sm()
                        .text_color(muted)
                        .child(div().w_full().truncate().child(c.name(chat)))
                        .context_menu(move |menu, _, _| {
                            let (back, gone) = (id.clone(), id.clone());
                            let menu = if stray { menu } else { menu.item(item(
                                "Вернуть из архива",
                                &menu_app,
                                move |this, _, cx| this.bring_back_chat(&back, cx),
                            )) };
                            menu.item(item(
                                "Удалить в Корзину",
                                &menu_app,
                                move |this, window, cx| this.trash_chat(&gone, window, cx),
                            ))
                        }),
                );
            }
        }
        out.into_any_element()
    }

    /// Put a folder in this workspace's archive. The others keep it.
    fn shelve_folder(&mut self, key: &str, cx: &mut Context<Self>) {
        let space = self.workspace.to_string();
        // 1205b:folders: the chats brought back from it go with it.
        let c = &self.chats;
        let chats: Vec<String> = c
            .list
            .iter()
            .filter(|chat| c.group(chat) == key)
            .map(|chat| chat.session.id.clone())
            .collect();
        self.arrange_chats(cx, |a| a.shelve(key, &space, &chats));
    }

    // 1205b:folders
    /// The whole folder back in this workspace's list.
    fn unshelve_folder(&mut self, key: &str, cx: &mut Context<Self>) {
        let space = self.workspace.to_string();
        self.arrange_chats(cx, |a| a.unshelve(key, &space));
    }

    // 1205b:folders
    /// One chat of a folder in the archive back in this workspace's list.
    /// Into its folder here, even one still away.
    fn bring_back_chat(&mut self, id: &str, cx: &mut Context<Self>) {
        let space = self.workspace.to_string();
        let key = self.chats.chat(id).map(|chat| self.chats.group(chat));
        self.arrange_chats(cx, |a| match key {
            Some(key) => a.bring_back(id, &key, &space),
            None => a.unarchive(id, &space),
        });
    }

    /// Put a folder in one workspace, or in all of them.
    pub(crate) fn keep_folder_in(
        &mut self,
        key: &str,
        space: Option<WorkspaceId>,
        cx: &mut Context<Self>,
    ) {
        self.arrange_chats(cx, |a| match space {
            Some(id) => {
                a.spaces.insert(key.to_string(), id.to_string());
                a.unshelve(key, &id.to_string()); // 1205b:folders: kept there is shown there
            }
            None => {
                a.spaces.insert(key.to_string(), String::new());
            }
        });
    }

    /// A folder let go of over a workspace goes there, and keeps its place.
    pub(crate) fn drop_folder_in(
        &mut self,
        drag: &DragFolder,
        space: WorkspaceId,
        cx: &mut Context<Self>,
    ) {
        self.chats.lifted.borrow_mut().take();
        self.chats.lift.take();
        self.keep_folder_in(&drag.name, Some(space), cx);
    }

    /// How many chats in `space` wait on you: the count beside its dot.
    pub(crate) fn space_waiting(&self, space: WorkspaceId, cx: &App) -> usize {
        let Some(panes) = crate::core::session::WorkspaceStore::all(cx)
            .get(space)
            .and_then(|entry| crate::ui::machine_mirror::pane_ids(cx, entry))
        else {
            return 0;
        };
        self.chats
            .live
            .iter()
            .filter(|(id, l)| {
                l.pane.is_some_and(|p| panes.contains(&p))
                    && (l.status == ChatStatus::Waiting || self.chats.unread.contains(*id))
            })
            .count()
    }

    fn file_chat(&mut self, id: &str, folder: &str, cx: &mut Context<Self>) {
        let Some(cwd) = self.chats.chat(id).map(|c| c.session.cwd.clone()) else {
            return;
        };
        let home = self.chats.home.clone();
        let nested = self.chats.parent(id).is_some();
        let under = self.chats.under(id);
        self.arrange_chats(cx, |a| {
            a.move_chat(id, cwd.as_deref(), &home, folder);
            if nested {
                a.parents.insert(id.to_string(), String::new());
            }
            for (id, cwd) in under {
                a.move_chat(&id, cwd.as_deref(), &home, folder);
            }
        });
    }

    /// Put a chat, with all that is under it, under another.
    fn nest_chat(&mut self, id: &str, to: &str, window: &mut Window, cx: &mut Context<Self>) {
        if id == to {
            return;
        }
        if self.chats.above(to).iter().any(|a| a == id) {
            window.push_notification("Нельзя вложить чат в его же подчат", cx);
            return;
        }
        let Some(folder) = self.chats.chat(to).map(|c| self.chats.group(c)) else {
            return;
        };
        self.file_chat(id, &folder, cx);
        self.arrange_chats(cx, |a| {
            a.parents.insert(id.to_string(), to.to_string());
            // A chat dropped into a folded group is shown, not swallowed by it.
            a.folded_chats.remove(to);
        });
    }

    fn new_chat(
        &mut self,
        agent: CLIAgent,
        at: &Where,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut launch = agent.launch_command(&cx.global::<Config>().agent_launch);
        // As in `open_chat`: no launcher, no Claude.
        let program = launch_program(&launch).unwrap_or_default();
        if program.starts_with('/') && !std::path::Path::new(&program).is_file() {
            window.push_notification(format!("Нет {program}: не запускаю"), cx);
            return;
        }
        let home = self.chats.home.clone();
        let cwd = at.cwd.clone().filter(|d| d.is_dir()).unwrap_or(home.clone());
        let Some(slot) = self.new_tab_slot(Some(cwd.clone()), None, window, cx) else {
            return;
        };
        // The id is ours, so the chat is in its place from the start.
        let id = uuid::Uuid::new_v4().to_string();
        self.arrange_chats(cx, |a| {
            a.move_chat(&id, Some(&cwd), &home, &at.folder);
            if let Some(parent) = &at.parent {
                a.parents.insert(id.clone(), parent.clone());
                // A new subchat opens its parent's group rather than hiding in it.
                a.folded_chats.remove(parent);
            }
            a.folded.remove(&at.folder);
        });
        if agent == CLIAgent::Pi {
            // Its extension lists it before the first message.
            launch = format!("NVKV_CHAT={id} {launch}");
        }
        run_when_ready(&slot, format!("{launch} --session-id {id}"), cx);
    }

    fn archive_chat(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let it = id.to_string();
        if self.sent_home(window, cx, move |this, window, cx| {
            this.archive_chat(&it, window, cx)
        }) {
            return;
        }
        let at_work = self.chat_place(id, cx).is_some()
            && self
                .chats
                .live
                .get(id)
                .is_some_and(|l| matches!(l.status, ChatStatus::Busy | ChatStatus::Shell));
        let space = self.workspace.to_string();
        self.arrange_chats(cx, |a| a.archive(id, &space));
        if at_work {
            // Its work is not thrown away: `see_chats_out` closes it after the turn.
            self.chats
                .leaving
                .insert(id.to_string(), (false, Instant::now()));
            window.push_notification("Чат уйдёт в архив, когда закончит ход", cx);
        } else {
            window.push_notification("Чат в архиве", cx);
            self.shut_chat(id, window, cx);
        }
    }

    /// Move a chat's history to the Trash. One open here is closed first.
    fn trash_chat(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let it = id.to_string();
        if self.sent_home(window, cx, move |this, window, cx| {
            this.trash_chat(&it, window, cx)
        }) {
            return;
        }
        if self.chats.live.contains_key(id) || self.chats.opening.contains_key(id) {
            if self.chat_place(id, cx).is_none() {
                window.push_notification("Чат открыт в другом окне, сначала закрой его", cx);
                return;
            }
            // `see_chats_out` deletes it once its process has let go of the history.
            self.chats
                .leaving
                .insert(id.to_string(), (true, Instant::now()));
            self.shut_chat(id, window, cx);
            return;
        }
        match self.bury_chat(id, cx) {
            Ok(()) => window.push_notification("Чат в Корзине", cx),
            Err(e) => window.push_notification(format!("Не удалось удалить чат: {e}"), cx),
        }
    }

    /// The history of a chat that is not open goes to the Trash.
    fn bury_chat(&mut self, id: &str, cx: &mut Context<Self>) -> Result<(), String> {
        // A Pi chat is listed by its passport alone; its history stays with Pi.
        let pi = self.chats.filed.get(id).is_some_and(|f| !f.is_claude());
        match config_path(&format!("subchats/{id}.json")) {
            Some(passport) if pi => {
                let to = self.chats.home.join(format!(".Trash/subchat-{id}.json"));
                std::fs::rename(passport, to).map_err(|e| e.to_string())?
            }
            _ => to_trash(&self.chats.claude, &self.chats.home, id).map_err(|e| e.to_string())?,
        }
        self.chats.filed.remove(id);
        self.chats.scanned.retain(|c| c.session.id != id);
        self.chats.list.retain(|c| c.session.id != id);
        self.arrange_chats(cx, |a| {
            a.pinned.remove(id);
            a.archived.remove(id);
            a.archived_in.values_mut().for_each(|s| {
                s.remove(id);
            });
            a.folded_chats.remove(id);
            a.assign.remove(id);
            a.parents.remove(id);
        });
        Ok(())
    }

    /// Everything in the archive goes to the Trash.
    fn empty_archive(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let c = &self.chats;
        let ids: Vec<String> = c
            .list
            .iter()
            .map(|chat| chat.session.id.clone())
            .filter(|id| c.archived(id) && c.shelved(id))
            .collect();
        let gone = ids
            .iter()
            .filter(|id| self.bury_chat(id, cx).is_ok())
            .count();
        window.push_notification(format!("В Корзине чатов: {gone} из {}", ids.len()), cx);
    }

    /// Close chats nobody has needed for a while: each holds about 200 MB, and
    /// a click brings one back with its history.
    fn rest_chats(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = Instant::now();
        let resting: Vec<String> = self
            .chats
            .live
            .iter()
            .filter(|(_, l)| l.pane.is_some() && l.status == ChatStatus::Idle)
            // One that waits for its subchats is not alone: closed, it would
            // never hear their report.
            .filter(|(id, _)| {
                let c = &self.chats;
                !c.filed
                    .values()
                    .any(|f| f.parent == **id && c.live.contains_key(&f.id))
            })
            .filter(|(id, _)| {
                let Some((index, leaf)) = self.chat_place(id, cx) else {
                    return false;
                };
                let Some(&turn) = self.chats.turns.get(*id) else {
                    return false;
                };
                index != self.active
                    && !self.tab_floats(index)
                    && self.tabs[index].pane.leaves().len() == 1
                    && rested(turn, leaf.read(cx).typed_at, now)
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in resting {
            if let Some((index, _)) = self.chat_place(&id, cx) {
                log::info!("closing chat {id}, idle for {REST:?}");
                self.close_tab_inner(index, true, window, cx);
            }
        }
    }

    fn rename_in_sidebar(&mut self, what: Renamed, window: &mut Window, cx: &mut Context<Self>) {
        let current = match &what {
            Renamed::Chat(id) => match self.chats.chat(id) {
                Some(chat) => self.chats.name(chat),
                None => return,
            },
            Renamed::Folder(key) => self.chats.label(key),
        };
        let input = Self::rename_box(current.to_string(), window, cx);
        let subs =
            vec![cx.subscribe_in(
                &input,
                window,
                |this, _, ev: &InputEvent, window, cx| match ev {
                    InputEvent::PressEnter { .. } | InputEvent::Blur => {
                        this.commit_sidebar_rename(window, cx)
                    }
                    _ => {}
                },
            )];
        self.chats.rename = Some(Rename {
            what,
            input,
            _subs: subs,
        });
        cx.notify();
    }

    fn commit_sidebar_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rename) = self.chats.rename.take() else {
            return;
        };
        let value = rename.input.read(cx).value().trim().to_string();
        let title = match &rename.what {
            Renamed::Chat(id) => self.chats.chat(id).map(|c| c.session.title.clone()),
            Renamed::Folder(key) => Some(key.clone()),
        };
        self.arrange_chats(cx, |a| {
            let (map, key) = match &rename.what {
                Renamed::Chat(id) => (&mut a.names, id),
                Renamed::Folder(key) => (&mut a.labels, key),
            };
            // Blank, or back to what it was called: it follows its own name.
            if value.is_empty() || title.as_deref() == Some(value.as_str()) {
                map.remove(key);
            } else {
                map.insert(key.clone(), value);
            }
        });
        self.focus_active(window, cx);
    }

    fn new_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let taken = self.chats.folders();
        let name = (1..)
            .map(|n| match n {
                1 => "Новая папка".to_string(),
                n => format!("Новая папка {n}"),
            })
            .find(|n| !taken.contains(n))
            .unwrap_or_default();
        self.arrange_chats(cx, |a| {
            a.groups.insert(name.clone());
        });
        self.rename_in_sidebar(Renamed::Folder(name), window, cx);
    }

    // For the palette (o5): the chat in front, pinned, renamed or archived the
    // way its sidebar menu does it.
    pub(crate) fn pin_front_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.front_chat(window, cx) else { return };
        self.arrange_chats(cx, |a| {
            if !a.pinned.remove(&id) {
                a.pinned.insert(id.clone());
            }
        });
    }

    pub(crate) fn rename_front_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.front_chat(window, cx) {
            self.rename_in_sidebar(Renamed::Chat(id), window, cx);
        }
    }

    pub(crate) fn archive_front_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.front_chat(window, cx) {
            self.archive_chat(&id, window, cx);
        }
    }

    /// Context of the chat in front, then the plan's two limits.
    pub(crate) fn usage_footer(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        if proto(cx) {
            return self.limits_card(cx); // 1205d:app
        }
        let c = &self.chats;
        let front = self.front_chat(window, cx);
        let context = front
            .as_ref()
            .and_then(|id| c.usage.context.get(id))
            .copied();
        let now = crate::core::config::unix_now() as i64;
        let tokens = front
            .as_ref()
            .and_then(|id| c.usage.tokens.get(id))
            .copied();
        let context = match tokens.filter(|t| t.1 > 0.) {
            Some((used, size, _)) => {
                let pct = used * 100. / size;
                let told = format!(
                    "{} из {}, {pct:.0} %",
                    tokens_short(used),
                    tokens_short(size)
                );
                Some((told, pct))
            }
            None => context.map(|pct| (format!("Контекст, {pct:.0} %"), pct)),
        };
        let plan = [
            c.usage
                .five_hour
                .map(|l| live_limit(l, now))
                .map(|l| ("5 часов", "icons/clock.svg", chats_overseer::reset_label(l.reset, now, local_time), l.pct)),
            c.usage
                .seven_day
                .map(|l| live_limit(l, now))
                .map(|l| ("Неделя", "icons/calendar.svg", chats_overseer::reset_label(l.reset, now, local_time), l.pct)),
        ];
        if context.is_none() && plan.iter().all(Option::is_none) {
            return div().into_any_element();
        }
        if cx.global::<Config>().limits_style != "classic" {
            return self.usage_card(context, plan, cx);
        }
        let muted = cx.theme().muted_foreground;
        let ink = cx.theme().foreground;
        let figures = gpui::FontFeatures(std::sync::Arc::new(vec![("tnum".to_string(), 1)]));
        // Colour is for the chat's own meter and for a limit running out.
        let alarm = |pct: f32| match pct {
            p if p >= 90. => Some(cx.theme().danger),
            p if p >= 70. => Some(cx.theme().warning),
            _ => None,
        };
        let mut card = v_flex()
            .id("chat-usage")
            .mx(px(16.))
            .mb(px(16.))
            .pt(px(14.))
            .gap(px(12.))
            .flex_shrink_0()
            .border_t_1()
            .border_color(ink_on_glass(0.1, cx))
            .text_sm()
            .text_color(ink)
            .font_features(figures);
        if let Some((told, pct)) = context {
            let auto = tokens
                .filter(|&(_, size, auto)| auto > 0. && auto < size)
                .map(|(_, size, auto)| (auto / size, tokens_short(auto)));
            let tick = || {
                div()
                    .w(px(1.))
                    .h(px(14.))
                    .flex_shrink_0()
                    .bg(ink_on_glass(0.55, cx))
            };
            card = card.child(
                v_flex()
                    .id("chat-context")
                    .w_full()
                    .gap(px(8.))
                    .mb(px(2.))
                    .child(
                        h_flex()
                            .w_full()
                            .justify_between()
                            .child(div().font_weight(FontWeight::MEDIUM).child(told))
                            .when_some(auto.clone(), |row, (_, at)| {
                                row.child(
                                    h_flex()
                                        .id("chat-auto")
                                        .text_color(muted)
                                        .tooltip(|window, cx| {
                                            Tooltip::new("Здесь чат сожмётся сам").build(window, cx)
                                        })
                                        .child(at),
                                )
                            }),
                    )
                    .child(
                        div()
                            .relative()
                            .w_full()
                            .h(px(8.))
                            .rounded_full()
                            .bg(ink_on_glass(0.14, cx))
                            .child(
                                div()
                                    .h_full()
                                    .rounded_full()
                                    .bg(alarm(pct).unwrap_or(cx.theme().drag_border))
                                    .w(gpui::relative(pct.clamp(0., 100.) / 100.)),
                            )
                            .when_some(auto, |s, (at, _)| {
                                s.child(tick().absolute().top(px(-3.)).left(gpui::relative(at)))
                            }),
                    ),
            );
        }
        for (name, icon, note, pct) in plan.into_iter().flatten() {
            card = card.child(
                h_flex()
                    .w_full()
                    .gap(px(10.))
                    .child(
                        Icon::empty()
                            .path(icon)
                            .size(px(16.))
                            .flex_shrink_0()
                            .text_color(muted),
                    )
                    .child(name)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_right()
                            .when_some(alarm(pct), |s, hue| {
                                s.text_color(hue).font_weight(FontWeight::MEDIUM)
                            })
                            .child(format!("{pct:.0} %, {note}")),
                    ),
            );
        }
        card.into_any_element()
    }
}

impl Tty7App {
    /// The limits as one card on the glass (DESIGN-1205, 1205b): a ring for
    /// the chat's context, its tokens large, the plan's two limits under them
    /// and, once there are readings enough, how the 5-hour one has gone.
    fn usage_card(
        &self,
        context: Option<(String, f32)>,
        plan: [Option<(&'static str, &'static str, String, f32)>; 2],
        cx: &Context<Self>,
    ) -> AnyElement {
        use crate::ui::kit;
        let muted = cx.theme().muted_foreground;
        let accent = cx.theme().drag_border;
        let alarm = |pct: f32| match pct / 100. {
            p if p >= kit::DANGER => Some(cx.theme().danger),
            p if p >= kit::WARN => Some(cx.theme().warning),
            _ => None,
        };
        let figures = gpui::FontFeatures(std::sync::Arc::new(vec![("tnum".to_string(), 1)]));
        let mut plan = plan;
        // No chat in front: the ring and the big line tell the 5-hour limit,
        // and its row below would only repeat them.
        let (lead, share, lead_tip) = match context {
            // The share is the ring's to tell: the line keeps the tokens.
            Some((told, pct)) => (told.split(", ").next().unwrap_or_default().to_string(), pct, None),
            None => match plan[0].take() {
                Some((name, _, note, pct)) => (
                    // 1205c:side: the reset time is the point of the line, not a tooltip.
                    if note.is_empty() { format!("{name}, {pct:.0} %") } else { format!("{name} · {pct:.0} % · {note}") },
                    pct,
                    (!note.is_empty()).then(|| SharedString::from(format!("{name}: {pct:.0} %, {note}"))),
                ),
                None => ("Лимиты".to_string(), 0., None),
            },
        };
        let rows = plan.into_iter().flatten().map(|(name, icon, note, pct)| {
            // 1205c:side: where the watcher says the 5-hour window should be by now.
            let graph = self
                .chats
                .overseer
                .as_ref()
                .and_then(|o| o.target)
                .filter(|_| name == "5 часов")
                .map(|g| format!("(график {g:.0} %)"));
            let tip = SharedString::from(
                [Some(format!("{name}: {pct:.0} %")), graph.clone(), Some(note.clone()).filter(|n| !n.is_empty())]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(", "),
            );
            h_flex()
                .id(name)
                .gap(px(6.))
                .min_w_0()
                .text_size(px(kit::TEXT_SMALL))
                .text_color(muted)
                .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                .child(Icon::empty().path(icon).size(px(kit::ICON - 2.)).flex_shrink_0())
                .child(div().flex_shrink_0().child(name))
                .child("·")
                .child(
                    div()
                        .flex_shrink_0()
                        .when_some(alarm(pct), |s, hue| s.text_color(hue).font_weight(FontWeight::MEDIUM))
                        .child(format!("{pct:.0} %")),
                )
                .children(graph.map(|g| div().flex_shrink_0().child(g)))
                .when(!note.is_empty(), |row| {
                    row.child("·").child(div().min_w_0().truncate().child(note))
                })
        });
        let bars = usage_bars(&self.chats.trail, self.chats.usage.five_hour.map(|l| l.reset));
        h_flex()
            .id("chat-usage")
            .mx(px(kit::GAP + 4.))
            .mb(px(kit::GAP + 4.))
            .p(px(kit::CARD_PAD))
            .gap(px(kit::CARD_PAD))
            .flex_shrink_0()
            .items_center()
            .rounded(px(kit::CARD_RADIUS))
            .bg(ink_on_glass(kit::CARD_FILL, cx))
            .border_1()
            .border_color(ink_on_glass(kit::CARD_BORDER, cx))
            // 1205c:rail3: цифры лимитов системным шрифтом с табличными цифрами; вся карточка им же,
            // чтобы в одной строке не стояли две гарнитуры с разной высотой строчных
            .font_family(cx.theme().font_family.clone())
            .font_features(figures)
            .child(ring(share / 100., ink_on_glass(0.12, cx), alarm(share).unwrap_or(accent)))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(4.))
                    .child(
                        div()
                            .id("chat-usage-lead")
                            .when_some(lead_tip, |s, tip| {
                                s.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                            })
                            .truncate()
                            .text_size(px(kit::TEXT_LEAD))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(cx.theme().foreground)
                            .child(lead),
                    )
                    .children(rows),
            )
            .when(!bars.is_empty(), |card| {
                let top = bars.iter().copied().fold(1f32, f32::max);
                card.child(
                    h_flex()
                        .id("chat-usage-bars")
                        .flex_shrink_0()
                        .h(px(RING))
                        .items_end()
                        .gap(px(2.))
                        .tooltip(|window, cx| {
                            Tooltip::new("Расход окна 5 часов по времени").build(window, cx)
                        })
                        .children(bars.iter().map(|&pct| {
                            div()
                                .w(px(3.))
                                .h(px((RING * pct / top).max(2.)))
                                .rounded_t(px(1.5))
                                .bg(alarm(pct).unwrap_or(accent))
                        })),
                )
            })
            .into_any_element()
    }
}

impl Tty7App {
    /// 1205d:app — карточка лимитов нового вида (макет nvkv-proto, lim()): «Claude · Max · Активен»,
    /// крупный процент окна 5 часов, срок до сброса, кнопка недели в статистику. Кольца контекста нет.
    fn limits_card(&self, cx: &Context<Self>) -> AnyElement {
        let u = &self.chats.usage;
        let now = crate::core::config::unix_now() as i64;
        let Some(five) = u.five_hour.map(|l| live_limit(l, now)) else {
            return div().into_any_element();
        };
        let ink = cx.theme().foreground;
        let muted = cx.theme().muted_foreground;
        let quiet = ink.opacity(kit::INK_QUIET);
        let hair = ink_on_glass(kit::CARD_BORDER, cx);
        let dark = cx.theme().mode.is_dark();
        let alarm = |pct: f32| match pct / 100. {
            p if p >= kit::DANGER => Some(cx.theme().danger),
            p if p >= kit::WARN => Some(cx.theme().warning),
            _ => None,
        };
        let small = |text: String| {
            div()
                .text_size(px(kit::TEXT_SMALL))
                .line_height(px(14.))
                .text_color(quiet)
                .truncate()
                .child(text)
        };
        let (word, word_ink, word_fill): (&str, Hsla, Hsla) = if now - u.at < kit::LIM_FRESH_SECS {
            // 1215:grey — бейдж в цвет акцента, а не зелёный: на любых обоях в тон окну
            ("Активен", cx.theme().drag_border, cx.theme().drag_border.opacity(0.16))
        } else {
            ("нет данных", muted, ink_on_glass(kit::CARD_BORDER, cx))
        };
        let top = h_flex()
            .h(px(24.))
            .gap(px(kit::GAP))
            .items_center()
            .child(mark(
                CLIAgent::Claude,
                // 1215:grey — на чёрно-белых обоях знак Claude серый, как всё окно
                if crate::ui::wallpaper::grey() { muted } else { gpui::rgb(0xd97757).into() },
            )) // 1205d:app
            .child(div().font_weight(FontWeight::SEMIBOLD).child("Claude"))
            .child(
                div()
                    .text_size(px(kit::TEXT_SMALL))
                    .line_height(px(16.))
                    .px(px(6.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(hair)
                    .text_color(muted)
                    .child(cx.global::<Config>().plan.clone()), // 1205d:app
            )
            .child(
                div()
                    .ml_auto()
                    .text_size(px(kit::TEXT_SMALL))
                    .line_height(px(20.))
                    .px(px(8.))
                    .rounded(px(8.))
                    .text_color(word_ink)
                    .bg(word_fill)
                    .child(word),
            );
        let left = left_words(five.reset, now);
        let when = reset_words(chats_overseer::reset_label(five.reset, now, local_time));
        let mid = h_flex()
            .gap(px(12.))
            .items_center()
            .py(px(12.))
            .px(px(4.))
            .child(
                v_flex()
                    .flex_shrink_0()
                    .child(
                        div()
                            .text_size(px(kit::LIM_BIG))
                            .line_height(px(28.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(alarm(five.pct).unwrap_or(ink))
                            .child(format!("{:.0} %", five.pct)),
                    )
                    .child(small("использовано".into())),
            )
            .when(!left.is_empty(), |row| {
                row.child(div().flex_shrink_0().w(px(1.)).h(px(32.)).bg(hair)).child(
                    v_flex()
                        .min_w_0()
                        .child(
                            div()
                                .text_size(px(kit::LIM_MED))
                                .font_weight(FontWeight::SEMIBOLD)
                                .truncate()
                                .child(left),
                        )
                        .child(small(when)),
                )
            });
        let week = u.seven_day.map(|l| live_limit(l, now)).map(|w| {
            h_flex()
                .id("lim-week")
                .w_full()
                .h(px(kit::LIM_WEEK_H))
                .gap(px(kit::GAP))
                .items_center()
                .pl(px(10.))
                .pr(px(kit::GAP))
                .rounded(px(10.))
                // 1205d:app: a lighter glass step with a light top edge (.lim-week), not a grey well.
                .bg(kit::card_fill(cx))
                .border_t_1()
                .border_color(kit::card_line(cx))
                .hover(|s| s.bg(gpui::white().alpha(0.7)))
                .cursor_pointer()
                .text_size(px(kit::TEXT_SUB))
                .text_color(ink.opacity(kit::INK_T2))
                .child(Icon::empty().path("icons/calendar.svg").size(px(kit::ICON)).flex_shrink_0())
                .child("На этой неделе")
                .child(
                    div()
                        .ml_auto()
                        .text_size(px(13.)) // 1205d:app: .lim-week .num
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(alarm(w.pct).unwrap_or(ink))
                        .child(format!("{:.0} %", w.pct)),
                )
                .child(Icon::new(IconName::ChevronRight).size(px(14.)).flex_shrink_0())
                .on_click(cx.listener(|this, _, _, cx| this.open_screen(Screen::Stats, cx)))
        });
        // 1215:grey — знака за карточкой больше нет: она лёгкий подъём над стеклом,
        // а не плотная тёмная плита, которая перетягивала взгляд.
        let fill = ink.opacity(if dark { 0.04 } else { 0.035 });
        let figures = gpui::FontFeatures(std::sync::Arc::new(vec![("tnum".to_string(), 1)]));
        // 1205d:app — по просьбе Глеба знак над карточкой лимитов убран
        div()
            .id("chat-usage")
            .relative()
            .flex_shrink_0()
            .mx(px(kit::GAP + 4.))
            .mt(px(kit::GAP))
            .mb(px(kit::GAP + 4.))
            .on_hover(cx.listener(|this, over: &bool, _, cx| {
                let h = &mut this.chats.lim_hover;
                if h.0 != *over {
                    *h = (*over, h.1 + 1);
                    cx.notify();
                }
            }))
            .child(
                v_flex()
                    .relative()
                    .p(px(kit::CARD_PAD))
                    .rounded(px(kit::LIM_RADIUS))
                    .bg(fill)
                    .border_1()
                    .border_color(hair)
                    .text_size(px(kit::TEXT_BODY))
                    .text_color(ink)
                    .font_family(cx.theme().font_family.clone())
                    .font_features(figures)
                    .child(top)
                    .child(mid)
                    .children(week),
            )
            .into_any_element()
    }

    /// 1205d:app — список нового вида: чаты верхнего уровня по дням, без папок и дерева подчатов.
    fn day_list(
        &self,
        front: Option<&str>,
        app: &WeakEntity<Self>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = &self.chats;
        let today = day_start(crate::core::config::unix_now() as i64);
        let mode = self.rail.mode;
        let mut days: [Vec<usize>; 3] = Default::default();
        let mut away: Vec<usize> = Vec::new();
        for (i, chat) in c.list.iter().enumerate().filter(|_| mode.chats()) {
            let id = chat.session.id.as_str();
            if c.is_sub(id) {
                continue;
            }
            // 12.12 Глеб: «сегодняшние чаты везде одинаковые» — список по дням пространство не смотрел.
            if c.elsewhere(id) {
                continue;
            }
            if c.archived(id) {
                away.push(i); // shown under «Архив» at the bottom
                continue;
            }
            days[day_of(chat.session.updated as i64, today)].push(i);
        }
        let more = days[2].len() > EARLIER && !c.earlier_all;
        if more {
            days[2].truncate(EARLIER);
        }
        let quiet = cx.theme().foreground.opacity(kit::INK_QUIET);
        let mut list = v_flex().w_full().gap(px(2.));
        // Not started chats and open terminals have no date of their own: they are today's.
        let nameless = if mode.chats() { self.nameless_chats(cx) } else { Vec::new() };
        let terms: Vec<usize> = match mode.terminals() {
            true => (0..self.tabs.len()).filter(|&i| !self.tab_is_chat(i, cx)).collect(),
            false => Vec::new(),
        };
        for (day, (name, rows)) in DAYS.into_iter().zip(days).enumerate() {
            let today = day == 0;
            if rows.is_empty() && !(today && (nameless.len() + terms.len() > 0)) {
                continue;
            }
            list = list.child(
                div()
                    .pt(px(12.))
                    .pb(px(4.))
                    .px(px(kit::ROW_PAD))
                    .text_size(px(kit::TEXT_SUB))
                    .text_color(quiet)
                    .child(name),
            );
            if today {
                for &i in &nameless {
                    list = list.child(self.nameless_row(i, cx));
                }
            }
            for i in rows {
                list = list.child(self.chat_row(i, 0, true, false, 0, front, app, window, cx));
            }
            if today {
                for &i in &terms {
                    list = list.child(self.term_row(i, window, cx));
                }
            }
        }
        if more {
            let hover = ink_on_glass(kit::FILL_HOVER, cx);
            list = list.child(
                div()
                    .id("day-list-more")
                    .h(px(kit::ROW_H))
                    .px(px(kit::ROW_PAD))
                    .flex()
                    .items_center()
                    .rounded(px(kit::ROW_RADIUS))
                    .cursor_pointer()
                    .text_size(px(kit::TEXT_SUB))
                    .text_color(quiet)
                    .hover(|s| s.bg(hover))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.chats.earlier_all = true;
                        cx.notify();
                    }))
                    .child("Показать ещё"),
            );
        }
        if !away.is_empty() {
            list = list.child(self.day_archive(away, app, cx));
        }
        list.into_any_element()
    }

    /// The archive of this workspace under the day list: shut until clicked; a click on a
    /// chat brings it back, its menu also sends it to the Trash.
    fn day_archive(&self, mut away: Vec<usize>, app: &WeakEntity<Self>, cx: &mut Context<Self>) -> AnyElement {
        let c = &self.chats;
        let quiet = cx.theme().foreground.opacity(kit::INK_QUIET);
        let hover = ink_on_glass(kit::FILL_HOVER, cx);
        away.sort_by_key(|&i| std::cmp::Reverse(c.list[i].session.updated));
        let mut out = v_flex().w_full().gap(px(2.)).child(
            h_flex()
                .id("day-archive")
                .pt(px(12.))
                .pb(px(4.))
                .px(px(kit::ROW_PAD))
                .gap(px(6.))
                .items_center()
                .cursor_pointer()
                .text_size(px(kit::TEXT_SUB))
                .text_color(quiet)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.chats.show_archive = !this.chats.show_archive;
                    cx.notify();
                }))
                .child(Icon::new(if c.show_archive { IconName::ChevronDown } else { IconName::ChevronRight }).size(px(12.)))
                .child(div().flex_1().child("Архив"))
                .child(away.len().to_string()),
        );
        if !c.show_archive {
            return out.into_any_element();
        }
        for i in away {
            let id = c.list[i].session.id.clone();
            let (back, menu_app) = (id.clone(), app.clone());
            out = out.child(
                div()
                    .id(SharedString::from(format!("day-archived-{id}")))
                    .h(px(kit::ROW_H))
                    .px(px(kit::ROW_PAD))
                    .flex()
                    .items_center()
                    .rounded(px(kit::ROW_RADIUS))
                    .cursor_pointer()
                    .text_size(px(kit::TEXT_BODY))
                    .text_color(quiet)
                    .hover(|s| s.bg(hover))
                    .tooltip(|window, cx| Tooltip::new("Нажми, чтобы вернуть из архива").build(window, cx))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.bring_back_chat(&back, cx);
                        window.push_notification("Чат вернулся из архива", cx);
                    }))
                    .child(div().w_full().truncate().child(c.name(&c.list[i])))
                    .context_menu(move |menu, _, _| {
                        let (back, gone) = (id.clone(), id.clone());
                        menu.item(item("Вернуть из архива", &menu_app, move |this, _, cx| this.bring_back_chat(&back, cx)))
                            .item(item("Удалить в Корзину", &menu_app, move |this, window, cx| this.trash_chat(&gone, window, cx)))
                    }),
            );
        }
        out.into_any_element()
    }

    /// 1205d:app — терминал в списке по дням: значок, имя вкладки, под ним каталог.
    fn term_row(&self, index: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let tab = &self.tabs[index];
        let tree = tab.tree_id.get();
        let at = move |this: &Self| this.tabs.iter().position(|t| t.tree_id.get() == tree);
        let home = std::env::home_dir();
        let dir = self
            .tab_cwd_text(index, window, cx)
            .map(|d| crate::ui::path_display::abbreviate_home(&d, home.as_deref()).into_owned())
            .unwrap_or_default();
        // A shell names its tab after the folder; that already is the second line.
        let title = self
            .full_tab_label(tab, Some(window), cx)
            .filter(|t| *t != dir)
            .unwrap_or_else(|| "Терминал".into());
        let active = self.screen == Screen::Tabs && index == self.active;
        let ink = cx.theme().foreground;
        let quiet = ink.opacity(kit::INK_QUIET);
        let hover = ink_on_glass(kit::FILL_HOVER, cx);
        // 1205d:app: the terminal row keeps what the old tab row had: rename on a double
        // click, close on the middle button or the × under the pointer, the tab's menu.
        let group = SharedString::from(format!("term-row-{index}"));
        let rename = self.renaming.as_ref().filter(|r| r.tab == tree).map(|r| r.input.clone());
        let label = match rename {
            Some(input) => div()
                .id(SharedString::from(format!("term-rename-{index}")))
                .flex_1()
                .min_w_0()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(Input::new(&input).appearance(false).px_0())
                .into_any_element(),
            None => v_flex()
                .flex_1()
                .min_w_0()
                .child(div().w_full().truncate().font_weight(FontWeight::MEDIUM).child(title.clone()))
                .child(
                    div()
                        .w_full()
                        .truncate()
                        .text_size(px(kit::TEXT_SUB))
                        .line_height(px(16.))
                        .text_color(quiet)
                        .child(dir),
                )
                .into_any_element(),
        };
        let close = div()
            .absolute()
            .top_0()
            .bottom_0()
            .right(px(kit::ROW_PAD))
            .flex()
            .items_center()
            .opacity(0.)
            .group_hover(group.clone(), |s| s.opacity(1.))
            .child(
                crate::ui::tab_strip::hit_target(
                    Button::new(SharedString::from(format!("term-close-{index}")))
                        .icon(IconName::Close)
                        .ghost()
                        .xsmall(),
                )
                .tooltip("Закрыть")
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    if let Some(i) = at(this) {
                        this.close_tab(i, window, cx);
                    }
                })),
            );
        let menu_app = cx.entity().downgrade();
        h_flex()
            .id(SharedString::from(format!("term-row-{index}")))
            .group(group.clone())
            .relative()
            .role(gpui::Role::Tab)
            .aria_label(SharedString::from(title.clone()))
            .aria_selected(active)
            .w_full()
            .h(px(kit::ROW_TALL))
            .flex_shrink_0()
            .items_center()
            .gap(px(kit::ROW_PAD))
            .px(px(kit::ROW_PAD))
            .rounded(px(kit::ROW_TALL_RADIUS))
            .text_size(px(kit::TEXT_BODY))
            .font_weight(FontWeight(kit::W_ROW))
            .cursor_pointer()
            .when(active, |s| s.text_color(ink).bg(selected(cx)))
            .when(!active, |s| s.text_color(ink.opacity(kit::INK_ROW)).hover(|s| s.bg(hover)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .flex_shrink_0()
                    .size(px(kit::ROW_ICON_BOX))
                    .child(
                        Icon::empty()
                            .path("icons/terminal.svg")
                            .size(px(kit::ICON_RAIL))
                            .text_color(cx.theme().muted_foreground),
                    ),
            )
            .child(label)
            .children(self.tab_badge(index).map(|n| {
                div().group_hover(group.clone(), |s| s.opacity(0.)).child(crate::ui::hints::digit_cap(n, cx))
            }))
            .child(close)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, window, cx| {
                cx.stop_propagation();
                if let Some(i) = at(this) {
                    // The first click of a double puts the tab on screen, the second opens its name.
                    this.click_tab(i, ev, window, cx);
                    this.open_screen(Screen::Tabs, cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    if let Some(i) = at(this) {
                        this.close_tab(i, window, cx);
                    }
                }),
            )
            .context_menu(move |menu, window, cx| Tty7App::tab_context_menu(menu, index, true, &menu_app, window, cx))
            .into_any_element()
    }

    /// 1205d:app — верх сайдбара нового вида (прототип side()): «nvkv» показывает всё,
    /// карандаш открывает дом, поле открывает поиск по чатам.
    pub(crate) fn side_head(&self, cx: &mut Context<Self>) -> AnyElement {
        let ink = cx.theme().foreground;
        let muted = cx.theme().muted_foreground;
        let hover = ink_on_glass(kit::FILL_HOVER, cx);
        let field = ink_on_glass(kit::CARD_FILL, cx);
        let field_hover = ink_on_glass(kit::CARD_FILL * 2., cx);
        let brand = h_flex()
            .h(px(kit::SIDE_BTN))
            .items_center()
            .justify_between()
            .pl(px(kit::ROW_PAD))
            .pr(px(4.))
            .child(
                div()
                    .id("side-brand")
                    .ml(px(-4.))
                    .px(px(4.))
                    .py(px(2.))
                    .rounded(px(kit::ROW_RADIUS))
                    .cursor_pointer()
                    .text_size(px(kit::BRAND_TEXT))
                    .font_weight(FontWeight(kit::W_STRONG))
                    .text_color(ink)
                    .hover(|s| s.bg(hover))
                    .tooltip(|window, cx| Tooltip::new("Всё: чаты, оркестраторы, терминалы").build(window, cx))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.set_rail_mode(crate::ui::rail::Mode::All, cx);
                        this.open_screen(Screen::Home, cx);
                    }))
                    .child("nvkv"),
            )
            .child(
                div()
                    .id("side-new")
                    .size(px(kit::SIDE_BTN))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(kit::ROW_RADIUS))
                    .cursor_pointer()
                    .text_color(muted)
                    .hover(|s| s.bg(hover).text_color(ink))
                    .tooltip(|window, cx| Tooltip::new("Новый чат").build(window, cx))
                    .on_click(cx.listener(|this, _, _, cx| this.open_screen(Screen::Home, cx)))
                    .child(Icon::empty().path("icons/pen.svg").size(px(kit::ICON_RAIL))),
            );
        let search = h_flex()
            .id("side-search")
            .h(px(kit::SEARCH_H))
            .gap(px(kit::GAP))
            .px(px(10.))
            .items_center()
            .rounded(px(10.))
            .bg(field)
            .hover(|s| s.bg(field_hover))
            .cursor_pointer()
            .text_size(px(kit::TEXT_BODY))
            .text_color(ink.opacity(kit::INK_QUIET))
            .on_click(cx.listener(|this, _, window, cx| {
                this.open_search(crate::ui::search::SearchTab::Chats, "", window, cx)
            }))
            .child(Icon::empty().path("icons/search.svg").size(px(kit::ICON)))
            .child(div().flex_1().child("Поиск"))
            // The chord the search really has, not a drawn one.
            .children(crate::ui::home::key_stroke("TogglePalette", cx).map(gpui_component::kbd::Kbd::new));
        // 1205d:app — по снимку Глеба: сверху пространства (учёба, работа…) с «+», рядом новый чат;
        // «nvkv» и поиск ушли в верхнюю полосу окна.
        let _ = (brand, search);
        // горит плитка «Терминал» (экран вкладок)
        let term = self.shown_screen() == Screen::Tabs;
        h_flex()
            .w_full()
            .gap(px(4.))
            .items_center()
            .child(div().flex_1().min_w_0().child(self.workspace_head(cx)))
            .child(
                div()
                    .id("side-new")
                    .flex_none()
                    .size(px(kit::SIDE_BTN))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(kit::ROW_RADIUS))
                    .cursor_pointer()
                    .text_color(muted)
                    .hover(|s| s.bg(hover).text_color(ink))
                    // 1012 Глеб: в разделе «Терминал» кнопка сразу открывает новый терминал, а не дом
                    .tooltip(move |window, cx| Tooltip::new(if term { "Новый терминал" } else { "Новый чат" }).build(window, cx))
                    .on_click(cx.listener(move |this, _, window, cx| match term {
                        true => this.new_tab(window, cx),
                        false => this.open_screen(Screen::Home, cx),
                    }))
                    .child(Icon::empty().path("icons/pen.svg").size(px(kit::ICON_RAIL))),
            )
            .into_any_element()
    }
}

// 1205d:app — новый вид включается значением limits_style "proto": карточка лимитов и список по дням.
// "card" и "classic" оставляют прежние карточку и папки.
pub(crate) fn proto(cx: &App) -> bool {
    // NVKV_PROTO=1: the new look whatever the config says, for snapshots of a copied config.
    static FORCED: LazyLock<bool> = LazyLock::new(|| std::env::var("NVKV_PROTO").is_ok_and(|v| v == "1"));
    *FORCED || cx.global::<Config>().limits_style == "proto"
}

/// 1211: three days without a word, or made by an agent and quiet for ten minutes.
fn sweep_due(updated: u64, now: u64, made: bool) -> bool {
    let quiet = now.saturating_sub(updated);
    quiet > 3 * 86_400 || (made && quiet > 600)
}

const DAYS: [&str; 3] = ["Сегодня", "Вчера", "Раньше"];
/// 1205d:app — знак у карточки лимитов: размер и сколько он выглядывает над её верхом.
const LIM_GEM: f32 = 56.;
const LIM_PEEK: f32 = 34.;
/// Строк в «Раньше».
const EARLIER: usize = 50;
/// Сколько чатов сверху списка показывают последнюю фразу: хвост файла читается только у них.
const SAID_MAX: usize = 60;

/// «≈ 3 ч 42 мин» до сброса; пусто, если срок неизвестен или прошёл.
fn left_words(reset: i64, now: i64) -> String {
    if reset <= 0 || reset <= now {
        return String::new();
    }
    let mins = (reset - now + 59) / 60;
    match (mins / 60, mins % 60) {
        (0, m) => format!("≈ {m} мин"),
        (h, 0) => format!("≈ {h} ч"),
        (h, m) => format!("≈ {h} ч {m} мин"),
    }
}

/// Подпись reset_label («до 23:30», «до сб 23:30») словами карточки.
fn reset_words(label: String) -> String {
    match label.strip_prefix("до ") {
        Some(at) => format!("до обновления в {at}"),
        None => label,
    }
}

/// Местная полночь дня, в который попадает `at`: по календарю, так что день перевода часов не сдвигает границу.
#[cfg(unix)]
fn day_start(at: i64) -> i64 {
    // SAFETY: both pointers are to locals that outlive the calls.
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        let t = at as libc::time_t;
        if libc::localtime_r(&t, &mut tm).is_null() {
            return at - at.rem_euclid(86400);
        }
        (tm.tm_hour, tm.tm_min, tm.tm_sec, tm.tm_isdst) = (0, 0, 0, -1);
        libc::mktime(&mut tm) as i64
    }
}

#[cfg(not(unix))]
fn day_start(now: i64) -> i64 {
    match local_time(now) {
        Some((_, h, m)) => now - (h as i64 * 3600 + m as i64 * 60 + now % 60),
        None => now - now % 86400,
    }
}

/// 0 «Сегодня», 1 «Вчера», 2 «Раньше». Чат без даты ещё не записан на диск, значит он сегодняшний.
fn day_of(at: i64, today: i64) -> usize {
    match at {
        0 => 0,
        a if a >= today => 0,
        a if a >= day_start(today - 1) => 1,
        _ => 2,
    }
}

/// Время строки: часы сегодня и вчера, дата раньше.
fn row_time(at: i64, today: i64) -> String {
    match (at, day_of(at, today)) {
        (0, _) => String::new(),
        (_, 2) => short_date(at),
        _ => local_time(at).map(|(_, h, m)| format!("{h:02}:{m:02}")).unwrap_or_default(),
    }
}

#[cfg(unix)]
fn short_date(at: i64) -> String {
    // SAFETY: both pointers are to locals that outlive the call.
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        let t = at as libc::time_t;
        if libc::localtime_r(&t, &mut tm).is_null() {
            return String::new();
        }
        format!("{:02}.{:02}", tm.tm_mday, tm.tm_mon + 1)
    }
}

#[cfg(not(unix))]
fn short_date(_at: i64) -> String {
    String::new()
}

/// Значок типа строки: оркестратор (у чата есть подчаты), чат Claude, чат pi.
/// 1205d:app — «3 подчата»: число подчатов оркестратора словами строки.
fn subchats(n: usize) -> String {
    let word = match (n % 10, n % 100) {
        (_, 11..=14) => "подчатов",
        (1, _) => "подчат",
        (2..=4, _) => "подчата",
        _ => "подчатов",
    };
    format!("{n} {word}")
}

fn kind_icon(agent: CLIAgent, orch: bool, color: Hsla) -> Icon {
    // 1205d:app: the kind of row, not the model: pi's pixel logo read as a broken glyph.
    let _ = agent;
    // 1212: оркестратор — граф (Глеб: вместо мигающей фиолетовой звёздочки).
    let path = if orch { "icons/orch-daisy.svg" } else { "icons/rail-chats.svg" }; // 1212:daisy — Глеб: оркестратор = фиолетовая ромашка, фишка nvkv
    // 1212:shake — Глеб: «ромашка у оркестраторов слишком маленькая»: тонкий контур читается мельче
    // круглого значка чата, поэтому крупнее (рамка строки та же, значок по центру).
    let size = if orch { 22. } else { kit::ICON_RAIL };
    Icon::empty().path(path).size(px(size)).flex_shrink_0().text_color(color)
}

/// 1205d:app — последняя фраза Claude у верхних чатов; файл перечитывается, только когда чат записан заново.
fn last_words(claude: &Path, chats: &[Chat]) -> HashMap<String, String> {
    static SEEN: LazyLock<Mutex<HashMap<String, (u64, Option<String>)>>> = LazyLock::new(Default::default);
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    let top: HashSet<&str> = chats.iter().take(SAID_MAX).map(|c| c.session.id.as_str()).collect();
    seen.retain(|id, _| top.contains(id.as_str()));
    let mut out = HashMap::new();
    for s in chats.iter().take(SAID_MAX).map(|c| &c.session) {
        let said = match seen.get(&s.id) {
            // updated 0: not on disk yet, so no date to tell a newer file by.
            Some((at, said)) if *at == s.updated && s.updated != 0 => said.clone(),
            _ => {
                // 1212:agent-row — Глеб: «убери надписи с именем компьютера»: журнал чата агента лежит у агента,
                // без него строка показывала папку вместо последней фразы.
                let tail = transcript_tail(claude, &s.id)
                    .or_else(|| transcript_tail(&crate::core::agent_history::agent_claude()?, &s.id));
                // 1212:eta — Глеб: «примерное время писать под чатом, когда он работает».
                // 12.12 Глеб: под чатом агента не было «ещё ≈N мин» — длинный ход (вывод команд)
                // уводит его начало дальше 256 КБ от конца; тогда ищем глубже, до 4 МБ.
                let eta = tail.as_deref().and_then(turn_eta).or_else(|| {
                    let deep = |c: &Path| transcript_tail_n(c, &s.id, 4 << 20);
                    tail.as_ref().filter(|t| t.len() >= 256 * 1024)?;
                    deep(claude)
                        .or_else(|| deep(&crate::core::agent_history::agent_claude()?))
                        .as_deref()
                        .and_then(turn_eta)
                });
                let mut etas = ETA.lock().unwrap_or_else(|e| e.into_inner());
                match eta {
                    Some(e) => etas.insert(s.id.clone(), e),
                    None => etas.remove(&s.id),
                };
                drop(etas);
                let said = tail.and_then(|t| crate::ui::attention::last_said(&t));
                seen.insert(s.id.clone(), (s.updated, said.clone()));
                said
            }
        };
        out.extend(said.map(|t| (s.id.clone(), t)));
    }
    out
}

/// 1212:eta — чат → (начало хода, unix с; оценка «≈N мин» из первой строки ответа).
static ETA: LazyLock<Mutex<HashMap<String, (u64, u32)>>> = LazyLock::new(Default::default);

/// Начало последнего хода (сообщение человека) и первая оценка «≈N мин» после него.
fn turn_eta(tail: &str) -> Option<(u64, u32)> {
    static RE: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"[≈~]\s*(\d{1,3})\s*мин").unwrap());
    let mut est = None;
    for line in tail.lines().rev() {
        let v: serde_json::Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(_) => continue,
        };
        let content = &v["message"]["content"];
        if v["type"] == "assistant" {
            let found = content.as_array().into_iter().flatten().filter(|c| c["type"] == "text").find_map(|c| {
                RE.captures(c["text"].as_str()?)?.get(1)?.as_str().parse::<u32>().ok()
            });
            if found.is_some() {
                est = found; // идём с конца: останется самая ранняя оценка хода
            }
        } else if v["type"] == "user" && line.contains("мин (") {
            // Глеб 12.12: «показывает, что работаешь, но не видно сколько» — текст с «≈N мин» модель
            // пишет в конце хода, а `estimate` отвечает сразу: «≈2 мин (chat: …)» в выводе команды.
            static TOOL: LazyLock<regex::Regex> =
                LazyLock::new(|| regex::Regex::new(r"≈(\d{1,3}) мин \((?:chat|orch):").unwrap());
            if let Some(n) = TOOL.captures(line).and_then(|c| c[1].parse::<u32>().ok()) {
                est = Some(n);
            }
            continue;
        }
        if v["type"] == "user" && v["isMeta"] != true {
            let prompt = content.is_string()
                || content.as_array().is_some_and(|a| {
                    a.iter().any(|c| c["type"] == "text") && !a.iter().any(|c| c["type"] == "tool_result")
                });
            if prompt {
                return Some((unix_secs(v["timestamp"].as_str()?)?, est?));
            }
        }
    }
    None
}

/// «2026-12-12T07:20:13.183Z» → секунды unix (только UTC с «Z», как пишет Claude).
fn unix_secs(ts: &str) -> Option<u64> {
    let n = |r: std::ops::Range<usize>| ts.get(r)?.parse::<i64>().ok();
    let (y, m, d) = (n(0..4)?, n(5..7)?, n(8..10)?);
    let (hh, mm, ss) = (n(11..13)?, n(14..16)?, n(17..19)?);
    // days_from_civil (H. Hinnant)
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    u64::try_from(days * 86400 + hh * 3600 + mm * 60 + ss).ok()
}

/// Глеб: «работает и время, которое осталось». «работает · ещё ≈2 мин»; перебрал — «работает · +3 мин к плану».
/// Пересчёт на каждом кадре строки: пока окно видно, его будит дыхание работающего чата; скрытое окно стоит.
fn eta_word(id: &str, now: u64) -> Option<String> {
    let (from, est) = *ETA.lock().unwrap_or_else(|e| e.into_inner()).get(id)?;
    let left = (i64::from(est) * 60 - now.saturating_sub(from) as i64) as f64 / 60.;
    Some(match left {
        l if l >= 1. => format!("работает · ещё ≈{} мин", l.ceil() as i64),
        l if l > 0. => "работает · меньше минуты".to_string(),
        l => format!("работает · +{} мин к плану", (-l).ceil().max(1.) as i64),
    })
}

#[cfg(test)]
mod eta_tests {
    use super::*;

    #[test]
    fn eta_from_turn() {
        assert_eq!(unix_secs("1970-01-02T00:00:01.5Z"), Some(86401));
        assert_eq!(unix_secs("2026-12-12T07:20:13.183Z"), Some(1797060013));
        let tail = concat!(
            r#"{"type":"user","timestamp":"2026-12-12T07:00:00Z","message":{"content":"старое"}}"#, "\n",
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"≈9 мин"}]}}"#, "\n",
            r#"{"type":"user","timestamp":"2026-12-12T07:20:13Z","message":{"content":"новое"}}"#, "\n",
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"≈5 мин\nделаю"}]}}"#, "\n",
            r#"{"type":"user","message":{"content":[{"type":"tool_result","content":"x"}]}}"#, "\n",
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"факт ≈2 мин"}]}}"#, "\n",
        );
        assert_eq!(turn_eta(tail), Some((1797060013, 5)));
        let tool = concat!(
            r#"{"type":"user","timestamp":"2026-12-12T07:20:13Z","message":{"content":"новое"}}"#, "\n",
            r#"{"type":"user","message":{"content":[{"type":"tool_result","content":"≈4 мин (chat: твои «10» × 0.24 по 20 замерам)"}]}}"#, "\n",
        );
        assert_eq!(turn_eta(tool), Some((1797060013, 4)));
        // ход без оценки — ничего
        assert_eq!(turn_eta(r#"{"type":"user","timestamp":"2026-12-12T07:20:13Z","message":{"content":"x"}}"#), None);
        ETA.lock().unwrap().insert("t".into(), (1000, 5));
        assert_eq!(eta_word("t", 1000 + 150).as_deref(), Some("работает · ещё ≈3 мин"));
        assert_eq!(eta_word("t", 1000 + 290).as_deref(), Some("работает · меньше минуты"));
        assert_eq!(eta_word("t", 1000 + 420).as_deref(), Some("работает · +2 мин к плану"));
    }
}

// shortcut: копия приватной attention::transcript_tail (файл не мой); сделать её там pub(crate) и убрать эту.
fn transcript_tail(claude: &Path, id: &str) -> Option<String> {
    transcript_tail_n(claude, id, 256 * 1024)
}

fn transcript_tail_n(claude: &Path, id: &str, bytes: u64) -> Option<String> {
    use std::io::{Read as _, Seek as _, SeekFrom};
    let name = format!("{id}.jsonl");
    let path = std::fs::read_dir(claude.join("projects"))
        .ok()?
        .flatten()
        .map(|d| d.path().join(&name))
        .find(|p| p.is_file())?;
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    f.seek(SeekFrom::Start(len.saturating_sub(bytes))).ok()?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf).ok()?;
    Some(String::from_utf8_lossy(&buf).into_owned())
}

// 1205d:app
#[cfg(test)]
mod proto_tests {
    use super::*;

    #[test]
    fn sweep_waits_three_days_or_ten_minutes_for_agent_chats() {
        let now = 10_000_000;
        assert!(!super::sweep_due(now - 2 * 86_400, now, false));
        assert!(super::sweep_due(now - 3 * 86_400 - 1, now, false));
        assert!(!super::sweep_due(now - 300, now, true));
        assert!(super::sweep_due(now - 601, now, true));
    }

    #[test]
    fn days_split_at_local_midnight() {
        let today = day_start(1_700_000_000);
        let yesterday = day_start(today - 1);
        assert!((82_800..=90_000).contains(&(today - yesterday)), "{}", today - yesterday);
        assert_eq!(day_start(today + 3600), today);
        assert_eq!(day_of(0, today), 0);
        assert_eq!(day_of(today + 5, today), 0);
        assert_eq!(day_of(today - 1, today), 1);
        assert_eq!(day_of(yesterday, today), 1);
        assert_eq!(day_of(yesterday - 1, today), 2);
        assert_eq!(row_time(0, today), "");
    }

    #[test]
    fn the_card_tells_the_time_left_and_the_reset() {
        assert_eq!(left_words(0, 100), "");
        assert_eq!(left_words(100, 200), "");
        assert_eq!(left_words(3 * 3600 + 42 * 60, 0), "≈ 3 ч 42 мин");
        assert_eq!(left_words(3600, 0), "≈ 1 ч");
        assert_eq!(left_words(30, 0), "≈ 1 мин");
        // A fixed clock: 1970-01-01 was a Thursday (4); no zone.
        let utc = |t: i64| Some((((t / 86400 + 4) % 7) as usize, (t % 86400 / 3600) as i32, (t % 3600 / 60) as i32));
        let now = 20 * 3600;
        let label = chats_overseer::reset_label(now + 3 * 3600 + 30 * 60, now, utc);
        assert_eq!(reset_words(label), "до обновления в 23:30");
        assert_eq!(reset_words(String::new()), "");
    }
}

/// The ring's box and its stroke, px.
const RING: f32 = 40.;
const RING_STROKE: f32 = 6.;

/// A ring of `track`, `share` of it (0–1) in `fill`, clockwise from the top.
fn ring(share: f32, track: Hsla, fill: Hsla) -> impl IntoElement {
    let share = share.clamp(0., 1.);
    gpui::canvas(
        |_, _, _| {},
        move |b, _, window, _| {
            let r = (b.size.width.min(b.size.height).as_f32() - RING_STROKE) / 2.;
            let c = b.center();
            let at = |a: f32| gpui::point(c.x + px(r * a.cos()), c.y + px(r * a.sin()));
            let arc = |from: f32, to: f32| {
                let mut p = gpui::PathBuilder::stroke(px(RING_STROKE));
                p.move_to(at(from));
                // In halves: one arc command cannot close a whole circle.
                for end in [(from + to) / 2., to] {
                    p.arc_to(gpui::point(px(r), px(r)), px(0.), false, true, at(end));
                }
                p.build().ok()
            };
            let top = -std::f32::consts::FRAC_PI_2;
            let turn = std::f32::consts::TAU;
            if let Some(p) = arc(top, top + turn) {
                window.paint_path(p, track);
            }
            if share > 0.005 {
                if let Some(p) = arc(top, top + turn * share) {
                    window.paint_path(p, fill);
                }
            }
        },
    )
    .size(px(RING))
    .flex_shrink_0()
}

/// How often the 5-hour limit is noted for the card's bars, s.
const SAMPLE_EVERY: i64 = 120;
const WINDOW: i64 = 5 * 3600;
const BARS: usize = 12;

/// Notes the 5-hour limit when the last note is old enough; a new window
/// drops what the old one gathered.
fn note_sample(trail: &mut Vec<(i64, f32)>, l: Limit, now: i64) {
    if l.reset <= now {
        trail.clear();
        return;
    }
    trail.retain(|&(t, _)| t >= l.reset - WINDOW);
    if trail.last().is_none_or(|&(t, _)| now - t >= SAMPLE_EVERY) {
        trail.push((now, l.pct));
    }
}

/// The window cut in BARS slices, each the highest share read in it, up to
/// the last slice read. Fewer than three readings: no bars at all.
fn usage_bars(trail: &[(i64, f32)], reset: Option<i64>) -> Vec<f32> {
    let Some(reset) = reset.filter(|_| trail.len() >= 3) else {
        return Vec::new();
    };
    let start = reset - WINDOW;
    let slice = WINDOW / BARS as i64;
    let mut out = vec![0f32; BARS];
    let mut last = 0;
    for &(t, pct) in trail {
        let i = (((t - start) / slice).max(0) as usize).min(BARS - 1);
        out[i] = out[i].max(pct);
        last = last.max(i);
    }
    // A slice with no reading keeps the share before it: usage never falls.
    for i in 1..=last {
        out[i] = out[i].max(out[i - 1]);
    }
    out.truncate(last + 1);
    out
}

/// 40с, 3м, 1ч 5м.
fn took(s: u64) -> String {
    match s {
        s if s < 60 => format!("{s}с"),
        s if s < 3600 => format!("{}м", s / 60),
        s => format!("{}ч {}м", s / 3600, s / 60 % 60),
    }
}

/// The graph a chat's subchats are nodes of: a run still going wins over a
/// finished one, so the line says what is happening now.
fn graph_under<'a>(
    filed: &'a HashMap<String, Filed>,
    progress: &'a HashMap<String, Progress>,
    id: &str,
) -> Option<(&'a str, &'a Progress)> {
    filed
        .values()
        .filter(|f| f.parent == id)
        .filter_map(|f| {
            let run = f.run.as_deref()?;
            Some((run, progress.get(run)?))
        })
        .max_by_key(|(_, p)| p.status == "идёт")
}

/// The rest of the graph, for the tooltip: its name, the tokens, the dollars.
fn graph_details(graph: Option<(&str, &Progress)>) -> Vec<SharedString> {
    let Some((run, p)) = graph else {
        return Vec::new();
    };
    let mut out = vec![SharedString::from(format!(
        "граф {run}: готово {} из {} шагов",
        p.done, p.total
    ))];
    if !p.now.is_empty() {
        out.push(p.now.clone().into());
    }
    if p.tokens > 0 {
        out.push(format!("{} ток", tokens_short(p.tokens as f32)).into());
    }
    if p.usd > 0. {
        out.push(format!("${:.2}", p.usd).into());
    }
    out
}

/// 340k, 1M: a count of tokens in as few figures as tell it.
fn tokens_short(n: f32) -> String {
    match n {
        n if n >= 999_500. => {
            let m = format!("{:.1}", n / 1e6);
            format!("{}M", m.trim_end_matches(".0"))
        }
        n => format!("{:.0}k", n / 1e3),
    }
}

/// Whether a chat that is idle has been so for long enough, with nothing typed
/// into it since its last turn began that closing it would lose.
fn rested((began, ended): (Instant, Instant), typed: Option<Instant>, now: Instant) -> bool {
    now.duration_since(ended) >= REST && typed.is_none_or(|t| t <= began)
}

fn to_trash(claude: &Path, home: &Path, id: &str) -> std::io::Result<()> {
    let name = format!("{id}.jsonl");
    for dir in std::fs::read_dir(claude.join("projects"))? {
        let from = dir?.path().join(&name);
        if !from.is_file() {
            continue;
        }
        let to = home.join(".Trash").join(&name);
        if to.exists() {
            return Err(std::io::Error::other("в Корзине уже есть такой файл"));
        }
        return std::fs::rename(from, to);
    }
    // A chat that never said a word has no history to move.
    Ok(())
}

/// A window past its reset has started over, whoever last reported it.
fn live_limit(l: Limit, now: i64) -> Limit {
    if l.reset > 0 && l.reset <= now {
        return Limit { pct: 0., reset: 0 };
    }
    l
}

/// What a chat row shows at a glance, loudest first (DESIGN-1205 rule 2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Look {
    /// Waits on you: for an answer, for its parent, or a launch that stalled.
    Waiting,
    /// Finished a turn nobody has read yet.
    Unread,
    Working,
    Open,
    Closed,
}

// 1205b:read how long a chat stays in front before its mark goes
const READ_AFTER: Duration = Duration::from_secs(1);

/// Whether a chat counts as read: its pane is on screen in the active window
/// (`shown`) for `READ_AFTER`. One that waits on you is read only by an answer.
/// 1205b:fix: whether something lies over the terminal: a document surface
/// that fills the window (docked beside it, it covers nothing), settings, or
/// the stats page.
fn covers(document: bool, docked: bool, settings: bool, stats: bool) -> bool {
    settings || stats || (document && !docked)
}

/// Seconds since the keyboard or mouse was last touched, in any app.
fn idle_secs() -> f64 {
    #[cfg(all(target_os = "macos", not(test)))]
    {
        #[link(name = "CoreGraphics", kind = "framework")]
        unsafe extern "C" {
            fn CGEventSourceSecondsSinceLastEventType(state: i32, kind: u32) -> f64;
        }
        // Combined session state, any input event.
        unsafe { CGEventSourceSecondsSinceLastEventType(0, u32::MAX) }
    }
    #[cfg(not(all(target_os = "macos", not(test))))]
    0.
}

/// 1205b:fix: this long without input, the user is not looking.
fn away(idle_secs: f64) -> bool {
    idle_secs >= 120.
}

fn is_read(status: Option<ChatStatus>, shown: bool, shown_for: Duration) -> bool {
    shown && status != Some(ChatStatus::Waiting) && shown_for >= READ_AFTER
}

fn look(status: Option<ChatStatus>, unread: bool, asking: bool, stuck: bool) -> Look {
    if status == Some(ChatStatus::Waiting) || asking || stuck {
        return Look::Waiting;
    }
    match status {
        Some(ChatStatus::Busy) => Look::Working,
        _ if unread => Look::Unread,
        Some(ChatStatus::Shell) => Look::Working,
        Some(_) => Look::Open,
        None => Look::Closed,
    }
}

/// The one thing at the right edge of a chat row, and whether it calls for
/// you: "ждёт", a graph's "2/3", time at work, or "готово".
fn row_meta(
    waiting: bool,
    graph: Option<(u64, u64)>,
    worked: Option<u64>,
    finished: bool,
) -> Option<(String, bool)> {
    if waiting {
        return Some(("ждёт".into(), true));
    }
    if let Some((done, total)) = graph {
        return Some((format!("{done}/{total}"), false));
    }
    if let Some(s) = worked {
        return Some((took(s), false));
    }
    finished.then(|| ("готово".into(), false))
}

/// Whether a folder kept in `kept` is shown in workspace `here`. One whose
/// workspace is gone is shown in all, not lost with it.
fn in_space(kept: Option<&String>, here: &str, spaces: &HashSet<String>) -> bool {
    kept.is_none_or(|s| s == here || !spaces.contains(s))
}

/// `all` with the ones in `shown` in that order, and the rest where they were.
fn reseat(all: Vec<String>, shown: &[String]) -> Vec<String> {
    let mut next = shown.iter();
    all.into_iter()
        .map(|k| match shown.contains(&k) {
            true => next.next().cloned().unwrap_or(k),
            false => k,
        })
        .collect()
}

/// The folders with `name` put where it is held: of the places it could take
/// among the others, the one nearest `y` from their top. It does not depend on
/// where the gap is drawn, so a tall folder cannot jump back and forth, and the
/// place it has (`now`) is kept until another is nearer by more than a shaky
/// hand.
fn carried_order(sizes: &[(String, f32)], name: &str, y: f32, now: Option<usize>) -> Vec<String> {
    const GRIP: f32 = 16.;
    let off = |start: f32, at: usize| {
        (start + HEADER / 2. - y).abs() - if now == Some(at) { GRIP } else { 0. }
    };
    let mut order: Vec<String> = Vec::with_capacity(sizes.len());
    let mut best = (f32::MAX, 0);
    let mut start = 0.;
    for (key, height) in sizes.iter().filter(|(k, _)| k != name) {
        let far = off(start, order.len());
        if far < best.0 {
            best = (far, order.len());
        }
        order.push(key.clone());
        start += height + FOLDER_GAP;
    }
    if off(start, order.len()) < best.0 {
        best.1 = order.len();
    }
    if order.len() < sizes.len() {
        order.insert(best.1, name.to_string());
    }
    order
}

const MARK: f32 = kit::MARK;

/// How far above its row a nesting line starts: the first one under a chat
/// reaches up to that chat's mark, the rest only close the gap between rows.
fn hang(first: bool) -> f32 {
    if first { ROW / 2. - MARK / 2. - 1. } else { 1. }
}

/// Where a new chat goes.
#[derive(Clone)]
struct Where {
    folder: String,
    parent: Option<String>,
    cwd: Option<PathBuf>,
}

fn new_chat_items(menu: PopupMenu, at: &Where, app: &WeakEntity<Tty7App>, cx: &App) -> PopupMenu {
    let ink = cx.theme().muted_foreground;
    [(CLIAgent::Pi, "Чат pi"), (CLIAgent::Claude, "Чат Claude")]
        .into_iter()
        .fold(menu, |menu, (agent, label)| {
            let at = at.clone();
            menu.item(
                item(label, app, move |this, window, cx| {
                    this.new_chat(agent, &at, window, cx)
                })
                .icon(mark(agent, ink)),
            )
        })
}

/// A plus that asks whose chat to start. The row under it is not clicked.
fn new_chat_button(
    id: SharedString,
    at: Where,
    app: &WeakEntity<Tty7App>,
) -> AnyElement {
    let tip = match at.parent {
        Some(_) => "Новый подчат",
        None => "Новый чат в папке",
    };
    let app = app.clone();
    div()
        .flex_shrink_0()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            Button::new(id)
                .icon(IconName::Plus)
                .ghost()
                .xsmall()
                .accessible_label(tip)
                .tooltip(tip)
                .dropdown_menu(move |menu, _, cx| new_chat_items(menu, &at, &app, cx)),
        )
        .into_any_element()
}

fn mark(agent: CLIAgent, color: Hsla) -> Icon {
    let path = match agent {
        CLIAgent::Pi => "icons/agents/pi.svg",
        _ => "icons/agents/claude.svg",
    };
    Icon::empty()
        .path(path)
        // Pi's mark fills its box, Claude's star does not.
        .size(px(if agent == CLIAgent::Pi { MARK - 2. } else { MARK }))
        .flex_shrink_0()
        .text_color(color)
}

#[allow(clippy::too_many_arguments)]
fn folder_menu(
    menu: PopupMenu,
    key: &str,
    custom: bool,
    away: bool, // 1205b:folders: drawn in the archive

    cwd: Option<PathBuf>,
    app: &WeakEntity<Tty7App>,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let rename = key.to_string();
    let spaces = named_spaces(cx);
    let (space_key, space_app) = (key.to_string(), app.clone());
    let remove = key.to_string();
    let mut menu = menu.min_w(px(200.));
    if let Some(cwd) = cwd {
        let shell = cwd.clone();
        let at = Where {
            folder: key.to_string(),
            parent: None,
            cwd: Some(cwd),
        };
        menu = new_chat_items(menu, &at, app, cx)
            .item(item(
                "Терминал здесь",
                app,
                move |this, window, cx| this.new_tab_at(shell.clone(), window, cx),
            ))
            .separator();
    }
    menu = menu
        .item(item(
            "Переименовать",
            app,
            move |this, window, cx| {
                this.rename_in_sidebar(Renamed::Folder(rename.clone()), window, cx)
            },
        ))
        .item(item("Новая папка", app, |this, window, cx| {
            this.new_folder(window, cx)
        }));
    if spaces.len() > 1 {
        menu = menu.separator().submenu(
            "Рабочая область",
            window,
            cx,
            move |menu, _, _| {
                let key = space_key.clone();
                let menu = menu.item(item("Во всех", &space_app, move |this, _, cx| {
                    this.keep_folder_in(&key, None, cx)
                }));
                spaces.iter().fold(menu, |menu, (id, name)| {
                    let (key, id) = (space_key.clone(), *id);
                    menu.item(item(name.clone(), &space_app, move |this, _, cx| {
                        this.keep_folder_in(&key, Some(id), cx)
                    }))
                })
            },
        );
    }
    let shelve = key.to_string();
    menu = menu.separator().item(if away {
        // 1205b:folders
        item("Вернуть из архива", app, move |this, _, cx| this.unshelve_folder(&shelve, cx))
    } else {
        item("В архив этой области", app, move |this, _, cx| this.shelve_folder(&shelve, cx))
    });
    if custom {
        menu = menu.separator().item(item(
            "Убрать папку (чаты останутся)",
            app,
            move |this, _, cx| {
                this.arrange_chats(cx, |a| {
                    a.groups.remove(&remove);
                    a.labels.remove(&remove);
                    a.assign.retain(|_, g| *g != remove);
                })
            },
        ));
    }
    menu
}

fn chat_menu(
    menu: PopupMenu,
    id: &str,
    app: &WeakEntity<Tty7App>,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let Some(this) = app.upgrade() else {
        return menu;
    };
    let open = cx.entity().downgrade();
    this.update(cx, |this, _| this.chats.menu_chat = Some((id.to_string(), open)));
    let (folders, mates, here, pinned, held) = {
        let c = &this.read(cx).chats;
        let folders: Vec<(String, SharedString)> = c
            .folders()
            .into_iter()
            .map(|g| (g.clone(), c.label(&g)))
            .collect();
        let group = c.chat(id).map(|chat| c.group(chat));
        let mut mates: Vec<(bool, String, SharedString)> = c
            .list
            .iter()
            .filter(|m| m.session.id != id)
            .filter(|m| !c.archived(&m.session.id))
            .map(|m| (Some(c.group(m)) != group, m.session.id.clone(), c.name(m)))
            .collect();
        // Those of its own folder first.
        mates.sort_by_key(|m| m.0);
        let mates: Vec<(String, SharedString)> =
            mates.into_iter().take(16).map(|m| (m.1, m.2)).collect();
        let here = c.live.get(id).is_some_and(|l| l.pane.is_some());
        // 1205b:folders: a chat of a folder in the archive here.
        let space = this.read(cx).workspace.to_string();
        let held = group.as_ref().is_some_and(|g| c.arr.in_archive(g, id, &space));
        (folders, mates, here, c.arr.pinned.contains(id), held)
    };
    let own = || id.to_string();
    let (open, rename, fork, archive, close) = (own(), own(), own(), own(), own());
    let (move_id, nest_id, pin, unread, delete) = (own(), own(), own(), own(), own());
    let finder = own();
    let (move_app, nest_app, more) = (app.clone(), app.clone(), app.clone());
    let menu = menu
        .min_w(px(200.))
        .item(item("Открыть", app, move |this, window, cx| {
            this.open_chat(&open, window, cx)
        }))
        .item(item(
            if pinned {
                "Открепить"
            } else {
                "Закрепить"
            },
            app,
            move |this, _, cx| {
                this.arrange_chats(cx, |a| {
                    if !a.pinned.remove(&pin) {
                        a.pinned.insert(pin.clone());
                    }
                })
            },
        ))
        .item(item(
            "Переименовать",
            app,
            move |this, window, cx| {
                this.rename_in_sidebar(Renamed::Chat(rename.clone()), window, cx)
            },
        ))
        .item(item("Открыть папку в Finder", app, move |this, window, cx| {
            match this.chats.chat(&finder).and_then(|c| c.session.cwd.clone()) {
                Some(dir) if dir.is_dir() => cx.open_with_system(&dir),
                _ => window.push_notification("Папки этого чата больше нет", cx),
            }
        }))
        .separator()
        .submenu(
            "Переместить в папку",
            window,
            cx,
            move |menu, _, _| {
                folders.iter().fold(menu, |menu, (key, label)| {
                    let (id, key) = (move_id.clone(), key.clone());
                    menu.item(item(label.clone(), &move_app, move |this, _, cx| {
                        this.file_chat(&id, &key, cx)
                    }))
                })
            },
        )
        .item(if held {
            // 1205b:folders
            item("Вернуть из архива", app, move |this, _, cx| this.bring_back_chat(&archive, cx))
        } else {
            // The action only puts the key on the right; the click still runs the handler.
            item("Архивировать", app, move |this, window, cx| this.archive_chat(&archive, window, cx))
                .action(Box::new(ArchiveMenuChat))
        })
        .separator()
        .submenu("Ещё", window, cx, move |menu, window, cx| {
            let menu = menu
                .item(item("Отметить непрочитанным", &more, {
                    let unread = unread.clone();
                    move |this: &mut Tty7App, _: &mut Window, cx: &mut Context<Tty7App>| {
                        this.chats.unread.insert(unread.clone());
                        cx.notify();
                    }
                }))
                .item(item("Создать форк", &more, {
                    let fork = fork.clone();
                    move |this: &mut Tty7App, window: &mut Window, cx: &mut Context<Tty7App>| {
                        let Some((agent, cwd)) = this
                            .chats
                            .chat(&fork)
                            .map(|c| (c.session.agent, c.session.cwd.clone()))
                        else {
                            return;
                        };
                        if agent != CLIAgent::Claude {
                            window.push_notification("Форк есть только у чатов Claude", cx);
                            return;
                        }
                        this.resume_session(agent, &fork, cwd, true, window, cx);
                    }
                }));
            let (nest_id, nest_app, mates) = (nest_id.clone(), nest_app.clone(), mates.clone());
            menu.submenu("Вложить в", window, cx, move |menu, _, _| {
                let id = nest_id.clone();
                let menu = menu.item(item(
                    "Самостоятельный",
                    &nest_app,
                    move |this, _, cx| {
                        this.arrange_chats(cx, |a| {
                            a.parents.insert(id.clone(), String::new());
                        })
                    },
                ));
                mates.iter().fold(menu, |menu, (mate, label)| {
                    let (id, mate) = (nest_id.clone(), mate.clone());
                    menu.item(item(label.clone(), &nest_app, move |this, window, cx| {
                        this.nest_chat(&id, &mate, window, cx)
                    }))
                })
            })
        });
    // An open chat is closed on the way: no need to do that by hand first.
    let menu = menu.item(item(
        "Удалить в Корзину",
        app,
        move |this, window, cx| this.trash_chat(&delete, window, cx),
    ));
    if !here {
        return menu;
    }
    menu.item(item("Закрыть", app, move |this, window, cx| {
        this.close_chat(&close, window, cx)
    }))
}

#[cfg(test)]
mod tests {
    // 1205d:app
    #[test]
    fn subchats_count_in_words() {
        let got: Vec<String> = [1, 2, 5, 11, 12, 21, 24, 111].map(super::subchats).into();
        assert_eq!(got, ["1 подчат", "2 подчата", "5 подчатов", "11 подчатов", "12 подчатов", "21 подчат", "24 подчата", "111 подчатов"]);
    }

    use super::*;

    fn node(parent: &str, run: Option<&str>) -> Filed {
        Filed {
            id: format!("id-{parent}-{run:?}"),
            name: "node".to_string(),
            kind: "deepseek".to_string(),
            parent: parent.to_string(),
            cwd: "/w".into(),
            run: run.map(str::to_string),
            updated: 0,
            card: None,
            model: String::new(),
            created: 0.,
        }
    }

    #[test]
    fn the_graph_under_a_chat_is_the_one_still_going() {
        let mut filed = HashMap::new();
        for f in [
            node("p", Some("old")),
            node("p", Some("live")),
            node("other", Some("elsewhere")),
        ] {
            filed.insert(f.id.clone(), f);
        }
        let progress = HashMap::from([
            (
                "old".to_string(),
                Progress {
                    status: "готов".to_string(),
                    done: 3,
                    total: 3,
                    ..Progress::default()
                },
            ),
            (
                "live".to_string(),
                Progress {
                    status: "идёт".to_string(),
                    done: 1,
                    total: 2,
                    now: "img чинит 3".to_string(),
                    tokens: 59_000_000,
                    usd: 4.39,
                },
            ),
        ]);
        let (run, p) = graph_under(&filed, &progress, "p").expect("a graph is found");
        assert_eq!(run, "live");
        assert_eq!(row_meta(false, Some((p.done, p.total)), Some(400), false), Some(("1/2".into(), false)));
        let tip = graph_details(Some((run, p))).join(" · ");
        assert_eq!(tip, "граф live: готово 1 из 2 шагов · img чинит 3 · 59M ток · $4.39");
        // A chat with no graph under it, or a run with no state file yet.
        assert_eq!(graph_under(&filed, &progress, "none"), None);
        assert_eq!(graph_under(&filed, &HashMap::new(), "p"), None);
        assert!(graph_details(None).is_empty());
    }

    // 1205b:auto
    #[test]
    fn a_subchat_lives_under_its_parent_and_makes_no_folder() {
        let chat = |id: &str, cwd: &str, parent: Option<&str>| Chat {
            session: PastSession {
                agent: CLIAgent::Claude,
                id: id.to_string(),
                cwd: Some(cwd.into()),
                title: id.to_string(),
                branch: None,
                updated: 0,
            },
            parent: parent.map(str::to_string),
        };
        let mut c = Chats { home: "/h".into(), ..Chats::default() };
        c.list = vec![
            chat("main", "/h/work", None),
            chat("sub", "/h/Study", Some("main")),
            chat("lost", "/h/Study", Some("gone")),
            chat("fork", "/h/Study", Some("main")),
        ];
        for id in ["sub", "lost"] {
            let mut f = node("x", None);
            (f.id, f.parent) = (id.to_string(), if id == "sub" { "main" } else { "gone" }.into());
            c.filed.insert(id.to_string(), f);
        }
        assert_eq!(c.group(&c.list[1]), "work");
        assert!(c.stray("lost") && !c.stray("sub") && !c.stray("fork"));
        // A fork is the user's own chat: it keeps the folder it works in.
        assert_eq!(c.group(&c.list[3]), "Study");
        assert_eq!(c.folders().iter().filter(|f| *f == "Study").count(), 1);
        // Moved by hand, it goes where it was put.
        c.arr.assign.insert("sub".into(), "Study".into());
        assert_eq!(c.group(&c.list[1]), "Study");
        // Without the fork, nothing brings the Study folder back.
        c.arr.assign.clear();
        c.list.pop();
        assert_eq!(c.folders(), ["work"]);
    }

    // 1205b:folders
    #[test]
    fn the_archive_keeps_folders_whole_and_loose_chats_loose() {
        let chat = |id: &str, parent: Option<&str>| Chat {
            session: PastSession {
                agent: CLIAgent::Claude,
                id: id.to_string(),
                cwd: Some(if id == "x" { "/h/other" } else { "/h/f" }.into()),
                title: id.to_string(),
                branch: None,
                updated: 0,
            },
            parent: parent.map(str::to_string),
        };
        let mut c = Chats { home: "/h".into(), ..Chats::default() };
        c.list = vec![chat("a", None), chat("a1", Some("a")), chat("b", None), chat("x", None), chat("orphan", None)];
        c.arr.parents.insert("orphan".into(), "gone".into());
        let ids = |m: Option<&Vec<usize>>| -> Vec<String> {
            m.into_iter().flatten().map(|&i| c.list[i].session.id.clone()).collect()
        };
        // The whole folder away: it lies in the archive with its chats, nested.
        c.arr.shelve("f", "w", &[]);
        let (list, away) = c.by_folder("w");
        assert!(!list.contains_key("f"));
        assert_eq!(ids(away.get("f")), ["a", "a1", "b"]);
        let folder = c.folder("f".into(), away["f"].clone(), Some(3));
        let depth: Vec<usize> = folder.rows.iter().map(|r| r.1).collect();
        assert_eq!(depth, [0, 1, 0], "the subchat under its parent");
        // Another workspace keeps it in its list.
        assert_eq!(ids(c.by_folder("v").0.get("f")), ["a", "a1", "b"]);
        // One chat back on its own: in the list, the rest stays away.
        c.arr.bring_back("b", "f", "w");
        let (list, away) = c.by_folder("w");
        assert_eq!((ids(list.get("f")), ids(away.get("f"))), (vec!["b".into()], vec!["a".into(), "a1".into()]));
        // 1205b:fix: a subchat whose parent is gone lies in the archive, no folder.
        assert!(c.stray("orphan") && c.archive_row("orphan") && !c.archive_row("a"));
        let (list, away) = c.by_folder("w");
        assert!(ids(list.get("f")).iter().chain(&ids(away.get("f"))).all(|i| i != "orphan"));
        // A chat put away alone is loose: in neither folder.
        c.arr.archived.insert("x".into());
        let (list, away) = c.by_folder("w");
        assert!(!list.contains_key("other") && !away.contains_key("other"));
        c.arr.bring_back("x", "other", "w");
        assert_eq!(ids(c.by_folder("w").0.get("other")), ["x"]);
        // The whole folder back.
        c.arr.unshelve("f", "w");
        assert_eq!(ids(c.by_folder("w").0.get("f")), ["a", "a1", "b"]);
    }

    #[test]
    fn a_folder_is_in_its_workspace_and_never_in_none() {
        let spaces = HashSet::from(["w".to_string(), "s".to_string()]);
        let kept = |k: &str| in_space(Some(&k.to_string()), "w", &spaces);
        assert!(kept("w") && !kept("s") && kept("gone"));
        assert!(in_space(None, "w", &spaces));
        let all = ["a", "b", "c", "d"].map(String::from).to_vec();
        let shown = ["d", "a"].map(String::from);
        assert_eq!(reseat(all, &shown), ["d", "b", "c", "a"]);
    }

    #[test]
    fn a_folder_goes_where_it_is_held() {
        let sizes = [("a", 26.), ("b", 300.), ("c", 26.)].map(|(k, h)| (k.to_string(), h));
        let at = |y| carried_order(&sizes, "a", y, None);
        assert_eq!(at(-50.), ["a", "b", "c"]);
        assert_eq!(at(140.), ["a", "b", "c"], "not yet past the tall one");
        assert_eq!(at(200.), ["b", "a", "c"]);
        assert_eq!(at(900.), ["b", "c", "a"]);
        assert_eq!(carried_order(&sizes, "x", 0., None), ["a", "b", "c"]);
        // Held over the middle of a neighbour it stays in the place it has.
        for (now, want) in [(0, ["a", "b", "c"]), (1, ["b", "a", "c"])] {
            let sizes = ["a", "b", "c"].map(|k| (k.to_string(), 30.));
            for y in [29., 31., 33.] {
                assert_eq!(carried_order(&sizes, "a", y, Some(now)), want);
            }
        }
    }

    #[test]
    fn a_chat_with_no_history_yet_is_listed_once() {
        let live = |pane| LiveChat {
            pid: 1,
            status: ChatStatus::Idle,
            pane,
            cwd: None,
        };
        let running = HashMap::from([
            ("new".to_string(), live(Some(3))),
            ("elsewhere".to_string(), live(None)),
        ]);
        let none = HashSet::new();
        let list = with_new_chats(&[], &running, &HashMap::new(), &none);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].session.id, "new");
        assert_eq!(with_new_chats(&list, &running, &HashMap::new(), &none), list);
        // A closed subchat is left out, unless it runs again.
        let mut old = list[0].clone();
        old.session.id = "old".to_string();
        let closed = HashSet::from(["new".to_string(), "old".to_string()]);
        let scanned = [list[0].clone(), old];
        assert_eq!(with_new_chats(&scanned, &running, &HashMap::new(), &closed), list);
        assert_eq!(hang(false), 1.);
        assert!(hang(true) < ROW / 2. - MARK / 2.);
    }

    #[test]
    fn only_a_chat_left_alone_is_closed() {
        let t0 = Instant::now();
        let at = |s| t0 + Duration::from_secs(s);
        let turn = (at(100), at(200));
        assert!(rested(turn, Some(at(99)), at(200) + REST));
        assert!(rested(turn, None, at(200) + REST));
        assert!(!rested(turn, None, at(199) + REST), "not for long enough");
        assert!(!rested(turn, Some(at(150)), at(200) + REST), "a draft");
    }

    #[test]
    fn a_deleted_chat_is_in_the_trash() {
        let home = tempfile::tempdir().unwrap();
        let claude = home.path().join(".claude");
        let dir = claude.join("projects").join("p");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::create_dir(home.path().join(".Trash")).unwrap();
        std::fs::write(dir.join("a.jsonl"), "x").unwrap();
        to_trash(&claude, home.path(), "a").unwrap();
        assert!(!dir.join("a.jsonl").exists());
        assert!(home.path().join(".Trash/a.jsonl").exists());
        std::fs::write(dir.join("a.jsonl"), "y").unwrap();
        assert!(
            to_trash(&claude, home.path(), "a").is_err(),
            "never over another"
        );
        to_trash(&claude, home.path(), "b").expect("no history, nothing to move");
    }

    #[test]
    fn tokens_are_told_in_short() {
        assert_eq!(tokens_short(339_800.), "340k");
        assert_eq!(tokens_short(999_900.), "1M");
        assert_eq!(tokens_short(1_250_000.), "1.2M");
    }

    #[test]
    fn a_limit_past_its_reset_is_spent_by_nothing() {
        let l = Limit {
            pct: 80.,
            reset: 100,
        };
        assert_eq!(live_limit(l, 99).pct, 80.);
        assert_eq!(live_limit(l, 100).pct, 0.);
    }
}

// 1205:o2: what attention.rs reads of the sidebar; the fields stay private here.
impl Tty7App {
    pub(crate) fn attention_rows(&self, window: &Window, cx: &App) -> Vec<crate::ui::attention::Row> {
        let c = &self.chats;
        let shown = self.shown_chat(window, cx); // 1205b:read
        let mut ids: Vec<&String> = c.live.keys().collect();
        // Sidebar order, so ⌘⇧U walks the chats the way they are listed.
        ids.sort_by_key(|id| c.list.iter().position(|x| &x.session.id == *id).unwrap_or(usize::MAX));
        ids.into_iter()
            .map(|id| {
                let leaf = self.chat_place(id, cx).map(|(_, l)| l);
                crate::ui::attention::Row {
                    id: id.clone(),
                    title: c.chat(id).map_or_else(|| "Claude".to_string(), |chat| c.name(chat).to_string()),
                    status: c.live[id].status,
                    unread: c.unread.contains(id),
                    sub: c.filed.get(id).is_some_and(|f| !f.parent.is_empty()),
                    front: shown.as_deref() == Some(id.as_str()),
                    hooked: leaf.as_ref().is_some_and(|l| l.read(cx).agent_session().is_some_and(|s| s.rich)),
                    leaf: leaf.map(|l| l.entity_id()),
                }
            })
            .collect()
    }
}

/// 1212:term — the glyph Claude Code puts before its pane title: ✳ when idle, a spinner while working.
pub(crate) fn claude_title(title: &str) -> bool {
    matches!(
        title.chars().next(),
        Some('✳' | '✢' | '✶' | '✻' | '✽' | '◐' | '◑' | '◒' | '◓' | '\u{2800}'..='\u{28FF}')
    )
}

#[cfg(test)]
mod claude_title_tests {
    use super::claude_title;

    #[test]
    fn claude_glyphs_mark_a_chat() {
        assert!(claude_title("✳ Дизайн-стек агентов"));
        assert!(claude_title("◑ HANDOFF-1211"));
        assert!(claude_title("⠂ fixing"));
        assert!(!claude_title("zsh"));
        assert!(!claude_title("~/projects"));
        assert!(!claude_title("laptop@mac:~"));
        assert!(!claude_title(""));
    }
}
