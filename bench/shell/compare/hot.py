#!/usr/bin/env python3
"""hot.py DIR ARCH: reads DIR/ips.txt (counts and addresses from `perf script -F ip`)
and DIR/asm/*.bin (machine code blobs dumped by a stats build of cjs with
CJS_ASM=DIR/asm, each named by its address), and prints the hottest machine-code
addresses with the code around them."""
import os
import subprocess
import sys

d, arch = sys.argv[1], sys.argv[2]
blobs = []
for f in os.listdir(d + "/asm"):
    blobs.append((int(f.split(".")[0], 16), os.path.getsize(d + "/asm/" + f), f))
total = jit = 0
rows = []
for line in open(d + "/ips.txt"):
    c, ip = line.split()
    c, ip = int(c), int(ip, 16)
    total += c
    for a, s, f in blobs:
        if a <= ip < a + s:
            jit += c
            rows.append((c, f, ip - a))
            break
print(f"samples {total}, in machine code {jit} ({100 * jit / max(total, 1):.0f}%)")
per = {}
for c, f, o in rows:
    per[f] = per.get(f, 0) + c
for f, c in sorted(per.items(), key=lambda x: -x[1])[:8]:
    print(f"  {100 * c / total:5.2f}% in {f}")
m = "aarch64" if arch == "arm" else "i386:x86-64"
shown = []
for c, f, o in rows[:16]:
    print(f"\n{100 * c / total:5.2f}% {f} +{o:#x}")
    if any(f == g and abs(o - p) < 0x30 for g, p in shown):
        continue
    shown.append((f, o))
    out = subprocess.run(
        ["objdump", "-D", "-b", "binary", "-m", m, d + "/asm/" + f,
         f"--start-address={max(o - 0x40, 0):#x}", f"--stop-address={o + 0x20:#x}"],
        capture_output=True, text=True).stdout
    print("\n".join(l for l in out.splitlines() if ":\t" in l))
