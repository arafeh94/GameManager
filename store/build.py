"""Builds the one file that goes to the store: python store/build.py

It has the C runtime inside, so it runs on a clean Windows, and no folder names of this PC.
"""
import os, re, subprocess, sys
from pathlib import Path
here = Path(__file__).resolve().parents[1]; home = Path.home()
flags = ["-Ctarget-feature=+crt-static", f"--remap-path-prefix={home}=~", f"--remap-path-prefix={here}=game-manager"]
env = {**os.environ, "CARGO_ENCODED_RUSTFLAGS": "\x1f".join(flags)}
low = 0x4000 if os.name == "nt" else 0  # BELOW_NORMAL: a game may be running
if subprocess.run(["cargo", "build", "--release", "--bin", "GameManager", "-j", "4"], cwd=here, env=env, creationflags=low).returncode: sys.exit(1)
b = (here / "target/release/GameManager.exe").read_bytes().replace(b"com.arafeh.", b"")  # package names are public
bad = [w for w in (home.name.encode(), b"VCRUNTIME140.dll") if w.lower() in b.lower()]
if bad: sys.exit(f"Found in the program: {bad}")
print("Ready: nothing of this PC inside, and nothing else to install")
