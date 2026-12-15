#!/usr/bin/env python3
import os as _os, sys as _sys
_sys.path.insert(0, _os.path.dirname(_os.path.abspath(__file__)))
from kit import KIT
"""Тесты по находкам 1, 2, 7, 9, 11 второго ревью (REVIEW-1205b): subgraph, nvkv-ship, orch-hook.

python3 -m unittest test_review2_misc -v
Только временные папки и заглушки: настоящие сборка, установка и перезапуск не выполняются.
"""
import json
import subprocess
import unittest
from unittest import mock

import test_hooks
import test_ship
import test_subgraph

sg = test_subgraph.sg


def bash_code(cmd, tail=True):
    full = cmd + sg.PIPE_TAIL if tail else cmd
    r = subprocess.run(["/bin/bash", "-c", full], capture_output=True, text=True, timeout=20)
    return r.returncode, r.stdout + r.stderr


class PipeTailTest(unittest.TestCase):
    """Находка 1: хвост PIPE_TAIL не меняет код составных команд, но считает падение левой части пайпа."""

    CASES = [
        ("! grep -q x /dev/null", 0),
        ("if grep -q x /dev/null; then echo found; fi", 0),
        ("while false; do :; done", 0),
        ("while read l; do :; done < /dev/null", 0),
        ("! test -f /nonexistent", 0),
        ("{ if false; then :; fi; }", 0),
        ("! diff -q /dev/null /dev/null", 1),
        ("case x in y) :;; esac", 0),
        ("sleep 0 &", 0),
        ("echo hi \\", 0),
        ("false | true", 1),
        ("true | false", 1),
        ("yes | head -1", 0),
        ("(yes; exit 3) | head -1", 3),
        ("true && false", 1),
        ("false || true", 0),
        ("true; false", 1),
        ("set -e; false; true", 1),
        ("exit 5", 5),
        ("echo 'a;b' | cat", 0),
        ("cat <<EOF\na; b\nEOF", 0),
        ("", 0),
    ]

    def test_codes_match_plain_bash(self):
        for cmd, want in self.CASES:
            with self.subTest(cmd=cmd):
                plain, _ = bash_code(cmd, tail=False)
                code, out = bash_code(cmd)
                self.assertEqual(code, want, out)
                if "|" not in cmd:
                    self.assertEqual(code, plain)
                self.assertNotIn("bad array subscript", out)
                self.assertNotIn("syntax error", out)


class DrawClosedTabTest(unittest.TestCase):
    """Находка 2: draw на закрытой вкладке (isatty True, print даёт EIO) не бросает."""

    def test_draw_survives_eio(self):
        class Dead:
            def isatty(self):
                return True

            def write(self, s):
                raise OSError(5, "Input/output error")

            def flush(self):
                raise OSError(5, "Input/output error")

        fake = mock.Mock()
        fake.name = "g"
        fake.plan = {"goal": "x", "nodes": [{"id": "a"}]}
        fake.state = {"nodes": {}}
        with mock.patch.object(sg.sys, "stdout", Dead()):
            sg.Run.draw(fake)


class ShipMore(unittest.TestCase):
    def setUp(self):
        self.s = test_ship.ShipTest()
        self.s.setUp()
        self.addCleanup(self.s.tearDown)

    def install(self, ver):
        for b in ("tty7", "tty7-app"):
            (self.s.repo / "target" / "release" / b).write_text(ver + " " + b)
        return self.s.run_ship("--yes", "--note", ver)

    def test_prev_is_previous_version_and_orig_kept(self):
        self.assertEqual(self.install("v1").returncode, 0)
        self.assertEqual(self.install("v2").returncode, 0)
        self.assertEqual((self.s.macos / "tty7.prev").read_text(), "v1 tty7")
        self.assertEqual((self.s.macos / "tty7.orig").read_text(), "old tty7")
        r = self.s.run_ship("--rollback")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.s.state(), {"tty7": "v1 tty7", "tty7-app": "v1 tty7-app"})

    def test_failed_codesign_rolls_back_to_previous_not_original(self):
        self.install("v1")
        self.install("v2")
        sign = self.s.stubs / "codesign"
        sign.write_text('#!/bin/sh\nexit 1\n')
        r = self.install("v3")
        self.assertEqual(r.returncode, 1)
        self.assertEqual(self.s.state(), {"tty7": "v2 tty7", "tty7-app": "v2 tty7-app"})

    def test_missing_unreleased_dies_before_build_and_install(self):
        (self.s.repo / "CHANGELOG.md").write_text("# Changelog\n\n## [1.0]\n")
        before = self.s.state()
        r = self.s.run_ship("--yes")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("Unreleased", r.stderr)
        self.assertEqual(self.s.state(), before)
        self.assertNotIn("cargo", self.s.calls())
        self.assertNotIn("codesign", self.s.calls())
        self.assertNotIn("server restart", self.s.calls())


class DeadlinePhraseTest(unittest.TestCase):
    def setUp(self):
        self.h = test_hooks.OrchHookTest()
        self.h.setUp()
        self.addCleanup(self.h.tearDown)

    def has_goal(self, text):
        self.h.prompt(text)
        ok = self.h.goal().exists()
        if ok:
            self.h.goal().unlink()
        return ok

    def minutes(self, text):
        import time
        self.h.prompt(text)
        g = json.loads(self.h.goal().read_text())
        self.h.goal().unlink()
        return round((g["deadline"] - time.time()) / 60)

    def test_comma_breaks_phrase(self):
        self.assertFalse(self.has_goal("пожалуйста работай, у меня 5 минут"))

    def test_number_words(self):
        self.assertEqual(self.minutes("работай два часа"), 120)
        self.assertEqual(self.minutes("поработай полчаса"), 30)
        self.assertEqual(self.minutes("работай пять минут"), 5)

    def test_old_cases_still_work(self):
        self.assertEqual(self.minutes("работай 45 мин"), 45)
        self.assertEqual(self.minutes("работай 1.5 часа"), 90)
        self.assertEqual(self.minutes("работай 2ч"), 120)
        self.assertFalse(self.has_goal("не работай 2 часа"))
        self.assertFalse(self.has_goal("работай с 3 человеками"))
        self.assertFalse(self.has_goal("работай два человека"))


if __name__ == "__main__":
    unittest.main()
