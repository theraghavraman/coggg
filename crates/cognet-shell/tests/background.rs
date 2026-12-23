//! What runs beside a page (3.2): WebSockets.

use cognet_browser::Fetcher;
use cognet_shell::app::BrowserApp;
use cognet_shell::headless;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

/// A frame as servers send them.
fn frame(first: u8, body: &[u8]) -> Vec<u8> {
    let mut out = vec![first];
    match body.len() {
        n if n < 126 => out.push(n as u8),
        n if n < 65536 => {
            out.push(126);
            out.extend((n as u16).to_be_bytes());
        }
        n => {
            out.push(127);
            out.extend((n as u64).to_be_bytes());
        }
    }
    out.extend(body);
    out
}

/// The next frame of the client: its kind and content.
fn next(s: &mut TcpStream) -> Option<(u8, Vec<u8>)> {
    let mut head = [0; 2];
    s.read_exact(&mut head).ok()?;
    assert!(head[1] & 0x80 != 0, "clients mask what they send");
    let len = match head[1] & 127 {
        126 => {
            let mut n = [0; 2];
            s.read_exact(&mut n).ok()?;
            u16::from_be_bytes(n) as usize
        }
        127 => {
            let mut n = [0; 8];
            s.read_exact(&mut n).ok()?;
            u64::from_be_bytes(n) as usize
        }
        n => n as usize,
    };
    let mut mask = [0; 4];
    s.read_exact(&mut mask).ok()?;
    let mut body = vec![0; len];
    s.read_exact(&mut body).ok()?;
    for (i, b) in body.iter_mut().enumerate() {
        *b ^= mask[i % 4];
    }
    Some((head[0] & 15, body))
}

fn base64(b: &[u8]) -> String {
    let set: Vec<char> = ('A'..='Z').chain('a'..='z').chain('0'..='9').chain(['+', '/']).collect();
    let mut out = String::new();
    for c in b.chunks(3) {
        let n = c.iter().fold(0u32, |n, b| n << 8 | *b as u32) << (8 * (3 - c.len()));
        let part = |i: usize| if i <= c.len() { set[(n >> (18 - 6 * i) & 63) as usize] } else { '=' };
        out.extend((0..4).map(part));
    }
    out
}

/// Serves a page at `/` and talks WebSocket everywhere else.
fn server(page: &str) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let page = format!("<!DOCTYPE html><meta charset=utf-8>{page}");
    std::thread::spawn(move || {
        for s in listener.incoming().flatten() {
            let page = page.clone();
            std::thread::spawn(move || serve(s, &page));
        }
    });
    port
}

fn serve(mut s: TcpStream, page: &str) {
    let mut head = Vec::new();
    let mut byte = [0; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if s.read(&mut byte).unwrap_or(0) == 0 {
            return;
        }
        head.push(byte[0]);
    }
    let head = String::from_utf8(head).unwrap();
    let path = head.split(' ').nth(1).unwrap().to_string();
    let header = |k: &str| {
        head.lines()
            .find_map(|l| l.strip_prefix(k))
            .map(|v| v.trim().to_string())
    };
    let Some(key) = header("Sec-WebSocket-Key:") else {
        let answer = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nSet-Cookie: who=me\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}",
            page.len()
        );
        s.write_all(answer.as_bytes()).unwrap();
        return;
    };
    if path == "/no" {
        s.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n").unwrap();
        return;
    }
    let sum = ring::digest::digest(
        &ring::digest::SHA1_FOR_LEGACY_USE_ONLY,
        format!("{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11").as_bytes(),
    );
    let accept = base64(sum.as_ref());
    let protocol = header("Sec-WebSocket-Protocol:")
        .map(|p| format!("Sec-WebSocket-Protocol: {}\r\n", p.split(", ").last().unwrap()))
        .unwrap_or_default();
    s.write_all(
        format!("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n{protocol}\r\n").as_bytes(),
    )
    .unwrap();
    if path == "/greet" {
        let who = format!(
            "{}|{}",
            header("Origin:").unwrap_or_default(),
            header("Cookie:").unwrap_or_default()
        );
        s.write_all(&frame(0x81, who.as_bytes())).unwrap();
        // One message in three parts, with a ping in between.
        s.write_all(&frame(0x01, "gr".as_bytes())).unwrap();
        s.write_all(&frame(0x89, b"?")).unwrap();
        s.write_all(&frame(0x00, "ü".as_bytes())).unwrap();
        s.write_all(&frame(0x80, "ße".as_bytes())).unwrap();
        assert_eq!(next(&mut s), Some((10, b"?".to_vec())), "a ping is answered");
        s.write_all(&frame(0x88, &[&4001u16.to_be_bytes()[..], b"enough"].concat())).unwrap();
        assert_eq!(next(&mut s).map(|f| f.0), Some(8));
        return;
    }
    if path == "/rude" {
        return;
    }
    // Everything else sends back what it gets.
    while let Some((op, body)) = next(&mut s) {
        let _ = s.write_all(&frame(0x80 | op, &body));
        if op == 8 {
            return;
        }
    }
}

struct Page {
    app: BrowserApp,
    fetcher: Fetcher,
}

fn open(html: &str) -> (Page, u16) {
    let port = server(html);
    let fetcher = Fetcher::new();
    let mut app = BrowserApp::with_fetcher(fetcher.clone());
    app.set_size(800.0, 600.0);
    headless::type_address(&mut app, &fetcher, &format!("http://127.0.0.1:{port}/"));
    (Page { app, fetcher }, port)
}

impl Page {
    fn eval(&mut self, code: &str) -> String {
        let r = self.app.eval_script(code);
        headless::settle(&mut self.app, &self.fetcher);
        r
    }

    /// The value of an expression once it is what is expected, or what it is
    /// after some seconds.
    fn becomes(&mut self, code: &str, want: &str) {
        let until = Instant::now() + Duration::from_secs(10);
        loop {
            let got = self.eval(code);
            if got == want {
                return;
            }
            assert!(Instant::now() < until, "{code} is {got:?}, not {want:?}");
            self.app.mail().wait(Duration::from_millis(50));
        }
    }
}

const LOG: &str = "<script>const l = []; const listen = (w) => { w.onopen = () => l.push('open ' + w.protocol); w.onmessage = (e) => l.push('got ' + (typeof e.data === 'string' ? e.data : new Uint8Array(e.data).join())); w.onerror = () => l.push('error'); w.onclose = (e) => l.push('closed ' + [e.code, e.reason, e.wasClean]); return w; };</script>";

#[test]
fn a_socket_sends_and_receives() {
    let (mut p, port) = open(&format!("{LOG}<script>const w = listen(new WebSocket('/echo', ['a', 'b'])); w.binaryType = 'arraybuffer';</script>"));
    p.becomes("l.join('; ')", "open b");
    assert_eq!(p.eval("w.url"), format!("ws://127.0.0.1:{port}/echo"));
    p.eval("w.send('häl'); w.send(new Uint8Array([1, 2, 255])); w.send('x'.repeat(100000)); w.send(new Uint8Array(70000).fill(7))");
    p.becomes("l.map((s) => s.slice(0, 20) + s.length).join('; ')", "open b6; got häl7; got 1,2,25511; got xxxxxxxxxxxxxxxx100004; got 7,7,7,7,7,7,7,7,140003");
    p.becomes("w.bufferedAmount", "0");
    p.eval("l.length = 0; w.close(3001, 'bye')");
    assert_eq!(p.eval("w.readyState > 1"), "true");
    p.becomes("l.join('; ') + w.readyState", "closed 3001,bye,true3");
    assert!(!p.app.has_beside(), "nothing is left of it");
}

#[test]
fn the_server_learns_who_asks_and_may_say_goodbye() {
    let (mut p, port) = open(&format!("{LOG}<script>const w = listen(new WebSocket('/greet'));</script>"));
    p.becomes(
        "l.join('; ')",
        &format!("open ; got http://127.0.0.1:{port}|who=me; got grüße; closed 4001,enough,true"),
    );
}

#[test]
fn a_socket_that_fails_says_so() {
    let (mut p, _) = open(&format!("{LOG}<script>for (const u of ['/no', 'ws://127.0.0.1:1/']) listen(new WebSocket(u));</script>"));
    p.becomes("l.join('; ')", "error; closed 1006,,false; error; closed 1006,,false");
    p.eval("l.length = 0; listen(new WebSocket('/rude'))");
    p.becomes("l.join('; ')", "open ; error; closed 1006,,false");
    for (code, name) in [
        ("new WebSocket('ftp://a/')", "SyntaxError"),
        ("new WebSocket('/a#b')", "SyntaxError"),
        ("new WebSocket('/a', ['x', 'x'])", "SyntaxError"),
        ("new WebSocket('/echo').send('early')", "InvalidStateError"),
        ("new WebSocket('/echo').close(1001)", "InvalidAccessError"),
    ] {
        let got = p.eval(&format!("try {{ {code}; 'nothing' }} catch (e) {{ e.name }}"));
        assert_eq!(got, name, "{code}");
    }
}

#[test]
fn sockets_end_with_their_page() {
    let (mut p, _) = open(&format!("{LOG}<script>const w = listen(new WebSocket('/echo'));</script>"));
    p.becomes("l.join('; ')", "open ");
    headless::type_address(&mut p.app, &p.fetcher, "cognet://demo/index.html");
    assert!(!p.app.has_beside());
}
