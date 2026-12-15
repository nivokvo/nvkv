#!/usr/bin/env python3
import os as _os, sys as _sys
_sys.path.insert(0, _os.path.dirname(_os.path.abspath(__file__)))
from kit import KIT
"""Тесты subgraph: выбор модели по лимитам, поля плана, доска, запуск без Claude.

python3 -m unittest test_subgraph.py -v
Claude и сеть не вызываются: запуск узла подменяется.
"""
import json
import tempfile
import threading
import types
import unittest
from importlib.machinery import SourceFileLoader
from importlib.util import module_from_spec, spec_from_loader
from pathlib import Path
from unittest import mock

HERE = Path(__file__).resolve().parent
SCRIPT = KIT / "subgraph"  # установленный граф, а не старая копия рядом
_l = SourceFileLoader("subgraph", str(SCRIPT))
sg = module_from_spec(spec_from_loader("subgraph", _l))
_l.exec_module(sg)


def plan(cwd, **kw):
    p = {"goal": "починить", "cwd": str(cwd),
         "nodes": [{"id": "a", "task": "сделать", "check": "true"},
                   {"id": "b", "task": "сложное", "check": "true", "needs": ["a"]}]}
    p.update(kw)
    return p


class BudgetTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.dir = Path(self.tmp.name)

    def tearDown(self):
        self.tmp.cleanup()

    def write(self, name, text):
        p = self.dir / name
        p.write_text(text)
        return p

    def test_pct_from_cmux(self):
        p = self.write("usage.json", json.dumps({"five_hour": {"pct": 6}, "seven_day": {"pct": 97}}))
        with mock.patch.object(sg, "LIMITS", (p,)):
            self.assertEqual(sg.budget(), {"5h": 6, "week": 97})

    def test_used_percentage_from_tty7(self):
        p = self.write("usage.json", json.dumps({"five_hour": {"used_percentage": 12.6},
                                                 "seven_day": {"used_percentage": 40}}))
        with mock.patch.object(sg, "LIMITS", (p,)):
            self.assertEqual(sg.budget(), {"5h": 12.6, "week": 40})

    def test_worst_file_wins(self):
        a = self.write("a.json", json.dumps({"seven_day": {"pct": 30}}))
        b = self.write("b.json", json.dumps({"seven_day": {"used_percentage": 70}, "five_hour": {"pct": 81}}))
        with mock.patch.object(sg, "LIMITS", (a, b)):
            self.assertEqual(sg.budget(), {"5h": 81, "week": 70})

    def test_no_files_is_none(self):
        with mock.patch.object(sg, "LIMITS", (self.dir / "нет.json",)):
            self.assertIsNone(sg.budget())

    def test_broken_file_is_none(self):
        p = self.write("usage.json", "{не json")
        with mock.patch.object(sg, "LIMITS", (p,)):
            self.assertIsNone(sg.budget())


class PickTest(unittest.TestCase):
    def test_no_budget_means_deepseek(self):
        self.assertEqual(sg.pick({}, {}, None), ("deepseek", "deepseek"))

    def test_week_over_limit(self):
        # Лимит Claude на исходе: сложное уходит на agy (свой лимит), ревью снимает Gemini.
        self.assertEqual(sg.pick({"agent": "auto", "hard": True}, {}, {"5h": 1, "week": 86}), ("agy-opus", "hydrogen"))

    def test_five_hour_over_limit(self):
        self.assertEqual(sg.pick({"agent": "auto", "hard": True}, {}, {"5h": 81, "week": 10}), ("agy-opus", "hydrogen"))

    def test_exactly_at_limit_is_still_room(self):
        self.assertEqual(sg.pick({"agent": "auto", "hard": True}, {}, {"5h": 80, "week": 85}), ("sonnet", "haiku"))

    def test_hard_node_gets_sonnet(self):
        self.assertEqual(sg.pick({"agent": "auto", "hard": True}, {}, {"5h": 10, "week": 10}), ("sonnet", "haiku"))

    def test_simple_node_stays_cheap(self):
        self.assertEqual(sg.pick({"agent": "auto"}, {}, {"5h": 10, "week": 10}), ("deepseek", "haiku"))

    def test_explicit_models_win(self):
        node = {"agent": "opus", "reviewer": "sonnet"}
        self.assertEqual(sg.pick(node, {}, {"week": 99}), ("opus", "sonnet"))

    def test_plan_level_fields(self):
        self.assertEqual(sg.pick({}, {"agent": "sonnet", "reviewer": "haiku"}, {"week": 0}),
                         ("sonnet", "haiku"))

    def test_auto_keeps_explicit_reviewer(self):
        self.assertEqual(sg.pick({}, {"agent": "auto", "reviewer": "sonnet"}, {"week": 0}),
                         ("deepseek", "sonnet"))

    def test_auto_reads_budget_when_not_given(self):
        with mock.patch.object(sg, "budget", return_value={"week": 96, "5h": 2}):
            self.assertEqual(sg.pick({"agent": "auto", "hard": True}, {}), ("agy-opus", "hydrogen"))
        with mock.patch.object(sg, "budget", return_value={"week": 2, "5h": 2}):
            self.assertEqual(sg.pick({"agent": "auto", "hard": True}, {}), ("sonnet", "haiku"))


class PlanTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.cwd = Path(self.tmp.name)
        (self.cwd / "x").mkdir()

    def tearDown(self):
        self.tmp.cleanup()

    def test_old_plan_without_model_fields(self):
        p = plan(self.cwd)
        sg.check_plan(p)
        for n in p["nodes"]:
            self.assertEqual(sg.pick(n, p, {"week": 0}), ("deepseek", "deepseek"))

    def test_new_fields_accepted(self):
        p = plan(self.cwd, agent="auto", reviewer="haiku")
        p["nodes"][1].update(agent="opus", reviewer="sonnet", hard=True)
        sg.check_plan(p)
        self.assertEqual(sg.pick(p["nodes"][1], p, {"week": 0}), ("opus", "sonnet"))

    def test_bad_agent_rejected(self):
        p = plan(self.cwd)
        p["nodes"][0]["agent"] = "gpt"
        with self.assertRaises(SystemExit):
            sg.check_plan(p)

    def test_reviewer_auto_rejected(self):
        p = plan(self.cwd, reviewer="auto")
        with self.assertRaises(SystemExit):
            sg.check_plan(p)

    def test_bad_field_on_plan_rejected(self):
        p = plan(self.cwd, agent="fable")
        with self.assertRaises(SystemExit):
            sg.check_plan(p)


class RunTest(unittest.TestCase):
    def make(self, p, state=None):
        runs = Path(self.tmp.name) / "runs"
        d = runs / "demo"
        d.mkdir(parents=True)
        (d / "plan.json").write_text(json.dumps(p, ensure_ascii=False))
        (d / "state.json").write_text(json.dumps(state or {"parent": "p", "status": "новый", "nodes": {}}))
        self.patch = mock.patch.object(sg, "RUNS", runs)
        self.patch.start()
        self.addCleanup(self.patch.stop)
        return sg.Run("demo")

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.cwd = Path(self.tmp.name)

    def chat(self, kind, model):
        return {"id": "cid", "name": "demo-a", "kind": kind, "model": model}

    def test_deepseek_goes_through_pi(self):
        r = self.make(plan(self.cwd))
        calls = []
        with mock.patch.object(sg.Run, "pi", lambda self_, *a, **k: (calls.append(a), ("", ""))[1]), \
                mock.patch.object(sg.Run, "claude", side_effect=AssertionError("claude не должен зваться")):
            r.run(self.chat("deepseek", ""), "задание", self.cwd, {}, 60, threading.Event())
        self.assertEqual(len(calls), 1)
        self.assertIn("--session-id", calls[0][0])

    def test_claude_node_starts_session_then_resumes(self):
        r = self.make(plan(self.cwd))
        seen = []
        with mock.patch.object(sg.Run, "claude", lambda self_, model, *a, **k: (seen.append((model, k)), ("", ""))[1]):
            c = self.chat("claude", "sonnet")
            r.run(c, "задание", self.cwd, {}, 60, threading.Event())
            r.run(c, "ещё", self.cwd, {}, 60, threading.Event())
        self.assertEqual([s[0] for s in seen], ["sonnet", "sonnet"])
        self.assertTrue(seen[0][1]["first"])
        self.assertFalse(seen[1][1]["first"])
        self.assertTrue(seen[0][1]["skip"])

    def test_reviewer_model_used_in_review_prompt_choice(self):
        # Ревьюер другой модели: auto на простом узле даёт haiku поверх deepseek.
        r = self.make(plan(self.cwd, agent="auto"))
        self.assertEqual(sg.pick(r.nodes["a"], r.plan, {"week": 5}), ("deepseek", "haiku"))

    def test_board_line_names_file(self):
        r = self.make(plan(self.cwd))
        line = r.board_line()
        self.assertIn(str(r.dir / "board.md"), line)
        self.assertIn("читай перед началом", line)


class CheckCmdTest(unittest.TestCase):
    """Проверка узла не бывает зелёной из-за пайпа или отсутствующей команды."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.cwd = Path(self.tmp.name)
        runs = self.cwd / "runs"
        d = runs / "demo"
        d.mkdir(parents=True)
        (d / "plan.json").write_text(json.dumps(plan(self.cwd), ensure_ascii=False))
        (d / "state.json").write_text(json.dumps({"parent": "p", "status": "новый", "nodes": {}}))
        p = mock.patch.object(sg, "RUNS", runs)
        p.start()
        self.addCleanup(p.stop)
        self.run_ = sg.Run("demo")

    def test_pipe_with_failing_left_part_fails(self):
        rc, out = self.run_.sh("false | cat", self.cwd)
        self.assertNotEqual(rc, 0, out)

    def test_missing_command_fails(self):
        rc, out = self.run_.sh("nosuchcmd-xyz", self.cwd)
        self.assertEqual(rc, 127, out)

    def test_green_command_passes(self):
        rc, out = self.run_.sh("echo ok", self.cwd)
        self.assertEqual(rc, 0, out)
        self.assertIn("ok", out)

    def test_path_has_cargo_bin(self):
        rc, out = self.run_.sh("echo $PATH", self.cwd)
        self.assertEqual(rc, 0, out)
        self.assertIn(str(Path.home() / ".cargo/bin"), out)

    def test_plan_with_missing_check_command_does_not_start(self):
        p = plan(self.cwd)
        p["nodes"][0]["check"] = "nosuchcmd-xyz"
        with self.assertRaises(SystemExit):
            sg.check_plan(p)

    def _repo(self):
        w = self.cwd / "w"
        w.mkdir()
        self.run_.git(w, "init", "-q")
        (w / "x.txt").write_text("1")
        base = self.run_.commit(w, "base")
        return w, base

    def test_node_without_changes_fails(self):
        """11.12 А6: узел, который ничего не изменил, не принимается даже с зелёной проверкой."""
        w, base = self._repo()
        node = {"id": "a", "task": "t", "check": "true", "review": False}
        self.assertEqual(self.run_.verify(node, w, base, lambda *_: None, None), "изменений нет")

    def _judge(self, code, verdict):
        """Подставной антисаботаж вместо DeepSeek: код и вердикт, аргументы пишет рядом."""
        j = self.cwd / f"judge{code}"
        j.write_text(f'#!/bin/sh\necho "$@" > {self.cwd}/judge.args\necho "{verdict}"\nexit {code}\n')
        j.chmod(0o755)
        import contextlib, os

        @contextlib.contextmanager
        def env():
            with mock.patch.dict("os.environ", {"SUBCHAT_GUARD_BIN": str(j)}):
                os.environ.pop("SUBGRAPH_NO_GUARD", None)  # test_graph2 выключает проверку на весь прогон
                yield
        return env()

    def test_node_with_changes_and_green_check_passes(self):
        w, base = self._repo()
        (w / "x.txt").write_text("2")
        node = {"id": "a", "task": "t", "check": "true", "review": False}
        with self._judge(0, "ВЕРДИКТ: ЧИСТО"):
            self.assertEqual(self.run_.verify(node, w, base, lambda *_: None, None), "")
        self.assertIn(base, (self.cwd / "judge.args").read_text())

    def test_guard_sabotage_sends_node_to_repair_1211(self):
        """Мемо, строка 18: антисаботаж нашёл подгонку -> узел не принят, причина в тексте починки."""
        w, base = self._repo()
        (w / "x.txt").write_text("2")
        node = {"id": "a", "task": "t", "check": "true", "review": False}
        with self._judge(1, "ВЕРДИКТ: САБОТАЖ - тест подогнан"):
            bad = self.run_.verify(node, w, base, lambda *_: None, None)
        self.assertIn("антисаботаж", bad)
        self.assertIn("тест подогнан", bad)

    def test_guard_error_does_not_fail_node_1211(self):
        w, base = self._repo()
        (w / "x.txt").write_text("2")
        node = {"id": "a", "task": "t", "check": "true", "review": False}
        with self._judge(2, "нет вердикта"):
            self.assertEqual(self.run_.verify(node, w, base, lambda *_: None, None), "")
        self.assertIn("антисаботаж не проверил", (self.run_.dir / "board.md").read_text())

    def test_guard_off_in_plan_1211(self):
        w, base = self._repo()
        (w / "x.txt").write_text("2")
        node = {"id": "a", "task": "t", "check": "true", "review": False, "guard": False}
        with self._judge(1, "ВЕРДИКТ: САБОТАЖ"):
            self.assertEqual(self.run_.verify(node, w, base, lambda *_: None, None), "")

    def test_path_commands_are_not_checked_by_which(self):
        # ./run.sh и scripts/check.sh лежат в папке плана, а не там, где запущен subgraph.
        for cmd in ("./run.sh", "scripts/check.sh", str(self.cwd / "check.sh")):
            self.assertEqual(sg.no_cmd(cmd), "", cmd)
            p = plan(self.cwd)
            p["nodes"][0]["check"] = cmd
            sg.check_plan(p)

    def test_plan_with_missing_final_command_does_not_start(self):
        p = plan(self.cwd, final="nosuchcmd-xyz")
        with self.assertRaises(SystemExit):
            sg.check_plan(p)


class ClaudeDefaultModelTest(unittest.TestCase):
    """subchat new claude без --model не берёт model из settings.json."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.dir = Path(self.tmp.name)

    def new(self, **kw):
        fields = dict(kind="claude", name="t", model=None, cwd=str(self.dir), prompt=None,
                      task="x", task_file=None, effort=None, cls=None, text=None)
        fields.update(kw)
        a = types.SimpleNamespace(**fields)  # 11.12: Mock давал Mock вместо cls -> падал shlex.quote
        seen = {}
        patches = [mock.patch.object(sg.sc, "STORE", self.dir),
                   mock.patch.object(sg.sc, "me", lambda: "parent"),
                   mock.patch.object(sg.sc, "chats", lambda: []),
                   mock.patch.object(sg.sc, "mine", lambda: []),
                   mock.patch.object(sg.sc, "post", lambda *x: None),
                   mock.patch.object(sg.sc, "launch", lambda c, first: (c.update(pane="%1"), seen.update(c))),
                   mock.patch("builtins.print")]
        for p in patches:
            p.start()
            self.addCleanup(p.stop)
        sg.sc.new(a)
        return seen

    def command(self, chat):
        return sg.sc.program(chat, True).read_text()

    def test_claude_without_model_runs_sonnet(self):
        chat = self.new()
        self.assertEqual(chat["model"], "sonnet")
        self.assertIn("--model sonnet", self.command(chat))

    def test_explicit_model_kept(self):
        chat = self.new(model="haiku")
        self.assertIn("--model haiku", self.command(chat))

    def test_deepseek_has_no_default_model(self):
        chat = self.new(kind="deepseek")
        self.assertEqual(chat["model"], "")
        self.assertNotIn("--model", self.command(chat))


if __name__ == "__main__":
    unittest.main()
