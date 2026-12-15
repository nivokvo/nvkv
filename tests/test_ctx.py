#!/usr/bin/env python3
import os as _os, sys as _sys
_sys.path.insert(0, _os.path.dirname(_os.path.abspath(__file__)))
from kit import KIT
"""Тест ctx-proxy (правка контекста моделью) и проверки ctx. python3 test_ctx.py"""
import importlib.machinery, importlib.util, json, os, tempfile, unittest

ROOT = tempfile.mkdtemp()
os.environ["FREE_CTX_ROOT"] = ROOT


def load(name, path):
    loader = importlib.machinery.SourceFileLoader(name, os.path.expanduser(path))
    spec = importlib.util.spec_from_loader(name, loader)
    assert spec
    m = importlib.util.module_from_spec(spec)
    loader.exec_module(m)
    return m


P = load("ctxproxy", str(KIT / "ctx-proxy"))
C = load("ctxcli", str(KIT / "ctx"))
U = lambda t: {"role": "user", "content": t}
A = lambda i, cmd: {"role": "assistant", "content": [{"type": "tool_use", "id": i, "name": "Bash", "input": {"command": cmd}}]}
R = lambda i, out: {"role": "user", "content": [{"type": "tool_result", "tool_use_id": i, "content": out}]}


class T(unittest.TestCase):
    def setUp(self):
        P.SESS.clear()
        self.sid = "s" + str(id(self))

    def step(self, msgs):
        out, keys, note, edited = P.plan(self.sid, msgs)
        P.commit(self.sid, keys, out)
        return out, note, edited

    def test_tail_appended_and_edit_used(self):
        m = [U("go"), A("t1", "seq 9"), R("t1", "1\n" * 5000)]
        out, _, _ = self.step(m)
        self.assertEqual(out, m)
        f = P.path(self.sid)
        e = json.load(open(f))
        e[2]["content"][0]["content"] = "short"
        json.dump(e, open(f, "w"))
        m2 = m + [A("t2", "echo"), R("t2", "x")]
        arch = os.path.expanduser("~/.local/state/ctx-archive/" + self.sid[:8])
        n0 = len(os.listdir(arch)) if os.path.isdir(arch) else 0
        out, note, edited = self.step(m2)
        self.assertTrue(edited)
        # 11.12 как Freehand: подтверждение правки и архив старого вне файла контекста
        self.assertIn("loaded your edited context file (3 -> 3 messages; the 2 messages of the current turn", note)
        self.assertEqual(len(os.listdir(arch)), n0 + 1)
        self.assertEqual(out[2]["content"][0]["content"], "short")
        self.assertEqual(out[3:], m2[3:])
        out, _, edited = self.step(m2 + [A("t3", "ls"), R("t3", "y")])  # правка держится дальше
        self.assertFalse(edited)
        self.assertEqual(out[2]["content"][0]["content"], "short")

    def test_string_vs_list_and_cache_control_no_reset(self):
        m = [U("go"), A("t1", "a"), R("t1", "1")]
        self.step(m)
        f = P.path(self.sid)
        e = json.load(open(f)); e[2]["content"][0]["content"] = "edited"; json.dump(e, open(f, "w"))
        m2 = [{"role": "user", "content": [{"type": "text", "text": "go", "cache_control": {"type": "ephemeral"}}]}] + m[1:] + [A("t2", "b"), R("t2", "2")]
        out, _, _ = self.step(m2)
        self.assertEqual(out[2]["content"][0]["content"], "edited")

    def test_resume_skeleton_match(self):
        m = [U("go"), A("t1", "seq"), R("t1", "BIG" * 1000)]
        self.step(m)
        f = P.path(self.sid)
        e = json.load(open(f)); e[2]["content"][0]["content"] = "cut"; json.dump(e, open(f, "w"))
        self.step(m + [A("t2", "x"), R("t2", "1")])
        P.SESS.clear()  # новый процесс после --resume, большой вывод Claude Code хранит иначе
        m3 = [U("go"), A("t1", "seq"), R("t1", "Output saved to file"), A("t2", "x"), R("t2", "1"), U("next")]
        out, _, _ = self.step(m3)
        self.assertEqual(out[2]["content"][0]["content"], "cut")
        self.assertEqual(out[-1], U("next"))

    def test_divergence_resets(self):
        self.step([U("go"), A("t1", "a"), R("t1", "1")])
        out, _, _ = self.step([U("other task"), A("t9", "b"), R("t9", "2")])
        self.assertEqual(out[0], U("other task"))

    def test_side_request_does_not_steal_state(self):
        m = [U("go"), A("t1", "a"), R("t1", "1")]
        self.step(m)
        f = P.path(self.sid)
        e = json.load(open(f)); e[2]["content"][0]["content"] = "edited"; json.dump(e, open(f, "w"))
        self.step([U("side: title?")])  # боковой разовый запрос
        self.assertEqual(json.load(open(f))[2]["content"][0]["content"], "edited")
        out, _, edited = self.step(m + [A("t2", "b"), R("t2", "2")])
        self.assertTrue(edited)
        self.assertEqual(out[2]["content"][0]["content"], "edited")

    def test_new_conversation_after_clear_takes_over(self):
        self.step([U("go"), A("t1", "a"), R("t1", "1")])
        self.step([U("new")])
        out, _, _ = self.step([U("new"), A("t5", "x"), R("t5", "y")])
        self.assertEqual(json.load(open(P.path(self.sid)))[0], U("new"))

    def test_bad_edit_ignored_with_note(self):
        m = [U("go"), A("t1", "a"), R("t1", "1")]
        self.step(m)
        open(P.path(self.sid), "w").write("{broken")
        out, note, edited = self.step(m + [A("t2", "b"), R("t2", "2")])
        self.assertIn("ignored", note)
        self.assertEqual(len(out), 5)

    def test_ctx_check(self):
        ok = [U("go"), A("t1", "a"), R("t1", "1"), A("t2", "b"), R("t2", "2")]
        self.assertIsNone(C.check(ok))
        self.assertIsNotNone(C.check([U("go"), R("t1", "1"), A("t2", "b"), R("t2", "2")]))
        self.assertIsNotNone(C.check([U("go"), A("t1", "a"), A("t2", "b"), R("t2", "2")]))
        S = {"role": "system", "content": "env"}
        self.assertIsNone(C.check([U("go"), S, A("t1", "a"), R("t1", "1")]))
        self.assertIsNotNone(C.check([U("go"), S, R("t1", "1")]))

    def test_sum_moves_directive_before_range(self):
        import subprocess
        D = {"role": "system", "content": [{"type": "text", "text": "MCP instr"}], "output_config": {"effort": "high"}}
        Mt = {"role": "system", "content": [{"type": "text", "text": "hook additional context: [harness] turn 9"}]}
        msgs = [U("go"), A("t0", "z"), R("t0", "0"), D, A("t1", "a"), R("t1", "1"), Mt, A("t2", "b"), R("t2", "2"), Mt, A("t3", "c"), R("t3", "3")]
        f = os.path.join(ROOT, "sum.json"); json.dump(msgs, open(f, "w"))
        r = subprocess.run([str(KIT / "ctx"), "sum", "4-8", "done"], env=dict(os.environ, FREE_CONTEXT=f), capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        out = json.load(open(f))
        self.assertIsNone(C.check(out))
        self.assertIn("done", out[2]["content"][-1]["text"])
        d = [m for m in out if m.get("output_config")]
        self.assertEqual(len(d), 1)
        self.assertIn("MCP instr", json.dumps(d[0]["content"]))
        self.assertEqual(out[out.index(d[0]) + 1]["content"][0]["id"], "t3")

    def test_sum_refuses_current_task_1211(self):
        import subprocess
        msgs = [U("go"), A("t1", "a"), R("t1", "1"), A("t2", "b"),
                {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "t2", "content": "2"}, {"type": "text", "text": "настрой планшет"}]},
                A("t3", "c"), R("t3", "3"), A("t4", "d"), R("t4", "4")]
        f = os.path.join(ROOT, "cur.json"); json.dump(msgs, open(f, "w"))
        run = lambda *a: subprocess.run([str(KIT / "ctx"), "sum", *a], env=dict(os.environ, FREE_CONTEXT=f), capture_output=True, text=True)
        r = run("1-6", "old stuff")
        self.assertNotEqual(r.returncode, 0)
        self.assertIn("текущая задача", r.stderr)
        self.assertEqual(json.load(open(f)), msgs)
        self.assertEqual(run("1-2", "old stuff").returncode, 0)
        json.dump(msgs, open(f, "w"))
        self.assertEqual(run("1-6", "x", "--force").returncode, 0)

    def test_image_counted_flat_1211(self):
        img = {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "A" * 400000}}
        m = {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "t", "content": [img]}]}
        self.assertLess(C.tok(m), 3000)
        self.assertLess(C.tok({"role": "user", "content": [img, {"type": "text", "text": "hi"}]}), 3000)

    @unittest.skip("nudge is off by design: FREE_NUDGE is unset (see docs/TESTING.md)")
    def test_nudge_stops_before_current_task_1211(self):
        import io, sys
        sys.stdin, old_in = io.StringIO(""), sys.stdin  # free-meter при загрузке читает stdin (это хук)
        try:
            F = load("fm", str(KIT / "free-meter"))
        finally:
            sys.stdin = old_in
        big = "x" * 30000
        msgs = [U("go")]
        for k in range(30):
            msgs += [A(f"t{k}", "c"), R(f"t{k}", big)]
        g = 41
        msgs[g] = {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "t20", "content": big}, {"type": "text", "text": "новая задача"}]}
        sid = "nudge1211"; json.dump(msgs, open(os.path.join(ROOT, sid + ".json"), "w"))
        F.CTX_ROOT = ROOT
        out = F.nudge(sid, {"ctx": 200000, "turns": 100})
        import re
        a, b = map(int, re.search(r"messages (\d+)-(\d+)", out).groups())
        self.assertLess(b, g)

    def test_sum_drop_keep_lost_paths_1212(self):
        """строка 11 мемо: пути из убранных вызовов, которых нет в остатке, дописываются в выжимку / пометку"""
        import subprocess, tempfile
        base = [U("задача про /Users/x/keep.txt"), A("a", "sed -i '' s/a/b/ /Users/x/proj/src/main.rs; cat /Users/x/keep.txt"), R("a", "ok"),
                A("b", "cat /Users/x/proj/src/main.rs /tmp/log.txt"), R("b", "ok"), {"role": "assistant", "content": [{"type": "text", "text": "готово"}]},
                U("ещё")]
        for cmd in (["sum", "1-4", "правка в /tmp/log.txt"], ["drop", "1-4"]):
            f = tempfile.mktemp(suffix=".json"); json.dump(base, open(f, "w"))
            r = subprocess.run([str(KIT / "ctx"), *cmd], env=dict(os.environ, FREE_CONTEXT=f), capture_output=True, text=True)
            self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
            t = json.dumps(json.load(open(f)), ensure_ascii=False)
            self.assertIn("/Users/x/proj/src/main.rs", t)
            self.assertEqual(t.count("/Users/x/keep.txt"), 1)
            if cmd[0] == "sum":
                self.assertEqual(t.count("/tmp/log.txt"), 1)

    def test_tidy_drops_stale_meter_lines(self):
        S = {"role": "system", "content": "PostToolUse:Bash hook additional context: [harness] turn 3"}
        msgs = C.tidy([U("go"), S, R("t1", "1")])
        self.assertEqual(msgs, [U("go"), R("t1", "1")])
        keep = {"role": "system", "content": "env"}
        self.assertEqual(len(C.tidy([U("go"), keep, A("t1", "a")])), 3)

    def test_restart_uses_own_copy_not_broken_file(self):
        m = [U("go"), A("t1", "a"), R("t1", "1")]
        self.step(m)
        open(P.path(self.sid), "w").write("[]")
        P.SESS.clear()
        s = P.load_state(self.sid)
        self.assertEqual(s["hist"][0][1], m)

    def test_cache_mark_on_last_block(self):
        orig = [{"role": "user", "content": [{"type": "text", "text": "go", "cache_control": {"type": "ephemeral", "ttl": "1h"}}]}]
        out = P.with_cache([U("go")], orig)
        self.assertEqual(out[-1]["content"][-1]["cache_control"]["ttl"], "1h")


CTX = os.environ.get("CTX") or str(KIT / "ctx")


class PathsStash1212(unittest.TestCase):
    """строка 11: путь, мелькнувший только в выводе команды, после sum находится через ctx paths"""
    def test_paths_from_output(self):
        import subprocess, tempfile
        d = tempfile.mkdtemp(); f = os.path.join(d, "c.json")
        msgs = [{"role": "user", "content": "задача"},
                {"role": "assistant", "content": [{"type": "tool_use", "id": "a", "name": "Bash", "input": {"command": "ls ~/bin"}}]},
                {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "a", "content": "/Users/x/bin/some-script\n/Users/x/bin/other"}]},
                {"role": "assistant", "content": [{"type": "text", "text": "готово"}]},
                {"role": "user", "content": "ещё"},
                {"role": "assistant", "content": [{"type": "text", "text": "делаю"}]},
                {"role": "user", "content": "и ещё"}]
        json.dump(msgs, open(f, "w"))
        env = dict(os.environ, FREE_CONTEXT=f, HOME=d)
        r = subprocess.run([CTX, "sum", "1-2", "смотрел bin"], env=env, capture_output=True, text=True)
        self.assertEqual(r.returncode, 0, r.stderr + r.stdout)
        out = subprocess.run([CTX, "paths", "some-script"], env=env, capture_output=True, text=True).stdout
        self.assertEqual(out.strip(), "/Users/x/bin/some-script")
        self.assertIn("ctx paths", json.dumps(json.load(open(f)), ensure_ascii=False))

if __name__ == "__main__":
    unittest.main()



def test_lost_paths_files_first_no_noise():
    """13.12: при большой выжимке файл, с которым работали, не отрезается частыми папками и шумом."""
    import importlib.util, importlib.machinery
    ld = importlib.machinery.SourceFileLoader("ctxmod", str(KIT / "ctx"))
    spec = importlib.util.spec_from_loader("ctxmod", ld); m = importlib.util.module_from_spec(spec); ld.exec_module(m)
    gone = []
    for k in range(60):  # 60 папок, каждая трижды
        gone += [{"role": "assistant", "content": [{"type": "tool_use", "id": f"a{k}{r}", "name": "Bash",
                  "input": {"command": f"ls /Users/me/dir{k}"}}]} for r in range(3)]
    gone += [{"role": "assistant", "content": [{"type": "tool_use", "id": "n", "name": "Bash",
              "input": {"command": "cat /private/tmp/claude-502/x/tasks/abc.output /var/folders/bk/T/x.py"}}]}]
    gone += [{"role": "assistant", "content": [{"type": "tool_use", "id": f"f{r}", "name": "Bash",
              "input": {"command": "sed -n 1p /Users/svc/agentd.py"}}]} for r in range(2)]
    lost = m.lost_paths(gone, [])
    assert lost[0] == "/Users/svc/agentd.py"
    assert not any("tasks/" in x or "/var/folders/" in x for x in lost)
