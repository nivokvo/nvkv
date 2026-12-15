#!/usr/bin/env python3
import os as _os, sys as _sys
_sys.path.insert(0, _os.path.dirname(_os.path.abspath(__file__)))
from kit import KIT
"""Тесты ~/bin/nvkv-ship: dry-run, установка без --yes, откат на заглушке.

python3 -m unittest test_ship.py -v
Все команды (cargo, codesign, nvkv, open, pkill) подменены заглушками,
настоящая сборка, установка и перезапуск терминала не выполняются.
"""
import os
import stat
import subprocess
import tempfile
import unittest
from pathlib import Path

SHIP = KIT / "nvkv-ship"

CHANGELOG = """# Changelog

## [Unreleased]

### Added

- something
"""

STUBS = {
    "cargo": '#!/bin/sh\necho "cargo $*" >> "$STUB_LOG"\n',
    "codesign": '#!/bin/sh\necho "codesign $*" >> "$STUB_LOG"\n',
    "open": '#!/bin/sh\necho "open $*" >> "$STUB_LOG"\n',
    "pkill": '#!/bin/sh\necho "pkill $*" >> "$STUB_LOG"\n',
    "gleb-report": '#!/bin/sh\necho "gleb-report $*" >> "$STUB_LOG"\n',
    "nvkv": '#!/bin/sh\necho "nvkv $*" >> "$STUB_LOG"\n'
            'case "$1 $2" in "pane ls") echo \'{"panes": []}\';; esac\n',
}


class ShipTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.dir = Path(self.tmp.name)
        self.app = self.dir / "nvkv.app"
        self.macos = self.app / "Contents" / "MacOS"
        self.macos.mkdir(parents=True)
        self.repo = self.dir / "tty7"
        (self.repo / "target" / "release").mkdir(parents=True)
        (self.repo / "CHANGELOG.md").write_text(CHANGELOG)
        for b in ("tty7", "tty7-app"):
            (self.macos / b).write_text("old " + b)
            (self.repo / "target" / "release" / b).write_text("new " + b)
        self.stubs = self.dir / "stubs"
        self.stubs.mkdir()
        for name, body in STUBS.items():
            p = self.stubs / name
            p.write_text(body)
            p.chmod(p.stat().st_mode | stat.S_IXUSR)
        self.log = self.dir / "calls.log"

    def tearDown(self):
        self.tmp.cleanup()

    def run_ship(self, *args, foreign="0"):
        env = {k: v for k, v in os.environ.items() if not k.startswith("SHIP_")}
        env["SHIP_FOREIGN"] = foreign
        env.update({
            "SHIP_APP": str(self.app),
            "SHIP_REPO": str(self.repo),
            "SHIP_CHANGELOG": str(self.repo / "CHANGELOG.md"),
            "SHIP_CARGO": str(self.stubs / "cargo"),
            "STUB_LOG": str(self.log),
            "PATH": str(self.stubs) + ":/usr/bin:/bin:/usr/sbin:/sbin",
        })
        return subprocess.run([str(SHIP), *args], capture_output=True, text=True, env=env, timeout=60)

    def calls(self):
        return self.log.read_text() if self.log.exists() else ""

    def state(self):
        return {b: (self.macos / b).read_text() for b in ("tty7", "tty7-app")}

    def test_foreign_app_asks_owner_to_restart_1212(self):
        """агент ставит в nvkv.app Глеба: ставит, но не перезапускает, а кладёт кнопку в todo"""
        r = self.run_ship("--yes", "--note", "x", foreign="1")
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        log = self.log.read_text()
        self.assertIn("gleb-report --need --cmd nvkv-ship --restart", log)
        self.assertNotIn("pkill", log)
        self.assertNotIn("open ", log)
        self.assertEqual((self.macos / "tty7-app").read_text(), "new tty7-app")

    def test_restart_only_1212(self):
        r = self.run_ship("--restart")
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        log = self.log.read_text()
        self.assertIn("nvkv server restart", log)
        self.assertIn("open " + str(self.app), log)
        self.assertNotIn("cargo", log)

    def test_dry_run_prints_steps_and_touches_nothing(self):
        before = self.state()
        r = self.run_ship("--dry-run")
        self.assertEqual(r.returncode, 0, r.stderr)
        for word in ("cargo build --release --offline", "codesign", "nvkv server restart", "CHANGELOG"):
            self.assertIn(word, r.stdout)
        self.assertEqual(self.state(), before)
        self.assertFalse((self.macos / "tty7-app.prev").exists())
        self.assertNotIn("cargo", self.calls())
        self.assertNotIn("codesign", self.calls())
        self.assertEqual((self.repo / "CHANGELOG.md").read_text(), CHANGELOG)

    def test_no_yes_does_not_install(self):
        before = self.state()
        r = self.run_ship()
        self.assertEqual(r.returncode, 1, r.stderr)
        self.assertIn("--yes", r.stdout)
        self.assertEqual(self.state(), before)
        self.assertFalse((self.macos / "tty7-app.prev").exists())
        self.assertNotIn("cargo", self.calls())
        self.assertNotIn("codesign", self.calls())
        self.assertEqual((self.repo / "CHANGELOG.md").read_text(), CHANGELOG)

    def test_yes_builds_installs_and_logs(self):
        r = self.run_ship("--yes", "--note", "тест")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.state(), {"tty7": "new tty7", "tty7-app": "new tty7-app"})
        self.assertEqual((self.macos / "tty7-app.prev").read_text(), "old tty7-app")
        self.assertEqual((self.macos / "tty7.prev").read_text(), "old tty7")
        self.assertIn("cargo build --release --offline", self.calls())
        self.assertIn("codesign", self.calls())
        self.assertIn("nvkv server restart", self.calls())
        log = (self.repo / "CHANGELOG.md").read_text()
        self.assertIn("- nvkv-ship: тест (", log)
        self.assertLess(log.index("### Changed"), log.index("### Added"))

    def test_rollback_restores_prev(self):
        r = self.run_ship("--rollback")
        self.assertEqual(r.returncode, 1)  # нечего откатывать
        self.run_ship("--yes", "--note", "тест")
        r = self.run_ship("--rollback")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(self.state(), {"tty7": "old tty7", "tty7-app": "old tty7-app"})
        self.assertFalse((self.macos / "tty7-app.prev").exists())

    def test_rollback_on_stub_without_ship(self):
        (self.macos / "tty7-app").write_text("broken")
        (self.macos / "tty7-app.prev").write_text("good")
        r = self.run_ship("--rollback", "--dry-run")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual((self.macos / "tty7-app").read_text(), "broken")
        r = self.run_ship("--rollback")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual((self.macos / "tty7-app").read_text(), "good")


if __name__ == "__main__":
    unittest.main()
