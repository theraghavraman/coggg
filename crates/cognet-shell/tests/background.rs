//! What runs beside a page (3.2): WebSockets, workers, ports and channels.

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

type Files = Vec<(&'static str, String)>;

/// Serves a page at `/`, files at their names, and talks WebSocket.
fn server(page: &str, files: Files) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let page = format!("<!DOCTYPE html><meta charset=utf-8>{page}");
    std::thread::spawn(move || {
        for s in listener.incoming().flatten() {
            let (page, files) = (page.clone(), files.clone());
            std::thread::spawn(move || serve(s, &page, &files));
        }
    });
    port
}

fn serve(mut s: TcpStream, page: &str, files: &Files) {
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
        let (status, kind, body) = match files.iter().find(|f| f.0 == path) {
            Some(f) => ("200 OK", "text/javascript", f.1.as_str()),
            None if path == "/" || path == "/other" => ("200 OK", "text/html", page),
            None => ("404 Not Found", "text/plain", "no"),
        };
        let answer = format!(
            "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nSet-Cookie: who=me\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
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
    open_with(html, Vec::new())
}

fn open_with(html: &str, files: Files) -> (Page, u16) {
    let port = server(html, files);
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

/// Asks a worker and notes what it says.
const ASK: &str = "<script>const l = []; const say = (t) => { l.push(t); }; const make = (code, o) => { const w = new Worker(URL.createObjectURL(new Blob([code], { type: 'text/javascript' })), o); w.onmessage = (e) => say(e.data); w.onerror = (e) => say('error ' + e.message); return w; };</script>";

#[test]
fn a_worker_works_while_the_page_goes_on() {
    let files: Files = vec![
        ("/w.js", "importScripts('/lib.js'); onmessage = (e) => { let n = 0; for (let i = 0; i < e.data; i++) n += i; postMessage([twice(n), self.name, location.pathname, typeof window, typeof document, self instanceof DedicatedWorkerGlobalScope]); };".into()),
        ("/lib.js", "function twice(x) { return 2 * x; }".into()),
        ("/m.js", "import { three } from './n.js'; postMessage(three + import.meta.url.slice(-5)); const { four } = await import('./f.js'); postMessage(four);".into()),
        ("/n.js", "export const three = 'three';".into()),
        ("/f.js", "export const four = 4;".into()),
        ("/bad.js", "nothing.here;".into()),
    ];
    let (mut p, _) = open_with(
        &format!("{ASK}<script>
         const w = new Worker('w.js', {{ name: 'joe' }}); w.onmessage = (e) => say(e.data.join());
         w.postMessage(5000000); say('first');
         </script>"),
        files,
    );
    p.becomes(
        "l.join(' | ')",
        "first | 24999995000000,joe,/w.js,undefined,undefined,true",
    );
    p.eval("l.length = 0; const m = new Worker('/m.js', { type: 'module' }); m.onmessage = (e) => say(e.data)");
    p.becomes("l.join(' | ')", "three/m.js | 4");
    p.eval("l.length = 0; const b = new Worker('/bad.js'); b.onerror = (e) => { say(e.message + ' ' + e.filename.slice(-7) + ':' + e.lineno); e.preventDefault(); }; const g = new Worker('/gone.js'); g.onerror = (e) => say('gone ' + e.type)");
    p.becomes(
        "l.sort().join(' | ')",
        "Uncaught ReferenceError: nothing is not defined /bad.js:1 | gone error",
    );
    let r = p.eval("try { new Worker('https://example.com/w.js'); 'no' } catch (e) { e.name }");
    assert_eq!(r, "SecurityError");
    p.eval("w.terminate(); m.terminate(); b.terminate()");
    assert!(!p.app.has_beside());
}

#[test]
fn values_reach_a_worker_whole() {
    let (mut p, _) = open(&format!("{ASK}<script>
        const w = make('onmessage = (e) => postMessage(e.data)');
        const ask = (v, t) => new Promise((ok) => {{ w.onmessage = (e) => ok(e.data); w.postMessage(v, t); }});
        const show = (v) => Object.prototype.toString.call(v).slice(8, -1);
        </script>"));
    let cases = [
        ("[1, -0, NaN, Infinity, 'ü\\ud800', null, undefined, true, 12n]", "[Object.is(v[1], -0), v.length, v[4] === 'ü\\ud800', v.map((x) => typeof x + (typeof x === 'string' ? '' : x))].join()", "true,9,true,number1,number0,numberNaN,numberInfinity,string,objectnull,undefinedundefined,booleantrue,bigint12"),
        ("{ a: { b: [1, , 3] }, 'x y': new Date(5) }", "JSON.stringify(v) + (1 in v.a.b)", "{\"a\":{\"b\":[1,null,3]},\"x y\":\"1970-01-01T00:00:00.005Z\"}false"),
        ("new Map([['k', new Set([1, 'two'])], [{}, /a+/gi]])", "show(v) + v.size + [...v.get('k')] + [...v.values()][1]", "Map21,two/a+/gi"),
        ("(() => { const a = { n: 1 }; a.self = a; a.both = [a, a]; return a; })()", "(v.self === v) + ' ' + (v.both[0] === v.both[1])", "true true"),
        ("new RangeError('far', { cause: 7 })", "(v instanceof RangeError) + v.message + v.cause", "truefar7"),
        ("(() => { const b = new Uint8Array([1, 2, 3, 4]).buffer; return [new Uint16Array(b, 2), new DataView(b), new Float64Array([1.5])]; })()", "[v[0].length, v[0][0], v[0].buffer === v[1].buffer, v[2][0]].join()", "1,1027,true,1.5"),
        ("new File(['hi'], 'a.txt', { type: 'text/plain' })", "show(v) + v.name + v.size + v.type", "Filea.txt2text/plain"),
        ("new ImageData(new Uint8ClampedArray([1, 2, 3, 4]), 1, 1)", "String(v instanceof ImageData) + v.width + v.data.join()", "true11,2,3,4"),
        ("Object(5)", "show(v) + v", "Number5"),
    ];
    for (value, look, want) in cases {
        p.eval(&format!("globalThis.r = '-'; ask({value}).then((v) => {{ r = {look}; }})"));
        p.becomes("r", want);
    }
    // What moves is gone here and there whole.
    p.eval("globalThis.r = '-'; const b = new ArrayBuffer(1000000); new Uint8Array(b)[999999] = 9; ask({ b }, [b]).then((v) => { r = [b.byteLength, b.detached, v.b.byteLength, new Uint8Array(v.b)[999999]].join(); })");
    p.becomes("r", "0,true,1000000,9");
    for bad in ["() => 1", "document.body", "Symbol('x')", "{ f() {} }", "new WeakMap()"] {
        let r = p.eval(&format!(
            "try {{ w.postMessage({bad}); 'went' }} catch (e) {{ e.name }}"
        ));
        assert_eq!(r, "DataCloneError", "{bad}");
    }
}

#[test]
fn ports_and_channels_lead_to_other_threads() {
    let (mut p, _) = open(&format!("{ASK}<script>
        const w = make(`onmessage = (e) => {{ const port = e.ports[0]; port.onmessage = (m) => port.postMessage(m.data * 2); port.postMessage('hello'); }};
            const b = new BroadcastChannel('news'); b.onmessage = (e) => b.postMessage('heard ' + e.data);`);
        const c = new MessageChannel();
        c.port1.onmessage = (e) => say(e.data);
        c.port1.postMessage(20);
        w.postMessage('take this', [c.port2]);
        c.port1.postMessage(21);
        </script>"));
    p.becomes("l.join()", "hello,40,42");
    p.eval("l.length = 0; const b = new BroadcastChannel('news'); b.onmessage = (e) => say(e.data); b.postMessage('it')");
    p.becomes("l.join()", "heard it");
    // Two workers talk to each other directly.
    p.eval("l.length = 0; const d = new MessageChannel();
        const one = make('onmessage = (e) => { e.data.onmessage = (m) => postMessage(\"one got \" + m.data); }');
        const two = make('onmessage = (e) => e.data.postMessage(\"from two\")');
        one.postMessage(d.port1, [d.port1]); two.postMessage(d.port2, [d.port2]);");
    p.becomes("l.join()", "one got from two");
}

#[test]
fn a_worker_draws_fetches_and_connects() {
    let (mut p, _) = open_with(
        &format!("{ASK}<canvas id=c width=50 height=50></canvas><script>
        const o = c.transferControlToOffscreen();
        const w = make(`onmessage = async (e) => {{
            const x = e.data.getContext('2d'); x.fillStyle = 'red'; x.fillRect(0, 0, 50, 50);
            x.font = '10px sans-serif'; postMessage(x.measureText('abc').width > 5);
            const r = await fetch('/data'); postMessage(await r.text());
            const s = new WebSocket('/echo'); s.onopen = () => s.send('hi'); s.onmessage = (m) => {{ postMessage(m.data + ' ' + new URL(s.url).pathname); s.close(); }};
            setTimeout(() => postMessage('later'), 30);
        }}`);
        w.postMessage(o, [o]);
        </script>"),
        vec![("/data", "some text".into())],
    );
    p.becomes(
        "l.slice().sort().join()",
        "hi /echo,later,some text,true",
    );
    let shot = headless::frame(&mut p.app, 800, 600);
    let r = p.app.page_rect();
    let q = shot.pixmap.pixel(r.x as u32 + 20, r.y as u32 + 20).unwrap();
    assert_eq!((q.red(), q.green()), (255, 0), "drawn by the worker");
}

#[test]
fn an_endless_worker_ends_with_its_page() {
    let (mut p, _) = open(&format!(
        "{ASK}<script>let w; const go = () => {{ w = make('postMessage(1); for (;;);'); }};</script>"
    ));
    p.app.eval_script("go()");
    let until = Instant::now() + Duration::from_secs(5);
    while p.app.eval_script("l.length") != "1" {
        assert!(Instant::now() < until);
        p.app.mail().wait(Duration::from_millis(20));
        p.app.read_mail();
    }
    // The page answers all the while.
    assert_eq!(p.app.eval_script("1 + 1"), "2");
    assert!(p.app.mail().is_expected());
    p.app.eval_script("w.terminate()");
    let until = Instant::now() + Duration::from_secs(5);
    while p.app.mail().is_expected() {
        assert!(Instant::now() < until, "the thread is still there");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn pages_share_a_worker() {
    let (mut p, port) = open_with(
        "<script>const l = []; const s = new SharedWorker('/s.js', 'one'); s.port.onmessage = (e) => l.push(e.data); s.port.postMessage('x');</script>",
        vec![("/s.js", "let n = 0; onconnect = (e) => { const p = e.ports[0]; const me = ++n; p.onmessage = (m) => p.postMessage(m.data + me + ' of ' + n); };".into())],
    );
    p.becomes("l.join()", "x1 of 1");
    p.app.open_new_tab();
    headless::type_address(
        &mut p.app,
        &p.fetcher,
        &format!("http://127.0.0.1:{port}/other"),
    );
    p.becomes("l.join()", "x2 of 2");
}
