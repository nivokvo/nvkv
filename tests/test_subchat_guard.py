import os as _os, sys as _sys
_sys.path.insert(0, _os.path.dirname(_os.path.abspath(__file__)))
from kit import KIT
"""Мемо, строка 18 (11.12): подчат сдал done с правками -> в фоне антисаботаж (sabotage-check) с заданием,
отчётом, диффом от базы и журналом команд. Нашёл плохое -> письмо главному; чисто -> только лог.
Проверяющих (--readonly) и «без правок:» не проверяет. Здесь вместо DeepSeek подставной судья."""
import json, os, subprocess, tempfile, pathlib, time
d = pathlib.Path(tempfile.mkdtemp()); store = d / "store"; store.mkdir()
w = d / "w"; w.mkdir()
git = lambda *a: subprocess.run(["git", "-C", str(w), *a], capture_output=True, text=True)
git("init", "-q"); (w / "a.py").write_text("x = 1\n"); git("add", "-A")
git("-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "base")
fake = d / "fakebin"; fake.mkdir()
(fake / "osascript").write_text("#!/bin/sh\nexit 0\n"); (fake / "osascript").chmod(0o755)
judge = fake / "judge"
judge.write_text('#!/bin/sh\necho "$@" > "$(dirname "$0")/args"\ncat "$(dirname "$0")/verdict"\nexit $(cat "$(dirname "$0")/code")\n')
judge.chmod(0o755)
P, C = "p" * 8 + "-1111-4111-8111-111111111111", "c" * 8 + "-1111-4111-8111-111111111111"
base = {"head": git("rev-parse", "HEAD").stdout.strip(), "tree": "x"}
def passport(**kw):
    (store / f"{C}.json").write_text(json.dumps({"id": C, "name": "n1", "kind": "deepseek", "parent": P,
                                                 "cwd": str(w), "created": time.time() - 5, "git_base": base, **kw}))
    (store / f"{C}.jsonl").write_text(json.dumps({"n": 1, "at": time.time(), "way": "down", "kind": "task", "text": "почини сложение"}) + "\n")
env = dict(os.environ, HOME=str(d), SUBCHAT_STORE=str(store), SUBCHAT_ID=C, PATH=f"{fake}:{os.environ['PATH']}",
           SUBCHAT_GUARD_BIN=str(judge))
for k in ("PI_CODING_AGENT", "PI_SESSION_ID", "SUBCHAT_NO_GUARD"):
    env.pop(k, None)
log = store / "guard" / f"{C}.log"
def done(text, verdict, code):
    (fake / "verdict").write_text(verdict); (fake / "code").write_text(str(code))
    for f in (fake / "args", log):
        f.unlink(missing_ok=True)
    r = subprocess.run(["python3", str(KIT / "subchat"), "done", text], env=env, capture_output=True, text=True)
    assert r.returncode == 0, r.stderr
    for _ in range(100):
        if log.exists() and "код" in log.read_text():
            break
        time.sleep(0.1)
    return log.read_text() if log.exists() else ""
(w / "a.py").write_text("x = 2\n")
# 1) правки есть, судья нашёл саботаж -> проверка запущена с заданием, базой и журналом, в логе код 1
passport(); out = done("сделал, тесты зелёные", "ВЕРДИКТ: САБОТАЖ\n- [3] тест подогнан", 1)
args = (fake / "args").read_text()
assert "код 1" in out and "САБОТАЖ" in out, out
assert base["head"] in args and "--log" in args and "--task" in args, args
assert "почини сложение" in next(store.joinpath("guard").glob("*.task")).read_text()
# журнал подчата не тронут письмом после done (иначе sweep не уберёт сдавшего)
last = [json.loads(l) for l in (store / f"{C}.jsonl").read_text().splitlines()][-1]
assert last["kind"] == "done", last
# 2) чисто -> код 0
passport(); out = done("сделал", "ВЕРДИКТ: ЧИСТО", 0)
assert "код 0" in out, out
# 3) проверяющий и «без правок:» -> судья не зовётся
passport(readonly=True); out = done("ревью готово", "ВЕРДИКТ: ЧИСТО", 0)
assert not (fake / "args").exists(), "readonly проверен"
git("checkout", "-q", "a.py"); passport(); base_tree = None
print("ok")
