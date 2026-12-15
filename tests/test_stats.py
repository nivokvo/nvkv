import os as _os, sys as _sys
_sys.path.insert(0, _os.path.dirname(_os.path.abspath(__file__)))
from kit import KIT
"""Тест nvkv-stats на заглушках: python3 test_stats.py"""
import csv, json, os, subprocess, sys, tempfile, time, unittest
from pathlib import Path

SCRIPT = KIT / "nvkv-stats"


def run(home):
    out = Path(home) / "stats.json"
    env = {**os.environ, "NVKV_STATS_HOME": str(home), "NVKV_STATS_OUT": str(out)}
    t = time.time()
    r = subprocess.run([sys.executable, str(SCRIPT)], env=env, capture_output=True, text=True)
    assert r.returncode == 0, r.stderr
    return json.loads(out.read_text()), time.time() - t


def iso(offset=0):
    return time.strftime("%Y-%m-%dT%H:%M:%S.000Z", time.gmtime(time.time() - offset))


def asst(mid, ts, inp, cc, cr, out):
    u = {"input_tokens": inp, "cache_creation_input_tokens": cc, "cache_read_input_tokens": cr, "output_tokens": out}
    return json.dumps({"type": "assistant", "timestamp": ts, "message": {"id": mid, "usage": u}}, separators=(",", ":")) + "\n"


def user(ts, tool=False):
    c = [{"type": "tool_result"}] if tool else "привет"
    return json.dumps({"type": "user", "timestamp": ts, "message": {"content": c}}, separators=(",", ":")) + "\n"


class T(unittest.TestCase):
    def setUp(self):
        self.d = tempfile.TemporaryDirectory()
        self.h = Path(self.d.name)

    def tearDown(self):
        self.d.cleanup()

    def put(self, rel, text):
        p = self.h / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(text)
        return p

    def test_empty_home(self):
        s, _ = run(self.h)
        self.assertEqual(s["today"]["tokens"], 0)
        self.assertEqual(s["board"], [])
        self.assertEqual(s["by_chat"], [])
        self.assertIsNone(s["limits"]["five_hour_pct"])

    def test_full(self):
        tr = self.put(".claude/projects/p/sid-1.jsonl",
                      user(iso(60)) + asst("msg_1", iso(50), 1, 10, 100, 5)
                      + asst("msg_1", iso(49), 1, 10, 100, 9)  # тот же ответ вторым блоком: не удваивать
                      + user(iso(40), tool=True) + asst("msg_2", iso(30), 2, 0, 200, 3))
        self.put(".claude/sessions/1.json", json.dumps({"sessionId": "sid-1", "name": "мой-чат"}))
        self.put(".config/tty7/usage.json", json.dumps({"five_hour": {"pct": 28, "reset": int(time.time()) + 3600},
                                                         "seven_day": {"pct": 5, "reset": int(time.time()) - 5}}))
        self.put(".config/tty7/subchats/a.json", json.dumps({"id": "a", "created": time.time()}))
        self.put(".local/state/k2/lessons.json", json.dumps([{"status": "active"}, {"status": "candidate"}]))
        self.put(".local/state/k2/ledger.jsonl", json.dumps({"ev": "done", "verdict": "ok"}) + "\n" + "битая строка\n")
        p = self.h / ".config/ponytail/band/proj.csv"
        p.parent.mkdir(parents=True)
        with open(p, "w", newline="") as f:
            w = csv.writer(f)
            w.writerow(["key", "started", "project", "name", "cost_usd", "turns", "agent_minutes", "tokens_total", "reuse_pct", "tests"])
            w.writerow(["k-1", time.strftime("%Y-%m-%d %H:%M"), "proj", "задача", "1.50", 3, 2.0, 1000, "", "passed"])
        s, _ = run(self.h)
        self.assertEqual(s["today"]["chats"], 1)
        self.assertEqual(s["today"]["turns"], 1)
        self.assertEqual(s["today"]["tokens"], (1 + 10 + 100 + 9) + (2 + 200 + 3))
        self.assertEqual(s["today"]["usd"], 1.5)
        self.assertEqual(s["week"]["tokens"], s["today"]["tokens"])
        self.assertGreater(s["today"]["agent_seconds"], 0)
        self.assertEqual(s["by_chat"][0]["title"], "мой-чат")
        self.assertEqual(s["limits"]["five_hour_pct"], 28)
        self.assertIsNone(s["limits"]["week_pct"])  # сброс прошёл: цифра устарела
        names = {b["name"]: b["value"] for b in s["board"]}
        self.assertEqual(names["k2: уроков активно"], "1")
        self.assertEqual(names["k2: задач закрыто"], "1")
        self.assertEqual(names["подчатов заведено"], "1 (сегодня 1)")
        self.assertEqual(names["ponytail: задач"], "1")
        # докат: дописали ход, посчиталось только новое
        with open(tr, "a") as f:
            f.write(asst("msg_3", iso(5), 0, 0, 0, 7))
        s2, dt2 = run(self.h)
        self.assertEqual(s2["today"]["tokens"], s["today"]["tokens"] + 7)
        self.assertLess(dt2, 1.0)

    def test_broken_source_does_not_crash(self):
        self.put(".config/tty7/usage.json", "{не json")
        self.put(".local/state/k2/lessons.json", "{}")
        s, _ = run(self.h)
        self.assertIn("today", s)


if __name__ == "__main__":
    unittest.main()
