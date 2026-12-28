//! Talking to servers, bytes, streams, WebAssembly and TypeScript in pages
//! (3.0). The answers wanted are what Chrome gives.

use coggg_browser::scriptnet::ScriptPart;
use coggg_browser::Fetcher;
use coggg_shell::app::BrowserApp;
use coggg_shell::headless;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};

type Reply = (&'static str, Vec<u8>);

/// For the pages' scripts: wait until something is so, for three seconds at
/// most. How long the program takes counts on a page's clock as well, so after
/// a fixed time a busy computer may not have got there yet.
const UNTIL: &str = "const until = async (is) => { for (let i = 0; i < 300 && !is(); i++) await new Promise(r => setTimeout(r, 10)); };";

/// What the server has. `/echo` says what it was sent, and `/slow` sends
/// its answer in three pieces.
fn file(path: &str) -> Reply {
    let html = |s: &str| ("text/html", format!("<!doctype html>{s}").into_bytes());
    match path {
        "/fib.wasm" => (
            "application/wasm",
            include_bytes!("data/fib.wasm").to_vec(),
        ),
        "/main.ts" => (
            "text/typescript",
            br#"import { type Pair, Level, sum } from './lib.ts';
                import data from './data.json' with { type: 'json' };
                const p: Pair = [1, data.n as number];
                document.title = `${sum(...p)} ${Level[Level.High]}`;"#
                .to_vec(),
        ),
        "/lib.ts" => (
            "text/typescript",
            br#"export type Pair = [number, number];
                export enum Level { Low, High }
                export function sum(...all: number[]): number { return all.reduce((a, b) => a + b, 0); }"#
                .to_vec(),
        ),
        "/data.json" => ("application/json", br#"{"n":41}"#.to_vec()),
        "/ts.html" => html("<script type=module src=main.ts></script>"),
        "/bytes" => ("application/octet-stream", (0..=255).collect()),
        "/events" => (
            "text/event-stream",
            b"retry: 60000\ndata: one\n\nevent: more\ndata: two\ndata: three\nid: 7\n\n".to_vec(),
        ),
        _ => html("<title>t</title><p id=p>x</p>"),
    }
}

fn answer(stream: TcpStream) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut stream = stream;
    let mut head = String::new();
    while reader.read_line(&mut head)? > 2 {}
    let path = head.split(' ').nth(1).unwrap_or("/").to_string();
    let length = head.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        let is = k.eq_ignore_ascii_case("content-length");
        is.then(|| v.trim().parse().ok())?
    });
    if path == "/slow" {
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n"
        )?;
        for word in ["one ", "two ", "three"] {
            write!(stream, "{:x}\r\n{word}\r\n", word.len())?;
            stream.flush()?;
            std::thread::sleep(std::time::Duration::from_millis(120));
        }
        return write!(stream, "0\r\n\r\n");
    }
    let (kind, body) = if path == "/echo" {
        let mut body = vec![0; length.unwrap_or(0)];
        reader.read_exact(&mut body)?;
        let kind = head.lines().find(|l| {
            let l = l.to_ascii_lowercase();
            l.starts_with("content-type")
        });
        let kind = kind.unwrap_or("none").split(';').next().unwrap_or("");
        let text = format!("{kind}|{}", String::from_utf8_lossy(&body));
        ("text/plain", text.into_bytes())
    } else {
        file(&path)
    };
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )?;
    stream.write_all(&body)
}

fn serve() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            std::thread::spawn(move || answer(stream));
        }
    });
    base
}

struct Tab {
    app: BrowserApp,
    fetcher: Fetcher,
}

fn open(path: &str) -> Tab {
    let fetcher = Fetcher::new();
    let mut app = BrowserApp::with_fetcher(fetcher.clone());
    app.set_size(800.0, 600.0);
    headless::type_address(&mut app, &fetcher, &(serve() + path));
    Tab { app, fetcher }
}

impl Tab {
    /// What an async function gives, as JSON.
    #[track_caller]
    fn is(&mut self, body: &str, want: &str) {
        let code = format!(
            "globalThis.answer = 'nothing yet'; (async () => {{ {UNTIL} {body} }})().then(v => answer = JSON.stringify(v), e => answer = 'threw ' + e.name); 0"
        );
        self.app.eval_script(&code);
        for _ in 0..20 {
            headless::settle(&mut self.app, &self.fetcher);
            headless::wait(&mut self.app, &self.fetcher, 200.0);
            if self.app.eval_script("answer") != "nothing yet" {
                break;
            }
        }
        assert_eq!(self.app.eval_script("answer"), want, "{body}");
    }
}

#[test]
fn replies_are_bytes() {
    let mut t = open("/");
    t.is(
        "const b = new Uint8Array(await (await fetch('/bytes')).arrayBuffer()); return [b.length, b[200], b.every((x, i) => x === i)]",
        "[256,200,true]",
    );
    t.is(
        "const r = await fetch('/data.json'), c = r.clone(); return [(await r.json()).n, r.bodyUsed, c.bodyUsed, (await c.blob()).type, r.url.endsWith('/data.json')]",
        r#"[41,true,false,"application/json",true]"#,
    );
    t.is(
        "const r = await fetch('/data.json'); await r.text(); return r.text()",
        "threw TypeError",
    );
    t.is(
        "return new Promise(ok => { const x = new XMLHttpRequest(), l = []; x.responseType = 'arraybuffer'; x.onreadystatechange = () => l.push(x.readyState); x.onload = () => ok([l.join(), x.response.byteLength]); x.open('GET', '/bytes'); x.send(); })",
        r#"["1,2,3,4",256]"#,
    );
}

#[test]
fn what_a_page_sends() {
    let mut t = open("/");
    t.is(
        "return (await fetch('/echo', { method: 'post', body: new URLSearchParams({ a: '1 2', b: 'é' }) })).text()",
        r#""content-type: application/x-www-form-urlencoded|a=1+2&b=%C3%A9""#,
    );
    t.is(
        "return (await fetch('/echo', { method: 'POST', body: new Uint8Array([104, 105]) })).text()",
        r#""none|hi""#,
    );
    t.is(
        "const f = new FormData(); f.append('a', '1'); f.append('f', new File(['text'], 'n.txt', { type: 'text/plain' }));
         const s = await (await fetch('/echo', { method: 'POST', body: f })).text();
         return [s.startsWith('content-type: multipart/form-data|--'), s.includes('name=\"f\"; filename=\"n.txt\"\\r\\nContent-Type: text/plain\\r\\n\\r\\ntext\\r\\n')]",
        "[true,true]",
    );
    t.is(
        "return fetch('/echo', { signal: AbortSignal.abort() })",
        "threw AbortError",
    );
    t.is(
        "const c = new AbortController(), p = fetch('/echo', { signal: c.signal }); c.abort(); return p",
        "threw AbortError",
    );
}

#[test]
fn streams() {
    let mut t = open("/");
    t.is(
        "let s = ''; for await (const part of (await fetch('/slow')).body.pipeThrough(new TextDecoderStream())) s += part; return s",
        r#""one two three""#,
    );
    t.is(
        "const up = new TransformStream({ transform(c, k) { k.enqueue(c * 2); }, flush(k) { k.enqueue('end'); } });
         const src = new ReadableStream({ start(c) { [1, 2, 3].forEach(x => c.enqueue(x)); c.close(); } }), l = [];
         await src.pipeThrough(up).pipeTo(new WritableStream({ write(x) { l.push(x); } })); return l",
        r#"[2,4,6,"end"]"#,
    );
    t.is(
        "const [a, b] = new Response('both').body.tee(); return [await new Response(a).text(), await new Response(b).text()]",
        r#"["both","both"]"#,
    );
    t.is(
        "const s = new ReadableStream({ start(c) { c.error(new RangeError('x')); } }); return s.getReader().read()",
        "threw RangeError",
    );
    t.is(
        "return new Promise(ok => { const e = new EventSource('/events'), l = []; e.onmessage = m => l.push(m.data); e.addEventListener('more', m => { l.push(m.data, m.lastEventId); e.close(); ok(l); }); })",
        r#"["one","two\nthree","7"]"#,
    );
}

#[test]
fn packing_and_unpacking() {
    let mut t = open("/");
    t.is(
        "const over = async (b, s) => new Uint8Array(await new Response(new Blob([b]).stream().pipeThrough(s)).arrayBuffer());
         const text = 'to and fro '.repeat(9000), l = [];
         for (const f of ['gzip', 'deflate', 'deflate-raw']) {
           const small = await over(text, new CompressionStream(f));
           const back = new TextDecoder().decode(await over(small, new DecompressionStream(f)));
           l.push(small.length < 2000, back === text);
           await over(small.slice(0, -1), new DecompressionStream(f)).then(() => l.push('short'), e => l.push(e.name));
         }
         return l",
        r#"[true,true,"TypeError",true,true,"TypeError",true,true,"TypeError"]"#,
    );
    // What zlib makes of "hello hello hello".
    t.is(
        "const b = Uint8Array.fromBase64('eJzLSM3JyVfIQJAAOi4GfQ==');
         return new Response(new Response(b).body.pipeThrough(new DecompressionStream('deflate'))).text()",
        r#""hello hello hello""#,
    );
    t.is("return new DecompressionStream('zip')", "threw TypeError");
    t.is(
        "return [String(new CompressionStream('gzip')), CompressionStream.name, DecompressionStream.name]",
        r#"["[object CompressionStream]","CompressionStream","DecompressionStream"]"#,
    );
    // Those that end make room for others; one can't have any number open.
    t.is(
        "const end = async () => { const s = new CompressionStream('gzip'); await new Response(new Blob(['a']).stream().pipeThrough(s)).arrayBuffer(); };
         for (let i = 0; i < 1100; i++) await end();
         const l = [];
         try { while (l.length < 5000) l.push(new CompressionStream('gzip')); } catch (e) { return e.name + (l.length > 900) }",
        r#""RangeErrortrue""#,
    );
}

/// `URL.createObjectURL`: addresses for what the page made, wherever it uses
/// one.
#[test]
fn addresses_of_what_a_page_made() {
    let mut t = open("/");
    t.is(
        "const u = URL.createObjectURL(new Blob(['a', 'b'], { type: 'text/x-own' })), r = await fetch(u);
         const l = [u.startsWith('blob:' + location.origin + '/'), /[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$/.test(u), r.status, r.headers.get('content-type'), r.url === u, await r.text()];
         const x = new XMLHttpRequest(); x.open('GET', u); x.responseType = 'arraybuffer'; x.send();
         await new Promise(ok => { x.onloadend = ok; });
         l.push(x.status, x.response.byteLength);
         URL.revokeObjectURL(u);
         await fetch(u).catch(e => l.push(e.name));
         await fetch('blob:https://other.test/' + u.slice(-36)).catch(e => l.push(e.name));
         return l",
        r#"[true,true,200,"text/x-own",true,"ab",200,2,"TypeError","TypeError"]"#,
    );
    // A request that was made before has it all the same.
    t.is(
        "const u = URL.createObjectURL(new Blob(['ab'])), q = new Request(u);
         URL.revokeObjectURL(u);
         return await (await fetch(q.clone())).text()",
        r#""ab""#,
    );
    t.is(
        "const add = (tag, more) => new Promise(ok => { const e = Object.assign(document.createElement(tag), more); e.onload = e.onerror = v => ok(v.type); document.body.append(e); });
         const at = (text, type) => URL.createObjectURL(new Blob([text], { type }));
         const code = at('class Made {} var made = document.currentScript.src.slice(0, 5)', 'text/javascript');
         const loading = add('script', { src: code });
         // It is on its way already.
         URL.revokeObjectURL(code);
         const l = [await loading, made, typeof Made];
         l.push(await add('script', { src: 'data:text/javascript,var plain = 1' }), plain);
         l.push(await add('script', { src: 'blob:nothing' }), await add('script', { src: 'mailto:x' }));
         l.push(await add('link', { rel: 'stylesheet', href: at('#p { width: 77px }', 'text/css') }), getComputedStyle(p).width);
         const svg = `<svg xmlns='http://www.w3.org/2000/svg' width='30' height='20'/>`;
         const img = document.createElement('img');
         img.src = at(svg, 'image/svg+xml');
         await new Promise(ok => { img.onload = img.onerror = ok; document.body.append(img); });
         const g = document.createElement('canvas').getContext('2d');
         g.drawImage(img, 0, 0);
         l.push(img.naturalWidth, g.getImageData(0, 0, 1, 1).data.length);
         const m = await import(at('export default import.meta.url.slice(0, 5)', 'text/javascript'));
         l.push(m.default);
         const w = new Worker(at('postMessage(location.href.slice(0, 5) + origin)', 'text/javascript'));
         l.push(await new Promise(ok => { w.onmessage = e => ok(e.data === 'blob:' + origin); }));
         return l",
        r#"["load","blob:","function","load",1,"error","error","load","77px",30,4,"blob:",true]"#,
    );
}

/// The parts of a reply come one by one, not when it is complete.
#[test]
fn a_slow_reply_comes_in_parts() {
    let base = serve();
    let page = url::Url::parse(&base).unwrap();
    let request = coggg_browser::scriptnet::ScriptRequest {
        url: "/slow".into(),
        method: "GET".into(),
        headers: Vec::new(),
        body: None,
        include_credentials: false,
        how: Default::default(),
    };
    let begun = std::time::Instant::now();
    let mut came = Vec::new();
    Fetcher::new().script_stream(&page, &request, &mut |p| {
        if let ScriptPart::Body(b) = p {
            let text = String::from_utf8(b).unwrap();
            came.push((text, begun.elapsed().as_millis()));
        }
        true
    });
    assert!(came.len() >= 3, "{came:?}");
    assert!(came[0].1 + 150 < came.last().unwrap().1, "{came:?}");
}

#[test]
fn webassembly_and_typescript() {
    let mut t = open("/ts.html");
    assert_eq!(t.app.eval_script("document.title"), "42 High");
    t.is(
        "const { instance, module } = await WebAssembly.instantiateStreaming(fetch('/fib.wasm')); return [instance.exports.fib(20), structuredClone(module) instanceof WebAssembly.Module]",
        "[6765,true]",
    );
    t.is(
        "return WebAssembly.instantiateStreaming(fetch('/data.json'))",
        "threw TypeError",
    );
}

#[test]
fn bytes_text_and_secrets() {
    let mut t = open("/");
    t.is(
        "const h = async (a, s) => new Uint8Array(await crypto.subtle.digest(a, new TextEncoder().encode(s))).toHex(); return [await h('SHA-256', 'abc'), (await h('SHA-1', '')).slice(0, 8)]",
        r#"["ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad","da39a3ee"]"#,
    );
    t.is(
        "return [/^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/.test(crypto.randomUUID()), crypto.getRandomValues(new Uint32Array(8)).some(x => x > 65536)]",
        "[true,true]",
    );
    t.is(
        "const d = new TextDecoder(); return [d.decode(new Uint8Array([0xe2, 0x82]), { stream: true }), d.decode(new Uint8Array([0xac])), new TextDecoder('utf-16le').decode(new Uint8Array([65, 0])), new TextDecoder('shift_jis').decode(new Uint8Array([0x82, 0xa0]))]",
        r#"["","€","A","あ"]"#,
    );
    t.is(
        "return [btoa('hi\\xff'), atob(' aGn/ '), new URL('../x?q=ü#h', 'https://EX.com:443/a/b/').href, String(new URLSearchParams([['a b', 'c&d']]))]",
        "[\"aGn/\",\"hiÿ\",\"https://ex.com/a/x?q=%C3%BC#h\",\"a+b=c%26d\"]",
    );
    t.is("return btoa('€')", "threw InvalidCharacterError");
    t.is(
        "const o = { d: new Date(5), m: new Map([[{ a: 1 }, new Set([1])]]), b: 10n, e: new RangeError('bad') }; o.self = o;
         const c = structuredClone(o); return [c.d.getTime(), [...c.m][0][0].a, c.e instanceof RangeError, c.self === c, String(c.b)]",
        r#"[5,1,true,true,"10"]"#,
    );
    t.is(
        "return structuredClone(document.body)",
        "threw DataCloneError",
    );
}

#[test]
fn documents_apart_from_the_page() {
    let mut t = open("/");
    t.is(
        "const d = new DOMParser().parseFromString('<title>T</title><body id=b><p id=p>hi</p><script>window.ran = 1</script>', 'text/html');
         return [d.title, d.body.id, d.getElementById('p').ownerDocument === d, document.querySelectorAll('p').length, typeof ran]",
        r#"["T","b",true,1,"undefined"]"#,
    );
    t.is(
        "const x = new DOMParser().parseFromString('<rss><item><pubDate>now</pubDate><link/>a &amp; b</item></rss>', 'text/xml');
         return [x.documentElement.nodeName, x.querySelector('pubDate').textContent, x.querySelector('link').childNodes.length, new DOMParser().parseFromString('<a><b></a>', 'text/xml').querySelector('parsererror') !== null]",
        r#"["rss","now",0,true]"#,
    );
    t.is(
        "const e = document.createElement('template'); e.innerHTML = '<p>in</p>'; document.body.append(e);
         return [e.childNodes.length, e.content.firstChild.textContent, document.querySelectorAll('p').length, e.outerHTML]",
        r#"[0,"in",1,"<template><p>in</p></template>"]"#,
    );
    t.is(
        "return [document.evaluate('count(//p)', document, null, 1).numberValue, document.evaluate('//p[@id=\"p\"]', document, null, 9).singleNodeValue.textContent]",
        r#"[1,"x"]"#,
    );
}

#[test]
fn watching_sizes_and_places() {
    let mut t = open("/");
    t.is(
        "const p = document.getElementById('p'), l = []; p.style.width = '200px';
         new ResizeObserver(e => l.push(e[0].contentRect.width)).observe(p); await until(() => l.length);
         p.style.width = '300px'; await until(() => l.length > 1); p.style.color = 'red'; await new Promise(r => setTimeout(r, 60)); return l",
        "[200,300]",
    );
    t.is(
        "document.body.insertAdjacentHTML('beforeend', '<div style=\"height:3000px\"></div><b id=far>far</b>'); const l = [];
         new IntersectionObserver(e => l.push(e[0].isIntersecting)).observe(far); await until(() => l.length);
         far.scrollIntoView(); await until(() => l.length > 1); return l",
        "[false,true]",
    );
    t.is(
        "const a = document.getElementById('p').animate([{ opacity: 0 }, { opacity: 1 }], 50), l = [a.playState]; a.onfinish = () => l.push('end'); await a.finished; await until(() => l.length > 1); return l.concat(a.playState)",
        r#"["running","end","finished"]"#,
    );
    t.is(
        "const t = performance.now(); while (performance.now() - t < 20); return true",
        "true",
    );
}
