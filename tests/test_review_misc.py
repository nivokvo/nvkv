#!/usr/bin/env python3
import os as _os, sys as _sys
_sys.path.insert(0, _os.path.dirname(_os.path.abspath(__file__)))
from kit import KIT
"""Тесты по находкам 11-14 ревью 1205: orch-hook, subgraph (SIGHUP, pipefail), nvkv-ship.

python3 -m unittest test_review_misc -v
Только временные папки и заглушки: настоящие сборка, установка и перезапуск не выполняются.
"""
import json
import os
import signal
import stat
import subprocess
import tempfile
import threading
import time
import unittest
from pathlib import Path
from unittest import mock

import test_hooks
import test_ship
import test_subgraph

sg = test_subgraph.sg
PLAN_HEAD = ("| id | кусок | кто | статус | приёмка |\n"
             "|---|---|---|---|---|\n")


class HookFindingsTest(test_hooks.OrchHookTest):
    """Наследует только harness; унаследованные тесты ниже отключены."""


for _n in [n for n in dir(test_hooks.OrchHookTest) if n.startswith("test_")]:
    setattr(HookFindingsTest, _n, None)


class Hook11Test(HookFindingsTest):
    def plan(self, rows):
        (self.dir / "s1" / "plan.md").write_text(PLAN_HEAD + rows)

    def test_a_all_done_without_status_line_releases(self):
        self.prompt("работай 3 минуты над X")
        self.plan("| a | инвентарь | haiku | done | список |\n")
        r = self.stop()
        self.assertEqual((r.returncode, r.stdout), (0, ""))
        self.assertTrue((self.dir / "s1" / "goal.json.end").exists())

    def test_b_waiting_skips_this_stop_but_keeps_deadline(self):
        self.prompt("работай 3 минуты над X")
        self.plan("| a | x | haiku | done | a |\n| b | y | deepseek | ждёт | b |\n")
        r = self.stop()
        self.assertEqual((r.returncode, r.stdout), (0, ""))
        self.assertTrue(self.goal().exists())
        self.plan("| a | x | haiku | done | a |\n| b | y | deepseek | todo | b |\n")
        self.assertEqual(json.loads(self.stop().stdout)["decision"], "block")

    def test_c_false_phrases_do_not_set_deadline(self):
        for text in ("не работай 2 часа, просто ответь", "работай с 3 человеками",
                     "работай над 5 числами", "работай 2 часть"):
            self.prompt(text)
            self.assertFalse(self.goal().exists(), text)

    def test_c_real_phrases_still_set_deadline(self):
        for text in ("Работай 2 часа", "работай 30 мин", "поработай 1,5 ч над X", "занимайся 10 минут"):
            self.prompt(text)
            self.assertTrue(self.goal().exists(), text)
            self.goal().unlink()

    def test_f_machine_prompts_do_not_set_deadline(self):
        for text in ("<task>работай 2 часа</task>", "Another Claude session: работай 2 часа",
                     "Подчат x сдал: работай 2 часа", "[от подчата x] работай 2 часа",
                     "итог: работай 2 часа </cross-session-message>", "ок <system-reminder>работай 2 часа"):
            self.prompt(text)
            self.assertFalse(self.goal().exists(), text)

    def test_decorated_status_counts(self):
        self.prompt("работай 3 минуты над X")
        self.plan("| a | x | haiku | done ✅ | a |\n| b | y | haiku | **done** | b |\n")
        r = self.stop()
        self.assertEqual((r.returncode, r.stdout), (0, ""))
        self.assertTrue((self.dir / "s1" / "goal.json.end").exists())

    def test_decorated_waiting_does_not_block(self):
        self.prompt("работай 3 минуты над X")
        self.plan("| a | x | haiku | done | a |\n| b | y | deepseek | **ждёт** ⏳ | b |\n")
        self.assertEqual(self.stop().stdout, "")


class Hup12Test(test_subgraph.RunTest):
    def test_sighup_is_ignored_after_go(self):
        r = self.make(test_subgraph.plan(self.cwd))
        old = {s: signal.getsignal(s) for s in (signal.SIGHUP, signal.SIGINT, signal.SIGTERM)}
        self.addCleanup(lambda: [signal.signal(s, h) for s, h in old.items()])
        with mock.patch.object(sg.Run, "prepare", side_effect=RuntimeError("стоп")), \
                mock.patch.object(sg.Run, "send", return_value=True), mock.patch("builtins.print"):
            r.go()
        self.assertEqual(signal.getsignal(signal.SIGHUP), signal.SIG_IGN)

    def test_report_reaches_main_when_tty_is_gone(self):
        r = self.make(test_subgraph.plan(self.cwd))
        sent = []
        with mock.patch.object(sg.Run, "send", lambda s, t: sent.append(t)), \
                mock.patch("builtins.print", side_effect=OSError(5, "EIO")):
            r.finish(time.time(), "", "")
        self.assertEqual(len(sent), 1)


class Pipe13Test(test_subgraph.RunTest):
    def rc(self, cmd):
        if not hasattr(self, "_r"):
            self._r = self.make(test_subgraph.plan(self.cwd))
        return self._r.sh(cmd, self.cwd, 30)[0]

    def test_false_pipe_cat_fails(self):
        self.assertNotEqual(self.rc("false | cat"), 0)

    def test_failing_left_with_head_fails(self):
        self.assertEqual(self.rc("(exit 3) | head -1"), 3)

    def test_missing_command_in_pipe_fails_as_not_started(self):
        self.assertEqual(self.rc("nosuchcmd | cat"), 127)

    def test_sigpipe_of_left_is_success(self):
        self.assertEqual(self.rc("yes | head -1"), 0)

    def test_true_and_plain_exit_codes(self):
        self.assertEqual(self.rc("true"), 0)
        self.assertEqual(self.rc("exit 5"), 5)
        self.assertEqual(self.rc("echo hi # комментарий"), 0)


class Ship14Test(unittest.TestCase):
    setUp = test_ship.ShipTest.setUp
    tearDown = test_ship.ShipTest.tearDown
    run_ship = test_ship.ShipTest.run_ship
    calls = test_ship.ShipTest.calls
    state = test_ship.ShipTest.state

    def test_a_missing_second_binary_changes_nothing(self):
        (self.repo / "target/release/tty7-app").unlink()
        before = self.state()
        r = self.run_ship("--yes")
        self.assertEqual(r.returncode, 1)
        self.assertEqual(self.state(), before)
        self.assertFalse((self.macos / "tty7.prev").exists())
        self.assertNotIn("codesign", self.calls())

    def test_b_changelog_written_before_restart(self):
        cl = self.repo / "CHANGELOG.md"
        stub = self.stubs / "nvkv"
        stub.write_text('#!/bin/sh\necho "nvkv $*" >> "$STUB_LOG"\n'
                        'case "$1 $2" in "pane ls") echo \'{"panes": []}\';;\n'
                        '"server restart") grep -q "nvkv-ship: тест" "' + str(cl) + '" && echo CL_FIRST >> "$STUB_LOG";; esac\n')
        r = self.run_ship("--yes", "--note", "тест")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("CL_FIRST", self.calls())

    def test_c_second_install_prev_is_previous_orig_kept(self):  # находка 7 ревью 2: .prev = предыдущая, оригинал в .orig
        self.run_ship("--yes")
        for b in ("tty7", "tty7-app"):
            (self.repo / "target/release" / b).write_text("newer " + b)
        r = self.run_ship("--yes")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.state(), {"tty7": "newer tty7", "tty7-app": "newer tty7-app"})
        self.assertEqual((self.macos / "tty7.prev").read_text(), "new tty7")
        self.assertEqual((self.macos / "tty7.orig").read_text(), "old tty7")
        self.run_ship("--rollback")
        self.assertEqual(self.state(), {"tty7": "new tty7", "tty7-app": "new tty7-app"})

    def test_d_rollback_resigns_bundle(self):
        self.run_ship("--yes")
        self.log.write_text("")
        r = self.run_ship("--rollback")
        self.assertEqual(r.returncode, 0, r.stderr)
        signed = [l for l in self.calls().splitlines() if l.startswith("codesign")]
        self.assertEqual(len(signed), 3, signed)
        self.assertTrue(signed[-1].endswith(str(self.app)))


if __name__ == "__main__":
    unittest.main()
