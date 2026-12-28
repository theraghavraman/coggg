//! What runs beside a page (3.2): WebSockets, workers, ports and channels.

use coggg_browser::Fetcher;
use coggg_shell::app::BrowserApp;
use coggg_shell::headless;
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
    let set: Vec<char> = ('A'..='Z')
        .chain('a'..='z')
        .chain('0'..='9')
        .chain(['+', '/'])
        .collect();
    let mut out = String::new();
    for c in b.chunks(3) {
        let n = c.iter().fold(0u32, |n, b| n << 8 | *b as u32) << (8 * (3 - c.len()));
        let part = |i: usize| {
            if i <= c.len() {
                set[(n >> (18 - 6 * i) & 63) as usize]
            } else {
                '='
            }
        };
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
        s.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n")
            .unwrap();
        return;
    }
    let sum = ring::digest::digest(
        &ring::digest::SHA1_FOR_LEGACY_USE_ONLY,
        format!("{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11").as_bytes(),
    );
    let accept = base64(sum.as_ref());
    let protocol = header("Sec-WebSocket-Protocol:")
        .map(|p| {
            format!(
                "Sec-WebSocket-Protocol: {}\r\n",
                p.split(", ").last().unwrap()
            )
        })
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
        assert_eq!(
            next(&mut s),
            Some((10, b"?".to_vec())),
            "a ping is answered"
        );
        s.write_all(&frame(
            0x88,
            &[&4001u16.to_be_bytes()[..], b"enough"].concat(),
        ))
        .unwrap();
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
    p.becomes(
        "l.map((s) => s.slice(0, 20) + s.length).join('; ')",
        "open b6; got häl7; got 1,2,25511; got xxxxxxxxxxxxxxxx100004; got 7,7,7,7,7,7,7,7,140003",
    );
    p.becomes("w.bufferedAmount", "0");
    p.eval("l.length = 0; w.close(3001, 'bye')");
    assert_eq!(p.eval("w.readyState > 1"), "true");
    p.becomes("l.join('; ') + w.readyState", "closed 3001,bye,true3");
    assert!(!p.app.has_beside(), "nothing is left of it");
}

#[test]
fn the_server_learns_who_asks_and_may_say_goodbye() {
    let (mut p, port) = open(&format!(
        "{LOG}<script>const w = listen(new WebSocket('/greet'));</script>"
    ));
    p.becomes(
        "l.join('; ')",
        &format!("open ; got http://127.0.0.1:{port}|who=me; got grüße; closed 4001,enough,true"),
    );
}

#[test]
fn a_socket_that_fails_says_so() {
    let (mut p, _) = open(&format!("{LOG}<script>for (const u of ['/no', 'ws://127.0.0.1:1/']) listen(new WebSocket(u));</script>"));
    p.becomes(
        "l.join('; ')",
        "error; closed 1006,,false; error; closed 1006,,false",
    );
    p.eval("l.length = 0; listen(new WebSocket('/rude'))");
    p.becomes("l.join('; ')", "open ; error; closed 1006,,false");
    for (code, name) in [
        ("new WebSocket('ftp://a/')", "SyntaxError"),
        ("new WebSocket('/a#b')", "SyntaxError"),
        ("new WebSocket('/a', ['x', 'x'])", "SyntaxError"),
        ("new WebSocket('/echo').send('early')", "InvalidStateError"),
        ("new WebSocket('/echo').close(1001)", "InvalidAccessError"),
    ] {
        let got = p.eval(&format!(
            "try {{ {code}; 'nothing' }} catch (e) {{ e.name }}"
        ));
        assert_eq!(got, name, "{code}");
    }
}

#[test]
fn sockets_end_with_their_page() {
    let (mut p, _) = open(&format!(
        "{LOG}<script>const w = listen(new WebSocket('/echo'));</script>"
    ));
    p.becomes("l.join('; ')", "open ");
    headless::type_address(&mut p.app, &p.fetcher, "coggg://demo/index.html");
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
        &format!(
            "{ASK}<script>
         const w = new Worker('w.js', {{ name: 'joe' }}); w.onmessage = (e) => say(e.data.join());
         w.postMessage(5000000); say('first');
         </script>"
        ),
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

/// A worker that closes itself makes room for others.
#[test]
fn workers_come_and_go() {
    let (mut p, _) = open(&format!("{ASK}<script>
        const some = (n) => Promise.all(Array.from({{ length: n }}, () => new Promise((ok) => {{ const w = make('postMessage(1); close()'); w.onmessage = ok; w.onerror = () => say('none'); }})));
        (async () => {{ for (let i = 0; i < 5; i++) await some(20); say('all'); }})();
        </script>"));
    p.becomes("l.join()", "all");
    // The last of them may still be on its way out.
    let until = Instant::now() + Duration::from_secs(10);
    while p.app.has_beside() && Instant::now() < until {
        p.app.mail().wait(Duration::from_millis(50));
        p.eval("0");
    }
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
        p.eval(&format!(
            "globalThis.r = '-'; ask({value}).then((v) => {{ r = {look}; }})"
        ));
        p.becomes("r", want);
    }
    // What moves is gone here and there whole.
    p.eval("globalThis.r = '-'; const b = new ArrayBuffer(1000000); new Uint8Array(b)[999999] = 9; ask({ b }, [b]).then((v) => { r = [b.byteLength, b.detached, v.b.byteLength, new Uint8Array(v.b)[999999]].join(); })");
    p.becomes("r", "0,true,1000000,9");
    for bad in [
        "() => 1",
        "document.body",
        "Symbol('x')",
        "{ f() {} }",
        "new WeakMap()",
    ] {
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
    p.becomes("l.slice().sort().join()", "hi /echo,later,some text,true");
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

/// Databases with promises.
const DB: &str = "<script>
    const l = []; const say = (t) => { l.push(t); };
    const done = (r) => new Promise((ok, no) => { r.onsuccess = () => ok(r.result); r.onerror = (e) => { e.preventDefault(); no(r.error); }; });
    const over = (t) => new Promise((ok) => { t.oncomplete = () => ok('complete'); t.onabort = () => ok('abort ' + (t.error && t.error.name)); });
    const open = (name, version, up) => { const r = indexedDB.open(name, version); r.onupgradeneeded = (e) => up && up(r.result, e, r.transaction); r.onblocked = () => say('blocked'); return done(r); };
    const run = (f) => { globalThis.r = '-'; (async () => { try { r = String(await f()); } catch (e) { r = 'failed ' + e.name + ': ' + e.message; } })(); };
    </script>";

#[test]
fn a_database_keeps_and_finds() {
    let (mut p, _) = open(DB);
    p.eval("run(async () => {
        const db = await open('shop', 3, (db, e) => {
            say(e.oldVersion + '>' + e.newVersion);
            const s = db.createObjectStore('things', { keyPath: 'id', autoIncrement: true });
            s.createIndex('name', 'name'); s.createIndex('tags', 'tags', { multiEntry: true }); s.createIndex('code', 'code', { unique: true });
            db.createObjectStore('plain');
            s.add({ name: 'early', tags: ['a'] });
        });
        const t = db.transaction(['things', 'plain'], 'readwrite'), s = t.objectStore('things');
        const keys = [];
        for (const v of [{ name: 'pear', tags: ['a', 'b', 'b'], code: 1 }, { name: 'apple', tags: ['b'], code: 2 }, { id: 10, name: 'fig', n: { m: 1 } }, { name: 'pear' }]) keys.push(await done(s.add(v)));
        t.objectStore('plain').put(new Date(5), [1, 'two', new Uint8Array([3])]);
        const end = await over(t);
        return [keys, end, [...db.objectStoreNames], db.version].join(' ');
    })");
    p.becomes("r + ' ' + l", "2,3,10,11 complete plain,things 3 0>3");
    let cases = [
        ("(await done(s.get(10))).n.m", "1"),
        ("await done(s.get(99))", "undefined"),
        ("(await done(s.getAll())).map((v) => v.id + v.name)", "1early,2pear,3apple,10fig,11pear"),
        ("await done(s.getAllKeys(IDBKeyRange.bound(2, 10, true)))", "3,10"),
        ("await done(s.count(IDBKeyRange.lowerBound(3)))", "3"),
        ("(await done(s.index('name').getAll('pear'))).map((v) => v.id)", "2,11"),
        ("await done(s.index('tags').getAllKeys('b'))", "2,3"),
        ("await done(s.index('name').getKey(IDBKeyRange.lowerBound('b')))", "1"),
        ("(await done(db.transaction('plain').objectStore('plain').get([1, 'two', new Uint8Array([3])]))).getTime()", "5"),
        ("await walk(s.index('name').openCursor(null, 'prev'))", "pear11 pear2 fig10 early1 apple3"),
        ("await walk(s.index('name').openCursor(null, 'nextunique'))", "apple3 early1 fig10 pear2"),
        ("await walk(s.index('name').openCursor(null, 'prevunique'))", "pear2 fig10 early1 apple3"),
        ("await walk(s.index('name').openKeyCursor('pear'))", "pear2 pear11"),
        ("await walk(s.openCursor(), (c) => c.advance(2))", "1 3 11"),
        ("await walk(s.openCursor(), (c) => c.key === 1 ? c.continue(4) : c.continue())", "1 10 11"),
        ("[indexedDB.cmp(1, 'a'), indexedDB.cmp([1], [1, 0]), indexedDB.cmp(new Date(1), 5), indexedDB.cmp('a', 'a')]", "-1,-1,1,0"),
        ("(await indexedDB.databases()).map((d) => d.name + d.version)", "shop3"),
    ];
    p.eval("const walk = async (r, on = (c) => c.continue()) => { const out = []; for (;;) { const c = await done(r); if (!c) return out.join(' '); out.push((c.source instanceof IDBIndex ? c.key : '') + String(c.primaryKey)); on(c); } }");
    for (code, want) in cases {
        p.eval(&format!("run(async () => {{ const db = await open('shop'), s = db.transaction('things').objectStore('things'); const x = {code}; db.close(); return x; }})"));
        p.becomes("r", want);
    }
    p.eval("run(async () => {
        const db = await open('shop'), t = db.transaction('things', 'readwrite'), s = t.objectStore('things');
        let c = await done(s.index('name').openCursor('pear'));
        const u = done(c.update({ ...c.value, name: 'plum' })); await u;
        c.continue(); c = await done(c.request); await done(c.delete());
        s.delete(1);
        const e = await over(t), all = await done(db.transaction('things').objectStore('things').index('name').getAll());
        db.close();
        return e + ' ' + all.map((v) => v.name + v.id);
    })");
    p.becomes("r", "complete apple3,fig10,plum2");
}

#[test]
fn a_database_takes_back_what_fails() {
    let (mut p, _) = open(DB);
    p.eval("run(async () => {
        const db = await open('d', 1, (db) => { db.createObjectStore('s', { keyPath: 'k' }).createIndex('u', 'u', { unique: true }); });
        const put = (...l) => { const t = db.transaction('s', 'readwrite'), s = t.objectStore('s'); for (const v of l) s.add(v); return over(t); };
        say(await put({ k: 1, u: 'a' }));
        say(await put({ k: 2, u: 'b' }, { k: 1, u: 'c' }));
        say(await put({ k: 3, u: 'c' }, { k: 4, u: 'a' }));
        const t = db.transaction('s', 'readwrite'); t.objectStore('s').clear(); t.abort(); say(await over(t));
        const n = db.transaction('s', 'readwrite'); n.objectStore('s').add({ k: 1 }).onerror = (e) => e.preventDefault(); n.objectStore('s').add({ k: 9 }); say(await over(n));
        return await done(db.transaction('s').objectStore('s').getAllKeys());
    })");
    p.becomes(
        "r + ' | ' + l.join()",
        "1,9 | complete,abort ConstraintError,abort ConstraintError,abort null,complete",
    );
    let wrong = [
        ("db.transaction('no')", "NotFoundError"),
        ("db.transaction('s').objectStore('s').put({ k: 1 })", "ReadOnlyError"),
        ("db.transaction('s', 'readwrite').objectStore('s').put({})", "DataError"),
        ("db.transaction('s', 'readwrite').objectStore('s').put({ k: () => 1 })", "DataCloneError"),
        ("db.transaction('s').objectStore('s').get({})", "DataError"),
        ("db.createObjectStore('x')", "InvalidStateError"),
        ("IDBKeyRange.bound(2, 1)", "DataError"),
        ("await (async () => { const s = db.transaction('s').objectStore('s'); await new Promise((ok) => setTimeout(ok, 20)); s.get(1); })()", "TransactionInactiveError"),
        ("indexedDB.open('d', 0)", "TypeError"),
        ("await open('d', 0.5)", "TypeError"),
    ];
    for (code, name) in wrong {
        p.eval(&format!("run(async () => {{ const db = await open('d'); try {{ {code}; return 'nothing'; }} catch (e) {{ return e.name; }} finally {{ db.close(); }} }})"));
        p.becomes("r", name);
    }
}

#[test]
fn pages_and_workers_share_a_database() {
    let (mut p, port) = open(DB);
    p.eval("let mine; run(async () => { mine = await open('d', 1, (db) => { db.createObjectStore('s').put('here', 1); }); mine.onversionchange = (e) => { say('change ' + e.newVersion); if (e.newVersion !== 2) mine.close(); }; return mine.version; })");
    p.becomes("r", "1");
    p.eval("l.length = 0; const w = new Worker(URL.createObjectURL(new Blob([`
        const r = indexedDB.open('d', 2);
        r.onblocked = () => postMessage('blocked');
        r.onupgradeneeded = () => { r.transaction.objectStore('s').put('there', 2); postMessage('up'); };
        r.onsuccess = () => { r.result.transaction('s').objectStore('s').getAll().onsuccess = (e) => postMessage(e.target.result.join()); };
    `]))); w.onmessage = (e) => say(e.data)");
    p.becomes("l.join('; ')", "change 2; blocked");
    p.eval("mine.close()");
    p.becomes("l.join('; ')", "change 2; blocked; up; here,there");
    p.eval("w.terminate(); run(() => done(indexedDB.deleteDatabase('d')))");
    p.becomes("r", "undefined");
    // Another page of the site sees what is there; other sites don't.
    p.eval("run(async () => { const db = await open('e', 1, (db) => db.createObjectStore('s').put('x', 'k')); return 1; })");
    p.becomes("r", "1");
    p.app.open_new_tab();
    headless::type_address(
        &mut p.app,
        &p.fetcher,
        &format!("http://127.0.0.1:{port}/other"),
    );
    p.eval("run(async () => { const db = await open('e'); return done(db.transaction('s').objectStore('s').get('k')); })");
    p.becomes("r", "x");
    headless::type_address(
        &mut p.app,
        &p.fetcher,
        &format!("http://localhost:{port}/other"),
    );
    p.eval("run(async () => (await indexedDB.databases()).length)");
    p.becomes("r", "0");
}

#[test]
fn turns_of_scripts_are_as_in_other_browsers() {
    let (mut p, _) = open("<p id=p>x</p><script>const l = []; const say = (t) => l.push(t);
        setTimeout(() => { say('t1'); Promise.resolve().then(() => say('m1')); }, 0);
        setTimeout(() => say('t2'), 0);
        p.addEventListener('click', () => { say('a'); Promise.resolve().then(() => say('ma')); });
        p.addEventListener('click', () => { say('b'); Promise.resolve().then(() => say('mb')); });
        addEventListener('unhandledrejection', (e) => { say('un ' + e.reason); e.preventDefault(); });
        window.onerror = (m) => { say(m); return true; };
        </script><script>throw new Error('oh')</script>");
    p.becomes("l.join(' ')", "Uncaught Error: oh t1 m1 t2");
    p.eval("l.length = 0");
    let r = p.app.page_rect();
    headless::click(&mut p.app, &p.fetcher, r.x + 10.0, r.y + 25.0);
    p.eval("p.click(); Promise.reject(7)");
    p.becomes("l.join(' ')", "a ma b mb a b ma mb un 7");
    assert_eq!(p.app.script_console().1.len(), 0);
}

#[test]
fn what_a_site_keeps_is_told_to_its_other_pages_and_lasts() {
    let html = "<script>const l = []; addEventListener('storage', (e) => l.push([e.key, e.oldValue, e.newValue, e.url.slice(-6)].join()));</script>";
    let port = server(html, Vec::new());
    let dir = std::env::temp_dir().join(format!("coggg-keeps-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let start = |path: &str| {
        let fetcher = Fetcher::with_profile(&dir);
        let mut app = BrowserApp::with_fetcher(fetcher.clone());
        app.set_size(800.0, 600.0);
        headless::type_address(
            &mut app,
            &fetcher,
            &format!("http://127.0.0.1:{port}{path}"),
        );
        Page { app, fetcher }
    };
    {
        let mut p = start("/");
        p.eval("localStorage.setItem('a', '1')");
        p.app.open_new_tab();
        let other = format!("http://127.0.0.1:{port}/other");
        headless::type_address(&mut p.app, &p.fetcher, &other);
        p.eval("localStorage.setItem('a', '2'); localStorage.setItem('a', '2'); localStorage.b = 'x'; delete localStorage.b; sessionStorage.setItem('s', 1); indexedDB.open('kept', 7)");
        assert_eq!(p.eval("l.join(' ')"), "", "not told to itself");
        p.app.close_tab(1);
        p.becomes("l.join(' ')", "a,1,2,/other b,,x,/other b,x,,/other");
        p.fetcher.storage().save();
    }
    let mut p = start("/");
    assert_eq!(
        p.eval("localStorage.getItem('a') + sessionStorage.getItem('s')"),
        "2null"
    );
    p.eval("let r; indexedDB.databases().then((d) => { r = d[0].name + d[0].version; })");
    p.becomes("r", "kept7");
    p.fetcher.clear_browsing_data();
    assert_eq!(p.eval("localStorage.length"), "0");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Local ways to write numbers and dates, and `Temporal`: in the page and in
/// the background alike.
#[test]
fn local_formats_and_dates_everywhere() {
    let work = "const day = new Date(Date.UTC(2026, 11, 26, 18, 30)); \
        const say = [\
            (12345678.9).toLocaleString('hi-IN'), \
            new Intl.NumberFormat('hi-IN-u-nu-deva', { style: 'currency', currency: 'INR' }).format(1234567), \
            new Intl.DateTimeFormat('hi', { dateStyle: 'full', timeZone: 'Asia/Kolkata' }).format(day), \
            day.toLocaleDateString('de-DE', { month: 'long', day: 'numeric', timeZone: 'UTC' }), \
            ['ö', 'z', 'a'].sort(new Intl.Collator('sv').compare).join(''), \
            ['ö', 'z', 'a'].sort((a, b) => a.localeCompare(b, 'de')).join(''), \
            new Intl.PluralRules('ar').select(3), \
            new Intl.ListFormat('hi').format(['क', 'ख', 'ग']), \
            new Intl.RelativeTimeFormat('en', { numeric: 'auto' }).format(-1, 'day'), \
            [...new Intl.Segmenter('hi').segment('नमस्ते')].length, \
            Temporal.PlainDate.from('2026-01-31').add({ months: 1 }).toString(), \
            Temporal.ZonedDateTime.from('2026-12-27T00:00[Asia/Kolkata]').toInstant().toString(), \
        ].join('|');";
    let want = "1,23,45,678.9|₹१२,३४,५६७.००|रविवार, 27 दिसंबर 2026|26. Dezember|azö|aöz|few|क, ख, और ग|yesterday|3|2026-02-28|2026-12-26T18:30:00Z";
    let (mut p, _) = open(ASK);
    assert_eq!(p.eval(&format!("(() => {{ {work} return say; }})()")), want);
    p.eval(&format!(
        "make({:?}); 0",
        format!("{work} postMessage(say);")
    ));
    p.becomes("l.join()", want);
}
