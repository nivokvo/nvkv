import os as _os, sys as _sys
_sys.path.insert(0, _os.path.dirname(_os.path.abspath(__file__)))
from kit import KIT
import json, subprocess, os
def r(cmd, tool="Bash"):
    p = subprocess.run([str(KIT / "readonly-guard")], input=json.dumps({"tool_name": tool, "tool_input": {"command": cmd}}), capture_output=True, text=True)
    return p.returncode
ok = ["git diff HEAD~1 | head -50", "cat a.py && grep -n x b.py", "bash checks/n1.sh", "python3 test_mail.py", "python3 -m pytest -q",
      "ls > /dev/null 2>&1", "rg foo src | wc -l > $TMPDIR/x.txt", "~/bin/subchat done 'ок'", "cargo test --offline", "curl -s https://x.y | jq .",
      "cd ~/p && git log --oneline -5", "find . -name '*.py' | xargs grep -l foo", "npm test", "echo $(git rev-parse HEAD)",
      "~/bin/subchat done - <<'EOF'\nfile > /etc/x\nrm -rf /\nEOF", "screencapture -x $TMPDIR/a.png", "k2 node 1 x --ok", "ls 2>&1 | head"]
bad = ["rm -rf build", "echo x > src/a.py", "sed -i '' s/a/b/ f", "git commit -am x", "git checkout -- .", "python3 -c 'open(\"a\",\"w\")'",
       "find . -name x -delete", "mv a b", "cat a | tee b", "~/bin/subchat new claude x", "curl -X POST https://x", "echo $(rm a)",
       "cp a b", "npm install", "bash -c 'rm a'", "xargs rm", "touch f", "git push", "ls; rm x", "cat <<'EOF' > a.py\nx\nEOF"]
f = [("ok", c) for c in ok if r(c)] + [("bad", c) for c in bad if not r(c)] + ([] if r("", "Edit") == 2 else ["Edit"])
print("FAIL", f) if f else print("ok", len(ok)+len(bad))
