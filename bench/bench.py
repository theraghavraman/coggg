#!/usr/bin/env python3
"""Runs browser benchmarks from local copies, one after the other.

  bench.py JOBS.txt     each line: browser bench [query]
Results: results.jsonl (one line a run), run.log
"""
import http.server, json, mimetypes, os, pathlib, re, shutil, signal, subprocess, sys, tempfile, threading, time, urllib.parse
HERE = pathlib.Path(__file__).resolve().parent
MAC = sys.platform == "darwin"
PORT = 8377
BASE = f"http://localhost:{PORT}"
PAGES = {"probe": "/hello.html", "hello": "/hello.html", "css": "/css.html",
         "speedometer": "/Speedometer/index.html", "jetstream": "/JetStream/index.html",
         "motionmark": "/MotionMark/index.html", "octane": "/octane/index.html",
         "kraken": "/kraken/kraken-1.1/driver.html", "sunspider": "/kraken/sunspider-0.9.1/driver.html",
         "acid3": "/acid3/test.html", "html5": "/html5test/index.html"}
QUERY = {"speedometer": "startAutomatically=true", "jetstream": "startAutomatically=true"}
# seconds altogether, seconds without any news
LIMIT = {"speedometer": (2700, 600), "jetstream": (9000, 900), "motionmark": (2700, 900), "octane": (2700, 900),
         "kraken": (1500, 300), "sunspider": (400, 120), "acid3": (90, 60), "html5": (90, 60), "css": (90, 60),
         "probe": (45, 45), "hello": (45, 45)}
cur = {"run": "", "bench": "", "news": [], "t": 0}
cv = threading.Condition()
seen = set()

class H(http.server.SimpleHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    def log_message(self, *a): pass
    def out(self, body, kind, code=200):
        self.send_response(code); self.send_header("Content-Type", kind); self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store" if kind.startswith("text/html") else "max-age=3600"); self.end_headers()
        try: self.wfile.write(body)
        except OSError: pass
    def do_POST(self):
        q = urllib.parse.parse_qs(urllib.parse.urlsplit(self.path).query)
        body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
        with cv:
            if q.get("run", [""])[0] == cur["run"]:
                try: data = json.loads(body)
                except ValueError: data = body.decode("utf-8", "replace")
                cur["news"].append((time.time(), q["kind"][0], data)); cv.notify_all()
        self.out(b"", "text/plain")
    def do_GET(self):
        path = urllib.parse.unquote(urllib.parse.urlsplit(self.path).path)
        if path == "/_b/hook.js":
            b = {"sunspider": "kraken"}.get(cur["bench"], cur["bench"])
            js = (HERE / "hook.js").read_text().replace("__RUN__", cur["run"]).replace("__BENCH__", b)
            return self.out(js.encode(), "text/javascript; charset=utf-8")
        f = (HERE / "www" / path.lstrip("/")).resolve()
        if path in ("/hello.html", "/css.html"): f = HERE / path[1:]
        if f.is_dir(): f = f / "index.html"; path = path.rstrip("/") + "/index.html"
        if ".." in path or not f.is_file():
            alt = HERE / "www/html5test" / path.lstrip("/")
            if cur["bench"] == "html5" and alt.is_file(): f = alt
            else:
                log("404", path); return self.out(b"not here", "text/plain", 404)
        seen.add(path)
        body = f.read_bytes()
        kind = {".mjs": "text/javascript", ".js": "text/javascript", ".wasm": "application/wasm", ".xhtml": "application/xhtml+xml", ".json": "application/json"}.get(f.suffix) or mimetypes.guess_type(f.name)[0] or "application/octet-stream"
        if path.startswith("/acid3/"):
            h = f.with_name(f.name + ".headers")
            if h.exists():
                m = re.search(r"Content-Type:\s*(.+)", h.read_text(), re.I)
                if m: kind = m[1].strip()
            if "empty.txt" in path or "404" in path: pass
        if path == "/html5test/index.html":  # names of browsers come from another site; not needed
            body = body.replace(b"loadWhichBrowser(function() {", b"window.WhichBrowser = function () { var no = function () { return false; }; this.isType = this.isDevice = this.isOs = this.isBrowser = this.isEngine = no; this.browser = this.os = this.engine = this.device = {}; }; (function (f) { f(); })(function() {", 1)
        if path == "/acid3/test.html" and cur["bench"] == "acid3":  # no element more than the test has
            js = (HERE / "hook.js").read_text().replace("__RUN__", cur["run"]).replace("__BENCH__", "acid3")
            body = body.replace(b"var startTime = new Date();", b"var startTime = new Date();\n" + js.encode(), 1)
        elif path == PAGES.get(cur["bench"]) and "/_b/hook.js" not in body.decode("utf-8", "replace"):
            body = re.sub(rb"(<head[^>]*>)", rb'\1<script src="/_b/hook.js"></script>', body, count=1, flags=re.I) if re.search(rb"<head[^>]*>", body, re.I) else body
        if path.endswith("Speedometer/resources/main.mjs"):
            body = body.replace(b"this._metrics = metrics;", b"this._metrics = metrics; globalThis.__metrics = metrics;", 1)
            body = body.replace(b"handleError(error) {", b"handleError(error) { globalThis.__failed = String(error && (error.stack || error)).slice(0, 800);", 1)
        if kind.startswith("text/") and "charset" not in kind: kind += "; charset=utf-8"
        self.out(body, kind)

def log(*a):
    line = time.strftime("%H:%M:%S ") + " ".join(map(str, a))
    print(line, flush=True)

APPS = {"chrome": "/Applications/Google Chrome.app", "firefox": "/Applications/Firefox.app", "ladybird": "/Applications/Ladybird.app",
        "coggg": "/Applications/CoGgg.app", "coggg-new": "/Applications/CoGgg New.app", "safari": ""}
def start(name, prof, url):
    prof = str(prof)
    if name == "firefox":
        pathlib.Path(prof, "user.js").write_text("".join(f'user_pref("{k}", {json.dumps(v)});\n' for k, v in {
            "browser.shell.checkDefaultBrowser": False, "browser.aboutwelcome.enabled": False, "datareporting.policy.dataSubmissionEnabled": False,
            "toolkit.telemetry.reportingpolicy.firstRun": False, "app.update.enabled": False, "browser.startup.homepage_override.mstone": "ignore",
            "trailhead.firstrun.didSeeAboutWelcome": True, "termsofuse.bypassNotification": True, "browser.sessionstore.resume_from_crash": False}.items()))
    args = {"chrome": [f"--user-data-dir={prof}", "--no-first-run", "--no-default-browser-check", "--window-position=0,30", "--window-size=1440,900", url],
            "firefox": ["-no-remote", "-profile", prof, "-width", "1440", "-height", "900", url],
            "ladybird": ["--profile-path", prof, url], "coggg": ["--profile", prof, url], "coggg-new": ["--profile", prof, url]}[name]
    if MAC:
        exe = {"chrome": "Google Chrome", "firefox": "firefox", "ladybird": "Ladybird", "coggg": "coggg", "coggg-new": "coggg"}[name]
        subprocess.Popen([f"{APPS[name]}/Contents/MacOS/{exe}", *args], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True)
    else: subprocess.Popen({"chrome": ["google-chrome", "--no-sandbox"]}[name] + args, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True)

def tree(prof):
    """Ours only: whatever has our own profile folder in its command, and its children."""
    rows = []
    try: out = subprocess.run(["ps", "-Awwo", "pid=,ppid=,rss=,pcpu=,time=,args="], capture_output=True, text=True, errors="replace", timeout=15).stdout
    except subprocess.TimeoutExpired: log("ps doesn't answer"); return []
    for line in out.splitlines():
        p = line.split(None, 5)
        if len(p) == 6: rows.append((int(p[0]), int(p[1]), int(p[2]), p[4], p[5]))
    ours = {r[0] for r in rows if str(prof) in r[4] and r[0] != os.getpid()}
    grew = True
    while grew:
        more = {r[0] for r in rows if r[1] in ours} - ours; grew = bool(more); ours |= more
    return [r for r in rows if r[0] in ours]

def cpu_s(t):
    d, _, t = t.rpartition("-"); s = 0.0
    for x in t.split(":"): s = s * 60 + float(x)
    return s + (int(d) * 86400 if d else 0)

def footprint(prof):
    rows = tree(prof); rss = sum(r[2] for r in rows) / 1024
    foot = None
    if MAC and rows:
        try:
            o = subprocess.run(["footprint", *[x for r in rows for x in ("-p", str(r[0]))]], capture_output=True, text=True, timeout=30).stdout
            m = re.findall(r"^\S.*?\[\d+\].*?Footprint:\s*([\d.]+)\s*(KB|MB|GB)", o, re.M)
            if m: foot = sum(float(a) * {"KB": 1 / 1024, "MB": 1, "GB": 1024}[u] for a, u in m)
        except Exception as e: log("footprint", e)
    return {"processes": len(rows), "rss_mb": round(rss), "footprint_mb": foot and round(foot), "cpu_s": round(sum(cpu_s(r[3]) for r in rows), 2)}

def stop(prof):
    for sig in (signal.SIGTERM, signal.SIGKILL):
        for r in tree(prof):
            try: os.kill(r[0], sig)
            except OSError: pass
        for _ in range(20):
            if not tree(prof): return
            time.sleep(0.25)

def run(name, bench, query="", keep=None):
    run_id = f"{int(time.time() * 1000)}"
    prof = pathlib.Path(tempfile.mkdtemp(prefix="cogggbench-")).resolve()
    with cv: cur.update(run=run_id, bench=bench, news=[])
    q = "&".join(x for x in (QUERY.get(bench, ""), query) if x)
    url = BASE + PAGES[bench] + ("?" + q if q else "")
    for _ in range(24):  # until the computer is quiet, two minutes at most
        if os.getloadavg()[0] < 3: break
        time.sleep(5)
    load = os.getloadavg()[0]
    began = time.time(); total, quiet = LIMIT[bench]
    res = {"browser": name, "bench": bench, "query": query, "at": time.strftime("%F %T"), "load_before": round(load, 1), "logs": []}
    start(name, prof, url)
    i, last, peak, checked, how = 0, began, 0, began, None
    while how is None:
        with cv:
            if len(cur["news"]) == i: cv.wait(2)
            fresh = cur["news"][i:]; i += len(fresh)
        for t, kind, data in fresh:
            last = t
            if kind == "load": res["load"] = {"after_s": round(t - began, 2), **data}
            elif kind == "log": res["logs"].append(data)
            elif kind == "progress": res["progress"] = data
            elif kind in ("done", "error"): res["result"] = data; how = kind; res["seconds"] = round(t - began, 1)
        now = time.time()
        if now - checked > 5 and how is None:
            checked = now; rows = tree(prof); mb = sum(r[2] for r in rows) / 1024; peak = max(peak, mb)
            if not rows and now - began > 12: how = "closed"
            elif now - began > total: how = "timeout"
            elif now - last > quiet: how = "hang"
    res["how"] = how; res.setdefault("seconds", round(time.time() - began, 1)); res["peak_rss_mb"] = round(peak)
    if keep: keep(res, prof)
    stop(prof); shutil.rmtree(prof, ignore_errors=True)
    if bench == "speedometer" and isinstance(res.get("result"), dict):
        m = res["result"].get("metrics") or {}
        res["result"]["metrics"] = {k: v for k, v in m.items() if "/" not in k and not k.startswith("Iteration")}
    save(res)
    short = {k: v for k, v in (res.get("result") or {}).items() if k in ("score", "of", "fps", "text", "confidence")} if isinstance(res.get("result"), dict) else str(res.get("result"))[:200]
    log(name, bench, query, "->", how, short, f"{res['seconds']}s", "logs:", res["logs"][:2])
    return res

def jetstream(name):
    """All tests; after a crash or hang, the rest once more without the one it happened in."""
    began = time.time(); r = run(name, "jetstream"); done = {}
    for _ in range(20):
        if time.time() - began > 7200: log(name, "jetstream: out of time"); break
        t = (r.get("result") or {}).get("tests") if isinstance(r.get("result"), dict) else None
        t = t or (r.get("progress") or {}).get("tests") or {}
        done.update({k: v for k, v in t.items() if isinstance(v, dict) or v == "ERROR"})
        if r["how"] == "done" or not t: break
        stuck = [k for k, v in t.items() if v in ("RUNNING", "PREPARE", "FINALIZE", "SETUP", None)]
        for k in stuck: done[k] = r["how"].upper()
        rest = [k for k in t if k not in done]
        if not rest or not stuck: break
        r = run(name, "jetstream", "testList=" + urllib.parse.quote(",".join(rest)))
    save({"browser": name, "bench": "jetstream-all", "tests": done})
    ok = [v for v in done.values() if isinstance(v, dict)]
    log(name, "jetstream-all", len(ok), "of", len(done), {k: v for k, v in done.items() if not isinstance(v, dict)})

def jetstream_each(name):
    """Every test in a page of its own."""
    names = [n for l in open(HERE / "results.jsonl") for x in [json.loads(l)] if x["bench"] == "jetstream-all" and x["browser"] == "chrome" for n in x["tests"]]
    done = {}
    LIMIT["jetstream"] = (240, 90)
    for n in names:
        r = run(name, "jetstream", "testList=" + urllib.parse.quote(n))
        t = r.get("result") if isinstance(r.get("result"), dict) else {}
        v = (t.get("tests") or {}).get(n)
        done[n] = v if r["how"] == "done" and isinstance(v, dict) and v.get("score") else r["how"].upper() + ": " + str((t.get("errors") or r["logs"] or [""])[0])[:300]
    save({"browser": name, "bench": "jetstream-each", "tests": done})

def memory(name, url):
    prof = pathlib.Path(tempfile.mkdtemp(prefix="cogggbench-")).resolve()
    start(name, prof, url); time.sleep(30); a = footprint(prof); t = time.time(); time.sleep(20); b = footprint(prof); dt = time.time() - t
    res = {"browser": name, "bench": "memory", "url": url, "footprint_mb": b["footprint_mb"], "rss_mb": b["rss_mb"], "processes": b["processes"], "idle_cpu_percent": round((b["cpu_s"] - a["cpu_s"]) / dt * 100, 1)}
    stop(prof); shutil.rmtree(prof, ignore_errors=True)
    save(res)

def idle(name, url, wait=60, span=120):
    """Processor time while a page is left open: from WAIT seconds after it opens, for SPAN seconds."""
    prof = pathlib.Path(tempfile.mkdtemp(prefix="cogggbench-")).resolve()
    start(name, prof, url); time.sleep(wait); a = footprint(prof); t = time.time(); time.sleep(span); b = footprint(prof); dt = time.time() - t
    res = {"browser": name, "bench": "idle", "url": url, "from_s": wait, "span_s": span, "idle_cpu_percent": round((b["cpu_s"] - a["cpu_s"]) / dt * 100, 1), "footprint_mb": b["footprint_mb"], "processes": b["processes"]}
    stop(prof); shutil.rmtree(prof, ignore_errors=True)
    save(res)

def save(res):
    line = json.dumps(res)
    with open(HERE / "results.jsonl", "a") as f: f.write(line + "\n")
    print("R " + line, flush=True)

def speedometer(name):
    """Three whole runs; if one can't get to its end, each of the tests by itself."""
    good = 0
    for _ in range(3):
        r = run(name, "speedometer")
        if r["how"] != "done": break
        good += 1; time.sleep(8)
    if good: return
    names = [n for n in dict.fromkeys(k for l in open(HERE / "results.jsonl") for x in [json.loads(l)] if x["bench"] == "speedometer" and x["how"] == "done" and not x["query"]
             for k in x["result"]["metrics"]) if n not in ("Geomean", "Score")]
    for n in names: run(name, "speedometer", "suites=" + n); time.sleep(3)

def main():
    import faulthandler; faulthandler.dump_traceback_later(600, repeat=True)
    s = http.server.ThreadingHTTPServer(("127.0.0.1", PORT), H); s.daemon_threads = True
    threading.Thread(target=s.serve_forever, daemon=True).start()
    if MAC: subprocess.Popen(["caffeinate", "-dimsu", "-w", str(os.getpid())])
    for _ in range(60):
        if os.getloadavg()[0] < 2.5: break
        time.sleep(5)
    log("load", os.getloadavg())
    for line in pathlib.Path(sys.argv[1]).read_text().splitlines():
        p = line.split("#")[0].split()
        if not p: continue
        if (HERE / "STOP").exists(): log("asked to stop"); break
        try:
            if p[1] == "speedometer-all": speedometer(p[0])
            elif p[1] == "jetstream-all": jetstream(p[0])
            elif p[1] == "jetstream-each": jetstream_each(p[0])
            elif p[1] == "memory": memory(p[0], p[2])
            elif p[1] == "idle": idle(p[0], p[2])
            elif p[1] == "pause": time.sleep(float(p[0]))
            else: run(p[0], p[1], p[2] if len(p) > 2 else "")
        except Exception as e: log("FAILED", line, repr(e))
        time.sleep(8)
    if "--seen" in sys.argv: (HERE / "seen.txt").write_text("\n".join(sorted(seen)))
    log("ALL DONE")

if __name__ == "__main__": main()
