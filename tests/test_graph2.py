#!/usr/bin/env python3
import os as _os, sys as _sys
_sys.path.insert(0, _os.path.dirname(_os.path.abspath(__file__)))
from kit import KIT
"""Тесты предложений 7 и 8: узел без check по outcome, ревью без вердикта, срок --for.

python3 -m unittest test_graph2.py -v
Всё на заглушках и временной папке: git, nvkv, сокет, Claude и pi не вызываются, время подменяется.
"""
import os
os.environ.setdefault("SUBGRAPH_NO_GUARD", "1")  # 11.12: антисаботаж проверяется в test_subgraph.py, здесь мешал бы подменам sh
import inspect
import io
import json
import os
import shutil
import tempfile
import threading
import unittest
from importlib.machinery import SourceFileLoader
from importlib.util import module_from_spec, spec_from_loader
from pathlib import Path
from types import SimpleNamespace
from unittest import mock

HERE = Path(__file__).resolve().parent
STORE = tempfile.mkdtemp(prefix="subchat-graph2-")
os.environ["SUBCHAT_STORE"] = STORE  # subgraph считает RUNS от хранилища при импорте
_l = SourceFileLoader("subchat", str(KIT / "subchat"))
sc = module_from_spec(spec_from_loader("subchat", _l))
_l.exec_module(sc)
_g = SourceFileLoader("subgraph", str(KIT / "subgraph"))
sg = module_from_spec(spec_from_loader("subgraph", _g))
_g.exec_module(sg)


def tearDownModule():
    shutil.rmtree(STORE, ignore_errors=True)


def plan(cwd, **kw):
    p = {"goal": "написать отчёт", "cwd": str(cwd),
         "nodes": [{"id": "a", "task": "собрать факты", "outcome": {"rubric": "пункты отчёта"}}]}
    p.update(kw)
    return p


class PlanTest(unittest.TestCase):
    """Узел без check проходит, только если у него есть outcome: иначе отклоняется."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.cwd = Path(self.tmp.name)

    def test_node_without_check_with_outcome_passes(self):
        sg.check_plan(plan(self.cwd))

    def test_plan_level_outcome_counts_too(self):
        p = plan(self.cwd, outcome={"rubric": "пункты"})
        del p["nodes"][0]["outcome"]
        sg.check_plan(p)

    def test_node_without_check_and_outcome_rejected(self):
        p = plan(self.cwd)
        del p["nodes"][0]["outcome"]
        with self.assertRaises(SystemExit):
            sg.check_plan(p)

    def test_node_with_empty_outcome_rejected(self):
        p = plan(self.cwd)
        p["nodes"][0]["outcome"] = {}
        with self.assertRaises(SystemExit):
            sg.check_plan(p)

    def test_node_without_task_rejected(self):
        p = plan(self.cwd)
        del p["nodes"][0]["task"]
        with self.assertRaises(SystemExit):
            sg.check_plan(p)


class RunCase(unittest.TestCase):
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

    def quiet(self, **kw):
        """git и слияние подменены: проверяем только то, что вокруг них."""
        for name, value in kw.items():
            p = mock.patch.object(sg.Run, name, value)
            p.start()
            self.addCleanup(p.stop)


class VerifyTest(RunCase):
    def test_verify_without_check_does_not_run_command(self):
        self.quiet(commit=lambda *a, **k: None,
                   git=lambda *a, **k: SimpleNamespace(stdout="out/report.md\0"),
                   sh=mock.Mock(side_effect=AssertionError("проверку запускать нечего")))
        node = {"id": "a", "task": "отчёт", "review": False}
        self.assertEqual(self.run_.verify(node, self.cwd, "base", lambda s: None, threading.Event()), "")

    def test_verify_with_check_runs_it(self):
        sh = mock.Mock(return_value=(0, "ok"))
        self.quiet(commit=lambda *a, **k: None,
                   git=lambda *a, **k: SimpleNamespace(stdout="out/report.md\0"), sh=sh)
        node = {"id": "a", "task": "отчёт", "check": "true", "review": False}
        self.assertEqual(self.run_.verify(node, self.cwd, "base", lambda s: None, threading.Event()), "")
        self.assertEqual(sh.call_args[0][0], "true")

    def test_no_verdict_goes_to_main_instead_of_fail(self):
        self.quiet(commit=lambda *a, **k: None,
                   git=lambda *a, **k: SimpleNamespace(stdout="out/report.md\0"),
                   review=lambda *a, **k: (None, "ревьюер молчит"))
        node = {"id": "a", "task": "отчёт"}
        bad = self.run_.verify(node, self.cwd, "base", lambda s: None, threading.Event(), None,
                               {"name": "demo-a"})
        self.assertEqual(bad, "")  # не провал узла: работа не переделывается
        self.assertTrue(any("не дал вердикта" in text for _, _, text in self.run_.asks))


class ReviewTest(RunCase):
    def prompt(self, node, answer=("пояснение\nVERDICT: PASS", "")):
        seen = []

        def judge(self_, who, ask, cwd, cancel):
            seen.append(ask)
            return answer

        self.quiet(git=lambda *a, **k: SimpleNamespace(stdout=""), judge=judge)
        verdict, text = self.run_.review(node, self.cwd, "base", threading.Event())
        return verdict, text, seen

    def test_unverified_and_scope_are_not_reasons_for_fail(self):
        verdict, _, ask = self.prompt({"id": "a", "task": "отчёт", "check": "true"})
        self.assertTrue(verdict)
        self.assertIn("не причина для FAIL", ask[0])
        self.assertIn("Рамки процесса", ask[0])
        self.assertIn("уже прошла", ask[0])

    def test_without_check_reviewer_is_not_asked_about_check(self):
        _, _, ask = self.prompt({"id": "a", "task": "отчёт"})
        self.assertIn("Автоматической проверки", ask[0])
        self.assertNotIn("уже прошла", ask[0])

    def test_no_verdict_is_not_fail_and_retried_once(self):
        verdict, _, ask = self.prompt({"id": "a", "task": "отчёт"}, ("болтовня без вердикта", ""))
        self.assertIsNone(verdict)
        self.assertEqual(len(ask), 2)
        self.assertIn("только последней строкой", ask[1].lower())

    def test_deepseek_verdict_is_parsed(self):
        verdict, _, _ = self.prompt({"id": "a", "task": "отчёт", "check": "true"},
                                    ("дефект: x.py:1 падает на пустом входе\nVERDICT: FAIL", ""))
        self.assertFalse(verdict)


class FanTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.dir = Path(self.tmp.name)
        self.runs = self.dir / "runs"
        self.made = []
        for p in (mock.patch.object(sg, "RUNS", self.runs),
                  mock.patch.object(sg, "start", lambda name: self.made.append(name)),
                  mock.patch.object(sg.sc, "me", lambda: "main1")):
            p.start()
            self.addCleanup(p.stop)

    def fan(self, **kw):
        fields = dict(name="demo", cwd=str(self.dir), check="true", task=["кусок 1", "кусок 2"],
                      files=None, goal=None, agent=None, reviewer=None)
        fields.update(kw)
        sg.cmd_fan(SimpleNamespace(**fields))
        return json.loads((self.runs / fields["name"] / "plan.json").read_text())

    def test_fan_makes_independent_nodes(self):
        p = self.fan()
        self.assertEqual([n["id"] for n in p["nodes"]], ["k1", "k2"])
        self.assertEqual([n["task"] for n in p["nodes"]], ["кусок 1", "кусок 2"])
        for n in p["nodes"]:
            self.assertEqual(n["check"], "true")
            self.assertNotIn("needs", n)  # куски идут параллельно
        self.assertEqual(self.made, ["demo"])

    def test_goal_from_tasks_when_not_given(self):
        self.assertIn("кусок 1", self.fan()["goal"])
        self.assertEqual(self.fan(name="demo2", goal="свой")["goal"], "свой")

    def test_fan_without_tasks_rejected(self):
        with self.assertRaises(SystemExit):
            self.fan(task=[])


class DrawTest(RunCase):
    def test_sighup_does_not_stop_graph(self):
        src = inspect.getsource(sg.Run.go)
        self.assertIn("signal.signal(signal.SIGHUP, signal.SIG_IGN)", src)  # игнор, а не bye (ревью 1205, п.12)
        self.assertNotIn("for s in (signal.SIGHUP", src)

    def test_draw_is_silent_without_tty(self):
        with mock.patch("sys.stdout", io.StringIO()):
            self.run_.draw()

    def test_draw_writes_to_tty(self):
        class Tty(io.StringIO):
            def isatty(self):
                return True

        out = Tty()
        with mock.patch("sys.stdout", out):
            self.run_.draw()
        self.assertIn("demo", out.getvalue())


class ForTest(unittest.TestCase):
    """--for: срок в паспорте, напоминание за 10 минут и «срок» по одному разу."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.dir = Path(self.tmp.name)
        self.now = 1_000_000.0
        self.sent = []

        def fake_deliver(sid, name, text):
            self.sent.append((sid, name, text))
            return True

        for p in (mock.patch.object(sc, "STORE", self.dir),
                  mock.patch.object(sc.time, "time", lambda: self.now),
                  mock.patch.object(sc, "deliver", side_effect=fake_deliver),
                  mock.patch.object(sc, "learn_block", lambda *a: ""),
                  mock.patch.object(sc, "sweep_tabs", return_value=[]),
                  mock.patch.object(sc.subprocess, "run"),
                  mock.patch.object(sc, "launch", self.fake_launch),
                  mock.patch.object(sc, "me", lambda: "main1"),
                  mock.patch.object(sc, "mine", lambda: []),
                  mock.patch("builtins.print")):
            p.start()
            self.addCleanup(p.stop)

    def fake_launch(self, chat, first):
        chat.update(pane="%1", started=self.now)
        sc.save(chat)

    def new(self, for_="3m", kind="deepseek"):
        for old in self.dir.glob("*.json"):  # прошлый паспорт в тесте не нужен
            old.unlink()
        a = SimpleNamespace(kind=kind, name="t", model=None, cwd=str(self.dir), prompt=None,
                            task="спи", task_file=None, cls=None, for_=for_, effort=None)
        sc.new(a)
        return json.loads(next(self.dir.glob("*.json")).read_text())

    def sweep(self):
        sc.sweep(SimpleNamespace(dry=False))

    def texts(self, cid, way="down"):
        return [m["text"] for m in sc.messages(cid) if m["way"] == way]

    def test_for_sets_deadline_in_passport(self):
        chat = self.new("3m")
        self.assertEqual(chat["deadline"] - chat["created"], 180)
        self.assertEqual(self.new("1h30m")["deadline"] - self.now, 5400)

    def test_without_for_there_is_no_deadline(self):
        self.assertNotIn("deadline", self.new(None))

    def test_bad_for_rejected(self):
        for bad in ("3x", "много", ""):
            with self.assertRaises(SystemExit):
                self.new(bad)

    def test_warning_and_deadline_are_sent_once_each(self):
        chat = self.new("3m")
        self.now += 5
        self.sweep()
        self.sweep()  # второй sweep не повторяет напоминание
        down = self.texts(chat["id"])
        self.assertEqual(sum("осталось" in t for t in down), 1)
        self.assertEqual(sum("срок" in t for t in down), 0)
        self.now = chat["deadline"] + 1
        self.sweep()
        self.sweep()
        down = self.texts(chat["id"])
        self.assertEqual(sum("осталось" in t for t in down), 1)
        self.assertEqual(sum("срок" in t for t in down), 1)
        self.assertTrue(any("сдай проверенное" in t for t in down))

    def test_claude_gets_timer_by_socket(self):
        chat = self.new("3m", kind="claude")
        self.now += 5
        self.sweep()
        self.assertTrue(any(name == "таймер" and "осталось" in text for _, name, text in self.sent))

    def test_stop_to_main_after_deadline_without_done(self):
        chat = self.new("3m")
        self.now = chat["deadline"] + 601
        self.sweep()
        self.assertTrue(any("не сдал" in text for _, _, text in self.sent))
        self.assertEqual(sum("не сдал" in t for t in self.texts(chat["id"], "up")), 1)

    def test_done_after_deadline_is_not_reported_as_stop(self):
        chat = self.new("3m")
        self.now = chat["deadline"] + 5
        with mock.patch.object(sc, "myself", lambda: chat):
            sc.up(SimpleNamespace(cmd="done", text="сдал"))
        self.now = chat["deadline"] + 601
        self.sweep()
        self.assertFalse(any("не сдал" in text for _, _, text in self.sent))


if __name__ == "__main__":
    unittest.main()
