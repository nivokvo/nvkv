// nvkv: modified from upstream tty7 (Apache-2.0). See NOTICE and docs/CHANGES-FROM-TTY7.md.
use super::{SpecItem, TrayAction, TraySnapshot, icon};
#[cfg(not(target_os = "macos"))]
use super::action_from_id;
use gpui::AsyncApp;
use tray_icon::menu::{
    CheckMenuItem, IconMenuItem, IsMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu,
};
#[cfg(not(target_os = "macos"))]
use tray_icon::menu::MenuEvent;
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};
#[cfg(target_os = "macos")]
use tray_icon::{MouseButton, MouseButtonState, TrayIconEvent};

pub(super) struct Backend {
    tray: TrayIcon,
    #[cfg(not(target_os = "macos"))]
    attention: bool,
}

impl Backend {
    pub(super) async fn create(
        tx: smol::channel::Sender<TrayAction>,
        _cx: &AsyncApp,
    ) -> Option<Self> {
        // 1211: на маке вместо меню — окно todo по щелчку.
        #[cfg(target_os = "macos")]
        TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
            if let TrayIconEvent::Click { button_state: MouseButtonState::Up, button: MouseButton::Left | MouseButton::Right, .. } = event {
                let _ = tx.try_send(TrayAction::Todo);
            }
        }));
        #[cfg(not(target_os = "macos"))]
        MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
            if let Some(action) = action_from_id(&event.id().0) {
                let _ = tx.try_send(action);
            }
        }));

        #[cfg(target_os = "macos")]
        let img = icon::render()?;
        #[cfg(not(target_os = "macos"))]
        let img = icon::render(false)?;
        let icon = Icon::from_rgba(img.data, img.width, img.height).ok()?;
        let builder = TrayIconBuilder::new()
            .with_icon(icon)
            .with_icon_as_template(true)
            .with_tooltip("nvkv");
        #[cfg(target_os = "macos")]
        let builder = builder.with_menu_on_left_click(false);
        #[cfg(not(target_os = "macos"))]
        let builder = builder
            .with_menu(Box::new(build_menu(&TraySnapshot::default())))
            .with_menu_on_left_click(true);
        let tray = builder.build();
        let tray = match tray {
            Ok(tray) => tray,
            Err(e) => {
                log::warn!("failed to create tray icon: {e}");
                return None;
            }
        };

        #[cfg(target_os = "macos")]
        if let Some(status_item) = tray.ns_status_item() {
            if let Some(mtm) = objc2::MainThreadMarker::new() {
                if let Some(button) = status_item.button(mtm) {
                    if let Some(nsimage) = button.image() {
                        let target_h: f64 = 22.0;
                        let aspect = nsimage.size().width / nsimage.size().height;
                        nsimage.setSize(objc2_foundation::NSSize::new(target_h * aspect, target_h));
                    }
                }
            }
        }
        Some(Self {
            tray,
            #[cfg(not(target_os = "macos"))]
            attention: false,
        })
    }

    pub(super) fn update(&mut self, snap: &TraySnapshot) {
        #[cfg(target_os = "macos")]
        {
            // 1211: число у ромашки — сколько ждёт Глеба, цветом строки меню.
            let n = snap.needs + snap.agents.iter().filter(|a| a.status == crate::core::cli_agent::AgentStatus::Waiting).count();
            // tray-icon на None ничего не делает и старое число остаётся: ноль = пустая строка.
            self.tray.set_title(Some(badge(n)));
        }
        #[cfg(not(target_os = "macos"))]
        self.tray.set_menu(Some(Box::new(build_menu(snap))));
        let _ = self.tray.set_tooltip(Some(snap.tooltip()));
        #[cfg(not(target_os = "macos"))]
        {
            let attention = snap.attention();
            if attention != self.attention {
                self.attention = attention;
                if let Some(img) = icon::render(attention)
                    && let Ok(icon) = Icon::from_rgba(img.data, img.width, img.height)
                {
                    let _ = self.tray.set_icon(Some(icon));
                }
            }
        }
    }
}

#[cfg_attr(target_os = "macos", allow(dead_code))]
fn build_menu(snap: &TraySnapshot) -> Menu {
    let menu = Menu::new();
    for item in super::menu_spec(snap) {
        append(&menu, &item);
    }
    menu
}

#[cfg_attr(target_os = "macos", allow(dead_code))]
fn append(menu: &Menu, item: &SpecItem) {
    let appended = match item {
        SpecItem::Item { .. } => menu.append(leaf_item(item).as_ref()),
        SpecItem::Separator => menu.append(&PredefinedMenuItem::separator()),
        SpecItem::Submenu { label, items } => {
            let sub = Submenu::new(label, true);
            for child in items {
                let child: Box<dyn IsMenuItem> = match child {
                    SpecItem::Item { .. } => leaf_item(child),
                    _ => Box::new(PredefinedMenuItem::separator()),
                };
                if let Err(e) = sub.append(child.as_ref()) {
                    log::warn!("tray submenu item failed to append: {e}");
                }
            }
            menu.append(&sub)
        }
    };
    if let Err(e) = appended {
        log::warn!("tray menu item failed to append: {e}");
    }
}

#[cfg_attr(target_os = "macos", allow(dead_code))]
fn leaf_item(item: &SpecItem) -> Box<dyn IsMenuItem> {
    let SpecItem::Item {
        id,
        label,
        checked,
        avatar,
    } = item
    else {
        return Box::new(PredefinedMenuItem::separator());
    };
    if let Some(checked) = checked {
        return Box::new(CheckMenuItem::with_id(
            id.clone(),
            label,
            true,
            *checked,
            None,
        ));
    }
    if let Some((agent, status)) = avatar {
        let rendered = icon::agent_avatar(*agent, *status).map(|pm| {
            let img = icon::to_rgba(&pm);
            tray_icon::menu::Icon::from_rgba(img.data, img.width, img.height)
        });
        if let Some(Ok(avatar_icon)) = rendered {
            return Box::new(IconMenuItem::with_id(
                id.clone(),
                label,
                true,
                Some(avatar_icon),
                None,
            ));
        }
    }
    Box::new(MenuItem::with_id(id.clone(), label, true, None))
}

/// Число у значка: пусто, когда ничего не ждёт.
#[cfg(target_os = "macos")]
fn badge(n: usize) -> String {
    if n > 0 { n.to_string() } else { String::new() }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    #[test]
    fn badge_is_cleared_at_zero() {
        assert_eq!(super::badge(0), "");
        assert_eq!(super::badge(2), "2");
    }
}
