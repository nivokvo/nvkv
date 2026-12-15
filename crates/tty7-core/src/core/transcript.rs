//! 1205d:app — весь разговор из журнала сессии Claude Code (jsonl) для нативного вида чата.
//! Журнал — чужой формат: неизвестные поля и записи пропускаем, битую (недописанную) строку тоже.
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::agent_history::{read_tail, strip_injected};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    User,
    Assistant,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Block {
    /// Markdown как есть.
    Text(String),
    /// Вызов инструмента: имя, ввод одной строкой, первая строка результата (None, пока его нет).
    /// out: первые 40 строк результата, для раскрытия по клику.
    Tool { id: String, name: String, input: String, result: Option<String>, out: String, error: bool },
    /// Правка файла: путь и строки плюс/минус по вводу инструмента.
    /// diff: что на что заменено, пара (было, стало) на каждую правку; у Write «было» пустое.
    Edit { id: String, path: String, plus: usize, minus: usize, diff: Vec<(String, String)>, done: bool, error: bool },
    /// Мысль модели, показывается свёрнутой.
    Thought(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Msg {
    /// uuid первой записи: стабильный ключ для вида.
    pub key: String,
    pub role: Role,
    pub blocks: Vec<Block>,
    /// Время последней записи, Unix-секунды.
    pub at: Option<i64>,
    pub model: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Transcript {
    pub msgs: Vec<Msg>,
    pub title: Option<String>,
    pub cwd: Option<PathBuf>,
    /// Последний план в прочитанном хвосте: список TodoWrite или задачи TaskCreate/TaskUpdate, что новее.
    pub plan: Vec<Todo>,
    // 1205d:app: состояние разбора между кусками журнала (Follow).
    /// Задачи Task* по номеру; созданные, но ещё без номера, по id вызова.
    tasks: Vec<(String, Todo)>,
    asked: Vec<(String, Todo)>,
    /// Название дал человек (custom-title): придуманное моделью его не меняет.
    named: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Todo {
    pub text: String,
    /// Как пишет TodoWrite: pending, in_progress, completed.
    pub status: String,
}

/// 1205d:app — встроенный разговор для снимков (NVKV_CHAT_DEMO=1): идёт через тот же parse, что и журнал.
pub const DEMO: &str = r###"{"type":"ai-title","aiTitle":"Читалка ответа Claude"}
{"type":"user","uuid":"d-u1","cwd":"/Users/demo/Projects/nvkv","timestamp":"2026-12-05T10:00:00.000Z","message":{"role":"user","content":"Сделай, чтобы ответ Claude в nvkv читался по-человечески: журнал перечитывай не на каждый токен. Покажи, сколько это стоит по задержке."}}
{"type":"assistant","uuid":"d-a1","timestamp":"2026-12-05T10:00:02.000Z","message":{"model":"claude-opus-5-5","content":[{"type":"thinking","thinking":"Найти, где читается журнал, поставить дроссель и посчитать задержку."},{"type":"text","text":"Сначала посмотрю, где nvkv уже читает журнал сессии."},{"type":"tool_use","id":"d-t1","name":"Read","input":{"file_path":"src/ui/attention.rs"}}]}}
{"type":"user","uuid":"d-r1","message":{"content":[{"type":"tool_result","tool_use_id":"d-t1","content":"212 строк\n125  pub fn last_said(id: &str) -> Option<String> {\n126      let tail = transcript_tail(id, 32 * 1024)?;"}]}}
{"type":"assistant","uuid":"d-a2","message":{"model":"claude-opus-5-5","content":[{"type":"tool_use","id":"d-t2","name":"Bash","input":{"command":"rg -n \"fn read_tail\" crate"}}]}}
{"type":"user","uuid":"d-r2","message":{"content":[{"type":"tool_result","tool_use_id":"d-t2","is_error":true,"content":"rg: crate: No such file or directory (os error 2)"}]}}
{"type":"assistant","uuid":"d-a3","message":{"model":"claude-opus-5-5","content":[{"type":"tool_use","id":"d-t3","name":"TodoWrite","input":{"todos":[{"content":"Найти, где nvkv читает журнал","status":"completed"},{"content":"Добавить дроссель 250 мс","status":"completed"},{"content":"Посчитать задержку","status":"in_progress"},{"content":"Проверить cargo check","status":"pending"}]}},{"type":"text","text":"## Что меняю\n\nСейчас `last_said` достаёт только последнюю строку, а читалке нужен весь ход. Ставлю дроссель: хвост журнала читается не чаще раза в 250 мс.\n\n- **133 мс** глаз не замечает, а перерисовок в 15 раз меньше.\n- Конец хода форсирует последнее чтение, чтобы хвост не потерялся.\n- Нет новых байт, нет и работы.\n\nТокен ждёт в среднем половину окна $T/2$ плюс разбор одного блока $t$:\n\n$$\n\\bar d = \\frac{T}{2} + t \\approx \\frac{250}{2} + 8 = 133\n$$\n\n| Когда перечитывать | Задержка | Кадров в с |\n|---|---|---|\n| на каждый токен | ≈ 0 мс | до 60 |\n| дроссель 250 мс | ≈ 133 мс | 4 |\n| по концу хода | весь ход | 1 |"}]}}
{"type":"assistant","uuid":"d-a4","message":{"model":"claude-opus-5-5","content":[{"type":"tool_use","id":"d-t4","name":"Edit","input":{"file_path":"src/ui/answer.rs","old_string":"    fn poll(&mut self, cx: &mut Context<Self>) {\n        self.blocks = parse_all(&read_tail(&self.path, MAX));\n        cx.notify();\n    }","new_string":"    fn poll(&mut self, cx: &mut Context<Self>) {\n        if self.last_read.elapsed() < TICK { return; }\n        let tail = read_tail(&self.path, 64 * 1024);\n        self.blocks = reparse_last(&tail, &self.blocks);\n        cx.notify();\n    }"}}]}}
{"type":"user","uuid":"d-r4","message":{"content":[{"type":"tool_result","tool_use_id":"d-t4","content":"The file src/ui/answer.rs has been updated."}]}}
{"type":"assistant","uuid":"d-a5","timestamp":"2026-12-05T10:01:10.000Z","message":{"model":"claude-opus-5-5","content":[{"type":"text","text":"Разбор последнего блока целиком:\n\n```rust\n// перечитываем не чаще раза в 250 мс\nconst TICK: Duration = Duration::from_millis(250);\n\nfn reparse_last(tail: &str, old: &[Block]) -> Vec<Block> {\n    let keep = old.len().saturating_sub(1);\n    let mut out = old[..keep].to_vec();\n    out.extend(parse_blocks(tail));\n    out\n}\n```\n\nОсталось проверить сборку."}]}}"###;

/// Журнал сессии id: ~/.claude/projects/<каталог>/<id>.jsonl.
pub fn find(claude: &Path, id: &str) -> Option<PathBuf> {
    // 1205d:app: id — имя файла, не путь.
    if id.is_empty() || id.contains(['/', '\\']) || id.contains("..") {
        return None;
    }
    let name = format!("{id}.jsonl");
    std::fs::read_dir(claude.join("projects"))
        .ok()?
        .flatten()
        .map(|d| d.path().join(&name))
        .find(|p| p.is_file())
}

/// Последние keep сообщений из хвоста файла длиной cap байт.
// shortcut: читаем только хвост cap байт, начало очень длинного журнала не видно; хватит, пока показываем последние keep.
pub fn read(path: &Path, cap: u64, keep: usize) -> Option<Transcript> {
    Follow::default().next(path, cap, keep)
}

/// 1205d:app — журнал, дочитываемый с прошлого места: Claude Code его только дописывает,
/// так что после первого чтения разбираются только новые целые строки.
#[derive(Default)]
pub struct Follow {
    path: PathBuf,
    /// Время создания файла: другой файл на том же пути читается заново.
    born: Option<std::time::SystemTime>,
    /// Байт после последней разобранной строки.
    pos: u64,
    t: Transcript,
}

impl Follow {
    /// Разговор после прироста журнала; None, если новых целых строк нет или файл не читается.
    /// Первое чтение, другой или укоротившийся файл, прирост больше cap: заново с хвоста cap байт.
    pub fn next(&mut self, path: &Path, cap: u64, keep: usize) -> Option<Transcript> {
        use std::io::{Read, Seek, SeekFrom};
        let mut file = std::fs::File::open(path).ok()?;
        let meta = file.metadata().ok()?;
        let (len, born) = (meta.len(), meta.created().ok());
        let fresh = self.path != path || self.born != born || len < self.pos || len - self.pos > cap;
        if fresh {
            *self = Follow { path: path.into(), born, pos: len.saturating_sub(cap), t: Transcript::default() };
        }
        file.seek(SeekFrom::Start(self.pos)).ok()?;
        let mut bytes = Vec::new();
        file.take(len - self.pos).read_to_end(&mut bytes).ok()?;
        // Хвост начался посреди строки: её начала нет.
        let start = match fresh && self.pos > 0 {
            true => bytes.iter().position(|&b| b == b'\n').map_or(bytes.len(), |i| i + 1),
            false => 0,
        };
        // Недописанная последняя строка ждёт следующего раза.
        let end = bytes.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1).max(start);
        if !fresh && end == 0 {
            return None;
        }
        self.pos += end as u64;
        self.t.feed(&String::from_utf8_lossy(&bytes[start..end]));
        self.t.trim(keep);
        // В длинном журнале название и cwd могли остаться в начале, за хвостом.
        if fresh && len > cap && (self.t.title.is_none() || self.t.cwd.is_none()) {
            let head = parse(&read_head(path, HEAD)?, 0);
            if self.t.title.is_none() {
                (self.t.title, self.t.named) = (head.title, head.named);
            }
            self.t.cwd = self.t.cwd.take().or(head.cwd);
        }
        Some(self.t.clone())
    }
}

const HEAD: u64 = 64 * 1024;

/// Первые cap байт; оборванная последняя строка просто не разберётся.
fn read_head(path: &Path, cap: u64) -> Option<String> {
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(path).ok()?.take(cap).read_to_end(&mut bytes).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

pub fn parse(text: &str, keep: usize) -> Transcript {
    let mut t = Transcript::default();
    t.feed(text);
    t.trim(keep);
    t
}

impl Transcript {
    /// Разбирает следующие строки журнала поверх уже разобранных.
    fn feed(&mut self, text: &str) {
        let t = self;
        for line in text.lines() {
            // Большая часть журнала — служебные записи и вывод инструментов: разбираем только нужные.
            // 1205d:app: без "cwd": он почти в каждой записи и ничего не отсекал; cwd есть в записях user.
            if !["\"user\"", "\"assistant\"", "-title\"", "\"queued_command\""].iter().any(|w| line.contains(w)) {
                continue;
            }
            let Ok(r) = serde_json::from_str::<Value>(line) else { continue };
            if t.cwd.is_none() {
                t.cwd = r.get("cwd").and_then(Value::as_str).map(PathBuf::from);
            }
            match r.get("type").and_then(Value::as_str) {
                // Имя от человека важнее придуманного моделью; из каждого берём последнее.
                Some("custom-title") => {
                    t.named = true;
                    t.title = s(&r, "customTitle").or(t.title.take());
                }
                Some("ai-title") if !t.named => t.title = s(&r, "aiTitle").or(t.title.take()),
                Some("user") if !aside(&r) => user(t, &r),
                // 1205d:app: сообщение, набранное, пока агент работал, лежит вложением queued_command, а не записью user
                Some("attachment") if !aside(&r) => queued(&mut t.msgs, &r),
                Some("assistant") if !aside(&r) => {
                    plan(t, &r);
                    assistant(&mut t.msgs, &r)
                }
                _ => {}
            }
        }
    }

    fn trim(&mut self, keep: usize) {
        let extra = self.msgs.len().saturating_sub(keep);
        self.msgs.drain(..extra);
    }
}

fn s(r: &Value, key: &str) -> Option<String> {
    r.get(key)?.as_str().map(str::trim).filter(|v| !v.is_empty()).map(str::to_string)
}

/// Записи не из разговора: подзадачи, служебные вставки, сжатие.
fn aside(r: &Value) -> bool {
    ["isSidechain", "isMeta", "isCompactSummary", "isVisibleInTranscriptOnly"]
        .iter()
        .any(|k| r.get(k).and_then(Value::as_bool) == Some(true))
}

/// Начала записей пользователя, которые пишет харнесс, а не человек.
const HARNESS: [&str; 10] = [
    "<command-name>",
    "<command-message>",
    "<command-args>",
    "<local-command-stdout>",
    "<local-command-stderr>",
    "<local-command-caveat>",
    "<bash-input>",
    "<bash-stdout>",
    "<bash-stderr>",
    "<task-notification>",
];

/// 1205d:app — реплика человека, впитанная посреди хода.
fn queued(msgs: &mut Vec<Msg>, r: &Value) {
    let Some(a) = r.get("attachment").filter(|a| s(a, "type").as_deref() == Some("queued_command")) else { return };
    if a.get("commandMode").and_then(Value::as_str).is_some_and(|m| m != "prompt") {
        return;
    }
    let Some(text) = s(a, "prompt").map(|p| strip_injected(&p).to_string()).filter(|p| !p.is_empty()) else { return };
    msgs.push(Msg {
        key: s(r, "uuid").unwrap_or_else(|| msgs.len().to_string()),
        role: Role::User,
        blocks: vec![Block::Text(text)],
        at: r.get("timestamp").and_then(Value::as_str).and_then(unix),
        model: None,
    });
}

fn user(t: &mut Transcript, r: &Value) {
    let msgs = &mut t.msgs;
    let Some(content) = r.get("message").and_then(|m| m.get("content")) else { return };
    let mut said = Vec::new();
    let parts: Vec<&Value> = match content {
        Value::Array(parts) => parts.iter().collect(),
        other => vec![other],
    };
    for p in parts {
        let text = p.as_str().or_else(|| (p.get("type")?.as_str()? == "text").then(|| p.get("text")?.as_str()).flatten());
        match (text, p.get("type").and_then(Value::as_str)) {
            (Some(text), _) => {
                let text = strip_injected(text);
                // Команды и вывод харнесса не реплики; прочий текст с «<» (HTML, «<3») — реплика. 1205d:app
                if !text.is_empty() && !HARNESS.iter().any(|t| text.starts_with(t)) && !text.starts_with("Caveat:") {
                    said.push(text.to_string());
                }
            }
            (None, Some("image")) => said.push("[картинка]".into()),
            (None, Some("tool_result")) => {
                answer(msgs, p);
                created(&mut t.tasks, &mut t.asked, &mut t.plan, p);
            }
            _ => {}
        }
    }
    if !said.is_empty() {
        msgs.push(Msg {
            key: s(r, "uuid").unwrap_or_else(|| msgs.len().to_string()),
            role: Role::User,
            blocks: vec![Block::Text(said.join("\n\n"))],
            at: r.get("timestamp").and_then(Value::as_str).and_then(unix),
            model: None,
        });
    }
}

/// Результат инструмента ложится в его вызов, отдельной реплики нет.
fn answer(msgs: &mut [Msg], p: &Value) {
    let Some(id) = p.get("tool_use_id").and_then(Value::as_str) else { return };
    let error = p.get("is_error").and_then(Value::as_bool) == Some(true);
    let text = result_text(p);
    for b in msgs.iter_mut().rev().take(4).flat_map(|m| m.blocks.iter_mut().rev()) {
        match b {
            Block::Tool { id: i, result, out, error: e, .. } if i == id => {
                *result = Some(short(&text, 80));
                *out = head(text.trim_matches('\n'), 40, 400);
                *e = error;
                return;
            }
            Block::Edit { id: i, done, error: e, .. } if i == id => {
                *done = true;
                *e = error;
                return;
            }
            _ => {}
        }
    }
}

fn result_text(p: &Value) -> String {
    match p.get("content") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(parts)) => parts.iter().filter_map(|x| x.get("text")?.as_str()).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    }
}

/// 1205d:app — TaskCreate получает номер задачи только в ответе: «Task #3 created successfully: …».
fn created(tasks: &mut Vec<(String, Todo)>, asked: &mut Vec<(String, Todo)>, plan: &mut Vec<Todo>, p: &Value) {
    let Some(at) = p.get("tool_use_id").and_then(Value::as_str).and_then(|id| asked.iter().position(|(i, _)| i == id))
    else {
        return;
    };
    let todo = asked.remove(at).1;
    let text = result_text(p);
    let Some(n) = text.trim_start().strip_prefix("Task #").and_then(|x| x.split_whitespace().next()) else { return };
    if p.get("is_error").and_then(Value::as_bool) != Some(true) {
        tasks.push((n.to_string(), todo));
        *plan = tasks.iter().map(|(_, x)| x.clone()).collect();
    }
}

/// 1205d:app — план из вызовов этой записи: TodoWrite присылает весь список, TaskUpdate меняет одну задачу.
fn plan(t: &mut Transcript, r: &Value) {
    let Some(parts) = r.get("message").and_then(|m| m.get("content")).and_then(Value::as_array) else { return };
    for p in parts {
        let (Some(name), Some(input)) = (p.get("name").and_then(Value::as_str), p.get("input")) else { continue };
        let f = |k: &str| input.get(k).and_then(Value::as_str).map(str::to_string);
        match name {
            "TodoWrite" => {
                let Some(items) = input.get("todos").and_then(Value::as_array) else { continue };
                t.plan = items
                    .iter()
                    .filter_map(|x| {
                        let f = |k: &str| x.get(k).and_then(Value::as_str).map(str::to_string);
                        Some(Todo { text: f("content")?, status: f("status").unwrap_or_default() })
                    })
                    .collect();
            }
            "TaskCreate" => {
                if let (Some(id), Some(text)) = (p.get("id").and_then(Value::as_str), f("subject")) {
                    t.asked.push((id.to_string(), Todo { text, status: "pending".into() }));
                }
            }
            "TaskUpdate" => {
                let Some(id) = f("taskId") else { continue };
                let status = f("status");
                match t.tasks.iter().position(|(i, _)| *i == id) {
                    Some(at) if status.as_deref() == Some("deleted") => drop(t.tasks.remove(at)),
                    Some(at) => {
                        let x = &mut t.tasks[at].1;
                        x.status = status.unwrap_or(std::mem::take(&mut x.status));
                        x.text = f("subject").unwrap_or(std::mem::take(&mut x.text));
                    }
                    // Задача создана раньше прочитанного хвоста: видна, только если обновление её называет.
                    None => match (f("subject"), status) {
                        (Some(text), status) if status.as_deref() != Some("deleted") => {
                            t.tasks.push((id, Todo { text, status: status.unwrap_or_else(|| "pending".into()) }))
                        }
                        _ => continue,
                    },
                }
                t.plan = t.tasks.iter().map(|(_, x)| x.clone()).collect();
            }
            _ => {}
        }
    }
}

fn assistant(msgs: &mut Vec<Msg>, r: &Value) {
    let Some(m) = r.get("message") else { return };
    let blocks: Vec<Block> = match m.get("content") {
        Some(Value::String(t)) => vec![Block::Text(t.clone())],
        Some(Value::Array(parts)) => parts.iter().filter_map(block).collect(),
        _ => return,
    };
    let blocks: Vec<Block> =
        blocks.into_iter().filter(|b| !matches!(b, Block::Text(t) | Block::Thought(t) if t.trim().is_empty())).collect();
    let ours = matches!(msgs.last(), Some(Msg { role: Role::Assistant, .. }));
    // 1205d:app: пустая запись (скрытая мысль) не начинает пустой пузырь.
    if blocks.is_empty() && !ours {
        return;
    }
    // Один ход — одна реплика, хотя модель пишет его многими записями.
    if !ours {
        msgs.push(Msg {
            key: s(r, "uuid").unwrap_or_else(|| msgs.len().to_string()),
            role: Role::Assistant,
            blocks: Vec::new(),
            at: None,
            model: None,
        });
    }
    let last = msgs.last_mut().expect("pushed above");
    last.blocks.extend(blocks);
    last.at = r.get("timestamp").and_then(Value::as_str).and_then(unix).or(last.at);
    last.model = s(m, "model").filter(|x| !x.starts_with('<')).or(last.model.take());
}

fn block(p: &Value) -> Option<Block> {
    let field = |k: &str| p.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
    Some(match p.get("type")?.as_str()? {
        "text" => Block::Text(field("text")),
        "thinking" => Block::Thought(field("thinking")),
        // 1205d:app: список дел показывает план над полем ввода, в ленте он лишний.
        "tool_use" if PLAN_TOOLS.contains(&p.get("name")?.as_str()?) => return None,
        "tool_use" => {
            let (id, name, input) = (field("id"), field("name"), p.get("input").cloned().unwrap_or_default());
            let lines = |k: &str| input.get(k).and_then(Value::as_str).map_or(0, |t| t.lines().count());
            let text = |e: &Value, k: &str| head(e.get(k).and_then(Value::as_str).unwrap_or_default(), 200, 400);
            match (name.as_str(), input.get("file_path").and_then(Value::as_str)) {
                ("Edit" | "Write" | "MultiEdit", Some(path)) => {
                    let (plus, minus) = match input.get("edits").and_then(Value::as_array) {
                        Some(edits) => edits.iter().fold((0, 0), |(p, m), e| {
                            let n = |k: &str| e.get(k).and_then(Value::as_str).map_or(0, |t| t.lines().count());
                            (p + n("new_string"), m + n("old_string"))
                        }),
                        None => (lines("new_string") + lines("content"), lines("old_string")),
                    };
                    let diff = match input.get("edits").and_then(Value::as_array) {
                        Some(edits) => edits.iter().map(|e| (text(e, "old_string"), text(e, "new_string"))).collect(),
                        None => vec![(text(&input, "old_string"), text(&input, "new_string") + &text(&input, "content"))],
                    };
                    Block::Edit { id, path: path.to_string(), plus, minus, diff, done: false, error: false }
                }
                _ => Block::Tool { id, name, input: brief(&input), result: None, out: String::new(), error: false },
            }
        }
        _ => return None,
    })
}

/// Инструменты плана: план над полем ввода, в ленте их нет.
const PLAN_TOOLS: [&str; 5] = ["TodoWrite", "TaskCreate", "TaskUpdate", "TaskList", "TaskGet"];

/// Первые n строк, каждая не длиннее w знаков.
fn head(text: &str, n: usize, w: usize) -> String {
    let cut = |l: &str| match l.chars().count() > w {
        true => format!("{}…", l.chars().take(w - 1).collect::<String>()),
        false => l.to_string(),
    };
    text.lines().take(n).map(cut).collect::<Vec<_>>().join("\n")
}

/// Ввод инструмента одной строкой: самое говорящее поле.
fn brief(input: &Value) -> String {
    const KEYS: [&str; 10] =
        ["command", "file_path", "path", "pattern", "url", "query", "description", "skill", "prompt", "code"];
    let text = KEYS
        .iter()
        .find_map(|k| input.get(k)?.as_str())
        .or_else(|| input.as_object()?.values().find_map(Value::as_str))
        .unwrap_or_default();
    short(text, 120)
}

/// Первая непустая строка, не длиннее n знаков.
fn short(text: &str, n: usize) -> String {
    let line = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or_default();
    match line.chars().count() > n {
        true => format!("{}…", line.chars().take(n - 1).collect::<String>()),
        false => line.to_string(),
    }
}

/// "2026-12-05T19:38:21.798Z" → Unix-секунды (только UTC, как пишет Claude Code).
fn unix(ts: &str) -> Option<i64> {
    let n = |a: usize, b: usize| ts.get(a..b)?.parse::<i64>().ok();
    let (y, m, d) = (n(0, 4)?, n(5, 7)?, n(8, 10)?);
    let (hh, mm, ss) = (n(11, 13)?, n(14, 16)?, n(17, 19)?);
    // Дни от 1970-01-01 по григорианскому календарю (алгоритм days_from_civil).
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    Some(days * 86_400 + hh * 3600 + mm * 60 + ss)
}

#[cfg(test)]
mod tests {

    // 1205d:app
    #[test]
    fn queued_messages() {
        let log = r#"{"type":"attachment","uuid":"q1","attachment":{"type":"queued_command","prompt":"ещё вопрос","commandMode":"prompt"}}
{"type":"attachment","uuid":"q2","attachment":{"type":"queued_command","prompt":"/x","commandMode":"bash"}}"#;
        let t = parse(log, 10);
        assert_eq!(t.msgs.len(), 1);
        assert_eq!(t.msgs[0].blocks, vec![Block::Text("ещё вопрос".into())]);
    }
    use super::*;

    const LOG: &str = r#"{"type":"queue-operation","operation":"enqueue"}
{"type":"user","uuid":"u1","cwd":"/tmp/p","timestamp":"2026-12-05T10:00:00.000Z","message":{"role":"user","content":"<system-reminder>x</system-reminder>Сделай **таблицу**"},"extra":{"новое":1}}
{"type":"user","uuid":"m1","isMeta":true,"message":{"role":"user","content":"служебное"}}
{"type":"user","uuid":"c1","message":{"role":"user","content":"<command-name>/model</command-name>"}}
{"type":"assistant","uuid":"a1","timestamp":"2026-12-05T10:00:01.000Z","message":{"model":"claude-opus-5-5","content":[{"type":"thinking","thinking":"думаю"}]}}
{"type":"assistant","uuid":"a2","message":{"model":"claude-opus-5-5","content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"git status --short\nls","description":"st"}}]}}
{"type":"user","uuid":"r1","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"\n M a.rs\n M b.rs"}]}}
{"type":"assistant","uuid":"a3","message":{"content":[{"type":"tool_use","id":"t2","name":"Edit","input":{"file_path":"/tmp/p/a.rs","old_string":"a\nb","new_string":"a\nb\nc"}}]}}
{"type":"user","uuid":"r2","message":{"content":[{"type":"tool_result","tool_use_id":"t2","is_error":true,"content":[{"type":"text","text":"не нашёл"}]}]}}
{"type":"assistant","uuid":"a4","isSidechain":true,"message":{"content":[{"type":"text","text":"подзадача"}]}}
{"type":"ai-title","aiTitle":"Таблица"}
{"type":"assistant","uuid":"a5","timestamp":"2026-12-05T10:00:09.000Z","message":{"model":"<synthetic>","content":[{"type":"text","text":"| a | b |\n|---|---|\n| 1 | 2 |"}]}}
{"type":"user","uuid":"u2","message":{"content":[{"type":"text","text":"ещё"},{"type":"image","source":{}}]}}
{"type":"assistant","uuid":"a6","message":{"content":[{"type":"te"#;

    #[test]
    fn a_log_reads_as_a_conversation() {
        let t = parse(LOG, 200);
        assert_eq!(t.title.as_deref(), Some("Таблица"));
        assert_eq!(t.cwd, Some(PathBuf::from("/tmp/p")));
        assert_eq!(t.msgs.len(), 3, "{:#?}", t.msgs);
        let (q, a, q2) = (&t.msgs[0], &t.msgs[1], &t.msgs[2]);
        assert_eq!((q.role, q.key.as_str()), (Role::User, "u1"));
        assert_eq!(q.blocks, vec![Block::Text("Сделай **таблицу**".into())]);
        assert_eq!(a.role, Role::Assistant);
        assert_eq!(a.model.as_deref(), Some("claude-opus-5-5"));
        assert_eq!(a.at, unix("2026-12-05T10:00:09Z"));
        assert_eq!(
            a.blocks,
            vec![
                Block::Thought("думаю".into()),
                Block::Tool {
                    id: "t1".into(),
                    name: "Bash".into(),
                    input: "git status --short".into(),
                    result: Some("M a.rs".into()),
                    out: " M a.rs\n M b.rs".into(),
                    error: false
                },
                Block::Edit {
                    id: "t2".into(),
                    path: "/tmp/p/a.rs".into(),
                    plus: 3,
                    minus: 2,
                    diff: vec![("a\nb".into(), "a\nb\nc".into())],
                    done: true,
                    error: true
                },
                Block::Text("| a | b |\n|---|---|\n| 1 | 2 |".into()),
            ]
        );
        assert_eq!(q2.blocks, vec![Block::Text("ещё\n\n[картинка]".into())]);
    }

    #[test]
    fn only_the_last_messages_are_kept_and_a_custom_title_wins() {
        let log = format!("{LOG}\n{{\"type\":\"custom-title\",\"customTitle\":\"Моё\"}}\n{{\"type\":\"ai-title\",\"aiTitle\":\"Позже\"}}");
        let t = parse(&log, 1);
        assert_eq!(t.msgs.len(), 1);
        assert_eq!(t.msgs[0].key, "u2");
        assert_eq!(t.title.as_deref(), Some("Моё"));
    }

    // 1205d:app
    #[test]
    fn markup_from_a_person_stays_and_harness_output_and_empty_turns_go() {
        let log = r#"{"type":"user","uuid":"h1","message":{"content":"<local-command-stdout>ok</local-command-stdout>"}}
{"type":"user","uuid":"h2","message":{"content":"<bash-input>ls</bash-input>"}}
{"type":"user","uuid":"u1","message":{"content":"<div>x</div> почему не работает"}}
{"type":"assistant","uuid":"a0","message":{"content":[{"type":"redacted_thinking","data":"…"}]}}
{"type":"user","uuid":"u2","message":{"content":"<3"}}
{"type":"assistant","uuid":"a1","message":{"content":[{"type":"text","text":" "}]}}
{"type":"assistant","uuid":"a2","message":{"content":[{"type":"text","text":"ответ"}]}}"#;
        let t = parse(log, 200);
        let keys: Vec<_> = t.msgs.iter().map(|m| m.key.as_str()).collect();
        assert_eq!(keys, ["u1", "u2", "a2"], "{:#?}", t.msgs);
        assert_eq!(t.msgs[0].blocks, vec![Block::Text("<div>x</div> почему не работает".into())]);
        assert_eq!(t.msgs[2].blocks, vec![Block::Text("ответ".into())]);
    }

    // 1205d:app
    #[test]
    fn a_title_and_cwd_beyond_the_tail_are_read_from_the_head() {
        let path = std::env::temp_dir().join(format!("tty7-transcript-head-{}.jsonl", std::process::id()));
        let mut log = String::from("{\"type\":\"custom-title\",\"customTitle\":\"Давний\"}\n{\"type\":\"user\",\"uuid\":\"u0\",\"cwd\":\"/tmp/p\",\"message\":{\"content\":\"первый\"}}\n");
        for i in 0..200 {
            log += &format!("{{\"type\":\"user\",\"uuid\":\"u{i}\",\"message\":{{\"content\":\"строка {i}\"}}}}\n");
        }
        std::fs::write(&path, &log).unwrap();
        let t = read(&path, 2000, 5).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(t.title.as_deref(), Some("Давний"));
        assert_eq!(t.cwd, Some(PathBuf::from("/tmp/p")));
        assert_eq!(t.msgs.last().unwrap().key, "u199");
    }

    // 1205d:app
    #[test]
    fn an_id_is_a_file_name_not_a_path() {
        let claude = std::env::temp_dir();
        assert_eq!(find(&claude, "../x"), None);
        assert_eq!(find(&claude, "a/b"), None);
        assert_eq!(find(&claude, ""), None);
    }

    // 1205d:app
    #[test]
    fn the_demo_is_a_full_conversation() {
        let t = parse(DEMO, 200);
        assert_eq!(t.msgs.len(), 2, "{:#?}", t.msgs);
        assert_eq!(t.title.as_deref(), Some("Читалка ответа Claude"));
        let done = t.plan.iter().filter(|x| x.status == "completed").count();
        assert_eq!((t.plan.len(), done), (4, 2));
        let b = &t.msgs[1].blocks;
        assert!(matches!(b[0], Block::Thought(_)));
        assert!(b.iter().any(|x| matches!(x, Block::Tool { error: true, result: Some(_), .. })));
        assert!(b.iter().any(|x| matches!(x, Block::Edit { done: true, error: false, .. })));
        assert!(!b.iter().any(|x| matches!(x, Block::Tool { name, .. } if name == "TodoWrite")), "план над полем ввода, не в ленте");
        let text: String = b.iter().filter_map(|x| match x { Block::Text(s) => Some(s.as_str()), _ => None }).collect();
        assert!(["$$", "| дроссель 250 мс |", "```rust", "## "].iter().all(|w| text.contains(w)));
    }

    // 1205d:app
    #[test]
    fn find_looks_in_every_project_folder() {
        let claude = std::env::temp_dir().join(format!("tty7-transcript-find-{}", std::process::id()));
        let dir = claude.join("projects").join("-Users-x-p");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("abc.jsonl"), "").unwrap();
        let got = find(&claude, "abc");
        std::fs::remove_dir_all(&claude).unwrap();
        assert_eq!(got, Some(dir.join("abc.jsonl")));
    }

    #[test]
    fn the_plan_is_the_last_todo_list() {
        let log = r#"{"type":"assistant","uuid":"a1","message":{"content":[{"type":"tool_use","id":"t1","name":"TodoWrite","input":{"todos":[{"content":"Найти","status":"completed","activeForm":"Ищу"},{"content":"Сделать","status":"in_progress","activeForm":"Делаю"}]}}]}}
{"type":"assistant","uuid":"a2","message":{"content":[{"type":"text","text":"ок"}]}}"#;
        let plan = parse(log, 200).plan;
        let want = [("Найти", "completed"), ("Сделать", "in_progress")]
            .map(|(text, status)| Todo { text: text.into(), status: status.into() });
        assert_eq!(plan, want);
    }

    // 1205d:app
    #[test]
    fn tasks_make_the_plan_and_stay_out_of_the_feed() {
        let call = |n: &str, name: &str, input: &str| {
            format!(r#"{{"type":"assistant","uuid":"a{n}","message":{{"content":[{{"type":"tool_use","id":"t{n}","name":"{name}","input":{input}}}]}}}}"#)
        };
        let done = |n: &str, text: &str| {
            format!(r#"{{"type":"user","uuid":"r{n}","message":{{"content":[{{"type":"tool_result","tool_use_id":"t{n}","content":"{text}"}}]}}}}"#)
        };
        let log = [
            call("1", "TaskCreate", r#"{"subject":"Найти","description":"d","activeForm":"Ищу"}"#),
            done("1", "Task #1 created successfully: Найти"),
            call("2", "TaskCreate", r#"{"subject":"Лишнее","description":"d"}"#),
            done("2", "Task #2 created successfully: Лишнее"),
            call("3", "TaskCreate", r#"{"subject":"Сделать","description":"d"}"#),
            done("3", "Task #3 created successfully: Сделать"),
            call("4", "TaskUpdate", r#"{"taskId":"1","status":"completed"}"#),
            call("5", "TaskUpdate", r#"{"taskId":"2","status":"deleted"}"#),
            call("6", "TaskUpdate", r#"{"taskId":"3","status":"in_progress","subject":"Сделать всё"}"#),
            call("7", "TaskList", "{}"),
            call("8", "TaskUpdate", r#"{"taskId":"9","status":"completed"}"#),
        ]
        .join("\n");
        let t = parse(&log, 200);
        let want = [("Найти", "completed"), ("Сделать всё", "in_progress")]
            .map(|(text, status)| Todo { text: text.into(), status: status.into() });
        assert_eq!(t.plan, want);
        assert!(t.msgs.iter().all(|m| m.blocks.is_empty()), "{:#?}", t.msgs);
        // Более поздний TodoWrite заменяет план целиком.
        let log = format!("{log}\n{}", call("9", "TodoWrite", r#"{"todos":[{"content":"Одно","status":"pending"}]}"#));
        assert_eq!(parse(&log, 200).plan, [Todo { text: "Одно".into(), status: "pending".into() }]);
    }

    // 1205d:app
    #[test]
    fn a_growing_log_is_read_from_where_it_stopped() {
        use std::io::Write;
        let path = std::env::temp_dir().join(format!("tty7-transcript-follow-{}.jsonl", std::process::id()));
        let lines: Vec<&str> = LOG.lines().collect();
        let (whole, cut) = (&lines[..lines.len() - 1], lines.len() / 2);
        std::fs::write(&path, whole[..cut].join("\n") + "\n").unwrap();
        let mut f = Follow::default();
        let first = f.next(&path, 1 << 20, 200).unwrap();
        assert_eq!(first, parse(&whole[..cut].join("\n"), 200));
        assert_eq!(f.next(&path, 1 << 20, 200), None, "нового нет");
        // Недописанная строка ждёт; дописанная разбирается одна, ход ответа продолжается.
        let rest = whole[cut..].join("\n") + "\n";
        let (a, b) = rest.split_at(rest.len() / 2 + 1);
        let mut file = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
        file.write_all(a.as_bytes()).unwrap();
        f.next(&path, 1 << 20, 200);
        file.write_all(b.as_bytes()).unwrap();
        let got = f.next(&path, 1 << 20, 200).unwrap();
        assert_eq!(got, parse(&whole.join("\n"), 200), "по кускам как целиком");
        assert_eq!(f.pos, std::fs::metadata(&path).unwrap().len());
        // Файл стал короче: читается заново.
        std::fs::write(&path, lines[1].to_string() + "\n").unwrap();
        let again = f.next(&path, 1 << 20, 200).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(again.msgs.len(), 1);
        assert_eq!(again.msgs[0].key, "u1");
    }

    #[test]
    fn timestamps_are_utc_seconds() {
        assert_eq!(unix("1970-01-01T00:00:00.000Z"), Some(0));
        assert_eq!(unix("2026-12-05T19:38:21.798Z"), Some(1_796_499_501));
        assert_eq!(unix("bad"), None);
    }

    #[test]
    fn long_lines_are_cut() {
        assert_eq!(short(&"я".repeat(10), 5), "яяяя…");
        assert_eq!(brief(&serde_json::json!({"x": 1, "other": "z"})), "z");
    }
}
