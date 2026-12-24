#!/usr/bin/env python3
"""Load pages that try to hang, crash or exhaust the browser, one at a time,
and say for each whether Cognet came back.

    cargo build --release
    scripts/check-hostile.py                    # the pages in scripts/hostile-pages
    scripts/check-hostile.py DIR [--cognet PATH] [--limit SECONDS]

Each page is opened headless (`cognet --screenshot`), with its scripts given
three seconds. "came back" means Cognet wrote its screenshot and ended by
itself; "hung" means it was still running at the limit and was stopped;
"crashed" means it ended with an error. The pages in rooms are checked by
`cargo test --release -p cognet-shell --test rooms hostile -- --ignored`.
"""
import argparse
import os
import pathlib
import subprocess
import sys
import tempfile
import time

here = pathlib.Path(__file__).resolve().parent
p = argparse.ArgumentParser()
p.add_argument("dir", nargs="?", default=str(here / "hostile-pages"))
p.add_argument("--cognet", default=str(here.parent / "target" / "release" / "cognet"))
p.add_argument("--limit", type=float, default=60.0)
a = p.parse_args()

pages = sorted(pathlib.Path(a.dir).glob("*.html"))
if not pages:
    sys.exit(f"no pages in {a.dir}")
out = tempfile.mkdtemp(prefix="cognet-hostile-")
counts = {"came back": 0, "hung": 0, "crashed": 0}
for page in pages:
    shot = os.path.join(out, page.stem + ".png")
    began = time.monotonic()
    cmd = [a.cognet, "--screenshot", shot, "--size", "1000x700", "--wait", "3000", page.resolve().as_uri()]
    try:
        r = subprocess.run(cmd, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, timeout=a.limit)
        took = time.monotonic() - began
        if r.returncode == 0 and os.path.exists(shot):
            what = "came back"
        else:
            what = "crashed"
            err = r.stderr.decode(errors="replace").strip().splitlines()[-1:] or [""]
            print(f"   {page.stem}: exit {r.returncode}: {err[0][:160]}")
    except subprocess.TimeoutExpired:
        took = time.monotonic() - began
        what = "hung"
    counts[what] += 1
    print(f"{what:>9}  {took:5.1f} s  {page.stem}")
print()
print(f"{len(pages)} pages: " + ", ".join(f"{n} {k}" for k, n in counts.items()))
print(f"screenshots in {out}")
sys.exit(1 if counts["hung"] or counts["crashed"] else 0)
