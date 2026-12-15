# Architecture

nvkv is two programs that meet at files.

- **The app** (Rust). A tty7 window with extra screens. It draws what agents produce and starts terminals. It never calls a model.
- **The kit** (Python and Bash). It starts agents, hands out work, edits context, keeps ledgers. It never draws anything.

## The app

Crates, inherited from tty7:

| Crate | Role |
|---|---|
| `tty7-core` | Config, sessions, the pane daemon (ptys, scrollback, shell integration), SSH, git, agent hook handling. Also the new `orch.rs` and `transcript.rs`. |
| `tty7-server` | The daemon binary that keeps panes alive when the window closes. Integration tests live here. |
| `tty7-cli` | The `tty7`/`nvkv` command line (tabs, panes, send, capture) plus the additions: `safari`, `browser`, `app`, `site`, `tokens`, `mini`. The WebKit helper is Swift. |
| root (`src/`) | The gpui window: `terminal/` (the grid view, composer, search, the new scrolling glide) and `ui/` (everything else). |

The screens I added sit in `src/ui`. `screen.rs` holds the enum that says which one fills the main area. Each screen reads its data on a timer or when a file changes and holds no state worth keeping:

```
Home         greeting, task box, recent chats
Chat(id)     transcript.rs  <- session JSONL        chat_send.rs -> live agent pane
Orch(id)     orch.rs        <- graph.json + subchat store + message feed
Stats        stats_view.rs  <- ~/.config/tty7/stats.json   (written by nvkv-stats)
Tabs         the terminal, as in tty7
Settings     upstream settings pages
```

Around the screens: the rail (`rail.rs`), the sidebar with spaces and chat groups (`tab_sidebar.rs`, `chats.rs`), the plan-usage card (limits read from a usage file the status line writes), the to-do window in the menu bar (`tray/todo.rs`), and the Liquid Glass panes and wallpaper accent (`glass.rs`, `wallpaper.rs`).

### How the app knows what an agent is doing

Claude Code calls a hook command on session start, prompt submit, tool completion, permission request, stop and session end. The command is `tty7-app agent-hook claude <event>` (`claude-free` repeats these hooks in its own settings because custom `--settings` replace the defaults). The daemon turns events into a pane status (idle, working, waiting, done, or none when nothing reports). The sidebar, the home screen counter ("2 in progress") and the to-do window read that status.

### Reading logs

`transcript.rs` parses Claude Code's session JSONL into a conversation. The format is not mine, so unknown record types and a half-written last line are skipped. pi sessions have their own reader. The orchestrator screen's feed comes from the sub-chat store: a passport file and a message log per sub-chat.

## The kit

```
subchat      create, message, pause, resume, close live chats (Claude or DeepSeek); store under ~/.config/tty7/subchats
subgraph     plan.json engine: parallel nodes in throwaway copies, checks, review, repair rounds, apply
orch-*       orchestrator library (run ledger, scores), preflight, shelf (archive and close), hook
k2           outcome ledger, lessons, score, friction log
claude-free  Freehand-style Claude Code launcher
ctx*         context editing: ctx-run (starts proxy), ctx-proxy (edits requests), ctx (the model's tool)
free-meter, estimate, rules-diff, todo-*, nvkv-stats, harness-stats, chats-search, hillclimb
readonly-guard, second-look, skills (list), nvkv-ship and nvkv-dev (build and install loop for the app)
```

### The context proxy

```
claude-free -> ctx-run -> ctx-proxy (127.0.0.1:random port) -> api.anthropic.com
                              |
                              +-> ~/.local/state/free-ctx/<session>.json   the editable conversation
```

`ctx-run` starts the proxy, waits for its port file, sets `ANTHROPIC_BASE_URL` and runs the command. Before each request the proxy writes the conversation of the main thread to the file (one message per line). If the model changed the file since the last request, its version is sent and new messages from Claude Code are appended at the tail. If the API rejects the edit, the proxy restores the previous version and puts a note into the next request. Requests that are not the main conversation (title generation, compaction) pass through untouched. If your network needs an HTTP proxy to reach the API, set `CTX_UPSTREAM_PROXY=host:port`.

The proxy keeps prompt-cache breakpoints in mind. Editing the middle of a conversation invalidates the cache from that point on, so the prompt tells the model to edit in batches and to leave the last turns alone.

### Where the design choices come from

These are the sources my notes lean on. The numbers are the authors' own and I have not reproduced them.

- Freehand: [arXiv 2612.02442](https://arxiv.org/abs/2612.02442), [github.com/microsoft/FreeHand](https://github.com/microsoft/FreeHand). Short prompt and one shell for strong models; self-managed context against auto-compaction at 90% of the window gave the same accuracy at a higher cost (+18% and +5% on the one model they ablated).
- pi: [pi.dev](https://pi.dev/), [compaction notes](https://pi.dev/docs/latest/compaction). Minimal prompt, compaction with a list of files read and changed.
- Context cost: [Context Has a Price](https://arxiv.org/html/2611.22238). With a cheap cache read, masking old output turn by turn costs more than leaving it; batching edits keeps the hit rate up. This is why my edits come in batches.
- What to keep when compressing: [What Was I Doing?](https://arxiv.org/html/2611.38421) (keep the agent's own prose and all user messages) and [JetBrains on observation masking](https://arxiv.org/abs/2508.21433) (masking old outputs is as good as an LLM summary and cheaper). `ctx mask` keeps prose and my words verbatim and drops old tool output.
- Harness slimming: [Anthropic on unhobbling agent harnesses](https://claude.dev/blog/unhobbling-agent-harnesses.md). Rituals like "double-check" and a reviewer on every tool call raised cost with no accuracy gain on their toy benchmark.
- Reviewers: a study of 1,800 reviews of 90 patches found no review setting that works as a gate, which is why the gate in nvkv is a test or a check script and the model review comes second ([arXiv 2611.33639](https://arxiv.org/abs/2611.33639)).
- Parallel agents: equal-budget swarms finished faster and slightly worse than one agent that may restart with a clean context ([paradigm3](https://paradigm3.org/research/swarms)).

## Files and folders the app and kit use

| Path | Written by | Read by |
|---|---|---|
| `~/.claude/projects/*/*.jsonl` | Claude Code | app (chat view), nvkv-stats, chats-search |
| `~/.pi/deepseek/sessions` | pi | app, chats-search |
| `~/.config/tty7/subchats/` | subchat | app (orchestrator screen), subchat |
| `~/.local/state/orch/<session>/graph.json` | orchestrator chat | app, subgraph, orch-hook |
| `~/.config/tty7/stats.json` | nvkv-stats | app (Statistics) |
| `~/.config/tty7/todo/` | agents (requests) | app (to-do window), todo-state |
| `~/.local/state/free-ctx/` | ctx-proxy | ctx, the model |
| `~/.local/state/k2/` | k2 | subchat (lessons), nvkv-stats |
| `~/.local/state/nvkv/estimates.tsv` | estimate | estimate |

None of these are in the repo.

## Optional second macOS user

The code can run chats under a second macOS user through a bridge called `nvkv-agent`, so an agent has its own accounts, Safari and mail and does not steal focus from the main user. `subchat` supports it with `SUBCHAT_OWNER=<main user>`; `nvkv-ship` and `subgraph` take `NVKV_OWNER_HOME`. The bridge is not part of this repo, and nothing here needs it.
