//! The Chats tab: every chat the sidebar knows, in every workspace and
//! folder, the archive's and the subchats too — the one you were in before
//! this one first, so ⌘P then Return goes back and forth like ⌘Tab.
//!
//! shortcut: the words here are Russian only, like `ui::chats`; move them
//! into i18n together with the sidebar's.

use gpui::App;

use super::SearchTab;
use super::command::{Avatar, ChatOp, CommandGroup, CommandKind, Item};
use super::sources::{ALL_TAB_ROWS, Catalog, Section, Source, by_section, rank};
use crate::core::cli_agent::{AgentStatus, CLIAgent};

/// One chat as the window sees it (`Tty7App::search_chat_entries`).
#[derive(Clone, Debug, Default)]
pub(crate) struct ChatEntry {
    pub id: String,
    pub name: String,
    pub agent: Option<CLIAgent>,
    /// `None`: closed, nothing runs it.
    pub status: Option<AgentStatus>,
    pub unread: bool,
    /// The workspace its folder is kept in; `None` for one shown in all.
    pub space: Option<String>,
    pub folder: String,
    pub archived: bool,
    /// Last written to, in Unix seconds.
    pub updated: u64,
    /// Its tab's place in this window's most-recently-used order.
    pub mru: Option<usize>,
    /// The chat in front of you.
    pub current: bool,
}

/// The order an empty query lists chats in: those open here as you last
/// used them, then the rest newest first, the archive last. The one in front
/// is left out — going to it is no move at all.
pub(crate) fn order(mut entries: Vec<ChatEntry>) -> Vec<ChatEntry> {
    entries.retain(|e| !e.current);
    entries.sort_by_key(|e| {
        (
            e.archived,
            e.mru.is_none(),
            e.mru.unwrap_or(0),
            std::cmp::Reverse(e.updated),
        )
    });
    entries
}

/// Muted at the row's right edge: whether it waits for you, then where it is.
fn note(e: &ChatEntry) -> String {
    let mut parts: Vec<&str> = Vec::new();
    if e.status == Some(AgentStatus::Waiting) {
        parts.push("ждёт тебя");
    }
    if e.archived {
        parts.push("архив");
    }
    if let Some(space) = e.space.as_deref() {
        parts.push(space);
    }
    parts.push(&e.folder);
    parts.join(" · ")
}

fn row(e: &ChatEntry) -> Item {
    let mut item = Item::new(e.name.clone(), CommandKind::Chat(ChatOp::Open(e.id.clone())))
        .with_note(note(e))
        .with_avatar(Avatar {
            agent: e.agent,
            status: e.status,
            unread: usize::from(e.unread),
            ssh: None,
        })
        .with_alias(e.folder.clone())
        .with_alias(e.id.clone())
        .in_section(if e.archived { "Архив" } else { "Недавние" });
    if let Some(space) = &e.space {
        item = item.with_alias(space.clone());
    }
    item
}

/// The chat a row goes to.
fn chat_id(item: &Item) -> Option<&str> {
    match &item.kind {
        CommandKind::Chat(ChatOp::Open(id)) => Some(id),
        CommandKind::ResumeSession { session_id, .. } => Some(session_id),
        _ => None,
    }
}

/// The chat rows, and what can be done to chats among the actions.
pub(crate) fn add_chats(catalog: &mut Catalog, entries: Vec<ChatEntry>) {
    let in_chat = entries.iter().any(|e| e.current);
    catalog.chats = order(entries).iter().map(row).collect();
    let mut acts = vec![
        Item::new("Открыть чат…", CommandKind::Chat(ChatOp::List))
            .with_alias("open chat")
            .with_alias("switch chat"),
        // A tab started where you are: its chat lands in that folder.
        Item::new("Новый чат Claude", CommandKind::LaunchAgent(CLIAgent::Claude))
            .with_subtitle("в папке этой вкладки")
            .with_alias("new chat claude"),
        Item::new("Новый чат DeepSeek", CommandKind::LaunchAgent(CLIAgent::Pi))
            .with_subtitle("в папке этой вкладки")
            .with_alias("new chat deepseek pi"),
        Item::new("Показать папку чата в Finder", CommandKind::Chat(ChatOp::RevealFolder))
            .with_alias("reveal in finder"),
        Item::new("Открыть папку чата в редакторе", CommandKind::Chat(ChatOp::OpenFolderInEditor))
            .with_alias("open in editor"),
        Item::new("Скопировать путь папки чата", CommandKind::Chat(ChatOp::CopyFolderPath))
            .with_alias("copy path"),
    ];
    if in_chat {
        acts.extend([
            Item::new("Закрепить или открепить чат", CommandKind::Chat(ChatOp::Pin))
                .with_alias("pin chat"),
            Item::new("Переименовать чат", CommandKind::Chat(ChatOp::Rename))
                .with_alias("rename chat"),
            Item::new("Убрать чат в архив", CommandKind::Chat(ChatOp::Archive))
                .with_alias("archive chat"),
        ]);
    }
    // Under Agents, right after its own rows: a section is its consecutive rows.
    let at = catalog
        .actions
        .iter()
        .rposition(|i| i.group == Some(CommandGroup::Agents))
        .map_or(catalog.actions.len(), |i| i + 1);
    catalog.actions.splice(
        at..at,
        acts.into_iter().map(|i| i.in_group(CommandGroup::Agents)),
    );
}

/// A small lead for a chat that is running: it is likelier the one meant
/// than an old namesake, but never outranks a better match.
const RUNNING_BONUS: i32 = 6;

pub(super) struct Chats<'a> {
    pub items: &'a [Item],
    pub said: &'a (String, Vec<Item>),
}

impl Source for Chats<'_> {
    fn tab(&self) -> SearchTab {
        SearchTab::Chats
    }

    fn browse(&self, _cx: &App) -> Vec<Section> {
        by_section(self.items)
    }

    fn highlights(&self, _cx: &App) -> Vec<Item> {
        self.items
            .iter()
            .filter(|i| i.section.as_deref() != Some("Архив"))
            .take(ALL_TAB_ROWS)
            .cloned()
            .collect()
    }

    fn search(&self, query: &str, _cx: &App) -> Vec<(i32, Item)> {
        let mut out = rank(self.items, query, |item| {
            match item.avatar.and_then(|a| a.status) {
                Some(_) => RUNNING_BONUS,
                None => 0,
            }
        });
        if self.said.0 == query {
            // After every name, with the words that matched as the subtitle.
            for hit in &self.said.1 {
                let Some(id) = chat_id(hit) else { continue };
                if out.iter().any(|(_, i)| chat_id(i) == Some(id)) {
                    continue;
                }
                let mut item = self
                    .items
                    .iter()
                    .find(|i| chat_id(i) == Some(id))
                    .cloned()
                    .unwrap_or_else(|| {
                        Item::new(hit.title.clone(), CommandKind::Chat(ChatOp::Open(id.into())))
                    });
                item.subtitle = hit.subtitle.clone();
                out.push((0, item));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chat(id: &str, updated: u64) -> ChatEntry {
        ChatEntry {
            id: id.into(),
            name: id.into(),
            folder: "терминал".into(),
            updated,
            ..Default::default()
        }
    }

    fn ids(list: &[ChatEntry]) -> Vec<&str> {
        list.iter().map(|e| e.id.as_str()).collect()
    }

    #[test]
    fn the_previous_chat_leads_and_the_current_one_is_left_out() {
        let mut current = chat("current", 50);
        current.current = true;
        current.mru = Some(0);
        let mut previous = chat("previous", 1);
        previous.mru = Some(1);
        let mut older_tab = chat("older-tab", 99);
        older_tab.mru = Some(3);
        let mut archived = chat("archived", 1000);
        archived.archived = true;
        let list = order(vec![
            chat("closed-old", 10),
            archived,
            older_tab,
            current,
            chat("closed-new", 20),
            previous,
        ]);
        assert_eq!(
            ids(&list),
            ["previous", "older-tab", "closed-new", "closed-old", "archived"]
        );
    }

    #[test]
    fn the_note_says_waiting_first_then_where() {
        let mut e = chat("a", 0);
        e.space = Some("работа".into());
        e.status = Some(AgentStatus::Waiting);
        assert_eq!(note(&e), "ждёт тебя · работа · терминал");
        e.status = Some(AgentStatus::Working);
        e.archived = true;
        e.space = None;
        assert_eq!(note(&e), "архив · терминал");
    }

    fn catalog_with(entries: Vec<ChatEntry>) -> Catalog {
        let mut catalog = Catalog::new(
            vec![
                Item::new("Agent thing", CommandKind::NewAgentTab).in_group(CommandGroup::Agents),
                Item::new("Quit", CommandKind::Quit).in_group(CommandGroup::Application),
            ],
            Vec::new(),
            Vec::new(),
        );
        add_chats(&mut catalog, entries);
        catalog
    }

    #[gpui::test]
    fn chats_are_found_fuzzily_by_name_and_by_folder(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            cx.set_global(crate::core::config::Config::default());
            let mut sub = chat("sub", 5);
            sub.name = "pi-resume".into();
            sub.folder = "терминал".into();
            let mut other = chat("other", 9);
            other.name = "Сайт для клиента".into();
            other.folder = "сайт".into();
            let catalog = catalog_with(vec![sub, other]);
            let titles = |q: &str| -> Vec<String> {
                catalog
                    .sections(SearchTab::Chats, q, cx)
                    .into_iter()
                    .flat_map(|s| s.rows)
                    .filter_map(|r| r.item().map(|i| i.title.clone()))
                    .collect()
            };
            assert_eq!(titles("pirs"), ["pi-resume"]);
            assert_eq!(titles("клиен"), ["Сайт для клиента"]);
            assert_eq!(titles("терм"), ["pi-resume"], "found by its folder");
            // Nothing typed: newest first.
            assert_eq!(titles(""), ["Сайт для клиента", "pi-resume"]);
        });
    }

    #[gpui::test]
    fn what_was_said_adds_the_chat_once_with_the_words(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            cx.set_global(crate::core::config::Config::default());
            let mut catalog = catalog_with(vec![chat("abc", 1), chat("def", 2)]);
            let hit = |id: &str| {
                Item::new(
                    id,
                    CommandKind::ResumeSession {
                        agent: CLIAgent::Claude,
                        session_id: id.into(),
                        cwd: None,
                    },
                )
                .with_subtitle("…про лимиты…")
            };
            catalog.said = ("лимиты".into(), vec![hit("def"), hit("abc")]);
            let rows: Vec<Item> = catalog
                .sections(SearchTab::Chats, "лимиты", cx)
                .into_iter()
                .flat_map(|s| s.rows)
                .filter_map(|r| r.item().cloned())
                .collect();
            assert_eq!(rows.len(), 2);
            assert_eq!(rows[0].kind, CommandKind::Chat(ChatOp::Open("def".into())));
            assert_eq!(rows[0].subtitle.as_deref(), Some("…про лимиты…"));
            assert!(rows[0].note.is_some(), "the row keeps its place");
        });
    }

    #[test]
    fn chat_actions_sit_with_the_agents_ones() {
        let catalog = catalog_with(Vec::new());
        let groups: Vec<_> = catalog.actions.iter().map(|i| i.group).collect();
        let last_agents = groups
            .iter()
            .rposition(|g| *g == Some(CommandGroup::Agents))
            .unwrap();
        assert!(
            groups[..=last_agents]
                .iter()
                .all(|g| *g == Some(CommandGroup::Agents))
        );
        assert!(catalog.actions.iter().any(|i| i.title == "Открыть чат…"));
    }
}
