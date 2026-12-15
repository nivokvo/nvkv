import os as _os, sys as _sys
_sys.path.insert(0, _os.path.dirname(_os.path.abspath(__file__)))
from kit import KIT
"""Урок k2 #95: лимит опережает график — один Opus-подчат за раз (subchat opus_block)."""
import importlib.machinery as m, importlib.util as u, os
l = m.SourceFileLoader("sc", str(KIT / "subchat"))
s = u.spec_from_loader("sc", l); g = u.module_from_spec(s); l.exec_module(g)
assert g.opus_block("opus", ["opus"], (91, 40))
assert not g.opus_block("opus", ["sonnet", ""], (91, 40))
assert not g.opus_block("sonnet", ["opus"], (91, 40))
assert not g.opus_block("opus", ["opus"], (44, 40))
os.environ["SUBCHAT_OPUS_OK"] = "1"; assert not g.opus_block("opus", ["opus"], (91, 40))
print("ok")
