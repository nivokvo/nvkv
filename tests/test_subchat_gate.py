import os as _os, sys as _sys
_sys.path.insert(0, _os.path.dirname(_os.path.abspath(__file__)))
from kit import KIT
import json, os, subprocess, tempfile, pathlib
d = pathlib.Path(tempfile.mkdtemp()); store = d / "store"; store.mkdir()
P, C = "p" * 8 + "-1111-4111-8111-111111111111", "c" * 8 + "-1111-4111-8111-111111111111"
(store / f"{C}.json").write_text(json.dumps({"id": C, "name": "n1", "kind": "deepseek", "parent": P, "cwd": str(d), "created": 1, "run": "x"}))
g = d / ".local/state/orch" / P; g.mkdir(parents=True)
flag = d / "ok"
def graph(check): (g / "graph.json").write_text(json.dumps({"cwd": str(d), "nodes": [{"id": "a", "chat": "n1", "check": check}]}))
env = dict(os.environ, HOME=str(d), SUBCHAT_STORE=str(store), SUBCHAT_ID=C)
run = lambda: subprocess.run(["python3", str(KIT / "subchat"), "done", "готово"], env=env, capture_output=True, text=True)
(d / "c.sh").write_text("test -f ok || { echo 'нет файла ok'; exit 1; }")
graph("bash c.sh")
r = run(); assert r.returncode != 0 and "красная" in r.stdout + r.stderr and "нет файла ok" in r.stdout + r.stderr, r
assert not (store / f"{C}.jsonl").exists() or "готово" not in (store / f"{C}.jsonl").read_text(), "done записан при красной"
flag.write_text("1")
r = run(); assert r.returncode == 0 and "зелёная" in r.stdout, r
graph("1) out/x.md есть; 2) таблица"); r = run(); assert r.returncode == 0 and "гоняю" not in r.stdout, r
print("ok")
