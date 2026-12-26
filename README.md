<p align="center">
  <img src="docs/screenshots/home-glass.png" alt="nvkv home screen with the Liquid Glass look" width="900">
</p>

<h1 align="center">nvkv</h1>

<p align="center">A personal AI workbench in Rust: a terminal that also runs, shows and checks the work of coding agents.<br>
Built on <a href="https://github.com/l0ng-ai/tty7">tty7</a> (gpui from Zed, Alacritty's VT core). Apache-2.0.</p>

nvkv started as a fork of the tty7 terminal and grew into the place where I work with Claude and DeepSeek agents all day. I describe a task, often by voice. nvkv splits it into sub-chats, hands the pieces to cheaper models, checks what comes back and tells me when it is done.

The terminal is still in there, with tabs, splits and SSH. Around it there is a native chat view, an orchestrator screen that draws the task graph, a usage dashboard, a menu-bar to-do window, and a kit of scripts, prompts and skills that make the agents behave.

**[December 2026 field notes](docs/DECEMBER.md)** · How I worked by voice, kept a second desktop for GUI tests and caught late results after cancellation. Includes a [runnable dictation example](examples/dictation_latch.py).

## Contents

- [Screenshots](#screenshots)
- [Philosophy](#philosophy)
- [What is in it](#what-is-in-it)
- [How a day with nvkv goes](#how-a-day-with-nvkv-goes)
- [How it fits together](#how-it-fits-together)
- [Hooks](#hooks)
- [Skills](#skills)
- [Lessons from corrections (k2)](#lessons-from-corrections-k2)
- [The agent edits its own context (ctx)](#the-agent-edits-its-own-context-ctx)
- [Time estimates that learn (estimate)](#time-estimates-that-learn-estimate)
- [Stack](#stack)
- [Build and run](#build-and-run)
- [Tests](#tests)
- [Repository layout](#repository-layout)
- [What I did, and what came from tty7](#what-i-did-and-what-came-from-tty7)
- [What is not in this repo](#what-is-not-in-this-repo)
- [License and credits](#license-and-credits)

## Screenshots

The sidebar chat list and the "Recent" block on the home screens are blurred on purpose: those are my real chat titles. The UI strings are Russian, because I use it in Russian (English strings exist for the upstream parts).

**Liquid Glass.** On macOS 26 the window sits on two panes of AppKit glass, one under the sidebar and one under the workspace. The accent colour is taken from the desktop wallpaper: its strongest hue, at one even strength. A black-and-white wallpaper turns the theme grey. See `src/ui/glass.rs` and `src/ui/wallpaper.rs`.

<p align="center"><img src="docs/screenshots/home-glass.png" alt="Home screen, Liquid Glass, chat mode" width="860"></p>

| | |
|---|---|
| <img src="docs/screenshots/orchestrator-mode.png" alt="Home screen in orchestrator mode"> | <img src="docs/screenshots/home.png" alt="Home screen, plain dark theme"> |
| Home in orchestrator mode: the task box hands the job to an orchestrator chat that plans and delegates. | Home, plain dark theme. Chats are grouped by day and sorted into spaces (study, work, random). |
| <img src="docs/screenshots/orchestrator-graph.png" alt="Orchestrator graph with eight blocks"> | <img src="docs/screenshots/orchestrator-plan.png" alt="Orchestrator plan with three blocks and acceptance"> |
| The orchestrator screen: a plan of eight blocks, each a sub-chat with its model and effort, a status mark, and a progress strip at the bottom. | A smaller plan: two parallel research blocks and an acceptance block that checks the result. |
| <img src="docs/screenshots/usage-stats.png" alt="Usage statistics for a month"> | <img src="docs/screenshots/settings.png" alt="Appearance settings"> |
| Usage for the month: tokens, chats, sub-chats, work days, spend per day and share per model. | Settings, appearance page (the upstream settings, re-skinned). |

## Philosophy

Most agent harnesses grow by accretion. Every failure adds a rule to the system prompt, a tool to the list, a reviewer to the loop. The prompt gets long, the context fills with scaffolding, and the model spends its attention on obeying instead of working. nvkv goes the other way.

**Keep the harness thin.** The default agent in nvkv ("free" mode, `agent-kit/bin/claude-free`) gets a system prompt of about a thousand words, two tools (Bash, plus Read for images and PDFs), no MCP servers and no style plugins. The idea comes from [Freehand](https://arxiv.org/abs/2612.02442) (Microsoft, [code](https://github.com/microsoft/FreeHand)), a harness that gives a strong model a short prompt and one shell and lets it pick its own strategy. The authors report that for strong models this beat each model's native harness while costing less. Those are their numbers on their benchmarks, and I have not reproduced them. My orchestrator notes put free-mode nodes at 1.7 to 2 times cheaper than full Claude Code nodes. That is an estimate, and `harness-stats` is the script that compares the two per node kind.

**Let the model edit its own context.** [pi](https://pi.dev/) is the minimal coding agent I run DeepSeek through (`agent-kit/bin/pi` is a three-line wrapper that picks its profile). It keeps its prompt small and compacts history itself. Freehand goes further and exposes the context as something the model can change. nvkv does the same with a local proxy: before every request the conversation is written to a JSON file, the model can cut, mask, drop or summarize ranges of it with the `ctx` helper, and the edited version is what the API sees next. The Freehand ablation I rely on says self-managed context matched auto-compaction on accuracy and was cheaper (+18% and +5% cost without it, on one model). So the benefit is money and long sessions, not smarter answers. I treat it that way.

**Short prompt does not mean no checking.** The thing I keep strict is verification, and I keep it outside the model: a command with an exit code, a test, a screenshot at 390 and 1440 pixels, a second model reading the diff. A check is something that can fail. A reminder to "be careful" is not, and a [write-up from Anthropic on slimming harnesses](https://claude.dev/blog/unhobbling-agent-harnesses.md) measured such rituals on a toy benchmark and found they cost more and gained nothing. So the rules I do keep are enforced by hooks and scripts, and the prompt stays free of them.

**Read the numbers, do not trust the story.** The research notes behind these choices separate facts from opinions and from my own estimates, and say when a number comes from a single run. Agent reports that quote numbers get compared with the command output they came from.

**Prefer many small cheap workers to one expensive one, but only when the work really splits.** The orchestrator makes a graph only for three or more independent pieces of thirty minutes or more. Smaller jobs run in one chat or one sub-chat. Parallel agents buy speed, not quality, and the research I read says so plainly.

**Learn from corrections.** When I say "not that" or "I asked for the other thing", the correction becomes a rule (see k2 below). If the same mistake comes back, the rule becomes a test.

## What is in it

**Terminal (from tty7).** Tabs and splits, shell integration, SSH with native auth, scrollback restore, a daemon that keeps panes alive when the window closes, completions, git panel. All of that is upstream work. I changed parts of it (see the list below) and removed some of it.

**Native chat view.** Reads a Claude Code session log (JSONL) and draws the conversation: user turns, answers with Markdown and tables, thinking blocks, tool calls, LaTeX formulas (rendered in pure Rust with `ratex`). A send box at the bottom writes into the live agent. Unknown record types and half-written lines are skipped, so a log being written does not break the view. (`src/ui/chat_view.rs`, `crates/tty7-core/src/core/transcript.rs`)

**Orchestrator screen.** Draws `graph.json`: the main chat at the top, one card per sub-chat with its model and effort, status marks, wires between cards with a dot that travels along a wire when a message goes between chats, templates for new blocks (Research, Build, Review, Integration, Final QA) and a progress strip. (`src/ui/orch_view.rs`, `orch_graph.rs`, `crates/tty7-core/src/core/orch.rs`)

**Window layout.** A narrow rail on the left switches between Home, Terminal tabs and Statistics, with Settings at the bottom. Next to it sits the chat sidebar with spaces (mine are study, work and random), chats grouped by day, a status line under each chat and a plan-usage card with the five-hour and weekly limits. Chats file themselves into spaces. Screens are a small enum (`src/ui/screen.rs`: Home, Tabs, Chat, Orch, Stats, Settings) and switching screens plays an animation.

**Home screen.** Greeting, a task box with folder, model and effort chips, a Chat / Orchestrator switch and the latest chats. In chat mode it opens one conversation with Claude in the chosen folder. In orchestrator mode it opens a main chat that gets the orchestrator prompt.

**To-do window.** A window under the flower icon in the macOS menu bar. Three groups: "waits for you" (requests agents raised with a command, plus chats that wait for an answer), "in progress" and "done" (the last three). Requests can carry a button that runs a command. (`src/ui/tray/todo.rs`)

**Statistics.** Periods on the left (today, yesterday, this week, last week, a month), tiles for tokens, chats, sub-chats and work days, a bar chart per day and the share per model. The numbers come from `nvkv-stats`, which reads the session logs. (`src/ui/stats_view.rs`)

**Logs, search, title.** Every chat is a JSONL file somewhere. `chats-search` indexes Claude Code, pi and sub-chat logs into SQLite FTS5 and updates the index per query. The search palette in the app (`Cmd+P`) finds chats by name, folder and by what was said. `harness-stats` and `nvkv-stats` read the same logs for per-node and per-day numbers.

**Smooth scrolling for full-screen Claude.** Claude scrolls its own text by whole lines. `src/terminal/glide.rs` renders the window a few lines taller than the visible area and moves the picture by pixels, then quietly feeds Claude the wheel events that keep the spare lines in place. The picture is always what Claude drew, shifted by a fraction of a line.

**Animated mark.** The nvkv logo (`>_` with small cursors around the chevron, one per active sub-chat) plays frames rendered in Blender and packed as sprite sheets. (`src/ui/mark.rs`, `assets/mark`)

**CLI additions.** `nvkv safari` drives the user's real Safari without moving the pointer. `nvkv browser` runs WebKit tabs of its own in the background with real input events (a small Swift helper in `crates/tty7-cli/browser`). `nvkv app` reads and drives other Mac apps. `nvkv site` runs saved site commands. `nvkv tokens` prints what the last tasks of a session cost. `nvkv mini` shows the window as a small picture in the corner while an agent works on the screen.

**Agent kit.** Scripts, prompts and skills that run the agents. They live in [`agent-kit/`](agent-kit/) and are described in [docs/WORKFLOW.md](docs/WORKFLOW.md).

## How a day with nvkv goes

1. I state the task, usually by voice, on the home screen in orchestrator mode.
2. The orchestrator chat writes one line of what it understood and asks one to three questions about the idea (never about the tech). While I answer it writes `spec.md`: one numbered requirement per result, a quote of where it came from and how to check it.
3. It cuts the work into a graph. Each node is a sub-chat with its own model, effort, files and a `checks/<id>.sh` script that exits 0 when the node is really done. Sonnet or DeepSeek do most of the work. Opus plans and accepts.
4. Nodes run in parallel where they can, in separate git worktrees if they touch the same code. `subchat done` is refused while the node's check is red, and refused when nothing changed and nothing useful was said.
5. A last acceptance node, a fresh chat on another model, goes through every requirement and marks it done, partly done, not done or misunderstood, with proof. For sites that includes screenshots at three widths and wheel and click tests.
6. I get a short report: what is done, what is next, when it ends. At the Mac it is a notification and an entry in the to-do window. When I am away it goes to a Telegram bot (the bot is not part of this repo). Sub-chats never write to me.
7. The run is written to a ledger. My corrections become lessons. The finished graph goes on a shelf and the chat turns into a normal one.

The long version, with the commands, is in [docs/WORKFLOW.md](docs/WORKFLOW.md).

## How it fits together

```
                        you (voice / text)
                               |
                 +-------------v--------------+
                 |  nvkv app (Rust, gpui)     |
                 |  Home | Chat | Orchestrator|
                 |  Terminal | Stats | To-do  |
                 +------+---------------+-----+
        reads logs/files |               | sends input, opens tabs
   +---------------------v--+        +---v-------------------+
   | session logs (JSONL)   |        | tty7 daemon: panes,   |
   | graph.json, stats.json |        | ptys, agent hooks     |
   | todo requests          |        +---+-------------------+
   +---------^--------------+            |
             | written by                | tabs running
   +---------+--------------------------v-------------+
   | agent-kit (Python/Bash)                          |
   | subchat  subgraph  k2  ctx  estimate  hillclimb  |
   | claude-free -> ctx-run -> ctx-proxy -> API       |
   +--------+----------------------+------------------+
            |                      |
     Claude (Opus/Sonnet)    DeepSeek via pi
```

The app never calls a model itself. It watches files and processes that the kit and the agent CLIs produce, and draws them. That keeps the Rust side small and lets the Python side change daily. More in [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Hooks

Hooks are where the rules that must always hold live, because a sentence in a prompt gets skipped sometimes and a hook does not. In this repo:

- `skill-router.py`: on each prompt, matches words (design, browser, "work for N hours") and tells the agent which skill to read. One line, not the skill's content.
- `free-meter`: after every tool call the model sees one line with turn, context size, cost and minutes. It reads the transcript incrementally and uses the current API prices.
- `rules-diff`: when the rule files changed in the middle of a chat, the next turn gets a diff.
- `estimate-nudge`: reminds the agent to start with an estimate and end with the real time.
- `todo-state`: tells the agent which of its requests I already pressed and which still wait, so it does not nag.
- `orch-hook`: understands "work for two hours" and refuses an early stop until the time is up. It lets go after a few identical stops, and when the usage limits are almost used.
- `readonly-guard`: a pre-tool hook for review and judge nodes. They may read, search, run tests and write to temp folders. Everything else is refused with a reason.

Two more I run but do not ship the scripts for. `main-guard` is a stop hook for the main chat: it takes the last turn (my message as the task, the final answer as the report, the commands and their output as the log, the file writes as the diff) and passes it to `sabotage-check`, a fixed-prompt review by a cheap model. If the verdict is "sabotage" the main chat gets a message in the same session. It also compares numbers in a report with the command output they came from. The reviewer's prompt is in [agent-kit/prompts/sabotage-check.prompt.md](agent-kit/prompts/sabotage-check.prompt.md): it looks for test-fitting, edited checks, stubs, "verified" without a command, silent deletion, wrong task and swallowed errors. On my own set of twenty cases (ten mine, ten written blind by another model) three runs found every planted case and raised no false alarm. A design gate asks for a screenshot after a UI edit.

## Skills

My own skills, in [agent-kit/skills](agent-kit/skills):

- `orch`: the protocol of the orchestrator chat. First turn, spec, graph schema, checks, hand-out, acceptance, closing.
- `solver`: for big tasks (audits, many files, "work for N hours"): cut, hand down, accept, report.
- `subchat`: how to start, talk to and stop a sub-chat with Claude or DeepSeek. Not the same as a built-in subagent: it is a live chat in a tab that can ask back.

Other skills I use (design, Russian text rules, browser control) are written by other people or are tied to my machine, so they are not here.

## Lessons from corrections (k2)

`k2` is a ledger of outcomes and a store of rules. Every task is opened with `k2 start`, nodes and results are logged, and `k2 done` records the verdict (`ok`, `unverified`, `failed`), who did it (self, sub-chat, graph) and the class of work (code, text, research, web, ops).

When I write something like "not that", "I asked for something else" or "put it back", the text matches a marker list and `k2 fix` turns the correction into a candidate lesson with my words attached. A repeated or confirmed lesson becomes active and gets injected into sub-chats of that class (`subchat new --cls code`). Secrets, phones and e-mail addresses are filtered before anything is stored.

One lesson that ended up in code: "the limit is ahead of the schedule, so one Opus sub-chat at a time". `subchat` compares the week's spend with the share of the week gone and refuses a second Opus sub-chat while it runs ahead. The lessons file quotes me directly, so it is not published.

## The agent edits its own context (ctx)

`ctx-run` starts `ctx-proxy` for the session and points Claude Code at it. The proxy writes the whole conversation to a JSON file before each request, one message per line, and sends whatever the file says on the next request. The model gets a `ctx` helper:

```
ctx ls [A-B]          list messages: number, role, summary, tokens
ctx mask A-B          keep prose and my words, one-line tool calls, drop old outputs and images
ctx cut A-B [KEEP]    shorten long outputs to the start and end
ctx drop A-B          remove messages
ctx sum A-B 'text'    replace messages with a summary
ctx paths word        find a file path that was dropped from the context
```

Edits snap to whole turns, the last two messages are never touched, and if the API rejects an edited conversation the proxy rolls back and tells the model. File paths from removed messages are saved next to the context so the agent does not have to search for them again. The system prompt tells the model when a rewrite pays off: a topic switch with more than fifty thousand tokens of context, for example. Edits are batched on purpose; a cache-aware proxy that edits a little on every turn costs more, according to the papers I read (links in [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)).

## Time estimates that learn (estimate)

Agents are bad at guessing how long things take. `estimate chat 10` takes the agent's gut feeling in minutes and answers with a corrected one: the median of actual divided by guessed over the last twenty runs. The request is stored with a timestamp, so when the agent later reports the real time with `estimate add chat 10 7 'what it did'`, the real time is measured by the clock from that request rather than by what the chat remembers. Chats had been overstating their own time by a factor of two before that change. `estimate chat` with no number prints the factor and how often the estimate landed within a minute (five for orchestrated runs).

## Stack

| Layer | What |
|---|---|
| App | Rust 2024, [gpui](https://github.com/zed-industries/zed) (Zed's UI framework), gpui-component |
| Terminal core | alacritty_terminal, portable-pty, russh for native SSH |
| macOS | AppKit glass via objc2, a Swift helper for the WebKit browser |
| Chat formulas | ratex (pure Rust LaTeX), KaTeX fonts embedded |
| Agent kit | Python 3 (standard library only), Bash |
| Models | Claude Opus, Sonnet and Haiku through Claude Code; DeepSeek through the pi agent |
| Search | SQLite FTS5 |
| Tests | pytest and plain unittest for the kit; cargo test for the crates |

## Build and run

The app is macOS first. It needs a recent Rust toolchain and the git dependencies that `Cargo.toml` pins (a fork of Zed's gpui). The first build takes a few minutes.

```sh
cargo check --bin tty7-app            # type-check only
cargo build --release                 # binaries: tty7 (CLI), tty7-app (window), tty7-server
cargo dev                             # run against a throwaway config dir (.tty7-dev/)
```

`NVKV_SCREEN=home|tabs|stats|settings|chat:<id>|orch:<id>` opens a given screen at start, which I use for screenshots.

To use the kit, put `agent-kit/bin` on your PATH (or copy it to `~/bin`), put the prompt in `~/.config/claude-free/prompt.md` and start `claude-free`. You need your own Claude Code and, for the DeepSeek nodes, `pi` configured with a provider. A few scripts expect the layout nvkv creates under `~/.config/tty7` and `~/.local/state`.

## Tests

Details and the exact run commands are in [docs/TESTING.md](docs/TESTING.md).

- Kit tests, in `tests/`: 251 pytest tests (2 skipped) and nine script-style suites. They cover the sub-chat lifecycle (new, ask, done, pause, resume, locking, the "no change is not done" gate), the graph engine (needs, repair rounds, review, rubric grading, worktrees), `ctx` (mask, cut, sum, path preservation), the orchestrator library, `hillclimb`, ship and dev scripts against stubs, the read-only guard (38 allow/deny cases), stats, search, and the skill router. They ran green in a clean temporary home where `~/bin` points at this repo's `agent-kit/bin`. One test is skipped on purpose (see TESTING.md) and one needs the `nvkv` binary, so it skips when that is missing.
- Rust: the crates carry their upstream tests plus the ones I wrote for the new modules. `cargo check --bin tty7-app` passes on this tree. I did not run the full `cargo test` for the public snapshot.

```sh
HOME=$(mktemp -d) sh -c 'ln -s "$PWD/agent-kit/bin" "$HOME/bin"; python3 -m pytest -q tests'
```

## Repository layout

```
src/, crates/        the terminal and app (Rust). New modules listed below
agent-kit/bin        scripts: subchat, subgraph, k2, ctx*, estimate, hillclimb, ...
agent-kit/skills     orch, solver, subchat
agent-kit/hooks      skill-router
agent-kit/prompts    claude-free, orchestrator, sabotage-check prompts
tests/               pytest and script-style tests for the kit
docs/                ARCHITECTURE, WORKFLOW, TESTING, CHANGES-FROM-TTY7, screenshots
assets/              icons, fonts (Golos, Onest), logo sprite sheets
```

## What I did, and what came from tty7

tty7 gave me a fast native terminal, the daemon, SSH, git panel and a UI framework. Everything about agents is mine.

Compared with the tty7 commit I started from, the tree has 77 modified files (about 6,800 lines added and 3,300 removed), 55 new paths and 17 upstream paths removed (the mobile gateway, GitHub panels and the update checker, among others). The 14 new Rust modules are about 8,200 lines. The agent kit is about 8,000 lines of Python and Bash, the tests about 3,800. [docs/CHANGES-FROM-TTY7.md](docs/CHANGES-FROM-TTY7.md) lists every file.

What I wrote or changed:

- The native screens: home, chat, orchestrator, statistics, to-do window, sidebar with spaces, the usage card, Liquid Glass and wallpaper accent, the animated mark.
- Reading agent session logs and presenting them (`transcript.rs`, `orch.rs`, `chat_view.rs`).
- Smooth scrolling for full-screen Claude (`glide.rs`).
- The browser, Safari and app-control commands and the Swift WebKit helper.
- The whole agent kit: sub-chats, the graph engine, the orchestrator protocol, free mode, the ctx proxy, k2, estimate, hillclimb, the hooks and guards, the stats and search tools, and their tests.
- The prompts and the research notes behind the design choices.

I used Claude Code to write much of the code, under tests and checks I set up. The architecture, the choices about what the agents may and may not do, and the verification rules are my work, and so is the review of what came back.

## What is not in this repo

Chat logs, notes, keys and tokens, the Telegram bot, my network and account setup, scripts tied to my machine, the lessons file (it quotes me), client work, and a number of skills written by other people. The tree was copied from my working source and cleaned; `gitleaks` reports no leaks on it.

## License and credits

nvkv is licensed under Apache-2.0, like tty7. See [LICENSE](LICENSE) and [NOTICE](NOTICE). Based on [tty7](https://github.com/l0ng-ai/tty7) by l0ng-ai, which uses [gpui](https://github.com/zed-industries/zed) from Zed Industries and the VT engine of [Alacritty](https://github.com/alacritty/alacritty). Fonts Golos and Onest are under the SIL Open Font License. Ideas credited in the docs: Freehand (Microsoft) and pi.
