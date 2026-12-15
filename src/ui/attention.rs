//! "Нужен ты": the terminal calls the user when a chat stops for them.
//!
//! The sidebar already knows every running Claude and its status (read off
//! ~/.claude/sessions); this turns that into a macOS notification when a
//! chat starts waiting or finishes its turn out of sight, a Dock badge with
//! how many chats need the user, and the order ⌘⇧U walks them in.

use std::collections::HashMap;

use gpui::{Context, EntityId, Global, Window};

use crate::core::chats::ChatStatus;
use crate::core::config::Config;
use crate::ui::app::Tty7App;

/// A running chat as the sidebar sees it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Row {
    pub id: String,
    pub title: String,
    pub status: ChatStatus,
    /// Its finished turn has not been looked at.
    pub unread: bool,
    /// Filed under an orchestrator by ~/bin/subchat: the orchestrator reads it.
    pub sub: bool,
    /// In the pane in front of the user in this window.
    pub front: bool,
    /// Its pane, when that is in this window.
    pub leaf: Option<EntityId>,
    /// Its pane gets the agent's own hook notifications already.
    pub hooked: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Event {
    Waits,
    Done,
}

/// Polls a finished turn must stay finished before it is announced: a queued
/// message starts the next turn at once, and that turn is not done.
const SETTLE: u32 = 2;

/// What was seen last poll, shared by every window so each change is
/// announced once.
#[derive(Default)]
pub(crate) struct Watch {
    was: HashMap<String, ChatStatus>,
    settling: HashMap<String, u32>,
    badge: Option<Option<String>>,
}

impl Global for Watch {}

impl Watch {
    /// The chats that just started waiting or finished, each once. A chat seen
    /// for the first time is a baseline, not news.
    pub(crate) fn step(&mut self, now: &[(String, ChatStatus)]) -> Vec<(String, Event)> {
        let mut out = Vec::new();
        for (id, s) in now {
            let prev = self.was.get(id).copied();
            match (prev, s) {
                (Some(p), ChatStatus::Waiting) if p != ChatStatus::Waiting => {
                    self.settling.remove(id);
                    out.push((id.clone(), Event::Waits));
                }
                (Some(ChatStatus::Busy), ChatStatus::Idle | ChatStatus::Shell) => {
                    self.settling.insert(id.clone(), 0);
                }
                (_, ChatStatus::Busy | ChatStatus::Waiting) => {
                    self.settling.remove(id);
                }
                _ => {}
            }
        }
        self.was = now.iter().cloned().collect();
        let was = &self.was;
        self.settling.retain(|id, polls| {
            if !was.contains_key(id) {
                return false;
            }
            *polls += 1;
            if *polls > SETTLE {
                out.push((id.clone(), Event::Done));
                return false;
            }
            true
        });
        out
    }
}

/// Whether a change in this chat is worth a notification.
pub(crate) fn should_notify(row: &Row, window_active: bool) -> bool {
    !row.sub && !(window_active && row.front)
}

/// Chats that need the user, in the order ⌘⇧U visits them: the waiting ones,
/// then finished turns nobody has read. Subchats are their orchestrator's.
pub(crate) fn queue(rows: &[Row]) -> Vec<&str> {
    let top = || rows.iter().filter(|r| !r.sub);
    top()
        .filter(|r| r.status == ChatStatus::Waiting)
        .chain(top().filter(|r| r.status != ChatStatus::Waiting && r.unread && !r.front))
        .map(|r| r.id.as_str())
        .collect()
}

/// The chat after `current` in `queue`, round the end; the first when
/// `current` is not in it.
pub(crate) fn next_in<'a>(queue: &[&'a str], current: Option<&str>) -> Option<&'a str> {
    let at = current.and_then(|c| queue.iter().position(|q| *q == c));
    match at {
        Some(i) => queue.get((i + 1) % queue.len()).copied(),
        None => queue.first().copied(),
    }
}

/// The Dock's label for `n` chats needing the user: none at zero.
pub(crate) fn badge_label(n: usize) -> Option<String> {
    (n > 0).then(|| n.to_string())
}

/// The last line of text Claude wrote, from the tail of its transcript.
pub(crate) fn last_said(tail: &str) -> Option<String> {
    tail.lines().rev().find_map(|line| {
        if !line.contains("\"assistant\"") {
            return None;
        }
        let v: serde_json::Value = serde_json::from_str(line).ok()?;
        if v["type"] != "assistant" {
            return None;
        }
        v["message"]["content"]
            .as_array()?
            .iter()
            .rev()
            .filter(|c| c["type"] == "text")
            .filter_map(|c| c["text"].as_str())
            .flat_map(|t| t.lines().rev())
            .map(str::trim)
            .find(|l| !l.is_empty())
            .map(str::to_string)
    })
}

/// The tail of chat `id`'s transcript, wherever Claude filed it.
fn transcript_tail(claude: &std::path::Path, id: &str) -> Option<String> {
    use std::io::{Read as _, Seek as _, SeekFrom};
    let name = format!("{id}.jsonl");
    let path = std::fs::read_dir(claude.join("projects"))
        .ok()?
        .flatten()
        .map(|d| d.path().join(&name))
        .find(|p| p.is_file())?;
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    f.seek(SeekFrom::Start(len.saturating_sub(256 * 1024))).ok()?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf).ok()?;
    Some(String::from_utf8_lossy(&buf).into_owned())
}

#[cfg(target_os = "macos")]
fn set_dock_badge(label: Option<&str>) {
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{MainThreadMarker, msg_send};
    use objc2_app_kit::NSApplication;
    use objc2_foundation::NSString;
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let app = NSApplication::sharedApplication(mtm);
    let label = label.map(NSString::from_str);
    // SAFETY: `dockTile` and `setBadgeLabel:` are NSApplication / NSDockTile
    // API, called on the main thread with an NSString or nil.
    unsafe {
        let tile: Retained<AnyObject> = msg_send![&*app, dockTile];
        let _: () = msg_send![&*tile, setBadgeLabel: label.as_deref()];
    }
}

#[cfg(not(target_os = "macos"))]
fn set_dock_badge(_label: Option<&str>) {}

fn ring() {
    #[cfg(target_os = "macos")]
    objc2_app_kit::NSBeep();
}

impl Tty7App {
    /// Called after each sidebar poll: announce what changed, update the badge.
    pub(crate) fn attend(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rows = self.attention_rows(window, cx);
        let statuses: Vec<(String, ChatStatus)> =
            rows.iter().map(|r| (r.id.clone(), r.status)).collect();
        let events = cx.default_global::<Watch>().step(&statuses);
        let (notify, sound, hooks_notify) = {
            let cfg = cx.global::<Config>();
            (
                cfg.attention_notify,
                cfg.attention_sound,
                cfg.notify_on_command_finish != crate::core::config::NotifyMode::Never,
            )
        };
        let active = window.is_window_active();
        let mut rang = false;
        for (id, event) in events {
            let Some(row) = rows.iter().find(|r| r.id == id) else {
                continue;
            };
            if !should_notify(row, active) {
                continue;
            }
            if sound && !rang {
                ring();
                rang = true;
            }
            // A pane with the agent's hooks is announced by the pane itself.
            if !notify || (row.hooked && hooks_notify) {
                continue;
            }
            let what = match event {
                Event::Waits => "Ждёт ответа",
                Event::Done => "Закончил ход",
            };
            let (title, leaf) = (row.title.clone(), row.leaf);
            let claude = crate::core::agent_history::home().map(|h| h.join(".claude"));
            // The transcript read is file IO: off the UI thread.
            std::thread::spawn(move || {
                let last = claude.and_then(|c| last_said(&transcript_tail(&c, &id)?));
                let body = match last {
                    Some(l) => format!("{what}\n{l}"),
                    None => what.to_string(),
                };
                crate::terminal::notify_desktop_for_pane(Some(&title), &body, leaf);
            });
        }
        let label = badge_label(rows.iter().filter(|r| !r.sub).filter(|r| {
            r.status == ChatStatus::Waiting || (r.unread && !r.front)
        }).count());
        let watch = cx.global_mut::<Watch>();
        if watch.badge.as_ref() != Some(&label) {
            set_dock_badge(label.as_deref());
            watch.badge = Some(label);
        }
    }

    /// ⌘⇧U over the sidebar's chats, in every workspace. False when none
    /// needs the user.
    pub(crate) fn next_chat_needing_you(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let rows = self.attention_rows(window, cx);
        let current = rows.iter().find(|r| r.front).map(|r| r.id.clone());
        let Some(id) = next_in(&queue(&rows), current.as_deref()).map(str::to_string) else {
            return false;
        };
        self.open_chat(&id, window, cx);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ChatStatus::*;

    fn row(id: &str, status: ChatStatus) -> Row {
        Row {
            id: id.into(),
            title: id.into(),
            status,
            unread: false,
            sub: false,
            front: false,
            leaf: None,
            hooked: false,
        }
    }

    fn s(v: &[(&str, ChatStatus)]) -> Vec<(String, ChatStatus)> {
        v.iter().map(|(i, s)| (i.to_string(), *s)).collect()
    }

    #[test]
    fn first_sight_is_a_baseline() {
        let mut w = Watch::default();
        assert!(w.step(&s(&[("a", Waiting), ("b", Idle)])).is_empty());
    }

    #[test]
    fn waiting_is_announced_once() {
        let mut w = Watch::default();
        w.step(&s(&[("a", Busy)]));
        assert_eq!(w.step(&s(&[("a", Waiting)])), vec![("a".into(), Event::Waits)]);
        assert!(w.step(&s(&[("a", Waiting)])).is_empty());
    }

    #[test]
    fn done_waits_to_settle_and_comes_once() {
        let mut w = Watch::default();
        w.step(&s(&[("a", Busy)]));
        assert!(w.step(&s(&[("a", Idle)])).is_empty());
        assert!(w.step(&s(&[("a", Idle)])).is_empty());
        assert_eq!(w.step(&s(&[("a", Idle)])), vec![("a".into(), Event::Done)]);
        assert!(w.step(&s(&[("a", Idle)])).is_empty());
    }

    #[test]
    fn a_turn_that_restarts_is_not_done() {
        let mut w = Watch::default();
        w.step(&s(&[("a", Busy)]));
        w.step(&s(&[("a", Idle)]));
        w.step(&s(&[("a", Busy)]));
        assert!(w.step(&s(&[("a", Busy)])).is_empty());
        assert!(w.step(&s(&[("a", Busy)])).is_empty());
    }

    #[test]
    fn a_chat_that_closes_is_forgotten() {
        let mut w = Watch::default();
        w.step(&s(&[("a", Busy)]));
        w.step(&s(&[("a", Idle)]));
        assert!(w.step(&s(&[])).is_empty());
        assert!(w.step(&s(&[])).is_empty());
    }

    #[test]
    fn notify_skips_subchats_and_the_chat_on_screen() {
        let mut r = row("a", Waiting);
        assert!(should_notify(&r, true));
        r.front = true;
        assert!(!should_notify(&r, true));
        assert!(should_notify(&r, false), "window not in focus");
        r.front = false;
        r.sub = true;
        assert!(!should_notify(&r, false));
    }

    #[test]
    fn queue_puts_waiting_first_then_unread() {
        let mut done = row("done", Idle);
        done.unread = true;
        let mut sub = row("sub", Waiting);
        sub.sub = true;
        let mut seen = row("seen", Idle);
        seen.unread = true;
        seen.front = true;
        let rows = [done, row("calm", Idle), row("asks", Waiting), sub, seen];
        assert_eq!(queue(&rows), vec!["asks", "done"]);
    }

    #[test]
    fn next_goes_round() {
        let q = ["a", "b", "c"];
        assert_eq!(next_in(&q, None), Some("a"));
        assert_eq!(next_in(&q, Some("b")), Some("c"));
        assert_eq!(next_in(&q, Some("c")), Some("a"));
        assert_eq!(next_in(&q, Some("x")), Some("a"));
        assert_eq!(next_in(&[], Some("x")), None);
    }

    #[test]
    fn badge_is_empty_at_zero() {
        assert_eq!(badge_label(0), None);
        assert_eq!(badge_label(3).as_deref(), Some("3"));
    }

    #[test]
    fn last_said_takes_the_last_text_line() {
        let tail = concat!(
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Раньше"}]}}"#,
            "\n",
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Готово.\n\nСледующее: ответь «да»\n"},{"type":"tool_use","name":"x"}]}}"#,
            "\n",
            r#"{"type":"user","message":{"content":"ok"}}"#,
            "\n"
        );
        assert_eq!(last_said(tail).as_deref(), Some("Следующее: ответь «да»"));
        assert_eq!(last_said("garbage\n"), None);
    }
}
