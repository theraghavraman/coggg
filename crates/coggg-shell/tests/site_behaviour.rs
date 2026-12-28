//! What sites do by themselves: send you on, bring in style sheets and
//! scripts later (2.2), and build the page with modules (2.3). Against a local
//! server on 127.0.0.1.

use coggg_browser::Fetcher;
use coggg_engine::image::ImageStatus;
use coggg_engine::NodeId;
use coggg_shell::app::BrowserApp;
use coggg_shell::headless;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

/// Every address asked for, in order.
type Asked = Arc<Mutex<Vec<String>>>;

fn page(path: &str) -> Option<(&'static str, &'static str)> {
    Some(match path {
        "/moved" => (
            "text/html",
            "<meta http-equiv=Refresh content=\"0; URL='/new/'\"><p>Moved",
        ),
        "/new/" => ("text/html", "<title>New</title><p id=p>here"),
        "/later" => (
            "text/html",
            "<meta http-equiv=refresh content='30;url=/new/'><p id=p>wait",
        ),
        "/round" => ("text/html", "<meta http-equiv=refresh content='0;url=/trip'>"),
        "/trip" => ("text/html", "<script>location.href = '/round'</script>"),
        "/again" => ("text/html", "<script>location.reload()</script>"),
        "/out" => (
            "text/html",
            "<meta http-equiv=refresh content='0;url=file:///etc/passwd'><p id=p>x",
        ),
        "/noscript" => (
            "text/html",
            "<noscript><meta http-equiv=refresh content='0;url=/new/'><style>#p{color:red}</style></noscript>
             <p id=p>text</p><noscript><p id=n>Scripts are off</p><img src=/pixel.png></noscript>
             <template><img src=/stock.png></template>",
        ),
        "/start" => ("text/html", "<title>Start</title><a id=a href=/moved>go</a>"),
        "/sheets" => (
            "text/html",
            "<link id=late rel=stylesheet media=print href=/late.css onload=\"this.media='all'\">
             <link id=pre rel=preload as=style href=/pre.css onload=\"this.rel='stylesheet'\">
             <link id=theme rel=stylesheet href=/light.css>
             <link id=gone rel=stylesheet href=/missing.css onerror=\"document.getElementById('log').textContent += ' failed'\">
             <p id=p>text</p><p id=log></p>
             <button id=dark onclick=\"document.getElementById('theme').href='/dark.css'\">dark</button>
             <button id=off onclick=\"document.getElementById('theme').disabled=true\">off</button>
             <button id=add onclick=\"
               const l = document.createElement('link'); l.rel = 'stylesheet'; l.href = '/added.css';
               l.onload = () => document.getElementById('log').textContent += ' sheet';
               document.head.appendChild(l);
               const s = document.createElement('script'); s.src = '/part.js';
               s.onload = () => document.getElementById('log').textContent += ' script ' + window.part;
               s.onerror = () => {};
               document.head.appendChild(s);
               const t = document.createElement('script'); t.src = '/missing.js';
               t.onerror = () => document.getElementById('log').textContent += ' none';
               document.head.appendChild(t);
             \">add</button>",
        ),
        "/late.css" => ("text/css", "#p { width: 111px }"),
        "/pre.css" => ("text/css", "#p { height: 77px }"),
        "/light.css" => ("text/css", "#p { color: rgb(1, 1, 1) }"),
        "/dark.css" => ("text/css", "#p { color: rgb(9, 9, 9) }"),
        "/added.css" => ("text/css", "#p { padding-left: 13px }"),
        "/part.js" => ("text/javascript", "window.part = 'ran';"),
        "/app" => (
            "text/html",
            "<title>App</title><div id=root></div><script type=module src=/app.js></script><script nomodule>document.title = 'old'</script><noscript>Needs JavaScript</noscript>",
        ),
        "/app.js" => (
            "text/javascript",
            "import { hello } from './lib/hello.js';
             document.addEventListener('DOMContentLoaded', () => document.title = 'Loaded once');
             const root = document.getElementById('root');
             root.textContent = 'built by ' + hello;
             import('./lib/more.js').then((m) => root.append(m.default));",
        ),
        "/lib/hello.js" => ("text/javascript", "export const hello = new URL(import.meta.url).pathname"),
        "/lib/more.js" => ("text/javascript", "export default ', then more'"),
        "/pictured" => (
            "text/html",
            "<p id=log></p><div id=root></div><img src=/none.png><script type=module src=/app.js></script><script>onload = () => { document.getElementById('log').textContent = 'loaded'; }</script>",
        ),
        "/broken" => ("text/html", "<div id=root></div><script type=module src=/gone.js></script>"),
        "/enhanced" => (
            "text/html",
            "<p>Readable</p><script type=module src=/gone.js></script>",
        ),
        _ => return None,
    })
}

fn respond(mut stream: TcpStream, asked: Asked) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut first = String::new();
    if reader.read_line(&mut first).is_err() {
        return;
    }
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
            break;
        }
    }
    let path = first.split_whitespace().nth(1).unwrap_or("/").to_string();
    asked.lock().unwrap().push(path.clone());
    let (status, ct, body) = match page(&path) {
        Some((ct, body)) => ("200 OK", ct, body),
        None => ("404 Not Found", "text/plain", ""),
    };
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: {ct}\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}

struct Site {
    app: BrowserApp,
    f: Fetcher,
    base: String,
    asked: Asked,
}

fn site() -> Site {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let asked = Asked::default();
    let log = asked.clone();
    std::thread::spawn(move || {
        for s in listener.incoming().flatten() {
            let log = log.clone();
            std::thread::spawn(move || respond(s, log));
        }
    });
    let f = Fetcher::new();
    let mut app = BrowserApp::with_fetcher(f.clone());
    app.set_size(1000.0, 800.0);
    Site {
        app,
        f,
        base: format!("http://127.0.0.1:{port}"),
        asked,
    }
}

impl Site {
    fn open(&mut self, path: &str) {
        let url = format!("{}{path}", self.base);
        headless::type_address(&mut self.app, &self.f, &url);
    }

    fn here(&self) -> String {
        let url = self.app.page.as_ref().unwrap().url.to_string();
        url.strip_prefix(&self.base).unwrap_or(&url).to_string()
    }

    fn id(&self, i: &str) -> Option<NodeId> {
        let doc = &self.app.page.as_ref().unwrap().styled.doc;
        doc.get_element_by_id(i)
    }

    fn click(&mut self, i: &str) {
        let node = self.id(i).unwrap();
        let pr = self.app.page_rect();
        let r = self.app.rendering().unwrap();
        let b = match r.layout.find(node) {
            Some(b) => b.dims.border_box(),
            None => r.layout.inline_rects(node)[0],
        };
        let (x, y) = (pr.x + b.x + b.width / 2.0, pr.y + b.y + b.height / 2.0);
        headless::click(&mut self.app, &self.f, x, y);
    }

    fn p(&self) -> coggg_engine::style::ComputedStyle {
        let p = self.id("p").unwrap();
        let styles = &self.app.page.as_ref().unwrap().styled.styles;
        styles.get(p).unwrap().clone()
    }

    fn log(&self) -> String {
        let doc = &self.app.page.as_ref().unwrap().styled.doc;
        doc.text_content(self.id("log").unwrap()).trim().to_string()
    }

    fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }
}

#[test]
fn a_page_can_send_you_on_and_back_skips_it() {
    let mut s = site();
    s.open("/start");
    s.click("a");
    assert_eq!(s.here(), "/new/");
    // Back goes to the page you came from, not to the one that would send
    // you straight on again.
    s.app.request(coggg_browser::NavRequest::Back);
    headless::settle(&mut s.app, &s.f);
    assert_eq!(s.here(), "/start");
    // Not before its time.
    s.open("/later");
    assert_eq!(s.here(), "/later");
    let wait = s.app.next_script_timer_in().unwrap().as_secs();
    assert!((28..=30).contains(&wait), "{wait}");
    // Never to a file.
    s.open("/out");
    assert_eq!(s.here(), "/out");
    assert!(s.app.status_text().starts_with("Blocked"));
    // Pages that go round in circles are stopped.
    for path in ["/round", "/again"] {
        s.open(path);
        let status = s.app.status_text();
        assert!(status.starts_with("Stopped"), "{path}: {status}");
        assert!(s.asked().len() < 80);
        s.asked.lock().unwrap().clear();
    }
}

#[test]
fn noscript_counts_only_with_scripts_off() {
    let mut s = site();
    s.open("/noscript");
    assert_eq!(s.here(), "/noscript");
    assert!(s.id("n").is_none());
    assert_eq!(s.p().color.r, 0);
    assert_eq!(s.asked(), ["/noscript"], "neither picture is loaded");

    let mut s = site();
    let mut settings = s.f.settings();
    settings.javascript = false;
    s.f.set_settings(settings);
    s.app = BrowserApp::with_fetcher(s.f.clone());
    s.app.set_size(1000.0, 800.0);
    s.open("/noscript");
    assert_eq!(s.here(), "/new/");
}

#[test]
fn style_sheets_and_scripts_that_come_later() {
    let mut s = site();
    s.open("/sheets");
    let p = s.id("p").unwrap();
    let r = s.app.rendering().unwrap();
    let p = r.layout.find(p).map(|b| b.dims.border_box());
    // Loaded for print and then switched to all; preloaded and then used.
    let p = p.unwrap();
    assert_eq!((p.width, p.height), (111.0, 77.0));
    assert_eq!(s.p().color.r, 1);
    assert_eq!(s.log(), "failed");
    s.click("dark");
    assert_eq!(s.p().color.r, 9);
    s.click("off");
    assert_eq!(s.p().color.r, 0);
    s.click("add");
    let mut log: Vec<String> = s.log().split(' ').map(str::to_string).collect();
    log.sort();
    assert_eq!(log, ["failed", "none", "ran", "script", "sheet"]);
    assert_eq!(s.p().padding[3].resolve(0.0), Some(13.0));
    // Each file once.
    let mut asked = s.asked();
    asked.retain(|a| a.ends_with(".css") && a != "/pre.css");
    asked.sort();
    assert_eq!(
        asked,
        [
            "/added.css",
            "/dark.css",
            "/late.css",
            "/light.css",
            "/missing.css"
        ]
    );
}

#[test]
fn a_page_built_by_a_module() {
    let mut s = site();
    s.open("/app");
    let doc = &s.app.page.as_ref().unwrap().styled.doc;
    assert_eq!(
        doc.text_content(s.id("root").unwrap()),
        "built by /lib/hello.js, then more"
    );
    assert_eq!(s.app.page.as_ref().unwrap().title, "Loaded once");
    assert_eq!(
        s.asked(),
        ["/app", "/app.js", "/lib/hello.js", "/lib/more.js"]
    );
    // One whose module fails says why nothing is there.
    s.open("/broken");
    let status = s.app.status_text();
    assert!(
        status.starts_with("This page is empty: its script failed"),
        "{status}"
    );
    assert!(status.contains("/gone.js"), "{status}");
    s.open("/enhanced");
    assert!(!s.app.status_text().contains("empty"));
}

/// The pictures of a page are often here before the last of its modules.
#[test]
fn a_page_has_loaded_though_its_modules_come_last() {
    let mut s = site();
    let url = format!("{}/pictured", s.base);
    s.app.navigate_to(url.parse().unwrap());
    let job = s.app.take_fetch_job().unwrap();
    let page = coggg_browser::load_page_for(&s.f, &job.url, &job.options());
    s.app.finish_load(job.generation, page);
    let batch = s.app.take_image_batch().unwrap();
    let missing = ImageStatus::Failed("not there".into());
    s.app
        .finish_image(batch.generation, &batch.jobs[0].url, missing);
    assert_eq!(s.log(), "");
    headless::settle(&mut s.app, &s.f);
    headless::wait(&mut s.app, &s.f, 50.0);
    assert_eq!(s.log(), "loaded");
}
