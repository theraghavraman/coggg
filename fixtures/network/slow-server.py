#!/usr/bin/env python3
"""Local HTTP server for measuring how Cognet handles slow pages (2.0.1).

Serves only 127.0.0.1 and logs each request with the time since the server
started, so the order and length of every fetch can be read from the log:

    python3 fixtures/network/slow-server.py 8765 > server.log &
    time target/release/cognet --timing --screenshot out.png \
        http://127.0.0.1:8765/news.html

Routes
  /news.html          a news-style front page: 4 style sheets and 24
                      scripts in <head>, one sheet and three scripts on a
                      "third-party" path that answers slowly, an image
  /news-stalled.html  the same page with one sheet and one script that never
                      answer (the server holds the connection open)
  /optional.html      main text plus an image that never arrives
  /slow-first-byte    waits 5 s before answering
  /trickle.html       a 200 KB page sent in small pieces over about 45 s
  /redirect           302 to /news.html
  /broken-render      HTML that is served fast (the failure is Cognet's)
"""

import sys
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

START = time.monotonic()
SLOW = 4.0  # seconds a "slow third-party" resource takes
LOCK = threading.Lock()


def log(msg):
    with LOCK:
        print(f"{time.monotonic() - START:7.2f}s {msg}", flush=True)


def page(stall=False):
    head = ['<link rel="stylesheet" href="/css/base.css">',
            '<link rel="stylesheet" href="/css/layout.css">',
            '<link rel="stylesheet" href="/css/article.css">',
            '<link rel="stylesheet" href="/thirdparty/consent.css">']
    if stall:
        head.append('<link rel="stylesheet" href="/stall/fonts.css">')
    for i in range(21):
        head.append(f'<script src="/js/bundle-{i}.js"></script>')
    for i in range(3):
        head.append(f'<script src="/thirdparty/ads-{i}.js"></script>')
    if stall:
        head.append('<script src="/stall/analytics.js"></script>')
    stories = "".join(
        f'<article class="card"><h2>Headline number {i}</h2>'
        f'<p>Story summary {i}: the main text a reader came for.</p></article>'
        for i in range(12))
    return f"""<!DOCTYPE html><html><head><meta charset="utf-8">
<title>Fixture: news front page</title>{''.join(head)}</head><body>
<header class="masthead"><h1>The Daily Fixture</h1></header>
<main class="grid">{stories}</main>
<img src="/thirdparty/pixel.png" alt="tracking pixel" width="1" height="1">
</body></html>"""


CSS = {
    "/css/base.css": "body { margin: 0; font-family: sans-serif; }",
    "/css/layout.css": ".grid { display: grid; grid-template-columns: 1fr 1fr 1fr; gap: 12px; padding: 12px; }",
    "/css/article.css": ".card { border: 1px solid #ccc; padding: 8px; } .masthead { background-color: #052962; color: #ffffff; padding: 12px; }",
    "/thirdparty/consent.css": ".consent { display: none; }",
}


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, fmt, *args):
        pass

    def send(self, status, ctype, body, extra=()):
        data = body.encode() if isinstance(body, str) else body
        self.send_response(status)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(data)))
        self.send_header("Connection", "close")
        for k, v in extra:
            self.send_header(k, v)
        self.end_headers()
        try:
            self.wfile.write(data)
        except (BrokenPipeError, ConnectionResetError):
            pass

    def do_GET(self):
        path = self.path.split("?")[0]
        log(f"start {path}")
        t = time.monotonic()
        if path == "/news.html":
            self.send(200, "text/html", page())
        elif path == "/news-stalled.html":
            self.send(200, "text/html", page(stall=True))
        elif path == "/optional.html":
            self.send(200, "text/html",
                      "<!DOCTYPE html><title>Optional image</title>"
                      "<style>body{margin:16px;font-family:sans-serif}</style>"
                      "<h1>Main story</h1><p>The text is here before the photo.</p>"
                      '<img src="/stall/photo.jpg" alt="photo still loading" width="320" height="200">')
        elif path == "/slow-first-byte":
            time.sleep(5)
            self.send(200, "text/html", "<title>Slow</title><p>Finally.</p>")
        elif path == "/trickle.html":
            self.send_response(200)
            self.send_header("Content-Type", "text/html")
            self.send_header("Connection", "close")
            self.end_headers()
            chunk = ("<p>" + "x" * 2000 + "</p>\n").encode()
            try:
                self.wfile.write(b"<!DOCTYPE html><title>Trickle</title>")
                for _ in range(100):
                    self.wfile.write(chunk)
                    self.wfile.flush()
                    time.sleep(0.45)
            except (BrokenPipeError, ConnectionResetError):
                pass
        elif path == "/redirect":
            self.send(302, "text/html", "", [("Location", "/news.html")])
        elif path.startswith("/stall/"):
            # Headers never come; hold the connection for a minute.
            time.sleep(60)
        elif path.startswith("/thirdparty/"):
            time.sleep(SLOW)
            if path.endswith(".css"):
                self.send(200, "text/css", CSS[path])
            elif path.endswith(".png"):
                self.send(404, "text/plain", "gone")
            else:
                self.send(200, "application/javascript", "window.ads = (window.ads || 0) + 1;")
        elif path in CSS:
            self.send(200, "text/css", CSS[path])
        elif path.startswith("/js/"):
            self.send(200, "application/javascript", "var x" + path[-4:-3] + " = 1;\n" + "// filler\n" * 2000)
        else:
            self.send(404, "text/plain", "no route")
        log(f"  end {path} ({time.monotonic() - t:.2f}s)")


if __name__ == "__main__":
    port = int(sys.argv[1]) if len(sys.argv) > 1 else 8765
    ThreadingHTTPServer.daemon_threads = True
    ThreadingHTTPServer(("127.0.0.1", port), Handler).serve_forever()
