//! 1205d:app — отправка сообщения в живой чат агента из нативных экранов.
use gpui::{App, Context, Entity, Window};

use crate::core::cli_agent::{AgentPromptKind, AgentStatus};
use crate::terminal::view::TerminalView;
use crate::ui::app::Tty7App;

/// 1205d:app — почему сообщение не ушло.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SendFail {
    /// Вкладки чата нет или агент в ней не запущен.
    NoChat,
    /// Агент ждёт ответа в терминале; что он спрашивает, как в chat_pending.
    Asking(String),
    Empty,
}

impl Tty7App {
    /// Пишет сообщение в сессию агента с этим id. false, если не ушло
    /// (причина в send_to_chat_why).
    pub(crate) fn send_to_chat(&mut self, id: &str, text: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.send_to_chat_why(id, text, window, cx).is_ok()
    }

    /// То же, что send_to_chat, но с причиной отказа.
    pub(crate) fn send_to_chat_why(
        &mut self,
        id: &str,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), SendFail> {
        self.send_to_chat_with(id, text, &[], window, cx)
    }

    /// 1205d:app — с вложениями (пути картинок из поля чата).
    pub(crate) fn send_to_chat_with(
        &mut self,
        id: &str,
        text: &str,
        attached: &[String],
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), SendFail> {
        if text.trim().is_empty() && attached.is_empty() {
            return Err(SendFail::Empty);
        }
        let view = self.chat_terminal(id, cx).ok_or(SendFail::NoChat)?;
        if view.update(cx, |v, cx| v.send_message_with(text, attached, cx)) {
            return Ok(());
        }
        // send_message отказывает, только если агента нет или он спрашивает.
        Err(self.chat_pending(id, cx).map_or(SendFail::NoChat, SendFail::Asking))
    }

    /// Что агент этого чата спрашивает в терминале (разрешение, вопрос), одной
    /// короткой строкой; None, если он ничего не ждёт.
    pub(crate) fn chat_pending(&self, id: &str, cx: &App) -> Option<String> {
        let s = self.chat_terminal(id, cx)?.read(cx).agent_session()?;
        if !(s.rich && s.status == AgentStatus::Waiting) {
            return None;
        }
        let text = match s.prompt.map(|p| p.kind) {
            Some(AgentPromptKind::Permission { tool, summary, .. }) => match summary.trim().is_empty() {
                true => format!("Разрешить {tool}?"),
                false => format!("Разрешить {tool}: {}", summary.trim()),
            },
            Some(AgentPromptKind::Question { questions }) => questions.into_iter().next()?.text,
            None => s.message.unwrap_or_default(),
        };
        let line = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
        Some(match line.is_empty() {
            true => "Claude ждёт ответа в терминале".into(),
            false if line.chars().count() > 80 => format!("{}…", line.chars().take(79).collect::<String>()),
            false => line.to_string(),
        })
    }

    /// Панель чата: та, где агент назвал этот id, а в только что открытой
    /// вкладке, пока он не назвался, единственная.
    fn chat_terminal(&self, id: &str, cx: &App) -> Option<Entity<TerminalView>> {
        let terms = self.tabs[self.chat_index(id, cx)?].pane.terminals();
        let named = terms
            .iter()
            .find(|l| l.read(cx).agent_session().is_some_and(|s| s.session_id.as_deref() == Some(id)));
        // 1205d:app: назвавшийся другим id агент (после /clear, /resume) ведёт уже другой чат.
        let unnamed = |l: &Entity<TerminalView>| l.read(cx).agent_session().is_none_or(|s| s.session_id.is_none());
        named.or((terms.len() == 1 && unnamed(&terms[0])).then(|| &terms[0])).cloned()
    }
}
