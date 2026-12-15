import os as _os, sys as _sys
_sys.path.insert(0, _os.path.dirname(_os.path.abspath(__file__)))
from kit import KIT
"""orch-hook: «стань оркестратором» в обычном чате даёт протокол вкладки «Оркестратор» и путь графа."""
import json, subprocess, os, tempfile
st = tempfile.mkdtemp()
def run(p, sid="s1"):
    r = subprocess.run([str(KIT / "orch-hook"), "prompt"], input=json.dumps({"session_id": sid, "prompt": p}),
                       capture_output=True, text=True, env=dict(os.environ, ORCH_STATE=st))
    return r.returncode, r.stdout
c, o = run("стань оркестратором и почини сборку")
assert c == 0 and o.startswith("Режим: оркестратор nvkv") and o.rstrip().endswith(st + "/s1/graph.json"), o[:300]
# 07.12: пустой граф сразу, чтобы nvkv показал экран оркестратора с первого ответа; повтор просьбы — снова протокол
assert json.load(open(st + "/s1/graph.json")) == {"mode": "auto", "nodes": []}
assert run("стань оркестратором")[1].startswith("Режим: оркестратор nvkv")
assert run("будь оркестратор")[1] and run("оркестрируй это")[1]
assert run("обычный чат не может стать оркестратором", "s0")[1] == "" and not os.path.exists(st + "/s0")
assert run("не будь оркестратором")[1] == "" and run("привет")[1] == ""
os.makedirs(st + "/s2"); open(st + "/s2/graph.json", "w").write('{"nodes":[{"id":"a","status":"working"}]}')
open(st + "/s2/closed", "w").close()
o = run("стань оркестратором", "s2")[1]  # идёт: не трогаем, решает чат; закрытый вид снова открываем
assert o.startswith("У этого чата уже идёт") and os.path.exists(st + "/s2/graph.json") and not os.path.exists(st + "/s2/closed"), o
assert json.load(open(st + "/s2/graph.json"))["nodes"][0]["status"] == "working"
# 07.12: прошлая кончилась — уезжает в archive/, протокол заново
os.makedirs(st + "/s4/out"); open(st + "/s4/graph.json", "w").write('{"nodes":[{"id":"a","status":"done"},{"id":"b","status":"fail"}]}')
open(st + "/s4/graph.lock", "w").close(); open(st + "/s4/closed", "w").close()
c, o = run("стань оркестратором, новая задача", "s4")
assert o.startswith("Режим: оркестратор nvkv"), o
left = sorted(os.listdir(st + "/s4")); arch = os.listdir(st + "/s4/archive")
assert left == ["archive", "graph.json", "graph.lock"] and len(arch) == 1, left
assert json.load(open(st + "/s4/graph.json"))["nodes"] == []
assert sorted(os.listdir(f"{st}/s4/archive/{arch[0]}")) == ["closed", "graph.json", "out"]
# orch-shelf close: метка для nvkv, SID из окружения чата
sh = str(KIT / "orch-shelf")
subprocess.run([sh, "close"], check=True, capture_output=True, env=dict(os.environ, ORCH_STATE=st, CLAUDE_CODE_SESSION_ID="s5"))
assert os.path.exists(st + "/s5/closed")
assert subprocess.run([sh, "close"], capture_output=True, env=dict(os.environ, ORCH_STATE=st, CLAUDE_CODE_SESSION_ID="")).returncode != 0
c, o = run("стань оркестратором, работай 2 часа", "s3")
assert "Режим" in o and "ORCH: срок" in o
print("ok")
