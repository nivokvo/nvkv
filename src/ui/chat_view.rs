//! 1205d:app — нативный вид чата: разговор из журнала сессии и поле ввода.
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use gpui::{
    AnyElement, App, ClickEvent, Context, DispatchPhase, ElementId, Entity, FontWeight, Hsla, MouseButton,
    Focusable as _, MouseMoveEvent, MouseUpEvent, Pixels, SharedString, Subscription, Task, Window, canvas, div,
    prelude::*, px, relative,
};
use gpui::{FollowMode, ListAlignment, ListState, list};
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::{ActiveTheme as _, Icon, IconName, WindowExt as _, h_flex, v_flex};

use crate::core::transcript::{self, Block, Msg, Role, Transcript};
use crate::ui::app::Tty7App;
use crate::ui::chat_send::SendFail;
use crate::ui::chats::ink_on_glass;
use crate::terminal::view::TerminalView;
use crate::ui::kit;
use crate::ui::math_tex::{Piece, formula, split_math};
use crate::ui::screen::Screen;

/// Сколько последних сообщений показываем и сколько хвоста журнала для этого читаем.
const KEEP: usize = 200;
const CAP: u64 = 4 << 20;
/// Как часто смотрим, не вырос ли журнал: размер и время правки, без чтения.
const TICK: Duration = Duration::from_millis(300);
/// Лента и поле ввода не шире этого, по центру.
const WIDTH: f32 = 720.;
/// 1205d:app — кегль и интерлиньяж ответа и своей реплики, как .a и .u в chat.html.
const READ: f32 = 15.;
const READ_LH: f32 = 25.;
const ASK_LH: f32 = 22.;
/// 1205d:app — терминал этой сессии справа: ширина по умолчанию и пределы делителя.
const TERM_W: f32 = 460.;
const TERM_MIN: f32 = 320.;
/// Развёрнутая правка: не больше стольких строк диффа.
const DIFF_MAX: usize = 120;
/// Модели меню у пилюли: псевдоним для /model и подпись.
const MODELS: [(&str, &str); 4] = [("opus", "Opus"), ("sonnet", "Sonnet"), ("haiku", "Haiku"), ("fable", "Fable")];

#[derive(Default)]
pub(crate) struct State {
    id: String,
    /// Опрос журнала идёт: сбрасывается, когда экран чата закрыли.
    polling: bool,
    talk: Arc<Transcript>,
    input: Option<Entity<InputState>>,
    _subs: Vec<Subscription>,
    /// 1205d:app — лента как gpui::list: верстаются только видимые реплики, хвост держится внизу.
    list: Option<ListState>,
    poll: Option<Task<()>>,
    /// Заголовок из списка чатов, а без него из журнала: считается при чтении журнала, не на кадр.
    title: Option<SharedString>,
    /// Раскрытые мысли, выводы инструментов и правки: ключ сообщения и номер блока.
    open: HashSet<(String, usize)>,
    // 1205d:app
    /// Терминал сессии открыт справа; его ширина, если её тянули; начало перетаскивания (x, ширина).
    term: bool,
    term_w: Option<f32>,
    drag: Option<(Pixels, f32)>,
    /// Меню модели открыто.
    menu: bool,
    /// План свёрнут до текущего шага.
    plan_min: bool,
    /// 1205d:app: номер входа на экран (motion::turn), при котором поле получило фокус.
    entered: Option<usize>,
    /// Куда тянут делитель: pty меняет ширину только на отпускании, иначе Claude перерисуется на каждый пиксель.
    drag_to: Option<f32>,
    /// Ширина ряда «лента + терминал» прошлого кадра: предел делителя с учётом сайдбара.
    row_w: std::rc::Rc<std::cell::Cell<f32>>,
    /// 1205d:app: картинки, вставленные в поле; уходят путями вместе с текстом.
    images: Vec<PathBuf>,
    /// 1205d:app: строка ponytail band этого чата (цена, ходы, время, тесты); читается вместе с журналом.
    band: Option<crate::ui::band::Band>,
    /// Ширина ленты, по которой мерили реплики.
    feed_w: f32,
    /// 1205d:app: из этого чата ушли в его терминал целиком; над терминалом кнопка «Чат» ведёт обратно.
    pub(crate) back: Option<String>,
    /// 1206:focus — в новом виде чат показан лентой (а не терминалом); в ленте скрыты команды и правки.
    pub(crate) native: bool,
    pub(crate) focus: bool,
}

/// 1205d:app: ленте и полю ввода остаётся не меньше этого, когда тянут терминал.
const FEED_MIN: f32 = 360.;

/// 1205d:app — кусок ответа: markdown, строка со строчными формулами или выключная формула.
#[derive(Debug, PartialEq)]
enum Chunk {
    Md(String),
    Line(Vec<Piece>),
    Display(String),
}

/// Режет ответ так, чтобы строчная формула стояла в своей строке текста: TextView::markdown
/// вставок не умеет, поэтому строка с формулой уходит из markdown и верстается словами.
/// Абзац у Claude — одна строка, так что режем по строкам; строку таблицы не трогаем
/// (таблица развалится), формула в ней остаётся исходником.
fn chunks(text: &str) -> Vec<Chunk> {
    fn flush(out: &mut Vec<Chunk>, md: &mut String) {
        if !md.trim().is_empty() {
            out.push(Chunk::Md(std::mem::take(md)));
        }
        md.clear();
    }
    let (mut out, mut md, mut line) = (Vec::new(), String::new(), None::<Vec<Piece>>);
    for piece in split_math(text) {
        match (piece, line.as_mut()) {
            (Piece::Text(t), Some(l)) => match t.split_once('\n') {
                Some((end, rest)) => {
                    l.push(Piece::Text(end.into()));
                    out.extend(line.take().map(Chunk::Line));
                    md.push_str(rest);
                }
                None => l.push(Piece::Text(t)),
            },
            (Piece::Text(t), None) => md.push_str(&t),
            (Piece::Inline(m), Some(l)) => l.push(Piece::Inline(m)),
            (Piece::Inline(m), None) => {
                let from = md.rfind('\n').map_or(0, |i| i + 1);
                if md[from..].trim_start().starts_with('|') {
                    md.push_str(&format!("${m}$"));
                    continue;
                }
                let head = md.split_off(from);
                flush(&mut out, &mut md);
                line = Some(vec![Piece::Text(head), Piece::Inline(m)]);
            }
            (Piece::Display(m), _) => {
                out.extend(line.take().map(Chunk::Line));
                flush(&mut out, &mut md);
                out.push(Chunk::Display(m));
            }
        }
    }
    out.extend(line.map(Chunk::Line));
    flush(&mut out, &mut md);
    out
}

/// Строки диффа одной правки: общее начало и конец сжаты до двух строк, между ними минусы и плюсы.
fn diff_rows<'a>(old: &'a str, new: &'a str) -> Vec<(char, &'a str)> {
    let (o, n): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
    let pre = o.iter().zip(&n).take_while(|(a, b)| a == b).count();
    let suf = o[pre..].iter().rev().zip(n[pre..].iter().rev()).take_while(|(a, b)| a == b).count();
    let mut rows: Vec<(char, &str)> = o[pre.saturating_sub(2)..pre].iter().map(|l| (' ', *l)).collect();
    rows.extend(o[pre..o.len() - suf].iter().map(|l| ('-', *l)));
    rows.extend(n[pre..n.len() - suf].iter().map(|l| ('+', *l)));
    rows.extend(o[o.len() - suf..].iter().take(2).map(|l| (' ', *l)));
    rows
}

/// 1205d:app: модель по-человечески: «claude-opus-5-5» → «Opus 5.5», дата сборки отбрасывается.
fn pretty_model(model: &str) -> String {
    let mut parts = model.strip_prefix("claude-").unwrap_or(model).split('-');
    let mut name = parts.next().unwrap_or("").chars();
    let Some(first) = name.next() else { return model.to_string() };
    let name: String = first.to_uppercase().chain(name).collect();
    let ver: Vec<&str> = parts.take_while(|p| p.len() <= 2 && p.chars().all(|c| c.is_ascii_digit())).collect();
    if ver.is_empty() { name } else { format!("{name} {}", ver.join(".")) }
}

impl Tty7App {
    /// 1205d:app: экран чата в новом виде — его терминал карточкой на полотне, как вкладка.
    pub(crate) fn render_chat_term(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let view = self.chat_term(id, cx).or_else(|| self.orch_term(id)); // 1207: оркестратор из дома живёт не во вкладке
        let (turns, _) = crate::ui::theme::motion::turn(cx.entity_id(), "screen", Screen::Chat(id.into()).key());
        if let Some(v) = &view
            && self.chat_view.entered != Some(turns)
        {
            self.chat_view.entered = Some(turns);
            let handle = v.read(cx).focus_handle.clone();
            window.focus(&handle, cx);
        }
        let muted = cx.theme().muted_foreground;
        let body = match view {
            Some(v) => v.into_any_element(),
            None => {
                let to = id.to_string();
                v_flex()
                    .size_full()
                    .items_center()
                    .justify_center()
                    .gap(px(12.))
                    .child(div().text_color(muted).child("Терминал чата открывается…"))
                    .child(
                        gpui_component::button::Button::new("chat-term-open")
                            .label("Открыть")
                            .on_click(cx.listener(move |this, _, window, cx| this.go_screen(Screen::Chat(to.clone()), window, cx))),
                    )
                    .into_any_element()
            }
        };
        term_card(body, cx)
    }

    /// 1205d:app: слева что угодно, справа терминал с делителем: ширину тянут мышью.
    pub(crate) fn term_split(&self, left: AnyElement, view: Entity<TerminalView>, cx: &mut Context<Self>) -> AnyElement {
        let row_w = self.chat_view.row_w.clone();
        let measure = canvas(move |b, _, _| row_w.set(b.size.width.as_f32()), |_, _, _, _| {}).absolute().size_full();
        h_flex()
            .relative()
            .size_full()
            .child(measure)
            .child(div().flex_1().min_w_0().h_full().child(left))
            .child(self.chat_term_panel(view, cx))
            .into_any_element()
    }

    pub(crate) fn render_chat_view(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.chat_view.id != id || !self.chat_view.polling {
            self.start_chat_view(id, window, cx);
        }
        // 1205d:app: вход на экран: ввод идёт в поле, а не в невидимый терминал (как orch_view).
        let (turns, _) = crate::ui::theme::motion::turn(cx.entity_id(), "screen", Screen::Chat(id.into()).key());
        if self.chat_view.entered != Some(turns) {
            self.chat_view.entered = Some(turns);
            if let Some(input) = self.chat_view.input.clone() {
                input.update(cx, |s, cx| s.focus(window, cx));
            }
        }
        let working = self.chat_working(cx);
        let talk = self.chat_view.talk.clone();
        let muted = cx.theme().muted_foreground;
        let mono = cx.theme().mono_font_family.clone();
        let title = self.chat_view.title.clone().unwrap_or_else(|| "Claude".into());
        let home = crate::core::agent_history::home();
        let cwd = talk.cwd.as_ref().map(|d| match home.as_ref().and_then(|h| d.strip_prefix(h).ok()) {
            Some(rest) => format!("~/{}", rest.display()),
            None => d.display().to_string(),
        });

        // 1205d:app: терминал этой же сессии открывается справа; нет живой панели — ведём во вкладку.
        let shown = self.chat_view.term && self.chat_term(id, cx).is_some();
        // 1205d:app: кнопка-пилюля, как .btn прототипа; открытый терминал подсвечен акцентом.
        let terminal = |cx: &mut Context<Self>, eid: &'static str, label: &'static str, flip: bool| {
            let id = id.to_string();
            let on = flip && shown;
            let fg = cx.theme().foreground;
            h_flex()
                .id(eid)
                .flex_none()
                .h(px(32.))
                .pl(px(10.))
                .pr(px(12.))
                .gap(px(6.))
                .rounded(px(10.))
                .text_size(px(kit::TEXT_BODY))
                // 1205d:app: кнопка без подложки, как .tbtn; открытый терминал — карточкой.
                .text_color(if on { fg } else { cx.theme().muted_foreground })
                .when(on, |d| d.bg(ink_on_glass(kit::CARD_FILL, cx)).border_1().border_color(ink_on_glass(kit::CARD_BORDER, cx)))
                .cursor_pointer()
                .hover(|s| s.bg(fg.opacity(kit::FILL_HOVER)).text_color(fg))
                .child(Icon::new(IconName::SquareTerminal).size(px(kit::ICON)))
                .child(label)
                .on_click(cx.listener(move |this, _, window, cx| {
                    // 1206:focus: в новом виде «Терминал» просто возвращает терминал этого чата на место ленты
                    if flip && crate::ui::chats::proto(cx) {
                        this.chat_view.native = false;
                        cx.notify();
                        return;
                    }
                    // 1205d:app — по просьбе Глеба, пока чат чинится: кнопка в шапке переключает на терминал сессии целиком,
                    // обратно — кнопкой «Чат» поверх терминала.
                    if flip && this.chat_index(&id, cx).is_some() {
                        this.chat_view.back = Some(id.clone());
                        this.open_screen(Screen::Tabs, cx);
                        this.open_chat(&id, window, cx);
                    } else if this.chat_term(&id, cx).is_some() {
                        this.chat_view.term = !(flip && this.chat_view.term);
                        // Панель спрятали, а фокус был в ней: возвращаем в поле.
                        if !this.chat_view.term {
                            if let Some(input) = this.chat_view.input.clone() {
                                input.update(cx, |s, cx| s.focus(window, cx));
                            }
                        }
                        cx.notify();
                    } else {
                        this.open_screen(Screen::Tabs, cx);
                        this.open_chat(&id, window, cx);
                    }
                }))
        };

        let head = h_flex()
            .flex_none()
            .w_full()
            .h(px(kit::RAIL_STRIP))
            .pl(px(kit::CARD_PAD * 2.))
            .pr(px(16.))
            .gap(px(12.))
            .border_b_1()
            .border_color(ink_on_glass(kit::CARD_BORDER, cx))
            .child(
                v_flex()
                    .min_w_0()
                    .flex_1()
                    .child(
                        div()
                            .truncate()
                            .text_size(px(kit::TEXT_LEAD))
                            .font_weight(FontWeight(kit::W_STRONG))
                            .child(title),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(kit::TEXT_SMALL))
                            .text_color(cx.theme().foreground.opacity(kit::INK_QUIET))
                            .child(cwd.map_or("Claude Code".into(), |c| format!("{c} · Claude Code"))),
                    ),
            )
            // 1205d:app — ponytail band: сколько стоил чат, ходы, время агента и последний прогон тестов
            .when_some(self.chat_view.band.as_ref().map(|b| b.line()), |d, (line, tests)| {
                d.child(
                    h_flex()
                        .flex_none()
                        .gap(px(10.))
                        .text_size(px(kit::TEXT_SUB))
                        .text_color(cx.theme().foreground.opacity(kit::INK_QUIET))
                        .child(line)
                        .when_some(tests, |d, (t, ok)| {
                            d.child(div().text_color(if ok { cx.theme().success } else { cx.theme().danger }).child(t))
                        }),
                )
            })
            .child({
                // 1206:focus — как /focus у Claude: только мои сообщения и ответы, без команд и правок
                let on = self.chat_view.focus;
                let fg = cx.theme().foreground;
                h_flex()
                    .id("chat-view-focus")
                    .flex_none()
                    .h(px(32.))
                    .pl(px(10.))
                    .pr(px(12.))
                    .gap(px(6.))
                    .rounded(px(10.))
                    .text_size(px(kit::TEXT_BODY))
                    .text_color(if on { fg } else { cx.theme().muted_foreground })
                    .when(on, |d| d.bg(ink_on_glass(kit::CARD_FILL, cx)).border_1().border_color(ink_on_glass(kit::CARD_BORDER, cx)))
                    .cursor_pointer()
                    .hover(|s| s.bg(fg.opacity(kit::FILL_HOVER)).text_color(fg))
                    .child(Icon::new(if on { IconName::EyeOff } else { IconName::Eye }).size(px(kit::ICON)))
                    .child("Фокус")
                    .on_click(cx.listener(|this, _, _, cx| {
                        let s = &mut this.chat_view;
                        s.focus = !s.focus;
                        if let Some(l) = &s.list {
                            let n = s.talk.msgs.len();
                            l.splice(0..n, n);
                        }
                        cx.notify();
                    }))
            })
            .child(terminal(cx, "chat-view-terminal", "Терминал", true));

        let feed = match self.chat_view.list.clone().filter(|_| !talk.msgs.is_empty()) {
            None => v_flex().flex_1().min_h_0().w_full().child(
                div()
                    .py(px(48.))
                    .text_center()
                    .text_size(px(kit::TEXT_BODY))
                    .text_color(muted)
                    .child("В журнале этого чата пока нет сообщений"),
            ),
            Some(state) => {
                // Ширина ленты сменилась (окно, сайдбар, терминал): высоты прошлой ширины больше не годятся.
                let w = f32::from(state.viewport_bounds().size.width);
                if w > 0. && (w - self.chat_view.feed_w).abs() > 0.5 {
                    self.chat_view.feed_w = w;
                    state.remeasure();
                    cx.notify();
                }
                let items = list(
                    state.clone(),
                    cx.processor(|this, ix: usize, _window, cx| {
                        let talk = this.chat_view.talk.clone();
                        let Some(m) = talk.msgs.get(ix) else { return div().into_any_element() };
                        // 1206:focus: реплика из одних команд и правок в фокусе не занимает места
                        if this.chat_view.focus && m.role != Role::User && !m.blocks.iter().any(|b| matches!(b, Block::Text(_))) {
                            return div().into_any_element();
                        }
                        // 1205d:app: колонка в пикселях по ширине ленты прошлого кадра: с w_full список мерил
                        // переносы markdown по другой ширине, реплика выходила ниже своей высоты и наезжала на следующую.
                        // Не viewport_bounds: список держит своё состояние занятым, пока строит реплики.
                        let col = this.chat_view.feed_w - 48.;
                        h_flex()
                            .w_full()
                            .justify_center()
                            .px(px(24.))
                            .pt(px(if ix == 0 { 28. } else { 0. }))
                            .pb(px(if ix + 1 == talk.msgs.len() { 32. } else { 24. }))
                            .child(
                                v_flex()
                                    .map(|d| if col > 0. { d.w(px(col.min(WIDTH))) } else { d.w_full().max_w(px(WIDTH)) })
                                    .child(this.chat_msg(m, cx)),
                            )
                            .into_any_element()
                    }),
                )
                .size_full();
                v_flex().flex_1().min_h_0().w_full().child(crate::ui::scrollbar::with_vertical_scrollbar(
                    "chat-view-scrollbar",
                    items,
                    &state,
                ))
            }
        };

        let full = talk.msgs.iter().rev().find_map(|m| m.model.as_deref()).unwrap_or("").to_string();
        let model = if full.is_empty() { "Claude".to_string() } else { pretty_model(&full) };
        let accent = cx.theme().drag_border;
        let card = kit::card_fill(cx);
        let border = ink_on_glass(kit::CARD_BORDER, cx);
        let pending = self.chat_pending(id, cx).map(|text| {
            h_flex()
                .gap(px(12.))
                .px(px(kit::CARD_PAD))
                .py(px(kit::GAP))
                .rounded(px(kit::CARD_RADIUS))
                .bg(accent.opacity(0.13))
                .child(div().flex_1().min_w_0().text_size(px(kit::TEXT_BODY)).child(text))
                .child(terminal(cx, "chat-view-pending", "Открыть терминал", false))
        });
        let dock = self.chat_view.input.clone().map(|input| {
            let focused = input.read(cx).focus_handle(cx).is_focused(window);
            let send = cx.listener(|this, _, window, cx| this.send_chat_input(window, cx));
            h_flex().w_full().flex_none().justify_center().px(px(24.)).pb(px(20.)).child(
                v_flex()
                    .w_full()
                    .max_w(px(WIDTH))
                    .gap(px(kit::GAP))
                    .children(pending)
                    .children(self.chat_plan(&talk, cx))
                    .child(
                        // 1205d:app — по отзыву Глеба: поле в одну строку с кнопкой, без выбора модели и подсказок;
                        // вставленные картинки превью над текстом. «/»-команды уходят в терминал как есть.
                        v_flex()
                            .id("chat-view-ask")
                            .rounded(px(22.))
                            .bg(card)
                            .border_1()
                            .border_color(if focused { accent.opacity(0.38) } else { border })
                            .shadow_sm()
                            .py(px(7.))
                            .pl(px(18.))
                            .pr(px(7.))
                            .gap(px(8.))
                            .capture_action(cx.listener(|this, _: &gpui_component::input::Paste, _, cx| {
                                if this.chat_paste_images(cx) {
                                    cx.stop_propagation();
                                }
                            }))
                            .when(!self.chat_view.images.is_empty(), |d| d.child(self.chat_thumbs(cx)))
                            .child(
                                h_flex()
                                    .items_end()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .py(px(5.))
                                            .child(Input::new(&input).appearance(false).p_0().text_size(px(READ)).line_height(px(ASK_LH))),
                                    )
                                    .child(
                                        // 1205d:app: пока Claude работает, кнопка «стоп» (как .busy .send в chat.html): то же, что Esc.
                                        div()
                                            .id("chat-view-send")
                                            .size(px(34.))
                                            .flex_none()
                                            .rounded_full()
                                            .bg(accent)
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .hover(|s| s.opacity(0.88))
                                            .map(|d| match working {
                                                true => d
                                                    .child(div().size(px(10.)).rounded(px(2.)).bg(gpui::white()))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.chat_interrupt(cx);
                                                    })),
                                                false => d
                                                    .child(Icon::new(IconName::ArrowUp).size(px(kit::ICON)).text_color(gpui::white()))
                                                    .on_click(send),
                                            }),
                                    ),
                            ),
                    ),
            )
        });
        let chat = v_flex().flex_1().min_w_0().h_full().child(feed).children(dock);
        let term = shown.then(|| self.chat_term(id, cx)).flatten().map(|view| self.chat_term_panel(view, cx));
        let row_w = self.chat_view.row_w.clone();
        let measure = canvas(move |b, _, _| row_w.set(b.size.width.as_f32()), |_, _, _, _| {}).absolute().size_full();
        v_flex()
            .size_full()
            // 1205d:app: Esc прерывает работающего Claude, иначе очищает поле; домой уходит только при пустом поле и простое.
            .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, window, cx| {
                if ev.keystroke.key != "escape" {
                    return;
                }
                if this.chat_interrupt(cx) {
                    cx.stop_propagation();
                } else if let Some(input) = this.chat_view.input.clone().filter(|i| !i.read(cx).value().is_empty()) {
                    input.update(cx, |s, cx| s.set_value("", window, cx));
                    cx.stop_propagation();
                }
            }))
            .child(crate::ui::app::title_bar_drag(head.id("chat-head"), "chat-head-drag", window, cx))
            .child(h_flex().relative().flex_1().min_h_0().w_full().child(measure).child(chat).children(term))
            .into_any_element()
    }

    /// Начинает (или возобновляет) чтение журнала чата id: раз в TICK смотрит размер и время
    /// правки файла и перечитывает хвост, только когда они сменились. Всё чтение вне кадра.
    fn start_chat_view(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.chat_view.input.is_none() {
            let input = cx.new(|cx| {
                InputState::new(window, cx)
                    .multi_line(true)
                    .auto_grow(1, 8)
                    .submit_on_enter(true)
                    .placeholder("Сообщение для Claude")
            });
            self.chat_view._subs = vec![cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { shift: false, .. } = ev {
                    this.send_chat_input(window, cx);
                }
            })];
            self.chat_view.input = Some(input);
        }
        if self.chat_view.id != id {
            self.chat_view.id = id.to_string();
            self.chat_view.talk = Default::default();
            self.chat_view.title = None;
            self.chat_view.band = None;
            self.chat_view.open.clear();
            self.chat_view.list = None;
            if let Some(input) = self.chat_view.input.clone() {
                // 1205d:app: NVKV_CHAT_DRAFT и NVKV_CHAT_IMAGES (пути через «:») — черновик и превью для снимков
                let draft = std::env::var("NVKV_CHAT_DRAFT").unwrap_or_default();
                input.update(cx, |s, cx| s.set_value(draft, window, cx));
            }
            if let Ok(list) = std::env::var("NVKV_CHAT_IMAGES") {
                self.chat_view.images = list.split(':').filter(|s| !s.is_empty()).map(PathBuf::from).collect();
            }
        }
        self.chat_view.polling = true;
        // 1205d:app: NVKV_CHAT_DEMO=1 — встроенный разговор для снимков вместо журнала.
        if std::env::var("NVKV_CHAT_FOCUS").is_ok_and(|v| v == "1") {
            self.chat_view.focus = true; // 1206:focus — для снимков
        }
        if std::env::var("NVKV_CHAT_DEMO").is_ok_and(|v| v == "1") {
            // Сверху, а не с хвоста: на снимке видно начало разговора, где больше разных блоков.
            let talk = transcript::parse(transcript::DEMO, KEEP);
            self.chat_view.list = Some(ListState::new(talk.msgs.len(), ListAlignment::Top, px(800.)));
            self.chat_view.title = talk.title.clone().map(Into::into);
            self.chat_view.talk = Arc::new(talk);
            self.chat_view.band = crate::ui::band::read(id);
            return;
        }
        let id = id.to_string();
        // 1205d:app: туда же, где Claude Code держит журналы: CLAUDE_CONFIG_DIR, иначе ~/.claude.
        let claude = crate::core::agent_history::home().map(|h| crate::core::agent_history::Roots::from_env(&h).claude);
        self.chat_view.poll = Some(cx.spawn_in(window, async move |app, cx| {
            let mut path: Option<PathBuf> = None;
            let mut seen: Option<(u64, SystemTime)> = None;
            // 1205d:app: журнал дочитывается с прошлого места, а не 4 МБ хвоста заново.
            let mut follow = transcript::Follow::default();
            loop {
                let (id2, claude, known) = (id.clone(), claude.clone(), path.clone());
                let mut f = std::mem::take(&mut follow);
                let (f, got) = cx
                    .background_executor()
                    .spawn(async move {
                        let path = known.or_else(|| transcript::find(claude.as_deref()?, &id2));
                        let got = path.and_then(|path| {
                            let meta = std::fs::metadata(&path).ok()?;
                            let key = (meta.len(), meta.modified().ok()?);
                            let talk = (Some(key) != seen).then(|| f.next(&path, CAP, KEEP)).flatten();
                            // band пишет строку в конце хода, а журнал меняется и тогда: читать её при новом журнале хватает
                            let band = talk.is_some().then(|| crate::ui::band::read(&id2));
                            Some((path, key, talk, band))
                        });
                        (f, got)
                    })
                    .await;
                follow = f;
                let go = app.update(cx, |app, cx| {
                    if app.chat_view.id != id || !matches!(&app.screen, Screen::Chat(x) if *x == id) {
                        app.chat_view.polling = false;
                        return None;
                    }
                    if let Some((_, _, Some(talk), _)) = &got {
                        let listed = app.recent_chats(usize::MAX).into_iter().find(|(i, _)| *i == id).map(|(_, t)| t);
                        app.chat_view.title = listed.or_else(|| talk.title.clone().map(Into::into));
                    }
                    let s = &mut app.chat_view;
                    if let Some((p, key, Some(talk), band)) = got {
                        s.band = band.flatten();
                        path = Some(p);
                        seen = Some(key);
                        // Перемеряем только реплики с первой изменившейся: обычно это хвост.
                        // Внизу лента держится сама (FollowMode::Tail), пока читатель не ушёл вверх.
                        // 1205d:app: окно в KEEP реплик сдвигается: старые с начала убираем отдельно,
                        // иначе splice(0..) уводит прочитанное место на начало окна.
                        let (old, new) = (&s.talk.msgs, &talk.msgs);
                        let drop = new.first().and_then(|f| old.iter().position(|m| m.key == f.key)).unwrap_or(0);
                        let same = old[drop..].iter().zip(new).take_while(|(a, b)| a == b).count();
                        match &s.list {
                            Some(l) => {
                                if drop > 0 {
                                    l.splice(0..drop, 0);
                                }
                                l.splice(same..old.len() - drop, new.len() - same)
                            }
                            None => {
                                let l = ListState::new(new.len(), ListAlignment::Bottom, px(800.));
                                l.set_follow_mode(FollowMode::Tail);
                                s.list = Some(l);
                            }
                        }
                        s.talk = Arc::new(talk);
                        cx.notify();
                    }
                    // Скрытое окно и слабая батарея: реже, как опрос чатов; иначе TICK, чтобы ответ шёл живо.
                    let p = crate::ui::power::now();
                    Some(if p.animate { TICK } else { p.chats_poll })
                });
                let Ok(Some(tick)) = go else { return };
                cx.background_executor().timer(tick).await;
            }
        }));
    }

    fn send_chat_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(input) = self.chat_view.input.clone() else { return };
        let text = input.read(cx).value().trim().to_string();
        // 1205d:app: картинки уходят вложениями, как из композера терминала: Claude делает из них [Image #N]
        let paths: Vec<String> = self.chat_view.images.iter().map(|p| p.display().to_string()).collect();
        if text.is_empty() && paths.is_empty() {
            return;
        }
        let id = self.chat_view.id.clone();
        match self.send_to_chat_with(&id, &text, &paths, window, cx) {
            Ok(()) => {
                input.update(cx, |s, cx| s.set_value("", window, cx));
                self.chat_view.images.clear();
                if let Some(l) = &self.chat_view.list {
                l.set_follow_mode(FollowMode::Tail);
            }
            }
            Err(fail) => chat_send_failed(fail, window, cx),
        }
    }

    /// 1205d:app: кнопка «Чат» поверх терминала, куда перешли из вида чата; None, если вкладка не та.
    pub(crate) fn chat_back_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let id = self.chat_view.back.clone()?;
        if !crate::ui::chats::proto(cx) || self.chat_index(&id, cx) != Some(self.active) {
            return None;
        }
        let fg = cx.theme().foreground;
        Some(
            h_flex()
                .id("chat-back")
                .absolute()
                .top(px(8.))
                .right(px(16.))
                .h(px(32.))
                .pl(px(10.))
                .pr(px(12.))
                .gap(px(6.))
                .rounded(px(10.))
                .text_size(px(kit::TEXT_BODY))
                .text_color(fg)
                .bg(kit::card_fill(cx))
                .border_1()
                .border_color(kit::card_line(cx))
                .shadow_sm()
                .cursor_pointer()
                .hover(|s| s.bg(kit::card_fill(cx).blend(fg.alpha(0.05))))
                .child(Icon::new(IconName::ArrowLeft).size(px(kit::ICON)))
                .child("Чат")
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.open_screen(Screen::Chat(id.clone()), cx);
                }))
                .into_any_element(),
        )
    }

    /// 1205d:app: вставка в поле чата: картинка из буфера или скопированные файлы-картинки
    /// становятся превью над полем; текст вставляется как обычно (false).
    fn chat_paste_images(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(item) = cx.read_from_clipboard() else { return false };
        let pic = |p: &std::path::Path| {
            p.extension().and_then(|e| e.to_str()).is_some_and(|e| {
                matches!(e.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp" | "heic" | "tiff")
            })
        };
        let mut got: Vec<PathBuf> = crate::terminal::view::clipboard_paths(&item).into_iter().filter(|p| pic(p)).collect();
        if got.is_empty() && item.text().is_none() {
            got.extend(item.entries().iter().find_map(|e| match e {
                gpui::ClipboardEntry::Image(img) => crate::terminal::view::write_clipboard_image(img),
                _ => None,
            }));
        }
        if got.is_empty() {
            return false;
        }
        self.chat_view.images.extend(got);
        cx.notify();
        true
    }

    /// 1205d:app: превью вставленных картинок, крестик убирает картинку.
    fn chat_thumbs(&self, cx: &mut Context<Self>) -> AnyElement {
        let edge = ink_on_glass(kit::CARD_BORDER, cx);
        h_flex()
            .pt(px(4.))
            .gap(px(8.))
            .children(self.chat_view.images.iter().enumerate().map(|(i, p)| {
                div()
                    .id(("chat-thumb", i))
                    .relative()
                    .size(px(64.))
                    .rounded(px(12.))
                    .overflow_hidden()
                    .border_1()
                    .border_color(edge)
                    .child(gpui::img(p.clone()).size_full().object_fit(gpui::ObjectFit::Cover))
                    .child(
                        div()
                            .id(("chat-thumb-x", i))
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
                                if i < this.chat_view.images.len() {
                                    this.chat_view.images.remove(i);
                                }
                                cx.notify();
                            })),
                    )
            }))
            .into_any_element()
    }

    /// Живая панель этого чата во вкладке: та, где агент назвал id, а пока не назвался — единственная.
    // shortcut: повтор chat_terminal из chat_send.rs (там он приватный); убрать, когда станет pub(crate).
    pub(crate) fn chat_term(&self, id: &str, cx: &App) -> Option<Entity<TerminalView>> {
        let ix = self.chat_index(id, cx)?;
        // 1205d:app: вкладка в отдельном окне: панель там, второй раз не рисуем (кнопка поднимет окно через open_chat).
        if self.tab_floats(ix) {
            return None;
        }
        let terms = self.tabs[ix].pane.terminals();
        let named = terms
            .iter()
            .find(|l| l.read(cx).agent_session().is_some_and(|s| s.session_id.as_deref() == Some(id)));
        // Назвавшийся другим id агент (после /clear, /resume) ведёт уже другой чат: как fix1 в chat_send.
        let unnamed = |l: &Entity<TerminalView>| l.read(cx).agent_session().is_none_or(|s| s.session_id.is_none());
        named.or((terms.len() == 1 && unnamed(&terms[0])).then(|| &terms[0])).cloned()
    }

    /// 1205d:app: агент этого чата сейчас работает.
    fn chat_working(&self, cx: &App) -> bool {
        let s = self.chat_term(&self.chat_view.id, cx).and_then(|v| v.read(cx).agent_session());
        s.is_some_and(|s| s.status == crate::core::cli_agent::AgentStatus::Working)
    }

    /// 1205d:app: прерывает работающего Claude, как Esc в его терминале. false, если прерывать нечего.
    fn chat_interrupt(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.chat_working(cx) {
            return false;
        }
        let Some(view) = self.chat_term(&self.chat_view.id.clone(), cx) else { return false };
        // shortcut: Esc идёт через input_text (пока агент рисует, это сырой ввод в pty); заменить на прямую запись в pty, когда в view.rs появится метод для неё.
        view.update(cx, |v, cx| v.input_text("\u{1b}", cx));
        true
    }

    /// Панель терминала справа от ленты и делитель на её левом крае. Та же панель, что во вкладке:
    /// пока открыт экран чата, вкладка не рисуется, и вид живёт здесь (pty подстраивается под ширину).
    fn chat_term_panel(&self, view: Entity<TerminalView>, cx: &mut Context<Self>) -> AnyElement {
        let room = (self.chat_view.row_w.get() - FEED_MIN).max(TERM_MIN);
        // 1205d:app: по умолчанию терминал берёт ~42% ряда, а не постоянные пиксели: в узком окне влезает
        let w = self.chat_view.term_w.unwrap_or_else(|| (self.chat_view.row_w.get() * 0.42).max(TERM_MIN)).min(room);
        let dragging = self.chat_view.drag.is_some();
        // Пока тянут, ширина панели прежняя, двигается только делитель.
        // 1205d:app: ширина меняется вживую, как у сайдбара
        let ahead = 0.;
        let accent = cx.theme().drag_border;
        let ink = cx.theme().foreground;
        let split = div()
            .id("chat-term-split")
            .group("chat-term-split")
            .occlude()
            .absolute()
            .left(px(-6. - ahead))
            .top(px(12.))
            .bottom(px(12.))
            .w(px(12.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_col_resize()
            .child(
                div()
                    .w(px(4.))
                    .h(px(40.))
                    .rounded(px(2.))
                    .bg(ink.opacity(if dragging { 0.35 } else { 0.12 }))
                    .group_hover("chat-term-split", |s| s.bg(ink.opacity(0.3))),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                    this.chat_view.drag = Some((ev.position.x, w));
                    cx.stop_propagation();
                    cx.notify();
                }),
            );
        // Пока тянут, ловим движение по всему окну: курсор уходит с узкого делителя.
        let watch = dragging.then(|| {
            let app = cx.weak_entity();
            canvas(
                |_, _, _| {},
                move |_, _, window, _| {
                    let app2 = app.clone();
                    window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
                        if phase != DispatchPhase::Bubble {
                            return;
                        }
                        let _ = window;
                        let _ = app2.update(cx, |this, cx| {
                            let Some((x0, w0)) = this.chat_view.drag else { return };
                            let s = &mut this.chat_view;
                            if ev.pressed_button != Some(MouseButton::Left) {
                                s.drag = None;
                                s.term_w = s.drag_to.take().or(s.term_w);
                            } else {
                                let max = (s.row_w.get() - FEED_MIN).max(TERM_MIN);
                                s.term_w = Some((w0 + (x0 - ev.position.x).as_f32()).clamp(TERM_MIN, max));
                            }
                            cx.notify();
                        });
                    });
                    let app = app.clone();
                    window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                        if phase == DispatchPhase::Bubble {
                            let _ = app.update(cx, |this, cx| {
                                let s = &mut this.chat_view;
                                s.drag = None;
                                s.term_w = s.drag_to.take().or(s.term_w);
                                cx.notify();
                            });
                        }
                    });
                },
            )
            .absolute()
            .size_full()
        });
        div()
            .relative()
            .flex_none()
            .w(px(w))
            .h_full()
            .py(px(12.))
            .pr(px(12.))
            .child(
                div()
                    .size_full()
                    .rounded(px(16.))
                    .overflow_hidden()
                    .border_1()
                    .border_color(cx.theme().foreground.alpha(crate::ui::kit::CARD_BORDER))
                    .bg(crate::ui::kit::card_fill(cx))
                    .px(px(6.))
                    .pt(px(6.))
                    .child(view),
            )
            .child(split)
            .children(watch)
            .into_any_element()
    }

    /// Пилюля модели и меню над ней: выбор шлёт в чат /model, как список моделей композера.
    fn model_pill(&self, label: String, full: &str, cx: &mut Context<Self>) -> AnyElement {
        let open = self.chat_view.menu;
        let (fg, muted, border) = (cx.theme().foreground, cx.theme().muted_foreground, ink_on_glass(kit::CARD_BORDER, cx));
        let pill = div()
            .id("chat-model-pill")
            .flex()
            .items_center()
            .gap(px(6.))
            .h(px(kit::PILL_H))
            .pl(px(10.))
            .pr(px(8.))
            .rounded(px(kit::PILL_RADIUS))
            .border_1()
            .border_color(border)
            .text_size(px(kit::TEXT_SMALL))
            .text_color(if open { fg } else { muted })
            .cursor_pointer()
            .hover(|s| s.bg(fg.opacity(kit::FILL_HOVER)).text_color(fg))
            .when(open, |d| d.bg(fg.opacity(kit::FILL_HOVER)))
            // 1205d:app: точка и имя без стрелки, как .pill прототипа.
            .child(div().flex_none().size(px(6.)).rounded_full().bg(fg.opacity(kit::INK_QUIET)))
            .child(label)
            .on_click(cx.listener(|this, _, _, cx| {
                this.chat_view.menu = !this.chat_view.menu;
                cx.notify();
            }));
        let menu = open.then(|| {
            let accent = cx.theme().drag_border;
            v_flex()
                .occlude()
                .absolute()
                .left_0()
                .bottom(px(kit::PILL_H + kit::GAP))
                .min_w(px(200.))
                .p(px(6.))
                .rounded(px(14.))
                .bg(cx.theme().popover)
                .border_1()
                .border_color(cx.theme().border)
                .shadow_lg()
                .children(MODELS.iter().map(|&(alias, name)| {
                    let on = full.contains(alias);
                    h_flex()
                        .id(SharedString::from(format!("chat-model-{alias}")))
                        .h(px(34.))
                        .px(px(10.))
                        .gap(px(10.))
                        .rounded(px(9.))
                        .text_size(px(kit::TEXT_BODY))
                        .text_color(fg)
                        .cursor_pointer()
                        .hover(|s| s.bg(fg.opacity(kit::FILL_HOVER)))
                        .child(div().flex_1().child(name))
                        .when(on, |d| d.child(Icon::new(IconName::Check).size(px(kit::ICON)).text_color(accent)))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.chat_view.menu = false;
                            let id = this.chat_view.id.clone();
                            if let Err(fail) = this.send_to_chat_why(&id, &format!("/model {alias}"), window, cx) {
                                chat_send_failed(fail, window, cx);
                            }
                            cx.notify();
                        }))
                }))
        });
        div()
            .relative()
            .child(pill)
            .children(menu)
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                if this.chat_view.menu {
                    this.chat_view.menu = false;
                    cx.notify();
                }
            }))
            .into_any_element()
    }

    /// План над полем ввода: последний TodoWrite из журнала, пока в нём есть недоделанное.
    fn chat_plan(&self, talk: &Transcript, cx: &mut Context<Self>) -> Option<AnyElement> {
        let plan = &talk.plan;
        if plan.iter().all(|t| t.status == "completed") {
            return None;
        }
        let min = self.chat_view.plan_min;
        let (fg, muted, accent) = (cx.theme().foreground, cx.theme().muted_foreground, cx.theme().drag_border);
        let done = plan.iter().filter(|t| t.status == "completed").count();
        let head = h_flex()
            .id("chat-plan-head")
            .h(px(32.))
            .px(px(8.))
            .gap(px(8.))
            .rounded(px(kit::ROW_RADIUS))
            .text_size(px(kit::TEXT_BODY))
            .text_color(muted)
            .cursor_pointer()
            .hover(|s| s.bg(fg.opacity(kit::FILL_HOVER)))
            .child(Icon::new(if min { IconName::ChevronRight } else { IconName::ChevronDown }).size(px(kit::CHEVRON)))
            .child(div().text_color(fg).font_weight(FontWeight(kit::W_ACTIVE)).child("План"))
            .child(div().ml_auto().text_size(px(kit::TEXT_SUB)).text_color(fg.opacity(kit::INK_QUIET)).child(format!("{done} из {}", plan.len())))
            .on_click(cx.listener(|this, _, _, cx| {
                this.chat_view.plan_min = !this.chat_view.plan_min;
                cx.notify();
            }));
        let items = plan.iter().filter(|t| !min || t.status == "in_progress").map(|t| {
            let (now, ok) = (t.status == "in_progress", t.status == "completed");
            let mark = div().flex_none().size(px(14.)).rounded_full().flex().items_center().justify_center();
            let mark = match (now, ok) {
                (_, true) => mark.bg(accent).child(Icon::new(IconName::Check).size(px(10.)).text_color(gpui::white())),
                (true, _) => mark.border_4().border_color(accent),
                _ => mark.border_1().border_color(fg.opacity(0.26)),
            };
            h_flex()
                .h(px(26.))
                .gap(px(10.))
                .text_size(px(kit::TEXT_BODY))
                .text_color(if now { fg } else if ok { muted } else { fg.opacity(kit::INK_QUIET) })
                .child(mark)
                .child(div().min_w_0().truncate().when(ok, |d| d.line_through()).child(t.text.clone()))
        });
        Some(
            v_flex()
                .px(px(6.))
                .pt(px(4.))
                .pb(px(6.))
                .rounded(px(14.))
                .bg(kit::card_fill(cx))
                .border_1()
                .border_color(ink_on_glass(kit::CARD_BORDER, cx))
                .child(head)
                .child(v_flex().px(px(8.)).gap(px(2.)).children(items))
                .into_any_element(),
        )
    }

    /// Щелчок раскрывает и сворачивает блок сообщения.
    fn flip(key: (String, usize), cx: &mut Context<Self>) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        cx.listener(move |this, _, _, cx| {
            let s = &mut this.chat_view;
            if !s.open.remove(&key) {
                s.open.insert(key.clone());
            }
            // Высота реплики сменилась: список держит замеры, перемеряем её.
            if let (Some(l), Some(ix)) = (&s.list, s.talk.msgs.iter().position(|m| m.key == key.0)) {
                l.splice(ix..ix + 1, 1);
            }
            cx.notify();
        })
    }

    fn chat_msg(&self, m: &Msg, cx: &mut Context<Self>) -> AnyElement {
        let accent = cx.theme().drag_border;
        if m.role == Role::User {
            // 1205d:app — «[картинка]» из журнала не строкой текста, а одной подписью снизу
            let mut pics = 0;
            let text: Vec<String> = m
                .blocks
                .iter()
                .filter_map(|b| match b {
                    Block::Text(t) => Some(t),
                    _ => None,
                })
                .map(|t| {
                    pics += t.matches("[картинка]").count();
                    t.replace("[картинка]", "").trim().to_string()
                })
                .filter(|t| !t.is_empty())
                .collect();
            // Длинный текст получает ширину заранее: иначе высоту мерят по всей ширине ленты, а переносят по 78 %.
            let long = text.iter().any(|t| t.contains('\n') || t.chars().count() > 60);
            // Пиксели, а не проценты: список меряет строку без ширины родителя, и проценты там не работают.
            let col = self.chat_view.feed_w - 48.;
            let bw = (if col > 0. { col.min(WIDTH) } else { WIDTH }) * 0.78;
            let pics = (pics > 0).then(|| {
                let word = match (pics % 10, pics % 100) {
                    (1, n) if n != 11 => "картинка",
                    (2..=4, n) if !(12..=14).contains(&n) => "картинки",
                    _ => "картинок",
                };
                div().text_size(px(kit::TEXT_SUB)).text_color(cx.theme().muted_foreground).child(format!("{pics} {word}"))
            });
            // Колонка, а не ряд: в ряду gpui мерил высоту переносимого текста по одной строке, и пузырь наезжал на соседей.
            return v_flex()
                .w_full()
                .items_end()
                .child(
                    v_flex()
                        .gap(px(8.))
                        .max_w(px(bw))
                        .when(long, |d| d.w(px(bw)))
                        .px(px(16.))
                        .py(px(10.))
                        // 1205d:app — белое стекло с кромкой, без хвоста мессенджера (crit 11)
                        .rounded(px(16.))
                        .bg(kit::card_fill(cx))
                        .border_1()
                        .border_color(kit::card_line(cx))
                        .text_size(px(READ))
                        .line_height(px(ASK_LH))
                        .children(text.into_iter().map(|t| div().child(t)))
                        .children(pics),
                )
                .into_any_element();
        }
        let (fg, muted) = (cx.theme().foreground, cx.theme().muted_foreground);
        let mono = cx.theme().mono_font_family.clone();
        let (ok, bad) = (cx.theme().success, cx.theme().danger);
        let quiet = fg.opacity(kit::INK_QUIET);
        let mut col = v_flex().w_full().text_size(px(READ)).line_height(px(READ_LH));
        // 1205d:app: между блоками 12, перед строкой инструмента 6, строки инструментов подряд вплотную.
        let mut after_tool = false;
        let focus = self.chat_view.focus;
        for (i, b) in m.blocks.iter().enumerate().filter(|(_, b)| !focus || matches!(b, Block::Text(_))) {
            let is_tool = matches!(b, Block::Tool { .. });
            let top = match (i, is_tool, after_tool) {
                (0, ..) => 0.,
                (_, true, true) => 0.,
                (_, true, false) => 6.,
                _ => 12.,
            };
            after_tool = is_tool;
            col = col.child(div().w_full().pt(px(top)).child(match b {
                Block::Text(text) => v_flex()
                    .w_full()
                    .gap(px(12.))
                    .children(chunks(text).into_iter().enumerate().map(|(j, part)| match part {
                        Chunk::Md(md) => gpui_component::text::TextView::markdown(
                            ElementId::Name(format!("chat-md-{}-{i}-{j}", m.key).into()),
                            md,
                        )
                        .style(answer_style(cx))
                        .selectable(true)
                        .code_block_actions(|code, _, cx| copy_button(code.code(), code.lang(), cx))
                        .into_any_element(),
                        Chunk::Line(pieces) => math_line(pieces, fg, cx),
                        Chunk::Display(tex) => formula(tex.trim(), true, fg, cx),
                    }))
                    .into_any_element(),
                Block::Tool { name, input, result, out, error, .. } => {
                    let key = (m.key.clone(), i);
                    let open = self.chat_view.open.contains(&key);
                    // 1205d:app: сетка .th: статус 16, имя 52, аргумент, итог, стрелка; подсветка выходит за текст на 8.
                    let row = h_flex()
                        .id(ElementId::Name(format!("chat-tool-{}-{i}", m.key).into()))
                        .w_full()
                        .h(px(kit::ROW_H))
                        .mx(px(-kit::ROW_PAD))
                        .px(px(kit::ROW_PAD))
                        .gap(px(kit::GAP))
                        .rounded(px(kit::ROW_RADIUS))
                        .text_size(px(kit::TEXT_BODY))
                        .line_height(px(kit::ROW_H))
                        .text_color(muted)
                        .child(status(result.is_some(), *error, ok, bad, accent))
                        .child(div().flex_none().w(px(52.)).truncate().text_color(fg).font_weight(FontWeight(kit::W_ACTIVE)).child(name.clone()))
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .truncate()
                                .font_family(mono.clone())
                                .text_size(px(kit::TEXT_SUB))
                                .child(input.clone()),
                        )
                        .children(result.clone().filter(|r| !r.is_empty()).map(|r| {
                            div().flex_none().max_w(px(240.)).truncate().text_size(px(kit::TEXT_SUB)).text_color(quiet).child(r)
                        }))
                        .when(!out.is_empty(), |d| {
                            d.cursor_pointer()
                                .hover(|s| s.bg(fg.opacity(kit::FILL_HOVER)))
                                .child(div().text_color(quiet).child(chevron(open)))
                                .on_click(Self::flip(key, cx))
                        });
                    v_flex()
                        .w_full()
                        .child(row)
                        .when(open && !out.is_empty(), |d| {
                            d.child(
                                div()
                                    .ml(px(kit::ICON + kit::GAP))
                                    .mt(px(4.))
                                    .px(px(12.))
                                    .py(px(10.))
                                    .rounded(px(10.))
                                    .bg(kit::card_fill(cx))
                                    .border_1()
                                    .border_color(ink_on_glass(kit::CARD_BORDER, cx))
                                    .overflow_x_hidden()
                                    .whitespace_nowrap()
                                    .font_family(mono.clone())
                                    .text_size(px(kit::TEXT_SUB))
                                    .line_height(px(19.))
                                    .text_color(muted)
                                    .child(out.clone()),
                            )
                        })
                        .into_any_element()
                }
                Block::Edit { path, plus, minus, diff, done, error, .. } => {
                    let color = if *error { bad } else if *done { muted } else { accent };
                    let shown = (self.chat_view.talk.cwd.as_ref())
                        .and_then(|cwd| std::path::Path::new(path).strip_prefix(cwd).ok()?.to_str())
                        .unwrap_or(path);
                    let key = (m.key.clone(), i);
                    let open = self.chat_view.open.contains(&key);
                    let has = diff.iter().any(|(a, b)| !a.is_empty() || !b.is_empty());
                    let head = h_flex()
                        .id(ElementId::Name(format!("chat-edit-{}-{i}", m.key).into()))
                        .w_full()
                        .h(px(44.))
                        .px(px(14.))
                        .gap(px(10.))
                        .text_size(px(kit::TEXT_BODY))
                        .line_height(px(20.))
                        .child(Icon::new(IconName::File).size(px(kit::ICON)).text_color(color))
                        .child(div().min_w_0().truncate().font_family(mono.clone()).text_size(px(kit::TEXT_SUB)).child(shown.to_string()))
                        .child(div().flex_none().text_color(ok).child(format!("+{plus}")))
                        .child(div().flex_none().text_color(bad).child(format!("−{minus}")))
                        .when(has, |d| {
                            d.cursor_pointer()
                                .hover(|s| s.bg(fg.opacity(kit::FILL_HOVER)))
                                .child(div().ml_auto().text_color(quiet).child(chevron(open)))
                                .on_click(Self::flip(key, cx))
                        });
                    let rows = (open && has).then(|| {
                        let mut rows: Vec<AnyElement> = Vec::new();
                        for (k, (old, new)) in diff.iter().enumerate() {
                            // 1205d:app: дальше DIFF_MAX строк не строим: MultiEdit даёт тысячи.
                            if rows.len() >= DIFF_MAX {
                                break;
                            }
                            if k > 0 {
                                rows.push(div().pl(px(30.)).text_color(muted).child("⋯").into_any_element());
                            }
                            let left = DIFF_MAX.saturating_sub(rows.len());
                            rows.extend(diff_rows(old, new).into_iter().take(left).map(|(sign, line)| {
                                let (bg, ink) = match sign {
                                    '+' => (ok.opacity(0.13), ok),
                                    '-' => (bad.opacity(0.11), bad),
                                    _ => (gpui::transparent_black(), muted),
                                };
                                h_flex()
                                    .bg(bg)
                                    .px(px(14.))
                                    .child(div().flex_none().w(px(16.)).text_color(ink).child(match sign {
                                        '+' => "+",
                                        '-' => "−",
                                        _ => "",
                                    }))
                                    .child(div().whitespace_nowrap().child(line.to_string()))
                                    .into_any_element()
                            }));
                        }
                        rows.truncate(DIFF_MAX);
                        v_flex()
                            .py(px(6.))
                            .border_t_1()
                            .border_color(ink_on_glass(kit::CARD_BORDER, cx))
                            .overflow_x_hidden()
                            .font_family(mono.clone())
                            .text_size(px(kit::TEXT_SUB))
                            .line_height(px(20.))
                            .children(rows)
                    });
                    v_flex()
                        .w_full()
                        .rounded(px(kit::CARD_RADIUS))
                        .overflow_hidden()
                        .bg(kit::card_fill(cx))
                        .border_1()
                        .border_color(ink_on_glass(kit::CARD_BORDER, cx))
                        .child(head)
                        .children(rows)
                        .into_any_element()
                }
                Block::Thought(text) => {
                    let key = (m.key.clone(), i);
                    let open = self.chat_view.open.contains(&key);
                    v_flex()
                        .w_full()
                        .gap(px(4.))
                        .child(
                            h_flex()
                                .id(ElementId::Name(format!("chat-thought-{}-{i}", m.key).into()))
                                .gap(px(6.))
                                .text_size(px(kit::TEXT_BODY))
                                .text_color(muted)
                                .cursor_pointer()
                                .child(chevron(open))
                                .child("Мысль")
                                .on_click(Self::flip(key, cx)),
                        )
                        .when(open, |d| {
                            d.child(
                                div()
                                    .pl(px(kit::CHEVRON + 6.))
                                    .text_size(px(kit::TEXT_BODY))
                                    .text_color(muted)
                                    .child(text.clone()),
                            )
                        })
                        .into_any_element()
                }
            }));
        }
        let clock = m
            .at
            .and_then(crate::core::chats::local_time)
            .map(|(_, h, mi)| format!("{h:02}:{mi:02}"));
        let meta: Vec<String> = clock.into_iter().chain(m.model.as_deref().map(pretty_model)).collect();
        // 1205d:app: подпись хода, как .meta: тише текста, части через 12.
        col.when(!meta.is_empty(), |d| {
            d.child(
                h_flex()
                    .pt(px(16.))
                    .gap(px(12.))
                    .text_size(px(kit::TEXT_SUB))
                    .line_height(px(16.))
                    .text_color(quiet)
                    .children(meta.into_iter().map(|s| div().child(s))),
            )
        })
        .into_any_element()
    }
}

/// 1205d:app: почему сообщение не ушло.
fn chat_send_failed(fail: SendFail, window: &mut Window, cx: &mut App) {
    let text = match fail {
        SendFail::Asking(q) => format!("Claude ждёт ответа: {q}. Откройте терминал"),
        SendFail::NoChat => "Чат не запущен в терминале: откройте его кнопкой «Терминал»".into(),
        SendFail::Empty => return,
    };
    window.push_notification(text, cx);
}

/// 1205d:app: код и таблица в ответе карточками, как .c-code и .c-tbl прототипа; сверху у кода место под язык и «Копировать».
fn answer_style(cx: &App) -> gpui_component::text::TextViewStyle {
    let (card, border) = (ink_on_glass(kit::CARD_FILL, cx), ink_on_glass(kit::CARD_BORDER, cx));
    // 1205d:app: заголовки 19 и 16, как h2 и h3 прототипа; абзацы через 12; ячейки без вертикальных линий.
    let mut s = crate::ui::theme::markdown_style(cx)
        .heading_font_size(|level, _| px(match level {
            1 => kit::TEXT_HERO,
            2 => 19.,
            3 => 16.,
            _ => READ,
        }))
        .inline_code_background(cx.theme().foreground.opacity(0.06))
        .code_block(
            gpui::StyleRefinement::default()
                .rounded(px(14.))
                .overflow_hidden()
                .bg(card)
                .border_1()
                .border_color(border)
                .pt(px(CODE_HEAD + 12.))
                .px(px(16.))
                .pb(px(14.))
                .line_height(px(21.)),
        )
        .table(gpui::StyleRefinement::default().rounded(px(kit::CARD_RADIUS)).bg(card).border_color(border));
    s.paragraph_gap = gpui::rems(0.75);
    s.table_cell = gpui::StyleRefinement::default().border_r_0().px(px(16.)).py(px(10.));
    s
}

/// 1205d:app: высота шапки карточки кода (язык и «Копировать»).
const CODE_HEAD: f32 = 40.;

/// 1205d:app: язык блока кода и кнопка «Копировать» в его правом верхнем углу.
fn copy_button(text: SharedString, lang: Option<SharedString>, cx: &App) -> AnyElement {
    let (fg, muted) = (cx.theme().foreground, cx.theme().muted_foreground);
    h_flex()
        .gap(px(kit::GAP))
        .text_size(px(kit::TEXT_SMALL))
        .text_color(muted)
        .relative()
        .children(lang.map(|l| div().child(l)))
        // Черта под шапкой карточки кода: кнопки стоят в углу на 8 от края, черта тянется влево до края карточки (она режет лишнее).
        .child(
            div()
                .absolute()
                .top(px(CODE_HEAD - 8.))
                .right(px(-8.))
                .w(px(4000.))
                .h(px(1.))
                .bg(cx.theme().foreground.opacity(kit::CARD_BORDER)),
        )
        .child(
            h_flex()
                .id("chat-code-copy")
                .h(px(26.))
                .px(px(kit::GAP))
                .gap(px(6.))
                .rounded(px(7.))
                .cursor_pointer()
                .hover(|s| s.bg(fg.opacity(kit::FILL_HOVER)).text_color(fg))
                .child(Icon::new(IconName::Copy).size(px(14.)))
                .child("Копировать")
                .on_click(move |_, _, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.to_string()))),
        )
        .into_any_element()
}

/// Стрелка раскрытия: вправо свёрнуто, вниз раскрыто.
fn chevron(open: bool) -> Icon {
    Icon::new(if open { IconName::ChevronDown } else { IconName::ChevronRight }).size(px(kit::CHEVRON))
}

/// Строка текста со строчными формулами: слова и картинки формул в одном переносимом ряду.
/// Markdown внутри такой строки не разбирается: звёздочки и бэктики снимаются, маркер списка становится точкой.
fn math_line(pieces: Vec<Piece>, fg: Hsla, cx: &App) -> AnyElement {
    let mut row = div().w_full().flex().flex_wrap().items_center();
    for (k, piece) in pieces.into_iter().enumerate() {
        match piece {
            Piece::Text(t) => {
                let t = t.replace("**", "").replace('`', "");
                let t = match (k, t.trim_start().strip_prefix("- ").or(t.trim_start().strip_prefix("* "))) {
                    (0, Some(rest)) => format!("•  {rest}"),
                    _ => t,
                };
                // Пробел остаётся в конце слова: знак после формулы («$x$,») встаёт к ней вплотную.
                row = row.children(t.split_inclusive(' ').map(|w| div().whitespace_nowrap().child(w.to_string())));
            }
            Piece::Inline(tex) => row = row.child(div().px(px(1.)).child(formula(&tex, false, fg, cx))),
            Piece::Display(tex) => row = row.child(formula(&tex, true, fg, cx)),
        }
    }
    row.into_any_element()
}

/// 1205d:app: значок строки инструмента в клетке 16: ещё идёт (точка акцента), готово, ошибка.
fn status(done: bool, error: bool, ok: Hsla, bad: Hsla, busy: Hsla) -> AnyElement {
    let mark = match (done, error) {
        (_, true) => Icon::new(IconName::Close).size(px(14.)).text_color(bad).into_any_element(),
        (true, _) => Icon::new(IconName::Check).size(px(14.)).text_color(ok).into_any_element(),
        _ => div().size(px(6.)).rounded_full().bg(busy).into_any_element(),
    };
    div().flex_none().size(px(kit::ICON)).flex().items_center().justify_center().child(mark).into_any_element()
}


/// 1205d:app: терминал карточкой на полотне: скругление, тонкий контур, поля под текст.
pub(crate) fn term_card(body: AnyElement, cx: &App) -> AnyElement {
    div()
        .size_full()
        .p(px(10.))
        .child(
            div()
                .size_full()
                .rounded(px(16.))
                .overflow_hidden()
                .border_1()
                .border_color(cx.theme().foreground.alpha(crate::ui::kit::CARD_BORDER))
                .bg(crate::ui::kit::card_fill(cx))
                .px(px(6.))
                .pt(px(6.))
                .child(body),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_math_takes_its_line_out_of_markdown() {
        let t = |s: &str| Piece::Text(s.into());
        assert_eq!(
            chunks("До\nпусть $x^2$, и всё\n| $a$ | b |\n$$\ny\n$$\nпосле"),
            vec![
                Chunk::Md("До\n".into()),
                Chunk::Line(vec![t("пусть "), Piece::Inline("x^2".into()), t(", и всё")]),
                Chunk::Md("| $a$ | b |\n".into()),
                Chunk::Display("\ny\n".into()),
                Chunk::Md("\nпосле".into()),
            ]
        );
        assert_eq!(chunks("$x$"), vec![Chunk::Line(vec![t(""), Piece::Inline("x".into())])]);
        assert_eq!(pretty_model("claude-opus-5-5"), "Opus 5.5");
        assert_eq!(pretty_model("claude-sonnet-4-5-20250929"), "Sonnet 4.5");
        assert_eq!(pretty_model("<synthetic>"), "<synthetic>");
    }

    #[test]
    fn a_diff_keeps_two_lines_of_context() {
        assert_eq!(diff_rows("a\nb", "a\nb\nc"), vec![(' ', "a"), (' ', "b"), ('+', "c")]);
        assert_eq!(diff_rows("x\ny\nz", "x\nY\nz"), vec![(' ', "x"), ('-', "y"), ('+', "Y"), (' ', "z")]);
        assert_eq!(diff_rows("", "new"), vec![('+', "new")]);
    }
}
