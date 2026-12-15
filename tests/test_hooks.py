#!/usr/bin/env python3
import os as _os, sys as _sys
_sys.path.insert(0, _os.path.dirname(_os.path.abspath(__file__)))
from kit import KIT
"""Тесты двух хуков: orch-hook (срок «работай N мин») и subchat stopped (подчат молчит).

python3 -m unittest test_hooks.py -v
Всё на заглушках и временных папках: ни Claude, ни nvkv, ни живые лимиты не вызываются.
"""
import ast
import io
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
import unittest
from importlib.machinery import SourceFileLoader
from importlib.util import module_from_spec, spec_from_loader
from pathlib import Path
from unittest import mock

HERE = Path(__file__).resolve().parent
HOOK = KIT / "orch-hook"
SUBCHAT = KIT / "subchat"

STORE = tempfile.mkdtemp(prefix="subchat-test-")
os.environ["SUBCHAT_STORE"] = STORE  # паспорта и переписка только во временной папке
_l = SourceFileLoader("subchat", str(SUBCHAT))
sc = module_from_spec(spec_from_loader("subchat", _l))
_l.exec_module(sc)

FREE = {"5h": 0, "week": 0}


def tearDownModule():
    shutil.rmtree(STORE, ignore_errors=True)


class OrchHookTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.dir = Path(self.tmp.name)

    def tearDown(self):
        self.tmp.cleanup()

    def run_hook(self, event, payload, **env):
        base = {k: v for k, v in os.environ.items() if not k.startswith("ORCH_")}
        base.update({"ORCH_STATE": str(self.dir), "ORCH_BUDGET": json.dumps(FREE)}, **env)
        return subprocess.run([str(HOOK), event], input=payload, capture_output=True,
                              text=True, env=base, timeout=30)

    def prompt(self, text, **env):
        return self.run_hook("prompt", json.dumps({"session_id": "s1", "prompt": text}), **env)

    def stop(self, **env):
        return self.run_hook("stop", json.dumps({"session_id": "s1"}), **env)

    def goal(self):
        return self.dir / "s1" / "goal.json"

    def test_prompt_creates_deadline(self):
        r = self.prompt("работай 3 минуты над X")
        self.assertEqual(r.returncode, 0)
        self.assertTrue(self.goal().exists())
        left = json.loads(self.goal().read_text())["deadline"] - time.time()
        self.assertAlmostEqual(left, 180, delta=30)
        self.assertIn("срок", r.stdout)

    def test_prompt_without_phrase_does_nothing(self):
        r = self.prompt("что в этом файле")
        self.assertEqual((r.returncode, r.stdout), (0, ""))
        self.assertFalse((self.dir / "s1").exists())

    def test_stop_before_deadline_blocks(self):
        self.prompt("работай 3 минуты над X")
        r = self.stop()
        self.assertEqual(r.returncode, 0)
        self.assertEqual(json.loads(r.stdout)["decision"], "block")
        self.assertIn("срок", json.loads(r.stdout)["reason"].lower())
        self.assertTrue(self.goal().exists())

    def test_stop_after_deadline_releases(self):
        (self.dir / "s1").mkdir()
        self.goal().write_text(json.dumps({"deadline": time.time() - 1, "blocks": 0, "same": 0, "hash": ""}))
        r = self.stop()
        self.assertEqual((r.returncode, r.stdout), (0, ""))
        self.assertFalse(self.goal().exists())
        self.assertTrue((self.dir / "s1" / "goal.json.end").exists())

    def test_three_stops_without_plan_change_release(self):
        self.prompt("работай 3 минуты над X")
        self.assertEqual(json.loads(self.stop().stdout)["decision"], "block")
        self.assertEqual(json.loads(self.stop().stdout)["decision"], "block")
        r = self.stop()
        self.assertEqual((r.returncode, r.stdout), (0, ""))
        self.assertTrue((self.dir / "s1" / "goal.json.end").exists())

    def test_all_remaining_rows_waiting_release(self):
        self.prompt("работай 3 минуты над X")
        (self.dir / "s1" / "plan.md").write_text(
            "GOAL: починить\n"
            "| id | кусок | кто | статус | приёмка |\n"
            "|---|---|---|---|---|\n"
            "| a | инвентарь | haiku | done | список в a.md |\n"
            "| b | правка | deepseek | ждёт | pytest |\n"
            "| c | ревью | sonnet | ждёт | diff |\n")
        r = self.stop()
        self.assertEqual((r.returncode, r.stdout), (0, ""))
        self.assertTrue(self.goal().exists())  # срок живёт: не блокируем только этот Stop (ревью 1205, п.11б)

    def test_todo_row_does_not_release(self):
        self.prompt("работай 3 минуты над X")
        (self.dir / "s1" / "plan.md").write_text(
            "| id | кусок | кто | статус | приёмка |\n"
            "|---|---|---|---|---|\n"
            "| b | правка | deepseek | ждёт | pytest |\n"
            "| c | ревью | sonnet | todo | diff |\n")
        self.assertEqual(json.loads(self.stop().stdout)["decision"], "block")

    def test_budget_limit_releases(self):
        self.prompt("работай 3 минуты над X")
        r = self.stop(ORCH_BUDGET='{"5h": 99.5, "week": 10}')
        self.assertEqual((r.returncode, r.stdout), (0, ""))
        self.assertTrue((self.dir / "s1" / "goal.json.end").exists())

    def test_budget_threshold_comes_from_env(self):
        self.prompt("работай 3 минуты над X")
        r = self.stop(ORCH_BUDGET='{"5h": 81, "week": 10}', ORCH_MAX_5H="90")
        self.assertEqual(json.loads(r.stdout)["decision"], "block")

    def test_hours_phrase_and_status_done(self):
        self.prompt("работай 2 часа над отчётом")
        left = json.loads(self.goal().read_text())["deadline"] - time.time()
        self.assertAlmostEqual(left, 7200, delta=60)
        (self.dir / "s1" / "plan.md").write_text("GOAL: x\n| a | кусок | haiku | todo | проверка |\nSTATUS: done\n")
        r = self.stop()
        self.assertEqual((r.returncode, r.stdout), (0, ""))
        self.assertTrue((self.dir / "s1" / "goal.json.end").exists())

    def test_no_deadline_is_fast_and_silent(self):
        runs = []
        for _ in range(3):
            t = time.perf_counter()
            r = self.stop()
            runs.append(time.perf_counter() - t)
            self.assertEqual((r.returncode, r.stdout, r.stderr), (0, "", ""))
        self.assertLess(min(runs), 0.1, f"хук без файла срока медленный: {runs}")

    def test_garbage_stdin_is_silent(self):
        for event in ("prompt", "stop"):
            for junk in ("мусор", "", "[]", '{"session_id": "../../etc"}'):
                r = self.run_hook(event, junk)
                self.assertEqual((r.returncode, r.stdout, r.stderr), (0, "", ""), f"{event} {junk!r}")


class SubchatStopHookTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        sc.STORE = Path(self.tmp.name)
        self.chat = {"id": "abc", "name": "a", "parent": "main", "kind": "claude", "created": 1}
        (sc.STORE / "abc.json").write_text(json.dumps(self.chat))
        self.sent = []
        self.deliver = mock.patch.object(sc, "deliver", side_effect=self.fake_deliver)
        self.deliver.start()
        self.addCleanup(self.deliver.stop)
        self.addCleanup(self.tmp.cleanup)

    def fake_deliver(self, sid, name, text):
        self.sent.append((sid, name, text))
        return True

    def hook(self, subchat_id="abc", payload='{"last_assistant_message": "готово, но не сдал"}'):
        env = {"SUBCHAT_ID": subchat_id} if subchat_id else {}
        out = io.StringIO()
        with mock.patch.dict(os.environ, env, clear=False), \
                mock.patch.object(sys, "stdin", io.StringIO(payload)), \
                mock.patch("sys.stdout", out):
            if not subchat_id:
                os.environ.pop("SUBCHAT_ID", None)
            sc.stopped(None)
        return out.getvalue()

    def test_without_subchat_id_silent(self):
        self.assertEqual(self.hook(subchat_id=None), "")
        self.assertEqual(self.sent, [])
        self.assertEqual(sc.messages("abc"), [])

    def test_nudge_then_report_to_main(self):
        first = self.hook()
        self.assertEqual(json.loads(first)["decision"], "block")
        self.assertEqual(self.sent, [])  # пинок: главному пока ничего
        second = self.hook()
        self.assertEqual(second, "")
        self.assertEqual(len(self.sent), 1)
        self.assertEqual(self.sent[0][0], "main")
        self.assertIn("без отчёта", self.sent[0][2])
        ups = [m for m in sc.messages("abc") if m["way"] == "up"]
        self.assertEqual([m["kind"] for m in ups], ["stop"])

    def test_pi_subchat_is_silent(self):
        self.chat["kind"] = "deepseek"
        (sc.STORE / "abc.json").write_text(json.dumps(self.chat))
        self.assertEqual(self.hook(), "")
        self.assertEqual(self.sent, [])

    def test_done_after_down_is_silent(self):
        sc.post("abc", "down", "message", "задание")
        sc.post("abc", "up", "done", "сделал")
        self.assertEqual(self.hook(), "")
        self.assertEqual(self.sent, [])

    def test_garbage_stdin_is_silent(self):
        self.assertEqual(self.hook(payload="мусор"), "")


class SubchatProgramTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        sc.STORE = Path(self.tmp.name)
        self.addCleanup(self.tmp.cleanup)

    def run_sh(self, kind):
        chat = {"id": "abc", "name": "a", "parent": "main", "kind": kind, "created": 1}
        sc.program(chat, True)
        return (sc.STORE / "abc.run.sh").read_text()

    def test_claude_gets_own_stop_hook(self):
        self.assertIn("--settings", self.run_sh("claude"))
        settings = json.loads((sc.STORE / "hooks" / "abc.settings.json").read_text())
        cmd = settings["hooks"]["Stop"][0]["hooks"][0]["command"]
        self.assertEqual(os.path.realpath(cmd.split()[0]), os.path.realpath(SUBCHAT))
        self.assertEqual(cmd.split()[1:], ["stopped"])

    def test_free_node_runs_bash_only(self):
        chat = {"id": "abc", "name": "a", "parent": "main", "kind": "claude", "created": 1, "free": True}
        sc.program(chat, True)
        sh = (sc.STORE / "abc.run.sh").read_text()
        for f in ["--system-prompt-file", "--tools Bash", "--strict-mcp-config", "--append-system-prompt-file"]:
            self.assertIn(f, sh)
        st = json.loads((sc.STORE / "hooks" / "abc.settings.json").read_text())
        self.assertEqual(st["env"]["CLAUDE_CODE_EXPERIMENTAL_CODE_MODE"], "0")
        self.assertFalse(st["enabledPlugins"]["ponytail@ponytail"])
        self.assertIn("Stop", st["hooks"])
        self.assertNotIn("--tools", self.run_sh("claude"))

    def test_hook_file_is_not_taken_for_a_chat(self):
        self.run_sh("claude")
        self.assertEqual([c["id"] for c in sc.chats()], [])

    def test_deepseek_has_no_stop_hook(self):
        self.assertNotIn("--settings", self.run_sh("deepseek"))


class SubchatParsesTest(unittest.TestCase):
    def test_subchat_ast(self):
        ast.parse(SUBCHAT.read_text(), filename=str(SUBCHAT))


if __name__ == "__main__":
    unittest.main()
