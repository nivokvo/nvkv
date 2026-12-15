#!/usr/bin/env python3
import os as _os, sys as _sys
_sys.path.insert(0, _os.path.dirname(_os.path.abspath(__file__)))
from kit import KIT
"""Тесты почты: очередь писем главному, отчёт графа в той же очереди, ящик соседа и общая доска.

python3 -m unittest test_mail.py -v
Всё на заглушках и временной папке: ни nvkv, ни сокет, ни живой главный чат не трогаются.
"""
import ast
import contextlib
import io
import json
import os
import shutil
import tempfile
import time
import unittest
from importlib.machinery import SourceFileLoader
from importlib.util import module_from_spec, spec_from_loader
from pathlib import Path
from types import SimpleNamespace
from unittest import mock

HERE = Path(__file__).resolve().parent
SUBCHAT = KIT / "subchat"
SUBGRAPH = KIT / "subgraph"

STORE = tempfile.mkdtemp(prefix="subchat-mail-")
os.environ["SUBCHAT_STORE"] = STORE  # subgraph считает RUNS от хранилища при импорте
_l = SourceFileLoader("subchat", str(SUBCHAT))
sc = module_from_spec(spec_from_loader("subchat", _l))
_l.exec_module(sc)
_g = SourceFileLoader("subgraph", str(SUBGRAPH))
sg = module_from_spec(spec_from_loader("subgraph", _g))
_g.exec_module(sg)


def tearDownModule():
    shutil.rmtree(STORE, ignore_errors=True)


class MailTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.dir = Path(self.tmp.name)
        sc.STORE = self.dir
        self.addCleanup(self.tmp.cleanup)
        self.sent = []
        self.online = False

        def fake_deliver(sid, name, text):
            if not self.online:
                return False
            self.sent.append((sid, name, text))
            return True

        for p in (mock.patch.object(sc, "deliver", side_effect=fake_deliver),
                  mock.patch.object(sc, "sweep_tabs", return_value=[]),
                  mock.patch.object(sc.subprocess, "run")):
            p.start()
            self.addCleanup(p.stop)

    def chat(self, cid, name, parent="main1", kind="deepseek", age=10, **kw):
        data = {"id": cid, "name": name, "kind": kind, "parent": parent, "cwd": str(self.dir),
                "created": time.time() - age, **kw}
        (self.dir / f"{cid}.json").write_text(json.dumps(data))
        return data

    def as_chat(self, cid):
        return mock.patch.dict(os.environ, {"SUBCHAT_ID": cid})

    def up(self, cid, kind, text):
        with self.as_chat(cid):
            sc.up(SimpleNamespace(cmd=kind, text=text))

    def sweep(self):
        with mock.patch.object(sc.subprocess, "run"):
            sc.sweep(SimpleNamespace(dry=False))

    def texts(self, cid):
        return [m["text"] for m in sc.messages(cid)]

    def test_two_done_while_main_closed_arrive_once_in_order(self):
        self.chat("a1", "a", age=20)
        self.chat("b1", "b", age=10)
        self.up("a1", "done", "отчёт A")
        self.up("b1", "done", "отчёт B")
        self.assertEqual(self.sent, [])  # главный закрыт: ничего не потеряно и не отправлено
        self.online = True
        self.sweep()
        self.assertEqual(len(self.sent), 2)
        self.assertIn("отчёт A", self.sent[0][2])
        self.assertIn("отчёт B", self.sent[1][2])
        self.sweep()
        self.assertEqual(len(self.sent), 2, "повторный sweep шлёт письмо второй раз")

    def test_old_passport_does_not_resend_history(self):
        self.chat("a1", "a")  # паспорт до курсора: поле sent ещё нет
        sc.post("a1", "up", "done", "старый отчёт")
        self.online = True
        self.up("a1", "done", "новый отчёт")
        self.assertEqual(len(self.sent), 1, "sweep переслал старую историю подчата")
        self.assertIn("новый отчёт", self.sent[0][2])

    def test_graph_node_letters_stay_with_engine(self):
        self.chat("a1", "a", run="g1")
        sc.post("a1", "up", "ask", "вопрос узла")
        self.online = True
        self.sweep()
        self.assertEqual(self.sent, [], "письма узла графа ушли мимо движка")

    def test_old_unsent_is_read_as_cursor(self):
        self.chat("a1", "a")
        sc.post("a1", "up", "done", "первое")
        sc.post("a1", "up", "done", "второе")
        sc.post("a1", "up", "tell", "журнал")
        (self.dir / "a1.unsent").write_text("2")
        self.online = True
        self.sweep()
        self.assertEqual(len(self.sent), 1)
        self.assertIn("второе", self.sent[0][2])
        self.assertFalse((self.dir / "a1.unsent").exists())
        self.sweep()
        self.assertEqual(len(self.sent), 1)

    def test_mail_waits_for_neighbour_then_comes_first(self):
        self.chat("a1", "a")
        with self.as_chat("a1"):
            sc.send(SimpleNamespace(name="b", text="данные для b"))
        box = self.dir / "mail" / "main1" / "b.jsonl"
        self.assertTrue(box.exists(), "письма соседу без подчата не осталось")
        self.assertIn("данные для b", box.read_text())

        with mock.patch.object(sc, "launch") as launch, \
                mock.patch.object(sc, "learn_block", return_value=""), \
                mock.patch.dict(os.environ, {"SUBCHAT_ID": "main1"}):
            launch.side_effect = lambda chat, first, text=None: (chat.update(pane=7, started=time.time()), sc.save(chat))
            out = io.StringIO()
            with contextlib.redirect_stdout(out):
                sc.new(SimpleNamespace(kind="deepseek", name="b", prompt=None, task="работа", task_file=None,
                                       cwd=str(self.dir), model=None, cls="other", effort=None))
        made = json.loads(out.getvalue())["id"]
        msgs = sc.messages(made)
        self.assertEqual(msgs[0]["way"], "down")
        self.assertIn("данные для b", msgs[0]["text"])
        self.assertFalse(box.exists(), "письмо из ящика отдано дважды")

    def test_mail_to_closed_neighbour_is_kept_and_delivered_on_return(self):
        self.chat("c1", "c")
        with mock.patch.object(sc, "nvkv"):
            sc.shut(sc.chats()[0])
        self.assertTrue((self.dir / "closed" / "c1.json").exists())
        with self.as_chat("a1"), mock.patch.dict(os.environ, {"SUBCHAT_ID": "a1"}):
            self.chat("a1", "a")
            sc.send(SimpleNamespace(name="c", text="вернись, есть дело"))
        box = self.dir / "mail" / "main1" / "c.jsonl"
        self.assertTrue(box.exists(), "письмо закрытому соседу потерялось")
        self.assertIn("вернись, есть дело", box.read_text())

        out = io.StringIO()
        with mock.patch.object(sc, "launch") as launch, contextlib.redirect_stdout(out):
            launch.side_effect = lambda chat, first, text=None: (chat.update(pane=9, started=time.time()), sc.save(chat))
            self.sweep()  # поднимает закрытого соседа
        self.assertTrue((self.dir / "c1.json").exists())
        self.assertIn("поднял", out.getvalue())

        (self.dir / "c1.state").write_text(json.dumps({"pid": os.getpid(), "status": "idle"}))
        self.sweep()  # живой сосед забирает письмо
        self.assertIn("вернись, есть дело", self.texts("c1")[-1])
        self.assertFalse(box.exists())

    def test_graph_report_waits_in_same_queue(self):
        runs = self.dir / "runs"
        (runs / "g1").mkdir(parents=True)
        (runs / "g1" / "plan.json").write_text(json.dumps({"goal": "x", "cwd": str(self.dir), "nodes": []}))
        (runs / "g1" / "state.json").write_text(json.dumps({"parent": "main1", "status": "идёт", "nodes": {}}))
        with mock.patch.object(sg, "RUNS", runs), mock.patch.object(sg.sc, "STORE", self.dir), \
                mock.patch.object(sg.sc, "deliver", side_effect=lambda sid, name, text: False):
            run = sg.Run("g1")
            run.asks = [(time.time(), "a", "что делать с X")]
            run.flush(force=True)
            run.send("Граф g1 готов")
        pending = runs / "g1" / "pending"
        self.assertTrue(pending.exists(), "отчёт графа при закрытом главном не встал в очередь")
        self.assertIn("что делать с X", pending.read_text())
        self.assertIn("Граф g1 готов", pending.read_text())

        self.online = True
        with mock.patch.object(sg.sc, "STORE", self.dir), mock.patch.object(sc, "STORE", self.dir):
            self.sweep()
        self.assertTrue(any("Граф g1 готов" in t for _, _, t in self.sent), "отчёт графа не дошёл из очереди")
        self.assertFalse(pending.exists())
        self.sweep()
        self.assertEqual(len(self.sent), 1)

    def test_board_is_shared_by_neighbours(self):
        self.chat("a1", "a")
        self.chat("b1", "b")
        with self.as_chat("a1"):
            sc.note(SimpleNamespace(text="нашёл: адрес API в config"))
        with self.as_chat("b1"):
            out = io.StringIO()
            with contextlib.redirect_stdout(out):
                sc.board(SimpleNamespace())
        self.assertIn("нашёл: адрес API в config", out.getvalue())
        self.assertIn("[a ", out.getvalue())
        self.assertTrue((self.dir / "boards" / "main1.md").exists())


class ParsesTest(unittest.TestCase):
    def test_both_scripts_parse(self):
        for p in (SUBCHAT, SUBGRAPH):
            ast.parse(p.read_text(), filename=str(p))


if __name__ == "__main__":
    unittest.main()
