//! 1205d:app — данные экрана оркестратора: подчаты главного чата и лента их сообщений.

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Node {
    pub id: String,
    pub name: String,
    pub model: String,
    /// working | asking | waiting | done | stuck | idle
    pub stage: String,
    pub last: String,
    pub live: bool,
    // 1205d:app: место в дереве подчатов; depth 1 — подчат самого главного чата.
    pub parent: String,
    pub depth: usize,
    /// Шаги, последний инструмент и токены по транскрипту подчата.
    pub work: Work,
}

/// Сколько подчат уже наработал: вызовов инструментов, последний из них, токены (вход + выход, без чтения кэша).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Work {
    pub steps: u64,
    pub tool: String,
    pub tokens: u64,
}

impl Work {
    /// «42 шага · Bash · 1.2M ток.»; пусто, пока подчат ни разу не вызвал инструмент и не потратил токены.
    pub fn label(&self) -> String {
        let mut p = Vec::new();
        if self.steps > 0 {
            p.push(format!("{} {}", self.steps, plural(self.steps, ["шаг", "шага", "шагов"])));
        }
        if !self.tool.is_empty() {
            p.push(self.tool.clone());
        }
        if self.tokens > 0 {
            p.push(format!("{} ток.", short_count(self.tokens)));
        }
        p.join(" · ")
    }
}

fn plural(n: u64, f: [&'static str; 3]) -> &'static str {
    match (n % 10, n % 100) {
        (_, 11..=14) => f[2],
        (1, _) => f[0],
        (2..=4, _) => f[1],
        _ => f[2],
    }
}

/// 950 → "950", 12_400 → "12k", 1_234_567 → "1.2M".
pub fn short_count(n: u64) -> String {
    match n {
        0..=999 => n.to_string(),
        1_000..=999_999 => format!("{}k", n / 1_000),
        _ => format!("{:.1}M", n as f64 / 1e6),
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Event {
    /// Секунды unix.
    pub at: u64,
    /// Имя отправителя и получателя; главный чат — "main".
    pub from: String,
    pub to: String,
    /// task | ask | tell | done …
    pub kind: String,
    pub text: String,
}

use std::collections::{HashMap, HashSet};
use std::io::{BufRead as _, Read as _, Seek as _, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::Deserialize;

use super::agent_history::read_tail;
use super::chats::{closed_chats, filed_chats, filed_live, ChatStatus, Filed};
use super::config::config_path;

const TEXT_MAX: usize = 400;
const FEED_TAIL: u64 = 256 * 1024;
/// 1205d:app: глубже подчаты подчатов не показываем.
const DEPTH_MAX: usize = 4;

fn store() -> Option<std::path::PathBuf> {
    config_path("subchats")
}

// 1205d:app
/// Открытые потомки `root` не глубже `max` с их глубиной: родитель, за ним его дети, сестры по порядку создания.
fn walk(store: &Path, root: &str, max: usize) -> Vec<(Filed, usize)> {
    let closed = closed_chats(store);
    let mut all: Vec<Filed> = filed_chats(store).into_values().filter(|f| !closed.contains(&f.id)).collect();
    all.sort_by(|a, b| a.created.total_cmp(&b.created).then_with(|| a.id.cmp(&b.id)));
    fn go(all: &[Filed], parent: &str, depth: usize, max: usize, seen: &mut HashSet<String>, out: &mut Vec<(Filed, usize)>) {
        if depth > max {
            return;
        }
        for f in all.iter().filter(|f| f.parent == parent) {
            // Паспорт, ссылающийся по кругу на предка, второй раз не берём.
            if seen.insert(f.id.clone()) {
                out.push((f.clone(), depth));
                go(all, &f.id, depth + 1, max, seen, out);
            }
        }
    }
    let mut out = Vec::new();
    go(&all, root, 1, max, &mut HashSet::from([root.to_string()]), &mut out);
    out
}

/// Живые сессии Claude по id из ~/.claude/sessions: Claude-подчат не пишет .state, его ход виден только там.
fn claude_sessions() -> HashMap<String, ChatStatus> {
    let Some(home) = std::env::var_os("HOME") else { return HashMap::new() };
    let dir = PathBuf::from(home).join(".claude/sessions");
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| std::fs::read_to_string(e.path()).ok())
        .filter_map(|t| super::chats::parse_live(&t))
        .filter(|(_, l)| super::chats::process_alive(l.pid))
        .map(|(id, l)| (id, l.status))
        .collect()
}

fn nodes_in(store: &Path, root: &str, max: usize, sessions: &HashMap<String, ChatStatus>) -> Vec<Node> {
    walk(store, root, max)
        .into_iter()
        .map(|(f, depth)| {
            let live = filed_live(store, &f);
            let card = f.card.clone().unwrap_or_default();
            // Карточка — снимок на момент вызова subchat: «idle» в ней устаревает, как только подчат взялся
            // за письмо, поэтому живой .state (pi) или сессия Claude главнее; ask/done/stop из писем остаются.
            let status = live.as_ref().map(|l| l.status).or_else(|| sessions.get(&f.id).copied());
            let now = match status {
                Some(ChatStatus::Busy | ChatStatus::Shell) => Some("working"),
                Some(ChatStatus::Waiting) => Some("waiting"),
                _ => None,
            };
            let stage = match (card.asking(), card.stage.as_str(), now) {
                (true, ..) => "asking",
                (_, "" | "idle", Some(s)) => s,
                (_, "", None) => "idle",
                (_, s, _) => s,
            }
            .to_string();
            // Claude-подчат не пишет .state: его жизнь видна по стадии.
            let live = live.is_some() || status.is_some() || (f.is_claude() && matches!(stage.as_str(), "working" | "asking" | "waiting"));
            let work = work_of(&f.id, f.is_claude());
            Node { id: f.id, name: f.name, model: f.model, stage, last: card.last, live, parent: f.parent, depth, work }
        })
        .collect()
}

/// Подчаты главного чата `parent` в порядке создания.
pub fn nodes(parent: &str) -> Vec<Node> {
    store().map(|s| nodes_in(&s, parent, 1, &claude_sessions())).unwrap_or_default()
}

// 1205d:app
/// Все подчаты `root` с подчатами подчатов (до глубины 4): родитель, затем его дети.
pub fn tree(root: &str) -> Vec<Node> {
    store().map(|s| nodes_in(&s, root, DEPTH_MAX, &claude_sessions())).unwrap_or_default()
}

// Работа подчата по транскрипту. Файл растёт без предела, поэтому читаем с места, где кончили в прошлый раз.

#[derive(Clone, Copy, PartialEq)]
enum Format {
    Claude,
    Pi,
}

#[derive(Default)]
struct Scan {
    path: PathBuf,
    /// Сколько байт уже разобрано (только целые строки).
    at: u64,
    work: Work,
    /// Токены закончившихся сообщений.
    done: u64,
    /// Claude пишет одно сообщение несколькими строками с одним id и одним usage: считаем последнее.
    msg: String,
    msg_tokens: u64,
}

fn add_line(s: &mut Scan, fmt: Format, line: &str) {
    // Большая часть истории — вывод инструментов: разбираем только сообщения ассистента.
    if !line.contains("\"assistant\"") {
        return;
    }
    let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { return };
    let (m, call, tokens, id) = match fmt {
        Format::Claude if v["type"] == "assistant" => {
            let u = &v["message"]["usage"];
            let n = ["input_tokens", "cache_creation_input_tokens", "output_tokens"].iter().map(|k| u[*k].as_u64().unwrap_or(0)).sum();
            (&v["message"], "tool_use", n, v["message"]["id"].as_str().unwrap_or(""))
        }
        Format::Pi if v["type"] == "message" && v["message"]["role"] == "assistant" => {
            let u = &v["message"]["usage"];
            let n = ["input", "cacheWrite", "output"].iter().map(|k| u[*k].as_u64().unwrap_or(0)).sum();
            (&v["message"], "toolCall", n, "")
        }
        _ => return,
    };
    for c in m["content"].as_array().into_iter().flatten().filter(|c| c["type"] == call) {
        s.work.steps += 1;
        s.work.tool = c["name"].as_str().unwrap_or("").to_string();
    }
    if id.is_empty() || id != s.msg {
        s.done += s.msg_tokens;
        s.msg = id.to_string();
    }
    s.msg_tokens = tokens;
    s.work.tokens = s.done + s.msg_tokens;
}

/// Дочитывает транскрипт до конца целых строк; обрезанный или переписанный файл разбирается заново.
fn scan_file(s: &mut Scan, fmt: Format) {
    let Ok(mut f) = std::fs::File::open(&s.path) else { return };
    let len = f.metadata().map_or(0, |m| m.len());
    if len < s.at {
        *s = Scan { path: std::mem::take(&mut s.path), ..Scan::default() };
    }
    if f.seek(SeekFrom::Start(s.at)).is_err() {
        return;
    }
    let mut r = std::io::BufReader::new(f.take(len - s.at));
    let mut buf = Vec::new();
    while r.read_until(b'\n', &mut buf).is_ok_and(|n| n > 0) {
        // Строка, которую ещё пишут, ждёт следующего опроса.
        if buf.last() != Some(&b'\n') {
            break;
        }
        add_line(s, fmt, &String::from_utf8_lossy(&buf));
        s.at += buf.len() as u64;
        buf.clear();
    }
}

/// Транскрипт Claude лежит в ~/.claude/projects/<проект>/<id>.jsonl, сессия pi — в ~/.pi/deepseek/sessions/<проект>/<время>_<id>.jsonl.
fn find_transcript(home: &Path, id: &str, fmt: Format) -> Option<PathBuf> {
    let root = match fmt {
        Format::Claude => home.join(".claude/projects"),
        Format::Pi => home.join(".pi/deepseek/sessions"),
    };
    std::fs::read_dir(root).ok()?.flatten().find_map(|d| match fmt {
        Format::Claude => Some(d.path().join(format!("{id}.jsonl"))).filter(|p| p.is_file()),
        Format::Pi => std::fs::read_dir(d.path()).ok()?.flatten().map(|e| e.path()).find(|p| {
            p.extension().is_some_and(|e| e == "jsonl") && p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.contains(id))
        }),
    })
}

static SCANS: Mutex<Vec<(String, Scan)>> = Mutex::new(Vec::new());

/// Работа подчата `id`; пока транскрипта нет — нули. Первый вызов читает весь файл, дальше только дописанное.
fn work_of(id: &str, claude: bool) -> Work {
    let fmt = if claude { Format::Claude } else { Format::Pi };
    let Some(home) = super::agent_history::home() else { return Work::default() };
    let mut all = SCANS.lock().unwrap_or_else(|e| e.into_inner());
    let i = match all.iter().position(|(k, _)| k == id) {
        Some(i) => i,
        None => {
            let Some(path) = find_transcript(&home, id, fmt) else { return Work::default() };
            all.push((id.to_string(), Scan { path, ..Scan::default() }));
            all.len() - 1
        }
    };
    scan_file(&mut all[i].1, fmt);
    all[i].1.work.clone()
}

/// Подчат ждёт вас: спросил или сдал, и главный ещё не прочитал.
fn waits_for_you(f: &Filed) -> bool {
    f.card.as_ref().is_some_and(|c| c.asking() || (c.stage == "done" && c.unread))
}

/// Следующий подчат, который ждёт вас, после `after` по кругу, старые первыми; без `after` или если его в списке нет — самый старый.
/// Закрытые подчаты не в счёт.
pub fn next_waiting(filed: &HashMap<String, Filed>, closed: &HashSet<String>, after: Option<&str>) -> Option<String> {
    let mut w: Vec<&Filed> = filed.values().filter(|f| !f.parent.is_empty() && !closed.contains(&f.id) && waits_for_you(f)).collect();
    let since = |f: &Filed| f.card.as_ref().map_or(0, |c| c.at);
    w.sort_by(|a, b| since(a).cmp(&since(b)).then_with(|| a.id.cmp(&b.id)));
    let next = after.and_then(|a| w.iter().position(|f| f.id == a)).map_or(0, |i| i + 1);
    w.get(next).or(w.first()).map(|f| f.id.clone())
}

#[derive(Deserialize)]
struct Line {
    #[serde(default)]
    n: u64,
    at: f64,
    way: String,
    #[serde(default)]
    kind: String,
    #[serde(default)]
    text: String,
}

fn feed_in(store: &Path, root: &str, limit: usize) -> Vec<Event> {
    let mut all: Vec<(f64, usize, u64, Event)> = Vec::new();
    let tree = walk(store, root, DEPTH_MAX);
    // 1205d:app: журнал подчата — его разговор с родителем; родитель-корень зовётся "main".
    let mut names: HashMap<&str, &str> = tree.iter().map(|(f, _)| (f.id.as_str(), f.name.as_str())).collect();
    names.insert(root, "main");
    for (i, (f, _)) in tree.iter().enumerate() {
        let up = names.get(f.parent.as_str()).copied().unwrap_or("main").to_string();
        // 1205d:app: журнал растёт без предела, а нужны последние limit строк.
        // shortcut: в 256 КБ хвоста может не войти limit очень длинных строк; хватит, пока строки — короткие сообщения.
        let Some(text) = read_tail(&store.join(format!("{}.jsonl", f.id)), FEED_TAIL) else { continue };
        // Последний отрезок — пустой или ещё пишется.
        let mut lines: Vec<&str> = text.split('\n').collect();
        lines.pop();
        let mut mine: Vec<_> = lines
            .into_iter()
            .filter_map(|l| serde_json::from_str::<Line>(l).ok())
            .map(|l| {
                let (from, to) = if l.way == "up" { (f.name.clone(), up.clone()) } else { (up.clone(), f.name.clone()) };
                let text = l.text.chars().take(TEXT_MAX).collect();
                (l.at, i, l.n, Event { at: l.at as u64, from, to, kind: l.kind, text })
            })
            .collect();
        let skip = mine.len().saturating_sub(limit);
        all.extend(mine.drain(skip..));
    }
    all.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
    let skip = all.len().saturating_sub(limit);
    all.into_iter().skip(skip).map(|x| x.3).collect()
}

/// Последние `limit` сообщений по всему дереву подчатов `parent` (подчат ↔ его подчат тоже), старые первыми.
pub fn feed(parent: &str, limit: usize) -> Vec<Event> {
    store().map(|s| feed_in(&s, parent, limit)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    const P: &str = "11111111-1111-4111-8111-111111111111";
    const A: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    const B: &str = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";

    fn dir(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("tty7-orch-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn passport(d: &Path, id: &str, name: &str, kind: &str, created: u32, extra: &str) {
        passport_of(d, id, name, P, created, &format!(r#","kind":"{kind}""#), extra);
    }

    fn passport_of(d: &Path, id: &str, name: &str, parent: &str, created: u32, kind: &str, extra: &str) {
        let kind = if kind.is_empty() { r#","kind":"pi""# } else { kind };
        std::fs::write(
            d.join(format!("{id}.json")),
            format!(r#"{{"id":"{id}","name":"{name}"{kind},"parent":"{parent}","cwd":"/tmp","model":"m","created":{created}{extra}}}"#),
        )
        .unwrap();
    }

    // 1205d:app
    #[test]
    fn tree_goes_depth_first_stops_at_depth_and_cycles() {
        const C: &str = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";
        const D: &str = "dddddddd-dddd-4ddd-8ddd-dddddddddddd";
        const E: &str = "eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee";
        const F: &str = "ffffffff-ffff-4fff-8fff-ffffffffffff";
        let d = dir("tree");
        passport_of(&d, A, "a", P, 10, "", "");
        passport_of(&d, B, "b", P, 20, "", "");
        passport_of(&d, C, "c", A, 30, "", "");
        passport_of(&d, D, "d", C, 40, "", "");
        passport_of(&d, E, "e", D, 50, "", "");
        passport_of(&d, F, "f", E, 60, "", "");
        // Корень записан подчатом своего же потомка: петля.
        passport_of(&d, P, "p", C, 70, "", "");
        let n = nodes_in(&d, P, DEPTH_MAX, &HashMap::new());
        let got: Vec<_> = n.iter().map(|n| (n.name.as_str(), n.depth)).collect();
        assert_eq!(got, [("a", 1), ("c", 2), ("d", 3), ("e", 4), ("b", 1)]);
        assert_eq!((n[1].parent.as_str(), n[4].parent.as_str()), (A, P));
        assert_eq!(nodes_in(&d, P, 1, &HashMap::new()).iter().map(|n| n.name.as_str()).collect::<Vec<_>>(), ["a", "b"]);

        let line = |at: f32, way: &str| format!("{{\"n\":1,\"at\":{at},\"way\":\"{way}\",\"kind\":\"tell\",\"text\":\"t\"}}\n");
        std::fs::write(d.join(format!("{A}.jsonl")), line(1., "down")).unwrap();
        std::fs::write(d.join(format!("{C}.jsonl")), line(2., "up")).unwrap();
        std::fs::write(d.join(format!("{D}.jsonl")), line(3., "down")).unwrap();
        std::fs::write(d.join(format!("{F}.jsonl")), line(4., "up")).unwrap();
        let e = feed_in(&d, P, 10);
        let got: Vec<_> = e.iter().map(|e| (e.from.as_str(), e.to.as_str())).collect();
        assert_eq!(got, [("main", "a"), ("c", "a"), ("c", "d")], "f is too deep");
        std::fs::remove_dir_all(d).unwrap();
    }

    fn scanned(path: &Path, fmt: Format) -> Scan {
        let mut s = Scan { path: path.to_path_buf(), ..Scan::default() };
        scan_file(&mut s, fmt);
        s
    }

    #[test]
    fn claude_transcript_counts_tool_calls_and_tokens_once_per_message() {
        let d = dir("work-claude");
        let p = d.join("c.jsonl");
        // Одно сообщение — две строки с общим id и usage; пользовательские и чужие строки не в счёт.
        let a1 = r#"{"type":"assistant","message":{"id":"m1","usage":{"input_tokens":2,"cache_creation_input_tokens":100,"cache_read_input_tokens":5000,"output_tokens":10},"content":[{"type":"thinking"}]}}"#;
        let a2 = r#"{"type":"assistant","message":{"id":"m1","usage":{"input_tokens":2,"cache_creation_input_tokens":100,"cache_read_input_tokens":5000,"output_tokens":30},"content":[{"type":"tool_use","name":"Bash"}]}}"#;
        let a3 = r#"{"type":"assistant","message":{"id":"m2","usage":{"input_tokens":1,"output_tokens":7},"content":[{"type":"tool_use","name":"Read"},{"type":"tool_use","name":"Edit"},{"type":"text","text":"ok"}]}}"#;
        let user = r#"{"type":"user","message":{"content":[{"type":"tool_result","content":"assistant tool_use"}]}}"#;
        std::fs::write(&p, format!("{a1}\n{a2}\n{user}\n{a3}\nмусор\n")).unwrap();
        let s = scanned(&p, Format::Claude);
        assert_eq!(s.work, Work { steps: 3, tool: "Edit".into(), tokens: (2 + 100 + 30) + (1 + 7) });
        assert_eq!(s.work.label(), "3 шага · Edit · 140 ток.");
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn pi_session_counts_tool_calls_and_tokens_per_message() {
        let d = dir("work-pi");
        let p = d.join("p.jsonl");
        let head = r#"{"type":"session","id":"x"}"#;
        let a1 = r#"{"type": "message", "message": {"role": "assistant", "content": [{"type": "text", "text": "t"}, {"type": "toolCall", "name": "codemode", "arguments": "{}"}], "usage": {"input": 9000, "output": 250, "cacheRead": 0, "cacheWrite": 0, "totalTokens": 9250}}}"#;
        let a2 = r#"{"type": "message", "message": {"role": "assistant", "content": [{"type": "toolCall", "name": "read"}, {"type": "toolCall", "name": "bash"}], "usage": {"input": 2000, "output": 500, "cacheRead": 9000, "cacheWrite": 0}}}"#;
        let user = r#"{"type": "message", "message": {"role": "user", "content": [{"type": "text", "text": "assistant"}]}}"#;
        std::fs::write(&p, format!("{head}\n{user}\n{a1}\n{a2}\n")).unwrap();
        let w = scanned(&p, Format::Pi).work;
        assert_eq!((w.steps, w.tool.as_str(), w.tokens), (3, "bash", 9250 + 2500));
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn transcript_is_read_on_from_where_it_stopped() {
        let d = dir("work-inc");
        let p = d.join("c.jsonl");
        let line = |id: &str, tool: &str| format!("{{\"type\":\"assistant\",\"message\":{{\"id\":\"{id}\",\"usage\":{{\"output_tokens\":10}},\"content\":[{{\"type\":\"tool_use\",\"name\":\"{tool}\"}}]}}}}\n");
        let (one, two) = (line("m1", "Bash"), line("m2", "Grep"));
        std::fs::write(&p, format!("{one}{}", &two[..20])).unwrap();
        let mut s = scanned(&p, Format::Claude);
        assert_eq!((s.work.steps, s.at), (1, one.len() as u64), "a half-written line waits");
        // Дописали остаток: прошлое второй раз не считается.
        std::fs::write(&p, format!("{one}{two}")).unwrap();
        scan_file(&mut s, Format::Claude);
        scan_file(&mut s, Format::Claude);
        assert_eq!((s.work.steps, s.work.tool.as_str(), s.work.tokens), (2, "Grep", 20));
        // Файл начался заново — короче, чем было разобрано: счёт с нуля.
        std::fs::write(&p, &one).unwrap();
        scan_file(&mut s, Format::Claude);
        assert_eq!((s.work.steps, s.work.tokens), (1, 10));
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn transcripts_are_found_where_claude_and_pi_keep_them() {
        let d = dir("work-find");
        std::fs::create_dir_all(d.join(".claude/projects/-a-b")).unwrap();
        std::fs::create_dir_all(d.join(".pi/deepseek/sessions/--a-b--")).unwrap();
        let c = d.join(".claude/projects/-a-b").join(format!("{A}.jsonl"));
        let p = d.join(".pi/deepseek/sessions/--a-b--").join(format!("2026-12-06T10-00-00Z_{B}.jsonl"));
        std::fs::write(&c, "").unwrap();
        std::fs::write(&p, "").unwrap();
        assert_eq!(find_transcript(&d, A, Format::Claude), Some(c));
        assert_eq!(find_transcript(&d, B, Format::Pi), Some(p));
        assert_eq!(find_transcript(&d, B, Format::Claude), None);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn work_reads_as_a_short_label() {
        assert_eq!(Work::default().label(), "");
        let w = |steps, tokens| Work { steps, tool: "Bash".into(), tokens };
        assert_eq!(w(42, 1_234_567).label(), "42 шага · Bash · 1.2M ток.");
        assert_eq!(w(1, 950).label(), "1 шаг · Bash · 950 ток.");
        assert_eq!(w(11, 12_400).label(), "11 шагов · Bash · 12k ток.");
        assert_eq!(w(25, 0).label(), "25 шагов · Bash");
    }

    #[test]
    fn next_waiting_goes_round_oldest_first_and_skips_the_rest() {
        const C: &str = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";
        const D: &str = "dddddddd-dddd-4ddd-8ddd-dddddddddddd";
        const E: &str = "eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee";
        let d = dir("waiting");
        let card = |s: &str| format!(r#","card":{{"stage":"{s}","waits_on":"","unread":true,"at":{{}}}}"#);
        // B спросил раньше всех, A сдал позже, C сдал и прочитан, D работает, E спросил и закрыт.
        passport(&d, A, "a", "claude", 1, &card("done").replace("{}", "30"));
        passport(&d, B, "b", "claude", 2, &card("asking").replace("{}", "10"));
        passport(&d, C, "c", "claude", 3, r#","card":{"stage":"done","unread":false,"at":5}"#);
        passport(&d, D, "d", "claude", 4, &card("working").replace("{}", "1"));
        passport(&d, E, "e", "claude", 5, &card("asking").replace("{}", "2"));
        std::fs::create_dir_all(d.join("closed")).unwrap();
        std::fs::write(d.join("closed").join(format!("{E}.json")), "{}").unwrap();
        let (filed, closed) = (filed_chats(&d), closed_chats(&d));
        let next = |after| next_waiting(&filed, &closed, after);
        assert_eq!(next(None).as_deref(), Some(B));
        assert_eq!(next(Some(B)).as_deref(), Some(A));
        assert_eq!(next(Some(A)).as_deref(), Some(B), "round the end");
        assert_eq!(next(Some(D)).as_deref(), Some(B), "an unknown one starts over");
        assert_eq!(next_waiting(&HashMap::new(), &closed, None), None);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn nodes_in_creation_order_without_state_file() {
        let d = dir("nodes");
        passport(&d, B, "второй", "pi", 20, "");
        passport(&d, A, "первый", "claude", 10, r#","card":{"stage":"working","last":"tell: ок"}"#);
        let n = nodes_in(&d, P, 1, &HashMap::new());
        assert_eq!(n.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(), ["первый", "второй"]);
        assert_eq!((n[0].stage.as_str(), n[0].live, n[0].model.as_str()), ("working", true, "m"));
        assert_eq!((n[1].stage.as_str(), n[1].live), ("idle", false));
        assert!(nodes_in(&d, "other", 1, &HashMap::new()).is_empty());
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_busy_claude_session_beats_a_stale_idle_card() {
        let d = dir("claude-live");
        passport(&d, A, "a", "claude", 10, r#","card":{"stage":"idle","last":"message: делай"}"#);
        let s = HashMap::from([(A.to_string(), ChatStatus::Busy)]);
        let n = nodes_in(&d, P, 1, &s);
        assert_eq!((n[0].stage.as_str(), n[0].live), ("working", true));
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_busy_state_beats_a_stale_idle_card() {
        let d = dir("stale");
        passport(&d, A, "a", "pi", 10, r#","card":{"stage":"idle","last":"message: продолжай"}"#);
        std::fs::write(d.join(format!("{A}.state")), format!(r#"{{"pid":{},"status":"busy","pane":1}}"#, std::process::id())).unwrap();
        assert_eq!(nodes_in(&d, P, 1, &HashMap::new())[0].stage, "working");
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn feed_skips_partial_and_broken_lines_and_orders_by_time() {
        let d = dir("feed");
        passport(&d, A, "a", "pi", 1, "");
        passport(&d, B, "b", "pi", 2, "");
        let long = "я".repeat(500);
        std::fs::write(
            d.join(format!("{A}.jsonl")),
            format!(
                "{{\"n\":1,\"at\":5.0,\"way\":\"down\",\"kind\":\"task\",\"text\":\"{long}\"}}\nмусор\n{{\"n\":2,\"at\":7.0,\"way\":\"up\",\"kind\":\"done\",\"text\":\"x\"}}\n{{\"n\":3,\"at\":9.0,\"way\":\"up\",\"ki"
            ),
        )
        .unwrap();
        std::fs::write(
            d.join(format!("{B}.jsonl")),
            "{\"n\":1,\"at\":5.0,\"way\":\"up\",\"kind\":\"ask\",\"text\":\"y\"}\n",
        )
        .unwrap();
        let e = feed_in(&d, P, 10);
        assert_eq!(e.len(), 3);
        // Равные at: по порядку подчатов.
        assert_eq!((e[0].from.as_str(), e[0].to.as_str(), e[0].text.chars().count()), ("main", "a", 400));
        assert_eq!((e[1].from.as_str(), e[1].kind.as_str()), ("b", "ask"));
        assert_eq!((e[2].from.as_str(), e[2].to.as_str(), e[2].at), ("a", "main", 7));
        let last = feed_in(&d, P, 1);
        assert_eq!(last, vec![e[2].clone()]);
        std::fs::remove_dir_all(d).unwrap();
    }

    // 1205d:app
    #[test]
    fn feed_reads_only_the_tail_of_a_long_log() {
        let d = dir("tail");
        passport(&d, A, "a", "pi", 1, "");
        let mut log = format!("{{\"n\":0,\"at\":1.0,\"way\":\"up\",\"kind\":\"tell\",\"text\":\"{}\"}}\n", "x".repeat(FEED_TAIL as usize));
        log += "{\"n\":1,\"at\":2.0,\"way\":\"up\",\"kind\":\"done\",\"text\":\"конец\"}\n";
        std::fs::write(d.join(format!("{A}.jsonl")), log).unwrap();
        let e = feed_in(&d, P, 10);
        assert_eq!(e.iter().map(|e| e.text.as_str()).collect::<Vec<_>>(), ["конец"], "the cut first line is skipped");
        std::fs::remove_dir_all(d).unwrap();
    }
}
