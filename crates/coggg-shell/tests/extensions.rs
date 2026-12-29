//! Extensions made for Chrome (3.3).

use coggg_browser::Fetcher;
use coggg_shell::app::{BrowserApp, Button};
use coggg_shell::headless;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

type Files<'a> = &'a [(&'a str, &'a str)];

struct Browser {
    app: BrowserApp,
    fetcher: Fetcher,
    dir: PathBuf,
    site: String,
    asked: Arc<Mutex<Vec<String>>>,
}

impl Drop for Browser {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A server with these files; it writes down what it is asked for.
fn serve(files: Files, asked: Arc<Mutex<Vec<String>>>) -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let at = format!("http://localhost:{}", l.local_addr().unwrap().port());
    let files: Vec<(String, String)> = files.iter().map(|f| (f.0.into(), f.1.into())).collect();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { return };
            let (files, asked) = (files.clone(), asked.clone());
            std::thread::spawn(move || {
                let mut b = Vec::new();
                let mut part = [0; 4096];
                while !b.windows(4).any(|w| w == b"\r\n\r\n") {
                    match s.read(&mut part) {
                        Ok(n) if n > 0 => b.extend(&part[..n]),
                        _ => return,
                    }
                }
                let head = String::from_utf8_lossy(&b).into_owned();
                let path = head.split(' ').nth(1).unwrap_or("/").to_string();
                asked.lock().unwrap().push(head.clone());
                let name = path.split('?').next().unwrap().trim_start_matches('/');
                let name = if name.is_empty() { "index.html" } else { name };
                let kind = match name.rsplit('.').next() {
                    Some("js") => "text/javascript",
                    Some("json") => "application/json",
                    _ => "text/html",
                };
                let f = files.iter().find(|f| f.0 == name);
                let (status, body) = f.map_or(("404 Not Found", "none"), |f| ("200 OK", &*f.1));
                let _ = write!(s, "HTTP/1.1 {status}\r\nContent-Type: {kind}; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            });
        }
    });
    at
}

/// A browser with an extension made of these files, at the site's first page.
fn browser(name: &str, extension: Files, site: Files) -> Browser {
    let dir = std::env::temp_dir().join(format!("coggg-extension-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for (n, t) in extension {
        let p = dir.join(n);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, t).unwrap();
    }
    let asked = Arc::new(Mutex::new(Vec::new()));
    let at = serve(site, asked.clone());
    let fetcher = Fetcher::new();
    fetcher.extensions().add(dir.to_str().unwrap()).unwrap();
    let mut app = BrowserApp::with_fetcher(fetcher.clone());
    app.set_size(1000.0, 700.0);
    headless::type_address(&mut app, &fetcher, &at);
    Browser {
        app,
        fetcher,
        dir,
        site: at,
        asked,
    }
}

impl Browser {
    fn eval(&mut self, code: &str) -> String {
        let r = self.app.eval_script(code);
        headless::settle(&mut self.app, &self.fetcher);
        r
    }

    #[track_caller]
    fn wait(&mut self, code: &str, wanted: &str) {
        let begun = Instant::now();
        let mut last = String::new();
        while begun.elapsed() < Duration::from_secs(20) {
            last = self.eval(code);
            if last == wanted {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let log = self.fetcher.extensions().list()[0].note("log");
        panic!(
            "{code}\n gave {last:?}\n not {wanted:?}\n log: {log}\n page: {:?}",
            self.app.script_console()
        );
    }

    fn id(&self) -> String {
        self.fetcher.extensions().list()[0].id.clone()
    }

    fn pixel(&mut self, x: u32, y: u32) -> [u8; 3] {
        let c = headless::frame(&mut self.app, 1000, 700);
        let p = c.pixmap.pixel(x, y).unwrap();
        [p.red(), p.green(), p.blue()]
    }
}

const PAGE: &str = "<!DOCTYPE html><title>A page</title><body style='margin:0'><p id=out>-</p><button id=b>b</button><script>
  var own = 'page'; window.log = [];
  document.addEventListener('from-extension', (e) => { log.push(e.detail.n + ':' + e.isTrusted); e.preventDefault(); });
  document.getElementById('b').addEventListener('click', () => log.push('clicked'));
  </script>";

#[test]
fn scripts_have_the_page_but_not_its_objects() {
    let manifest = r#"{ "manifest_version": 3, "name": "Content", "version": "1",
        "content_scripts": [
          { "matches": ["http://localhost/*"], "js": ["start.js"], "css": ["style.css"], "run_at": "document_start" },
          { "matches": ["http://localhost/*"], "js": ["a.js", "b.js"] },
          { "matches": ["http://localhost/*"], "js": ["main.js"], "world": "MAIN" },
          { "matches": ["https://other.test/*"], "js": ["never.js"] }] }"#;
    let mut b = browser(
        "content",
        &[
            ("manifest.json", manifest),
            ("style.css", "body { background: rgb(1, 2, 3) }"),
            ("start.js", "const early = document.readyState + ' ' + (typeof own); const seen = []; new MutationObserver((l) => { for (const r of l) seen.push(r.type + ':' + (r.attributeName || r.addedNodes.length)); }).observe(document.documentElement, { subtree: true, childList: true, attributes: true });
                          document.addEventListener('DOMContentLoaded', () => { document.body.dataset.ready = document.readyState; });"),
            ("a.js", "let shared = 1; document.body.appendChild = () => 'patched'; Element.prototype.closest = 5;"),
            ("b.js", "shared++; const ok = document.dispatchEvent(new CustomEvent('from-extension', { cancelable: true, detail: { n: 7 } }));
                      document.getElementById('out').textContent = [early, typeof own, shared, ok, chrome.runtime.id.length, typeof chrome.tabs].join();
                      document.addEventListener('to-extension', (e) => { document.body.dataset.heard = JSON.stringify(e.detail); });
                      document.getElementById('b').addEventListener('click', (e) => { document.body.dataset.click = e.isTrusted + ' ' + e.target.id; });
                      window.addEventListener('message', (e) => { if (e.source === window && e.data.to === 'extension') window.postMessage({ back: e.data.n + 1 }, '*'); });
                      const s = document.createElement('script'); s.textContent = 'window.put = own'; document.head.appendChild(s);"),
            ("main.js", "window.main = own + ' ' + typeof chrome;"),
            ("never.js", "document.body.dataset.never = 1;"),
        ],
        &[("index.html", PAGE)],
    );
    b.wait(
        "document.getElementById('out').textContent",
        "loading undefined,undefined,2,false,32,undefined",
    );
    assert_eq!(b.eval("[log.join(), window.main, window.put, typeof document.body.closest, typeof document.body.appendChild(new Text('')), typeof shared, document.body.dataset.ready, document.body.dataset.never].join('|')"),
        "7:false|page undefined|page|function|object|undefined|interactive|");
    assert_eq!(
        b.eval("getComputedStyle(document.body).backgroundColor"),
        "rgb(1, 2, 3)"
    );
    // From the page to them.
    assert_eq!(b.eval("document.dispatchEvent(new CustomEvent('to-extension', { detail: { a: [1, 'x'] } })); document.body.dataset.heard"), r#"{"a":[1,"x"]}"#);
    b.eval("window.got = []; addEventListener('message', (e) => got.push(JSON.stringify(e.data))); postMessage({ to: 'extension', n: 1 }, '*')");
    b.wait("got.join()", r#"{"to":"extension","n":1},{"back":2}"#);
    let (x, y) = b.app.point_of("#b").unwrap();
    b.app.mouse_down(x, y);
    b.app.mouse_up();
    assert_eq!(
        b.eval("log[1] + ' ' + document.body.dataset.click"),
        "clicked true b"
    );
}

#[test]
fn a_background_script_answers_and_keeps_things() {
    let manifest = r#"{ "manifest_version": 3, "name": "Behind", "version": "2.1", "permissions": ["storage", "tabs", "scripting", "alarms"], "host_permissions": ["http://localhost/*"],
        "background": { "service_worker": "sw.js", "type": "module" }, "action": { "default_title": "Do it" },
        "content_scripts": [{ "matches": ["http://localhost/*"], "js": ["c.js"] }] }"#;
    let mut b = browser(
        "behind",
        &[
            ("manifest.json", manifest),
            ("lib.js", "export const twice = (n) => n * 2;"),
            ("sw.js", "import { twice } from './lib.js';
              chrome.runtime.onInstalled.addListener(({ reason }) => chrome.storage.local.set({ reason }));
              chrome.runtime.onMessage.addListener((m, sender, reply) => {
                if (m.ask === 'twice') { reply(twice(m.n)); return; }
                if (m.ask === 'later') { (async () => { const { reason } = await chrome.storage.local.get('reason'); reply({ reason, tab: sender.tab.title, frame: sender.frameId }); })(); return true; }
                if (m.ask === 'net') { fetch(m.url).then((r) => r.text()).then(reply); return true; }
              });
              chrome.runtime.onConnect.addListener((p) => { let sum = 0; p.onMessage.addListener((n) => { sum += n; p.postMessage(p.name + sum); if (sum > 5) p.disconnect(); }); });
              chrome.action.onClicked.addListener(async (tab) => {
                const [r] = await chrome.scripting.executeScript({ target: { tabId: tab.id }, func: (a) => { document.body.dataset.done = a; return document.title + own2(); function own2() { return typeof own; } }, args: ['yes'] });
                await chrome.action.setBadgeText({ text: 'ok' });
                await chrome.tabs.sendMessage(tab.id, { told: r.result, badge: await chrome.action.getBadgeText({}) });
                await chrome.scripting.insertCSS({ target: { tabId: tab.id }, css: 'body { background: rgb(9, 8, 7) }' });
              });
              chrome.tabs.onUpdated.addListener((id, info, tab) => { if (info.status === 'complete') chrome.storage.session.set({ last: tab.url }); });"),
            ("c.js", "const out = document.getElementById('out'); const say = (t) => { out.textContent += t + ';'; };
              chrome.storage.onChanged.addListener((c, area) => { document.body.dataset.changed = area + JSON.stringify(c); });
              chrome.runtime.onMessage.addListener((m) => { document.body.dataset.told = JSON.stringify(m); });
              (async () => {
                say(await chrome.runtime.sendMessage({ ask: 'twice', n: 21 }));
                say(JSON.stringify(await chrome.runtime.sendMessage({ ask: 'later' })));
                chrome.runtime.sendMessage({ ask: 'twice', n: 4 }, (r) => { say(r + ' ' + chrome.runtime.lastError);
                  chrome.runtime.sendMessage({ ask: 'nothing' }, (r) => { say(String(r));
                    const p = chrome.runtime.connect({ name: 'sum' }); p.onMessage.addListener((m) => { say(m); if (m === 'sum2') p.postMessage(4); }); p.onDisconnect.addListener(() => say('end')); p.postMessage(2); }); });
              })();
              document.addEventListener('store', async () => { await chrome.storage.local.set({ k: { a: 1 } }); document.body.dataset.all = JSON.stringify(await chrome.storage.local.get({ k: 0, other: 5 })); });
              document.addEventListener('net', async (e) => { document.body.dataset.net = await chrome.runtime.sendMessage({ ask: 'net', url: e.detail }); });"),
        ],
        &[("index.html", PAGE), ("data.json", "{\"x\":1}")],
    );
    b.wait(
        "document.getElementById('out').textContent",
        r#"-42;{"reason":"install","tab":"A page","frame":0};8 undefined;undefined;sum2;sum6;end;"#,
    );
    b.eval("document.dispatchEvent(new Event('store'))");
    b.wait(
        "document.body.dataset.all + document.body.dataset.changed",
        r#"{"k":{"a":1},"other":5}local{"k":{"newValue":{"a":1}}}"#,
    );
    // Another site's file, which didn't say that others may read it.
    let other = serve(&[("t.txt", "from elsewhere")], Default::default());
    b.eval(&format!(
        "document.dispatchEvent(new CustomEvent('net', {{ detail: '{other}/t.txt' }}))"
    ));
    b.wait("document.body.dataset.net", "from elsewhere");
    // Its button.
    b.app.press(Button::Extension(0));
    b.wait(
        "document.body.dataset.told",
        r#"{"told":"A pageundefined","badge":"ok"}"#,
    );
    b.wait(
        "document.body.dataset.done + getComputedStyle(document.body).backgroundColor",
        "yesrgb(9, 8, 7)",
    );
    let e = b.fetcher.extensions().list()[0].clone();
    let last = e.store(2, |s| s.get("last").cloned());
    assert_eq!(last, Some(format!("\"{}/\"", b.site)));
}

#[test]
fn its_own_pages_and_what_its_button_shows() {
    let manifest = r#"{ "manifest_version": 3, "name": "__MSG_name__", "version": "1", "default_locale": "en", "permissions": ["tabs", "storage"], "options_page": "options.html",
        "action": { "default_popup": "popup.html" }, "web_accessible_resources": [{ "resources": ["open.html"], "matches": ["http://localhost/*"] }] }"#;
    let mut b = browser(
        "popup",
        &[
            ("manifest.json", manifest),
            ("_locales/en/messages.json", r#"{ "name": { "message": "Pop" }, "hi": { "message": "Hi $1$ex$", "placeholders": { "ex": { "content": "!" } } } }"#),
            ("popup.html", "<!DOCTYPE html><style>body { width: 200px; height: 100px; margin: 0; background: rgb(0, 200, 0) }</style><body><button id=go style='width:60px;height:30px'>go</button><script src=popup.js></script>"),
            ("popup.js", "document.getElementById('go').onclick = async () => { const [t] = await chrome.tabs.query({ active: true, currentWindow: true }); await chrome.storage.local.set({ url: t.url, hi: chrome.i18n.getMessage('hi', ['you']), origin: location.origin }); chrome.tabs.create({ url: 'options.html' }); };"),
            ("options.html", "<!DOCTYPE html><title>Options</title><pre id=o></pre><script src=options.js></script>"),
            ("options.js", "chrome.storage.local.get(null, (all) => { document.getElementById('o').textContent = JSON.stringify(all); });"),
            ("open.html", "<!DOCTYPE html><script src=open.js></script>"),
            ("open.js", "parent.postMessage([location.protocol, typeof chrome.tabs.query, chrome.runtime.getManifest().name].join(), '*')"),
        ],
        &[("index.html", PAGE)],
    );
    let id = b.id();
    // A page may have what it is given, and no more.
    b.eval(&format!("window.got = ''; addEventListener('message', (e) => {{ got = e.data + ' ' + e.origin; }}); for (const n of ['open', 'options']) {{ const f = document.createElement('iframe'); f.src = 'chrome-extension://{id}/' + n + '.html'; document.body.append(f); }}"));
    b.wait(
        "got",
        &format!("chrome-extension:,function,Pop chrome-extension://{id}"),
    );
    b.app.press(Button::Extension(0));
    headless::settle(&mut b.app, &b.fetcher.clone());
    // Under its button, which is left of the one for a new tab (62 pixels
    // further right since 5.3, where Inspect became an icon).
    assert_eq!(b.pixel(762, 120), [0, 200, 0]);
    let begun = Instant::now();
    while b.app.tab_count() < 2 && begun.elapsed() < Duration::from_secs(10) {
        b.app.mouse_down(662.0, 65.0);
        b.app.mouse_up();
        headless::settle(&mut b.app, &b.fetcher.clone());
        std::thread::sleep(Duration::from_millis(20));
    }
    let site = b.site.clone();
    b.wait("document.title + document.getElementById('o').textContent", &format!("Options{{\"hi\":\"Hi you!\",\"origin\":\"chrome-extension://{id}\",\"url\":\"{site}/\"}}"));
}

#[test]
fn requests_are_blocked_and_sent_elsewhere() {
    let manifest = r#"{ "manifest_version": 3, "name": "Rules", "version": "1", "permissions": ["declarativeNetRequest"], "host_permissions": ["<all_urls>"], "background": { "service_worker": "sw.js" },
        "declarative_net_request": { "rule_resources": [{ "id": "r", "enabled": true, "path": "r.json" }] } }"#;
    let rules = r#"[
        { "id": 1, "action": { "type": "block" }, "condition": { "urlFilter": "/ad.js", "resourceTypes": ["script"] } },
        { "id": 2, "action": { "type": "redirect", "redirect": { "extensionPath": "/mine.js" } }, "condition": { "urlFilter": "/lib.js" } },
        { "id": 3, "action": { "type": "modifyHeaders", "requestHeaders": [{ "header": "x-more", "operation": "set", "value": "1" }] }, "condition": { "urlFilter": "/data.json", "resourceTypes": ["xmlhttprequest"] } }]"#;
    let page = "<!DOCTYPE html><script>var a = [];</script><script src=ad.js></script><script src=lib.js></script><script src=own.js></script>";
    let mut b = browser(
        "rules",
        &[("manifest.json", manifest), ("r.json", rules), ("mine.js", "a.push('mine')"),
          ("sw.js", "chrome.runtime.onInstalled.addListener(() => chrome.declarativeNetRequest.updateDynamicRules({ addRules: [{ id: 9, action: { type: 'block' }, condition: { urlFilter: '/later.json' } }] }))")],
        &[("index.html", page), ("ad.js", "a.push('ad')"), ("lib.js", "a.push('lib')"), ("own.js", "a.push('own')"), ("data.json", "1"), ("later.json", "2")],
    );
    assert_eq!(b.eval("a.join()"), "mine,own");
    assert!(!b
        .asked
        .lock()
        .unwrap()
        .iter()
        .any(|h| h.contains("/ad.js") || h.contains("/lib.js")));
    b.eval("window.got = ''; fetch('data.json').then((r) => r.text()).then((t) => { got = t; })");
    b.wait("got", "1");
    assert!(b
        .asked
        .lock()
        .unwrap()
        .iter()
        .any(|h| h.contains("/data.json") && h.to_lowercase().contains("x-more: 1")));
    let begun = Instant::now();
    while b.fetcher.extensions().list()[0]
        .made_rules(false)
        .is_empty()
        && begun.elapsed() < Duration::from_secs(10)
    {
        std::thread::sleep(Duration::from_millis(20));
        headless::settle(&mut b.app, &b.fetcher.clone());
    }
    b.eval("window.got = ''; fetch('later.json').then((r) => r.text(), (e) => 'no').then((t) => { got = t; })");
    b.wait("got", "no");
}

#[test]
fn pages_do_not_get_at_extensions() {
    let manifest = r#"{ "manifest_version": 3, "name": "Safe", "version": "1", "permissions": ["storage"],
        "content_scripts": [{ "matches": ["http://localhost/*"], "js": ["c.js"], "run_at": "document_start" }] }"#;
    let mut b = browser(
        "safe",
        &[("manifest.json", manifest), ("secret.txt", "secret"), ("c.js", "chrome.storage.local.set({ s: 1 }).then(() => { document.documentElement.dataset.here = 1; }); window.mine = 'mine';")],
        &[("index.html", "<!DOCTYPE html><script>
           // What a page could try: things put in place of the browser's own.
           Array.prototype.push = new Proxy(Array.prototype.push, { apply(f, t, a) { (window.seen ||= []).unshift(typeof a[0]); return Reflect.apply(f, t, a); } });
           Promise.prototype.then = new Proxy(Promise.prototype.then, {}); JSON.stringify = () => { window.caught = 1; return '{}'; };
           </script>")],
    );
    b.wait("document.documentElement.dataset.here", "1");
    assert_eq!(
        b.eval("[typeof chrome, typeof mine, window.caught].join()"),
        "undefined,undefined,"
    );
    // The inner doors don't lead anywhere from here.
    let id = b.id();
    b.eval(&format!("window.got = ''; try {{ __coggg_extension('{{\"kind\":\"page\",\"id\":\"{id}\",\"base\":\"x\",\"manifest\":{{}},\"messages\":{{}},\"permissions\":[\"storage\"]}}'); chrome.storage.local.get(null).then((v) => {{ got = 'open'; }}, () => {{ got = 'shut'; }}); }} catch (e) {{ got = 'shut'; }}"));
    std::thread::sleep(Duration::from_millis(300));
    assert_ne!(b.eval("got"), "open");
    b.eval(&format!("window.file = ''; fetch('chrome-extension://{id}/secret.txt').then((r) => r.text()).then((t) => {{ file = t; }}, () => {{ file = 'no'; }})"));
    b.wait("file", "no");
}

#[test]
fn a_panel_a_hidden_page_and_a_question() {
    let manifest = r#"{ "manifest_version": 3, "name": "Beside", "version": "1", "permissions": ["sidePanel", "offscreen", "storage"], "optional_permissions": ["cookies"], "optional_host_permissions": ["https://*/*"],
        "side_panel": { "default_path": "side.html" }, "action": {}, "background": { "service_worker": "sw.js" }, "omnibox": { "keyword": "ask" },
        "commands": { "greet": { "suggested_key": { "default": "Ctrl+Shift+Y", "mac": "Command+Shift+Y" }, "description": "Greet" } } }"#;
    let mut b = browser(
        "beside",
        &[
            ("manifest.json", manifest),
            ("sw.js", "chrome.sidePanel.setPanelBehavior({ openPanelOnActionClick: true });
              const keep = (o) => chrome.storage.local.set(o);
              chrome.commands.onCommand.addListener((c, tab) => keep({ command: c + typeof tab.id }));
              chrome.omnibox.onInputEntered.addListener((t, how) => keep({ word: t + how }));
              chrome.runtime.onMessage.addListener((m) => {
                if (m === 'hidden') (async () => {
                  await chrome.offscreen.createDocument({ url: 'hidden.html', reasons: ['DOM_PARSER'], justification: 'x' });
                  const n = await chrome.runtime.sendMessage({ to: 'hidden', html: '<b>1</b><b>2</b>' });
                  const all = (await chrome.runtime.getContexts({})).map((c) => c.contextType).sort().join();
                  await chrome.offscreen.closeDocument();
                  keep({ hidden: n, all, left: await chrome.offscreen.hasDocument() });
                })();
              });"),
            ("hidden.html", "<!DOCTYPE html><script src=hidden.js></script>"),
            ("hidden.js", "chrome.runtime.onMessage.addListener((m, s, reply) => { if (m.to === 'hidden') reply(new DOMParser().parseFromString(m.html, 'text/html').querySelectorAll('b').length); });"),
            ("side.html", "<!DOCTYPE html><style>body { background: rgb(200, 0, 0); margin: 0 }</style><button id=b style='width:100px;height:40px'>go</button><script src=side.js></script>"),
            ("side.js", "chrome.runtime.sendMessage('hidden');
              document.getElementById('b').onclick = async () => { const yes = await chrome.permissions.request({ permissions: ['cookies'], origins: ['https://a.example/*'] }); chrome.storage.local.set({ yes, has: await chrome.permissions.contains({ origins: ['https://a.example/x'] }).catch(String) }); };"),
        ],
        &[("index.html", PAGE)],
    );
    let kept = |b: &mut Browser, k: &str| {
        let begun = Instant::now();
        loop {
            let f = b.fetcher.clone();
            headless::settle(&mut b.app, &f);
            let e = f.extensions().list()[0].clone();
            let v = e.store(0, |s| s.get(k).cloned());
            if v.is_some() || begun.elapsed() > Duration::from_secs(15) {
                return v.unwrap_or_default();
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    // Its worker says first that the button opens the panel.
    let begun = Instant::now();
    while b.fetcher.extensions().list()[0]
        .note("side-opens")
        .is_null()
    {
        assert!(begun.elapsed() < Duration::from_secs(15));
        let f = b.fetcher.clone();
        headless::settle(&mut b.app, &f);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(b.eval("innerWidth"), "988");
    b.app.press(Button::Extension(0));
    assert_eq!(kept(&mut b, "hidden"), "2");
    assert_eq!(
        kept(&mut b, "all"),
        "\"BACKGROUND,OFFSCREEN_DOCUMENT,SIDE_PANEL\""
    );
    assert_eq!(kept(&mut b, "left"), "false");
    assert_eq!(b.eval("innerWidth"), "628");
    assert_eq!(b.pixel(900, 400), [200, 0, 0]);
    // It asks for more; the user is asked and says yes.
    b.app.mouse_down(680.0, 100.0);
    b.app.mouse_up();
    let f = b.fetcher.clone();
    let begun = Instant::now();
    while b.app.menu().is_none() && begun.elapsed() < Duration::from_secs(10) {
        headless::settle(&mut b.app, &f);
        std::thread::sleep(Duration::from_millis(10));
    }
    let m = b.app.menu().expect("a question");
    let said: Vec<&str> = m.items.iter().map(|i| i.label.trim()).collect();
    assert_eq!(
        said,
        [
            "Beside asks to be allowed to:",
            "\u{2022} read and change cookies",
            "\u{2022} read and change pages at a.example",
            "",
            "Allow",
            "Don't allow"
        ]
    );
    let r = m.rows()[4];
    b.app.mouse_down(r.x + 5.0, r.y + 5.0);
    b.app.mouse_up();
    assert_eq!(kept(&mut b, "yes"), "true");
    // The keyboard and the address bar.
    let mods = coggg_shell::app::Mods {
        ctrl: !cfg!(target_os = "macos"),
        meta: cfg!(target_os = "macos"),
        shift: true,
        alt: false,
    };
    b.app.key(coggg_shell::app::Key::Char("y".into()), mods);
    assert_eq!(kept(&mut b, "command"), "\"greetnumber\"");
    headless::type_address(&mut b.app, &f, "ask me this");
    assert_eq!(kept(&mut b, "word"), "\"me thiscurrentTab\"");
}
