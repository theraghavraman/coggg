//! A page is shown while it is still arriving (4.0). The server here sends a
//! page's parts, its style sheet and its script only when the test says so.

use coggg_browser::{load_page_for, Fetcher, Page};
use coggg_engine::forms;
use coggg_shell::app::{BrowserApp, Key, Mods};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use url::Url;

/// What a path sends, part by part; it ends when its sender is gone.
type Parts = Arc<Mutex<HashMap<String, Receiver<String>>>>;

struct Site {
    port: u16,
    parts: Parts,
    asked: Arc<Mutex<Vec<String>>>,
}

impl Site {
    fn new() -> Site {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let site = Site {
            port: l.local_addr().unwrap().port(),
            parts: Parts::default(),
            asked: Arc::default(),
        };
        let (parts, asked) = (site.parts.clone(), site.asked.clone());
        std::thread::spawn(move || {
            for s in l.incoming() {
                let Ok(mut s) = s else { continue };
                let (parts, asked) = (parts.clone(), asked.clone());
                std::thread::spawn(move || {
                    let mut head = Vec::new();
                    let mut b = [0u8; 1];
                    while !head.ends_with(b"\r\n\r\n") && s.read(&mut b).unwrap_or(0) == 1 {
                        head.push(b[0]);
                    }
                    let head = String::from_utf8_lossy(&head).into_owned();
                    let path = head.split_whitespace().nth(1).unwrap_or("/").to_string();
                    asked.lock().unwrap().push(path.clone());
                    let kind = match &path {
                        p if p.ends_with(".css") => "text/css",
                        p if p.ends_with(".js") => "text/javascript",
                        _ => "text/html; charset=utf-8",
                    };
                    let from = parts.lock().unwrap().remove(&path);
                    let _ = write!(
                        s,
                        "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nCache-Control: no-store\r\nConnection: close\r\nTransfer-Encoding: chunked\r\n\r\n"
                    );
                    for part in from.into_iter().flatten() {
                        if part == "BREAK" {
                            return;
                        }
                        let _ = write!(s, "{:x}\r\n{part}\r\n", part.len());
                    }
                    let _ = s.write_all(b"0\r\n\r\n");
                });
            }
        });
        site
    }

    /// A path whose parts the test sends.
    fn path(&self, path: &str) -> Sender<String> {
        let (tx, rx) = channel();
        self.parts.lock().unwrap().insert(path.into(), rx);
        tx
    }

    fn url(&self, path: &str) -> Url {
        Url::parse(&format!("http://127.0.0.1:{}{path}", self.port)).unwrap()
    }

    fn times(&self, path: &str) -> usize {
        let asked = self.asked.lock().unwrap();
        asked.iter().filter(|p| *p == path).count()
    }
}

/// A window that loads pages in the background, as the real one does.
struct Window {
    app: BrowserApp,
    fetcher: Fetcher,
    tx: Sender<(u64, bool, Page)>,
    rx: Receiver<(u64, bool, Page)>,
}

impl Window {
    fn new() -> Window {
        let fetcher = Fetcher::new();
        let mut app = BrowserApp::with_fetcher(fetcher.clone());
        app.set_size(800.0, 600.0);
        let (tx, rx) = channel();
        let mut w = Window {
            app,
            fetcher,
            tx,
            rx,
        };
        w.app.navigate_to(Url::parse("coggg://newtab").unwrap());
        w.next();
        w
    }

    /// Take in the next page, early or whole. Returns whether it is whole.
    fn next(&mut self) -> bool {
        self.within(10_000).expect("a page came")
    }

    fn within(&mut self, ms: u64) -> Option<bool> {
        while let Some(job) = self.app.take_fetch_job() {
            let (tx, fetcher) = (self.tx.clone(), self.fetcher.clone());
            std::thread::spawn(move || {
                let (early, n) = (tx.clone(), job.generation);
                let opts = job.options_with(move |p| {
                    let _ = early.send((n, false, p));
                });
                let page = load_page_for(&fetcher, &job.url, &opts);
                let _ = tx.send((n, true, page));
            });
        }
        match self.rx.recv_timeout(Duration::from_millis(ms)) {
            Ok((n, true, page)) => {
                self.app.finish_load(n, page);
                Some(true)
            }
            Ok((n, false, page)) => {
                self.app.show_early(n, page);
                Some(false)
            }
            Err(RecvTimeoutError::Timeout) => None,
            Err(e) => panic!("{e}"),
        }
    }

    /// Until the whole page is here.
    fn finish(&mut self) {
        while !self.next() {}
    }

    fn text(&self) -> String {
        let doc = &self.app.page.as_ref().unwrap().styled.doc;
        let body = doc.find_first("body").unwrap();
        doc.text_content(body)
    }
}

fn long(from: usize, to: usize) -> String {
    (from..to)
        .map(|i| format!("<p id=p{i} style='height:60px;margin:0'>Row {i}</p>\n"))
        .collect()
}

#[test]
fn a_slow_page_is_shown_bit_by_bit() {
    let site = Site::new();
    let page = site.path("/slow");
    let mut w = Window::new();
    let entries = w.app.nav.history.entries().len();
    w.app.navigate_to(site.url("/slow"));
    page.send("<!DOCTYPE html><title>Slow</title><body><p>First par".into())
        .unwrap();
    assert!(!w.next(), "shown early");
    // Cut where no word is broken.
    assert_eq!(w.text().trim(), "First");
    assert!(w.app.is_loading(), "and the rest is still coming");
    let shown = |w: &Window| w.app.page.as_ref().unwrap().url.path().to_string();
    assert_eq!(shown(&w), "/slow");
    assert_eq!(w.app.nav.history.entries().len(), entries + 1);
    page.send("agraph</p><p>Second</p><a hre".into()).unwrap();
    assert!(!w.next());
    assert_eq!(w.text().replace('\n', ""), "First paragraphSecond");
    page.send("f='/x'>Link</a><script>document.title = 'Ran'</script>".into())
        .unwrap();
    drop(page);
    w.finish();
    assert!(!w.app.is_loading());
    assert!(w.text().contains("Link"));
    assert_eq!(w.app.eval_script("document.title"), "Ran");
    // One page, one entry, one visit, one request.
    assert_eq!(w.app.nav.history.entries().len(), entries + 1);
    assert_eq!(site.times("/slow"), 1);
    assert_eq!(w.fetcher.profile().visits.len(), 1);
}

#[test]
fn a_quick_page_is_shown_once() {
    let site = Site::new();
    let page = site.path("/quick");
    page.send("<p>All of it</p>".into()).unwrap();
    drop(page);
    let mut w = Window::new();
    w.app.navigate_to(site.url("/quick"));
    assert!(w.next(), "the first page to come is the whole one");
}

#[test]
fn it_waits_for_its_styles_and_not_for_its_scripts() {
    let site = Site::new();
    let (page, sheet, script) = (site.path("/p"), site.path("/s.css"), site.path("/s.js"));
    let mut w = Window::new();
    w.app.navigate_to(site.url("/p"));
    page.send(
        "<link rel=stylesheet href=/s.css><script src=/s.js></script><p id=a>Text</p>\n".into(),
    )
    .unwrap();
    assert_eq!(w.within(700), None, "nobody sees it without its styles");
    assert_eq!(site.times("/s.js"), 1, "the script is on its way already");
    sheet.send("#a { color: rgb(255, 0, 0) }".into()).unwrap();
    drop(sheet);
    assert!(!w.next());
    let doc = &w.app.page.as_ref().unwrap().styled;
    let a = doc.doc.find_first("p").unwrap();
    assert_eq!(doc.styles.get(a).unwrap().color.r, 255);
    // The page has ended; its script hasn't come.
    page.send("<p>The end</p>".into()).unwrap();
    drop(page);
    assert!(!w.next());
    assert!(w.text().contains("The end"));
    script
        .send("document.title = 'By the script'".into())
        .unwrap();
    drop(script);
    w.finish();
    assert_eq!(w.app.eval_script("document.title"), "By the script");
    // Not kept in the cache, and still asked for only once.
    assert_eq!((site.times("/s.css"), site.times("/s.js")), (1, 1));
}

#[test]
fn what_the_user_does_meanwhile_stays() {
    let site = Site::new();
    let page = site.path("/form");
    let mut w = Window::new();
    w.app.navigate_to(site.url("/form"));
    let form = "<!DOCTYPE html><body><input name=q><input type=checkbox name=c>\
                <textarea name=t>old</textarea><input name=other value=x>";
    page.send(format!("{form}{}", long(0, 40))).unwrap();
    assert!(!w.next());
    let find = |w: &Window, tag: &str, i: usize| {
        let doc = &w.app.page.as_ref().unwrap().styled.doc;
        doc.find_all(tag)[i]
    };
    let field = find(&w, "input", 0);
    w.app.focus_control(field);
    for c in "abc".chars() {
        w.app.text_input(&c.to_string());
    }
    let tick = find(&w, "input", 1);
    w.app.focus_control(tick);
    w.app.key(Key::Space, Mods::default());
    w.app.focus_control(field);
    w.app.scroll_by(700.0);
    let at = w.app.scroll_y;
    assert!(at > 600.0);
    page.send(long(40, 80)).unwrap();
    assert!(!w.next());
    assert_eq!(w.app.scroll_y, at);
    drop(page);
    w.finish();
    assert_eq!(w.app.scroll_y, at, "the user reads on");
    let field = find(&w, "input", 0);
    assert_eq!(w.app.focused_control(), Some(field));
    let doc = &w.app.page.as_ref().unwrap().styled.doc;
    assert_eq!(forms::value(doc, field), "abc");
    assert!(forms::is_checked(doc, find(&w, "input", 1)));
    assert_eq!(forms::value(doc, find(&w, "textarea", 0)), "old");
    assert_eq!(forms::value(doc, find(&w, "input", 2)), "x");
    // And typing goes on where it was.
    w.app.text_input("d");
    assert_eq!(
        w.app.eval_script("document.querySelector('input').value"),
        "abcd"
    );
}

#[test]
fn a_heading_that_has_not_come_yet_is_gone_to_when_it_has() {
    let site = Site::new();
    let page = site.path("/long");
    let mut w = Window::new();
    let mut to = site.url("/long");
    to.set_fragment(Some("p60"));
    w.app.navigate_to(to);
    page.send(long(0, 40)).unwrap();
    assert!(!w.next());
    page.send(long(40, 90)).unwrap();
    drop(page);
    w.finish();
    let y = w.app.scroll_y;
    assert!((y - 3600.0).abs() < 20.0, "{y}");
    assert_eq!(w.app.page.as_ref().unwrap().url.fragment(), Some("p60"));
}

#[test]
fn stopped_or_broken_off_what_there_is_stays() {
    let site = Site::new();
    let (one, two) = (site.path("/one"), site.path("/two"));
    let mut w = Window::new();
    w.app.navigate_to(site.url("/one"));
    one.send("<p>Half of one</p>".into()).unwrap();
    assert!(!w.next());
    w.app.stop();
    assert!(!w.app.is_loading());
    assert!(w.text().contains("Half of one"));
    one.send("<p>The rest</p>".into()).unwrap();
    drop(one);
    assert!(w.next(), "it comes all the same");
    assert!(!w.text().contains("The rest"), "and nobody wants it now");
    // The connection breaks off.
    w.app.navigate_to(site.url("/two"));
    two.send("<p>Half of two</p>".into()).unwrap();
    assert!(!w.next());
    two.send("BREAK".into()).unwrap();
    w.finish();
    assert!(w.text().contains("Half of two"), "{}", w.text());
    let said = w.app.status_message.clone().unwrap();
    assert!(said.starts_with("Only part of the page arrived"), "{said}");
    // Back goes to the page before it.
    let again = site.path("/one");
    again.send("<p>One again</p>".into()).unwrap();
    drop(again);
    w.app.request(coggg_browser::NavRequest::Back);
    w.finish();
    assert!(w.text().contains("One again"));
}

#[test]
fn another_page_can_be_opened_from_one_that_is_arriving() {
    let site = Site::new();
    let (one, two) = (site.path("/one"), site.path("/two"));
    let mut w = Window::new();
    w.app.navigate_to(site.url("/one"));
    one.send("<p>One</p>".into()).unwrap();
    assert!(!w.next());
    w.app.navigate_to(site.url("/two"));
    two.send("<p>Two</p>".into()).unwrap();
    drop(two);
    drop(one);
    let until = Instant::now() + Duration::from_secs(10);
    while w.app.is_loading() && Instant::now() < until {
        w.within(100);
    }
    while w.within(300).is_some() {}
    assert_eq!(w.text().trim(), "Two");
}

#[test]
fn nothing_to_see_is_not_shown() {
    let site = Site::new();
    let page = site.path("/app");
    let mut w = Window::new();
    w.app.navigate_to(site.url("/app"));
    page.send("<title>App</title><div id=root></div><script>let a = 'x'</script>".into())
        .unwrap();
    assert_eq!(w.within(800), None, "the page before stays");
    drop(page);
    assert!(w.next());
}
