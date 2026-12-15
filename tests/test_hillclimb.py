import os as _os, sys as _sys
_sys.path.insert(0, _os.path.dirname(_os.path.abspath(__file__)))
from kit import KIT
import json, os, subprocess, tempfile, unittest

BIN = str(KIT / "hillclimb")


class T(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.state = os.path.join(self.tmp.name, "state")
        self.work = os.path.join(self.tmp.name, "work")
        os.mkdir(self.work)
        self.env = dict(os.environ, HILLCLIMB_STATE=self.state)

    def tearDown(self):
        self.tmp.cleanup()

    def hc(self, *args):
        return subprocess.run([BIN, *args], capture_output=True, text=True, env=self.env)

    def getval(self):
        with open(os.path.join(self.work, "val")) as f:
            return f.read().strip()

    def put(self, p, v):
        with open(p, "w") as f:
            f.write(v)

    def setval(self, v):
        with open(os.path.join(self.work, "val"), "w") as f:
            f.write(str(v) + "\n")

    def start(self, goal="max", v=1, **kw):
        self.setval(v)
        args = ["start", "L", "--metric", "cat val", "--goal", goal, "--cwd", self.work]
        for k, val in kw.items():
            args += ["--" + k.replace("_", "-"), str(val)]
        r = self.hc(*args)
        self.assertEqual(r.returncode, 0, r.stderr)
        return r

    def try_(self, v, *extra):
        self.setval(v)
        return self.hc("try", "L", *extra)

    def test_start_prints_base(self):
        self.assertIn("база 1", self.start().stdout)

    def test_improve_max(self):
        self.start()
        r = self.try_(5)
        self.assertEqual(r.returncode, 0)
        self.assertIn("метрика 5 (лучшая 5), без улучшения 0/3", r.stdout)
        self.assertIn("ПРОДОЛЖАЙ", r.stdout)

    def test_worse_and_equal_max(self):
        self.start()
        self.assertIn("без улучшения 1/3", self.try_(0).stdout)
        self.assertIn("без улучшения 2/3", self.try_(1).stdout)

    def test_min(self):
        self.start("min", 10)
        self.assertIn("лучшая 4), без улучшения 0/3", self.try_(4).stdout)
        self.assertIn("лучшая 4), без улучшения 1/3", self.try_(7).stdout)

    def test_patience_stop(self):
        self.start(patience=2)
        self.assertEqual(self.try_(0).returncode, 0)
        r = self.try_(0)
        self.assertEqual(r.returncode, 3)
        self.assertIn("СТОП: patience", r.stdout)
        self.assertEqual(self.try_(9).returncode, 3)  # stopped stays stopped

    def test_improvement_resets_patience(self):
        self.start(patience=2)
        self.try_(0)
        self.try_(5)
        self.assertEqual(self.try_(0).returncode, 0)

    def test_budget_stop(self):
        self.start(budget_tokens=100)
        self.assertEqual(self.try_(2, "--tokens", "60").returncode, 0)
        r = self.try_(3, "--tokens", "40")
        self.assertEqual(r.returncode, 3)
        self.assertIn("СТОП: бюджет", r.stdout)
        self.assertIn("100/100", r.stdout)

    def test_max_iters_stop(self):
        self.start(max_iters=2)
        self.assertEqual(self.try_(2).returncode, 0)
        r = self.try_(3)
        self.assertEqual(r.returncode, 3)
        self.assertIn("СТОП: max-iters", r.stdout)

    def test_broken_metric(self):
        self.start()
        r = self.try_("not a number")
        self.assertEqual(r.returncode, 0)
        self.assertIn("метрика ошибка (лучшая 1), без улучшения 1/3", r.stdout)
        r = self.try_("oops")
        self.assertEqual(r.returncode, 3)
        self.assertIn("ошибкой 2 раза подряд", r.stdout)

    def test_broken_metric_streak_resets(self):
        self.start(patience=10)
        self.try_("x")
        self.try_(0)
        self.assertEqual(self.try_("x").returncode, 0)

    def test_baseline_failure(self):
        self.setval("abc")
        r = self.hc("start", "L", "--metric", "cat val", "--goal", "max", "--cwd", self.work)
        self.assertEqual(r.returncode, 1)

    def test_status_json(self):
        self.start()
        self.try_(3, "--note", "first")
        s = json.loads(self.hc("status", "L", "--json").stdout)
        self.assertEqual(s["best"], 3)
        self.assertEqual(s["history"][0]["note"], "first")
        self.assertIn("first", self.hc("status", "L").stdout)

    def test_git_commit_best_and_rollback(self):
        def g(*a):
            return subprocess.run(["git", *a], cwd=self.work, capture_output=True, text=True, check=True).stdout.strip()
        g("init", "-q")
        self.setval(1)
        g("add", "val")
        g("-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "init")
        h0 = g("rev-parse", "HEAD")
        self.start(v=1)
        self.try_(5)
        h1 = g("rev-parse", "HEAD")
        self.assertNotEqual(h0, h1)
        self.assertIn("hillclimb L: метрика 5", g("log", "-1", "--format=%s"))
        self.assertEqual(json.loads(self.hc("status", "L", "--json").stdout)["best_hash"], h1)
        self.try_(3)  # worse: rolled back to the best commit
        self.assertEqual(self.getval(), "5")
        self.assertEqual(g("rev-parse", "HEAD"), h1)
        self.assertEqual(g("status", "--porcelain"), "")
        stray = os.path.join(self.work, "stray.txt")  # untracked files are never touched
        open(stray, "w").close()
        self.try_(2)
        self.assertTrue(os.path.exists(stray))

    def test_no_changes_no_commit(self):
        # metric improves without file changes: nothing to commit, must not fail
        def g(*a):
            return subprocess.run(["git", *a], cwd=self.work, capture_output=True, text=True, check=True).stdout.strip()
        g("init", "-q")
        self.put(os.path.join(self.work, "f"), "x")
        g("add", "f")
        g("-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "init")
        c = os.path.join(self.tmp.name, "c")
        self.put(c, "1")
        self.assertEqual(self.hc("start", "L", "--metric", "cat " + c, "--goal", "max", "--cwd", self.work).returncode, 0)
        self.put(c, "2")
        r = self.hc("try", "L")
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertEqual(g("log", "--format=%s"), "init")


    def teach_env(self, cmd):
        self.env["HILLCLIMB_TEACHER_CMD"] = cmd
        self.env["HOME"] = self.tmp.name  # skill goes to a temp ~/.claude/skills

    def test_teacher_updates_strategy(self):
        self.teach_env("cat >/dev/null; printf '## Работает\\nx\\n'")
        self.start(teacher="haiku")
        r = self.try_(5)
        self.assertEqual(r.returncode, 0, r.stderr)
        self.assertIn("учитель: strategy.md обновлён", r.stdout)
        self.assertIn("## Работает", self.hc("strategy", "L").stdout)

    def test_teacher_failure_keeps_try(self):
        self.teach_env("cat >/dev/null; exit 1")
        self.start(teacher="haiku")
        r = self.try_(5)
        self.assertEqual(r.returncode, 0)
        self.assertIn("метрика 5 (лучшая 5)", r.stdout)
        self.assertIn("учитель: не вышло", r.stdout)

    def test_skill_written_no_overwrite_without_force(self):
        self.teach_env("cat >/dev/null; printf -- '---\\nname: hc-L\\ndescription: d\\n---\\nbody\\n'")
        self.start(teacher="haiku")
        self.try_(5)
        r = self.hc("skill", "L")
        self.assertEqual(r.returncode, 0, r.stderr)
        sk = os.path.join(self.tmp.name, ".claude", "skills", "hc-L", "SKILL.md")
        self.assertIn("description: d", open(sk).read())
        self.assertEqual(self.hc("skill", "L").returncode, 1)
        self.assertEqual(self.hc("skill", "L", "--force").returncode, 0)


if __name__ == "__main__":
    unittest.main()
