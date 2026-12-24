#!/usr/bin/env python3
"""Start each extension of a folder (such as a copy of Google's
chrome-extensions-samples) in Cognet and say which start without an error.

    cargo build --release
    git clone https://github.com/GoogleChrome/chrome-extensions-samples
    scripts/check-sample-extensions.py chrome-extensions-samples [--cognet PATH]

Every folder with a manifest.json of manifest version 3 counts. Each is
added with --extension and the tour page is opened for five seconds, with
COGNET_EXTENSION_LOG=1 so that what its scripts write comes out. It "started"
when Cognet took it, nothing it wrote looks like an error, and Cognet ended
by itself. The lines of the others are printed under them.
"""
import argparse
import json
import os
import pathlib
import re
import subprocess
import sys
import tempfile

here = pathlib.Path(__file__).resolve().parent
p = argparse.ArgumentParser()
p.add_argument("dir")
p.add_argument("--cognet", default=str(here.parent / "target" / "release" / "cognet"))
p.add_argument("--limit", type=float, default=60.0)
a = p.parse_args()

found = []
for m in sorted(pathlib.Path(a.dir).rglob("manifest.json")):
    if "node_modules" in m.parts:
        continue
    try:
        if json.loads(m.read_text(encoding="utf-8-sig")).get("manifest_version") == 3:
            found.append(m.parent)
    except (ValueError, OSError):
        pass
if not found:
    sys.exit(f"no extension of manifest version 3 in {a.dir}")
bad = re.compile(r"error|uncaught|exception|not a function|is not defined|cannot read", re.I)
started = 0
for ext in found:
    name = os.path.relpath(ext, a.dir)
    with tempfile.TemporaryDirectory() as profile:
        shot = os.path.join(profile, "shot.png")
        cmd = [a.cognet, "--profile", profile, "--extension", str(ext), "--screenshot", shot,
               "--wait", "5000", "cognet://demo/index.html"]
        env = dict(os.environ, COGNET_EXTENSION_LOG="1")
        try:
            r = subprocess.run(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, env=env, timeout=a.limit)
            lines = r.stderr.decode(errors="replace").splitlines()
            wrong = [l for l in lines if bad.search(l)]
            ok = r.returncode == 0 and not wrong
            why = wrong or lines[-1:] or [f"exit {r.returncode}"]
        except subprocess.TimeoutExpired:
            ok, why = False, ["did not end by itself"]
    started += ok
    print(f"{'started' if ok else 'ERROR':>7}  {name}")
    if not ok:
        for l in why[:3]:
            print(f"         {l[:200]}")
print()
print(f"{started} of {len(found)} extensions started without an error")
