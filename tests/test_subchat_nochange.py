import os as _os, sys as _sys
_sys.path.insert(0, _os.path.dirname(_os.path.abspath(__file__)))
from kit import KIT
"""А6 (11.12, красный до шага 4): обычный подчат (не --readonly, не узел графа) сдаёт done,
а в его папке ничего не изменилось — главный должен увидеть пометку «изменений нет».
Узлы графа это уже ловит subgraph verify(); здесь — одиночный подчат."""
import json, os, subprocess, tempfile, pathlib, time
d = pathlib.Path(tempfile.mkdtemp()); store = d / "store"; store.mkdir()
w = d / "w"; w.mkdir()
git = lambda *a: subprocess.run(["git", "-C", str(w), *a], capture_output=True, text=True)
git("init", "-q"); (w / "a.py").write_text("x = 1\n"); git("add", "-A")
git("-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "base")
fake = d / "fakebin"; fake.mkdir()
(fake / "osascript").write_text("#!/bin/sh\nexit 0\n"); (fake / "osascript").chmod(0o755)  # без уведомлений на экран
P, C = "p" * 8 + "-1111-4111-8111-111111111111", "c" * 8 + "-1111-4111-8111-111111111111"
def state():  # как subchat new пишет git_base при рождении
    import hashlib
    h = hashlib.sha256(subprocess.run(["git", "-C", str(w), "diff", "HEAD", "--binary"], capture_output=True).stdout)
    return {"head": git("rev-parse", "HEAD").stdout.strip(), "tree": h.hexdigest()}
def passport(**kw):
    kw.setdefault("git_base", state())
    (store / f"{C}.json").write_text(json.dumps({"id": C, "name": "n1", "kind": "deepseek", "parent": P,
                                                 "cwd": str(w), "created": time.time() - 5, **kw}))
env = dict(os.environ, HOME=str(d), SUBCHAT_STORE=str(store), SUBCHAT_ID=C, PATH=f"{fake}:{os.environ['PATH']}", SUBCHAT_NO_GUARD="1")
for k in ("PI_CODING_AGENT", "PI_SESSION_ID"):
    env.pop(k, None)
def done(text="готово, всё сделал"):
    j = store / f"{C}.jsonl"
    if j.exists(): j.unlink()
    r = subprocess.run(["python3", str(KIT / "subchat"), "done", text],
                       env=env, capture_output=True, text=True)
    return r, (j.read_text() if j.exists() else "") + r.stderr
# 1) ничего не менял -> done не принят (11.12 Глеб: пустая работа не принимается)
passport(); r, log = done()
assert "изменений нет" in log + r.stdout and r.returncode != 0, ("пустая работа принята", r.returncode, r.stdout, log)
# 1б) ничего не менял, но сказал почему («без правок: …») -> принят с пометкой для главного
r, log = done("без правок: это было исследование, ответ в отчёте")
assert r.returncode == 0 and "изменений нет" in log, ("объяснённый done без правок", r.returncode, log)
# 1в) закоммитил работу (дерево чистое, HEAD другой) -> без пометки
(w / "b.py").write_text("y = 1\n"); git("add", "-A"); git("-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "work")
r, log = done()
assert r.returncode == 0 and "изменений нет" not in log, ("коммит не засчитан", log)
passport()
# 2) поменял файл -> без пометки
(w / "a.py").write_text("x = 2\n"); r, log = done()
assert "изменений нет" not in log + r.stdout, ("ложная пометка", log)
# 3) проверяющий (--readonly) правок и не должен делать -> без пометки
git("checkout", "-q", "a.py"); passport(readonly=True); r, log = done()
assert "изменений нет" not in log + r.stdout, ("пометка у readonly", log)
print("ok")
