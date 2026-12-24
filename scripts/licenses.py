#!/usr/bin/env python3
"""Collect the licences of everything CoGgg is built from.

    scripts/licenses.py            write THIRD-PARTY-LICENSES.txt
    scripts/licenses.py --check    fail if it is out of date, or if a new
                                   dependency has a licence not listed below

Run it after changing dependencies. The file goes into every package and is
shown at coggg://licenses, because most of these licences ask for that.
"""
import collections
import json
import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
OUT = ROOT / "THIRD-PARTY-LICENSES.txt"
# Licences that allow CoGgg to be given away and sold under its own.
ALLOWED = {
    "MIT", "MIT-0", "Apache-2.0", "Apache-2.0 WITH LLVM-exception", "BSD-2-Clause",
    "BSD-3-Clause", "ISC", "Zlib", "Unlicense", "0BSD", "CC0-1.0", "Unicode-3.0",
    "BSL-1.0", "CDLA-Permissive-2.0", "MPL-2.0",
}
NAMES = re.compile(r"^(licen[sc]e|copying|copyright|notice|unlicense)", re.I)


def run(*args):
    return subprocess.run(args, cwd=ROOT, check=True, capture_output=True, text=True).stdout


def allowed(expr):
    """Whether some way of reading the SPDX expression uses allowed licences."""
    expr = expr.replace("/", " OR ")
    tokens = re.findall(r"\(|\)|[^\s()]+", expr)
    i = 0

    def atom():
        nonlocal i
        if tokens[i] == "(":
            i += 1
            v = any_of()
            i += 1
            return v
        name = tokens[i]
        i += 1
        if i < len(tokens) and tokens[i] == "WITH":
            name += " WITH " + tokens[i + 1]
            i += 2
        return name in ALLOWED

    def all_of():
        nonlocal i
        v = atom()
        while i < len(tokens) and tokens[i] == "AND":
            i += 1
            v = atom() and v
        return v

    def any_of():
        nonlocal i
        v = all_of()
        while i < len(tokens) and tokens[i] == "OR":
            i += 1
            v = all_of() or v
        return v

    return any_of()


def main():
    tree = run("cargo", "tree", "--locked", "-p", "coggg-shell", "-e", "normal",
               "--target", "all", "--prefix", "none", "-f", "{p}")
    used = {tuple(l.split()[:2]) for l in tree.splitlines() if l.strip()}
    meta = json.loads(run("cargo", "metadata", "--locked", "--format-version", "1"))
    groups = collections.defaultdict(list)
    bad = []
    listing = []
    for p in sorted(meta["packages"], key=lambda p: (p["name"], p["version"])):
        if (p["name"], "v" + p["version"]) not in used or p["name"].startswith("coggg-"):
            continue
        lic = p["license"] or "see its licence file"
        if not p["license"] or not allowed(p["license"]):
            bad.append(f'{p["name"]} {p["version"]}: {lic}')
        label = f'{p["name"]} {p["version"]}'
        listing.append(f"  {label} ({lic})")
        folder = pathlib.Path(p["manifest_path"]).parent
        files = [f for f in sorted(folder.iterdir()) if f.is_file() and NAMES.match(f.name)]
        for f in files:
            text = "\n".join(l.rstrip() for l in f.read_text("utf-8", "replace").splitlines())
            groups[text.strip()].append(label)
        if not files:
            who = ", ".join(p["authors"]) or p["repository"] or "its authors"
            groups[f"No licence file is included in the package. Licence: {lic}. By {who}."].append(label)
    if bad:
        sys.exit("Licences to look at before shipping:\n  " + "\n  ".join(bad))

    line = "=" * 78
    parts = [
        "Software and fonts included in CoGgg\n",
        "CoGgg itself is under the MIT licence or the Apache licence 2.0, at your\n"
        "choice. It contains the packages below, each under its own licence. The\n"
        "licence texts follow the list.\n",
        "Packages:\n" + "\n".join(listing) + "\n",
        "Fonts:\n  Liberation Sans, Serif and Mono 2.1.5 (SIL Open Font License 1.1)\n"
        "  DejaVu Sans (Bitstream Vera and Arev licences)\n",
    ]
    for text, who in sorted(groups.items(), key=lambda g: g[1][0]):
        parts.append(f"{line}\n{', '.join(sorted(set(who)))}\n{line}\n\n{text}\n")
    fonts = ROOT / "assets/fonts"
    for title, name in [("Liberation fonts", "LIBERATION-LICENSE.txt"), ("DejaVu Sans", "DEJAVU-LICENSE.txt")]:
        parts.append(f"{line}\n{title}\n{line}\n\n{(fonts / name).read_text('utf-8').strip()}\n")
    engine = next(p for p in meta["packages"] if p["name"] == "coggg-js")
    unicode = (pathlib.Path(engine["manifest_path"]).parent / "LICENSE-UNICODE").read_text("utf-8").strip()
    parts.append(f"{line}\nUnicode data in the JavaScript engine\n{line}\n\n{unicode}\n")
    new = "\n".join(parts)
    if "--check" in sys.argv:
        if not OUT.exists() or OUT.read_text("utf-8") != new:
            sys.exit("THIRD-PARTY-LICENSES.txt is out of date: run scripts/licenses.py")
        print("licences are up to date")
        return
    OUT.write_text(new, "utf-8")
    print(f"{OUT.name}: {len(listing)} packages, {len(groups)} texts, {len(new) // 1024} KB")


main()
