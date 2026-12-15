//! The sidebar's Claude chats: how the user arranged them, which are running
//! and in what state, and how much of the plan is spent.
//!
//! Everything here is read off files Claude Code keeps anyway
//! (`~/.claude/sessions`, its statusline payload) or off our own
//! `chats.json`. Nothing here talks to the network.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The folder a chat that ran in the home directory is filed under.
pub const HOME_GROUP: &str = "Домашняя";

/// How the user arranged the chats.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Arrangement {
    pub order: Vec<String>,
    /// Folders made by hand, kept even when empty.
    pub groups: BTreeSet<String>,
    pub assign: BTreeMap<String, String>,
    pub archived: BTreeSet<String>,
    pub names: BTreeMap<String, String>,
    pub labels: BTreeMap<String, String>,
    /// A chat filed under another; an empty id undoes a fork's own parent.
    pub parents: BTreeMap<String, String>,
    pub folded: BTreeSet<String>,
    /// Chats whose subchats are folded away under their own row.
    pub folded_chats: BTreeSet<String>,
    /// Chats kept at the top of their folder.
    pub pinned: BTreeSet<String>,
    /// The workspace a folder belongs to; an empty one is in all of them, and
    /// a folder not here yet is new and goes where its chat runs.
    pub spaces: BTreeMap<String, String>,
    /// Folders put in the archive, by workspace: one can be away in one and
    /// in use in another.
    pub away: BTreeMap<String, BTreeSet<String>>,
    /// 1205b:folders: the workspaces met so far (only recorded).
    pub met: BTreeSet<String>,
    /// 1205b:folders: chats brought back one by one, by workspace, out of a
    /// folder that stays in the archive there.
    pub back: BTreeMap<String, BTreeSet<String>>,
    /// Chats put in the archive one by one, by workspace: away in that one
    /// only. `archived` holds those from before, away in every workspace.
    pub archived_in: BTreeMap<String, BTreeSet<String>>,
    /// 1211: chats the auto-archive already put away once; brought back by
    /// hand, they stay.
    pub swept: BTreeSet<String>,
}

impl Arrangement {
    /// `Err` for a file that is there and cannot be read: the caller must not
    /// write over it.
    pub fn load(path: &Path) -> Result<Self, String> {
        match std::fs::read_to_string(path) {
            Ok(text) => serde_json::from_str(&text).map_err(|e| e.to_string()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.to_string()),
        }
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        crate::core::config::write_atomic_private(path, &serde_json::to_vec_pretty(self)?)
    }

    pub fn group_of(&self, id: &str, cwd: Option<&Path>, home: &Path) -> String {
        self.assign
            .get(id)
            .cloned()
            .unwrap_or_else(|| auto_group(cwd, home))
    }

    pub fn parent_of<'a>(&'a self, id: &str, forked: Option<&'a str>) -> Option<&'a str> {
        match self.parents.get(id) {
            Some(p) => Some(p.as_str()).filter(|p| !p.is_empty()),
            None => forked,
        }
    }

    /// Every folder to draw: the user's order first, then what is new.
    pub fn ordered(&self, present: impl IntoIterator<Item = String>) -> Vec<String> {
        let mut all: BTreeSet<String> = present.into_iter().collect();
        all.extend(self.groups.iter().cloned());
        let mut out: Vec<String> = Vec::new();
        for g in &self.order {
            if all.remove(g) {
                out.push(g.clone());
            }
        }
        out.extend(all);
        out
    }

    /// Whether chat `id` was put in the archive of `space` (or of all, from before).
    pub fn is_archived(&self, id: &str, space: &str) -> bool {
        self.archived.contains(id) || self.archived_in.get(space).is_some_and(|a| a.contains(id))
    }

    /// Chat `id` goes to the archive of `space`; the other workspaces keep it.
    pub fn archive(&mut self, id: &str, space: &str) {
        self.archived_in.entry(space.to_string()).or_default().insert(id.to_string());
    }

    /// Chat `id` comes out of the archive of `space`. One archived before
    /// workspaces had archives of their own comes out of all of them.
    pub fn unarchive(&mut self, id: &str, space: &str) {
        self.archived.remove(id);
        if let Some(a) = self.archived_in.get_mut(space) {
            a.remove(id);
        }
    }

    // 1205b:folders
    /// Whether a folder is in the archive of `space`.
    pub fn is_away(&self, key: &str, space: &str) -> bool {
        self.away.get(space).is_some_and(|a| a.contains(key))
    }

    // 1205b:folders
    /// Whether chat `id` of folder `key` lies in the archive of `space`: its
    /// folder is there and the chat was not brought back on its own.
    pub fn in_archive(&self, key: &str, id: &str, space: &str) -> bool {
        self.is_away(key, space) && !self.back.get(space).is_some_and(|b| b.contains(id))
    }

    // 1205b:folders
    /// A folder nobody has placed yet lives where it was made, `born`: it is
    /// kept in every workspace, but starts in the archive of all the others,
    /// so it can be brought out wherever it is wanted.
    pub fn place_folder(&mut self, key: &str, born: &str, spaces: &[String]) {
        self.spaces.insert(key.to_string(), String::new());
        for s in spaces {
            let away = self.away.entry(s.clone()).or_default();
            if s == born {
                away.remove(key);
            } else {
                away.insert(key.to_string());
            }
        }
    }

    // 1205b:folders
    /// Note the workspaces met. Only noted: nothing moves, so a list that
    /// came in parts cannot empty a workspace.
    // 1205b:fix: no mass move to the archive by comparing lists
    pub fn meet_spaces(&mut self, spaces: &[String]) {
        self.met.extend(spaces.iter().cloned());
    }

    // 1205b:folders
    /// The whole folder goes to the archive of `space`, the chats of it
    /// that were brought back one by one (`chats`) with it.
    pub fn shelve(&mut self, key: &str, space: &str, chats: &[String]) {
        self.away.entry(space.to_string()).or_default().insert(key.to_string());
        if let Some(back) = self.back.get_mut(space) {
            back.retain(|id| !chats.contains(id));
        }
    }

    // 1205b:folders
    /// The whole folder comes back to the list of `space`.
    pub fn unshelve(&mut self, key: &str, space: &str) {
        if let Some(away) = self.away.get_mut(space) {
            away.remove(key);
        }
    }

    // 1205b:folders
    /// One chat comes back to the list of `space`: into its folder there,
    /// which shows with it alone if the folder itself stays in the archive.
    pub fn bring_back(&mut self, id: &str, key: &str, space: &str) {
        self.unarchive(id, space);
        if self.is_away(key, space) {
            self.back.entry(space.to_string()).or_default().insert(id.to_string());
        }
    }

    pub fn move_chat(&mut self, id: &str, cwd: Option<&Path>, home: &Path, to: &str) {
        if auto_group(cwd, home) == to {
            self.assign.remove(id);
        } else {
            self.assign.insert(id.to_string(), to.to_string());
        }
    }
}

fn auto_group(cwd: Option<&Path>, home: &Path) -> String {
    cwd.filter(|p| *p != home)
        .and_then(|p| p.file_name())
        .map_or_else(
            || HOME_GROUP.to_string(),
            |n| n.to_string_lossy().into_owned(),
        )
}

/// A chat's place in its folder: the chat's index and how deep it is nested.
/// `parents[i]` is the index of the chat `i` is filed under, if that chat is
/// in the same list. A ring of parents is broken at its first chat.
pub fn nest(parents: &[Option<usize>]) -> Vec<(usize, usize)> {
    nest_folded(parents, &[])
}

/// `nest`, with the chats under a folded one left out: `shut[i]` hides
/// everything filed under chat `i`. What is left keeps its depth.
pub fn nest_folded(parents: &[Option<usize>], shut: &[bool]) -> Vec<(usize, usize)> {
    #[allow(clippy::too_many_arguments)]
    fn walk(
        i: usize,
        depth: usize,
        under_shut: bool,
        parents: &[Option<usize>],
        shut: &[bool],
        seen: &mut [bool],
        out: &mut Vec<(usize, usize)>,
    ) {
        if std::mem::replace(&mut seen[i], true) {
            return;
        }
        if !under_shut {
            out.push((i, depth));
        }
        // A folded chat still claims what is under it, so the second pass
        // below cannot bring its subchats back as roots.
        let under_shut = under_shut || shut.get(i).copied().unwrap_or(false);
        for child in 0..parents.len() {
            if parents[child] == Some(i) {
                walk(child, depth + 1, under_shut, parents, shut, seen, out);
            }
        }
    }
    let mut seen = vec![false; parents.len()];
    let mut out = Vec::new();
    for i in (0..parents.len()).filter(|&i| parents[i].is_none()) {
        walk(i, 0, false, parents, shut, &mut seen, &mut out);
    }
    for i in 0..parents.len() {
        walk(i, 0, false, parents, shut, &mut seen, &mut out);
    }
    out
}

/// How many chats sit under each chat, its children's children included.
pub fn under_counts(parents: &[Option<usize>]) -> Vec<usize> {
    let mut out = vec![0; parents.len()];
    for i in 0..parents.len() {
        let mut at = parents[i];
        // Bounded, in case two chats name each other.
        for _ in 0..parents.len() {
            let Some(p) = at else { break };
            out[p] += 1;
            at = parents[p];
        }
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChatStatus {
    Idle,
    Busy,
    /// Its turn is over but a shell it started is still running.
    Shell,
    Waiting,
}

/// A running Claude, as `~/.claude/sessions/<pid>.json` describes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveChat {
    pub pid: u32,
    pub status: ChatStatus,
    /// The pane it runs in, when that pane is one of ours.
    pub pane: Option<u64>,
    pub cwd: Option<PathBuf>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SessionFile {
    pid: u32,
    session_id: String,
    #[serde(default)]
    status: String,
    cwd: Option<PathBuf>,
}

pub(crate) fn parse_live(text: &str) -> Option<(String, LiveChat)> {
    let s: SessionFile = serde_json::from_str(text).ok()?;
    let status = match s.status.as_str() {
        "busy" => ChatStatus::Busy,
        "shell" => ChatStatus::Shell,
        "waiting" => ChatStatus::Waiting,
        _ => ChatStatus::Idle,
    };
    Some((
        s.session_id,
        LiveChat {
            pid: s.pid,
            status,
            pane: None,
            cwd: s.cwd,
        },
    ))
}

/// Running chats by session id. `panes` remembers which pane a pid is in, so
/// each process is asked once.
pub fn live_chats(
    claude: &Path,
    panes: &mut HashMap<u32, Option<u64>>,
) -> HashMap<String, LiveChat> {
    let mut out = HashMap::new();
    let Ok(dir) = std::fs::read_dir(claude.join("sessions")) else {
        return out;
    };
    for entry in dir.flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let Some((id, mut live)) = std::fs::read_to_string(&path)
            .ok()
            .and_then(|t| parse_live(&t))
        else {
            continue;
        };
        if !process_alive(live.pid) {
            continue;
        }
        live.pane = *panes.entry(live.pid).or_insert_with(|| pane_of(live.pid));
        out.insert(id, live);
    }
    let pids: BTreeSet<u32> = out.values().map(|l| l.pid).collect();
    panes.retain(|pid, _| pids.contains(pid));
    out
}

/// A subagent of a chat: what it was sent to do and how far it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubChat {
    pub path: PathBuf,
    pub title: String,
    pub model: String,
    pub running: bool,
    /// When it began and was last heard from, in unix seconds.
    pub began: u64,
    pub heard: u64,
    /// What it holds in context.
    pub tokens: u64,
}

/// What `~/bin/subchat` writes into a chat's passport for the sidebar: what
/// the chat waits on and its last word. The rest of a chat the terminal can
/// see for itself.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Card {
    /// "asking", "working", "done", "stuck" or "idle".
    pub stage: String,
    /// The last message, cut short: "ask: что делать с X".
    pub last: String,
    /// Whom it is waiting for, while it is: "главный".
    pub waits_on: String,
    /// Its last report to the parent has not been read.
    pub unread: bool,
    /// When the card was written, in Unix seconds.
    pub at: u64,
}

impl Card {
    /// Stopped to ask and is sitting idle until answered: the one state a
    /// status alone cannot tell from a chat nobody has written to.
    pub fn asking(&self) -> bool {
        self.stage == "asking" || !self.waits_on.is_empty()
    }
}

/// A subchat, as `~/bin/subchat` files it: a chat another chat started and
/// talks with. A DeepSeek one runs in Pi and is known from nowhere else.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Filed {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub parent: String,
    pub cwd: PathBuf,
    /// The task graph this chat is a node of.
    #[serde(default)]
    pub run: Option<String>,
    /// When its last turn ended, in Unix seconds.
    #[serde(default)]
    pub updated: u64,
    /// What the chat said of itself; absent for one written before cards.
    #[serde(default)]
    pub card: Option<Card>,
    // 1205d:app
    #[serde(default)]
    pub model: String,
    /// When it was made, in Unix seconds.
    #[serde(default)]
    pub created: f64,
}

impl Filed {
    pub fn is_claude(&self) -> bool {
        self.kind == "claude"
    }
}

#[derive(Deserialize)]
struct FiledState {
    pid: u32,
    status: String,
    pane: Option<u64>,
}

/// How far a task graph has come, read off the run's own `state.json` — the
/// file `~/bin/subgraph` keeps anyway, small enough to read once a second.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Progress {
    /// "идёт", "готов", "провал", "остановлен".
    pub status: String,
    /// Nodes taken, out of all of them.
    pub done: u64,
    pub total: u64,
    /// The node at work and what it is doing: "img чинит 3".
    pub now: String,
    /// Tokens and dollars spent on the whole run.
    pub tokens: u64,
    pub usd: f64,
}

#[derive(Deserialize)]
struct RunState {
    #[serde(default)]
    status: String,
    #[serde(default)]
    nodes: BTreeMap<String, serde_json::Value>,
    #[serde(default)]
    ds: Option<Spend>,
    #[serde(default)]
    claude: Option<Spend>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Spend {
    #[serde(rename = "in")]
    input: u64,
    out: u64,
    usd: f64,
}

/// The run `run` of `store`, or `None` while it has no state file yet.
pub fn run_progress(store: &Path, run: &str) -> Option<Progress> {
    let text = std::fs::read(store.join("runs").join(run).join("state.json")).ok()?;
    let s: RunState = serde_json::from_slice(&text).ok()?;
    let (mut tokens, mut usd) = (0, 0.);
    for spend in [s.ds.as_ref(), s.claude.as_ref()].into_iter().flatten() {
        tokens += spend.input + spend.out;
        usd += spend.usd;
    }
    let now = s
        .nodes
        .iter()
        .find(|(_, n)| n["status"] == "идёт")
        .map(|(id, n)| match latest_try(n) {
            "" => id.clone(),
            what => format!("{id} {what}"),
        })
        .unwrap_or_default();
    Some(Progress {
        status: s.status,
        done: s.nodes.values().filter(|n| n["status"] == "принят").count() as u64,
        total: s.nodes.len() as u64,
        now,
        tokens,
        usd,
    })
}

/// The last thing the node was told to do, off its `try0`, `try1`, … fields:
/// a node being repaired for the third time says "чинит 3".
fn latest_try(node: &serde_json::Value) -> &str {
    node.as_object()
        .into_iter()
        .flatten()
        .filter(|(k, v)| k.starts_with("try") && v.is_string())
        .max_by_key(|(k, _)| k[3..].parse::<u32>().unwrap_or(0))
        .and_then(|(_, v)| v.as_str())
        .unwrap_or_default()
}

/// The subchats in `store`, by session id.
pub fn filed_chats(store: &Path) -> HashMap<String, Filed> {
    std::fs::read_dir(store)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| serde_json::from_slice::<Filed>(&std::fs::read(e.path()).ok()?).ok())
        // The id goes into a command line, so nothing but a UUID is a chat.
        .filter(|f| uuid::Uuid::try_parse(&f.id).is_ok())
        .map(|f| (f.id.clone(), f))
        .collect()
}

/// The subchats `~/bin/subchat close` put away. Claude keeps their history,
/// and the chats list leaves them out.
pub fn closed_chats(store: &Path) -> HashSet<String> {
    std::fs::read_dir(store.join("closed"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| Some(e.file_name().to_str()?.strip_suffix(".json")?.to_string()))
        .collect()
}

/// A Pi subchat that runs, as its extension says.
pub fn filed_live(store: &Path, filed: &Filed) -> Option<LiveChat> {
    let text = std::fs::read(store.join(format!("{}.state", filed.id))).ok()?;
    let s: FiledState = serde_json::from_slice(&text).ok()?;
    process_alive(s.pid).then(|| LiveChat {
        pid: s.pid,
        status: match s.status.as_str() {
            "busy" => ChatStatus::Busy,
            "waiting" => ChatStatus::Waiting,
            _ => ChatStatus::Idle,
        },
        pane: s.pane,
        cwd: Some(filed.cwd.clone()),
    })
}

/// How long a subagent that said nothing more is still taken to be at work.
const SILENT: u64 = 15 * 60;
/// How long one that ended stays listed.
const ENDED: u64 = 5;
/// shortcut: an entry longer than this hides the count before it; read further
/// back if tokens are ever seen to vanish.
const TAIL: u64 = 512 * 1024;

/// The subagents of chat `id` at work now or just done, oldest first.
pub fn sub_chats(claude: &Path, id: &str, now: u64) -> Vec<SubChat> {
    let mut out = Vec::new();
    for project in std::fs::read_dir(claude.join("projects")).into_iter().flatten().flatten() {
        let dir = project.path().join(id).join("subagents");
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            out.extend(sub_chat(&entry.path(), now));
        }
    }
    out.sort_by(|a, b| (a.began, &a.path).cmp(&(b.began, &b.path)));
    out
}

fn sub_chat(meta: &Path, now: u64) -> Option<SubChat> {
    let stem = meta.file_name()?.to_str()?.strip_suffix(".meta.json")?;
    let path = meta.with_file_name(format!("{stem}.jsonl"));
    let unix = |at: std::time::SystemTime| {
        Some(at.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs())
    };
    let file = std::fs::metadata(&path).ok()?;
    let heard = unix(file.modified().ok()?)?;
    let quiet = now.saturating_sub(heard);
    if quiet > SILENT {
        return None;
    }
    let (tokens, ended) = sub_state(&tail_of(&path).ok()?);
    if ended && quiet > ENDED {
        return None;
    }
    let told: serde_json::Value = serde_json::from_slice(&std::fs::read(meta).ok()?).ok()?;
    let text = |key: &str| told[key].as_str().unwrap_or_default().to_string();
    Some(SubChat {
        title: Some(text("description")).filter(|t| !t.is_empty()).unwrap_or_else(|| text("agentType")),
        model: text("model"),
        running: !ended,
        // Not the meta file's time: that one is written again at the end.
        began: unix(file.created().or_else(|_| file.modified()).ok()?)?,
        heard,
        tokens,
        path,
    })
}

fn tail_of(path: &Path) -> std::io::Result<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path)?;
    let len = f.metadata()?.len();
    f.seek(SeekFrom::Start(len.saturating_sub(TAIL)))?;
    let mut buf = Vec::new();
    f.take(TAIL).read_to_end(&mut buf)?;
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

/// Tokens in context, and whether the last word was the answer.
fn sub_state(tail: &str) -> (u64, bool) {
    let (mut tokens, mut ended) = (0, false);
    for line in tail.lines() {
        let Ok(e) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let m = &e["message"];
        match e["type"].as_str() {
            Some("user") => ended = false,
            // Calls made inside a script are entries too, of no model.
            Some("assistant") if m["model"] != "<synthetic>" => {
                let u = |k: &str| m["usage"][k].as_u64().unwrap_or(0);
                tokens = u("input_tokens")
                    + u("cache_creation_input_tokens")
                    + u("cache_read_input_tokens")
                    + u("output_tokens");
                ended = m["stop_reason"] == "end_turn";
            }
            _ => {}
        }
    }
    (tokens, ended)
}

#[cfg(unix)]
pub(crate) fn process_alive(pid: u32) -> bool {
    // SAFETY: signal 0 only asks whether the process exists.
    // Чужой процесс (чат агента во втором пользователе) жив, но сигнал ему
    // слать нельзя: kill отвечает EPERM.
    pid != 0
        && (unsafe { libc::kill(pid as libc::pid_t, 0) } == 0
            || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM))
}

#[cfg(not(unix))]
pub(crate) fn process_alive(_pid: u32) -> bool {
    false
}

/// The pane `pid` was started in, read off the `TTY7_PANE` its shell gave it.
fn pane_of(pid: u32) -> Option<u64> {
    let out = std::process::Command::new("/bin/ps")
        .args(["eww", "-o", "command=", "-p", &pid.to_string()])
        .output()
        .ok()?;
    String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .rev()
        .find_map(|w| w.strip_prefix("TTY7_PANE=")?.parse().ok())
}

/// Weekday (0 is Sunday), hour and minute of `at` by this machine's clock.
#[cfg(unix)]
pub fn local_time(at: i64) -> Option<(usize, i32, i32)> {
    // SAFETY: both pointers are to locals that outlive the call.
    unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        let at = at as libc::time_t;
        (!libc::localtime_r(&at, &mut tm).is_null()).then_some((
            tm.tm_wday as usize,
            tm.tm_hour,
            tm.tm_min,
        ))
    }
}

#[cfg(not(unix))]
pub fn local_time(_at: i64) -> Option<(usize, i32, i32)> {
    None
}

/// One window of the plan's limits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Limit {
    pub pct: f32,
    pub reset: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Usage {
    pub five_hour: Option<Limit>,
    pub seven_day: Option<Limit>,
    /// When the newest of these numbers came from the server.
    pub at: i64,
    /// Context used, by session id, in percent.
    pub context: HashMap<String, f32>,
    /// Tokens used, the model's window, and where it compacts by itself (0 if
    /// nowhere), by session id.
    pub tokens: HashMap<String, (f32, f32, f32)>,
}

impl Usage {
    pub fn load(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chat_is_filed_by_its_directory_until_the_user_moves_it() {
        let home = Path::new("/Users/me");
        let mut a = Arrangement::default();
        assert_eq!(
            a.group_of("x", Some(Path::new("/Users/me/job")), home),
            "job"
        );
        assert_eq!(a.group_of("x", Some(home), home), HOME_GROUP);
        assert_eq!(a.group_of("x", None, home), HOME_GROUP);
        a.move_chat("x", Some(home), home, "job");
        assert_eq!(a.group_of("x", Some(home), home), "job");
        a.move_chat("x", Some(home), home, HOME_GROUP);
        assert!(a.assign.is_empty());
    }

    #[test]
    fn folders_keep_the_users_order_and_new_ones_follow() {
        let a = Arrangement {
            order: vec!["b".into(), "gone".into(), "a".into()],
            groups: ["empty".to_string()].into(),
            ..Default::default()
        };
        assert_eq!(
            a.ordered(["a", "b", "c"].map(String::from)),
            ["b", "a", "c", "empty"]
        );
    }

    #[test]
    fn a_broken_file_is_an_error_and_a_missing_one_is_empty() {
        let dir = std::env::temp_dir().join(format!("tty7-chats-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("chats.json");
        assert_eq!(Arrangement::load(&path), Ok(Arrangement::default()));
        let mut a = Arrangement::default();
        a.archived.insert("id".into());
        a.save(&path).unwrap();
        assert_eq!(Arrangement::load(&path), Ok(a));
        std::fs::write(&path, "{").unwrap();
        assert!(Arrangement::load(&path).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    // 1205b:folders
    #[test]
    fn a_new_folder_lives_where_it_was_made() {
        let spaces = ["study", "work", "misc"].map(String::from);
        let mut a = Arrangement::default();
        a.meet_spaces(&spaces);
        // Made by hand, or by the first chat in a new folder: the same call.
        a.place_folder("new", "study", &spaces);
        assert_eq!(a.spaces["new"], "");
        assert!(!a.is_away("new", "study"));
        assert!(a.is_away("new", "work") && a.is_away("new", "misc"));
        // Brought out in one, it stays there and nowhere else.
        a.unshelve("new", "work");
        assert!(!a.is_away("new", "work") && a.is_away("new", "misc"));
    }

    // 1205b:fix
    #[test]
    fn a_workspace_seen_later_moves_nothing() {
        let mut a = Arrangement::default();
        a.meet_spaces(&["study".to_string(), "work".to_string()]);
        assert_eq!(a.met.len(), 2);
        a.meet_spaces(&["study".to_string(), "work".to_string(), "misc".to_string()]);
        assert_eq!(a.met.len(), 3);
        assert!(a.away.is_empty());
        // A folder born in it is placed by the normal rule.
        let now = ["study", "work", "misc"].map(String::from);
        a.place_folder("z", "misc", &now);
        assert!(!a.is_away("z", "misc") && a.is_away("z", "study"));
    }

    // 1205b:fix
    #[test]
    fn a_list_of_workspaces_that_came_in_parts_moves_nothing() {
        let mut a = Arrangement::default();
        a.place_folder("x", "study", &["study".to_string()]);
        a.place_folder("y", "study", &["study".to_string()]);
        let before = a.away.clone();
        // First the list is partial, then whole: no workspace is "new" to the archive.
        a.meet_spaces(&["study".to_string()]);
        a.meet_spaces(&["study".to_string(), "work".to_string(), "misc".to_string()]);
        assert_eq!(a.away, before);
        assert!(!a.is_away("x", "work") && !a.is_away("y", "misc"));
    }

    // 1205b:folders
    #[test]
    fn an_old_file_reads_and_keeps_its_archive() {
        let old = r#"{"order":["a"],"archived":["c1"],"spaces":{"a":""},
            "away":{"w":["a","b"]}}"#;
        let a: Arrangement = serde_json::from_str(old).unwrap();
        assert!(a.met.is_empty() && a.back.is_empty());
        assert!(a.is_away("a", "w") && a.in_archive("a", "c2", "w"));
        assert!(a.archived.contains("c1"));
        let mut b = a.clone();
        b.meet_spaces(&["w".to_string(), "v".to_string()]);
        assert_eq!((b.away, b.archived), (a.away, a.archived));
    }

    #[test]
    fn a_chat_archived_in_one_workspace_stays_in_the_others() {
        let mut a = Arrangement::default();
        a.archive("c1", "study");
        assert!(a.is_archived("c1", "study") && !a.is_archived("c1", "work"));
        a.unarchive("c1", "study");
        assert!(!a.is_archived("c1", "study"));
        // One from before is away everywhere and comes back everywhere.
        a.archived.insert("old".into());
        assert!(a.is_archived("old", "work"));
        a.bring_back("old", "f", "study");
        assert!(!a.is_archived("old", "work"));
        // A file without the new field still reads.
        let b: Arrangement = serde_json::from_str(r#"{"archived":["x"]}"#).unwrap();
        assert!(b.is_archived("x", "any") && b.archived_in.is_empty());
    }

    // 1205b:folders
    #[test]
    fn a_folder_and_a_chat_go_to_the_archive_and_back() {
        let mut a = Arrangement::default();
        let chats = ["c1".to_string(), "c2".to_string()];
        // The whole folder, and back.
        a.shelve("f", "w", &chats);
        assert!(a.in_archive("f", "c1", "w") && a.in_archive("f", "c2", "w"));
        assert!(!a.in_archive("f", "c1", "other"));
        a.unshelve("f", "w");
        assert!(!a.in_archive("f", "c1", "w"));
        // One chat alone, and back: the folder is not touched.
        a.archived.insert("c1".into());
        a.bring_back("c1", "f", "w");
        assert!(a.archived.is_empty() && a.back.is_empty());
        // Mixed: the folder is away, one chat of it comes back on its own.
        a.shelve("f", "w", &chats);
        a.bring_back("c2", "f", "w");
        assert!(a.in_archive("f", "c1", "w") && !a.in_archive("f", "c2", "w"));
        // Shelved again, the whole folder goes, the chat with it.
        a.shelve("f", "w", &chats);
        assert!(a.in_archive("f", "c2", "w"));
    }

    #[test]
    fn forks_nest_and_a_ring_still_lists_everyone_once() {
        assert_eq!(
            nest(&[None, Some(0), Some(1), None]),
            [(0, 0), (1, 1), (2, 2), (3, 0)]
        );
        let ring = nest(&[Some(1), Some(0)]);
        assert_eq!(ring, [(0, 0), (1, 1)]);
    }

    #[test]
    fn a_folded_chat_takes_its_subchats_with_it() {
        let parents = [None, Some(0), Some(1), None];
        assert_eq!(nest_folded(&parents, &[true]), [(0, 0), (3, 0)]);
        // Folding a leaf hides nothing.
        assert_eq!(
            nest_folded(&parents, &[false, true]),
            [(0, 0), (1, 1), (3, 0)]
        );
        assert_eq!(under_counts(&parents), [2, 1, 0, 0]);
        // A ring still ends: each side counts the other.
        assert_eq!(under_counts(&[Some(1), Some(0)]), [2, 2]);
    }

    #[test]
    fn an_unparented_fork_stays_out() {
        let mut a = Arrangement::default();
        assert_eq!(a.parent_of("x", Some("p")), Some("p"));
        a.parents.insert("x".into(), String::new());
        assert_eq!(a.parent_of("x", Some("p")), None);
    }

    #[test]
    fn a_session_file_gives_its_state() {
        let (id, live) =
            parse_live(r#"{"pid":7,"sessionId":"s","status":"waiting","name":"n"}"#).unwrap();
        assert_eq!(
            (id.as_str(), live.pid, live.status),
            ("s", 7, ChatStatus::Waiting)
        );
        assert_eq!(
            parse_live(r#"{"pid":7,"sessionId":"s"}"#).unwrap().1.status,
            ChatStatus::Idle
        );
        assert!(parse_live("{}").is_none());
    }

    #[test]
    fn a_subchat_is_read_off_its_files() {
        let dir = std::env::temp_dir().join(format!("tty7-filed-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let id = "11111111-1111-4111-8111-111111111111";
        let json = |id: &str| {
            format!(r#"{{"id":"{id}","name":"n","kind":"deepseek","parent":"p","cwd":"/","seen":1}}"#)
        };
        std::fs::write(dir.join("a.json"), json(id)).unwrap();
        std::fs::write(dir.join("b.json"), json("x; rm")).unwrap();
        let filed = filed_chats(&dir);
        assert_eq!(filed.len(), 1);
        assert_eq!(filed[id].updated, 0);
        assert!(filed_live(&dir, &filed[id]).is_none());
        let state = format!(r#"{{"pid":{},"status":"waiting","pane":4}}"#, std::process::id());
        std::fs::write(dir.join(format!("{id}.state")), state).unwrap();
        let live = filed_live(&dir, &filed[id]).unwrap();
        assert_eq!((live.status, live.pane), (ChatStatus::Waiting, Some(4)));
        assert!(closed_chats(&dir).is_empty());
        std::fs::create_dir(dir.join("closed")).unwrap();
        std::fs::write(dir.join("closed/c.json"), "").unwrap();
        std::fs::write(dir.join("closed/c.state"), "").unwrap();
        assert_eq!(closed_chats(&dir), HashSet::from(["c".to_string()]));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_card_is_read_off_the_passport() {
        let dir = std::env::temp_dir().join(format!("tty7-card-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let asked = "22222222-2222-4222-8222-222222222222";
        let plain = "33333333-3333-4333-8333-333333333333";
        std::fs::write(
            dir.join("a.json"),
            format!(
                r#"{{"id":"{asked}","name":"img","kind":"claude","parent":"p","cwd":"/w",
                    "run":"nvkv","card":{{"stage":"asking","last":"ask: что делать с X",
                    "waits_on":"главный","unread":true,"tokens":123000,"usd":0.4}}}}"#
            ),
        )
        .unwrap();
        // A passport written before cards still reads, with no card at all.
        std::fs::write(
            dir.join("b.json"),
            format!(r#"{{"id":"{plain}","name":"n","kind":"deepseek","parent":"p","cwd":"/"}}"#),
        )
        .unwrap();
        let filed = filed_chats(&dir);
        let card = filed[asked].card.as_ref().expect("the card is read");
        assert!(card.asking());
        assert_eq!(card.stage, "asking");
        assert_eq!(card.waits_on, "главный");
        assert_eq!(card.last, "ask: что делать с X");
        // Unknown fields — unread, tokens, usd — are the card's own business.
        assert_eq!(filed[plain].card, None);
        assert!(!Card::default().asking());
        assert!(Card {
            stage: "working".to_string(),
            waits_on: "главный".to_string(),
            ..Card::default()
        }
        .asking());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_run_tells_how_far_it_has_come() {
        let dir = std::env::temp_dir().join(format!("tty7-run-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("runs/nvkv")).unwrap();
        let state = r#"{"parent":"p","status":"идёт","nodes":{
            "img":{"status":"идёт","start":1.5,"try0":"чинит 1","try1":"чинит 3"},
            "fold":{"status":"принят","try0":"слияние"},
            "post":{"status":"провал","fail":null}},
            "ds":{"in":59000000,"out":500000,"usd":0},
            "claude":{"in":1000,"out":500,"usd":4.39}}"#;
        std::fs::write(dir.join("runs/nvkv/state.json"), state).unwrap();
        let p = run_progress(&dir, "nvkv").expect("the run is read");
        assert_eq!((p.done, p.total), (1, 3));
        assert_eq!(p.now, "img чинит 3");
        assert_eq!(p.status, "идёт");
        assert_eq!(p.tokens, 59000000 + 500000 + 1000 + 500);
        assert!((p.usd - 4.39).abs() < 1e-9);
        // A run that has not started, or was taken away, says nothing.
        assert_eq!(run_progress(&dir, "nope"), None);
        assert_eq!(run_progress(&dir, "../nvkv"), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_subagent_is_done_when_its_last_word_is_the_answer() {
        let said = |stop: &str| {
            format!(
                r#"{{"type":"assistant","message":{{"model":"m","stop_reason":"{stop}","usage":{{"input_tokens":1,"cache_read_input_tokens":40,"output_tokens":2}}}}}}"#
            )
        };
        let inner = r#"{"type":"assistant","message":{"model":"<synthetic>","usage":{"input_tokens":0}}}"#;
        assert_eq!(sub_state(&format!("cut off\n{}\n{inner}", said("tool_use"))), (43, false));
        assert_eq!(sub_state(&said("end_turn")), (43, true));
        assert_eq!(
            sub_state(&format!("{}\n{}", said("end_turn"), r#"{"type":"user"}"#)),
            (43, false)
        );
    }
}

#[cfg(all(test, unix))]
mod alive_tests {
    #[test]
    fn foreign_pid_alive() {
        // launchd (pid 1) — процесс root: kill даёт EPERM, но он жив.
        assert!(super::process_alive(1));
        assert!(super::process_alive(std::process::id()));
        assert!(!super::process_alive(0));
    }
}
