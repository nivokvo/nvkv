//! 1205d:app — какой экран занимает главную область окна (новый вид nvkv, макет nvkv-proto).
use gpui::Context;

use crate::ui::app::Tty7App;

#[derive(Clone, Debug, PartialEq, Eq, Default, Hash)]
pub(crate) enum Screen {
    /// Дом: знак, приветствие, поле ввода.
    Home,
    /// Вкладки с терминалами, как было до нового вида.
    #[default]
    Tabs,
    /// Нативный вид чата; строка — id сессии агента.
    Chat(String),
    /// Экран оркестратора; строка — id главного чата.
    Orch(String),
    Stats,
    Settings,
}

impl Screen {
    /// 1205d:app: NVKV_SCREEN=home|tabs|stats|settings|chat:<id>|orch:<id> (для снимков).
    pub(crate) fn parse(text: &str) -> Option<Self> {
        Some(match text.split_once(':') {
            Some(("chat", id)) if !id.is_empty() => Screen::Chat(id.into()),
            Some(("orch", id)) if !id.is_empty() => Screen::Orch(id.into()),
            Some(_) => return None,
            None => match text {
                "home" => Screen::Home,
                "tabs" => Screen::Tabs,
                "stats" => Screen::Stats,
                "settings" => Screen::Settings,
                _ => return None,
            },
        })
    }

    /// Esc с этого экрана ведёт домой. Чат держит Esc сам: там он прерывает Claude.
    pub(crate) fn escapes_home(&self) -> bool {
        !matches!(self, Screen::Home | Screen::Tabs | Screen::Chat(_))
    }

    /// Ключ анимации перехода: меняется вместе с экраном.
    pub(crate) fn key(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::hash::DefaultHasher::new();
        self.hash(&mut h);
        h.finish()
    }
}

impl Tty7App {
    pub(crate) fn open_screen(&mut self, screen: Screen, cx: &mut Context<Self>) {
        // 1205d:app: экран из NVKV_SCREEN держится до первого ввода: восстановление вкладок его не сбивает
        if screen == Screen::Tabs && self.rail.hold_screen {
            return;
        }
        // 1205d:app: статистика обновляется, только пока её экран открыт
        self.sync_rail_stats(screen == Screen::Stats, cx);
        self.screen = screen;
        cx.notify();
    }

    /// 1205d:app: что на экране на самом деле: вкладок нет (или вкладка уплыла в окно) — дом.
    pub(crate) fn shown_screen(&self) -> Screen {
        match &self.screen {
            Screen::Tabs if self.tabs.get(self.active).is_none() || self.tab_floats(self.active) => Screen::Home,
            s => s.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_names_pick_screens() {
        assert_eq!(Screen::parse("home"), Some(Screen::Home));
        assert_eq!(Screen::parse("tabs"), Some(Screen::Tabs));
        assert_eq!(Screen::parse("stats"), Some(Screen::Stats));
        assert_eq!(Screen::parse("chat:abc-1"), Some(Screen::Chat("abc-1".into())));
        assert_eq!(Screen::parse("orch:x:y"), Some(Screen::Orch("x:y".into())));
        for bad in ["", "chat:", "мусор", "orch"] {
            assert_eq!(Screen::parse(bad), None);
        }
        assert_ne!(Screen::Chat("a".into()).key(), Screen::Chat("b".into()).key());
        assert!(Screen::Stats.escapes_home() && !Screen::Tabs.escapes_home());
        assert!(!Screen::Chat("a".into()).escapes_home() && Screen::Orch("a".into()).escapes_home());
    }
}
