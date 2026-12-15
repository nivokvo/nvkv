//! 1205d:app — граф работы оркестратора: файл graph.json, шаблоны, уровни по needs.
use std::collections::HashSet;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use tty7_core::core::orch::{Node, short_count};

/// Корень графа — сам оркестратор, узлом не хранится.
pub const ROOT: &str = "root";

pub const KINDS: [(&str, &str); 6] = [
    ("research", "Research"),
    ("build", "Build"),
    ("review", "Review"),
    ("integrate", "Integration"),
    ("qa", "Final QA"),
    ("custom", "Свой"),
];

// 1205d:app: значки узлов: ключ в graph.json и подпись в меню
pub const ICONS: [(&str, &str); 10] = [
    ("search", "Поиск"),
    ("hammer", "Молоток"),
    ("eye", "Глаз"),
    ("merge", "Слияние"),
    ("check", "Галочка"),
    ("flask", "Колба"),
    ("doc", "Документ"),
    ("chat", "Чат"),
    ("terminal", "Терминал"),
    ("star", "Звезда"),
];

/// 1205d:app: у чата есть граф — это оркестратор, даже пока подчатов нет. Ответ «нет» живёт 5 с.
pub fn has_graph(id: &str) -> bool {
    use std::{cell::RefCell, collections::HashMap, time::{Duration, Instant}};
    thread_local!(static SEEN: RefCell<HashMap<String, (bool, Instant)>> = RefCell::new(HashMap::new()));
    SEEN.with(|s| {
        let mut s = s.borrow_mut();
        if let Some((yes, at)) = s.get(id)
            && (*yes || at.elapsed() < Duration::from_secs(5))
        {
            return *yes;
        }
        let yes = path(id).exists();
        s.insert(id.to_string(), (yes, Instant::now()));
        yes
    })
}

/// 1207: оркестрацию закрыли (Глеб кнопкой «Чат» сверху или сам оркестратор: orch-shelf close): чат открывается чатом.
pub fn closed(id: &str) -> bool {
    path(id).with_file_name("closed").exists()
}

pub fn set_closed(id: &str, on: bool) {
    let p = path(id).with_file_name("closed");
    let _ = match on {
        true => p.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|_| std::fs::write(&p, "")),
        false => std::fs::remove_file(&p),
    };
}

/// Значок по виду блока, пока оркестратор не выбрал свой.
pub fn default_icon(kind: &str) -> &'static str {
    match kind {
        "research" => "search",
        "build" => "hammer",
        "review" => "eye",
        "integrate" => "merge",
        "qa" => "check",
        _ => "star",
    }
}

// 1205d:app: усилие узла: у Claude --effort, у DeepSeek (pi) --thinking; пусто — выберет оркестратор
pub const EFFORTS: [(&str, &str); 6] = [("", "Авто"), ("low", "low"), ("medium", "medium"), ("high", "high"), ("xhigh", "xhigh"), ("max", "max")];
pub const DS_EFFORTS: [(&str, &str); 5] = [("", "Авто"), ("off", "без размышлений"), ("low", "low"), ("medium", "medium"), ("high", "high")];

pub fn efforts(model: &str) -> &'static [(&'static str, &'static str)] {
    if model == "deepseek" { &DS_EFFORTS } else { &EFFORTS }
}

pub const MODELS: [(&str, &str); 5] =
    [("auto", "Авто"), ("opus", "Opus"), ("sonnet", "Sonnet"), ("haiku", "Haiku"), ("deepseek", "DeepSeek")];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GNode {
    pub id: String,
    pub kind: String,
    pub title: String,
    #[serde(default = "auto")]
    pub model: String,
    #[serde(default)]
    pub needs: Vec<String>,
    #[serde(default = "todo")]
    pub status: String,
    /// Имя подчата, который ведёт узел; по нему берётся живое состояние.
    #[serde(default)]
    pub chat: String,
    /// 1205d:app: что делает узел, одна строка; старые файлы без поля читаются как пустое.
    #[serde(default)]
    pub goal: String,
    #[serde(default)]
    pub icon: String,
    #[serde(default)]
    pub effort: String,
    /// 1205d:app: место на холсте у блока без связей (needs пусто): лежит там, куда положили.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pos: Option<(f32, f32)>,
    /// Лимиты узла, ставит оркестратор: работающий подчат, перешагнувший любой из них, встаёт на паузу. Нет поля — без лимита.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_steps: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u64>,
    /// Строка хода, пишет сам узел (subchat progress); видна в «Сейчас».
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    /// Мягкие зависимости: старт по контракту раньше, check после их сдачи (решает оркестратор, панель не рисует).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub needs_soft: Vec<String>,
    /// Поля оркестратора, которых панель не знает (check, skills…): правка блока в панели их не стирает.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Graph {
    #[serde(default = "auto")]
    pub mode: String,
    #[serde(default)]
    pub nodes: Vec<GNode>,
    /// Поля, которых панель не знает (cwd графа и др.): при сохранении правок Глеба не теряются.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

fn auto() -> String {
    "auto".into()
}
fn todo() -> String {
    "todo".into()
}

impl Default for Graph {
    fn default() -> Self {
        Graph { mode: auto(), nodes: Vec::new(), extra: Default::default() }
    }
}

pub fn path(id: &str) -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_default();
    PathBuf::from(home).join(".local/state/orch").join(id).join("graph.json")
}

pub fn mtime(id: &str) -> Option<std::time::SystemTime> {
    std::fs::metadata(path(id)).and_then(|m| m.modified()).ok()
}

/// Нет файла или он битый — пустой граф «Авто».
pub fn read(id: &str) -> Graph {
    std::fs::read_to_string(path(id)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

pub fn write(id: &str, g: &Graph) -> std::io::Result<()> {
    let p = path(id);
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d)?;
    }
    let text = serde_json::to_string_pretty(g).map_err(std::io::Error::other)?;
    // Сначала во временный файл: оркестратор правит тот же файл, обрывок читать нельзя.
    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(tmp, p)
}

fn node(id: &str, kind: &str, needs: &[&str]) -> GNode {
    let title = KINDS.iter().find(|k| k.0 == kind).map_or(kind, |k| k.1);
    GNode { id: id.into(), kind: kind.into(), title: title.into(), model: auto(), needs: needs.iter().map(|s| s.to_string()).collect(), status: todo(), chat: String::new(), goal: String::new(), icon: String::new(), effort: String::new(), pos: None, max_steps: None, max_tokens: None, note: String::new(), needs_soft: Vec::new(), extra: Default::default() }
}

/// Работающие узлы, перешагнувшие свой лимит шагов или токенов и ещё не остановленные: (id подчата, название узла, чем упёрся).
pub fn over_limit(g: &Graph, nodes: &[Node], stopped: &HashSet<String>) -> Vec<(String, String, String)> {
    g.nodes
        .iter()
        .filter_map(|n| {
            let live = nodes.iter().find(|x| !n.chat.is_empty() && (x.name == n.chat || x.id == n.chat))?;
            if live.stage != "working" || stopped.contains(&live.id) {
                return None;
            }
            let w = &live.work;
            let why = match (n.max_steps, n.max_tokens) {
                (Some(s), _) if w.steps >= s => format!("{} шагов", w.steps),
                (_, Some(t)) if w.tokens >= t => format!("{} ток.", short_count(w.tokens)),
                _ => return None,
            };
            Some((live.id.clone(), n.title.clone(), why))
        })
        .collect()
}

/// Шаблоны: "auto", "linear", "two".
pub fn template(name: &str) -> Graph {
    let nodes = match name {
        "linear" => vec![
            node("r1", "research", &[ROOT]),
            node("b1", "build", &["r1"]),
            node("v1", "review", &["b1"]),
            node("i1", "integrate", &["v1"]),
            node("q1", "qa", &["i1"]),
        ],
        "two" => vec![
            node("r1", "research", &[ROOT]),
            node("r2", "research", &[ROOT]),
            node("b1", "build", &["r1"]),
            node("b2", "build", &["r2"]),
            node("v1", "review", &["b1"]),
            node("v2", "review", &["b2"]),
            node("i1", "integrate", &["v1", "v2"]),
            node("q1", "qa", &["i1"]),
        ],
        _ => return Graph::default(),
    };
    Graph { mode: "manual".into(), nodes, extra: Default::default() }
}

impl Graph {
    /// Уровень узла: корень 0, узел на единицу ниже самой глубокой зависимости.
    /// Неизвестная зависимость считается корнем; цикл обрывается проходами по числу узлов.
    pub fn levels(&self) -> Vec<usize> {
        let mut lv = vec![1usize; self.nodes.len()];
        for _ in 0..self.nodes.len() {
            for (i, n) in self.nodes.iter().enumerate() {
                let up = n.needs.iter().filter_map(|d| self.nodes.iter().position(|x| x.id == *d)).map(|j| lv[j]).max().unwrap_or(0);
                lv[i] = (up + 1).min(self.nodes.len() + 1);
            }
        }
        lv
    }

    fn fresh_id(&self) -> String {
        let mut k = self.nodes.len() + 1;
        while self.nodes.iter().any(|n| n.id == format!("n{k}")) {
            k += 1;
        }
        format!("n{k}")
    }

    /// 1205d:app: привязан ли узел к оркестратору: цепочка needs доходит до root (неизвестный id — как root).
    /// Узлы без такой цепочки — черновики: лежат свободно и не запускаются.
    pub fn anchored(&self) -> Vec<bool> {
        let mut a = vec![false; self.nodes.len()];
        for _ in 0..=self.nodes.len() {
            for i in 0..self.nodes.len() {
                a[i] = a[i] || self.nodes[i].needs.iter().any(|d| d == ROOT || self.nodes.iter().position(|x| x.id == *d).is_none_or(|j| a[j]));
            }
        }
        a
    }

    fn fresh(&mut self, kind: &str, needs: &[&str]) -> String {
        let id = self.fresh_id();
        let mut n = node(&id, kind, needs);
        if kind == "custom" {
            n.title = "Новый блок".into();
        }
        if self.mode == "auto" {
            self.mode = "manual".into();
        }
        self.nodes.push(n);
        id
    }

    /// Новый блок под узлом `at` (или под оркестратором) отдельной веткой; чужие связи не трогает.
    pub fn add_under(&mut self, at: &str, kind: &str) -> String {
        let at = if at == ROOT || self.nodes.iter().any(|n| n.id == at) { at } else { ROOT };
        self.fresh(kind, &[at])
    }

    /// Новый блок без связей там, куда его положили.
    pub fn add_free(&mut self, kind: &str, pos: (f32, f32)) -> String {
        let id = self.fresh(kind, &[]);
        self.place_free(&id, pos);
        id
    }

    /// Блок кладут на пустое место: входящие связи снимаются, он лежит там; зависящие от него идут следом.
    pub fn place_free(&mut self, id: &str, pos: (f32, f32)) {
        if let Some(n) = self.nodes.iter_mut().find(|n| n.id == id) {
            n.needs.clear();
            n.pos = Some(pos);
        }
    }

    /// Перенос: `id` (вместе с теми, кто от него зависит) встаёт после `target`. false — отказ: себя, потомка или то же место.
    pub fn move_after(&mut self, id: &str, target: &str) -> bool {
        if id == target || self.reaches(target, id) {
            return false;
        }
        let Some(n) = self.nodes.iter_mut().find(|n| n.id == id) else { return false };
        if n.needs == [target] {
            return false;
        }
        n.needs = vec![target.to_string()];
        true
    }

    pub fn set_title(&mut self, id: &str, title: &str) {
        if let Some(n) = self.nodes.iter_mut().find(|n| n.id == id) {
            n.title = title.into();
        }
    }

    pub fn set_icon(&mut self, id: &str, icon: &str) {
        if let Some(n) = self.nodes.iter_mut().find(|n| n.id == id) {
            n.icon = icon.into();
        }
    }

    pub fn remove(&mut self, id: &str) {
        self.nodes.retain(|n| n.id != id);
        // Кто остался без связей, лежит черновиком там же, где был (место ставит экран).
        for n in &mut self.nodes {
            n.needs.retain(|d| d != id);
        }
    }

    /// Зависит ли `from` от `to` прямо или через цепочку.
    fn reaches(&self, from: &str, to: &str) -> bool {
        if from == to {
            return true;
        }
        self.nodes.iter().find(|n| n.id == from).is_some_and(|n| n.needs.iter().any(|d| self.reaches(d, to)))
    }

    pub fn set_model(&mut self, id: &str, model: &str) {
        if let Some(n) = self.nodes.iter_mut().find(|n| n.id == id) {
            // Уровни у моделей разные: чужой уровень сбрасываем в «Авто».
            if !efforts(model).iter().any(|e| e.0 == n.effort) {
                n.effort.clear();
            }
            n.model = model.into();
        }
    }

    pub fn set_effort(&mut self, id: &str, effort: &str) {
        if let Some(n) = self.nodes.iter_mut().find(|n| n.id == id) {
            n.effort = effort.into();
        }
    }

    /// 1205d:app: провод from → to: to начинает зависеть от from. false — сам на себя, цикл или уже есть.
    pub fn connect(&mut self, from: &str, to: &str) -> bool {
        if from == to || to == ROOT || (from != ROOT && self.reaches(from, to)) {
            return false;
        }
        let Some(n) = self.nodes.iter_mut().find(|n| n.id == to) else { return false };
        if n.needs.iter().any(|d| d == from) {
            return false;
        }
        // Связь от оркестратора остаётся: «оркестратор → A, оркестратор → B, A → B» — три провода, не цепочка.
        n.needs.push(from.into());
        true
    }

    /// Убрать провод from → to; без связей узел остаётся черновиком на своём месте.
    pub fn disconnect(&mut self, from: &str, to: &str) {
        if let Some(n) = self.nodes.iter_mut().find(|n| n.id == to) {
            n.needs.retain(|d| d != from);
        }
    }
}

pub fn model_label(m: &str) -> &str {
    MODELS.iter().find(|x| x.0 == m).map_or(m, |x| x.1)
}

/// 1205d:app: что поменялось в графе словами, для оркестратора: блоки, имена, модели, связи.
pub fn changes(old: &Graph, new: &Graph) -> Vec<String> {
    let name = |g: &Graph, id: &str| match id {
        ROOT => "оркестратор".to_string(),
        _ => g.nodes.iter().find(|n| n.id == id).map_or(id.to_string(), |n| format!("«{}»", n.title)),
    };
    let model = |n: &GNode| match n.effort.is_empty() {
        true => n.model.clone(),
        false => format!("{} {}", n.model, n.effort),
    };
    let mut out = Vec::new();
    for n in &new.nodes {
        let Some(o) = old.nodes.iter().find(|o| o.id == n.id) else {
            let after: Vec<String> = n.needs.iter().map(|d| name(new, d)).collect();
            out.push(match after.is_empty() {
                true => format!("добавлен «{}» ({}, модель {}), пока без связей", n.title, n.kind, model(n)),
                false => format!("добавлен «{}» ({}, модель {}) после {}", n.title, n.kind, model(n), after.join(" и ")),
            });
            continue;
        };
        if o.title != n.title {
            out.push(format!("«{}» теперь «{}»", o.title, n.title));
        }
        if o.model != n.model || o.effort != n.effort {
            out.push(format!("{}: модель {}", name(new, &n.id), model(n)));
        }
        for d in n.needs.iter().filter(|d| !o.needs.contains(d)) {
            out.push(format!("связь {} → {}", name(new, d), name(new, &n.id)));
        }
        for d in o.needs.iter().filter(|d| !n.needs.contains(d)) {
            out.push(format!("убрана связь {} → {}", name(old, d), name(old, &n.id)));
        }
    }
    for o in old.nodes.iter().filter(|o| !new.nodes.iter().any(|n| n.id == o.id)) {
        out.push(format!("удалён «{}»", o.title));
    }
    out
}

/// Демо: «Две ветки» со статусами вперемешку.
pub fn demo() -> Graph {
    let mut g = template("two");
    let set = [("r1", "sonnet", "done"), ("r2", "sonnet", "done"), ("b1", "opus", "working"), ("b2", "sonnet", "working"), ("v1", "sonnet", "todo"), ("v2", "sonnet", "todo"), ("i1", "opus", "todo"), ("q1", "opus", "todo")];
    for (id, m, s) in set {
        if let Some(n) = g.nodes.iter_mut().find(|n| n.id == id) {
            n.model = m.into();
            n.status = s.into();
        }
    }
    g
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_fields_survive_a_panel_save() {
        let raw = r#"{"mode":"manual","cwd":"/p","nodes":[{"id":"a","kind":"build","title":"A","check":"bash checks/a.sh","skills":["design"]}]}"#;
        let g: Graph = serde_json::from_str(raw).unwrap();
        let back: serde_json::Value = serde_json::to_value(&g).unwrap();
        assert_eq!(back["cwd"], "/p");
        assert_eq!(back["nodes"][0]["check"], "bash checks/a.sh");
        assert_eq!(back["nodes"][0]["skills"][0], "design");
    }

    #[test]
    fn write_then_read_roundtrips() {
        let id = format!("graph-test-{}", std::process::id());
        let mut g = template("two");
        g.set_model("b1", "opus");
        write(&id, &g).unwrap();
        assert_eq!(read(&id), g);
        let _ = std::fs::remove_dir_all(path(&id).parent().unwrap());
        assert_eq!(read(&id), Graph::default(), "no file: empty auto graph");
    }

    #[test]
    fn templates_and_levels() {
        assert_eq!(template("auto").mode, "auto");
        assert_eq!(template("linear").levels(), [1, 2, 3, 4, 5]);
        assert_eq!(template("two").levels(), [1, 1, 2, 2, 3, 3, 4, 5]);
    }

    #[test]
    fn limits_are_optional_in_old_graphs_and_survive_a_roundtrip() {
        let old: Graph = serde_json::from_str(r#"{"mode":"manual","nodes":[{"id":"b1","kind":"build","title":"Стенд"}]}"#).unwrap();
        assert_eq!((old.nodes[0].max_steps, old.nodes[0].max_tokens), (None, None));
        assert!(!serde_json::to_string(&old).unwrap().contains("max_"), "unset limits are not written");
        let new: Graph = serde_json::from_str(r#"{"nodes":[{"id":"b1","kind":"build","title":"Стенд","max_steps":300,"max_tokens":2000000}]}"#).unwrap();
        assert_eq!((new.nodes[0].max_steps, new.nodes[0].max_tokens), (Some(300), Some(2_000_000)));
        assert_eq!(serde_json::from_str::<Graph>(&serde_json::to_string(&new).unwrap()).unwrap(), new);
    }

    #[test]
    fn only_a_working_node_past_its_limit_is_stopped_and_once() {
        let mut g = template("two");
        let live = |id: &str, stage: &str, steps, tokens| Node { id: id.into(), name: id.into(), stage: stage.into(), work: tty7_core::core::orch::Work { steps, tool: String::new(), tokens }, ..Default::default() };
        for (i, c) in ["c-r1", "c-r2", "c-b1", "c-b2"].into_iter().enumerate() {
            g.nodes[i].chat = c.into();
        }
        g.nodes[0].max_steps = Some(150); // r1: ниже лимита
        g.nodes[1].max_steps = Some(150); // r2: сдал, лимит ему уже не нужен
        g.nodes[2].max_tokens = Some(1_000_000); // b1: по токенам
        g.nodes[3].max_steps = Some(300); // b2: упёрся по шагам
        g.nodes[4].max_steps = Some(1); // v1: подчата ещё нет
        let nodes = [live("c-r1", "working", 149, 9), live("c-r2", "done", 900, 9), live("c-b1", "working", 5, 1_500_000), live("c-b2", "working", 300, 9)];
        let mut stopped = HashSet::new();
        let hit = over_limit(&g, &nodes, &stopped);
        let got: Vec<_> = hit.iter().map(|h| (h.0.as_str(), h.2.as_str())).collect();
        assert_eq!(got, [("c-b1", "1.5M ток."), ("c-b2", "300 шагов")]);
        stopped.extend(hit.into_iter().map(|h| h.0));
        assert!(over_limit(&g, &nodes, &stopped).is_empty(), "paused once, not on every poll");
    }

    fn needs(g: &Graph, id: &str) -> Vec<String> {
        g.nodes.iter().find(|n| n.id == id).unwrap().needs.clone()
    }

    #[test]
    fn new_blocks_go_under_the_pick_or_lie_free() {
        let mut g = template("linear");
        let a = g.add_under("r1", "custom");
        assert_eq!((needs(&g, &a), needs(&g, "b1")), (vec!["r1".to_string()], vec!["r1".to_string()]), "a sibling branch, b1 untouched");
        assert_eq!(g.nodes.iter().find(|n| n.id == a).unwrap().title, "Новый блок");
        let top = g.add_under(ROOT, "research");
        assert_eq!(needs(&g, &top), [ROOT]);
        let f = g.add_free("review", (40., 300.));
        assert!(needs(&g, &f).is_empty());
        let anch = g.anchored();
        assert!(!anch[g.nodes.len() - 1] && anch[0], "free block is a draft");
        g.place_free("b1", (10., 10.));
        let anch = g.anchored();
        assert!(!anch[1] && !anch[4], "b1 and what hangs on it are drafts now");
        assert!(g.connect("r1", "b1"));
        assert!(g.anchored().iter().take(5).all(|a| *a));
    }

    #[test]
    fn move_after_refuses_cycles() {
        let mut g = template("linear");
        assert!(!g.move_after("r1", "q1"), "q1 descends from r1");
        assert!(!g.move_after("b1", "b1"));
        assert!(!g.move_after("b1", "r1"), "same place");
        assert!(g.move_after("q1", "r1"));
        assert_eq!(needs(&g, "q1"), ["r1"]);
    }

    #[test]
    fn old_graph_without_new_fields_reads() {
        let g: Graph = serde_json::from_str(r#"{"nodes":[{"id":"a","kind":"build","title":"A"}]}"#).unwrap();
        assert_eq!((g.nodes[0].goal.as_str(), g.nodes[0].icon.as_str()), ("", ""));
    }

    #[test]
    fn connect_refuses_cycles_and_changes_read_as_words() {
        let mut g = template("linear");
        let old = g.clone();
        assert!(!g.connect("q1", "r1"), "r1 -> ... -> q1 already");
        assert!(!g.connect("b1", "b1"));
        assert!(g.connect("r1", "v1"));
        assert_eq!(needs(&g, "v1"), ["b1", "r1"]);
        g.disconnect("b1", "v1");
        g.set_model("q1", "opus");
        g.set_effort("q1", "high");
        let top = g.add_under(ROOT, "custom");
        assert_eq!(needs(&g, &top), [ROOT]);
        assert!(g.connect(ROOT, "v1"), "orchestrator wire stays beside the others");
        assert_eq!(needs(&g, "v1"), ["r1", ROOT]);
        g.disconnect(ROOT, "v1");
        let c = changes(&old, &g);
        assert!(c.contains(&"связь «Research» → «Review»".to_string()), "{c:?}");
        assert!(c.contains(&"убрана связь «Build» → «Review»".to_string()), "{c:?}");
        assert!(c.contains(&"«Final QA»: модель opus high".to_string()), "{c:?}");
        assert!(c.iter().any(|x| x.starts_with("добавлен «Новый блок»")), "{c:?}");
        g.set_model("q1", "deepseek");
        assert_eq!(g.nodes.iter().find(|n| n.id == "q1").unwrap().effort, "high", "high exists for deepseek too");
        g.set_effort("q1", "max");
        g.set_model("q1", "deepseek");
        assert!(changes(&g, &g).is_empty());
    }

    #[test]
    fn edit_keeps_graph_valid() {
        let mut g = template("two");
        assert!(!g.connect("q1", "r1"), "cycle refused");
        g.remove("i1");
        assert!(needs(&g, "q1").is_empty(), "orphan stays a draft, not glued to the orchestrator");
        g.disconnect("r1", "b1");
        assert!(needs(&g, "b1").is_empty());
    }
}
