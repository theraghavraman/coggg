//! `coggg cdp` (5.4): the DevTools protocol as Puppeteer and Playwright
//! speak it, over a real socket.

use coggg_browser::extensions::Json;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Child, Command, Stdio};

struct Server {
    child: Child,
    port: u16,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn start() -> Server {
    let mut child = Command::new(env!("CARGO_BIN_EXE_coggg"))
        .args(["cdp", "--port", "0", "--one-process"])
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut err = BufReader::new(child.stderr.take().unwrap());
    let mut port = 0;
    for _ in 0..20 {
        let mut line = String::new();
        if err.read_line(&mut line).unwrap() == 0 {
            break;
        }
        if let Some(rest) = line
            .trim()
            .strip_prefix("DevTools listening on ws://127.0.0.1:")
        {
            port = rest.split('/').next().unwrap().parse().unwrap();
            break;
        }
    }
    assert!(port > 0, "no DevTools line");
    // Keep reading standard error so the server never waits on it.
    std::thread::spawn(move || {
        let mut sink = Vec::new();
        let _ = err.read_to_end(&mut sink);
    });
    Server { child, port }
}

fn http(port: u16, path: &str, extra: &str) -> String {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    write!(
        s,
        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{extra}\r\n"
    )
    .unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).unwrap();
    out
}

struct Socket(TcpStream, u64);

impl Socket {
    fn open(port: u16, path: &str) -> Socket {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(
            s,
            "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
        )
        .unwrap();
        let mut head = Vec::new();
        let mut b = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") {
            s.read_exact(&mut b).unwrap();
            head.push(b[0]);
        }
        let head = String::from_utf8(head).unwrap();
        assert!(head.starts_with("HTTP/1.1 101"), "{head}");
        assert!(head.contains("s3pPLMBiTxaQ9kYGzzhZRbK+xOo="), "{head}");
        Socket(s, 0)
    }

    fn send(&mut self, session: Option<&str>, method: &str, params: &str) -> u64 {
        self.1 += 1;
        let session = session.map_or(String::new(), |s| format!(",\"sessionId\":\"{s}\""));
        let text = format!(
            "{{\"id\":{},\"method\":\"{method}\",\"params\":{params}{session}}}",
            self.1
        );
        // Masked, as clients send.
        let body = text.as_bytes();
        let mask = [7u8, 1, 9, 3];
        let mut f = vec![0x81];
        if body.len() < 126 {
            f.push(0x80 | body.len() as u8);
        } else {
            f.push(0x80 | 126);
            f.extend_from_slice(&(body.len() as u16).to_be_bytes());
        }
        f.extend_from_slice(&mask);
        f.extend(body.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
        self.0.write_all(&f).unwrap();
        self.1
    }

    fn next(&mut self) -> Json {
        let mut h = [0u8; 2];
        self.0.read_exact(&mut h).unwrap();
        let mut len = (h[1] & 0x7F) as usize;
        if len == 126 {
            let mut b = [0u8; 2];
            self.0.read_exact(&mut b).unwrap();
            len = u16::from_be_bytes(b) as usize;
        } else if len == 127 {
            let mut b = [0u8; 8];
            self.0.read_exact(&mut b).unwrap();
            len = u64::from_be_bytes(b) as usize;
        }
        let mut body = vec![0u8; len];
        self.0.read_exact(&mut body).unwrap();
        Json::parse(&String::from_utf8(body).unwrap()).unwrap()
    }

    /// Send, and gather what comes until the answer: the events, then it.
    fn ask(&mut self, session: Option<&str>, method: &str, params: &str) -> (Vec<Json>, Json) {
        let id = self.send(session, method, params);
        let mut events = Vec::new();
        loop {
            let m = self.next();
            if m.get("id").number() == Some(id as f64) {
                return (events, m);
            }
            events.push(m);
        }
    }
}

fn named<'a>(events: &'a [Json], method: &str) -> Vec<&'a Json> {
    events
        .iter()
        .filter(|e| e.get("method").text() == Some(method))
        .collect()
}

#[test]
fn json_endpoints_answer_and_strangers_are_turned_away() {
    let s = start();
    let v = http(s.port, "/json/version", "");
    assert!(v.starts_with("HTTP/1.1 200"), "{v}");
    assert!(v.contains("\"Browser\":\"CoGgg/"), "{v}");
    assert!(v.contains("/devtools/browser/"), "{v}");
    let l = http(s.port, "/json/list", "");
    assert!(l.contains("\"type\":\"page\""), "{l}");
    // A name that only leads here, as a site could make one.
    let mut c = TcpStream::connect(("127.0.0.1", s.port)).unwrap();
    write!(
        c,
        "GET /json/version HTTP/1.1\r\nHost: evil.example:{}\r\n\r\n",
        s.port
    )
    .unwrap();
    let mut out = String::new();
    c.read_to_string(&mut out).unwrap();
    assert!(out.starts_with("HTTP/1.1 500"), "{out}");
    // A web page may not open the socket.
    let w = http(
        s.port,
        "/devtools/browser/x",
        "Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nOrigin: https://evil.example\r\n",
    );
    assert!(w.starts_with("HTTP/1.1 403"), "{w}");
}

#[test]
fn a_program_drives_a_page_as_puppeteer_does() {
    let s = start();
    let dir = std::env::temp_dir().join(format!("coggg-devtools-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let page = dir.join("page.html");
    std::fs::write(
        &page,
        "<!doctype html><title>Hello</title><h1 id=h>Hi</h1><button id=b onclick=\"document.title='Pressed'\">Press</button>",
    )
    .unwrap();
    let mut ws = Socket::open(s.port, "/devtools/browser/x");
    let (_, v) = ws.ask(None, "Browser.getVersion", "{}");
    assert!(v
        .at(&["result", "product"])
        .text()
        .unwrap()
        .starts_with("CoGgg/"));
    let (events, _) = ws.ask(None, "Target.setDiscoverTargets", "{\"discover\":true}");
    let created = named(&events, "Target.targetCreated");
    assert_eq!(created.len(), 2, "a tab and its page");
    // Tabs first, as Puppeteer asks, then the tab's page.
    let (events, _) = ws.ask(
        None,
        "Target.setAutoAttach",
        r#"{"autoAttach":true,"waitForDebuggerOnStart":true,"flatten":true,"filter":[{"type":"page","exclude":true},{}]}"#,
    );
    let tab = named(&events, "Target.attachedToTarget");
    assert_eq!(tab.len(), 1);
    assert_eq!(
        tab[0].at(&["params", "targetInfo", "type"]).text(),
        Some("tab")
    );
    let tab_session = tab[0]
        .at(&["params", "sessionId"])
        .text()
        .unwrap()
        .to_string();
    let (events, _) = ws.ask(
        Some(&tab_session),
        "Target.setAutoAttach",
        r#"{"autoAttach":true,"waitForDebuggerOnStart":true,"flatten":true,"filter":[{}]}"#,
    );
    let attached = named(&events, "Target.attachedToTarget");
    assert_eq!(
        attached[0].get("sessionId").text(),
        Some(tab_session.as_str())
    );
    assert_eq!(
        attached[0].at(&["params", "targetInfo", "type"]).text(),
        Some("page")
    );
    let ps = attached[0]
        .at(&["params", "sessionId"])
        .text()
        .unwrap()
        .to_string();
    let ps = Some(ps.as_str());
    let (_, tree) = ws.ask(ps, "Page.getFrameTree", "{}");
    let frame = tree
        .at(&["result", "frameTree", "frame", "id"])
        .text()
        .unwrap()
        .to_string();
    let (events, _) = ws.ask(ps, "Runtime.enable", "{}");
    assert_eq!(named(&events, "Runtime.executionContextCreated").len(), 1);
    let url = Json::Text(url::Url::from_file_path(&page).unwrap().to_string());
    let (events, nav) = ws.ask(ps, "Page.navigate", &format!("{{\"url\":{url}}}"));
    assert_eq!(nav.at(&["result", "frameId"]).text(), Some(frame.as_str()));
    let loader = nav.at(&["result", "loaderId"]).text().unwrap();
    let life: Vec<&str> = named(&events, "Page.lifecycleEvent")
        .iter()
        .filter(|e| e.at(&["params", "loaderId"]).text() == Some(loader))
        .filter_map(|e| e.at(&["params", "name"]).text())
        .collect();
    for want in ["init", "DOMContentLoaded", "load"] {
        assert!(life.contains(&want), "no {want} in {life:?}");
    }
    assert_eq!(named(&events, "Page.frameNavigated").len(), 1);
    let (_, title) = ws.ask(
        ps,
        "Runtime.evaluate",
        r#"{"expression":"document.title","returnByValue":true}"#,
    );
    assert_eq!(
        title.at(&["result", "result", "value"]).text(),
        Some("Hello")
    );
    // An object kept by id, and a function called on it.
    let (_, h) = ws.ask(
        ps,
        "Runtime.evaluate",
        r#"{"expression":"document.getElementById('b')"}"#,
    );
    let button = h.at(&["result", "result"]);
    assert_eq!(button.get("subtype").text(), Some("node"));
    let id = button.get("objectId").text().unwrap();
    let (_, q) = ws.ask(
        ps,
        "DOM.getContentQuads",
        &format!("{{\"objectId\":\"{id}\"}}"),
    );
    let quad = q.at(&["result", "quads"]).list()[0].list().to_vec();
    let (x, y) = (
        (quad[0].number().unwrap() + quad[2].number().unwrap()) / 2.0,
        (quad[1].number().unwrap() + quad[5].number().unwrap()) / 2.0,
    );
    for kind in ["mouseMoved", "mousePressed", "mouseReleased"] {
        ws.ask(
            ps,
            "Input.dispatchMouseEvent",
            &format!(
                "{{\"type\":\"{kind}\",\"x\":{x},\"y\":{y},\"button\":\"left\",\"clickCount\":1}}"
            ),
        );
    }
    let (_, f) = ws.ask(
        ps,
        "Runtime.callFunctionOn",
        &format!(
            r#"{{"functionDeclaration":"async function(){{ await null; return [document.title, this.textContent]; }}","objectId":"{id}","returnByValue":true,"awaitPromise":true}}"#
        ),
    );
    let got = f.at(&["result", "result", "value"]).list().to_vec();
    assert_eq!(got[0].text(), Some("Pressed"));
    assert_eq!(got[1].text(), Some("Press"));
    let (_, e) = ws.ask(
        ps,
        "Runtime.evaluate",
        r#"{"expression":"throw new Error('boom')"}"#,
    );
    let ex = e.at(&["result", "exceptionDetails", "exception", "description"]);
    assert!(ex.text().unwrap().contains("boom"));
    let (_, shot) = ws.ask(ps, "Page.captureScreenshot", r#"{"format":"png"}"#);
    let data = shot.at(&["result", "data"]).text().unwrap();
    assert!(data.starts_with("iVBORw0KGgo"));
    let (_, pdf) = ws.ask(ps, "Page.printToPDF", "{}");
    assert!(pdf
        .at(&["result", "data"])
        .text()
        .unwrap()
        .starts_with("JVBERi0"));
    let (_, unknown) = ws.ask(ps, "No.suchMethod", "{}");
    assert_eq!(unknown.at(&["error", "code"]).number(), Some(-32601.0));
}
