#!/usr/bin/env python3
"""Add two to-dos in each to-do app of a folder, in Cognet, and say in which
it worked. Made for the examples of TodoMVC (one folder per app, each with
an index.html), and for any app that keeps its to-dos as `li` elements of
`.todo-list` and adds one when Enter is pressed in `.new-todo`.

    cargo build --release
    scripts/check-apps.py path/to/todomvc/examples [--cognet PATH]

The folder is served on a local port. For each app Cognet types "one",
Enter, "two", Enter into the new to-do box and counts the to-dos. A built
app whose files are elsewhere (a `dist` folder) is found when the folder has
an index.html there instead.
"""
import argparse
import functools
import http.server
import os
import pathlib
import subprocess
import sys
import tempfile
import threading

here = pathlib.Path(__file__).resolve().parent
p = argparse.ArgumentParser()
p.add_argument("dir")
p.add_argument("--cognet", default=str(here.parent / "target" / "release" / "cognet"))
p.add_argument("--limit", type=float, default=90.0)
a = p.parse_args()
root = pathlib.Path(a.dir).resolve()

apps = []
for d in sorted(x for x in root.iterdir() if x.is_dir()):
    for place in ("", "dist", "build", "public"):
        if (d / place / "index.html").exists():
            apps.append((d.name, (d / place).relative_to(root)))
            break
if not apps:
    sys.exit(f"no apps in {root}")

class Quiet(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *_):
        pass

server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(Quiet, directory=str(root)))
threading.Thread(target=server.serve_forever, daemon=True).start()
port = server.server_address[1]
count = "document.querySelectorAll('.todo-list li').length"
worked = 0
for name, place in apps:
    url = f"http://127.0.0.1:{port}/{place.as_posix()}/".replace("//", "/").replace("http:/", "http://")
    with tempfile.TemporaryDirectory() as tmp:
        cmd = [a.cognet, "--screenshot", os.path.join(tmp, "s.png"), "--wait", "1500",
               "--click-on", ".new-todo", "--type", "one", "--key", "Enter", "--wait", "500",
               "--type", "two", "--key", "Enter", "--wait", "1000", "--eval", count, url]
        try:
            r = subprocess.run(cmd, capture_output=True, timeout=a.limit)
            said = r.stdout.decode(errors="replace").strip().splitlines()
            got = said[-1] if said else ""
            ok = r.returncode == 0 and got == "2"
            why = got or r.stderr.decode(errors="replace").strip()[-200:]
        except subprocess.TimeoutExpired:
            ok, why = False, "did not end by itself"
    worked += ok
    print(f"{'works' if ok else 'NO':>5}  {name}" + ("" if ok else f"  ({why})"))
print()
print(f"{worked} of {len(apps)} apps added two to-dos")
