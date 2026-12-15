import os as _os, sys as _sys
_sys.path.insert(0, _os.path.dirname(_os.path.abspath(__file__)))
from kit import KIT
"""harness-stats: узел free и обычный из одного графа попадают в разные строки, токены по message.id без дублей."""
import json, os, subprocess, tempfile
from pathlib import Path
t = Path(tempfile.mkdtemp())
orch, store, proj = t / "orch", t / "store", t / "proj"
(orch / "S1").mkdir(parents=True); store.mkdir(); (proj / "x").mkdir(parents=True)
(orch / "S1/graph.json").write_text(json.dumps({"nodes": [
    {"id": "a", "kind": "build", "chat": "na", "status": "done"},
    {"id": "b", "kind": "build", "chat": "nb", "status": "fail"},
    {"id": "c", "kind": "research", "chat": "", "status": "todo"}]}))
for cid, name, free in [("A", "na", True), ("B", "nb", False)]:
    (store / f"{cid}.json").write_text(json.dumps({"id": cid, "name": name, "kind": "claude", "parent": "S1", "model": "opus", "effort": "medium", "free": free, "created": 1}))
    u = {"input_tokens": 0, "cache_creation_input_tokens": 0, "cache_read_input_tokens": 0, "output_tokens": 1000000}
    lines = [{"type": "assistant", "timestamp": "2026-12-08T10:00:00Z", "message": {"id": "m1", "usage": u}},
             {"type": "assistant", "timestamp": "2026-12-08T10:10:00Z", "message": {"id": "m1", "usage": u}}]
    (proj / "x" / f"{cid}.jsonl").write_text("\n".join(map(json.dumps, lines)))
env = dict(os.environ, ORCH_STATE=str(orch), SUBCHAT_STORE=str(store), CLAUDE_PROJECTS=str(proj))
out = subprocess.run([str(KIT / "harness-stats"), "--all"], capture_output=True, text=True, env=env).stdout
lines = [l for l in out.splitlines() if l.startswith("build")]
assert len(lines) == 2, out
free = next(l for l in lines if " free " in l).split(); norm = next(l for l in lines if "обычн." in l).split()
assert free[3:7] == ["1", "1", "0", "0"] and norm[3:7] == ["1", "0", "1", "0"], out
assert free[7] == "10.0" and free[8] == "25.00", out  # 10 минут, 1M выходных токенов opus = $25, дубль m1 не считан
print("ok")
