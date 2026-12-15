//! 1205d:app — экран оркестратора: главный чат, подчаты, лента сообщений.
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::time::{Instant, SystemTime};
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    App, MouseButton, WeakEntity, Animation, Render, AnimationExt as _, AnyElement, Context, Entity, Hsla, IntoElement, Pixels, Point,
    ElementId, ScrollHandle, SharedString, Subscription, Window, div, prelude::*, px,
};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_component::tooltip::Tooltip;
use gpui_component::{ActiveTheme as _, Icon, IconName, Size, Sizable as _, WindowExt as _, h_flex, v_flex};
use tty7_core::core::chats::local_time;
use tty7_core::core::orch::{self, Event, Node};

use crate::ui::app::Tty7App;
use crate::ui::chat_send::SendFail;
use crate::ui::kit;
use crate::ui::mark::{Dot, Mood, mark};
use crate::ui::orch_graph::{self, Graph, KINDS, MODELS, ROOT};
use crate::ui::screen::Screen;
use crate::ui::theme::motion;

/// Фиолетовый оркестратора: постоянный, не из обоев.
const ORCH: u32 = 0x7a4be0;

#[derive(Clone, Copy, Default, PartialEq)]
enum Tab {
    #[default]
    Feed,
    Diff,
}

#[derive(Default)]
pub(crate) struct State {
    /// Главный чат, чьи данные лежат ниже.
    id: String,
    title: SharedString,
    nodes: Vec<Node>,
    feed: Vec<Event>,
    tab: Tab,
    /// Опрос раз в секунду идёт, пока открыт экран оркестратора.
    polling: bool,
    scroll: ScrollHandle,
    input: Option<(Entity<InputState>, Subscription)>,
    // 1205d:app: второй проход
    /// Лента уже прочитана хоть раз: при входе старые события не летают.
    loaded: bool,
    /// Граф работы (graph.json) и mtime файла, с которым он совпадает.
    graph: Graph,
    graph_mtime: Option<SystemTime>,
    /// Имя узла под мышью ("main" — главный): его события в ленте подсвечены.
    hover: Option<String>,
    /// Показано подтверждение «Остановить».
    stop_ask: bool,
    // 1205d:app: терминал главного чата справа (сплит) и скрыт ли он
    terms: HashMap<String, Entity<crate::terminal::view::TerminalView>>,
    side_hidden: bool,
    /// Номер входа на экран (motion::turn), при котором поле получило фокус.
    entered: Option<usize>,
    /// Ширина ряда графа с прошлого кадра; 0 — ещё не мерили.
    width: Rc<Cell<f32>>,
    /// Имя узла, который переименовывают, поле и подписка на него.
    renaming: Option<(String, Entity<InputState>, Subscription)>,
    /// Прошлые места карточек для въезда при смене графа.
    anim: RefCell<Anim>,
    /// 1205d:app: сообщения в полёте: имя подчата, вниз (от главного) или вверх, когда пришло.
    flows: Vec<(String, bool, Instant)>,
    /// 1205d:app: выбранный блок или провод (Delete удаляет).
    selected: Option<Sel>,
    /// Провод, который тянут мышью: от какого блока и где курсор (в координатах холста).
    drawing: Option<(String, (f32, f32))>,
    /// Граф, каким его знает оркестратор: от него считаются неотправленные правки.
    base: Option<Graph>,
    /// 13.12: граф собран из живых подчатов (graph.json нет или пуст), а не прочитан с диска.
    synth: bool,
    /// Фокус холста: без него Delete не дойдёт.
    focus: Option<gpui::FocusHandle>,
    /// Подчаты, которых nvkv уже поставил на паузу за лимит: второй раз не трогаем.
    stopped: HashSet<String>,
    /// Место холста в окне с прошлого кадра: перевод координат мыши.
    cbounds: Rc<Cell<Option<gpui::Bounds<Pixels>>>>,
}

#[derive(Default)]
struct Anim {
    sig: Vec<(String, Vec<String>)>,
    rev: usize,
    last: HashMap<String, (f32, f32)>,
    from: HashMap<String, (f32, f32)>,
}

// 1205d:app: имена узлов дают оркестратор, а не шаблон
const NAMES: &str = "Узлам дай краткие русские имена по смыслу задачи (title, 1–3 слова, идею блока не меняй без нужды), goal одной строкой и icon из списка search|hammer|eye|merge|check|flask|doc|chat|terminal|star — запиши в graph.json.";
const STOP_TEXT: &str = "Останови работу: закрой подчаты и отчитайся";
const PAUSE_TEXT: &str = "Пауза: останови раздачу, дождись подчатов и отчитайся";
// 1205d:app: разница Паузы и Остановки видна при наведении
const PAUSE_TIP: &str = "Главный чат не раздаёт новые куски, подчаты доделывают начатое";
const STOP_TIP: &str = "Главный чат закрывает подчаты и отчитывается";
/// Поле ввода и плашки над ним не шире этого, как .dock макета.
const DOCK_W: f32 = 720.;
impl Tty7App {
    /// 1205d:app: дом запустил оркестратор — его терминал встаёт справа от графа.
    pub(crate) fn orch_has_term(&self, id: &str) -> bool {
        self.orch_view.terms.contains_key(id)
    }

    /// 1207: свой терминал оркестратора из дома: экран «только чат» показывает его же.
    pub(crate) fn orch_term(&self, id: &str) -> Option<Entity<crate::terminal::view::TerminalView>> {
        self.orch_view.terms.get(id).cloned()
    }

    pub(crate) fn orch_adopt_term(&mut self, id: String, leaf: Entity<crate::terminal::view::TerminalView>) {
        self.orch_view.terms.insert(id, leaf);
    }

    pub(crate) fn render_orch_view(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.orch_view.id != id {
            self.orch_view = State {
                polling: self.orch_view.polling,
                input: self.orch_view.input.take(),
                terms: std::mem::take(&mut self.orch_view.terms),
                focus: self.orch_view.focus.take(),
                stopped: std::mem::take(&mut self.orch_view.stopped),
                id: id.into(),
                ..Default::default()
            };
        }
        if !self.orch_view.polling {
            self.start_orch_poll(window, cx);
        }
        let focus = self.orch_view.focus.get_or_insert_with(|| cx.focus_handle()).clone();
        // 1205d:app: терминал оркестратора: свой, если запущен из дома, иначе вкладка его сессии.
        // Всё управление — словами в этом чате, на экране слева только граф и ход работы.
        let term = self.orch_view.terms.get(id).cloned().or_else(|| self.chat_term(id, cx));
        let (turns, _) = motion::turn(cx.entity_id(), "screen", Screen::Orch(id.into()).key());
        if self.orch_view.entered != Some(turns) {
            self.orch_view.entered = Some(turns);
            match &term {
                Some(t) => {
                    let handle = t.read(cx).focus_handle.clone();
                    window.focus(&handle, cx);
                }
                None => window.focus(&focus, cx),
            }
        }
        let s = &self.orch_view;
        let muted = cx.theme().muted_foreground;
        let dots: Vec<Dot> = s.nodes.iter().map(|n| dot(&n.stage)).collect();
        let title = if s.title.is_empty() { SharedString::from("Оркестратор") } else { s.title.clone() };
        // 1205d:app: состояние по графу: сколько сдали и сколько примерно осталось по темпу сданных
        let done_live = s.nodes.iter().filter(|n| n.stage == "done").count();
        let (total, done) = match s.graph.nodes.is_empty() {
            true => (s.nodes.len(), done_live),
            false => (s.graph.nodes.len(), s.graph.nodes.iter().filter(|n| self.node_stage(n) == "done").count()),
        };
        let started = s.feed.first().map(|e| e.at);
        let state = match (total, s.nodes.is_empty()) {
            (0, _) => "Блоков пока нет".to_string(),
            (m, true) => format!("План · {m} {} · ждёт ответа в чате справа", blocks(m)),
            (m, false) => {
                let eta = started.filter(|_| done > 0 && done < m).map(|t0| {
                    let spent = unix_now().saturating_sub(t0);
                    let rest = spent * (m - done) as u64 / done as u64;
                    format!(" · ещё ≈ {} мин", (rest / 60).max(1))
                });
                format!("Идёт · {done} из {m} сдали{}", eta.unwrap_or_default())
            }
        };
        let head = h_flex()
            .flex_none()
            .h(px(40.))
            .gap(px(12.))
            .child(div().flex_none().size(px(32.)).child(mark("orch-mark", px(32.), Mood::Orch, &dots, cx)))
            .child(div().flex_none().max_w(px(420.)).text_size(px(20.)).font_weight(gpui::FontWeight(kit::W_STRONG)).truncate().child(title))
            .child(div().flex_1().min_w_0().truncate().text_size(px(kit::TEXT_SUB)).text_color(muted).child(state))
            // 1205d:app: чат оркестратора справа прячется и возвращается (то же делает его знак на графе)
            .when(term.is_some(), |h| {
                let hidden = s.side_hidden;
                h.child(
                    Button::new("orch-side")
                        .ghost()
                        .small()
                        .icon(if hidden { IconName::PanelRightOpen } else { IconName::PanelRightClose })
                        .tooltip(if hidden { "Показать чат оркестратора" } else { "Скрыть чат оркестратора" })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.orch_view.side_hidden = !this.orch_view.side_hidden;
                            cx.notify();
                        })),
                )
            });

        let tabs = h_flex().flex_none().gap(px(4.)).children([(Tab::Feed, "Ход работы"), (Tab::Diff, "Изменения")].map(|(t, label)| {
            let on = s.tab == t;
            div()
                .id(label)
                .h(px(32.))
                .px(px(12.))
                .flex()
                .items_center()
                .rounded(px(10.))
                .text_size(px(kit::TEXT_BODY))
                .cursor_pointer()
                .flex_none()
                .text_color(if on { cx.theme().foreground } else { muted })
                .when(on, |d| d.bg(raised(cx)).border_1().border_color(cx.theme().foreground.opacity(kit::CARD_BORDER)))
                .child(label) // 1205d:app: без подписи вкладка схлопывалась в квадрат
                .when(!on, |d| d.hover(|d| d.bg(cx.theme().foreground.opacity(kit::FILL_HOVER))))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.orch_view.tab = t;
                    if t == Tab::Feed {
                        this.orch_view.scroll.scroll_to_bottom();
                    }
                    cx.notify();
                }))
        }));

        let body = v_flex()
            .id("orch-body")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&s.scroll)
            .track_focus(&focus)
            .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, _, cx| {
                // 1205d:app: Delete убирает выбранный блок или связь, Esc снимает выбор; в поле имени клавиши его
                if this.orch_view.renaming.is_some() {
                    return;
                }
                match ev.keystroke.key.as_str() {
                    "backspace" | "delete" => match this.orch_view.selected.take() {
                        Some(Sel::Node(id)) if id == ROOT => this.orch_view.selected = Some(Sel::Node(id)),
                        Some(Sel::Node(id)) => this.graph_edit(cx, |g| g.remove(&id)),
                        Some(Sel::Wire(a, b)) => this.graph_edit(cx, |g| g.disconnect(&a, &b)),
                        None => return,
                    },
                    "escape" if this.orch_view.selected.is_some() => this.orch_view.selected = None,
                    _ => return,
                }
                cx.stop_propagation();
                cx.notify();
            }))
            .px(px(24.))
            .pt(px(20.))
            .pb(px(20.))
            .gap(px(16.))
            .child(head)
            .child(self.orch_graph_panel(cx))
            .child(self.orch_graph_row(cx))
            .child(tabs)
            .child(self.orch_pane(id, cx));

        // 1205d:app: терминал оркестратора справа с делителем, ширину тянут мышью
        match term {
            Some(t) if !self.orch_view.side_hidden => self.term_split(body.into_any_element(), t, cx),
            _ => body.into_any_element(),
        }
    }

    /// 1205d:app — поле как на доме: пилюля 52 px, справа круглая кнопка отправки.
    fn orch_ask(&self, input: &Entity<InputState>, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let orch: Hsla = gpui::rgb(ORCH).into();
        let theme = cx.theme();
        let focused = gpui::Focusable::focus_handle(input.read(cx), cx).is_focused(window);
        let edge = if focused { orch.opacity(0.4) } else { theme.foreground.opacity(kit::CARD_BORDER) };
        let card = raised(cx);
        let send = div()
            .id("orch-send")
            .flex_none()
            .size(px(36.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(orch)
            .cursor_pointer()
            .on_click(cx.listener(|this, _, window, cx| this.orch_submit(window, cx)))
            .child(Icon::new(IconName::ArrowUp).size(px(kit::ICON)).text_color(gpui::white()));
        h_flex()
            .h(px(52.))
            .pl(px(22.))
            .pr(px(kit::GAP))
            .gap(px(kit::GAP))
            .rounded(px(26.))
            .bg(card)
            .border_1()
            .border_color(edge)
            .child(div().flex_1().min_w_0().child(Input::new(input).appearance(false).with_size(Size::Size(px(15. / 0.875)))))
            .child(send)
    }

    /// Enter или кнопка: текст поля уходит главному чату, поле чистится только при удаче.
    fn orch_submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((input, _)) = &self.orch_view.input else { return };
        let input = input.clone();
        let text = input.read(cx).value().trim().to_string();
        if !text.is_empty() && self.orch_send(&text, window, cx) {
            input.update(cx, |s, cx| s.set_value("", window, cx));
        }
    }

    /// Пишет главному чату; не вышло — говорит почему.
    fn orch_send(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let id = self.orch_view.id.clone();
        let why = match self.send_to_chat_why(&id, text, window, cx) {
            Ok(()) => return true,
            Err(SendFail::Empty) => return false,
            Err(SendFail::Asking(q)) => format!("Claude ждёт ответа: {q}. Откройте терминал"),
            Err(SendFail::NoChat) => "Главный чат не запущен в терминале".into(),
        };
        window.push_notification(why, cx);
        false
    }

    fn orch_input(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        if let Some((input, _)) = &self.orch_view.input {
            return input.clone();
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Написать оркестратору"));
        let sub = cx.subscribe_in(&input, window, |this: &mut Tty7App, _, ev, window, cx| {
            if let InputEvent::PressEnter { .. } = ev {
                this.orch_submit(window, cx);
            }
        });
        self.orch_view.input = Some((input.clone(), sub));
        input
    }

    fn start_orch_poll(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.orch_view.polling = true;
        cx.spawn_in(window, async move |app, cx| {
            loop {
                let id = app.update_in(cx, |app, _, _| match &app.screen {
                    Screen::Orch(id) => Some((id.clone(), app.orch_view.graph_mtime)),
                    _ => {
                        app.orch_view.polling = false;
                        None
                    }
                });
                let Ok(Some((id, last))) = id else { return };
                let at = id.clone();
                let (nodes, feed, graph, closed) = cx
                    .background_executor()
                    .spawn(async move {
                        let (n, f) = read(&at);
                        (n, f, read_graph(&at, last), orch_graph::closed(&at))
                    })
                    .await;
                // 1207: оркестратор закрыл себя (orch-shelf close) — экран уходит в чат
                let done = app.update_in(cx, |app, window, cx| match closed {
                    true => app.go_screen(Screen::Chat(id), window, cx),
                    false => app.adopt_orch(id, nodes, feed, graph, window, cx),
                });
                if done.is_err() {
                    return;
                }
                cx.background_executor().timer(crate::ui::power::now().chats_poll).await;
            }
        })
        .detach();
    }

    fn adopt_orch(&mut self, id: String, nodes: Vec<Node>, feed: Vec<Event>, graph: Option<(Graph, Option<SystemTime>)>, window: &mut Window, cx: &mut Context<Self>) {
        // Заголовок ищем один раз на главный чат: recent_chats сортирует все чаты.
        let title = match self.orch_view.title.is_empty() {
            true => self.recent_chats(500).into_iter().find(|(c, _)| *c == id).map(|(_, t)| t).unwrap_or_default(),
            false => self.orch_view.title.clone(),
        };
        let s = &mut self.orch_view;
        if s.id != id {
            return;
        }
        // 1205d:app: вниз листаем на новые события, только если лента уже была долистана до конца:
        // при входе экран сверху (шапка и граф), и читающего шапку не дёргаем
        // 1205d:app: пока страница не прокручивается (max 0), «конец» не считаем: иначе граф уезжает под верх
        let at_end = s.scroll.max_offset().y > px(0.) && s.scroll.offset().y <= -s.scroll.max_offset().y + px(4.);
        if s.loaded && at_end && feed.len() > s.feed.len() && s.tab == Tab::Feed {
            s.scroll.scroll_to_bottom();
        }
        s.loaded = true;
        if let Some((g, m)) = graph {
            s.graph_mtime = m;
            // 1205d:app: граф с диска писал оркестратор (свои правки мы не перечитываем): это и есть его версия
            s.base = Some(g.clone());
            if s.graph != g {
                s.graph = g;
                cx.notify();
            }
            s.synth = false;
        }
        // 13.12: подчаты, запущенные без плана (subchat new), — карточками на графе, а не пустой холст
        if s.synth || s.graph.nodes.is_empty() {
            let g = live_graph(&nodes);
            s.synth = !g.nodes.is_empty();
            if s.graph != g {
                s.graph = g;
                cx.notify();
            }
        }
        // 1205d:app: новые события летят по проводам: от главного вниз, к главному вверх
        if s.loaded && feed.len() > s.feed.len() && s.feed.len() > 0 {
            let at = Instant::now();
            for e in &feed[s.feed.len()..] {
                match (e.from.as_str(), e.to.as_str()) {
                    ("main", to) if to != "main" => s.flows.push((to.to_string(), true, at)),
                    (from, "main") if from != "main" => s.flows.push((from.to_string(), false, at)),
                    _ => {}
                }
            }
        }
        s.flows.retain(|f| f.2.elapsed() < Duration::from_millis(FLOW_MS * 2));
        // Узел, упёршийся в лимит шагов или токенов: пауза один раз и уведомление.
        for (chat, title, why) in orch_graph::over_limit(&s.graph, &nodes, &s.stopped) {
            s.stopped.insert(chat.clone());
            pause_chat(&chat, &format!("nvkv остановил, узел упёрся в лимит графа: {why}"));
            window.push_notification(format!("{title} упёрся в лимит: {why}"), cx);
        }
        if s.nodes != nodes || s.feed != feed || s.title != title {
            (s.nodes, s.feed, s.title) = (nodes, feed, title);
            cx.notify();
        }
    }

    /// Ряд под граф: мерит свою ширину, граф по ней сжимается.
    fn orch_graph_row(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let width = self.orch_view.width.clone();
        h_flex()
            .relative()
            .flex_none()
            .w_full()
            .justify_center()
            .child(
                gpui::canvas(
                    move |b, window, _| {
                        let w = b.size.width.as_f32();
                        if (width.get() - w).abs() > 0.5 {
                            width.set(w);
                            window.on_next_frame(|window, _| window.refresh());
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(self.orch_graph(cx))
    }

    /// 1205d:app — панель над холстом: шаблон, палитра блоков (тянут на холст), правки для оркестратора.
    fn orch_graph_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let app = cx.entity().downgrade();
        let a1 = app.clone();
        let theme = cx.theme();
        let (fg, muted) = (theme.foreground, theme.muted_foreground);
        let tpl = Button::new("g-tpl").label("Шаблон").icon(IconName::ChevronDown).small().outline().dropdown_menu(move |menu, _, _| {
            [("Авто", "auto"), ("Линейный", "linear"), ("Две ветки", "two")].into_iter().fold(menu, |menu, (label, key)| {
                let app = a1.clone();
                menu.item(PopupMenuItem::new(label).on_click(move |_, _, cx| {
                    let _ = app.update(cx, |t, cx| t.graph_edit(cx, |g| *g = orch_graph::template(key)));
                }))
            })
        });
        // Палитра: блок тянут на карточку (встанет после неё) или на пустое место (новая ветка); клик — в конец.
        let chips = KINDS.into_iter().map(|(kind, label)| {
            let icon = Icon::new(icon_name(orch_graph::default_icon(kind))).size(px(14.)).text_color(fg.opacity(0.8));
            let drag = DragKind { kind, label: label.into() };
            div()
                .id(SharedString::from(format!("g-kind-{kind}")))
                .h(px(30.))
                .px(px(10.))
                .flex()
                .items_center()
                .gap(px(6.))
                .rounded(px(9.))
                .bg(kit::card_fill(cx))
                .border_1()
                .border_color(kit::card_line(cx))
                .text_size(px(kit::TEXT_SUB))
                .cursor(gpui::CursorStyle::OpenHand)
                .hover(|d| d.border_color(fg.opacity(0.25)))
                .tooltip(|window, cx| Tooltip::new("Клик — блок под выбранным (без выбора — под оркестратором). Тяните на блок — встанет под ним; на пустое место — ляжет там, без связей").build(window, cx))
                .on_drag(drag, |d, _, _, cx| cx.new(|_| d.clone()))
                .on_click(cx.listener(move |this, _, window, cx| this.graph_add(None, kind, window, cx)))
                .child(icon)
                .child(label)
        });
        // Правки руками копятся; кнопка отдаёт их оркестратору одним сообщением.
        let s = &self.orch_view;
        let changes = orch_graph::changes(&s.base.clone().unwrap_or_default(), &s.graph);
        let dirty = !changes.is_empty();
        let n = changes.len();
        let confirm = dirty.then(|| {
            h_flex()
                .gap(px(6.))
                .child(div().text_size(px(kit::TEXT_SUB)).text_color(muted).child(format!("{n} {}", edits(n))))
                .child(Button::new("g-revert").label("Отменить").small().ghost().on_click(cx.listener(|this, _, _, cx| {
                    let base = this.orch_view.base.clone().unwrap_or_default();
                    this.graph_edit(cx, |g| *g = base);
                })))
                .child(Button::new("g-confirm").label("Отправить оркестратору").small().primary().on_click(cx.listener(|this, _, window, cx| this.graph_confirm(window, cx))))
        });
        let mode = if self.orch_view.graph.mode == "auto" { "Авто: структуру выберет оркестратор" } else { "" };
        v_flex()
            .flex_none()
            .gap(px(10.))
            .child(
                h_flex()
                    .gap(px(kit::GAP))
                    .child(tpl)
                    .child(div().flex_1().min_w_0().truncate().text_size(px(kit::TEXT_SUB)).text_color(muted).child(mode))
                    .children(confirm),
            )
            .child(h_flex().flex_wrap().gap(px(6.)).children(chips))
    }

    /// 1205d:app: правки графа уходят оркестратору словами; после отправки они — новая точка отсчёта.
    fn graph_confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let s = &self.orch_view;
        let changes = orch_graph::changes(&s.base.clone().unwrap_or_default(), &s.graph);
        if changes.is_empty() {
            return;
        }
        let p = orch_graph::path(&s.id).display().to_string();
        let text = format!("Я поправил граф работы ({p}): {}. Перечитай graph.json и работай по нему; если правка задевает уже запущенные блоки, коротко скажи, что меняется.", changes.join("; "));
        if self.orch_send(&text, window, cx) {
            self.orch_view.base = Some(self.orch_view.graph.clone());
            cx.notify();
        }
    }

    /// Правка графа: сразу в graph.json; в демо файл не трогаем.
    fn graph_edit(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Graph)) {
        // 1205d:app: блок, у которого сняли последнюю связь, остаётся там, где стоял, а не прыгает к оркестратору
        let was = self.orch_view.anim.borrow().last.clone();
        let before: HashMap<String, (bool, Option<(f32, f32)>)> = self.orch_view.graph.nodes.iter().map(|n| (n.id.clone(), (!n.needs.is_empty(), n.pos))).collect();
        f(&mut self.orch_view.graph);
        self.orch_view.synth = false;
        for n in &mut self.orch_view.graph.nodes {
            if n.needs.is_empty()
                && let Some((true, p0)) = before.get(&n.id)
                && n.pos == *p0
            {
                n.pos = was.get(&n.id).copied().or(n.pos);
            }
        }
        let id = self.orch_view.id.clone();
        self.orch_view.graph_mtime = if demo_on() {
            Some(SystemTime::UNIX_EPOCH)
        } else {
            let _ = orch_graph::write(&id, &self.orch_view.graph);
            orch_graph::mtime(&id)
        };
        cx.notify();
    }

    /// Новый блок веткой под `under`; None — под выбранным, без выбора — под оркестратором.
    /// 1205d:app: новый блок сразу выбран: следующий клик по палитре ставит блок под ним.
    fn graph_add(&mut self, under: Option<&str>, kind: &str, window: &mut Window, cx: &mut Context<Self>) {
        let at = match (under, &self.orch_view.selected) {
            (Some(x), _) => x.to_string(),
            (None, Some(Sel::Node(x))) => x.clone(),
            _ => ROOT.to_string(),
        };
        let mut nid = String::new();
        self.graph_edit(cx, |g| nid = g.add_under(&at, kind));
        self.graph_picked(nid, kind, window, cx);
    }

    /// Блок из палитры брошен на пустое место: лежит там без связей, пока его не подключат.
    fn graph_add_free(&mut self, kind: &str, window: &mut Window, cx: &mut Context<Self>) {
        let p = self.canvas_point(window);
        let mut nid = String::new();
        self.graph_edit(cx, |g| nid = g.add_free(kind, p));
        self.graph_picked(nid, kind, window, cx);
    }

    fn graph_picked(&mut self, nid: String, kind: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.orch_view.selected = Some(Sel::Node(nid.clone()));
        if let Some(f) = self.orch_view.focus.clone() {
            window.focus(&f, cx);
        }
        if kind == "custom" {
            self.graph_rename(&nid, window, cx);
        }
    }

    /// Где под курсором встанет левый верх карточки, в координатах холста.
    fn canvas_point(&self, window: &Window) -> (f32, f32) {
        let m = window.mouse_position();
        let o = self.orch_view.cbounds.get().map_or(m, |b| b.origin);
        (((m.x - o.x).as_f32() - NW / 2.).max(0.), ((m.y - o.y).as_f32() - NH / 2.).max(0.))
    }

    /// Строка имени прямо на карточке: Enter или уход фокуса сохраняют, Esc отменяет.
    fn graph_rename(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(title) = self.orch_view.graph.nodes.iter().find(|n| n.id == id).map(|n| n.title.clone()) else { return };
        let input = cx.new(|cx| InputState::new(window, cx).default_value(title));
        let sub = cx.subscribe_in(&input, window, |this: &mut Tty7App, input, ev, _, cx| {
            if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                let text = input.read(cx).value().trim().to_string();
                let Some((id, _, _)) = this.orch_view.renaming.take() else { return };
                if !text.is_empty() {
                    this.graph_edit(cx, |g| g.set_title(&id, &text));
                }
                cx.notify();
            }
        });
        input.update(cx, |s, cx| s.focus(window, cx));
        self.orch_view.renaming = Some((id.to_string(), input, sub));
        cx.notify();
    }

    fn graph_run(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let auto = self.orch_view.graph.nodes.is_empty() || self.orch_view.graph.mode == "auto";
        // Файл должен существовать к приходу оркестратора, иначе ему нечего читать и дописывать.
        self.graph_edit(cx, |g| {
            if auto {
                g.mode = "auto".into();
            }
        });
        let p = orch_graph::path(&self.orch_view.id).display().to_string();
        let text = match auto {
            true => format!("Сам выбери структуру работы, запиши узлы в {p} в том же формате и работай по нему: каждый узел — подчат nvkv (скилл subchat), статусы обновляй в файле. {NAMES}"),
            false => format!("Работай по графу {p}: каждый узел — подчат nvkv (скилл subchat) с моделью узла; model auto — выбери сам и запиши в graph.json. Порядок по needs, независимые узлы параллельно. Статус узла (working/done/fail) и имя подчата (chat) обновляй в graph.json сам. {NAMES}"),
        };
        self.orch_send(&text, window, cx);
    }

    /// Состояние узла: у живого подчата из orch::tree, иначе из graph.json.
    fn node_stage(&self, n: &orch_graph::GNode) -> &'static str {
        let live = (!n.chat.is_empty()).then(|| self.orch_view.nodes.iter().find(|x| x.name == n.chat || x.id == n.chat)).flatten();
        match live.map_or(n.status.as_str(), |x| x.stage.as_str()) {
            "working" => "working",
            "asking" => "asking",
            "done" => "done",
            "fail" | "stuck" => "stuck",
            _ => "waiting",
        }
    }

    /// Холст: уровни по needs сверху вниз, провода от зависимости к узлу.
    /// 1205d:app: клик — выбрать (Delete удаляет), блок тянут на другой — встаёт после него,
    /// точку снизу блока тянут на другой — связь; значок блока открывает его чат.
    fn orch_graph(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let s = &self.orch_view;
        let g = &s.graph;
        let l = layout(g, s.width.get());
        let theme = cx.theme();
        let (accent, fg) = (theme.accent, theme.foreground);
        let orchc: Hsla = gpui::rgb(ORCH).into();
        let wire = kit::on_glass(fg.opacity(0.22), cx);
        // 1205d:app: въезд карточек по ревизии структуры графа; от старой позиции, у новых fade
        let now: HashMap<String, (f32, f32)> = g.nodes.iter().zip(&l.cards).map(|(n, r)| (n.id.clone(), (r.x, r.y))).collect();
        let sig: Vec<(String, Vec<String>)> = g.nodes.iter().map(|n| (n.id.clone(), n.needs.clone())).collect();
        let (rev, from) = {
            let a = &mut *s.anim.borrow_mut();
            if a.sig != sig {
                a.from = std::mem::take(&mut a.last);
                a.sig = sig;
                a.rev += 1;
            }
            a.last = now;
            (a.rev, a.from.clone())
        };
        let moving = crate::ui::power::now().animate && !crate::ui::glass::reduce_motion();
        let on_ac = crate::ui::power::power() == crate::ui::power::Power::Ac;
        let animate = moving && rev > 0;
        let place = move |id: &str, r: Rect, child: AnyElement| -> AnyElement {
            let el = div().absolute().left(px(r.x)).top(px(r.y)).w(px(r.w)).h(px(r.h)).child(child);
            if !animate {
                return el.into_any_element();
            }
            let to = (r.x, r.y);
            let from = from.get(id).copied();
            el.with_animation(
                ElementId::Name(format!("g-anim-{id}-{rev}").into()),
                Animation::new(MOVE).with_easing(kit::ease),
                move |d, t| {
                    let (fx, fy) = from.unwrap_or(to);
                    d.left(px(fx + (to.0 - fx) * t)).top(px(fy + (to.1 - fy) * t)).opacity(if from.is_some() { 1. } else { 0.3 + 0.7 * t })
                },
            )
            .into_any_element()
        };
        // Сообщения в полёте и непрерывные точки к работающим блокам.
        let names: Vec<Vec<String>> = g
            .nodes
            .iter()
            .map(|n| {
                let live = s.nodes.iter().find(|x| !n.chat.is_empty() && (x.name == n.chat || x.id == n.chat));
                [Some(n.chat.clone()), live.map(|x| x.name.clone()), live.map(|x| x.id.clone())].into_iter().flatten().filter(|x| !x.is_empty()).collect()
            })
            .collect();
        let fx: Vec<(&'static str, Vec<(bool, Instant)>)> = l
            .ends
            .iter()
            .map(|&j| {
                let stage = self.node_stage(&g.nodes[j]);
                let fl = s.flows.iter().filter(|f| names[j].contains(&f.0)).map(|f| (f.1, f.2)).collect();
                (stage, fl)
            })
            .collect();
        let picked_wire = match &s.selected {
            Some(Sel::Wire(a, b)) => l.pairs.iter().position(|p| p.0 == *a && p.1 == *b),
            _ => None,
        };
        // Провод, который сейчас рисуют мышью: от точки блока до курсора.
        let drawing = s.drawing.clone().filter(|_| cx.has_active_drag()).and_then(|(src, (x, y))| {
            let r = if src == ROOT { l.root } else { g.nodes.iter().position(|n| n.id == src).map(|j| l.cards[j])? };
            let (sx, sy) = (r.x + r.w / 2., r.y + r.h);
            let mid = (sy + y) / 2.;
            Some(vec![(sx, sy), (sx, mid), (x, mid), (x, y)])
        });
        let wires = l.wires.clone();
        let (pulse, flash, lit_wire) = (accent.opacity(0.55), accent, accent);
        let bounds_cell = s.cbounds.clone();
        let paint = gpui::canvas(|_, _, _| {}, move |b, _, window, _| {
            bounds_cell.set(Some(b));
            // 1205d:app: движение только у окна спереди; непрерывные точки ещё и только от сети, на батарее летят лишь сообщения
            let live = moving && window.is_window_active();
            let mut more = false;
            let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
            for (i, (w, (stage, fl))) in wires.iter().zip(&fx).enumerate() {
                let picked = picked_wire == Some(i);
                if let Some(p) = wire_path(w, b.origin, if picked { 2.5 } else { 1.5 }) {
                    window.paint_path(p, if picked { lit_wire } else { wire });
                }
                if !live {
                    continue;
                }
                if on_ac {
                    let ph = (ms % LOOP_MS) as f32 / LOOP_MS as f32;
                    match *stage {
                        "working" => paint_dot(window, b.origin, along(w, ph), 3., pulse),
                        "asking" => paint_dot(window, b.origin, along(w, 1. - ph), 3., pulse),
                        _ => {}
                    }
                    more |= matches!(*stage, "working" | "asking");
                }
                for (down, at) in fl {
                    let t = at.elapsed().as_millis() as f32 / FLOW_MS as f32;
                    if t < 1. {
                        let e = kit::ease(t);
                        paint_dot(window, b.origin, along(w, if *down { e } else { 1. - e }), 4.5, flash);
                        more = true;
                    }
                }
            }
            if let Some(d) = &drawing
                && let Some(p) = wire_path(d, b.origin, 2.)
            {
                window.paint_path(p, lit_wire);
                if let Some(&end) = d.last() {
                    paint_dot(window, b.origin, end, 4., lit_wire);
                }
            }
            if more {
                window.request_animation_frame();
            }
        })
        .absolute()
        .size_full();
        let mut canvas = div()
            .id("g-canvas")
            .relative()
            .w(px(l.w))
            .h(px(l.h))
            .child(paint)
            // Клик мимо блоков: выбрать провод под курсором или снять выбор.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &gpui::MouseDownEvent, window, cx| {
                    let s = &this.orch_view;
                    let Some(b) = s.cbounds.get() else { return };
                    let p = ((ev.position.x - b.origin.x).as_f32(), (ev.position.y - b.origin.y).as_f32());
                    let l = layout(&s.graph, s.width.get());
                    let inside = |r: &Rect| p.0 >= r.x && p.0 <= r.x + r.w && p.1 >= r.y && p.1 <= r.y + r.h;
                    if inside(&l.root) || l.cards.iter().any(inside) {
                        return;
                    }
                    let hit = l.wires.iter().position(|w| near(w, p, 6.));
                    this.orch_view.selected = hit.map(|i| Sel::Wire(l.pairs[i].0.clone(), l.pairs[i].1.clone()));
                    if let Some(f) = this.orch_view.focus.clone() {
                        window.focus(&f, cx);
                    }
                    cx.notify();
                }),
            )
            .on_drag_move::<DragWire>(cx.listener(|this, ev: &gpui::DragMoveEvent<DragWire>, _, cx| {
                let from = ev.drag(cx).from.clone();
                let p = ((ev.event.position.x - ev.bounds.origin.x).as_f32(), (ev.event.position.y - ev.bounds.origin.y).as_f32());
                this.orch_view.drawing = Some((from, p));
                cx.notify();
            }))
            // 1205d:app: брошено мимо блоков — блок ложится там без входящих связей, новый из палитры тоже
            .on_drop(cx.listener(|this, d: &DragNode, window, cx| {
                let (id, p) = (d.id.clone(), this.canvas_point(window));
                this.graph_edit(cx, |g| g.place_free(&id, p));
            }))
            .on_drop(cx.listener(|this, d: &DragKind, window, cx| this.graph_add_free(d.kind, window, cx)))
            .on_drop(cx.listener(|this, _: &DragWire, _, cx| {
                this.orch_view.drawing = None;
                cx.notify();
            }));
        let app = cx.entity().downgrade();
        let lit = accent.opacity(0.14);
        // Корень: свой знак, состояние главного чата и точка для связей; не двигается и не удаляется.
        let root_title: AnyElement = div().text_size(px(kit::TEXT_BODY)).font_weight(gpui::FontWeight::MEDIUM).truncate().child("Оркестратор").into_any_element();
        // 1205d:app: знак оркестратора прячет и показывает его чат справа
        let side = s.side_hidden;
        let root_plate = div()
            .id("g-root-plate")
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(10.))
            .cursor_pointer()
            .hover(|d| d.bg(orchc.opacity(0.16)))
            .tooltip(move |window, cx| Tooltip::new(if side { "Показать чат оркестратора" } else { "Скрыть чат оркестратора" }).build(window, cx))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, _, _, cx| {
                this.orch_view.side_hidden = !this.orch_view.side_hidden;
                cx.notify();
            }))
            .child(Icon::empty().path("icons/orch-daisy.svg").size(px(22.)).text_color(orchc)) // 1212:daisy — ромашка оркестратора
            .into_any_element();
        let root_stage = self.chat_stage(&s.id);
        let root_picked = s.selected == Some(Sel::Node(ROOT.into()));
        let root = gcard("g-root".into(), root_plate, root_title, "Планирование и контроль".into(), root_stage, true, root_picked, cx);
        let root = self
            .graph_hover(root, "main", cx)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.orch_view.selected = Some(Sel::Node(ROOT.into()));
                    if let Some(f) = this.orch_view.focus.clone() {
                        window.focus(&f, cx);
                    }
                    cx.notify();
                }),
            )
            .drag_over::<DragWire>(move |st, _, _, _| st.bg(lit).border_color(accent))
            .drag_over::<DragKind>(move |st, _, _, _| st.bg(lit).border_color(accent))
            .on_drop(cx.listener(|this, d: &DragKind, window, cx| {
                cx.stop_propagation();
                this.graph_add(Some(ROOT), d.kind, window, cx);
            }))
            .on_drop(cx.listener(|this, _: &DragWire, _, cx| {
                cx.stop_propagation();
                this.orch_view.drawing = None;
                cx.notify();
            }));
        canvas = canvas.child(place(ROOT, l.root, with_port("g-root".into(), ROOT, root.into_any_element(), root_picked, cx)));
        for (n, r) in g.nodes.iter().zip(&l.cards) {
            let picked = s.selected == Some(Sel::Node(n.id.clone()));
            let sid = s.nodes.iter().find(|x| !n.chat.is_empty() && (x.name == n.chat || x.id == n.chat)).map(|x| x.id.clone());
            let icon = Icon::new(node_icon(n)).size(px(kit::ICON)).text_color(fg.opacity(0.85));
            // Значок — кнопка чата блока: отдельно от карточки, чтобы клик по нему не начинал перенос.
            let has_chat = sid.is_some();
            let plate = div()
                .id(SharedString::from(format!("g-open-{}", n.id)))
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(10.))
                .when(has_chat, |d| d.cursor_pointer().hover(|d| d.bg(orchc.opacity(0.16))))
                .tooltip(move |window, cx| Tooltip::new(if has_chat { "Открыть чат блока" } else { "Чат появится, когда блок запустят" }).build(window, cx))
                .on_click(cx.listener(move |this, _, window, cx| {
                    if let Some(sid) = sid.clone() {
                        this.go_screen(Screen::Chat(sid), window, cx);
                    }
                }))
                .child(icon);
            let plate = div().size_full().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(plate).into_any_element();
            let renaming = s.renaming.as_ref().filter(|(rid, _, _)| *rid == n.id).map(|(_, input, _)| input.clone());
            let title: AnyElement = match &renaming {
                Some(input) => div()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, _, cx| {
                        if ev.keystroke.key == "escape" {
                            this.orch_view.renaming = None;
                            cx.notify();
                        }
                    }))
                    .child(Input::new(input).small())
                    .into_any_element(),
                None => div().text_size(px(kit::TEXT_BODY)).font_weight(gpui::FontWeight::MEDIUM).truncate().child(n.title.clone()).into_any_element(),
            };
            // 1205d:app: усилие видно всегда: не выбрано — «авто»
            // Счётчик подчата (шаги, инструмент, токены) идёт вместо усилия: оно видно в меню узла.
            let work = s.nodes.iter().find(|x| !n.chat.is_empty() && (x.name == n.chat || x.id == n.chat)).map(|x| x.work.label()).filter(|l| !l.is_empty());
            let sub = SharedString::from(match (n.model.as_str(), n.effort.as_str(), work) {
                (m, _, Some(w)) => format!("{} · {w}", orch_graph::model_label(m)),
                ("auto", "", None) => "Авто".to_string(),
                (m, "", None) => format!("{} · авто", orch_graph::model_label(m)),
                (m, e, None) => format!("{} · {e}", orch_graph::model_label(m)),
            });
            // 0812: узел на claude-free (опыт Freehand) видно на карточке
            let sub: SharedString = match n.extra.get("harness").and_then(|v| v.as_str()) == Some("free") {
                true => format!("{sub} · free").into(),
                false => sub,
            };
            let gid = SharedString::from(format!("g-{}", n.id));
            let mut c = gcard(gid.clone(), plate, title, sub, self.node_stage(n), false, picked, cx);
            if !n.goal.is_empty() {
                let goal = SharedString::from(n.goal.clone());
                c = c.tooltip(move |window, cx| Tooltip::new(goal.clone()).build(window, cx));
            }
            let snap = MenuSnap { model: n.model.clone(), effort: n.effort.clone() };
            let (app, nid) = (app.clone(), n.id.clone());
            let menu = {
                let (app, nid, snap) = (app.clone(), nid.clone(), snap.clone());
                move |menu: PopupMenu, window: &mut Window, cx: &mut Context<PopupMenu>| node_menu(menu, window, cx, &app, &nid, &snap)
            };
            let target = nid.clone();
            let (t1, t2, t3) = (target.clone(), target.clone(), target.clone());
            let ghost = DragNode { id: nid.clone(), title: n.title.clone().into() };
            let sel_id = nid.clone();
            c = c
                .cursor(gpui::CursorStyle::OpenHand)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        this.orch_view.selected = Some(Sel::Node(sel_id.clone()));
                        if let Some(f) = this.orch_view.focus.clone() {
                            window.focus(&f, cx);
                        }
                        cx.notify();
                    }),
                )
                .on_drag(ghost, |d, _, _, cx| cx.new(|_| d.clone()))
                .drag_over::<DragNode>(move |st, _, _, _| st.bg(lit).border_color(accent))
                .drag_over::<DragWire>(move |st, _, _, _| st.bg(lit).border_color(accent))
                .drag_over::<DragKind>(move |st, _, _, _| st.bg(lit).border_color(accent))
                .on_drop(cx.listener(move |this, d: &DragNode, _, cx| {
                    cx.stop_propagation();
                    let (id, t) = (d.id.clone(), t1.clone());
                    this.graph_edit(cx, |g| {
                        g.move_after(&id, &t);
                    });
                }))
                .on_drop(cx.listener(move |this, d: &DragWire, _, cx| {
                    cx.stop_propagation();
                    let (from, t) = (d.from.clone(), t2.clone());
                    this.orch_view.drawing = None;
                    this.graph_edit(cx, |g| {
                        g.connect(&from, &t);
                    });
                }))
                .on_drop(cx.listener(move |this, d: &DragKind, window, cx| {
                    cx.stop_propagation();
                    this.graph_add(Some(&t3), d.kind, window, cx);
                }));
            if renaming.is_none() {
                // Меню «⋯» видно при наведении и у выбранного; правая кнопка открывает то же меню.
                let dots = Button::new(SharedString::from(format!("g-menu-{nid}"))).ghost().xsmall().icon(IconName::Ellipsis).dropdown_menu(menu.clone());
                c = c.child(
                    div()
                        .absolute()
                        .top(px(2.))
                        .right(px(2.))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .opacity(if picked { 1. } else { 0. })
                        .group_hover(gid.clone(), |s| s.opacity(1.))
                        .child(dots),
                );
            }
            let c = self.graph_hover(c, &n.chat, cx).context_menu(menu);
            canvas = canvas.child(place(&n.id, *r, with_port(gid, &n.id, c.into_any_element(), picked, cx)));
        }
        if g.nodes.is_empty() {
            canvas = canvas.child(
                div()
                    .absolute()
                    .top(px(NH + 16.))
                    .w_full()
                    .flex()
                    .justify_center()
                    .text_size(px(kit::TEXT_SUB))
                    .text_color(cx.theme().muted_foreground)
                    .child("Блоков нет: кликните блок сверху или перетащите его сюда; в «Авто» граф построит оркестратор"),
            );
        }
        // Холст шире места не режется слева: прокрутка по горизонтали, поля 4 px под тень карточек.
        div().id("g-scroll").min_w_0().max_w_full().overflow_x_scroll().py(px(8.)).child(canvas)
    }

    /// Наведение на карточку подсвечивает события её подчата в ленте.
    fn graph_hover(&self, c: gpui::Stateful<gpui::Div>, name: &str, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let name = name.to_string();
        if name.is_empty() {
            return c;
        }
        c.on_hover(cx.listener(move |this, on: &bool, _, cx| {
            let s = &mut this.orch_view;
            if *on {
                s.hover = Some(name.clone());
            } else if s.hover.as_ref() == Some(&name) {
                s.hover = None;
            } else {
                return;
            }
            cx.notify();
        }))
    }

    fn orch_pane(&self, id: &str, cx: &mut Context<Self>) -> impl IntoElement {
        let s = &self.orch_view;
        let muted = cx.theme().muted_foreground;
        let hair = cx.theme().foreground.opacity(kit::CARD_BORDER);
        let mono = cx.theme().mono_font_family.clone();
        let last = s.feed.len().saturating_sub(1);
        let empty = |t: &'static str| div().py(px(12.)).text_size(px(kit::TEXT_BODY)).text_color(muted).child(t).into_any_element();
        let rows: Vec<AnyElement> = match s.tab {
            Tab::Feed if s.feed.is_empty() => vec![empty("Событий пока нет")],
            Tab::Feed => s
                .feed
                .iter()
                .enumerate()
                .map(|(i, e)| {
                    let hot = s.hover.as_ref().is_some_and(|h| *h == e.from || *h == e.to);
                    let who = match e.to.is_empty() {
                        true => who(&e.from).to_string(),
                        false => format!("{} → {}", who(&e.from), who(&e.to)),
                    };
                    // 1205d:app: файл из сообщения — моно-плашкой справа, как .fc макета; строки делит волосяная линия
                    let chip = files(std::slice::from_ref(e)).into_iter().next().map(|f| {
                        div()
                            .flex_none()
                            .h(px(24.))
                            .px(px(kit::GAP))
                            .flex()
                            .items_center()
                            .rounded(px(kit::ROW_RADIUS))
                            .border_1()
                            .border_color(hair)
                            .font_family(mono.clone())
                            .text_size(px(kit::TEXT_SUB))
                            .text_color(muted)
                            // длинный путь без ограничения съедал ширину строки, и текст шёл столбиком по букве
                            .max_w(px(220.))
                            .overflow_hidden()
                            .child(f.rsplit('/').next().unwrap_or(&f).to_string())
                    });
                    row(clock(e.at), who, e.text.clone(), muted)
                        .children(chip)
                        .when(i < last, |d| d.border_b_1().border_color(hair))
                        .px(px(kit::ROW_PAD))
                        .mx(px(-kit::ROW_PAD))
                        .rounded(px(kit::ROW_RADIUS))
                        .when(hot, |d| d.bg(Hsla::from(gpui::rgb(ORCH)).opacity(0.10)))
                        .into_any_element()
                })
                .collect(),
            Tab::Diff => match files(&s.feed) {
                f if f.is_empty() => vec![empty("Изменений пока нет")],
                f => f.into_iter().map(|f| row(String::new(), f, String::new(), muted).into_any_element()).collect(),
            },
        };
        // 1205d:app: над лентой — кто сейчас работает и над чем, что дальше, кто сдал
        let summary = (s.tab == Tab::Feed && !s.graph.nodes.is_empty()).then(|| {
            let ink = cx.theme().foreground;
            let line = |label: &'static str, text: String| {
                h_flex()
                    .items_start()
                    .gap(px(12.))
                    .text_size(px(kit::TEXT_BODY))
                    .child(div().flex_none().w(px(64.)).text_color(muted).child(label))
                    .child(div().flex_1().min_w_0().text_color(ink).child(text))
            };
            let live = |n: &orch_graph::GNode| s.nodes.iter().find(|x| !n.chat.is_empty() && (x.name == n.chat || x.id == n.chat));
            let now: Vec<String> = s
                .graph
                .nodes
                .iter()
                .filter(|n| matches!(self.node_stage(n), "working" | "asking"))
                .map(|n| match live(n) {
                    // Работающий подчат — счётчик (видно, жив ли он) и его строка хода; спрашивающий — его вопрос.
                    Some(x) if self.node_stage(n) == "working" && !(x.work.label().is_empty() && n.note.is_empty()) => {
                        let parts: Vec<String> = [x.work.label(), n.note.clone()].into_iter().filter(|s| !s.is_empty()).collect();
                        format!("{} — {}", n.title, parts.join(" · "))
                    }
                    Some(x) if !x.last.is_empty() => format!("{} — {}", n.title, x.last),
                    _ => n.title.clone(),
                })
                .collect();
            let next: Vec<String> = s.graph.nodes.iter().filter(|n| self.node_stage(n) == "waiting").map(|n| n.title.clone()).collect();
            let done: Vec<String> = s.graph.nodes.iter().filter(|n| self.node_stage(n) == "done").map(|n| n.title.clone()).collect();
            v_flex()
                .gap(px(6.))
                .py(px(kit::GAP))
                .border_b_1()
                .border_color(hair)
                .child(line("Сейчас", if now.is_empty() { "никто не работает".into() } else { now.join("; ") }))
                .child(line("Дальше", if next.is_empty() { "—".into() } else { next.join(", ") }))
                .when(!done.is_empty(), |c| c.child(line("Сдали", done.join(", "))))
        });
        v_flex()
            .children(summary)
            .rounded(px(kit::CARD_RADIUS + 4.))
            .bg(raised(cx))
            .border_1()
            .border_color(cx.theme().foreground.opacity(kit::CARD_BORDER))
            .px(px(16.))
            .py(px(kit::GAP))
            .min_h(px(120.))
            .flex_none() // 1205d:app: в прокрутке не сжимать, как .pane в макете
            .children(rows)
    }
}

/// Пауза подчата его же инструментом, на своём потоке: вызов может тянуться.
/// 07.12: причина уходит главному чату (subchat pause --why), иначе он узнаёт о паузе только опросом.
fn pause_chat(chat: &str, why: &str) {
    let Some(tool) = tty7_core::core::agent_history::home().map(|h| h.join("bin/subchat")).filter(|p| p.is_file()) else { return };
    let (chat, why) = (chat.to_string(), why.to_string());
    std::thread::spawn(move || {
        let _ = std::process::Command::new(tool)
            .args(["pause", &chat, "--why", &why])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    });
}

/// «Открыть терминал»: вкладка с сессией этого чата.
fn term_button(eid: &'static str, id: &str, cx: &mut Context<Tty7App>) -> Button {
    let id = id.to_string();
    Button::new(eid).icon(IconName::SquareTerminal).label("Открыть терминал").small().ghost().on_click(cx.listener(
        move |this, _, window, cx| {
            this.open_screen(Screen::Tabs, cx);
            this.open_chat(&id, window, cx);
        },
    ))
}

/// Плашка ожидания: chat_pending отдаёт сам вопрос или уже готовую фразу.
fn waiting(p: String) -> String {
    match p.starts_with("Claude ждёт") {
        true => p,
        false => format!("Claude ждёт ответа в терминале: {p}"),
    }
}

/// Одна строка ленты: время, кто → кому, текст.
fn row(at: String, who: String, text: String, muted: Hsla) -> gpui::Div {
    h_flex()
        .min_h(px(36.))
        .gap(px(kit::GAP))
        .text_size(px(kit::TEXT_BODY))
        .child(div().w(px(44.)).flex_shrink_0().text_size(px(12.)).text_color(muted).child(at))
        .child(div().w(px(176.)).flex_shrink_0().truncate().text_color(muted).child(who))
        .child(div().flex_1().min_w_0().child(text))
}

/// 1205d:app — кнопка шапки как .btn макета: заливка карточки, рамка, значок слева.
fn btn(id: &'static str, icon: AnyElement, text: &'static str, cx: &Context<Tty7App>) -> gpui::Stateful<gpui::Div> {
    let theme = cx.theme();
    let fg = theme.foreground;
    h_flex()
        .id(id)
        .flex_none()
        .h(px(32.))
        .pl(px(10.))
        .pr(px(12.))
        .gap(px(6.))
        .rounded(px(10.))
        .bg(raised(cx))
        .border_1()
        .border_color(fg.opacity(kit::CARD_BORDER))
        .text_size(px(kit::TEXT_BODY))
        .text_color(theme.muted_foreground)
        .cursor_pointer()
        .hover(move |d| d.text_color(fg))
        .child(icon)
        .child(text)
}

/// 1205d:app — поверхность над стеклом, как --card макета: светлее окна.
fn raised(cx: &gpui::App) -> Hsla {
    let t = cx.theme();
    let lift = if t.mode.is_dark() { 0.075 } else { 0.5 };
    t.background.alpha(1.).blend(gpui::white().opacity(lift))
}

/// Знак состояния справа в карточке: работает — крутится, сдал — галочка, ждёт — пустой кружок.
fn stage_mark(_id: &SharedString, stage: &str, cx: &Context<Tty7App>) -> AnyElement {
    let t = cx.theme();
    let icon = |i: IconName, c: Hsla| Icon::new(i).size(px(kit::ICON)).flex_shrink_0().text_color(c);
    match stage {
        "working" if crate::ui::power::now().animate => {
            // Часы крутилок: 30 кадров в секунду вместо кадра на каждый вертикальный синк.
            crate::ui::chats::SPIN_SEEN.touch();
            let turn = crate::ui::power::spin_turn(Duration::from_millis(900));
            icon(IconName::LoaderCircle, gpui::rgb(ORCH).into())
                .transform(gpui::Transformation::rotate(gpui::percentage(turn)))
                .into_any_element()
        }
        "working" => icon(IconName::LoaderCircle, gpui::rgb(ORCH).into()).into_any_element(),
        "done" => icon(IconName::Check, t.success).into_any_element(),
        "asking" => icon(IconName::Info, t.warning).into_any_element(),
        "stuck" => icon(IconName::TriangleAlert, t.danger).into_any_element(),
        _ => div()
            .flex_none()
            .size(px(kit::ICON))
            .flex()
            .items_center()
            .justify_center()
            .child(div().size(px(8.)).rounded_full().border_1().border_color(t.muted_foreground))
            .into_any_element(),
    }
}

fn dot(stage: &str) -> Dot {
    match stage {
        "working" | "asking" => Dot::Work,
        "done" => Dot::Done,
        _ => Dot::Wait,
    }
}

fn who(name: &str) -> &str {
    if name == "main" { "Главный чат" } else { name }
}

fn clock(at: u64) -> String {
    local_time(at as i64).map(|(_, h, m)| format!("{h:02}:{m:02}")).unwrap_or_default()
}

/// Имена файлов, упомянутых в событиях, без повторов: слово с точкой и коротким расширением.
fn files(feed: &[Event]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for w in feed.iter().flat_map(|e| e.text.split(|c: char| c.is_whitespace() || ",:;?!()«»\"'".contains(c))) {
        let w = w.trim_end_matches('.');
        let file = w.rsplit_once('.').is_some_and(|(stem, ext)| {
            !stem.is_empty() && (1..=5).contains(&ext.len()) && ext.chars().all(|c| c.is_ascii_alphanumeric()) && ext.chars().any(|c| c.is_ascii_alphabetic())
        });
        if file && !out.iter().any(|f| f == w) {
            out.push(w.to_string());
        }
    }
    out
}

/// Граф перечитываем, только если mtime файла изменился; демо отдаёт один раз.
fn read_graph(id: &str, last: Option<SystemTime>) -> Option<(Graph, Option<SystemTime>)> {
    if demo_on() {
        return last.is_none().then(|| (orch_graph::demo(), Some(SystemTime::UNIX_EPOCH)));
    }
    let m = orch_graph::mtime(id);
    (m != last).then(|| (orch_graph::read(id), m))
}

fn demo_on() -> bool {
    std::env::var("NVKV_ORCH_DEMO").is_ok_and(|v| v == "1")
}

fn read(id: &str) -> (Vec<Node>, Vec<Event>) {
    if demo_on() {
        return demo();
    }
    (orch::tree(id), orch::feed(id, 200)) // 1205d:app — все уровни подчатов
}

/// Отладочный прогон под NVKV_ORCH_DEMO=1: пять подчатов и двенадцать событий, как в макете;
/// дальше раз в DEMO_EVERY по кругу повторяются сообщения с адресатом, чтобы по проводам летала точка.
fn demo() -> (Vec<Node>, Vec<Event>) {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    // 1205d:app: время отсчёта постоянное, иначе события меняются на каждом опросе и не узнаются
    static START: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    let start = *START.get_or_init(|| now);
    demo_at(start, now)
}

const DEMO_EVERY: u64 = 3;

fn demo_at(start: u64, now: u64) -> (Vec<Node>, Vec<Event>) {
    let node = |id: &str, model: &str, stage: &str| Node {
        id: id.into(),
        name: id.into(),
        model: model.into(),
        stage: stage.into(),
        live: stage != "done",
        ..Default::default()
    };
    let nodes = vec![
        node("bot-core", "Sonnet", "done"),
        node("menu-ui", "Sonnet", "working"),
        node("tests", "DeepSeek", "asking"),
        node("docs", "Haiku", "waiting"),
        node("deploy", "Sonnet", "stuck"),
    ];
    let base = [
        ("main", "", "Разбираю задачу, читаю bot.py и requirements.txt"),
        ("main", "", "План из пяти кусков, раздаю подчатам"),
        ("main", "bot-core", "Тебе обработчики /start и /help"),
        ("main", "menu-ui", "Тебе главное меню с inline-кнопками"),
        ("tests", "bot-core", "Скажи, когда будет код, начну тесты"),
        ("bot-core", "", "Правка готова: bot.py"),
        ("bot-core", "tests", "Код в bot.py, можно проверять"),
        ("menu-ui", "", "Меню собрано в menu.py"),
        ("tests", "bot-core", "Тест /help падает: нет описания команды"),
        ("bot-core", "main", "Сдаю: команды отвечают"),
        ("deploy", "main", "Не пускает в Dockerfile, нет прав"),
        ("tests", "main", "Можно ли трогать tests/conftest.py?"),
    ];
    let ev = |at: u64, (from, to, text): (&str, &str, &str)| Event { at, from: from.into(), to: to.into(), kind: "tell".into(), text: text.into() };
    let mut feed: Vec<Event> = base.iter().enumerate().map(|(i, e)| ev(start - (12 - i as u64) * 60, *e)).collect();
    let talk: Vec<_> = base.iter().filter(|e| !e.1.is_empty()).collect();
    let extra = (now.saturating_sub(start) / DEMO_EVERY) as usize;
    feed.extend((0..extra).map(|k| ev(start + (k as u64 + 1) * DEMO_EVERY, *talk[k % talk.len()])));
    // Как orch::feed(id, 200): лента не растёт без конца.
    let skip = feed.len().saturating_sub(200);
    (nodes, feed.split_off(skip))
}

const NW: f32 = 232.; // 1205d:app: под плашку модели
const NH: f32 = 60.;
const NW_MIN: f32 = 130.;
const ROOT_W: f32 = 264.;
const HGAP: f32 = 24.;
const VGAP: f32 = 44.;
const CORNER: f32 = 12.;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Rect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

struct Layout {
    w: f32,
    h: f32,
    root: Rect,
    cards: Vec<Rect>,
    /// Ломаные от низа зависимости к верху узла, по одной на каждую связь.
    wires: Vec<Vec<(f32, f32)>>,
    /// Номер узла, в который входит каждый провод.
    ends: Vec<usize>,
    /// Провод как связь: (от, к); от — id узла или root.
    pairs: Vec<(String, String)>,
}

/// Привязанные к оркестратору блоки — уровнями по needs сверху вниз, по центру ширины `avail` (0: не мерили).
/// 1205d:app: черновики (без цепочки до оркестратора) лежат где положили (pos), без места — под своим
/// черновиком-родителем или столбиком справа. Холст не уже `avail`: класть можно куда угодно.
fn layout(g: &Graph, avail: f32) -> Layout {
    let anch = g.anchored();
    let lv = g.levels();
    let depth = lv.iter().copied().max().unwrap_or(0);
    let mut count = vec![0usize; depth + 1];
    for (l, _) in lv.iter().zip(&anch).filter(|x| *x.1) {
        count[*l] += 1;
    }
    let widest = count.iter().skip(1).copied().max().unwrap_or(0).max(1) as f32;
    let room = if avail > 0. { avail } else { f32::MAX };
    let nw = ((room - (widest - 1.) * HGAP) / widest).clamp(NW_MIN, NW);
    let root_w = ROOT_W.min(room.max(NW_MIN));
    let tree_w = root_w.max(widest * nw + (widest - 1.) * HGAP);
    let mid = avail.max(tree_w) / 2.;
    let root = Rect { x: mid - root_w / 2., y: 0., w: root_w, h: NH };
    let mut seen = vec![0usize; depth + 1];
    let mut cards: Vec<Option<Rect>> = lv
        .iter()
        .zip(&anch)
        .map(|(&l, &a)| {
            a.then(|| {
                let k = count[l] as f32;
                let i = seen[l] as f32;
                seen[l] += 1;
                Rect { x: mid - (k * nw + (k - 1.) * HGAP) / 2. + i * (nw + HGAP), y: l as f32 * (NH + VGAP), w: nw, h: NH }
            })
        })
        .collect();
    for (c, n) in cards.iter_mut().zip(&g.nodes) {
        if c.is_none()
            && let Some((x, y)) = n.pos
        {
            *c = Some(Rect { x: x.max(0.), y: y.max(0.), w: nw, h: NH });
        }
    }
    // Черновик без места встаёт под свой черновик-родитель, рядом с братьями.
    let mut under = vec![0usize; g.nodes.len()];
    for _ in 0..g.nodes.len() {
        for i in 0..g.nodes.len() {
            if cards[i].is_some() {
                continue;
            }
            let parent = g.nodes[i].needs.iter().filter_map(|d| g.nodes.iter().position(|x| x.id == *d)).find(|&j| cards[j].is_some());
            if let Some(j) = parent {
                let p = cards[j].unwrap_or(root);
                cards[i] = Some(Rect { x: p.x + under[j] as f32 * (nw + HGAP), y: p.y + NH + VGAP, w: nw, h: NH });
                under[j] += 1;
            }
        }
    }
    let right = cards.iter().flatten().map(|c| c.x + c.w).fold(root.x + root.w, f32::max);
    let mut col = NH + VGAP;
    let cards: Vec<Rect> = cards
        .into_iter()
        .map(|c| {
            c.unwrap_or_else(|| {
                let r = Rect { x: right + 2. * HGAP, y: col, w: nw, h: NH };
                col += NH + HGAP;
                r
            })
        })
        .collect();
    let all: Vec<Rect> = std::iter::once(root).chain(cards.iter().copied()).collect();
    let mut wires = Vec::new();
    let mut ends = Vec::new();
    let mut pairs = Vec::new();
    for (k, (n, c)) in g.nodes.iter().zip(&cards).enumerate() {
        for d in &n.needs {
            ends.push(k);
            pairs.push((d.clone(), n.id.clone()));
            let src = g.nodes.iter().position(|x| x.id == *d).map_or(root, |j| cards[j]);
            wires.push(route(src, *c, &all));
        }
    }
    let w = all.iter().map(|c| c.x + c.w).chain(wires.iter().flatten().map(|p| p.0 + HGAP / 2.)).fold(avail.max(tree_w), f32::max);
    let bottom = all.iter().map(|c| c.y + c.h).fold(NH, f32::max);
    // Под графом полоса, куда можно положить блок; под пустым — место для подсказки.
    let h = if g.nodes.is_empty() { NH + 48. } else { bottom + NH };
    Layout { w, h, root, cards, wires, ends, pairs }
}

/// 1205d:app: провод от низа src к верху dst прямыми углами; если путь режет чужую карточку,
/// он обходит их справа. Цель выше источника — тоже обход справа.
fn route(src: Rect, dst: Rect, all: &[Rect]) -> Vec<(f32, f32)> {
    let (sx, sb, tx, ty) = (src.x + src.w / 2., src.y + src.h, dst.x + dst.w / 2., dst.y);
    let others = || all.iter().filter(|r| **r != src && **r != dst);
    let bus = ty - VGAP / 2.;
    if ty >= sb + 8. {
        let bus = bus.max((sb + ty) / 2.);
        let p = match (sx - tx).abs() < 0.5 {
            true => vec![(sx, sb), (tx, ty)],
            false => vec![(sx, sb), (sx, bus), (tx, bus), (tx, ty)],
        };
        if !p.windows(2).any(|w| others().any(|r| crosses(r, w[0], w[1]))) {
            return p;
        }
    }
    let low = sb + VGAP / 2.;
    let lane = others().filter(|r| r.y < ty.max(sb) && r.y + r.h > sb.min(ty)).map(|r| r.x + r.w).fold(src.x.max(dst.x) + src.w.max(dst.w), f32::max) + HGAP / 2.;
    vec![(sx, sb), (sx, low), (lane, low), (lane, bus), (tx, bus), (tx, ty)]
}

/// Отрезок по осям задевает карточку (края в 2 px не в счёт).
fn crosses(r: &Rect, a: (f32, f32), b: (f32, f32)) -> bool {
    let (x0, x1) = (a.0.min(b.0), a.0.max(b.0));
    let (y0, y1) = (a.1.min(b.1), a.1.max(b.1));
    x1 > r.x + 2. && x0 < r.x + r.w - 2. && y1 > r.y + 2. && y0 < r.y + r.h - 2.
}

/// Карточка узла: значок на плашке, сверху название целиком, ниже модель и усилие, справа знак состояния.
#[allow(clippy::too_many_arguments)]
fn gcard(
    id: SharedString,
    icon: AnyElement,
    title: AnyElement,
    sub: SharedString,
    stage: &str,
    root: bool,
    picked: bool,
    cx: &Context<Tty7App>,
) -> gpui::Stateful<gpui::Div> {
    let theme = cx.theme();
    let (accent, fg) = (theme.accent, theme.foreground);
    let mark_id = id.clone();
    // Плашка значка темнее карточки, иначе тёмный значок на светлом теряется; у корня акцентная.
    let plate = if root { kit::on_glass(accent.opacity(0.14), cx) } else { kit::on_glass(fg.opacity(0.07), cx) };
    div()
        .id(id)
        .relative()
        .size_full()
        .overflow_hidden()
        .rounded(px(kit::CARD_RADIUS))
        .bg(if picked { kit::on_glass(accent.opacity(0.08), cx) } else { kit::card_fill(cx) })
        .border_1()
        .border_color(if picked || root { accent.opacity(0.75) } else { kit::card_line(cx) })
        .when(picked, |d| d.shadow_md())
        .when(!picked, |d| d.shadow_xs())
        .pl(px(12.))
        .pr(px(14.))
        .child(
            h_flex()
                .size_full()
                .gap(px(10.))
                .child(div().size(px(32.)).flex_shrink_0().rounded(px(10.)).bg(plate).flex().items_center().justify_center().child(icon))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(title)
                        .child(div().text_size(px(kit::TEXT_SUB)).text_color(theme.muted_foreground).truncate().child(sub)),
                )
                .child(stage_mark(&mark_id, stage, cx)),
        )
}

/// 1205d:app: карточка в группе с точкой связи снизу: точку тянут к другому блоку — появляется провод.
fn with_port(group: SharedString, from: &str, card: AnyElement, picked: bool, cx: &Context<Tty7App>) -> AnyElement {
    let accent = cx.theme().accent;
    let wire = DragWire { from: from.to_string() };
    let port = div()
        .id(SharedString::from(format!("{group}-port")))
        .size(px(14.))
        .rounded_full()
        .bg(kit::card_fill(cx))
        .border_2()
        .border_color(accent.opacity(0.8))
        .cursor_crosshair()
        .hover(|d| d.bg(accent.opacity(0.3)))
        .tooltip(|window, cx| Tooltip::new("Тяните к другому блоку — связь").build(window, cx))
        .on_drag(wire, |d, _, _, cx| cx.new(|_| d.clone()));
    div()
        .group(group.clone())
        .relative()
        .size_full()
        .child(card)
        .child(
            div()
                .absolute()
                .bottom(px(-7.))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    div()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .opacity(if picked { 1. } else { 0. })
                        .group_hover(group, |s| s.opacity(1.))
                        .child(port),
                ),
        )
        .into_any_element()
}

/// Всё, что меню узла берёт из графа; меню строится заново на каждое открытие.
#[derive(Clone, Default)]
struct MenuSnap {
    model: String,
    effort: String,
}

/// Узел в воздухе при переносе.
#[derive(Clone)]
struct DragNode {
    id: String,
    title: SharedString,
}

/// 1205d:app: провод в руке: от какого блока тянут.
#[derive(Clone)]
struct DragWire {
    from: String,
}

/// 1205d:app: блок из палитры над холстом.
#[derive(Clone)]
struct DragKind {
    kind: &'static str,
    label: SharedString,
}

/// Что выбрано на холсте: блок или провод (от, к).
#[derive(Clone, Debug, PartialEq)]
enum Sel {
    Node(String),
    Wire(String, String),
}

fn ghost_card(title: SharedString, cx: &App) -> gpui::Div {
    div()
        .h(px(36.))
        .px(px(14.))
        .flex()
        .items_center()
        .rounded(px(kit::CARD_RADIUS))
        .bg(raised(cx))
        .border_1()
        .border_color(cx.theme().accent.opacity(0.7))
        .shadow_md()
        .text_size(px(kit::TEXT_BODY))
        .child(title)
}

impl Render for DragNode {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        ghost_card(self.title.clone(), cx)
    }
}

impl Render for DragKind {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        ghost_card(self.label.clone(), cx)
    }
}

impl Render for DragWire {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().size(px(10.)).rounded_full().bg(cx.theme().accent)
    }
}

fn icon_name(key: &str) -> IconName {
    match key {
        "search" => IconName::Search,
        "hammer" => IconName::Settings2,
        "eye" => IconName::Eye,
        "merge" => IconName::Network,
        "check" => IconName::CircleCheck,
        "flask" => IconName::Cpu,
        "doc" => IconName::File,
        "chat" => IconName::Bot,
        "terminal" => IconName::SquareTerminal,
        _ => IconName::Star,
    }
}

fn node_icon_key(n: &orch_graph::GNode) -> &str {
    if orch_graph::ICONS.iter().any(|i| i.0 == n.icon) { &n.icon } else { orch_graph::default_icon(&n.kind) }
}

fn node_icon(n: &orch_graph::GNode) -> IconName {
    icon_name(node_icon_key(n))
}

/// Подменю «Добавить …» с видами блоков.
/// Меню карточки («⋯» и правая кнопка): имя, модель, усилие, удаление.
fn node_menu(menu: PopupMenu, window: &mut Window, cx: &mut Context<PopupMenu>, app: &WeakEntity<Tty7App>, nid: &str, snap: &MenuSnap) -> PopupMenu {
    let (rapp, rnid) = (app.clone(), nid.to_string());
    let mut menu = menu.item(PopupMenuItem::new("Переименовать…").on_click(move |_, window, cx| {
        let _ = rapp.update(cx, |t, cx| t.graph_rename(&rnid, window, cx));
    }));
    let (mapp, mnid, model) = (app.clone(), nid.to_string(), snap.model.clone());
    menu = menu.submenu("Модель", window, cx, move |sub, _, _| {
        MODELS.into_iter().fold(sub, |sub, (key, label)| {
            let (app, nid) = (mapp.clone(), mnid.clone());
            sub.item(PopupMenuItem::new(label).checked(model == key).on_click(move |_, _, cx| {
                let _ = app.update(cx, |t, cx| t.graph_edit(cx, |g| g.set_model(&nid, key)));
            }))
        })
    });
    let (eapp, enid, effort, emodel) = (app.clone(), nid.to_string(), snap.effort.clone(), snap.model.clone());
    menu = menu.submenu("Усилие", window, cx, move |sub, _, _| {
        orch_graph::efforts(&emodel).iter().fold(sub, |sub, (key, label)| {
            let (app, nid, key) = (eapp.clone(), enid.clone(), *key);
            sub.item(PopupMenuItem::new(*label).checked(effort == key).on_click(move |_, _, cx| {
                let _ = app.update(cx, |t, cx| t.graph_edit(cx, |g| g.set_effort(&nid, key)));
            }))
        })
    });
    let (app, nid) = (app.clone(), nid.to_string());
    menu.separator().item(PopupMenuItem::new("Удалить  ⌫").on_click(move |_, _, cx| {
        let _ = app.update(cx, |t, cx| t.graph_edit(cx, |g| g.remove(&nid)));
    }))
}

/// 1205d:app: точка p ближе tol к ломаной из прямых отрезков.
fn near(pts: &[(f32, f32)], p: (f32, f32), tol: f32) -> bool {
    pts.windows(2).any(|w| {
        let ((ax, ay), (bx, by)) = (w[0], w[1]);
        let (dx, dy) = (bx - ax, by - ay);
        let len2 = (dx * dx + dy * dy).max(f32::EPSILON);
        let t = (((p.0 - ax) * dx + (p.1 - ay) * dy) / len2).clamp(0., 1.);
        let (cx, cy) = (ax + dx * t, ay + dy * t);
        (p.0 - cx).powi(2) + (p.1 - cy).powi(2) <= tol * tol
    })
}

/// Ломаная из прямых отрезков со скруглёнными углами.
/// 1205d:app: полный круг точки по проводу и полёт одного сообщения, мс.
const LOOP_MS: u64 = 1800;
/// 1205d:app: блок переезжает на новое место дольше обычного SLOW: глаз успевает за ним.
const MOVE: std::time::Duration = std::time::Duration::from_millis(460);
const FLOW_MS: u64 = 1100;

/// Точка на ломаной: доля пути f от начала.
fn along(pts: &[(f32, f32)], f: f32) -> (f32, f32) {
    let seg = |a: (f32, f32), b: (f32, f32)| ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
    let total: f32 = pts.windows(2).map(|w| seg(w[0], w[1])).sum();
    let mut left = total * f.clamp(0., 1.);
    for w in pts.windows(2) {
        let l = seg(w[0], w[1]);
        if left <= l && l > 0. {
            let k = left / l;
            return (w[0].0 + (w[1].0 - w[0].0) * k, w[0].1 + (w[1].1 - w[0].1) * k);
        }
        left -= l;
    }
    pts.last().copied().unwrap_or_default()
}

fn paint_dot(window: &mut Window, o: Point<Pixels>, (x, y): (f32, f32), r: f32, color: Hsla) {
    let b = gpui::Bounds::new(gpui::point(o.x + px(x - r), o.y + px(y - r)), gpui::size(px(2. * r), px(2. * r)));
    window.paint_quad(gpui::fill(b, color).corner_radii(px(r)));
}

fn edits(n: usize) -> &'static str {
    match (n % 10, n % 100) {
        (1, x) if x != 11 => "правка",
        (2..=4, x) if !(12..=14).contains(&x) => "правки",
        _ => "правок",
    }
}

fn blocks(n: usize) -> &'static str {
    match (n % 10, n % 100) {
        (1, x) if x != 11 => "блок",
        (2..=4, x) if !(12..=14).contains(&x) => "блока",
        _ => "блоков",
    }
}

fn unix_now() -> u64 {
    SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn wire_path(pts: &[(f32, f32)], o: Point<Pixels>, width: f32) -> Option<gpui::Path<Pixels>> {
    let at = |(x, y): (f32, f32)| gpui::point(o.x + px(x), o.y + px(y));
    let len = |a: (f32, f32), b: (f32, f32)| (b.0 - a.0).abs() + (b.1 - a.1).abs();
    let toward = |a: (f32, f32), b: (f32, f32), d: f32| {
        let l = len(a, b).max(f32::EPSILON);
        (a.0 + (b.0 - a.0) * d / l, a.1 + (b.1 - a.1) * d / l)
    };
    let mut p = gpui::PathBuilder::stroke(px(width));
    p.move_to(at(*pts.first()?));
    for w in pts.windows(3) {
        let (a, b, c) = (w[0], w[1], w[2]);
        let r = CORNER.min(len(a, b) / 2.).min(len(b, c) / 2.);
        p.line_to(at(toward(b, a, r)));
        p.curve_to(at(toward(b, c, r)), at(b));
    }
    p.line_to(at(*pts.last()?));
    p.build().ok()
}

/// 13.12: граф из подчатов первого уровня, когда плана нет: по карточке на подчат, без связей.
fn live_graph(nodes: &[Node]) -> Graph {
    let mut g = Graph { mode: "auto".into(), nodes: Vec::new(), extra: Default::default() };
    for n in nodes.iter().filter(|n| n.depth == 1) {
        let v = serde_json::json!({"id": n.name, "kind": "build", "title": n.name, "chat": n.name, "model": n.model});
        if let Ok(gn) = serde_json::from_value(v) {
            g.nodes.push(gn);
        }
    }
    g
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_subchats_without_plan_become_cards() {
        let n = |name: &str, depth| Node { id: format!("id-{name}"), name: name.into(), model: "sonnet".into(), stage: "working".into(), depth, ..Default::default() };
        let g = live_graph(&[n("taste", 1), n("search", 1), n("inner", 2)]);
        let chats: Vec<&str> = g.nodes.iter().map(|x| x.chat.as_str()).collect();
        assert_eq!(chats, ["taste", "search"]);
        assert_eq!(layout(&g, 900.).cards.len(), 2);
        assert!(live_graph(&[]).nodes.is_empty());
    }

    #[test]
    fn two_branches_lay_out_without_overlap() {
        let g = orch_graph::template("two");
        for avail in [0., 900., 500., 300.] {
            let l = layout(&g, avail);
            assert_eq!((l.cards.len(), l.wires.len()), (8, 9));
            let all: Vec<Rect> = std::iter::once(l.root).chain(l.cards.iter().copied()).collect();
            for (i, a) in all.iter().enumerate() {
                assert!(a.x >= 0. && a.x + a.w <= l.w + 0.01 && a.y + a.h <= l.h, "{a:?} out of {}x{}", l.w, l.h);
                for b in &all[i + 1..] {
                    assert!(!inside(a, (b.x, b.y), (b.x + b.w, b.y + b.h)), "{a:?} overlaps {b:?}");
                }
            }
            if avail >= 2. * NW_MIN + HGAP {
                assert!(l.w <= avail, "graph {} wider than {avail}", l.w);
            }
        }
        let empty = layout(&Graph::default(), 0.);
        assert!(empty.cards.is_empty() && empty.h > NH);
    }

    #[test]
    fn wires_go_around_blocks_and_drafts_stay_put() {
        // оркестратор → A, оркестратор → B, A → B: провод к B не идёт сквозь A
        let mut g = orch_graph::template("auto");
        let a = g.add_under(ROOT, "research");
        let b = g.add_under(ROOT, "research");
        assert!(g.connect(&a, &b));
        let l = layout(&g, 900.);
        assert_eq!(l.wires.len(), 3);
        let all: Vec<Rect> = std::iter::once(l.root).chain(l.cards.iter().copied()).collect();
        for (w, (from, to)) in l.wires.iter().zip(&l.pairs) {
            let ends = [from, to].map(|id| if id == ROOT { l.root } else { l.cards[g.nodes.iter().position(|n| n.id == *id).unwrap()] });
            for r in all.iter().filter(|r| !ends.contains(r)) {
                assert!(!w.windows(2).any(|s| crosses(r, s[0], s[1])), "{from}->{to} cuts {r:?}");
            }
        }
        let f = g.add_free("qa", (700., 20.));
        let l = layout(&g, 900.);
        let c = l.cards[g.nodes.iter().position(|n| n.id == f).unwrap()];
        assert_eq!((c.x, c.y), (700., 20.), "a draft lies where it was dropped");
        assert!(l.w >= 900. && l.h > c.y + c.h);
    }
    fn inside(r: &Rect, a: (f32, f32), b: (f32, f32)) -> bool {
        let (x0, x1) = (a.0.min(b.0), a.0.max(b.0));
        let (y0, y1) = (a.1.min(b.1), a.1.max(b.1));
        x1 > r.x && x0 < r.x + r.w && y1 > r.y && y0 < r.y + r.h
    }

    #[test]
    fn files_are_picked_from_the_feed() {
        let ev = |t: &str| Event { text: t.into(), ..Default::default() };
        let f = files(&[ev("Правка готова: bot.py"), ev("Код в bot.py, тесты в tests/conftest.py?"), ev("версия 1.2 и т.д.")]);
        assert_eq!(f, ["bot.py", "tests/conftest.py"]);
    }

    #[test]
    fn demo_has_five_subchats_and_twelve_events() {
        let (n, f) = demo();
        assert_eq!((n.len(), f.len()), (5, 12));
        assert!(f.windows(2).all(|w| w[0].at < w[1].at));
        let (_, later) = demo_at(1000, 1000 + 2 * DEMO_EVERY);
        assert_eq!(later.len(), 14);
        assert!(later[12..].iter().all(|e| !e.to.is_empty()), "repeats only messages that fly");
        assert_eq!(demo_at(1000, 1000 + 2 * DEMO_EVERY).1, later, "same time, same events");
        assert_eq!(demo_at(1000, 1000 + 999 * DEMO_EVERY).1.len(), 200);
    }
}
