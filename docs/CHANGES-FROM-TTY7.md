# Changes from upstream tty7

Base: the tty7 commit `5cc39fd` ("fix(ssh): close the session a timed-out handshake leaves behind (#1341)"), upstream https://github.com/l0ng-ai/tty7.
Compared on 2026-12-15 against the nvkv tree in this repository, ignoring the changelog, upstream docs site, CI files and lockfile.

Size of the difference: 77 modified files (about 6,800 lines added, 3,300 removed, images and fonts not counted), 55 added paths, 17 removed paths.

Every modified `.rs` file starts with the line

    // nvkv: modified from upstream tty7 (Apache-2.0). See NOTICE and docs/CHANGES-FROM-TTY7.md.

## New Rust modules

| File | What it does |
|---|---|
| `src/ui/screen.rs` | Which screen fills the main area: Home, Tabs, Chat, Orch, Stats or Settings. |
| `src/ui/chat_view.rs` | Native chat view: a session log drawn as a conversation, plus the send box. |
| `src/ui/chat_send.rs` | Sends a message into a live agent chat from the native screens. |
| `crates/tty7-core/src/core/transcript.rs` | Reads a whole Claude Code session log (JSONL). Skips unknown records and half-written lines. |
| `src/ui/orch_view.rs` | The orchestrator screen: main chat, sub-chat cards, wires, message flow, progress strip. |
| `src/ui/orch_graph.rs` | graph.json model: templates, levels computed from the needs lists. |
| `crates/tty7-core/src/core/orch.rs` | Data for the orchestrator screen: sub-chats of a main chat and the feed of their messages. |
| `src/ui/stats_view.rs` | Statistics screen: periods, tiles, per-day bars, per-model share. |
| `src/ui/tray/todo.rs` | The to-do window under the menu-bar icon: waits for you, in progress, done. |
| `src/ui/band.rs` | Per-chat line with cost, turns, agent time and test result, read from a CSV the ponytail plugin writes. |
| `src/ui/chats_overseer.rs` | Shows which chat watches which others, and what the watcher last said. |
| `src/ui/mark.rs` | The animated nvkv mark played from Blender-rendered sprite sheets. |
| `src/ui/math_tex.rs` | LaTeX formulas in the chat, rendered in Rust. |
| `src/terminal/glide.rs` | Pixel-smooth scrolling for full-screen Claude. |

## Other added paths

- `assets/app-icon-dark.png`
- `assets/fonts/golos`
- `assets/fonts/onest`
- `assets/icons/bell.svg`
- `assets/icons/calendar.svg`
- `assets/icons/clock.svg`
- `assets/icons/eye-watch.svg`
- `assets/icons/nvkv-mark.svg`
- `assets/icons/orch-daisy.svg`
- `assets/icons/orch-graph.svg`
- `assets/icons/pen.svg`
- `assets/icons/rail-all.svg`
- `assets/icons/rail-chats.svg`
- `assets/icons/rail-settings.svg`
- `assets/icons/rail-stats.svg`
- `assets/mark`
- `crates/tty7-cli/browser`
- `crates/tty7-cli/src/app.js`
- `crates/tty7-cli/src/browser.rs`
- `crates/tty7-cli/src/safari.js`
- `crates/tty7-cli/src/safari.rs`
- `crates/tty7-cli/src/sub.rs`
- `crates/tty7-cli/src/tokens.rs`
- `crates/tty7-core/src/core/agent_screen.rs`
- `crates/tty7-core/src/core/chats.rs`
- `crates/tty7-core/src/core/iterm_image.rs`
- `scripts/awake`
- `src/terminal/agent_turns.rs`
- `src/terminal/testdata`
- `src/ui/apart.rs`
- `src/ui/attention.rs`
- `src/ui/auto_close.rs`
- `src/ui/chats.rs`
- `src/ui/float.rs`
- `src/ui/glass.rs`
- `src/ui/kit.rs`
- `src/ui/miniature.rs`
- `src/ui/power.rs`
- `src/ui/rail.rs`
- `src/ui/search/chats.rs`
- `src/ui/wallpaper.rs`

`assets/mark` holds the sprite sheets and the scripts that pack them. `src/terminal/testdata` holds a recorded screen used by the scrolling tests.

## Removed from upstream

Paths that exist in the base commit and not here:

- `assets/icons/github`
- `assets/icons/settings/mobile.svg`
- `crates/tty7-core/src/core/github`
- `crates/tty7-core/src/daemon/mobile.rs`
- `crates/tty7-gateway`
- `crates/tty7-mobile-client`
- `crates/tty7-mobile-proto`
- `mobile`
- `src/bin`
- `src/core/update.rs`
- `src/ui/github`
- `src/ui/panel_github.rs`
- `src/ui/scm/detail.rs`
- `src/ui/scm/graph.rs`
- `src/ui/settings/mobile.rs`
- `tests`
- `vendor`

## Modified files

- `Cargo.toml`
- `assets/app-icon.png`
- `assets/app-icon.svg`
- `assets/tray.svg`
- `assets/tty7.icns`
- `crates/tty7-cli/src/cli.rs`
- `crates/tty7-cli/src/commands.rs`
- `crates/tty7-cli/src/main.rs`
- `crates/tty7-core/Cargo.toml`
- `crates/tty7-core/src/core/agent_history.rs`
- `crates/tty7-core/src/core/cli_agent.rs`
- `crates/tty7-core/src/core/config.rs`
- `crates/tty7-core/src/core/kitty_graphics.rs`
- `crates/tty7-core/src/core/machine.rs`
- `crates/tty7-core/src/core/mod.rs`
- `crates/tty7-core/src/core/session.rs`
- `crates/tty7-core/src/daemon/control.rs`
- `crates/tty7-core/src/daemon/mod.rs`
- `crates/tty7-core/src/daemon/pane.rs`
- `crates/tty7-core/src/daemon/server.rs`
- `crates/tty7-core/src/daemon/spawn.rs`
- `crates/tty7-core/src/host/server.rs`
- `crates/tty7-server/tests/client_lib.rs`
- `crates/tty7-server/tests/machine_tree.rs`
- `crates/tty7-server/tests/scrollback_restore.rs`
- `src/core/actions.rs`
- `src/core/explorer_context_menu.rs`
- `src/core/mod.rs`
- `src/core/session.rs`
- `src/main.rs`
- `src/terminal/composer.rs`
- `src/terminal/element.rs`
- `src/terminal/images.rs`
- `src/terminal/mod.rs`
- `src/terminal/remote.rs`
- `src/terminal/search.rs`
- `src/terminal/view.rs`
- `src/ui/agent_launch.rs`
- `src/ui/app.rs`
- `src/ui/assets.rs`
- `src/ui/code_editor.rs`
- `src/ui/diff_overlay.rs`
- `src/ui/document_column.rs`
- `src/ui/hints.rs`
- `src/ui/home.rs`
- `src/ui/i18n/en.rs`
- `src/ui/i18n/ja.rs`
- `src/ui/i18n/mod.rs`
- `src/ui/i18n/ru.rs`
- `src/ui/i18n/zh.rs`
- `src/ui/keymap.rs`
- `src/ui/machine_mirror.rs`
- `src/ui/mod.rs`
- `src/ui/pane.rs`
- `src/ui/pending_pane.rs`
- `src/ui/presets.rs`
- `src/ui/right_panel.rs`
- `src/ui/scm/actions.rs`
- `src/ui/scm/mod.rs`
- `src/ui/scm/panel.rs`
- `src/ui/scm/path.rs`
- `src/ui/scm/state.rs`
- `src/ui/search/command.rs`
- `src/ui/search/mod.rs`
- `src/ui/search/sources.rs`
- `src/ui/search/view.rs`
- `src/ui/settings/kit.rs`
- `src/ui/settings/pages.rs`
- `src/ui/settings/shell.rs`
- `src/ui/settings.rs`
- `src/ui/switcher.rs`
- `src/ui/tab_sidebar.rs`
- `src/ui/tab_strip.rs`
- `src/ui/theme.rs`
- `src/ui/tray/mod.rs`
- `src/ui/tray/native.rs`
- `src/ui/tree_sync.rs`

## Dependencies

`Cargo.toml` adds `ratex-render`, `ratex-parser`, `ratex-layout` and `ratex-types` (LaTeX in the chat) and one more `objc2-foundation` feature (`NSProcessInfo`).