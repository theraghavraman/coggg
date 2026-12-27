#!/usr/bin/env python3
"""Run the public web tests (web-platform-tests) and keep the score.

    scripts/web-tests.py                       what tests/web/areas.txt names
    scripts/web-tests.py /css/css-transforms/  only these
    scripts/web-tests.py --update              write down the results as expected

The tests are fetched once, at the version in tests/web/version.txt, into
target/web-platform-tests. The run fails if something that passed when
tests/web/expected.json was written no longer does. The score is the share of
all single checks that pass; a file that crashes or doesn't answer counts all
of the checks it is known to have as failed.

expected.json also says where it was recorded: GitHub's runner image and the
packages of tests/web/codecs.txt. The report compares each area with that, and
says so when it ran somewhere else.
"""

import argparse
import concurrent.futures
import json
import os
import pathlib
import platform
import queue
import shutil
import subprocess
import sys
import threading
import time
import urllib.request

ROOT = pathlib.Path(__file__).resolve().parent.parent
HERE = ROOT / "tests" / "web"
SOURCE = "https://github.com/web-platform-tests/wpt"
ORIGIN = "http://web-platform.test:8000"
SECURE = "https://web-platform.test:8443"
# Folders that tests of other folders use.
ALWAYS = ["resources", "common", "tools", "fonts", "images", "media", "interfaces",
          "docs", "infrastructure", "css/support", "css/reference",
          "service-workers/service-worker/resources", "css/CSS2/support",
          "content-security-policy/support", "mimesniff/mime-types/resources"]


def read_areas():
    areas, out = [], []
    for line in (HERE / "areas.txt").read_text().splitlines():
        line = line.split("#")[0].split()
        if not line:
            continue
        if line[0].startswith("-"):
            out.append(line[0][1:])
        else:
            areas.append((line[0], int(line[1]) if len(line) > 1 else None))
    return areas, out


def surroundings():
    """What results depend on besides the browser: the system and the codecs."""
    if os.environ.get("ImageOS"):  # set on GitHub's runners
        image = f"{os.environ['ImageOS']} {os.environ.get('ImageVersion', '')}".strip()
    else:
        image = f"{platform.system()} {platform.release()}, not a GitHub runner"
    codecs = {}
    if shutil.which("dpkg-query"):
        for line in (HERE / "codecs.txt").read_text().splitlines():
            for name in line.split("#")[0].split():
                found = subprocess.run(["dpkg-query", "-W", "-f", "${Version}", name], text=True,
                                       stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
                codecs[name] = found.stdout or None
    return {"image": image, "codecs": codecs}


def differences(here, recorded):
    """Why a comparison with what was recorded may be about the computer."""
    if not recorded:
        return ["`expected.json` doesn't say where it was recorded."]
    found = []
    if here["image"] != recorded["image"]:
        found.append(f"This run is on `{here['image']}`, the expected results are from "
                     f"`{recorded['image']}`.")
    for name, version in recorded["codecs"].items():
        now = here["codecs"].get(name)
        if now != version:
            found.append(f"`{name}` is {now or 'missing'}, it was {version or 'missing'}.")
    return found


def git(folder, *args):
    subprocess.run(["git", "-C", str(folder), *args], check=True)


def fetch(folder, areas):
    """The tests at the version we use, and only the folders we need."""
    version = (HERE / "version.txt").read_text().split()[0]
    folder.mkdir(parents=True, exist_ok=True)
    if not (folder / ".git").exists():
        git(folder, "init", "-q")
        git(folder, "remote", "add", "origin", SOURCE)
        git(folder, "config", "remote.origin.promisor", "true")
        git(folder, "config", "remote.origin.partialclonefilter", "blob:none")
        git(folder, "config", "core.sparseCheckout", "true")
    wanted = ["/*", "!/*/"] + [f"/{d}/" for d in ALWAYS]
    for area, _ in areas:
        parts = area.strip("/").split("/")
        wanted.append("/" + "/".join(parts[:2] if parts[0] == "css" else parts[:1]) + "/")
    wanted = "\n".join(dict.fromkeys(wanted)) + "\n"
    sparse = folder / ".git" / "info" / "sparse-checkout"
    sparse.parent.mkdir(exist_ok=True)
    stamp = folder / ".git" / "coggg-version"
    now = version + "\n" + wanted
    if stamp.exists() and stamp.read_text() == now:
        return version
    sparse.write_text(wanted)
    git(folder, "fetch", "-q", "--depth", "1", "--filter=blob:none", "origin", version)
    git(folder, "checkout", "-q", "-f", "FETCH_HEAD")
    subprocess.run([sys.executable, "wpt", "manifest", "--no-download", "-p", "MANIFEST.json"],
                   cwd=folder, check=True)
    stamp.write_text(now)
    return version


def walk(tree, path=""):
    for name, value in tree.items():
        if isinstance(value, dict):
            yield from walk(value, f"{path}/{name}")
        else:
            yield f"{path}/{name}", value[1:]


def fuzz(extras, url, reference):
    """How much of a difference the test itself allows: '0-0 0-0'."""
    for key, value in extras.get("fuzzy") or []:
        if key is None or (key[0] == url and key[1] == reference):
            colour, pixels = value
            return f"{colour[0]}-{colour[1]} {pixels[0]}-{pixels[1]}"
    return "0-0 0-0"


def collect(folder):
    """All tests: address -> (seconds, line for the browser)."""
    items = json.loads((folder / "MANIFEST.json").read_text())["items"]
    tests = {}

    def full(url):
        safe = any(p in url for p in (".https.", ".h2.", "serviceworker"))
        return (SECURE if safe else ORIGIN) + url

    for path, entries in walk(items["testharness"]):
        for url, extras in entries:
            url = url or path
            url = url if url.startswith("/") else "/" + url
            if ".h2." in url or extras.get("jsshell") or "shadowrealm" in url:
                continue
            seconds = 30 if extras.get("timeout") == "long" else 10
            tests[url] = (seconds, f"script {seconds} {full(url)}")
    for path, entries in walk(items["reftest"]):
        for url, references, extras in entries:
            url = url or path
            url = url if url.startswith("/") else "/" + url
            if len(references) != 1 or extras.get("dpi") or extras.get("viewport_size"):
                continue
            reference, how = references[0]
            if reference.startswith("about:"):
                continue
            tests[url] = (20, f"picture 10 {full(url)} {full(reference)} {how} "
                              f"{fuzz(extras, url, reference)}")
    return tests


def choose(tests, areas, left_out):
    chosen = {}
    for area, most in areas:
        found = sorted(u for u in tests
                       if u.startswith(area) and not any(u.startswith(o) for o in left_out))
        if most and len(found) > most:
            step = len(found) / most
            found = [found[int(i * step)] for i in range(most)]
        for u in found:
            chosen[u] = tests[u]
    return chosen


class Server:
    """The tests' own server."""

    def __init__(self, folder, log):
        for name in ("testharnessreport.js", "testdriver-vendor.js"):
            shutil.copy(HERE / name, folder / "resources" / name)
        self.log = open(log, "wb")
        config = folder / "coggg-config.json"
        config.write_text(json.dumps({
            "browser_host": "web-platform.test",
            "alternate_hosts": {"alt": "not-web-platform.test"},
            "check_subdomains": False,
            "server_host": "127.0.0.1",
            "ports": {"http": [8000, 8001], "https": [8443, 8444], "ws": [8002], "wss": [8445],
                      "http-local": [], "http-public": [], "https-local": [], "https-public": [],
                      "h2": [], "webtransport-h3": [], "dns": []},
        }))
        self.process = subprocess.Popen(
            [sys.executable, "wpt", "serve", "--config", str(config)],
            cwd=folder, stdout=self.log, stderr=self.log)
        for _ in range(120):
            time.sleep(0.5)
            if self.process.poll() is not None:
                raise SystemExit(f"the tests' server ended, see {log}")
            try:
                direct = urllib.request.build_opener(urllib.request.ProxyHandler({}))
                direct.open("http://127.0.0.1:8000/resources/testharness.js", timeout=5).read()
                return
            except OSError:
                pass
        raise SystemExit(f"the tests' server doesn't answer, see {log}")

    def close(self):
        self.process.terminate()
        try:
            self.process.wait(20)
        except subprocess.TimeoutExpired:
            self.process.kill()


class Browser:
    """One `coggg --web-tests`, started again when it ends or hangs."""

    def __init__(self, program, folder):
        self.program = program
        self.env = dict(os.environ, SSL_CERT_FILE=str(folder / "tools/certs/cacert.pem"),
                        COGGG_NO_SYSTEM_FONTS="1", NO_PROXY="*")
        self.process = None

    def start(self):
        self.process = subprocess.Popen(
            [self.program, "--web-tests"], env=self.env, text=True, encoding="utf-8",
            errors="replace", stdin=subprocess.PIPE, stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL)
        self.lines = queue.Queue()
        threading.Thread(target=self.read, args=(self.process, self.lines), daemon=True).start()

    @staticmethod
    def read(process, lines):
        for line in process.stdout:
            if line.startswith("\x01"):
                lines.put(line[1:])
        lines.put(None)

    def run(self, seconds, line):
        if self.process is None or self.process.poll() is not None:
            self.start()
        try:
            self.process.stdin.write(line + "\n")
            self.process.stdin.flush()
            answer = self.lines.get(timeout=seconds * 2 + 20)
        except (OSError, queue.Empty):
            self.process.kill()
            self.process.wait()
            self.process = None
            return {"result": {"status": "HANG"}, "ms": seconds * 1000}
        if answer is None:
            code = self.process.wait()
            self.process = None
            return {"result": {"status": "CRASH", "message": f"exit code {code}"}, "ms": 0}
        try:
            return json.loads(answer)
        except ValueError:
            return {"result": {"status": "ERROR", "message": "unreadable result"}, "ms": 0}

    def close(self):
        if self.process:
            self.process.kill()
            self.process.wait()


def run_all(tests, program, folder, workers):
    results = {}
    browsers = queue.Queue()
    for _ in range(workers):
        browsers.put(Browser(program, folder))

    def one(url):
        seconds, line = tests[url]
        b = browsers.get()
        try:
            return url, b.run(seconds, line)
        finally:
            browsers.put(b)

    begun = last = time.time()
    with concurrent.futures.ThreadPoolExecutor(workers) as pool:
        for i, (url, r) in enumerate(pool.map(one, tests), 1):
            results[url] = r
            if time.time() - last > 30:
                last = time.time()
                print(f"  {i} of {len(tests)} files, {last - begun:.0f} s", flush=True)
    while not browsers.empty():
        browsers.get().close()
    return results


def checks(result):
    """The single checks of a file: name -> whether it passed."""
    r = result["result"]
    if "tests" in r:
        found = {}
        for t in r["tests"]:
            found[t["name"]] = found.get(t["name"], True) and t["status"] == "PASS"
        if r["status"] == "OK" and found:
            return found
        # A file that doesn't get to its end fails as a whole, too.
        return {**found, "(the whole file)": r["status"] == "OK"}
    return {"(the whole file)": r["status"] == "PASS"}


def area_of(url):
    parts = url.strip("/").split("/")
    return "/".join(parts[:2] if parts[0] == "css" else parts[:1])


def count(results, known):
    """(passed, all) for each file and area."""
    files, areas = {}, {}
    for url, r in results.items():
        c = checks(r)
        passed = sum(c.values())
        # What a file is known to have counts even if it no longer gets there.
        total = max(len(c), known.get(url, {}).get("checks", 0))
        files[url] = (passed, total)
        a = areas.setdefault(area_of(url), [0, 0, 0, 0])
        a[0] += passed
        a[1] += total
        a[2] += passed == total
        a[3] += 1
    return files, areas


def percent(a, b):
    return f"{100 * a / b:.1f} %" if b else "–"


def main():
    p = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    p.add_argument("areas", nargs="*", help="folders or files, as in tests/web/areas.txt")
    p.add_argument("--program", default=str(ROOT / "target/release/coggg"))
    p.add_argument("--tests", default=str(ROOT / "target/web-platform-tests"))
    p.add_argument("--workers", type=int, default=os.cpu_count() or 2)
    p.add_argument("--update", action="store_true", help="write tests/web/expected.json")
    p.add_argument("--out", help="write all results to this file")
    p.add_argument("--expect", help="write what --update would write to this file instead")
    p.add_argument("--show", action="store_true", help="print what fails")
    p.add_argument("--no-fetch", action="store_true", help="use the tests as they are there")
    args = p.parse_args()

    areas, left_out = read_areas()
    if args.areas:
        areas = [(a, None) for a in args.areas]
    folder = pathlib.Path(args.tests)
    if not args.no_fetch:
        fetch(folder, read_areas()[0] + areas)
    tests = choose(collect(folder), areas, left_out)
    if not tests:
        raise SystemExit("no such tests")
    expected_file = HERE / "expected.json"
    expected = json.loads(expected_file.read_text()) if expected_file.exists() else {}
    known, recorded = expected.get("files", {}), expected.get("recorded")
    here = surroundings()
    missing = [name for name, version in here["codecs"].items() if not version]
    if missing:
        print(f"not installed: {' '.join(missing)}; films will fail (see tests/web/codecs.txt)")

    print(f"{len(tests)} test files, {args.workers} at a time")
    begun = time.time()
    server = Server(folder, folder / "server.log")
    try:
        results = run_all(tests, args.program, folder, args.workers)
        # Once more for what got worse: a busy machine isn't a bug.
        files, _ = count(results, known)
        again = {u: tests[u] for u, (passed, _) in files.items()
                 if passed < known.get(u, {}).get("passed", 0)}
        if again:
            print(f"{len(again)} files did worse than expected; trying them again")
            for url, r in run_all(again, args.program, folder, 1).items():
                if sum(checks(r).values()) >= files[url][0]:
                    results[url] = r
    finally:
        server.close()

    files, by_area = count(results, known)
    passed = sum(f[0] for f in files.values())
    total = sum(f[1] for f in files.values())
    before = {u: known[u] for u in files if u in known}
    was = sum(k["passed"] for k in before.values())
    was_of = sum(k["checks"] for k in before.values())
    worse = [(u, known[u]["passed"], f[0]) for u, f in files.items()
             if u in known and f[0] < known[u]["passed"]]
    better = [(u, known[u]["passed"], f[0]) for u, f in files.items()
              if u in known and f[0] > known[u]["passed"]]

    lines = [f"## Web tests: {percent(passed, total)}",
             "",
             f"{passed:,} of {total:,} checks pass, in {len(files):,} files "
             f"({time.time() - begun:.0f} seconds)."]
    if before:
        lines.append(f"Expected: {percent(was, was_of)}, {was:,} of {was_of:,}.")
    if recorded:
        lines.append(f"Recorded on: `{recorded['image']}`.")
    other = differences(here, recorded)
    lines += [""] + [f"- {o}" for o in other] if other else []
    # Each area next to the same files as they were recorded.
    was_area = {}
    for u, k in before.items():
        a = was_area.setdefault(area_of(u), [0, 0])
        a[0] += k["passed"]
        a[1] += k["checks"]
    lines += ["", "| Area | Checks | Score | Expected | Files that pass whole |",
              "|---|--:|--:|--:|--:|"]
    for name, (ok, of, whole, n) in sorted(by_area.items()):
        lines.append(f"| {name} | {ok:,} of {of:,} | {percent(ok, of)} | "
                     f"{percent(*was_area.get(name, (0, 0)))} | {whole} of {n} |")
    if worse:
        lines += ["", f"### Got worse: {len(worse)} files", ""]
        lines += [f"- `{u}`: {b} checks passed, now {n}" for u, b, n in sorted(worse)[:200]]
    if better:
        lines += ["", f"### Got better: {len(better)} files", ""]
        lines += [f"- `{u}`: {b} checks passed, now {n}" for u, b, n in sorted(better)[:50]]
        lines += ["", "Run `scripts/web-tests.py --update` to expect this from now on."]
    text = "\n".join(lines)
    print("\n" + text)
    if os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(os.environ["GITHUB_STEP_SUMMARY"], "a") as f:
            f.write(text + "\n")
    if args.show:
        for url, r in results.items():
            res = r["result"]
            if files[url][0] == files[url][1]:
                continue
            print(f"\n{url}: {res['status']} {res.get('message') or ''}")
            for t in res.get("tests", []):
                if t["status"] != "PASS":
                    print(f"  {t['status']} {t['name']}: {t.get('message') or ''}")
    if args.out:
        pathlib.Path(args.out).write_text(json.dumps(
            {"passed": passed, "checks": total, "areas": by_area, "recorded": here,
             "results": results}))
    if args.update or args.expect:
        merged = {**known, **{u: {"passed": f[0], "checks": f[1]} for u, f in files.items()}}
        if not args.areas:
            merged = {u: merged[u] for u in files}
        body = ",\n".join(f"{json.dumps(u)}: {json.dumps(merged[u])}" for u in sorted(merged))
        to = pathlib.Path(args.expect) if args.expect else expected_file
        # Part of a run doesn't change where the rest is from.
        where = recorded if args.areas and recorded else here
        to.write_text(f'{{"recorded": {json.dumps(where)},\n"files": {{\n{body}\n}}}}\n')
        print(f"\nwrote {to}")
        if args.update:
            return
    if worse:
        sys.exit(1)


if __name__ == "__main__":
    main()
