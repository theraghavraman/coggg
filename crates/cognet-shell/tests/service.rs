//! Service workers and caches (3.3).

use cognet_browser::Fetcher;
use cognet_shell::app::BrowserApp;
use cognet_shell::headless;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Files that can change, and a server that can be cut off.
#[derive(Default)]
struct Site {
    files: Mutex<HashMap<String, String>>,
    asked: Mutex<Vec<String>>,
    offline: AtomicBool,
}

fn server() -> (u16, Arc<Site>) {
    let listener = TcpListener::bind("0.0.0.0:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let site = Arc::new(Site::default());
    let s = site.clone();
    std::thread::spawn(move || {
        for c in listener.incoming().flatten() {
            let site = s.clone();
            std::thread::spawn(move || serve(c, &site));
        }
    });
    (port, site)
}

fn serve(mut s: TcpStream, site: &Site) {
    let mut head = Vec::new();
    let mut byte = [0; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if s.read(&mut byte).unwrap_or(0) == 0 {
            return;
        }
        head.push(byte[0]);
    }
    if site.offline.load(Ordering::Relaxed) {
        return;
    }
    let head = String::from_utf8(head).unwrap();
    let path = head.split(' ').nth(1).unwrap().to_string();
    site.asked.lock().unwrap().push(path.clone());
    let bare = path.split('?').next().unwrap();
    let found = site.files.lock().unwrap().get(bare).cloned();
    let (status, mut extra, mut body) = match found {
        Some(f) => ("200 OK", String::new(), f),
        None => ("404 Not Found", String::new(), "nothing here".into()),
    };
    let mut status = status.to_string();
    if let Some(t) = body.strip_prefix('!') {
        let (h, b) = t.split_once("\n\n").unwrap();
        let mut lines = h.lines();
        if let Some(st) = h.strip_prefix("302 ") {
            status = "302 Found".into();
            extra = format!("Location: {}\r\n", st.lines().next().unwrap());
            lines.next();
        }
        extra += &lines.map(|l| format!("{l}\r\n")).collect::<String>();
        body = b.to_string();
    }
    let kind = match bare.rsplit('.').next().unwrap() {
        "js" => "text/javascript",
        "css" => "text/css",
        "txt" => "text/plain",
        _ => "text/html; charset=utf-8",
    };
    let answer = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = s.write_all(answer.as_bytes());
}

struct Page {
    app: BrowserApp,
    fetcher: Fetcher,
    port: u16,
    site: Arc<Site>,
}

fn start(files: &[(&str, &str)]) -> Page {
    let (port, site) = server();
    with(Fetcher::new(), port, site, files)
}

fn with(fetcher: Fetcher, port: u16, site: Arc<Site>, files: &[(&str, &str)]) -> Page {
    let mut app = BrowserApp::with_fetcher(fetcher.clone());
    app.set_size(600.0, 500.0);
    let p = Page {
        app,
        fetcher,
        port,
        site,
    };
    for (n, t) in files {
        p.put(n, t);
    }
    p
}

impl Page {
    fn put(&self, name: &str, text: &str) {
        let text = text.replace("PORT", &self.port.to_string());
        self.site.files.lock().unwrap().insert(name.into(), text);
    }

    fn go(&mut self, path: &str) {
        let url = format!("http://127.0.0.1:{}{path}", self.port);
        self.app.navigate_to(url.parse().unwrap());
        self.settle();
    }

    fn settle(&mut self) {
        headless::settle(&mut self.app, &self.fetcher);
    }

    fn eval(&mut self, code: &str) -> String {
        let r = self.app.eval_script(code);
        self.settle();
        r
    }

    fn offline(&self, on: bool) {
        self.site.offline.store(on, Ordering::Relaxed);
        self.fetcher.cache().clear();
    }

    fn asked(&self) -> Vec<String> {
        std::mem::take(&mut *self.site.asked.lock().unwrap())
    }

    #[track_caller]
    fn until(&mut self, code: &str, want: &str) {
        let begun = Instant::now();
        loop {
            let got = self.eval(code);
            if got == want {
                return;
            }
            assert!(
                begun.elapsed() < Duration::from_secs(5),
                "{code}: {got:?}, not {want:?}"
            );
            std::thread::sleep(Duration::from_millis(5));
            self.app.advance_script_clock(5.0);
        }
    }

    /// The value of a promise.
    #[track_caller]
    fn wait(&mut self, code: &str) -> String {
        self.eval(&format!(
            "window.said = undefined; (async () => {code})().then((v) => {{ said = String(v); }}, (e) => {{ said = e.name + ': ' + e.message; }}); 0"
        ));
        self.until("String(said !== undefined)", "true");
        self.eval("said")
    }
}

const REGISTER: &str = "<!DOCTYPE html><title>shell</title><link rel=stylesheet href=/s.css><p id=p>online</p><script>
    window.log = [];
    navigator.serviceWorker.addEventListener('controllerchange', () => log.push('controllerchange'));
    navigator.serviceWorker.addEventListener('message', (e) => log.push('told ' + JSON.stringify(e.data) + (e.source instanceof ServiceWorker)));
    navigator.serviceWorker.register('/sw.js').then((r) => { window.reg = r; log.push('registered ' + !!(r.installing || r.waiting || r.active)); }, (e) => log.push(String(e)));
    </script>";

const OFFLINE: &str = "
    const NAME = 'v1';
    self.addEventListener('install', (e) => { e.waitUntil(caches.open(NAME).then((c) => c.addAll(['/', '/s.css', '/data.txt']))); self.skipWaiting(); });
    self.addEventListener('activate', (e) => e.waitUntil(clients.claim()));
    self.addEventListener('fetch', (e) => {
      const u = new URL(e.request.url);
      if (u.pathname === '/made') { e.respondWith(new Response('made ' + e.request.method + ' ' + e.request.mode + ' ' + (e.request.headers.get('x-a') || ''), { status: 201, headers: { 'X-B': 'yes' } })); return; }
      if (u.pathname === '/broken') { e.respondWith(Promise.reject(new Error('no'))); return; }
      if (u.pathname === '/left') return;
      e.respondWith(caches.match(e.request).then((r) => r || fetch(e.request)));
    });";

#[test]
fn a_site_works_without_a_network() {
    let mut p = start(&[
        ("/", REGISTER),
        ("/s.css", "p { color: rgb(1, 2, 3) }"),
        ("/data.txt", "kept"),
        ("/sw.js", OFFLINE),
    ]);
    p.go("/");
    p.until("String(!!navigator.serviceWorker.controller)", "true");
    p.until("log.join()", "registered true,controllerchange");
    assert_eq!(p.eval("reg.active.state + reg.scope.endsWith('/') + (reg.active === navigator.serviceWorker.controller) + reg.active.scriptURL.endsWith('/sw.js')"), "activatedtruetruetrue");
    assert_eq!(p.wait("(await caches.keys()).join() + (await (await caches.open('v1')).keys()).map((r) => new URL(r.url).pathname).join()"), "v1/,/s.css,/data.txt");
    p.asked();
    p.offline(true);
    p.go("/");
    assert_eq!(p.eval("document.title + document.getElementById('p').textContent + getComputedStyle(document.getElementById('p')).color"), "shellonlinergb(1, 2, 3)");
    assert_eq!(p.wait("(await fetch('/data.txt')).text()"), "kept");
    assert_eq!(p.wait("{ const r = await fetch('/made', { method: 'POST', body: 'x', headers: { 'X-A': 'b' } }); return [await r.text(), r.status, r.headers.get('x-b'), r.type, new URL(r.url).pathname].join('|'); }"), "made POST cors b|201|yes|default|/made");
    assert!(p.wait("fetch('/broken')").starts_with("TypeError"));
    assert!(p.wait("fetch('/left')").starts_with("TypeError"));
    assert!(p.asked().is_empty(), "nothing came from the network");
    p.offline(false);
    p.put("/left", "from the server");
    assert_eq!(p.wait("(await fetch('/left')).text()"), "from the server");
}

#[test]
fn it_lasts_until_the_next_start() {
    let dir: PathBuf = std::env::temp_dir().join(format!("cognet-sw-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (port, site) = server();
    let files = [
        ("/", REGISTER),
        ("/s.css", ""),
        ("/data.txt", "kept"),
        ("/sw.js", OFFLINE),
    ];
    {
        let mut p = with(Fetcher::with_profile(&dir), port, site.clone(), &files);
        p.go("/");
        p.until("String(!!navigator.serviceWorker.controller)", "true");
        p.until("reg.active.state", "activated");
    }
    let mut p = with(Fetcher::with_profile(&dir), port, site, &[]);
    p.offline(true);
    p.go("/");
    assert_eq!(p.eval("document.title"), "shell");
    assert_eq!(p.wait("(await fetch('/data.txt')).text()"), "kept");
    p.fetcher.clear_browsing_data();
    p.go("/");
    assert_ne!(p.eval("document.title"), "shell");
    drop(p);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_new_version_waits_for_its_turn() {
    let sw = |n: u32, now: &str| {
        format!("
            const N = {n};
            oninstall = (e) => {{ e.waitUntil(caches.open('n').then((c) => c.put('/installed' + N, new Response('')))); {now} }};
            onfetch = (e) => {{ if (e.request.url.endsWith('/version')) e.respondWith(new Response('v' + N)); }};
            onmessage = (e) => {{ if (e.data === 'skip') skipWaiting(); else e.source.postMessage({{ n: N, got: e.data, from: e.source.url === location.origin + '/' }}); }};")
    };
    let mut p = start(&[("/", REGISTER), ("/s.css", "")]);
    p.put("/sw.js", &sw(1, ""));
    p.go("/");
    p.until("reg.active && reg.active.state", "activated");
    assert_eq!(p.eval("String(navigator.serviceWorker.controller)"), "null");
    p.go("/");
    assert_eq!(p.wait("(await fetch('/version')).text()"), "v1");
    p.eval("navigator.serviceWorker.controller.postMessage([1, new Map([[2, 3]])]); 0");
    p.until(
        "log.at(-1)",
        "told {\"n\":1,\"got\":[1,{}],\"from\":true}true",
    );
    // Another one arrives, but this page still has the old one.
    p.put("/sw.js", &sw(2, ""));
    p.eval("reg.addEventListener('updatefound', () => { const w = reg.installing; log.push('found'); w.onstatechange = () => log.push(w.state); }); 0");
    assert_eq!(
        p.wait("{ const r = await reg.update(); return r === reg; }"),
        "true"
    );
    p.until("String(!!reg.waiting && reg.waiting.state)", "installed");
    assert_eq!(p.wait("(await fetch('/version')).text()"), "v1");
    p.eval("log.length = 0; reg.waiting.postMessage('skip'); 0");
    p.until("log.join()", "activating,controllerchange,activated");
    assert_eq!(p.wait("(await fetch('/version')).text()"), "v2");
    // The third comes by itself, once the page is gone.
    p.put("/sw.js", &sw(3, ""));
    assert_eq!(p.wait("{ await reg.update(); return 1; }"), "1");
    p.until("String(!!reg.waiting && reg.waiting.state)", "installed");
    p.app.navigate_to("about:blank".parse().unwrap());
    p.settle();
    std::thread::sleep(Duration::from_millis(100));
    p.go("/");
    assert_eq!(p.wait("(await fetch('/version')).text()"), "v3");
    assert_eq!(p.wait("{ const r = await navigator.serviceWorker.getRegistration(); return await r.unregister() + String(await navigator.serviceWorker.getRegistration()); }"), "trueundefined");
    // Pages that have it keep it.
    assert_eq!(p.wait("(await fetch('/version')).text()"), "v3");
    p.put("/version", "server");
    p.put("/", "<!DOCTYPE html>plain");
    p.go("/");
    assert_eq!(p.wait("(await fetch('/version')).text()"), "server");
}

#[test]
fn what_may_not_be() {
    let mut p = start(&[
        ("/", "<!DOCTYPE html>"),
        ("/a/sw.js", "onfetch = () => {}"),
        (
            "/b/sw.js",
            "!Service-Worker-Allowed: /\n\nonfetch = () => {}",
        ),
        ("/bad.js", "this is no script"),
        (
            "/fails.js",
            "oninstall = (e) => e.waitUntil(Promise.reject(1))",
        ),
        ("/page.html", "x"),
        ("/moved.js", "!302 /a/sw.js\n\n"),
    ]);
    p.go("/");
    #[track_caller]
    fn reg(p: &mut Page, a: &str) -> String {
        let r = p.wait(&format!("{{ const r = await navigator.serviceWorker.register({a}); return new URL(r.scope).pathname; }}"));
        r.split(':').next().unwrap().to_string()
    }
    assert_eq!(reg(&mut p, "'/a/sw.js'"), "/a/");
    assert_eq!(reg(&mut p, "'/a/sw.js', { scope: '/a/deep/' }"), "/a/deep/");
    assert_eq!(reg(&mut p, "'/a/sw.js', { scope: '/' }"), "SecurityError");
    assert_eq!(reg(&mut p, "'/b/sw.js', { scope: '/' }"), "/");
    assert_eq!(reg(&mut p, "'/bad.js', { scope: '/c/' }"), "TypeError");
    assert_eq!(reg(&mut p, "'/none.js', { scope: '/c/' }"), "TypeError");
    assert_eq!(
        reg(&mut p, "'/page.html', { scope: '/c/' }"),
        "SecurityError"
    );
    assert_eq!(
        reg(&mut p, "'/moved.js', { scope: '/c/' }"),
        "SecurityError"
    );
    assert_eq!(reg(&mut p, "'https://a.example/sw.js'"), "SecurityError");
    // One that can't be installed goes again.
    assert_eq!(reg(&mut p, "'/fails.js', { scope: '/c/' }"), "/c/");
    let all = "(async () => { window.n = (await navigator.serviceWorker.getRegistrations()).map((r) => new URL(r.scope).pathname).sort().join(); })(), window.n";
    p.until(all, "/,/a/,/a/deep/");
    // The closest around the address.
    assert_eq!(
        p.wait("new URL((await navigator.serviceWorker.getRegistration('/a/x')).scope).pathname"),
        "/a/"
    );
}

#[test]
fn what_it_sees_of_requests() {
    let mut p = start(&[
        ("/", REGISTER),
        ("/s.css", ""),
        ("/sw.js", "
            importScripts('/helper.js');
            const seen = [];
            onactivate = (e) => e.waitUntil(clients.claim());
            onfetch = (e) => {
              const r = e.request, u = new URL(r.url);
              if (u.pathname === '/seen') { e.respondWith(Response.json(seen.splice(0))); return; }
              if (u.pathname === '/clients') { e.respondWith((async () => Response.json((await clients.matchAll({ type: 'all' })).map((c) => [new URL(c.url).pathname, c.type, c.frameType, c.id === e.clientId])))()); return; }
              seen.push([u.pathname, r.mode, r.destination, r.redirect, !!e.clientId, !!e.resultingClientId].join(' '));
              if (u.pathname === '/moved') e.respondWith(Response.redirect('/two', 302));
              if (u.pathname === '/away') e.respondWith(fetch(r));
              if (u.pathname === '/two') e.respondWith(new Response(help('two') + '<link rel=stylesheet href=/made.css><script src=/made.js></'+'script><iframe src=/inner></iframe>', { headers: { 'Content-Type': 'text/html' } }));
              if (u.pathname === '/made.css') e.respondWith(new Response('b { color: red }', { headers: { 'Content-Type': 'text/css' } }));
              if (u.pathname === '/made.js') e.respondWith(new Response('window.ran = true', { headers: { 'Content-Type': 'text/javascript' } }));
            };"),
        ("/helper.js", "function help(t) { return '<!DOCTYPE html><title>' + t + '</title><b id=b>b</b>'; }"),
        ("/inner", "<!DOCTYPE html>inner"),
        ("/away", "!302 /two\n\n"),
    ]);
    p.go("/");
    p.until("String(!!navigator.serviceWorker.controller)", "true");
    p.go("/moved");
    assert_eq!(p.eval("location.pathname + document.title + window.ran + getComputedStyle(document.getElementById('b')).color"), "/twotwotruergb(255, 0, 0)");
    let seen = p.wait("(await fetch('/seen')).json().then((s) => s.sort().join())");
    assert_eq!(seen, "/inner navigate iframe manual false true,/made.css no-cors style follow true false,/made.js no-cors script follow true false,/moved navigate document manual false true,/two navigate document manual false true");
    assert_eq!(
        p.wait("(await fetch('/clients')).json().then((c) => c.sort().join('|'))"),
        "/inner,window,nested,false|/two,window,top-level,true"
    );
    // A redirect of the server's that it only hands on.
    p.go("/away");
    assert_eq!(p.eval("location.pathname + document.title"), "/twotwo");
    // Its own files are kept with it.
    p.put("/helper.js", "function help(t) { return 'changed'; }");
    p.go("/two");
    assert_eq!(p.eval("document.title"), "two");
}

#[test]
fn caches_keep_replies_as_they_are() {
    let mut p = start(&[
        ("/", "<!DOCTYPE html>"),
        ("/x.txt", "text"),
        ("/v", "!Vary: *\n\nx"),
    ]);
    p.go("/");
    assert_eq!(p.wait("{
        const c = await caches.open('a'), out = [];
        await c.put('/one?q=1', new Response('one', { status: 203, statusText: 'So so', headers: { 'X-Y': 'z' } }));
        const r = await c.match('/one?q=1');
        out.push(r.status, r.statusText, r.headers.get('x-y'), await r.text(), r.type);
        out.push(await c.match('/one'), (await (await c.match('/one', { ignoreSearch: true })).text()));
        await c.put('/empty', new Response(null, { status: 204 }));
        out.push((await c.match('/empty')).body);
        await c.add('/x.txt');
        const x = await caches.match('/x.txt'); out.push(x.type, x.url === location.origin + '/x.txt', await x.text());
        const bytes = new Uint8Array(200000).map((_, i) => i);
        await c.put('/big', new Response(bytes)); const b = await (await c.match('/big')).bytes(); out.push(b.length, b[70000] === (70000 & 255));
        out.push((await c.keys()).length, await c.delete('/big'), await c.delete('/big'), await caches.has('a'), await caches.has('b'));
        out.push(await caches.delete('a'), (await caches.keys()).length);
        return out.join();
    }"), "203,So so,z,one,default,,one,,basic,true,text,200000,true,4,true,false,true,false,true,0");
    for (code, want) in [
        ("(await caches.open('a')).add('/none')", "TypeError"),
        ("(await caches.open('a')).add('/v')", "TypeError"),
        ("(await caches.open('a')).put(new Request('/x', { method: 'POST' }), new Response())", "TypeError"),
        ("(await caches.open('a')).put('data:,x', new Response())", "TypeError"),
        ("{ const r = new Response('x'); await r.text(); return (await caches.open('a')).put('/x', r); }", "TypeError"),
    ] {
        assert!(p.wait(code).starts_with(want), "{code}");
    }
}

#[test]
fn pages_that_nobody_can_trust_have_none() {
    let f = Fetcher::new();
    let mut app = BrowserApp::with_fetcher(f.clone());
    app.navigate_to("cognet://demo/find.html".parse().unwrap());
    headless::settle(&mut app, &f);
    let there = "['serviceWorker' in navigator, typeof ServiceWorkerContainer].join()";
    assert_eq!(app.eval_script(there), "false,undefined");
}
