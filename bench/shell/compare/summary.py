#!/usr/bin/env python3
"""Middle value of three rounds per line, old against new.

Reads the files out/<version>-<round>.txt that the Run step writes (the output of
bench/shell/run.sh) and prints, for each job, the middle value for old and new and
new/old as a speed-up (scores: higher is better; ms: lower is better)."""
import re, statistics, sys, pathlib

def read(p):
    res, job = {}, None
    for line in pathlib.Path(p).read_text(errors="replace").splitlines():
        if line.startswith("== ") and not line.startswith("== exit"):
            job = line[3:].split("/")[-1] if "runn.js" in line else "Octane 2 (score)"
        elif job and (m := re.match(r"Score \(version 9\): (\d+)", line)):
            res[job] = ("score", int(m.group(1)))
        elif job and (m := re.match(r"([A-Za-z0-9]+): (\d+)$", line)) and job.startswith("Octane"):
            res["  " + m.group(1)] = ("score", int(m.group(2)))
        elif job and (m := re.match(r"total (\d+) ms", line)):
            res[job] = ("ms", int(m.group(1)))
        elif job and (m := re.match(r"== exit (\d+)", line)) and m.group(1) != "0":
            res[job] = ("fail", int(m.group(1)))
    return res

out = pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else "out")
runs = {v: [read(p) for p in sorted(out.glob(f"{v}-*.txt"))] for v in ("old", "new")}
names = list(dict.fromkeys(k for r in runs["old"] + runs["new"] for k in r))
print(f"{'job':44} {'old':>9} {'new':>9} {'speed-up':>9}")
for k in names:
    mid = {}
    for v in ("old", "new"):
        vals = [r[k] for r in runs[v] if k in r]
        kinds = {t for t, _ in vals}
        mid[v] = None if not vals or kinds != {vals[0][0]} or "fail" in kinds else (vals[0][0], statistics.median(x for _, x in vals))
    if not mid["old"] or not mid["new"]:
        print(f"{k:44} {'fail' if not mid['old'] else mid['old'][1]:>9} {'fail' if not mid['new'] else mid['new'][1]:>9}")
        continue
    kind, o = mid["old"]; n = mid["new"][1]
    up = n / o if kind == "score" else o / n
    print(f"{k:44} {o:>9g} {n:>9g} {up:>8.2f}x")
