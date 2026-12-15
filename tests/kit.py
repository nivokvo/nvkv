"""Where the agent-kit scripts live. Tests import KIT instead of assuming ~/bin."""
import os
from pathlib import Path

KIT = Path(os.environ.get("NVKV_KIT_BIN") or Path(__file__).resolve().parents[1] / "agent-kit" / "bin")
