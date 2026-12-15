#!/usr/bin/env python3
import os as _os, sys as _sys
_sys.path.insert(0, _os.path.dirname(_os.path.abspath(__file__)))
from kit import KIT
"""Тесты ~/bin/nvkv-dev на заглушках: cargo, onebuild, nvkv, nvkv-ship, codesign подменены.

python3 -m unittest test_dev.py -v
Настоящие сборки, установка, терминал и cua-driver не трогаются. HOME подменён, Корзина тоже временная.
"""
import importlib.machinery
import importlib.util
import os
import shutil
import stat
import subprocess
import tempfile
import unittest
from pathlib import Path

DEV = KIT / "nvkv-dev"
_l = importlib.machinery.SourceFileLoader("nvkv_dev", str(DEV))
dev = importlib.util.module_from_spec(importlib.util.spec_from_loader("nvkv_dev", _l))  # type: ignore[arg-type]
_l.exec_module(dev)

ONEBUILD = '#!/bin/sh\necho "onebuild $*" >> "$STUB_LOG"\nexec "$@"\n'
CARGO = ('#!/bin/sh\necho "cargo $* [target=$CARGO_TARGET_DIR cwd=$(pwd)]" >> "$STUB_LOG"\n'
         'case "$*" in *"build --profile"*) p=$(echo "$*" | sed "s/.*--profile \\([a-z]*\\).*/\\1/"); '
         'mkdir -p "$CARGO_TARGET_DIR/$p"; echo app > "$CARGO_TARGET_DIR/$p/tty7-app"; echo cli > "$CARGO_TARGET_DIR/$p/tty7";; esac\n'
         'exit "$STUB_CARGO_RC"\n')
NVKV = ('#!/bin/sh\necho "nvkv $*" >> "$STUB_LOG"\n'
        'case "$1 $2" in "pane ls") echo "{\\"panes\\": [$(cat "$STUB_PANES")]}";; esac\n')
SHIP = ('#!/bin/sh\necho "ship $* [repo=$SHIP_REPO]" >> "$STUB_LOG"\ncodesign --force --sign - /x/y\n'
        'echo "$STUB_PANES_AFTER" > "$STUB_PANES"\n')
CODESIGN = '#!/bin/sh\necho "realcodesign $*" >> "$STUB_LOG"\n'


def put(p, text, mode=None):
    p = Path(p)
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text(text)
    if mode:
        p.chmod(mode)


class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        t = Path(self.tmp.name).resolve()
        self.t, self.root, self.proj, self.home = t, t / "orch", t / "proj", t / "home"
        self.main = self.proj / "tty7"
        self.cache = self.home / "Library/Caches/nvkv-dev"
        self.clones, self.bases = self.cache / "clones", self.cache / "base"
        for d in (self.root, self.home / ".Trash", t / "stubs"):
            d.mkdir(parents=True)
        x = stat.S_IRWXU
        for n, b in (("onebuild", ONEBUILD), ("cargo", CARGO), ("nvkv", NVKV), ("nvkv-ship", SHIP), ("codesign", CODESIGN)):
            put(t / "stubs" / n, b, x)
        self.log = t / "calls.log"
        self.panes = t / "panes"
        put(self.panes, "1,2")
        put(self.main / "Cargo.toml", "[package]\n")
        put(self.main / "src/a.rs", "one\ntwo\nthree\nfour\nfive\nsix\nseven\n")
        put(self.main / "src/b.rs", "b\n")
        put(self.main / "target.noindex/big", "x")
        put(self.main / ".git/HEAD", "ref")  # настоящий репозиторий делает только Ship.setUp
        self.env = dict(os.environ, HOME=str(self.home), NVKV_DEV_ROOT=str(self.root), NVKV_DEV_PROJECTS=str(self.proj),
                        NVKV_DEV_ONEBUILD=str(t / "stubs/onebuild"), NVKV_DEV_SHIP=str(t / "stubs/nvkv-ship"),
                        NVKV_DEV_NVKV=str(t / "stubs/nvkv"), NVKV_REAL_CODESIGN=str(t / "stubs/codesign"),
                        PATH=str(t / "stubs") + os.pathsep + os.environ["PATH"], STUB_LOG=str(self.log),
                        STUB_PANES=str(self.panes), STUB_PANES_AFTER="1,2", STUB_CARGO_RC="0")
        self.env.pop("NVKV_SIGN_ID", None)

    def tearDown(self):
        self.tmp.cleanup()

    def run_dev(self, *args, cwd=None, env=None):
        return subprocess.run([str(DEV), *args], capture_output=True, text=True, cwd=cwd or self.t, env=env or self.env)

    def calls(self):
        return self.log.read_text() if self.log.exists() else ""

    def copy(self, name="x"):
        r = self.run_dev("clone", name)
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        return self.clones / ("tty7-" + name)


class CloneDiff(Base):
    def test_clone_skips_target_and_makes_base(self):
        c = self.copy()
        self.assertTrue((c / "src/a.rs").is_file())
        self.assertTrue((c / ".git").exists())
        self.assertFalse((c / "target.noindex").exists())
        base = self.bases / "x"
        self.assertTrue((base / "src/a.rs").is_file())
        self.assertFalse((self.proj / "tty7-x").exists())  # вне Documents: проект не тронут
        self.assertFalse((base / ".git").exists())
        self.assertNotEqual(self.run_dev("clone", "x").returncode, 0)

    def test_diff_lists_changes_and_patch_applies(self):
        c = self.copy()
        put(c / "src/a.rs", "ONE\ntwo\nthree\nfour\nfive\nsix\nseven\n")
        put(c / "src/new.rs", "n\n")
        (c / "src/b.rs").unlink()
        out = self.t / "d.patch"
        r = self.run_dev("diff", "x", "-o", str(out))
        self.assertEqual(r.returncode, 0, r.stderr)
        for f in ("src/a.rs", "src/new.rs", "src/b.rs"):
            self.assertIn(f, r.stdout)
        ok, e = dev.patch_ok(out, self.bases / "x", reverse=False)
        self.assertTrue(ok, e)
        ok, e = dev.patch_ok(out, c, reverse=True)
        self.assertTrue(ok, e)

    def test_old_copy_in_projects_is_found_by_name(self):
        old = self.proj / "tty7-old"
        base = self.root / "backups/dev/old/base"
        shutil.copytree(self.main, old)
        shutil.copytree(self.main, base)
        put(old / "src/new.rs", "n\n")
        r = self.run_dev("diff", "old", "-o", str(self.t / "o.patch"))
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("src/new.rs", r.stdout)
        self.assertNotEqual(self.run_dev("clone", "old").returncode, 0)  # имя занято и в старом месте
        self.assertEqual(self.run_dev("diff", cwd=old / "src", env=self.env).returncode, 0)

    def test_name_from_cwd(self):
        c = self.copy()
        put(c / "src/a.rs", "ONE\n")
        r = self.run_dev("diff", cwd=c / "src")
        self.assertIn("1 файл", r.stdout)


class Cargo(Base):
    def test_check_uses_shared_target_and_lock(self):
        c = self.copy()
        r = self.run_dev("check", "x")
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        log = self.calls()
        self.assertIn("onebuild ", log)
        self.assertIn("cargo check --offline --bin tty7-app [target=" + str(self.root / "cargo-target.noindex"), log)
        self.assertIn("cwd=" + str(c.resolve()), log)
        self.assertIn("check:", r.stdout)
        self.assertTrue((self.root / "backups/dev/timings.tsv").is_file())

    def test_test_is_release_with_filter_and_fast_flag(self):
        self.copy()
        self.run_dev("test", "x", "theme::")
        self.assertIn("cargo test --release --offline --bin tty7-app theme::", self.calls())
        self.run_dev("test", "x", "--fast", "theme::")
        self.assertIn("cargo test --profile fast", self.calls())
        self.assertIn('profile.fast.lto="off"', self.calls())

    def test_build_collects_binaries_per_copy(self):
        self.copy("a")
        self.copy("b")
        self.assertEqual(self.run_dev("build", "a").returncode, 0)
        self.assertEqual(self.run_dev("build", "b").returncode, 0)
        for n in "ab":
            self.assertEqual((self.root / "builds" / n / "tty7-app").read_text(), "app\n")
        self.assertIn("build --profile fast", self.calls())
        self.assertIn("-p tty7 -p tty7-cli", self.calls())

    def test_failed_cargo_returns_code_and_collects_nothing(self):
        self.copy()
        env = dict(self.env, STUB_CARGO_RC="101")
        r = self.run_dev("build", "x", env=env)
        self.assertEqual(r.returncode, 101)
        self.assertFalse((self.root / "builds/x").exists())

    def test_watchdog_reports_hang_but_does_not_kill(self):
        self.copy()
        put(self.t / "stubs/cargo", '#!/bin/sh\nsleep 5\necho done >> "$STUB_LOG"\n', stat.S_IRWXU)
        r = self.run_dev("check", "x", env=dict(self.env, NVKV_DEV_IDLE="2"))
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        self.assertIn("похоже, завис на чтении (iCloud?)", r.stdout)
        self.assertIn("done", self.calls())  # дождались конца, процесс не убит

    def test_missing_copy(self):
        r = self.run_dev("check", "nope")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("clone nope", r.stderr)


class Merge(Base):
    def merged(self, *names, extra=()):
        return self.run_dev("merge", *extra, *names)

    def test_take_merge_add_delete(self):
        c = self.copy()
        put(c / "src/a.rs", "ONE\ntwo\nthree\nfour\nfive\nsix\nseven\n")      # копия правит первую строку
        put(self.main / "src/a.rs", "one\ntwo\nthree\nfour\nfive\nsix\nSEVEN\n")  # tty7 правит последнюю: сливается
        put(c / "src/new.rs", "n\n")
        (c / "src/b.rs").unlink()
        r = self.merged("x")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual((self.main / "src/a.rs").read_text(), "ONE\ntwo\nthree\nfour\nfive\nsix\nSEVEN\n")
        self.assertEqual((self.main / "src/new.rs").read_text(), "n\n")
        self.assertFalse((self.main / "src/b.rs").exists())
        self.assertIn("слито: 1", r.stdout)
        prev = list((self.root / "backups/dev/merge").glob("*/prev/src/a.rs"))
        self.assertEqual(prev[0].read_text(), "one\ntwo\nthree\nfour\nfive\nsix\nSEVEN\n")  # прежняя версия tty7 сохранена

    def test_conflict_is_reported_and_not_written(self):
        c = self.copy()
        put(c / "src/a.rs", "COPY\ntwo\nthree\nfour\nfive\nsix\nseven\n")
        put(self.main / "src/a.rs", "MAIN\ntwo\nthree\nfour\nfive\nsix\nseven\n")
        r = self.merged("x")
        self.assertEqual(r.returncode, 3)
        self.assertIn("src/a.rs", r.stdout)
        self.assertEqual((self.main / "src/a.rs").read_text().split("\n")[0], "MAIN")
        marked = list((self.root / "backups/dev/merge").glob("*/conflicts/x/src/a.rs"))[0].read_text()
        self.assertIn("<<<<<<<", marked)

    def test_dry_run_changes_nothing(self):
        c = self.copy()
        put(c / "src/new.rs", "n\n")
        r = self.merged("x", extra=("-n",))
        self.assertIn("взято: 1", r.stdout)
        self.assertFalse((self.main / "src/new.rs").exists())

    def test_two_copies_in_a_row_and_repeat(self):
        a, b = self.copy("a"), self.copy("b")
        put(a / "src/a.rs", "ONE\ntwo\nthree\nfour\nfive\nsix\nseven\n")
        put(b / "src/a.rs", "one\ntwo\nthree\nfour\nfive\nsix\nSEVEN\n")
        r = self.merged("a", "b")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertEqual((self.main / "src/a.rs").read_text(), "ONE\ntwo\nthree\nfour\nfive\nsix\nSEVEN\n")
        again = self.merged("a", "b")
        self.assertIn("уже есть: 1", again.stdout)

    def test_drop_needs_merge_then_trashes_and_keeps_patch(self):
        c = self.copy()
        put(c / "src/new.rs", "n\n")
        r = self.run_dev("drop", "x", "--yes")
        self.assertEqual(r.returncode, 2, r.stdout + r.stderr)
        self.assertTrue(c.exists())
        self.assertEqual(self.merged("x").returncode, 0)
        self.assertEqual(self.run_dev("drop", "x").returncode, 1)  # без --yes ничего не убрано
        self.assertTrue(c.exists())
        r = self.run_dev("drop", "x", "--yes")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertFalse(c.exists())
        self.assertTrue(list((self.home / ".Trash").glob("tty7-x-*")))
        patch = list((self.root / "backups/dev/x").glob("final-*.patch"))
        self.assertTrue(patch and "src/new.rs" in patch[0].read_text())
        self.assertTrue((self.bases / "x").is_dir())


class Ship(Base):
    def setUp(self):
        super().setUp()
        git = ["git", "-c", "user.name=t", "-c", "user.email=t@t", "-C", str(self.main)]
        subprocess.run(["rm", "-rf", str(self.main / ".git")])
        subprocess.run([*git, "init", "-q"], check=True)
        subprocess.run([*git, "add", "Cargo.toml", "src"], check=True)
        subprocess.run([*git, "commit", "-qm", "init"], check=True)
        put(self.main / "src/a.rs", "CHANGED\n")  # правка после HEAD: попадёт в патч отката

    def test_ship_passes_main_as_ship_repo(self):
        other = self.t / "elsewhere/build"
        shutil.copytree(self.main, other, ignore=shutil.ignore_patterns(".git"))
        r = self.run_dev("ship", "--dry-run", env=dict(self.env, NVKV_DEV_MAIN=str(other)))
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn(f"[repo={other}]", self.calls())
        self.assertIn("нет .git", r.stdout)  # у рабочей копии без .git патч отката пуст, а не падение

    def test_dry_run_makes_and_checks_patch_without_building(self):
        r = self.run_dev("ship", "--dry-run")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("git apply -R --check (аналог patch -R --dry-run): ok", r.stdout)
        self.assertIn("src/a.rs", r.stdout)
        self.assertIn("ship --dry-run", self.calls())
        self.assertNotIn("cargo build", self.calls())
        patch = next((self.root / "backups/dev/ship").glob("*/rollback.patch"))
        ok, _ = dev.patch_ok(patch, self.main, reverse=True)
        self.assertTrue(ok)

    def test_full_ship_builds_under_lock_checks_panes_and_moves_baseline(self):
        r = self.run_dev("ship", "--note", "проба", "--wait", "3")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        log = self.calls()
        self.assertLess(log.index("onebuild cargo build --release --offline"), log.index("ship --yes --note проба"))
        self.assertIn("ok: демон жив", r.stdout)
        self.assertTrue((self.root / "backups/dev/ship/last-src/src/a.rs").is_file())
        r2 = self.run_dev("ship", "--dry-run")  # без правок: патч пустой, базой стал снимок первой установки
        self.assertIn("файлов 0", r2.stdout)

    def test_pane_count_change_fails_with_rollback_hint(self):
        env = dict(self.env, STUB_PANES_AFTER="1")
        r = self.run_dev("ship", "--wait", "3", env=env)
        self.assertEqual(r.returncode, 4)
        self.assertIn("nvkv-ship --rollback --yes", r.stderr)
        self.assertIn("панелей 1 (было 2)", r.stdout)

    def test_build_failure_stops_before_install(self):
        env = dict(self.env, STUB_CARGO_RC="101")
        r = self.run_dev("ship", env=env)
        self.assertEqual(r.returncode, 101)
        self.assertNotIn("ship --yes", self.calls())

    def test_signing_identity_replaces_adhoc(self):
        put(self.root / ".sign-id", "nvkv local signing\n")
        r = self.run_dev("ship", "--wait", "3")
        self.assertEqual(r.returncode, 0, r.stdout + r.stderr)
        self.assertIn("realcodesign --force --sign nvkv local signing /x/y", self.calls())

    def test_adhoc_without_identity(self):
        self.run_dev("ship", "--wait", "3")
        self.assertNotIn("nvkv local signing", self.calls())


class Main(Base):
    def test_main_file_and_env(self):
        put(self.cache / "main", str(self.t / "viafile") + "\n")
        code = "import importlib.machinery as m; mod = m.SourceFileLoader('d', %r).load_module(); print(mod.MAIN)" % str(DEV)
        run = lambda env: subprocess.run(["python3", "-c", code], capture_output=True, text=True, env=env).stdout.strip()
        self.assertEqual(run(self.env), str(self.t / "viafile"))
        self.assertEqual(run(dict(self.env, NVKV_DEV_MAIN="/x/y")), "/x/y")
        (self.cache / "main").unlink()
        self.assertEqual(run(self.env), str(self.proj / "tty7"))


class ICloud(unittest.TestCase):
    """Флаг dataless поставить нельзя без iCloud, поэтому lstat подменён."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.d = Path(self.tmp.name)
        for p in ("src/a.rs", "src/b.rs", "target/x/big", "target.noindex/y"):
            put(self.d / p, "x")
        self.flag = {str(self.d / p) for p in ("src/a.rs", "target/x/big", "target.noindex/y")}
        self.stub = self.d / "bin"
        put(self.stub / "brctl", '#!/bin/sh\necho "$@" >> "$STUB_LOG"\n', stat.S_IRWXU)
        self.log = self.d / "brctl.log"
        os.environ["STUB_LOG"], self.path = str(self.log), os.environ["PATH"]
        os.environ["PATH"] = str(self.stub) + os.pathsep + self.path

    def tearDown(self):
        os.environ["PATH"] = self.path
        self.tmp.cleanup()

    def st(self, cleared_by_brctl):
        def lstat(p):
            gone = cleared_by_brctl and self.log.exists()
            return type("S", (), {"st_flags": dev.DATALESS if p in self.flag and not gone else 0})
        return lstat

    def test_finds_dataless_and_skips_target(self):
        self.assertEqual(dev.dataless_files(self.d, lstat=self.st(False)), [str(self.d / "src/a.rs")])
        self.assertEqual(len(dev.dataless_files(self.d, skip_target=False, lstat=self.st(False))), 3)

    def test_clean_tree_does_not_call_brctl(self):
        dev.ensure_local(self.d / "src", lstat=lambda p: type("S", (), {"st_flags": 0}))
        self.assertFalse(self.log.exists())

    def test_download_helps(self):
        dev.ensure_local(self.d, limit=5, poll=0.1, lstat=self.st(True))
        self.assertIn("src/a.rs", self.log.read_text())

    def test_not_downloaded_exits_5_with_message(self):
        import io, contextlib
        err = io.StringIO()
        with contextlib.redirect_stderr(err), self.assertRaises(SystemExit) as cm:
            dev.ensure_local(self.d, limit=1, poll=0.1, lstat=self.st(False))
        self.assertEqual(cm.exception.code, 5)
        self.assertIn("1 файлов выгружены в iCloud, чтение зависнет", err.getvalue())

    def test_trash_refuses_dataless(self):
        trash = self.d / "trash"
        trash.mkdir()
        tree = self.d / "src"
        real = dev.dataless_files
        dev.dataless_files = lambda p, skip_target=True, lstat=os.lstat: real(p, skip_target, self.st(False))
        try:
            self.assertFalse(dev.to_trash(tree, trash))
        finally:
            dev.dataless_files = real
        self.assertTrue(tree.exists())
        self.assertTrue(dev.to_trash(self.d / "target.noindex", trash))
        self.assertFalse((self.d / "target.noindex").exists())


class Pure(unittest.TestCase):
    def test_idle_fires_once_after_limit_and_rearms(self):
        i = dev.Idle(90)
        self.assertFalse(i.step(0, 10.0))
        self.assertFalse(i.step(60, 10.0))
        self.assertTrue(i.step(95, 10.01))
        self.assertFalse(i.step(120, 10.01))   # второй раз не шумит
        self.assertFalse(i.step(130, 25.0))    # ожил
        self.assertTrue(i.step(230, 25.0))     # снова встал

    def test_cpu_secs(self):
        self.assertEqual(dev.cpu_secs("0:01.50"), 1.5)
        self.assertEqual(dev.cpu_secs("1:02:03"), 3723)
        self.assertEqual(dev.cpu_secs("2-00:00:10"), 2 * 86400 + 10)

    def test_fake_usage_and_env_parse(self):
        u = dev.fake_usage(1000)
        self.assertEqual((u["five_hour"]["pct"], u["five_hour"]["reset"] > 1000, len(u["context"])), (34, True, 1))
        self.assertEqual(dev.parse_envs(["A=1", "B=x=y"]), {"A": "1", "B": "x=y"})
        with self.assertRaises(SystemExit):
            dev.parse_envs(["bad"])

    def test_frames_without_key_and_new_flags_parse(self):
        r = subprocess.run([str(DEV), "frames", "--help"], capture_output=True, text=True)
        for f in ("--sidebar", "--usage", "--env", "--key"):
            self.assertIn(f, r.stdout)
        self.assertNotIn("required", r.stderr)

    def test_parse_key(self):
        self.assertEqual(dev.parse_key("alt-cmd-2"), (["option", "cmd"], "2"))
        self.assertEqual(dev.parse_key("escape"), ([], "escape"))
        self.assertEqual(dev.parse_key("ctrl+shift+t"), (["ctrl", "shift"], "t"))

    def test_png_roundtrip_and_ribbon(self):
        with tempfile.TemporaryDirectory() as d:
            files = []
            for i, col in enumerate((10, 120, 240)):
                rows = [bytearray([col, 255 - col, 7] * 16) for _ in range(8)]
                dev.write_png(f"{d}/{i}.png", 16, 8, rows)
                files.append(f"{d}/{i}.png")
            w, h, rows = dev.read_png(files[1])
            self.assertEqual((w, h, bytes(rows[3][:3])), (16, 8, bytes([120, 135, 7])))
            dev.ribbon(files, f"{d}/r.png", cols=2, thumb=16)
            w, h, rows = dev.read_png(f"{d}/r.png")
            self.assertEqual((w, h), (2 * 16 + 3 * 6, 2 * 8 + 3 * 6))
            self.assertEqual(bytes(rows[6][6 * 3:6 * 3 + 3]), bytes([10, 245, 7]))  # первый кадр на своём месте


if __name__ == "__main__":
    unittest.main()
