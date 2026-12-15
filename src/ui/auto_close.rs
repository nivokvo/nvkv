//! 1205b:auto: terminals the user never opened close by themselves.
//!
//! Scripts and agents open tabs (`nvkv tab new`, a subagent's tail) and leave
//! them behind. One closes when all of [`verdict`] holds; anything the app
//! cannot vouch for — every pane that existed before it started — counts as
//! opened by the user and stays.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use gpui::{Context, Window};
use gpui_component::WindowExt as _;

use crate::core::config::{Config, SUB_DONE_TITLE};
use crate::ui::app::Tty7App;

/// A subagent's tail outlives its agent by this much at most.
const SUB_GRACE: Duration = Duration::from_secs(2 * 60);
/// On screen this long, a tab counts as opened.
const HELD: Duration = Duration::from_secs(2);
const TICK: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Doing {
    /// A command, an agent, or anything the app cannot read as idle.
    Busy,
    /// The shell at its prompt with nothing in front.
    Shell,
    /// `nvkv sub` whose subagent has finished.
    SubDone,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Facts {
    pub chat: bool,
    pub active: bool,
    pub opened: bool,
    pub doing: Doing,
    /// How long `doing` has been other than `Busy`.
    pub quiet: Duration,
}

/// Why the terminal may close, or `None` to keep it. `limit` is the idle
/// time the setting allows; zero closes without waiting.
pub(crate) fn verdict(f: &Facts, limit: Duration) -> Option<&'static str> {
    if f.chat || f.active || f.opened {
        return None;
    }
    let (wait, why) = match f.doing {
        Doing::Busy => return None,
        Doing::Shell => (limit, "пустая оболочка, в которую не заходили"),
        Doing::SubDone => (limit.min(SUB_GRACE), "хвост субагента, который закончил"),
    };
    (f.quiet >= wait).then_some(why)
}

/// 1205b:fix: whether a pane is the user's from the first look: older than
/// the app, restored from a saved layout (its id is new after a server
/// restart), or typed in.
pub(crate) fn users_from_start(pane_id: u64, baseline: u64, restored: bool, typed: bool) -> bool {
    pane_id <= baseline || restored || typed
}

#[derive(Default)]
struct Seen {
    opened: bool,
    active_since: Option<Instant>,
    quiet_since: Option<Instant>,
}

#[derive(Default)]
pub(crate) struct Watch {
    /// The highest pane id the server had handed out when the app started:
    /// a pane at or below it is the user's. `None` until known, and nothing
    /// closes before then.
    baseline: Option<u64>,
    panes: HashMap<u64, Seen>,
}

pub(crate) fn start(window: &mut Window, cx: &mut Context<Tty7App>) {
    if cfg!(test) {
        return;
    }
    cx.spawn_in(window, async move |this, cx| {
        loop {
            if this.update(cx, |app, _| app.auto_close.baseline.is_some()).unwrap_or(true) {
                break;
            }
            let route = crate::terminal::PaneRoute::Local;
            let listed = cx
                .background_executor()
                .spawn(async move { crate::terminal::RemoteTerminal::try_list_panes_on(&route) })
                .await;
            if let Ok(list) = listed {
                let _ = this.update(cx, |app, cx| {
                    let here = app.tabs.iter().flat_map(|t| t.pane.terminals());
                    let top = here.map(|l| l.read(cx).pane_id).chain(list.iter().map(|p| p.pane_id));
                    app.auto_close.baseline = Some(top.max().unwrap_or(0));
                });
            }
            cx.background_executor().timer(TICK).await;
        }
        loop {
            cx.background_executor().timer(TICK).await;
            let alive = this.update_in(cx, |app, window, cx| {
                let after = cx.global::<Config>().close_unopened.after();
                let due = app.auto_close_scan(after.unwrap_or(Duration::MAX), window, cx);
                if after.is_some() {
                    app.auto_close_shut(due, window, cx);
                }
            });
            if alive.is_err() {
                break;
            }
        }
    })
    .detach();
}

impl Tty7App {
    /// Notes what the user did with each pane since the last look, and lists
    /// the tabs `verdict` lets go: (index, pane, why).
    fn auto_close_scan(
        &mut self,
        limit: Duration,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<(usize, u64, &'static str)> {
        let Some(baseline) = self.auto_close.baseline else {
            return Vec::new();
        };
        let now = Instant::now();
        let looking = window.is_window_active();
        let mut due = Vec::new();
        for (index, tab) in self.tabs.iter().enumerate() {
            if tab.asleep.is_some() {
                continue;
            }
            let leaves = tab.pane.terminals();
            let active = index == self.active;
            let chat = tab.agent_status(cx).is_some();
            for leaf in &leaves {
                let view = leaf.read(cx);
                let seen = self.auto_close.panes.entry(view.pane_id).or_insert_with(|| Seen {
                    opened: users_from_start(view.pane_id, baseline, tab.restored, false), // 1205b:fix
                    ..Seen::default()
                });
                if users_from_start(u64::MAX, 0, tab.restored, view.typed_at.is_some()) {
                    seen.opened = true;
                }
                if active && looking {
                    let since = *seen.active_since.get_or_insert(now);
                    seen.opened |= now - since >= HELD;
                } else {
                    seen.active_since = None;
                }
                let term = &view.terminal;
                let doing = if term.exited || term.foreground_agent().is_some() {
                    Doing::Busy
                } else if term.at_prompt() {
                    Doing::Shell
                } else if view.stated_title() == Some(SUB_DONE_TITLE) {
                    Doing::SubDone
                } else {
                    Doing::Busy
                };
                seen.quiet_since = match doing {
                    Doing::Busy => None,
                    _ => Some(seen.quiet_since.unwrap_or(now)),
                };
                let facts = Facts {
                    chat,
                    active,
                    opened: seen.opened,
                    doing,
                    quiet: seen.quiet_since.map_or(Duration::ZERO, |at| now - at),
                };
                // A split tab is the user's arrangement; only lone panes go.
                if leaves.len() == 1
                    && view.pane_route().is_local()
                    && view.ssh_spec().is_none() // 1205b:fix: a login to another host stays
                    && let Some(why) = verdict(&facts, limit)
                {
                    due.push((index, view.pane_id, why));
                }
            }
        }
        // 1205b:fix: what would make the user's close ask a question is not for
        // a timer to answer: a server in the background, unsaved text.
        due.retain(|&(index, _, _)| {
            self.tab_close_reason(index, cx).is_none() && self.editor_unsaved_in_tab(index).is_empty()
        });
        due
    }

    fn auto_close_shut(
        &mut self,
        mut due: Vec<(usize, u64, &'static str)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> usize {
        // From the right, so closing one leaves the others' indices alone.
        due.sort_by(|a, b| b.0.cmp(&a.0));
        for &(index, pane, why) in &due {
            let cwd = self.tabs[index].pane.terminals()[0].read(cx).cwd();
            log::info!("автозакрытие: закрыт терминал %{pane} ({cwd:?}): {why}");
            self.close_tab_inner(index, true, window, cx);
        }
        due.len()
    }

    /// The palette's "close the terminals I never opened": the same rule, now.
    pub(crate) fn close_unopened_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let due = self.auto_close_scan(Duration::ZERO, window, cx);
        let n = self.auto_close_shut(due, window, cx);
        let text = match n {
            0 => "Закрывать нечего: остальные терминалы открывали вы или в них что-то работает"
                .to_string(),
            n => format!("Закрыто терминалов, которые вы не открывали: {n}"),
        };
        window.push_notification(text, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn idle(doing: Doing, mins: u64) -> Facts {
        Facts {
            chat: false,
            active: false,
            opened: false,
            doing,
            quiet: Duration::from_secs(mins * 60),
        }
    }

    const TEN: Duration = Duration::from_secs(10 * 60);

    // 1205b:fix
    #[test]
    fn a_restored_tab_is_the_users_even_with_a_new_id() {
        assert!(users_from_start(5, 9, false, false), "older than the app");
        assert!(!users_from_start(10, 9, false, false), "made by a script");
        assert!(users_from_start(10, 9, true, false), "restored after a server restart");
        assert!(users_from_start(10, 9, false, true), "typed in");
    }

    #[test]
    fn an_idle_shell_nobody_opened_goes_after_the_limit() {
        assert!(verdict(&idle(Doing::Shell, 9), TEN).is_none());
        assert!(verdict(&idle(Doing::Shell, 10), TEN).is_some());
    }

    #[test]
    fn a_spent_subagent_tail_goes_after_two_minutes() {
        assert!(verdict(&idle(Doing::SubDone, 1), TEN).is_none());
        assert!(verdict(&idle(Doing::SubDone, 2), TEN).is_some());
        // An hour's setting does not keep a tail longer.
        assert!(verdict(&idle(Doing::SubDone, 2), Duration::from_secs(3600)).is_some());
    }

    #[test]
    fn anything_the_user_had_or_still_runs_stays() {
        let old = idle(Doing::Shell, 600);
        for keep in [
            Facts { chat: true, ..old },
            Facts { active: true, ..old },
            Facts { opened: true, ..old },
            Facts { doing: Doing::Busy, ..old },
        ] {
            assert!(verdict(&keep, TEN).is_none(), "{keep:?}");
            assert!(verdict(&keep, Duration::ZERO).is_none(), "{keep:?}");
        }
    }

    #[test]
    fn the_palette_closes_without_waiting() {
        assert!(verdict(&idle(Doing::Shell, 0), Duration::ZERO).is_some());
        assert!(verdict(&idle(Doing::SubDone, 0), Duration::ZERO).is_some());
    }
}
