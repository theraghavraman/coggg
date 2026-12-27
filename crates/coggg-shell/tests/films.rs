//! `<video>` and `<audio>` in pages (3.6). Plain sound (WAV) can be played
//! on every system; what needs a decoder of the system is left out where
//! there is none.

use coggg_browser::Fetcher;
use coggg_shell::app::BrowserApp;
use coggg_shell::headless;
use coggg_shell::media::line::{self, Projector};
use coggg_shell::media::{News, Order};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::mpsc::channel;
use std::sync::Arc;
use std::time::{Duration, Instant};

const SOUND: &[u8] = include_bytes!("../../coggg-media/tests/data/sound.wav");
const VORBIS: &[u8] = include_bytes!("../../coggg-media/tests/data/sound.vorbis.ogg");
const FILM: &[u8] = include_bytes!("../../coggg-media/tests/data/film.mp4");
const PIECES: &[u8] = include_bytes!("../../coggg-media/tests/data/pieces.mp4");
const WORDS: &str =
    "WEBVTT\n\nfirst\n00:00.200 --> 00:00.700 line:20% align:start\nHello <b>you</b>\n\n\
                     00:00.900 --> 00:01.400\nAnd &amp; on\n";

/// A server for one page and the films above. What is asked for below
/// `/whole/` doesn't come in parts, and below `/slow/` it takes its time.
fn serve(html: String) -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    let html = Arc::new(html);
    std::thread::spawn(move || {
        for s in l.incoming() {
            let (mut s, html) = (s.unwrap(), html.clone());
            std::thread::spawn(move || {
                let mut head = Vec::new();
                let mut b = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") && s.read(&mut b).unwrap_or(0) == 1 {
                    head.push(b[0]);
                }
                let head = String::from_utf8_lossy(&head).to_lowercase();
                let path = head.split(' ').nth(1).unwrap_or("").to_string();
                let name = path.rsplit('/').next().unwrap_or("");
                let (kind, body): (&str, &[u8]) = match name {
                    "" => ("text/html", html.as_bytes()),
                    "sound.wav" => ("audio/wav", SOUND),
                    "sound.ogg" => ("audio/ogg", VORBIS),
                    "film.mp4" => ("video/mp4", FILM),
                    "pieces.mp4" => ("video/mp4", PIECES),
                    "words.vtt" => ("text/vtt", WORDS.as_bytes()),
                    _ => ("", b""),
                };
                let range = head.lines().find_map(|l| l.strip_prefix("range: bytes="));
                let range = range.filter(|_| !path.starts_with("/whole/"));
                let range = range.and_then(|r| {
                    let (a, b) = r.split_once('-')?;
                    let last = body.len().checked_sub(1)?;
                    let from = a.parse::<usize>().ok().filter(|a| *a <= last)?;
                    Some((from, b.parse().unwrap_or(last).min(last)))
                });
                let (line, more, body) = match range {
                    _ if kind.is_empty() => ("404 Not Found", String::new(), body),
                    Some((a, b)) => (
                        "206 Partial Content",
                        format!("Content-Range: bytes {a}-{b}/{}\r\n", body.len()),
                        &body[a..=b],
                    ),
                    None => ("200 OK", String::new(), body),
                };
                let head = format!(
                    "HTTP/1.1 {line}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n{more}\
                     Connection: close\r\n\r\n",
                    body.len()
                );
                let _ = s.write_all(head.as_bytes());
                for part in body.chunks(4000) {
                    if path.starts_with("/slow/") {
                        std::thread::sleep(Duration::from_millis(60));
                    }
                    if s.write_all(part).is_err() {
                        break;
                    }
                }
            });
        }
    });
    base
}

struct Page {
    app: BrowserApp,
    fetcher: Fetcher,
}

/// Notes the events of `m` in `seen`.
const COMMON: &str = r#"<!DOCTYPE html><meta charset=utf-8><style>body { margin: 0 }</style><script>
const seen = [], names = "loadstart durationchange loadedmetadata loadeddata canplay canplaythrough play playing waiting seeking seeked pause ended error emptied abort volumechange ratechange".split(" ");
const watch = (m) => { for (const n of names) m.addEventListener(n, () => seen.push(n)); return m; };
</script>"#;

impl Page {
    fn new(html: &str) -> Page {
        Page::with(html, true)
    }

    fn with(html: &str, scripts: bool) -> Page {
        line::program(env!("CARGO_BIN_EXE_coggg").into());
        let base = serve(format!("{COMMON}{html}"));
        let fetcher = Fetcher::new();
        let mut app = BrowserApp::with_fetcher(fetcher.clone());
        app.set_javascript(scripts);
        app.set_size(800.0, 700.0);
        headless::type_address(&mut app, &fetcher, &base);
        Page { app, fetcher }
    }

    fn eval(&mut self, code: &str) -> String {
        let r = self.app.eval_script(code);
        headless::settle(&mut self.app, &self.fetcher);
        r
    }

    /// Wait until some code gives `true`.
    #[track_caller]
    fn until(&mut self, code: &str) {
        let begun = Instant::now();
        while self.eval(code) != "true" {
            if begun.elapsed() > Duration::from_secs(20) {
                let seen = self.eval("seen.join(' ')");
                panic!("it never came to {code}: {seen}");
            }
            headless::wait(&mut self.app, &self.fetcher, 20.0);
        }
    }

    fn click(&mut self, x: f32, y: f32) {
        let r = self.app.page_rect();
        headless::click(&mut self.app, &self.fetcher, r.x + x, r.y + y);
    }

    fn pixel(&mut self, x: f32, y: f32) -> [u8; 3] {
        let c = headless::frame(&mut self.app, 800, 700);
        let r = self.app.page_rect();
        let p = c.pixmap.pixel((r.x + x) as u32, (r.y + y) as u32);
        let p = p.unwrap();
        [p.red(), p.green(), p.blue()]
    }

    /// Whether the system has decoders for these.
    fn can(&mut self, type_: &str) -> bool {
        let code = format!("document.createElement('video').canPlayType('{type_}') === 'probably'");
        self.eval(&code) == "true"
    }
}

const H264: &str = "video/mp4; codecs=\"avc1.42E01E, mp4a.40.2\"";

#[test]
fn a_sound_from_beginning_to_end() {
    let mut p = Page::new(
        "<audio id=m muted preload=auto></audio><script>watch(m); m.src = 'sound.wav'</script>",
    );
    p.until("m.readyState === 4");
    assert_eq!(
        p.eval("seen.join(' ')"),
        "loadstart durationchange loadedmetadata loadeddata canplay canplaythrough"
    );
    let about = "[m.paused, m.duration, m.currentTime, m.networkState, m.ended, \
                 m.buffered.length, m.buffered.end(0), m.seekable.end(0), m.error].join()";
    p.until("m.networkState === 1");
    assert_eq!(p.eval(about), "true,2,0,1,false,1,2,2,");
    let begun = Instant::now();
    p.eval("seen.length = 0; m.play().then(() => seen.push('PLAYS')); 0");
    p.until("m.ended");
    let took = begun.elapsed().as_secs_f64();
    assert!((1.8..4.0).contains(&took), "two seconds took {took}");
    assert_eq!(p.eval("seen.join(' ')"), "play playing PLAYS pause ended");
    assert_eq!(
        p.eval("[m.paused, m.currentTime, m.played.end(0)].join()"),
        "true,2,2"
    );
    // Again from the beginning.
    p.eval("m.play(); 0");
    p.until("!m.paused && m.currentTime > 0.1 && m.currentTime < 1.9");
}

#[test]
fn seeking_and_other_speeds() {
    let mut p = Page::new("<audio id=m muted src=sound.wav></audio><script>watch(m)</script>");
    p.until("m.readyState === 4");
    p.eval("seen.length = 0; m.currentTime = 1.5; seen.push(m.seeking, m.currentTime); 0");
    p.until("!m.seeking");
    assert_eq!(p.eval("seen.join(' ')"), "true 1.5 seeking seeked");
    assert_eq!(p.eval("m.currentTime"), "1.5");
    p.eval("m.playbackRate = 4; m.play(); 0");
    p.until("m.ended");
    // What there isn't.
    let code =
        "const e = []; for (const f of [() => { m.volume = 2 }, () => { m.currentTime = NaN }, \
                () => { m.playbackRate = 100 }, () => m.buffered.start(5)]) \
                try { f(); e.push('fine') } catch (x) { e.push(x.name) } e.join()";
    assert_eq!(
        p.eval(code),
        "IndexSizeError,TypeError,NotSupportedError,IndexSizeError"
    );
    p.eval("m.currentTime = 99; 0");
    p.until("!m.seeking");
    assert_eq!(p.eval("m.currentTime"), "2");
}

#[test]
fn loops_go_on() {
    let html =
        "<audio id=m muted loop src=sound.wav></audio><script>watch(m); m.playbackRate = 8; \
                m.defaultPlaybackRate = 8; m.play()</script>";
    let mut p = Page::new(html);
    p.until("seen.filter((n) => n === 'seeked').length >= 3");
    assert_eq!(
        p.eval("[m.ended, m.paused, seen.includes('ended')].join()"),
        "false,false,false"
    );
}

#[test]
fn a_page_is_silent_until_somebody_is_there() {
    let html = "<body style='height: 600px'><audio id=m src=sound.wav></audio><script>watch(m); \
                const go = () => m.play().then(() => seen.push('PLAYS'), (e) => seen.push(e.name)); go();</script>";
    let mut p = Page::new(html);
    p.until("seen.includes('NotAllowedError')");
    assert_eq!(p.eval("m.paused"), "true");
    // Without sound it may play.
    p.eval("seen.length = 0; m.muted = true; go(); 0");
    p.until("seen.includes('PLAYS')");
    p.eval("m.pause(); m.muted = false; seen.length = 0; 0");
    p.click(300.0, 300.0);
    p.eval("go(); 0");
    p.until("seen.includes('PLAYS')");
}

#[test]
fn files_that_are_none() {
    let html = "<video id=v><source src=nothing.mp4><source src=sound.txt type='text/plain'></video>\
                <script>for (const s of v.children) s.onerror = () => seen.push('source ' + s.getAttribute('src'));\
                const m = watch(new Audio('/')); m.muted = true; m.play().catch((e) => seen.push(e.name));</script>";
    let mut p = Page::new(html);
    p.until("seen.filter((s) => /source/.test(s)).length === 2 && !!m.error");
    assert_eq!(
        p.eval("[m.error.code, m.networkState, v.networkState, v.error].join()"),
        "4,3,3,"
    );
    p.until("seen.includes('NotSupportedError')");
    // Another file is as good as if nothing had happened.
    p.eval("m.src = 'sound.wav'; 0");
    p.until("m.readyState === 4 && m.error === null");
    // And one that is added is tried too.
    p.eval("const s = document.createElement('source'); s.src = 'sound.wav'; v.append(s); 0");
    p.until("v.readyState === 4");
}

#[test]
fn servers_of_all_kinds() {
    let html = "<audio id=a muted src=/whole/sound.wav></audio><audio id=b muted src=/slow/sound.wav></audio>\
                <audio id=c muted preload=none src=sound.wav></audio>";
    let mut p = Page::new(html);
    p.until("a.readyState === 4 && b.readyState === 4");
    assert_eq!(
        p.eval("[a.duration, b.duration, c.networkState, c.readyState].join()"),
        "2,2,1,0"
    );
    p.eval("c.play(); 0");
    p.until("c.currentTime > 0.1");
}

#[test]
fn vorbis_is_known_everywhere() {
    let mut p = Page::new("<audio id=m muted src=sound.ogg></audio>");
    assert!(p.can("audio/ogg; codecs=\"vorbis\""));
    p.eval("m.playbackRate = 8; m.play(); 0");
    p.until("m.ended");
}

#[test]
fn captions_come_and_go() {
    let html = "<video id=m muted width=400 height=200 src=sound.wav><track id=t src=words.vtt default></video>\
                <script>watch(m); t.oncuechange = () => seen.push('cues ' + [...t.track.activeCues].map((c) => c.text).join());\
                t.onload = () => { for (const c of t.track.cues) { c.onenter = () => seen.push('+'); c.onexit = () => seen.push('-'); } };</script>";
    let mut p = Page::new(html);
    p.until("t.readyState === 2 && m.readyState === 4");
    let about = "[...t.track.cues].map((c) => [c.id, c.startTime, c.endTime, c.line, c.snapToLines, c.align, \
                 c.getCueAsHTML().textContent].join()).join('; ')";
    assert_eq!(
        p.eval(about),
        "first,0.2,0.7,20,false,start,Hello you; ,0.9,1.4,auto,true,center,And & on"
    );
    p.eval("seen.length = 0; m.play(); 0");
    p.until("m.currentTime > 0.3");
    // However long the next steps take on a busy machine.
    p.eval("m.pause(); 0");
    let film = |p: &Page| p.app.film_words(0);
    assert_eq!(film(&p).as_deref(), Some("Hello you"));
    // White letters on a dark ground, in the middle of the lower edge.
    let ground = p.pixel(200.0, 178.0);
    assert!(ground.iter().all(|c| *c < 100), "{ground:?}");
    p.eval("m.play(); 0");
    p.until("m.ended");
    assert_eq!(film(&p).as_deref(), Some(""));
    let want = "+ cues Hello <b>you</b> - cues  + cues And &amp; on - cues ";
    assert_eq!(
        p.eval("seen.filter((s) => /^[-+c]/.test(s) && !/^canp/.test(s)).join(' ')"),
        want
    );
}

#[test]
fn controls_without_scripts() {
    let html = "<audio id=m controls src=sound.wav onplay='document.title = \"ran\"'></audio>\
                <script>document.title = 'ran'</script>";
    let mut p = Page::with(html, false);
    let state = |p: &Page| p.app.film_state(0).expect("a film");
    let wait = |p: &mut Page, done: &dyn Fn(&coggg_engine::film::State) -> bool| {
        let begun = Instant::now();
        while !done(&state(p)) {
            assert!(begun.elapsed() < Duration::from_secs(20), "{:?}", state(p));
            headless::wait(&mut p.app, &p.fetcher, 20.0);
        }
    };
    wait(&mut p, &|s| s.duration == Some(2.0));
    assert!(state(&p).paused);
    // Grey, with a dark triangle.
    assert_eq!(p.pixel(150.0, 5.0), [0xf1, 0xf3, 0xf4]);
    let dark = p.pixel(21.0, 27.0);
    assert!(dark.iter().all(|c| *c < 80), "{dark:?}");
    p.click(22.0, 27.0);
    wait(&mut p, &|s| !s.paused && s.time > 0.1);
    p.click(22.0, 27.0);
    wait(&mut p, &|s| s.paused);
    // The keys, as it has the keyboard now.
    let key = |p: &mut Page, k: &str| headless::press_key(&mut p.app, &p.fetcher, k).unwrap();
    key(&mut p, "Home");
    wait(&mut p, &|s| s.time < 0.01);
    headless::type_text(&mut p.app, &p.fetcher, "m");
    wait(&mut p, &|s| s.muted);
    key(&mut p, "Down");
    wait(&mut p, &|s| (s.volume - 0.9).abs() < 0.01);
    key(&mut p, "End");
    wait(&mut p, &|s| s.time > 1.9);
    assert_eq!(p.eval("document.title"), "");
}

#[test]
fn the_controls_let_a_film_fill_the_screen() {
    let html = "<video id=m controls src=sound.wav width=320 height=180></video>";
    let mut p = Page::with(html, false);
    let begun = Instant::now();
    while p.app.film_state(0).is_none_or(|s| s.duration != Some(2.0)) {
        assert!(begun.elapsed() < Duration::from_secs(20));
        headless::wait(&mut p.app, &p.fetcher, 20.0);
    }
    let top = p.app.chrome_height();
    p.click(160.0, 60.0);
    while p.app.take_host_command().is_some() {}
    // F, as in other browsers; the film has the keyboard after the click.
    headless::type_text(&mut p.app, &p.fetcher, "f");
    assert_eq!(p.app.chrome_height(), 0.0);
    let said = p.app.take_host_command().map(|c| format!("{c:?}"));
    assert_eq!(said.as_deref(), Some("PageFullscreen(true)"));
    assert_eq!(p.eval("document.fullscreenElement === m"), "true");
    headless::type_text(&mut p.app, &p.fetcher, "f");
    assert_eq!(p.app.chrome_height(), top);
    assert_eq!(p.eval("document.fullscreenElement"), "null");
}

#[test]
fn what_leaves_the_page_stops() {
    let html = "<div id=d><audio id=m muted loop src=sound.wav></audio></div><script>watch(m); m.play()</script>";
    let mut p = Page::new(html);
    p.until("m.currentTime > 0");
    p.eval("var k = m; d.innerHTML = ''; seen.length = 0; 0");
    p.until("seen.includes('pause')");
    assert_eq!(p.eval("k.paused"), "true");
    // Something that never was in it goes on.
    p.eval("const a = new Audio('sound.wav'); a.muted = true; window.a = a; a.play(); 0");
    p.until("a.currentTime > 0.2");
}

#[test]
fn pictures_in_the_page_and_on_a_canvas() {
    let html = "<video id=m muted src=film.mp4 width=320 height=300 style='display: block; background: #0000ff'></video>\
                <canvas id=c width=64 height=36></canvas>\
                <script>watch(m); const times = []; m.requestVideoFrameCallback(function f(now, o) { times.push(o.mediaTime); m.requestVideoFrameCallback(f) });</script>";
    let mut p = Page::new(html);
    if !p.can(H264) {
        return;
    }
    p.until("m.readyState >= 2");
    assert_eq!(
        p.eval("[m.videoWidth, m.videoHeight, m.offsetWidth, m.offsetHeight].join()"),
        "64,36,320,300"
    );
    // As wide as it can be: 180 high, with the background above and below.
    assert_eq!(p.pixel(160.0, 20.0), [0, 0, 255]);
    assert_eq!(p.pixel(160.0, 285.0), [0, 0, 255]);
    let own = p.pixel(100.0, 150.0);
    assert_ne!(own, [0, 0, 255]);
    let drawn = "const x = c.getContext('2d'); x.drawImage(m, 0, 0); [...x.getImageData(20, 18, 1, 1).data].slice(0, 3).join()";
    let drawn: Vec<i32> = p
        .eval(drawn)
        .split(',')
        .map(|v| v.parse().unwrap())
        .collect();
    let near = own
        .iter()
        .zip(&drawn)
        .all(|(a, b)| (i32::from(*a) - b).abs() < 40);
    assert!(near, "{own:?} is not like {drawn:?}");
    p.eval("m.play(); 0");
    p.until("m.ended");
    let times = p.eval(
        "[times.length > 15 && times.every((t, i) => !i || t >= times[i - 1]), ...times].join()",
    );
    assert!(times.starts_with("true"), "{times}");
}

#[test]
fn a_film_in_pieces() {
    let html = "<video id=m muted></video><script>watch(m); const ms = new MediaSource(); let sb;\
        const once = (o, e) => new Promise((r) => o.addEventListener(e, r, { once: true }));\
        const add = async (b) => { sb.appendBuffer(b); await once(sb, 'updateend'); };\
        const all = async () => { m.src = URL.createObjectURL(ms); await once(ms, 'sourceopen');\
          sb = ms.addSourceBuffer('video/mp4; codecs=\"avc1.42E01E, mp4a.40.2\"');\
          const b = new Uint8Array(await (await fetch('pieces.mp4')).arrayBuffer());\
          for (let i = 0; i < b.length; i += 3000) await add(b.subarray(i, i + 3000));\
          sb.timestampOffset = 2; await add(b); seen.push('ALL'); };</script>";
    let mut p = Page::new(html);
    assert_eq!(p.eval("[MediaSource.isTypeSupported('text/html'), MediaSource.isTypeSupported('video/mp4')].join()"), "false,false");
    if !p.can(H264) {
        return;
    }
    p.eval("all().catch((e) => seen.push('BAD ' + e)); 0");
    p.until("seen.includes('ALL')");
    assert_eq!(p.eval("[ms.readyState, ms.duration, sb.buffered.length, sb.updating, m.readyState > 1].join()"), "open,Infinity,1,false,true");
    let end: f64 = p.eval("sb.buffered.end(0)").parse().unwrap();
    assert!((3.9..4.3).contains(&end), "{end}");
    p.eval("ms.endOfStream(); m.playbackRate = 4; m.play(); 0");
    p.until("m.ended");
    assert_eq!(
        p.eval("[ms.readyState, Math.round(m.duration), Math.round(m.currentTime)].join()"),
        "ended,4,4"
    );
    p.eval("sb.remove(0, 1); 0");
    p.until("!sb.updating");
    assert_eq!(
        p.eval("[ms.readyState, sb.buffered.start(0) >= 1].join()"),
        "open,true"
    );
}

#[test]
fn a_process_that_ends_is_started_again() {
    let (tx, rx) = channel();
    let tell = move |b: Vec<u8>| {
        let _ = tx.send(coggg_browser::wire::from_bytes::<News>(&b).unwrap());
    };
    let p = Projector::new(env!("CARGO_BIN_EXE_coggg").into(), true, Arc::new(tell));
    let ask = |n: u64| {
        let o = Order::Can {
            ask: n,
            codec: 8,
            config: coggg_browser::wire::Bytes(Vec::new()),
        };
        p.order(&coggg_browser::wire::to_bytes(&o));
    };
    let next = || rx.recv_timeout(Duration::from_secs(20)).unwrap();
    for n in 0..2 {
        ask(n);
        assert!(matches!(next(), News::Hello { .. }));
        assert_eq!(next(), News::Answer { ask: n, can: true });
        // Nonsense is a reason for it to go.
        p.order(b"this is no order");
        assert_eq!(next(), News::Gone {});
    }
    // When it isn't needed any more nobody has to hear of it.
    ask(5);
    assert!(matches!(next(), News::Hello { .. }));
    next();
    p.order(b"");
    assert!(p.pid().is_none());
    assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
}
