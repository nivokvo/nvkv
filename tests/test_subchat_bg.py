import os as _os, sys as _sys
_sys.path.insert(0, _os.path.dirname(_os.path.abspath(__file__)))
from kit import KIT
"""13.12: subchat открывает вкладку подчата с --background (Глеба не уводит), а старый nvkv без флага — как раньше."""
import importlib.machinery, importlib.util, json, os, pathlib, sys, tempfile

SRC = os.environ.get("SUBCHAT_SRC", str(KIT / "subchat"))


def load(fake):
    os.environ["SUBCHAT_NVKV"] = str(fake)
    loader = importlib.machinery.SourceFileLoader("subchat_bg", SRC)
    spec = importlib.util.spec_from_loader("subchat_bg", loader)
    m = importlib.util.module_from_spec(spec); loader.exec_module(m)
    m.AGENT = False
    return m


def fake(d, knows):
    f = d / "nvkv"; log = d / "log"
    rej = "" if knows else 'case "$*" in *--background*) echo "unexpected argument --background" >&2; exit 2;; esac\n'
    f.write_text(f'#!/bin/sh\necho "$*" >> {log}\n{rej}echo \'{{"pane": 7}}\'\n'); f.chmod(0o755)
    return f, log


def test_background_and_fallback():
    for knows in (True, False):
        d = pathlib.Path(tempfile.mkdtemp())
        f, log = fake(d, knows)
        m = load(f)
        assert m.tab_new(["tab", "new", "--json", "--cwd", "/x"]) == {"pane": 7}
        calls = log.read_text().splitlines()
        assert calls[0].startswith("tab new --background"), calls
        assert len(calls) == (1 if knows else 2) and "--background" not in calls[-1] or knows, calls


if __name__ == "__main__":
    test_background_and_fallback(); print("ok")
