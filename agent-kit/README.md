# agent-kit

The scripts, prompts, skills and hooks that run the agents in nvkv. Python 3 standard library and Bash. They are written for macOS but nothing in the Python code is macOS-only except the app-control parts.

Install by putting `bin/` on your PATH, or copy it to `~/bin`: some scripts call each other through `~/bin`.

| Script | What it does |
|---|---|
| `subchat` | Live sub-chats of Claude or DeepSeek (pi) in nvkv tabs. `new`, `send`, `ask`, `done`, `pause`, `resume`, `sweep`, `list`, `close`. Refuses `done` while the check is red or when nothing changed. Holds one Opus sub-chat at a time when the weekly limit is ahead of schedule. |
| `subgraph` | plan.json engine. Nodes run in throwaway copies in parallel, each with a check, an optional reviewer of another model family and rubric repair rounds. `apply` copies the result back. |
| `orch-lib`, `orch-preflight`, `orch-shelf`, `orch-hook` | Orchestrator support: run ledger and scores, pre-launch checks, archive and close of a graph, deadline hook. |
| `k2` | Outcome ledger and lessons from corrections. See the README. |
| `claude-free`, `ctx-run`, `ctx-proxy`, `ctx`, `free-meter` | The Freehand-style launcher, the context proxy, the model's context tool and the per-call meter. |
| `estimate`, `estimate-nudge` | Calibrated time estimates; the hook that asks for one. |
| `hillclimb` | Verifiable improvement loop with a metric, a budget and an optional teacher. |
| `harness-stats`, `nvkv-stats`, `chats-search` | Per-node cost and time, usage statistics for the app, full-text search over chat logs. |
| `todo-state`, `todo-ran`, `todo-step` | Bookkeeping behind the to-do window. |
| `rules-diff` | Sends a diff of the rule files into a running chat when they change. |
| `readonly-guard` | PreToolUse hook for review nodes: reads and tests only. |
| `second-look` | A second model looks at screenshots before a UI change is handed in. |
| `nvkv-dev`, `nvkv-ship` | Build and install loop for the app: copies for executors, check, test, merge, install with rollback. |
| `skills`, `pi`, `orch-hook` | List skills; the pi wrapper that selects the DeepSeek profile; the deadline hook. |

`prompts/` has the free-mode system prompt, the orchestrator prompt and the reviewer prompt of the sabotage check. `skills/` has `orch`, `solver` and `subchat` (the text is Russian, because it is read by my agents). `hooks/skill-router.py` suggests which skill to read.

Environment variables that replace machine-specific paths: `NVKV_OWNER_HOME`, `SUBCHAT_OWNER`, `CTX_UPSTREAM_PROXY`, `NVKV_HTTP_PROXY`, `NVKV_APP`, `CLAUDE_BIN`, `CLAUDE_FREE_PROMPT`, `K2_STATE`, `ESTIMATES`, `TODO_LEDGER`, `ORCH_STATE`. Comments in the scripts are mostly in Russian, with dates in DD.MM form where a rule was added after something went wrong.
