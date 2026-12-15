import os as _os, sys as _sys
_sys.path.insert(0, _os.path.dirname(_os.path.abspath(__file__)))
from kit import KIT
import json, os, subprocess, tempfile
st, orch = tempfile.mkdtemp(), tempfile.mkdtemp()
H = os.path.expanduser("~/.claude/hooks/skill-router.py")
def run(p, sid="r1"):
    env = dict(os.environ, HOME=st, ORCH_STATE=orch)
    r = subprocess.run(["python3", H], input=json.dumps({"session_id": sid, "prompt": p}), capture_output=True, text=True, env=env)
    return r.stdout
assert "design" in run("поправь вёрстку сайта", "plain")
assert run("Режим: оркестратор nvkv. Задача: сайт", "o1") == ""
os.makedirs(orch + "/o1"); g = orch + "/o1/graph.json"
open(g, "w").write(json.dumps({"nodes": [{"id": "a", "status": "working"}]}))
assert run("подправь шрифт на сайте", "o1") == "", "идёт оркестрация: не подсказываем"
open(g, "w").write(json.dumps({"nodes": [{"id": "a", "status": "done"}]}))
assert "design" in run("подправь шрифт на сайте", "o1"), "кончилась: снова обычный чат"
assert run("ещё шрифт на сайте", "o1") == "", "одна подсказка на сессию"
open(orch + "/o2.x", "w").close()
assert run("Режим: оркестратор nvkv. Задача: сайт", "o2") == ""
os.makedirs(orch + "/o2"); open(orch + "/o2/graph.json", "w").write(json.dumps({"nodes": [{"id": "a", "status": "todo"}]}))
open(orch + "/o2/closed", "w").close()
assert "design" in run("лендинг поправь", "o2"), "закрыта кнопкой: обычный чат"
print("ok")


def test_free_only_design_hint():
    """09.12: в claude-free роутер подсказывает только design."""
    import json as _j, subprocess as _s, os as _o, uuid as _u, sys as _sys
    hook = _o.path.expanduser("~/.claude/hooks/skill-router.py")
    env = dict(_o.environ, CLAUDE_FREE="1")
    def run(prompt):
        r = _s.run([_sys.executable, hook], input=_j.dumps({"prompt": prompt, "session_id": "t-" + _u.uuid4().hex}),
                   capture_output=True, text=True, env=env)
        return r.stdout
    assert "design" in run("сделай лендинг красивым")
    assert run("работай 3 часа над аудитом") == ""
