import os as _os, sys as _sys
_sys.path.insert(0, _os.path.dirname(_os.path.abspath(__file__)))
from kit import KIT
import importlib.machinery, importlib.util, json, os, shutil, sys, tempfile, types, unittest

P = str(KIT / "chats-search")


def load(tmp):
    loader = importlib.machinery.SourceFileLoader("chats_search", P)
    m = importlib.util.module_from_spec(importlib.util.spec_from_loader("chats_search", loader))
    loader.exec_module(m)
    m.DB = tmp + "/idx/index.db"
    m.CHATS_JSON = tmp + "/none.json"
    m.SRC = [("claude", tmp + "/c/*/*.jsonl"), ("deepseek", tmp + "/p/*/*.jsonl"), ("subchat", tmp + "/s/*.jsonl")]
    return m


def w(path, *lines, mode="w"):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, mode) as f:
        for l in lines:
            f.write((l if isinstance(l, str) else json.dumps(l, ensure_ascii=False)) + "\n")


def q(m, phrase, **kw):
    a = types.SimpleNamespace(phrase=phrase, n=20, since=None, project=None, who=None)
    a.__dict__.update(kw)
    db = m.connect()
    m.update(db)
    return m.search(db, a, ("[", "]"))


class T(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.mkdtemp()
        self.m = load(self.tmp)
        self.addCleanup(shutil.rmtree, self.tmp)
        t = self.tmp
        w(t + "/c/-proj/abc.jsonl",
          {"type": "user", "cwd": "/work/proj", "timestamp": "2026-12-06T10:00:00Z",
           "message": {"role": "user", "content": "Замерь распознавание речи <system-reminder>секрет</system-reminder>"}},
          {"type": "user", "message": {"role": "user", "content": [{"type": "tool_result", "content": "огромный вывод zzz"}]}},
          {"type": "assistant", "timestamp": "2026-12-06T10:01:00Z",
           "message": {"role": "assistant", "content": [{"type": "text", "text": "Распознавания хватит, hillclimb done"}]}})
        w(t + "/p/--x--/2026-12-06T10-00-00Z_dead.jsonl",
          {"type": "session", "cwd": "/work/ds"}, {"type": "session_info", "name": "ds-job"},
          {"type": "message", "timestamp": "2026-12-06T10:00:00Z",
           "message": {"role": "user", "content": [{"type": "text", "text": "поиск по истории"}]}})
        w(t + "/s/sub1.jsonl", {"n": 1, "at": 1796583016.9, "way": "up", "kind": "done", "text": "готово, замеры в отчёте"})

    def test_russian_prefix_and_filters(self):
        r = q(self.m, "распознав")
        self.assertEqual(len(r), 2)  # prefix hits both forms, user + assistant
        self.assertEqual(len(q(self.m, "распознав", who="user")), 1)
        self.assertEqual(len(q(self.m, "замеры", project="proj")), 0)
        self.assertEqual(q(self.m, "замеры")[0][1], "subchat")
        self.assertEqual(q(self.m, "истории")[0][1:4], ("deepseek", "/work/ds", "ds-job"))

    def test_noise_dropped(self):
        self.assertEqual(q(self.m, "секрет"), [])
        self.assertEqual(q(self.m, "zzz"), [])

    def test_incremental_tail_and_truncate(self):
        f = self.tmp + "/c/-proj/abc.jsonl"
        self.assertEqual(q(self.m, "новое"), [])
        w(f, {"type": "user", "timestamp": "2026-12-06T11:00:00Z",
              "message": {"role": "user", "content": "новое слово"}}, mode="a")
        self.assertEqual(len(q(self.m, "новое")), 1)
        db = self.m.connect()
        n = db.execute("SELECT count(*) FROM msg").fetchone()[0]
        q(self.m, "новое")
        self.assertEqual(db.execute("SELECT count(*) FROM msg").fetchone()[0], n)  # no duplicates
        # half-written line is left for later
        with open(f, "a") as h:
            h.write('{"type":"user","message":{"role":"user","content":"полу')
        self.assertEqual(q(self.m, "полу"), [])
        with open(f, "a") as h:
            h.write('строка"}}\n')
        self.assertEqual(len(q(self.m, "полустрока")), 1)
        # file shrinks -> full reindex
        w(f, {"type": "user", "message": {"role": "user", "content": "один"}})
        self.assertEqual(q(self.m, "новое"), [])
        self.assertEqual(len(q(self.m, "один")), 1)


if __name__ == "__main__":
    unittest.main()
