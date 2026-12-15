# Testing

## Kit tests (`tests/`)

The scripts in `agent-kit/bin` are tested from outside, as programs, with stubs for everything expensive: a fake `cargo`, a fake `nvkv`, fake model commands. Nothing in the suite calls a model or a network.

`tests/kit.py` finds the scripts. By default it points at `agent-kit/bin` in this repo. Several scripts also call each other through `~/bin`, so the run I trust uses a throwaway home where `~/bin` is a symlink to the kit:

```sh
H=$(mktemp -d)
mkdir -p $H/.claude && ln -s "$PWD/agent-kit/bin" $H/bin
ln -s "$PWD/agent-kit/hooks" $H/.claude/hooks && ln -s "$PWD/agent-kit/skills" $H/.claude/skills
HOME=$H python3 -m pytest -q tests/test_<name>.py          # pytest-style files
HOME=$H python3 tests/test_<name>.py                       # script-style files (they print ok)
```

Files are run one at a time because a few of them lock shared state.

Last full run (2026-12-15, one file at a time): **251 passed, 2 skipped** across 18 pytest-style files, and **9 script-style suites that print ok** (including the 38 cases of the read-only guard). The slowest file, `test_dev.py`, takes about 30 seconds; the whole run is about two minutes.

What the files cover:

| File | Covers |
|---|---|
| `test_subgraph.py`, `test_graph2.py` | graph engine: needs and ordering, throwaway copies, check/review/repair rounds, rubric grading, "no change is not done", worktrees, PATH of check commands |
| `test_review.py`, `test_review2.py`, `test_review_misc.py`, `test_review2_misc.py` | regression tests for findings of two reviews of `subchat`: lock with timeout, mail on new, trust notices, pause and resume paths |
| `test_subchat_*.py`, `test_orch_ask.py`, `test_claims_subchat.py` | sub-chat rules: the Opus pace gate, done without changes, background launch, guard, claims in the graph |
| `test_ctx.py` | `ctx mask`, `cut`, `sum`, path preservation, the proxy's cache and rollback logic |
| `test_orchlib.py` | the orchestrator library: run ledger, scores, shelf |
| `test_hillclimb.py` | loop budget, patience, teacher mode, skill export |
| `test_hooks.py`, `test_readonly_guard.py`, `test_skill_router.py` | orchestrator hook deadlines and stop rules; 38 allow/deny cases for the read-only guard; skill routing |
| `test_dev.py`, `test_ship.py` | the build-and-install scripts against stubs |
| `test_stats.py`, `test_harness_stats.py`, `test_chats_search.py` | statistics, free versus full comparison, full-text search over logs |
| `test_mail.py`, `test_auto.py`, `test_orca_features.py` | sub-chat mail, model choice, small features |

Two things are not like the others:

- `test_ctx.py::test_nudge_stops_before_current_task_1211` is skipped. It tests a "time to compress" hint that I turned off on purpose, in line with the Freehand design (the meter shows numbers and the model decides). The test failed in my working copy for that reason, so I marked it instead of deleting it.
- `test_review2.py::Low15TrustTold` needs the real `nvkv` binary and skips when it is missing.
- `test_hooks.py::OrchHookTest::test_no_deadline_is_fast_and_silent` is a timing test. It passes alone and can fail when several suites run in parallel on a loaded machine.

## Rust

`cargo check --offline --locked --bin tty7-app` on this tree: finished with exit code 0 (`Finished dev profile ... in 5m 03s`, 44 compiler warnings in the app crate, none are errors). The warnings are mostly dead-code notes on pieces of upstream UI that nvkv does not use.

The crates carry about 4,800 `#[test]` functions, mostly upstream's. New tests for my modules sit next to the code (`transcript.rs` parses a recorded log, `orch.rs` builds the feed from fixture files, `band.rs`, `rail.rs`, `chats.rs` and the sidebar have unit tests). I did not run the whole `cargo test` suite for this public snapshot, so I make no claim about it. Some upstream integration tests spawn real daemons and need a normal terminal session; under a sandboxed runner they can fail for that reason.

## What is not tested

- The UI as drawn. I look at screenshots; the screens in the README are real ones. There is no automated pixel test.
- Anything that needs a live model. I run a separate set of behaviour evals (does the agent estimate, does it check before saying done, does it follow the skill) against real models. They cost money and are not part of this repo.
