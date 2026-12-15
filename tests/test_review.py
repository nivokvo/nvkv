#!/usr/bin/env python3
import os as _os, sys as _sys
_sys.path.insert(0, _os.path.dirname(_os.path.abspath(__file__)))
from kit import KIT
"""Тесты находок ревью REVIEW-1205 в ~/bin/subchat (1, 5, 6, 7, 9, 10) и статус «ждёт доверия папке».

python3 -m unittest test_review -v
Временная папка вместо хранилища, nvkv и сокет — заглушки.
"""
import contextlib
import io
import json
import os
import tempfile
import threading
import time
import unittest
from importlib.machinery import SourceFileLoader
from importlib.util import module_from_spec, spec_from_loader
from pathlib import Path
from types import SimpleNamespace
from unittest import mock

_boot = tempfile.mkdtemp(prefix="subchat-review-")
os.environ["SUBCHAT_STORE"] = _boot
for _k in ("PI_CODING_AGENT", "PI_SESSION_ID"):  # 12.12: в pi-подчате me() брал его сессию, тесты падали
    os.environ.pop(_k, None)
_l = SourceFileLoader("subchat", os.environ.get("SUBCHAT_BIN", str(KIT / "subchat")))
sc = module_from_spec(spec_from_loader("subchat", _l))
_l.exec_module(sc)


class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.dir = Path(self.tmp.name)
        sc.STORE = self.dir
        self.addCleanup(self.tmp.cleanup)

    def chat(self, cid="c1", **kw):
        c = {"id": cid, "name": "a", "kind": "claude", "parent": "P", "cwd": "/tmp", "created": time.time(), "sent": 0}
        c.update(kw)
        (self.dir / f"{cid}.json").write_text(json.dumps(c))
        return c

    def passport(self, cid="c1"):
        return json.loads((self.dir / f"{cid}.json").read_text())


class Find1Mail(Base):
    def test_take_does_not_lose_letters_written_meanwhile(self):
        n, got, done = 300, [], threading.Event()

        def writer():
            for i in range(n):
                sc.mail_write("P", "nb", [{"at": 0, "from": "x", "text": f"m{i}"}])

        def reader():
            while not done.is_set():
                got.extend(m["text"] for m in sc.mail_take("P", "nb"))

        w, r = threading.Thread(target=writer), threading.Thread(target=reader)
        r.start(); w.start(); w.join(); done.set(); r.join()
        got.extend(m["text"] for m in sc.mail_take("P", "nb"))
        self.assertEqual(sorted(got), sorted(f"m{i}" for i in range(n)))


class Find5Stop(Base):
    def stop(self, cid):
        out = io.StringIO()
        with mock.patch.dict(os.environ, {"SUBCHAT_ID": cid}), \
                mock.patch.object(sc.sys, "stdin", io.StringIO(json.dumps({"last_assistant_message": "жду"}))), \
                mock.patch.object(sc, "deliver", return_value=True), contextlib.redirect_stdout(out):
            sc.stopped(None)
        return out.getvalue()

    def test_neighbour_note_after_ask_is_not_an_answer(self):
        self.chat()
        sc.post("c1", "down", "task", "t")
        sc.post("c1", "up", "ask", "что делать?")
        sc.post("c1", "down", "message", "[от подчата b] fyi")
        sc.post("c1", "down", "timer", "осталось 10 мин")
        self.assertEqual(self.stop("c1"), "")
        self.assertEqual(self.stop("c1"), "")
        self.assertEqual([m["kind"] for m in sc.messages("c1") if m["way"] == "up"], ["ask"])


class Find6Card(Base):
    def test_ask_stays_asking_after_timer_and_neighbour(self):
        self.chat()
        sc.post("c1", "down", "task", "t")
        sc.post("c1", "up", "ask", "вопрос?")
        sc.post("c1", "down", "timer", "осталось 10 мин")
        sc.post("c1", "down", "message", "[от подчата b] привет")
        self.assertEqual(self.passport()["card"]["stage"], "asking")
        sc.post("c1", "down", "message", "ответ главного")
        self.assertNotEqual(self.passport()["card"]["stage"], "asking")


class Find7Save(Base):
    def test_parallel_writers_neither_fail_nor_roll_back_cursor(self):
        c = self.chat()
        sc.post("c1", "up", "done", "r")
        errors = []

        def marker():
            try:
                for i in range(1, 120):
                    sc.mark_sent(dict(c), i)
            except BaseException as e:
                errors.append(e)

        def poster():
            try:
                for _ in range(120):
                    sc.post("c1", "down", "message", "m")
            except BaseException as e:
                errors.append(e)

        ts = [threading.Thread(target=f) for f in (marker, marker, poster, poster)]
        [t.start() for t in ts]; [t.join() for t in ts]
        self.assertEqual(errors, [])
        self.assertEqual(self.passport()["sent"], 119)


class Find9Timer(Base):
    def test_failed_delivery_does_not_grow_journal(self):
        self.chat(deadline=time.time() - 100)
        with mock.patch.object(sc, "deliver", return_value=False):
            for _ in range(3):
                sc.sweep_deadlines(False)
        self.assertEqual(sc.messages("c1"), [])
        with mock.patch.object(sc, "deliver", return_value=True):
            sc.sweep_deadlines(False)
        self.assertTrue(sc.messages("c1"))


class Find10New(Base):
    def args(self, **kw):
        a = dict(kind="deepseek", name="helper2", prompt=None, task="работа", task_file=None, cwd=str(self.dir),
                 model=None, cls=None, for_=None, effort=None)
        a.update(kw)
        return SimpleNamespace(**a)

    def run_new(self, a, **patches):
        with mock.patch.dict(os.environ, {"CLAUDE_CODE_SESSION_ID": "main1", "SUBCHAT_ID": ""}), \
                mock.patch.object(sc, "learn_block", return_value=""), \
                mock.patch.object(sc, "launch", **patches), contextlib.redirect_stdout(io.StringIO()):
            sc.new(a)

    def letter(self):
        sc.mail_write("main1", "helper2", [{"at": 0, "from": "b", "text": "письмо"}])

    def test_letters_survive_bad_deadline(self):
        self.letter()
        with self.assertRaises(SystemExit):
            self.run_new(self.args(for_="5x"))
        self.assertEqual([m["text"] for m in sc.mail_take("main1", "helper2")], ["письмо"])

    def test_letters_returned_when_launch_fails(self):
        self.letter()
        with self.assertRaises(SystemExit):
            self.run_new(self.args(), side_effect=SystemExit("nvkv: нет"))
        self.assertEqual([m["text"] for m in sc.mail_take("main1", "helper2")], ["письмо"])


class TrustStatus(Base):
    TEXT = "Quick safety check: Is this a project you created or one you trust?\n 1. Yes, I trust this folder\n"

    def setUp(self):
        super().setUp()
        self.chat(pane=5, started=0)
        self.shown = self.TEXT
        for p in (mock.patch.object(sc.subprocess, "run", side_effect=lambda *a, **k: SimpleNamespace(stdout=self.shown, returncode=0)),
                  mock.patch.object(sc, "session", return_value=None),
                  mock.patch.object(sc, "sweep_tabs", return_value=[])):
            p.start()
            self.addCleanup(p.stop)

    def test_list_shows_reason(self):
        out = io.StringIO()
        with mock.patch.dict(os.environ, {"CLAUDE_CODE_SESSION_ID": "P", "SUBCHAT_ID": ""}), contextlib.redirect_stdout(out):
            sc.listing(SimpleNamespace(all=False))
        self.assertIn("ждёт доверия папке", out.getvalue())

    def test_normal_pane_is_plain_off(self):
        self.shown = "$ \n"
        out = io.StringIO()
        with mock.patch.dict(os.environ, {"CLAUDE_CODE_SESSION_ID": "P", "SUBCHAT_ID": ""}), contextlib.redirect_stdout(out):
            sc.listing(SimpleNamespace(all=False))
        self.assertNotIn("доверия", out.getvalue())

    def test_parent_told_once(self):
        told = []
        with mock.patch.object(sc, "deliver", side_effect=lambda *a: told.append(a) or True), \
                contextlib.redirect_stdout(io.StringIO()):
            sc.sweep(SimpleNamespace(dry=False))
            sc.sweep(SimpleNamespace(dry=False))
        trust = [t for t in told if "доверия папке" in t[2]]
        self.assertEqual(len(trust), 1)
        self.assertEqual(trust[0][0], "P")
        self.assertIn("нажми Yes в его вкладке или запусти из доверенной папки", trust[0][2])

    def test_not_told_if_parent_unreachable_then_retried(self):
        with mock.patch.object(sc, "deliver", return_value=False), contextlib.redirect_stdout(io.StringIO()):
            sc.sweep(SimpleNamespace(dry=False))
        self.assertFalse(self.passport().get("trust_told"))


if __name__ == "__main__":
    unittest.main()
