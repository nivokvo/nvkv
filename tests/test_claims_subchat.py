import os as _os, sys as _sys
_sys.path.insert(0, _os.path.dirname(_os.path.abspath(__file__)))
from kit import KIT

import importlib.util, importlib.machinery, json, os, sys, tempfile, time, types
"""07.12 CLAIMS: доверие папке, закрытый не воскресает, @файл, подъём упавших, progress. python3 test_claims_subchat.py"""
sys.argv[1:] = [tempfile.mkdtemp()]
os.makedirs(sys.argv[1] + "/store/closed"); os.makedirs(sys.argv[1] + "/home")
from pathlib import Path
os.environ["SUBCHAT_STORE"] = sys.argv[1] + "/store"
os.environ["SUBCHAT_CLAUDE_JSON"] = sys.argv[1] + "/home/.claude.json"
loader = importlib.machinery.SourceFileLoader("sc", str(KIT / "subchat"))
spec = importlib.util.spec_from_loader("sc", loader); sc = importlib.util.module_from_spec(spec); loader.exec_module(sc)
H = Path(sys.argv[1]) / "home"; sc.HOME = H
(H / ".claude").mkdir(parents=True, exist_ok=True)
(H / ".claude.json").write_text(json.dumps({"projects": {"/a": {"hasTrustDialogAccepted": True}}, "oauth": "keep"}))
# trust
assert sc.trusted("/a/b")
sc.trust("/x/y"); d = json.loads((H / ".claude.json").read_text())
assert d["projects"]["/x/y"]["hasTrustDialogAccepted"] and d["oauth"] == "keep" and sc.trusted("/x/y/z")
# patch on closed chat stays closed
c = {"id": "c1", "name": "n", "kind": "claude", "parent": "p", "cwd": "/a", "created": time.time(), "sent": 0}
(sc.STORE / "closed" / "c1.json").write_text(json.dumps(c))
sc.patch(dict(c), sent=5)
assert not (sc.STORE / "c1.json").exists() and json.loads((sc.STORE / "closed" / "c1.json").read_text())["sent"] == 5
# text_of @file
f = Path(sys.argv[1]) / "msg.txt"; f.write_text("HTTPS_PROXY в тексте")
assert sc.text_of("@" + str(f)) == "HTTPS_PROXY в тексте" and sc.text_of("@нет такого") == "@нет такого"
# dead(): off, fresh, parent there, no done after last down
sc.status = lambda chat: "off"; sc.waits_trust = lambda chat: False; sc.parent_there = lambda chat: True
c2 = dict(c, id="c2", started=time.time() - 100); sc.save(c2)
sc.post("c2", "down", "task", "делай"); assert sc.dead(c2)
sc.post("c2", "up", "done", "сделал"); assert not sc.dead(c2)
sc.post("c2", "down", "message", "ещё"); assert sc.dead(c2)
assert not sc.dead(dict(c2, paused=1))
old = dict(c2, id="c3", created=time.time() - 8 * 3600, started=0); sc.save(old); assert not sc.dead(old)
# sweep_dead: revive called, limit after 3
calls = []; sc.revive = lambda chat, text=None: calls.append(chat["id"]); sc.deliver = lambda *a: True
for _ in range(5): sc.sweep_dead(False)
assert calls.count("c2") == 3, calls
assert json.loads((sc.STORE / "c2.json").read_text())["revive_told"] is True
# progress into graph.json
g = H / ".local/state/orch/p"; g.mkdir(parents=True)
(g / "graph.json").write_text(json.dumps({"nodes": [{"id": "b", "chat": "n"}]}))
sc.myself = lambda: c2
sc.progress(types.SimpleNamespace(text="прогон 3 из 8"))
assert json.loads((g / "graph.json").read_text())["nodes"][0]["note"].endswith("прогон 3 из 8")
print("OK")
