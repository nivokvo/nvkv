import os as _os, sys as _sys
_sys.path.insert(0, _os.path.dirname(_os.path.abspath(__file__)))
from kit import KIT
# 09.12 фишки из Orca: drift, readonly и rules-diff в запуске подчата, rules-diff по снимкам
import importlib.machinery, importlib.util, json, os, subprocess, tempfile, pathlib
H = os.path.expanduser("~")
d = pathlib.Path(tempfile.mkdtemp())
os.environ["SUBCHAT_STORE"] = str(d / "store"); (d / "store").mkdir()
ld = importlib.machinery.SourceFileLoader("subchat", f"{H}/bin/subchat")
sc = importlib.util.module_from_spec(importlib.util.spec_from_loader("subchat", ld)); ld.exec_module(sc)

# drift: worktree ветка отстала от main
g = lambda *a, cwd=d / "repo": subprocess.run(["git", *a], cwd=cwd, capture_output=True, text=True, check=True)
(d / "repo").mkdir(); g("init", "-q", "-b", "main"); g("-c", "user.email=a@b", "-c", "user.name=a", "commit", "-q", "--allow-empty", "-m", "base")
g("worktree", "add", "-q", str(d / "wt"), "-b", "orch/n1")
assert sc.drift(str(d / "wt")) == "", "без новых коммитов drift пуст"
g("-c", "user.email=a@b", "-c", "user.name=a", "commit", "-q", "--allow-empty", "-m", "fix login")
t = sc.drift(str(d / "wt"))
assert "fix login" in t and "git merge main" in t, t
assert sc.drift(str(d / "repo")) == "", "на main drift не считается"
assert sc.drift(str(d)) == "", "не git — пусто"

# program(): readonly и rules-diff попадают в запуск
for kind, free in (("claude", True), ("claude", False), ("deepseek", False)):
    chat = {"id": f"id-{kind}-{free}", "name": "r", "kind": kind, "cwd": str(d), "model": "sonnet", "cls": "code", "readonly": True, **({"free": True} if free else {})}
    run = sc.program(chat, True).read_text()
    assert "SUBCHAT_READONLY=1" in run and "SUBCHAT_CLS=code" in run, run
    if kind == "claude":
        st = json.loads((d / "store/hooks" / f"{chat['id']}.settings.json").read_text())
        assert "readonly-guard" in json.dumps(st["hooks"]["PreToolUse"]) and "rules-diff" in json.dumps(st["hooks"]["UserPromptSubmit"]), st
        assert "Stop" in st["hooks"] and (not free or "PostToolUse" in st["hooks"]), st
chat = {"id": "id-plain", "name": "p", "kind": "claude", "cwd": str(d), "model": "sonnet"}
sc.program(chat, True)
assert "PreToolUse" not in json.loads((d / "store/hooks/id-plain.settings.json").read_text())["hooks"], "без --readonly guard не ставится"

# rules-diff: первый ход молчит, правка видна один раз
env = dict(os.environ, RULES_DIFF_STATE=str(d / "rd"))
rd = lambda: subprocess.run([f"{H}/bin/rules-diff"], input=json.dumps({"session_id": "s", "cwd": str(d / "repo")}), capture_output=True, text=True, env=env).stdout
(d / "repo/AGENTS.md").write_text("a\nb\n")
assert rd() == "" and rd() == ""
(d / "repo/AGENTS.md").write_text("a\nc\n")
out = json.loads(rd())["hookSpecificOutput"]["additionalContext"]
assert "-b" in out and "+c" in out, out
assert rd() == "", "второй раз тот же diff не шлём"
print("ok")
