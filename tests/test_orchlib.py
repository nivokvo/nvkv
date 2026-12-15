import os as _os, sys as _sys
_sys.path.insert(0, _os.path.dirname(_os.path.abspath(__file__)))
from kit import KIT
"""Тесты ~/bin/orch-lib. Библиотека и источники расхода изолированы в временную папку (ORCH_LIB_STATE и др.)."""
import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

LIB = str(KIT / "orch-lib")


def nodes(*spec):
    """spec: (id, kind, model, [needs], chat)"""
    return {"mode": "manual", "nodes": [{"id": i, "kind": k, "title": i, "model": m, "needs": n, "status": "done", "chat": c,
                                         "goal": "g " + i, "icon": "", "effort": ""} for i, k, m, n, c in spec]}


LINEAR = nodes(("r1", "research", "sonnet", ["root"], ""), ("b1", "build", "deepseek", ["r1"], ""),
               ("v1", "review", "sonnet", ["b1"], ""), ("q1", "qa", "haiku", ["v1"], ""))
FLAT = nodes(("a", "build", "opus", ["root"], ""), ("b", "build", "opus", ["root"], ""))
TWO = nodes(("r1", "research", "sonnet", ["root"], ""), ("r2", "research", "haiku", ["root"], ""),
            ("b1", "build", "deepseek", ["r1", "r2"], ""))


class T(unittest.TestCase):
    def setUp(self):
        self.d = Path(tempfile.mkdtemp())
        self.env = dict(os.environ, ORCH_LIB_STATE=str(self.d / "lib"), SUBCHAT_STORE=str(self.d / "store"),
                        SUBCHAT_PI_DIR=str(self.d / "pi"), ORCH_LIB_CLAUDE=str(self.d / "claude"), ORCH_LIB_BAND=str(self.d / "band"))
        self.n = 0

    def run_lib(self, *a, code=0):
        r = subprocess.run([sys.executable, LIB, *a], env=self.env, capture_output=True, text=True)
        self.assertEqual(r.returncode == 0, code == 0, r.stdout + r.stderr)
        return r.stdout + r.stderr

    def graph(self, g):
        self.n += 1
        p = self.d / f"g{self.n}" / "graph.json"
        p.parent.mkdir()
        p.write_text(json.dumps(g))
        return str(p)

    def rec(self, g, verdict="ok", task="сделай утилиту на python", cls="code", *extra):
        out = self.run_lib("record", self.graph(g), "--task", task, "--cls", cls, "--verdict", verdict, *extra)
        i, c = out.split("\n")[0].split()
        return i, float(c), out

    def lib_lines(self):
        return (self.d / "lib/graphs.jsonl").read_text().splitlines()

    def test_record_and_form(self):
        i, c, out = self.rec(LINEAR)
        self.assertEqual(i, "g1")
        self.assertTrue(0 < c <= 100)
        self.assertIn("research(sonnet) → build(deepseek) → review(sonnet) → qa(haiku)", out)
        r = json.loads(self.lib_lines()[0])
        self.assertEqual((r["depth"], r["width"], r["n_nodes"]), (4, 1, 4))
        self.assertEqual(r["edges"][0], ["root", "r1"])
        self.assertIsNone(r["metrics"]["tokens"])  # подчатов нет: честный null
        self.assertEqual(self.rec(LINEAR)[0], "g2")

    def test_form_parallel(self):
        self.assertIn("research×2(sonnet,haiku) → build(deepseek)", self.rec(TWO)[2])

    def test_quality_order(self):
        ok = self.rec(LINEAR, "ok")[1]
        un = self.rec(LINEAR, "unverified")[1]
        bad = self.rec(LINEAR, "failed")[1]
        self.assertGreater(ok, un)
        self.assertGreater(un, bad)
        good = self.rec(LINEAR, "ok", "x", "code", "--tests", "6/6")[1]
        weak = self.rec(LINEAR, "ok", "x", "code", "--tests", "1/6")[1]
        self.assertGreater(good, weak)

    def test_metrics_from_pi_sessions(self):
        s = self.d / "pi/sessions/--x--"
        s.mkdir(parents=True)
        for name, tok in (("n-a", 1000), ("n-b", 500)):
            (s / f"{name}.jsonl").write_text("\n".join(json.dumps(o) for o in [
                {"type": "session", "timestamp": "2026-12-06T10:00:00.000Z"},
                {"type": "session_info", "name": name, "timestamp": "2026-12-06T10:00:01.000Z"},
                {"type": "message", "timestamp": "2026-12-06T10:03:00.000Z",
                 "message": {"role": "assistant", "usage": {"totalTokens": tok, "cost": {"total": 0}}}}]) + "\n")
        g = nodes(("a", "build", "deepseek", ["root"], "n-a"), ("b", "build", "deepseek", ["a"], "n-b"), ("c", "qa", "haiku", ["b"], "n-none"))
        self.rec(g)
        m = json.loads(self.lib_lines()[0])["metrics"]
        self.assertEqual((m["tokens"], m["usd"], m["minutes"], m["nodes_with_usage"], m["nodes_with_chat"]), (1500, None, 3.0, 2, 3))

    def test_metrics_from_claude(self):
        (self.d / "store").mkdir()
        (self.d / "store/abc.json").write_text(json.dumps({"id": "abc", "name": "cl", "kind": "claude", "created": 1}))
        (self.d / "claude/p").mkdir(parents=True)
        u = lambda i, o: {"timestamp": "2026-12-06T10:00:00.000Z", "message": {"id": i, "usage": {
            "input_tokens": 1, "cache_creation_input_tokens": 2, "cache_read_input_tokens": 3, "output_tokens": o}}}
        (self.d / "claude/p/abc.jsonl").write_text("\n".join(json.dumps(x) for x in [u("m1", 4), u("m1", 10), u("m2", 0)]) + "\n")
        (self.d / "band").mkdir()
        (self.d / "band/x.csv").write_text("key,cost_usd\nabc-123,1.5\nzzz-1,9\n")
        self.rec(nodes(("a", "build", "sonnet", ["root"], "cl")))
        m = json.loads(self.lib_lines()[0])["metrics"]
        self.assertEqual((m["tokens"], m["usd"]), (16 + 6, 1.5))  # m1 берётся последний раз, не дважды

    def test_novelty(self):
        self.assertEqual(json.loads(self.lib_lines()[0] if self.rec(LINEAR) else "")["novelty_auto"], 1.0)
        self.rec(LINEAR)
        self.rec(FLAT)
        l = [json.loads(x) for x in self.lib_lines()]
        self.assertLess(l[1]["novelty_auto"], 0.05)  # тот же граф
        self.assertGreater(l[2]["novelty_auto"], 0.5)  # другая форма
        self.rec(FLAT, "ok", "t", "code", "--novelty", "10")
        self.assertAlmostEqual(json.loads(self.lib_lines()[3])["novelty"], (json.loads(self.lib_lines()[3])["novelty_auto"] + 1) / 2, 2)

    def test_rate(self):
        i, c, _ = self.rec(LINEAR, "unverified")
        hi = float(self.run_lib("rate", i, "5", "--note", "то что надо").split()[1])
        lo = float(self.run_lib("rate", i, "1").split()[1])
        self.assertGreater(hi, c)
        self.assertLess(lo, c)
        self.run_lib("rate", "g99", "3", code=1)
        self.run_lib("rate", i, "6", code=1)

    def test_suggest_empty(self):
        out = self.run_lib("suggest", "что угодно")
        self.assertIn("Библиотека пуста", out)
        j = json.loads(self.run_lib("suggest", "x", "--json"))
        self.assertEqual(j["suggestions"], [])
        self.assertTrue(j["default"]["nodes"])

    def test_suggest_picks_similar_task_and_class(self):
        self.rec(LINEAR, "ok", "Написать парсер сайтов на python", "web")
        self.rec(FLAT, "ok", "Подготовить реферат по истории России", "text")
        j = json.loads(self.run_lib("suggest", "парсер для сайта", "--cls", "web", "--json"))
        self.assertEqual(j["suggestions"][0]["form"], "research(sonnet) → build(deepseek) → review(sonnet) → qa(haiku)")
        j = json.loads(self.run_lib("suggest", "реферат по истории", "--json"))
        self.assertEqual(j["suggestions"][0]["id"], "g2")
        self.assertEqual({n["status"] for n in j["suggestions"][0]["nodes"]}, {"todo"})

    def test_suggest_skips_failed(self):
        self.rec(LINEAR, "failed")
        self.assertEqual(json.loads(self.run_lib("suggest", "утилита python", "--json"))["suggestions"], [])

    def test_bayes_shrinks_single_lucky_record(self):
        for _ in range(4):
            self.rec(FLAT, "unverified")
        self.rec(LINEAR, "ok", "t", "code", "--quality", "10")
        j = json.loads(self.run_lib("suggest", "утилита python", "--json"))
        one = next(s for s in j["suggestions"] if s["n"] == 1)
        self.assertLess(one["adj"], one["score"])

    def test_mutation_hint(self):
        self.rec(LINEAR)
        out = self.run_lib("suggest", "утилита python")
        self.assertIn("Попробуй вариант:", out)
        j = json.loads(self.run_lib("suggest", "утилита python", "--json"))
        self.assertNotEqual(j["try"]["form"], j["suggestions"][0]["form"])
        self.assertTrue(j["try"]["nodes"])

    def test_no_mutation_when_best_form_proven(self):
        for _ in range(5):
            self.rec(LINEAR)
        self.assertNotIn("Попробуй вариант", self.run_lib("suggest", "утилита python"))

    def test_mutation_skips_known_forms(self):
        self.rec(TWO)
        j = json.loads(self.run_lib("suggest", "утилита", "--json"))
        self.assertTrue(j["try"])
        self.rec(nodes(("r1", "research", "sonnet", ["root"], ""), ("b1", "build", "deepseek", ["r1"], "")))  # итог слияния уже известен
        for t in "абвгдежз":
            d = (json.loads(self.run_lib("suggest", "утилита " + t, "--json"))["try"] or {"desc": ""})["desc"]
            self.assertNotIn("слить", d)

    def test_top(self):
        self.rec(LINEAR, "ok", "a", "code")
        self.rec(LINEAR, "ok", "a", "code")
        self.rec(FLAT, "ok", "b", "text")
        rows = json.loads(self.run_lib("top", "--json"))
        self.assertEqual({r["n"] for r in rows}, {1, 2})
        self.assertEqual([r["n"] for r in json.loads(self.run_lib("top", "--cls", "text", "--json"))], [1])
        self.assertIn("форма", self.run_lib("top"))
        self.assertIn("пуста", subprocess.run([sys.executable, LIB, "top"], env=dict(self.env, ORCH_LIB_STATE=str(self.d / "empty")),
                                              capture_output=True, text=True).stdout)

    def test_broken_line_ignored(self):
        self.rec(LINEAR)
        with open(self.d / "lib/graphs.jsonl", "a") as f:
            f.write('{"ev":"graph","id":"g7","nodes":[{"kind":1}],"verdict":"ok"}\n{оборванная строка\n[1,2]\n\n')
        self.run_lib("top")
        self.run_lib("suggest", "утилита")
        self.assertEqual(self.rec(LINEAR)[0], "g2")

    def test_secrets_scrubbed(self):
        self.rec(LINEAR, "ok", "Сделай бота. Пароль от админки: hunter2 и всё. Пиши на a@b.ru", "code", "--note", "ключ sk-abcdef1234")
        r = json.loads(self.lib_lines()[0])
        blob = json.dumps(r, ensure_ascii=False)
        for bad in ("hunter2", "sk-abcdef", "a@b.ru"):
            self.assertNotIn(bad, blob)
        self.assertIn("Сделай бота", r["task"])

    def test_bad_input(self):
        self.run_lib("record", str(self.d / "нет.json"), "--task", "t", "--verdict", "ok", code=1)
        self.run_lib("record", self.graph(LINEAR), "--task", "t", "--verdict", "ok", "--tests", "7/6", code=1)
        self.run_lib("record", self.graph(LINEAR), "--task", "t", "--verdict", "ok", "--quality", "11", code=1)
        self.run_lib("record", self.graph({"nodes": []}), "--task", "t", "--verdict", "ok", code=1)


if __name__ == "__main__":
    unittest.main()
