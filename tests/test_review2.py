#!/usr/bin/env python3
import os as _os, sys as _sys
_sys.path.insert(0, _os.path.dirname(_os.path.abspath(__file__)))
from kit import KIT
"""Тесты находок второго ревью 05.12 в ~/bin/subchat: 3 (замок с таймаутом), 6 (письма при new),
«низкие» 13 (чужая панель) и 15 (trust_told).

python3 -m unittest test_review2 -v
Временная папка вместо хранилища, nvkv — заглушка.
"""
import contextlib
import fcntl
import io
import json
import os
import tempfile
import time
import unittest
from importlib.machinery import SourceFileLoader
from importlib.util import module_from_spec, spec_from_loader
from pathlib import Path
from types import SimpleNamespace
from unittest import mock

_boot = tempfile.mkdtemp(prefix="subchat-review2-")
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


class Find3Lock(Base):
    def test_busy_lock_gives_up_instead_of_hanging(self):
        self.chat()
        held = open(self.dir / "c1.lock", "a")
        self.addCleanup(held.close)
        fcntl.flock(held, fcntl.LOCK_EX)
        t = time.time()
        with mock.patch.object(sc, "LOCK_WAIT", 0.3), self.assertRaises(SystemExit):
            with sc.locked("c1"):
                self.fail("замок чужой, внутрь пускать нельзя")
        self.assertLess(time.time() - t, 3)

    def test_free_lock_works_and_releases(self):
        self.chat()
        with sc.locked("c1"):
            pass
        with sc.locked("c1"):
            pass


class Find6New(Base):
    def args(self):
        return SimpleNamespace(kind="deepseek", name="helper2", prompt=None, task="работа", task_file=None,
                               cwd=str(self.dir), model=None, cls=None, for_=None, effort=None)

    def run_new(self, launch=None, learn=None):
        sc.mail_write("main1", "helper2", [{"at": 0, "from": "b", "text": "письмо"}])
        with mock.patch.dict(os.environ, {"CLAUDE_CODE_SESSION_ID": "main1", "SUBCHAT_ID": ""}), \
                mock.patch.object(sc, "learn_block", **(learn or {"return_value": ""})), \
                mock.patch.object(sc, "launch", **launch), contextlib.redirect_stdout(io.StringIO()):
            sc.new(self.args())

    def test_letters_not_returned_when_chat_already_has_pane(self):
        def launch(chat, first):
            chat["pane"] = 77  # вкладка создана, письмо уже в task.md
            raise SystemExit("nvkv send: упал")

        with self.assertRaises(SystemExit):
            self.run_new(launch={"side_effect": launch})
        self.assertEqual(sc.mail_take("main1", "helper2"), [])
        self.assertIn("письмо", next(self.dir.glob("*.task.md")).read_text())

    def test_letters_returned_when_failure_before_launch(self):
        with self.assertRaises(OSError):
            self.run_new(launch={"return_value": None}, learn={"side_effect": OSError("диск")})
        self.assertEqual([m["text"] for m in sc.mail_take("main1", "helper2")], ["письмо"])

    def test_letters_returned_when_tab_not_created(self):
        with self.assertRaises(SystemExit):
            self.run_new(launch={"side_effect": SystemExit("nvkv tab: нет")})
        self.assertEqual([m["text"] for m in sc.mail_take("main1", "helper2")], ["письмо"])


class Low13Pane(Base):
    TEXT = "Quick safety check: Is this a project you created or one you trust?\n"

    def setUp(self):
        super().setUp()
        for p in (mock.patch.object(sc.subprocess, "run", side_effect=lambda *a, **k: SimpleNamespace(stdout=self.TEXT, returncode=0)),
                  mock.patch.object(sc, "session", return_value=None)):
            p.start()
            self.addCleanup(p.stop)

    def test_pane_taken_by_newer_chat_is_not_ours(self):
        old = self.chat("c1", pane=5, started=0, created=100)
        self.assertTrue(sc.waits_trust(old))
        self.chat("c2", name="b", pane=5, started=time.time(), created=200)
        self.assertFalse(sc.waits_trust(old))

    def test_pane_taken_by_newer_closed_chat_too(self):
        old = self.chat("c1", pane=5, started=0, created=100)
        (self.dir / "closed").mkdir()
        (self.dir / "closed" / "c3.json").write_text(json.dumps(
            {"id": "c3", "name": "z", "kind": "claude", "parent": "P", "pane": 5, "created": 300}))
        self.assertFalse(sc.waits_trust(old))


@unittest.skipUnless((KIT / "nvkv").exists(), "needs the nvkv CLI binary")
class Low15TrustTold(Base):
    def test_relaunch_resets_trust_told(self):
        chat = self.chat("c1", trust_told=True, pane=5)
        chat = json.loads((self.dir / "c1.json").read_text())
        with mock.patch.object(sc, "nvkv", return_value=json.dumps({"pane": 9})), \
                mock.patch.object(sc, "program", return_value=Path("/tmp/x.sh")), \
                mock.patch.object(sc.time, "sleep"):
            sc.launch(chat, False)
        self.assertNotIn("trust_told", json.loads((self.dir / "c1.json").read_text()))


if __name__ == "__main__":
    unittest.main()
