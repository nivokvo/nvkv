# Workflow: how work gets done in nvkv

This is the long version of the "day with nvkv" section in the README. The commands exist in [agent-kit/bin](../agent-kit/bin); the protocols are in [agent-kit/skills](../agent-kit/skills). Paths such as `~/bin` are where I install the kit.

## The roles

| Who | Does what |
|---|---|
| Me | Ideas, taste, decisions. Says what I want, answers questions about the idea, looks at the result. |
| Main chat (Opus or Sonnet) | Understands the task, plans, hands work down, accepts. Does small things itself. |
| Sub-chats | Live chats in their own tabs (Claude Sonnet or Haiku, DeepSeek through pi). Each gets one piece, its files and a check. They can ask the main chat a question and wait for the answer. |
| Scripts and hooks | Keep the rules that must always hold: checks, limits, estimates, read-only reviewers. |

## When to split

The orchestrator protocol says a graph is only for three or more independent pieces of thirty minutes or more. One or two files, or pieces that depend on each other: the main chat does it, or starts one sub-chat. The threshold is the protocol's own. The studies I read (summarised in [ARCHITECTURE.md](ARCHITECTURE.md#where-the-design-choices-come-from)) say parallel agents buy speed, not quality, so small jobs stay in one chat.

## Step by step

1. **Open.** Home screen, orchestrator mode. The message gets the prefix "Mode: nvkv orchestrator", and a hook puts an empty `graph.json` in the session folder. If the old graph still has nodes, `orch-shelf new` archives it first.
2. **Read the lessons.** `~/.local/state/orch/lessons.md` (what broke in earlier graphs and how it was fixed) and `CLAIMS.md` (a running log of the claims, corrections and mistakes of earlier runs).
3. **Ask, briefly.** One line of what it understood, then at most three questions, each one line, each with a default answer. Questions are about the idea and the taste, never about the technology. While I answer, steps 4 to 6 go on.
4. **Write the spec.** `spec.md` has one numbered requirement per result (`R01 ...`), a quote or file it came from and how to check it. It also records file boundaries and why the graph has the nodes it has: a node is a whole result with its own files, or an integration point.
5. **Write the graph.** `graph.json`:

   ```json
   {"mode": "manual", "cwd": "<folder>", "nodes": [
     {"id": "research-1", "kind": "research", "title": "...", "goal": "...",
      "icon": "search", "model": "sonnet", "effort": "medium", "needs": ["root"],
      "check": "checks/research-1.sh", "status": "todo", "harness": "free",
      "max_steps": 150, "max_tokens": 1000000}
   ]}
   ```

   Kinds are research, build, review, integrate, qa and loop. `needs` lists the nodes that must finish first; `needs_soft` lets a node start early against an agreed contract. The orchestrator screen draws this file, and it takes each node's status from the sub-chat that runs it.
6. **Write the checks.** One script per node, exit code 0 means done. Layers: build or lint, then tests, then (for UI and speed) a number compared with a baseline measured in the same run. Reviewers and judges are DeepSeek or a script, because sub-chats may not call Claude from a check. For sites there is `skills/orch/web-checks.sh` with helpers: count elements in the browser instead of grep, image size against natural size, gaps larger than 200 px, screenshots at the start of a block and a screen below it, 390 and 768 px widths.
7. **Preflight.** `orch-preflight graph.json` checks folder access, that the check scripts exist and parse, that DeepSeek answers, that the Claude limit is not at the ceiling, and runs any `--ping` command you give it (an API key, a quota). Red lines get fixed before anything starts.
8. **Hand out.** Each node becomes `subchat new claude|deepseek NAME --model M --effort E --cls CLASS --skills ... --for 45m --task-file TASK.md`. The task file says: you are node X of graph Y, you do only this, here are your requirements with quotes, here is your input, here are your files, you are done when the check is green and `out/<id>.md` exists, if unclear ask instead of guessing, and report progress every ten minutes. Claude nodes run in free mode by default (see below). Nodes that edit the same code get their own git worktree.
9. **While it runs.** The orchestrator's turn ends after the hand-out. Messages from sub-chats wake it up. It does not poll in a loop, and it does not retell sub-chat messages to me. `subchat sweep` brings back sub-chats that died and cleans up finished ones. `subchat pause` and `resume` handle usage limits. A node that finishes its turn without `done` or `ask` is sent back once, then reported.
10. **Gate.** `subchat done` is refused while the node's own check is red. It is also refused when nothing changed and nothing useful was said ("no changes" has to be said with a reason).
11. **Accept.** The last node is a fresh sub-chat on another model. It takes the customer's input first, builds its own list of what was asked, then compares with `spec.md` and marks every requirement done, partly, not done or misunderstood, with proof. For a site or a large task two critics review and the worse mark decides. A "no" goes back to the node's owner, then acceptance runs again.
12. **Close.** `harness-stats --all` compares free and full nodes (time, approximate cost, done and failed). The orchestrator writes a summary into `CLAIMS.md`, records the run with `orch-lib record` (task class, verdict, tests passed, quality and novelty scores) and finally runs `orch-shelf close`, which turns the chat back into a normal one.

## Free mode (Freehand-style harness)

`claude-free` starts Claude Code with:

- the system prompt in [agent-kit/prompts/claude-free.prompt.md](../agent-kit/prompts/claude-free.prompt.md), about a thousand words: one paragraph on the terminal and tools, how to read the meter, how to edit context, reporting, estimates, research habits, how to treat money and project ideas, and a rule against speculative extras;
- `--tools Bash,Read`, `--strict-mcp-config`, no skills loaded up front (skills are named by path in the task);
- `ctx-run`, which starts the context proxy;
- hooks: `free-meter` after every tool call, `rules-diff`, `estimate-nudge` and `todo-state` on each prompt, and the nvkv agent hooks that report Working, Waiting and Done to the app.

The orchestrator prompt is in [agent-kit/prompts/orchestrator.prompt.md](../agent-kit/prompts/orchestrator.prompt.md). It is the short version of the `orch` skill, which holds the details.

## Measurable goals: hillclimb

For a goal with a number (speed, score, size) a node can be a loop instead of a build. `hillclimb start NAME --metric "<command whose last line is a number>" --goal max|min --cwd REPO --patience N --budget-tokens T --max-iters M` records the baseline. After each attempt, `hillclimb try NAME --tokens N --note "what I changed" --hypothesis "why, before running" --expect NUMBER` runs the metric, keeps the change if it improved (a git commit) and throws it away if it did not. It stops with exit code 3 when patience, token budget or iterations run out. With `--teacher`, a cheap model reads the attempts, the metric output and the diff after each try and rewrites a `strategy.md` (works, does not work, try next, traps) that the agent reads before its next edit. `hillclimb skill NAME` turns that file into a skill.

## The plan.json engine: subgraph

`subgraph` is the older, file-based engine for pieces that are mechanical enough to run with no live chat. A plan lists nodes with `task`, `needs`, `files`, `check`, optional `review` and `outcome` (a rubric the grader scores from 0 to 10, with a minimum and a number of repair rounds). Each run happens in a throwaway copy of the folder, nodes in parallel up to a limit, and nothing touches the original until `subgraph apply`. Reviewers are chosen from another model family than the author's. `subgraph fan NAME --cwd . --check 'pytest -q' --task 'piece 1' --task 'piece 2'` is the quick form.

## Reporting

The main chat sends a short report every half hour of work: what is done, what is next, when it ends, and whether it needs me. At the Mac that is a notification and an entry in the to-do window; when I am away it goes to a Telegram bot. When an agent needs something only I can do (a login, a card, a decision), it raises a request that becomes a row in the to-do window, with a button when there is a command to run. Sub-chats never message me.

## What the agents may not do

Some limits live in hooks rather than in prompts: no sends to people without my command, a review node cannot write files, a stop is refused while a deadline is running, and a sub-chat cannot call Claude from a check. Those hooks are described in the README; the ones that touch my network and accounts are not published.
