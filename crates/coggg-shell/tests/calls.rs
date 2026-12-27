//! Voice calls (5.1): from one page's script to another's.

use coggg_browser::Fetcher;
use coggg_shell::app::{BrowserApp, Button, Key, Mods};
use coggg_shell::canvas::Canvas;
use coggg_shell::headless;
use coggg_shell::room::host::Rooms;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};
use url::Url;

struct Test {
    app: BrowserApp,
    f: Fetcher,
}

impl Test {
    /// A page with this script. It says how it went with `done(text)`.
    fn new(rooms: bool, script: &str) -> Test {
        let page = format!("<!DOCTYPE html><title>…</title><body style='margin:0;height:500px'><script>
            const done = (t) => {{ document.title = 'done ' + t; }};
            const near = (a, b, d = 0.01) => Math.abs(a - b) <= d;
            const check = (v, what) => {{ if (!v) throw new Error('not ' + what); }};
            const throws = async (f, name) => {{ try {{ await f(); }} catch (e) {{ return check(e.name === name, `${{name}} but ${{e}}`); }} throw new Error('no ' + name); }};
            (async () => {{ {script} }})().catch((e) => done(e.stack || e));
            </script></body>");
        coggg_shell::media::line::program(env!("CARGO_BIN_EXE_coggg").into());
        coggg_shell::calls::line::program(env!("CARGO_BIN_EXE_coggg").into());
        let f = Fetcher::new();
        let mut app = BrowserApp::with_fetcher(f.clone());
        app.set_size(900.0, 600.0);
        if rooms {
            let exe = env!("CARGO_BIN_EXE_coggg").into();
            app.rooms = Some(Rc::new(Rooms::new(exe, f.clone(), Arc::new(|| {}))));
        }
        app.navigate_to(serve(page));
        Test { app, f }
    }

    fn title(&self) -> String {
        self.app.tab_info(self.app.active_tab()).0
    }

    fn until(&mut self, done: impl Fn(&str) -> bool) -> String {
        let mut canvas = Canvas::new(900, 600, 1.0);
        let end = Instant::now() + Duration::from_secs(25);
        while Instant::now() < end {
            self.turn();
            self.app.draw(&mut canvas);
            if done(&self.title()) {
                return self.title();
            }
        }
        panic!("it came to {:?}", self.title());
    }

    fn turn(&mut self) {
        self.app.room_news();
        headless::settle(&mut self.app, &self.f);
        std::thread::sleep(Duration::from_millis(5));
    }

    fn click(&mut self) {
        self.click_at(100.0, 200.0);
    }

    fn click_at(&mut self, x: f32, y: f32) {
        self.app.mouse_move(x, y);
        self.app.mouse_down(x, y);
        self.app.mouse_up();
    }
}

/// The page, from an address on this computer: such a page may use the
/// microphone, and no proxy is in between.
fn serve(page: String) -> Url {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://localhost:{}/", l.local_addr().unwrap().port());
    std::thread::spawn(move || {
        for mut s in l.incoming().flatten() {
            let _ = s.read(&mut [0; 4096]);
            let head =
                "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nConnection: close";
            let _ = write!(s, "{head}\r\nContent-Length: {}\r\n\r\n{page}", page.len());
        }
    });
    Url::parse(&url).unwrap()
}

/// Both sides of a call in one page, `a` and `b`.
const BOTH: &str = r#"
    const next = (o, name) => new Promise((f) => o.addEventListener(name, f, { once: true }));
    const until = async (f, what) => { for (let i = 0; i < 1500; i++) { const v = await f(); if (v) return v; await new Promise((f) => setTimeout(f, 10)); } throw new Error('never ' + what); };
    const a = new RTCPeerConnection(), b = new RTCPeerConnection();
    a.onicecandidate = (e) => { if (e.candidate) b.addIceCandidate(e.candidate.toJSON()); };
    b.onicecandidate = (e) => { if (e.candidate) a.addIceCandidate(e.candidate.toJSON()); };
    const agree = async (a, b) => {
      await a.setLocalDescription();
      await b.setRemoteDescription(a.localDescription.toJSON());
      await b.setLocalDescription();
      await a.setRemoteDescription(JSON.parse(JSON.stringify(b.localDescription)));
    };
    const connected = (c) => until(() => c.connectionState === 'connected', 'connected');
    // How loud a tone is in what a node gives.
    const tone = (ctx, node) => { const n = ctx.createAnalyser(); n.fftSize = 4096; node.connect(n); const l = new Float32Array(4096); return (hz) => {
      n.getFloatTimeDomainData(l); let s = 0, c = 0; l.forEach((v, i) => { s += v * Math.sin(2 * Math.PI * hz * i / ctx.sampleRate); c += v * Math.cos(2 * Math.PI * hz * i / ctx.sampleRate); }); return Math.hypot(s, c) / 2048; }; };
"#;

fn both(rooms: bool, script: &str) -> Test {
    Test::new(rooms, &format!("{BOTH}{script}"))
}

fn well(script: &str) {
    for rooms in [false, true] {
        let mut t = both(rooms, script);
        assert_eq!(t.until(|t| t.starts_with("done")), "done well", "{rooms}");
    }
}

#[test]
fn messages_go_from_page_to_page() {
    well(
        r#"
      const c = a.createDataChannel('notes', { protocol: 'p' });
      check(c.readyState === 'connecting' && c.ordered && c.id === null && c.maxRetransmits === null, 'a channel');
      await throws(() => c.send('x'), 'InvalidStateError');
      await next(a, 'negotiationneeded');
      const came = next(b, 'datachannel'), open = next(c, 'open');
      await agree(a, b);
      check(a.signalingState === 'stable' && b.signalingState === 'stable', 'stable');
      const d = (await came).channel;
      await open;
      check(d.label === 'notes' && d.protocol === 'p' && d.id === c.id && c.id !== null, 'the same channel');
      const heard = []; d.onmessage = (e) => { heard.push(e.data); d.send(e.data); };
      const back = []; c.onmessage = (e) => { back.push(e.data); };
      c.send('नमस्ते'); c.send(''); c.send(new Uint8Array([1, 2, 3])); c.send(new Blob(['blob'])); c.send('y'.repeat(60000));
      check(c.bufferedAmount > 60000, 'waiting');
      await until(() => back.length === 4, 'four back but ' + back.length);
      check(back[0] === 'नमस्ते' && back[1] instanceof ArrayBuffer && new Uint8Array(back[1])[2] === 3 && back[2].length === 60000 && new TextDecoder().decode(back[3]) === 'blob', 'the messages');
      await until(() => c.bufferedAmount === 0, 'sent');
      await throws(() => c.send('z'.repeat(70000)), 'TypeError');
      check(a.sctp.state === 'connected' && a.connectionState === 'connected' && a.iceGatheringState === 'complete', 'the states ' + a.connectionState);
      const gone = next(d, 'close'), over = next(c, 'close');
      c.close(); await gone; await over;
      const other = next(b, 'datachannel'); const e = a.createDataChannel('again', { ordered: false, maxRetransmits: 0 });
      const o = (await other).channel; check(o.maxRetransmits === 0 && !o.ordered, 'the second'); if (e.readyState !== 'open') await next(e, 'open');
      const end = next(o, 'close');
      a.close(); check(a.signalingState === 'closed' && a.connectionState === 'closed' && e.readyState === 'closed', 'closed');
      await throws(() => a.createDataChannel('x'), 'InvalidStateError');
      await end; done('well');"#,
    );
}

#[test]
fn a_voice_goes_from_page_to_page_and_back() {
    let script = r#"
      const ctx = new AudioContext(), o = ctx.createOscillator(), g = ctx.createGain(), out = ctx.createMediaStreamDestination();
      g.gain.value = 0.3; o.connect(g).connect(out); o.start();
      const { stream } = out, [track] = stream.getTracks();
      check(stream instanceof MediaStream && track.kind === 'audio' && track.readyState === 'live' && stream.active, 'a stream');
      const sender = a.addTrack(track, stream);
      const came = next(b, 'track');
      document.title = 'click';
      await ctx.resume();
      await agree(a, b);
      const e = await came;
      check(e.streams.length === 1 && e.streams[0].id === stream.id && e.track.muted && e.transceiver.mid === '0', 'the track');
      await connected(a); await connected(b);
      await until(() => !e.track.muted, 'heard');
      const ear = tone(ctx, ctx.createMediaStreamSource(e.streams[0]));
      await until(() => near(ear(440), 0.3, 0.06), 'the tone');
      check(ear(700) < 0.02, 'only that tone');
      const s = await b.getStats(), i = [...s.values()].find((r) => r.type === 'inbound-rtp');
      check(i.packetsReceived > 5 && i.kind === 'audio' && s.get(i.codecId).mimeType === 'audio/opus', 'what is counted');
      const p = [...(await a.getStats()).values()].find((r) => r.type === 'outbound-rtp');
      check(p.packetsSent > 5, 'what is sent');
      // Nothing is heard of a track that is off, and of none.
      track.enabled = false; await until(() => ear(440) < 0.001, 'silent');
      track.enabled = true; await until(() => ear(440) > 0.2, 'loud');
      await sender.replaceTrack(null); await until(() => ear(440) < 0.001, 'silent again');
      await sender.replaceTrack(track); await until(() => ear(440) > 0.2, 'loud again');
      // The other side answers in the same pair, after both agree again.
      const o2 = ctx.createOscillator(), out2 = ctx.createMediaStreamDestination(); o2.frequency.value = 1000; o2.connect(out2); o2.start();
      const more = next(b, 'negotiationneeded'), theirs = next(a, 'track');
      b.addTrack(out2.stream.getTracks()[0], out2.stream);
      check(b.getTransceivers().length === 1, 'one pair'); await more;
      await agree(b, a);
      const ear2 = tone(ctx, ctx.createMediaStreamSource((await theirs).streams[0]));
      await until(() => ear2(1000) > 0.7, 'the second tone');
      check(a.getTransceivers()[0].currentDirection === 'sendrecv', 'both ways'); await until(() => ear(440) > 0.2, 'the first tone still');
      // An element plays it.
      const el = new Audio(); el.srcObject = e.streams[0]; check(el.srcObject === e.streams[0], 'srcObject');
      await el.play(); check(!el.paused && el.duration === Infinity && el.readyState === 4, 'it plays');
      await until(() => el.currentTime > 0.1, 'its time');
      // The other ends it.
      const mute = next(e.track, 'mute'); a.removeTrack(sender); await agree(a, b); await mute;
      check(e.streams[0].getTracks().length === 0, 'gone from the stream');
      await until(() => el.ended, 'ended');
      const ended = next(b.getReceivers()[0].track, 'ended').then(() => 0, () => 0);
      b.getTransceivers()[0].stop(); await ended; await next(b, 'negotiationneeded'); await agree(b, a);
      check(a.getTransceivers().length === 0 && b.getTransceivers().length === 0, 'no pair is left');
      done('well');"#;
    for rooms in [false, true] {
        let mut t = both(rooms, script);
        t.until(|t| t == "click");
        t.click();
        assert_eq!(t.until(|t| t.starts_with("done")), "done well", "{rooms}");
    }
}

#[test]
fn both_offer_at_once_and_both_look_for_a_way_again() {
    well(
        r#"
      // As the standard's own example has it: one gives way, one doesn't.
      const perfect = (me, other, polite) => {
        let offering = false, ignored = false;
        const to = async (m) => {
          const d = m.description;
          if (d) {
            ignored = !polite && d.type === 'offer' && (offering || me.signalingState !== 'stable');
            if (ignored) return;
            await me.setRemoteDescription(d);
            if (d.type === 'offer') { await me.setLocalDescription(); send({ description: me.localDescription }); }
          } else try { await me.addIceCandidate(m.candidate); } catch (e) { if (!ignored) throw e; }
        };
        const send = (m) => setTimeout(() => other().to(JSON.parse(JSON.stringify(m))).catch((e) => done('wrong: ' + e)), 5);
        me.onnegotiationneeded = async () => { offering = true; await me.setLocalDescription(); send({ description: me.localDescription }); offering = false; };
        me.onicecandidate = ({ candidate }) => send({ candidate });
        return { to };
      };
      const A = perfect(a, () => B, true), B = perfect(b, () => A, false);
      const l = []; const heard = (n) => (e) => { e.channel.onmessage = (m) => l.push(n + m.data); };
      a.ondatachannel = heard('a'); b.ondatachannel = heard('b');
      const c = a.createDataChannel('one'), d = b.createDataChannel('two');
      a.addTransceiver('audio'); b.addTransceiver('audio', { direction: 'recvonly' });
      await Promise.all([next(c, 'open'), next(d, 'open')]);
      c.send(1); d.send(2); await until(() => l.length === 2, 'two messages');
      check(l.sort().join() === 'a2,b1', 'both channels ' + l);
      await until(() => a.signalingState === 'stable' && b.signalingState === 'stable' && a.getTransceivers().every((t) => t.mid) && b.getTransceivers().every((t) => t.mid), 'all settled');
      check(a.getTransceivers().length === 2 && b.getTransceivers().length === 2, 'the pairs ' + a.getTransceivers().length);
      // New names, new ways, the same channels.
      const name = (p) => /ice-ufrag:(\S+)/.exec(p.localDescription.sdp)[1], old = [name(a), name(b)];
      b.restartIce(); await until(() => name(a) !== old[0] && name(b) !== old[1] && a.signalingState === 'stable' && b.signalingState === 'stable', 'new names');
      await connected(a); await connected(b);
      c.send(3); await until(() => l.length === 3, 'a third message');
      done('well');"#,
    );
}

#[test]
fn old_scripts_and_old_codecs_work_too() {
    let script = r#"
      check(webkitRTCPeerConnection === RTCPeerConnection && RTCRtpSender.getCapabilities('audio').codecs[0].mimeType === 'audio/opus' && RTCRtpReceiver.getCapabilities('x') === null, 'names');
      await throws(() => new RTCPeerConnection({ iceServers: [{ urls: 'http://x' }] }), 'SyntaxError');
      await throws(() => new RTCPeerConnection({ iceServers: [{ urls: 'turn:x' }] }), 'InvalidAccessError');
      await throws(() => a.setRemoteDescription({ type: 'answer', sdp: 'v=0\r\n' }), 'InvalidStateError');
      await throws(() => a.setRemoteDescription({ type: 'offer', sdp: 'nonsense' }), 'OperationError');
      await throws(() => a.setRemoteDescription({ type: 'x', sdp: '' }), 'TypeError');
      await throws(() => a.addIceCandidate({ candidate: 'candidate:1 1 udp 1 1.1.1.1 1 typ host', sdpMid: '0' }), 'InvalidStateError');
      const ctx = new AudioContext(), o = ctx.createOscillator(), out = ctx.createMediaStreamDestination(); o.connect(out); o.start();
      document.title = 'click'; await ctx.resume();
      a.addStream(out.stream); check(a.getLocalStreams()[0] === out.stream, 'a stream');
      // One that only knows the telephone's way.
      a.getTransceivers()[0].setCodecPreferences([{ mimeType: 'audio/PCMU', clockRate: 8000 }]);
      const came = next(b, 'addstream');
      await new Promise((ok, no) => a.createOffer((d) => { check(/m=audio \d+ \S+ 0\r/.test(d.sdp), 'only PCMU'); a.setLocalDescription(new RTCSessionDescription(d), () => b.setRemoteDescription(d, () => b.createAnswer((d) => b.setLocalDescription(d, () => a.setRemoteDescription(d, ok, no), no), no), no), no); }, no));
      const ear = tone(ctx, ctx.createMediaStreamSource((await came).stream));
      await until(() => ear(440) > 0.9, 'the tone'); check(ear(1000) < 0.05, 'only that ' + ear(1000));
      check(b.getRemoteStreams().length === 1 && b.getReceivers()[0].getSynchronizationSources()[0].audioLevel > 0.5, 'who speaks');
      const f = (await b.getStats()); check([...f.values()].some((r) => r.mimeType === 'audio/PCMU'), 'its codec');
      done('well');"#;
    for rooms in [false, true] {
        let mut t = both(rooms, script);
        t.until(|t| t == "click");
        t.click();
        assert_eq!(t.until(|t| t.starts_with("done")), "done well", "{rooms}");
    }
}

#[test]
fn damaged_descriptions_do_no_harm() {
    well(
        r#"
      a.addTransceiver('audio'); a.createDataChannel('x');
      check((await a.getStats()).size > 1, 'what is counted before there is a connection');
      const { sdp } = await a.createOffer(), lines = sdp.split('\r\n');
      let seed = 1; const some = (n) => { seed = (seed * 48271) % 2147483647; return seed % n; };
      let taken = 0;
      for (let n = 0; n < 300; n++) {
        const l = lines.slice();
        for (let k = 0; k < 3; k++) {
          const i = 1 + some(l.length - 1), how = some(5);
          if (how === 0) l.splice(i, 1);
          else if (how === 1) l.splice(i, 0, l[1 + some(l.length - 1)]);
          else if (how === 2) l[i] = l[i].slice(0, some(l[i].length + 1));
          else if (how === 3) l[i] = l[i].replace(/\d+/g, () => String(some(1e12)));
          else l[i] += '9'.repeat(some(3000));
        }
        const q = new RTCPeerConnection();
        try {
          await q.setRemoteDescription({ type: 'offer', sdp: l.join('\r\n') });
          q.addIceCandidate({ candidate: 'candidate:1 1 udp ' + some(1e9) + ' 127.0.0.1 9 typ host', sdpMid: '0' }).catch(() => {});
          await q.setLocalDescription(); await q.getStats(); taken++;
        } catch (e) { check(e.name === 'OperationError', e); }
        q.close();
      }
      check(taken > 100 && taken < 300, 'some are taken ' + taken);
      await agree(a, b); await connected(a); await connected(b); done('well');"#,
    );
}

#[test]
fn a_frame_may_not_hear() {
    for rooms in [false, true] {
        let mut t = both(
            rooms,
            r#"
          if (parent !== window) { navigator.mediaDevices.getUserMedia({ audio: true }).then(() => 'heard', (e) => e.name).then((m) => parent.postMessage(m, '*')); return; }
          const f = document.createElement('iframe'), said = next(window, 'message'); f.src = '/frame';
          document.body.append(f); const { data } = await said;
          check(data === 'NotAllowedError', data); done('well');"#,
        );
        assert_eq!(t.until(|t| t.starts_with("done")), "done well", "{rooms}");
        assert!(t.app.sheet.is_none());
    }
}

/// What the window asks, once it does. Its buttons work after a moment.
fn asked(t: &mut Test) -> String {
    let end = Instant::now() + Duration::from_secs(15);
    while t.app.sheet.is_none() {
        assert!(Instant::now() < end, "nothing was asked: {}", t.title());
        t.turn();
    }
    std::thread::sleep(Duration::from_millis(600));
    t.app.sheet.as_ref().unwrap().title.clone()
}

/// The microphone hears a tone of 440 Hz in these tests.
fn microphone(rooms: bool) {
    // With a sound system that gives such a tone, this can be tried for real.
    if std::env::var_os("COGGG_TEST_MICROPHONE").is_none() {
        std::env::set_var("COGGG_FAKE_MICROPHONE", "tone:440");
    }
    let mut t = both(
        rooms,
        r#"
      const m = navigator.mediaDevices, p = await navigator.permissions.query({ name: 'microphone' });
      check(p.state === 'prompt' && (await m.enumerateDevices())[0].label === '', 'nothing is told before');
      await throws(() => m.getUserMedia({}), 'TypeError');
      await throws(() => m.getUserMedia({ video: true }), 'NotFoundError');
      let changed = 0; p.onchange = () => { changed++; };
      await throws(() => m.getUserMedia({ audio: true }), 'NotAllowedError');
      check(p.state === 'denied' && changed === 1, 'denied');
      // Without a click there isn't even a question.
      await throws(() => m.getUserMedia({ audio: true }), 'NotAllowedError');
      const click = next(window, 'click'); document.title = 'click'; await click;
      const s = await m.getUserMedia({ audio: { echoCancellation: false, noiseSuppression: false, autoGainControl: false } }), [t] = s.getAudioTracks();
      check(p.state === 'granted' && t.label && t.getSettings().echoCancellation === false && (await m.enumerateDevices())[0].label === 'Microphone', 'granted');
      const ctx = new AudioContext(); await ctx.resume();
      a.addTrack(t, s); const came = next(b, 'track'); await agree(a, b);
      const ear = tone(ctx, ctx.createMediaStreamSource((await came).streams[0]));
      await until(() => ear(440) > 0.1, 'the tone'); check(ear(700) < 0.02, 'only that');
      // Once allowed, nothing is asked; and a copy goes on by itself.
      const again = (await m.getUserMedia({ audio: true })).getTracks()[0], copy = again.clone(); again.stop();
      check(again.readyState === 'ended' && copy.readyState === 'live', 'a copy');
      const over = Promise.all([next(t, 'ended'), next(copy, 'ended')]);
      document.title = 'heard'; await over;
      check(t.readyState === 'ended' && !s.active && p.state === 'prompt', 'over');
      await until(() => ear(440) < 0.001, 'silent');
      done('well');"#,
    );
    assert_eq!(asked(&mut t), "Let localhost use the microphone?");
    assert!(!t.app.is_heard());
    t.app.key(Key::Escape, Mods::default());
    t.until(|t| t == "click");
    assert!(t.app.sheet.is_none());
    t.click();
    asked(&mut t);
    let yes = t.app.asking_parts().unwrap().yes;
    t.click_at(yes.x + 5.0, yes.y + 5.0);
    t.until(|t| t == "heard");
    // The toolbar says so, and ends it.
    assert!(t.app.is_heard());
    let r = t.app.button_rect(Button::Microphone);
    t.click_at(r.x + 20.0, r.y + 10.0);
    assert_eq!(t.until(|t| t.starts_with("done")), "done well");
    assert!(!t.app.is_heard());
}

#[test]
fn a_page_hears_the_microphone_if_the_user_says_so() {
    microphone(false);
}

#[test]
fn a_page_in_a_room_hears_the_microphone_if_the_user_says_so() {
    microphone(true);
}

/// The demo's page, for trying a microphone.
#[test]
fn the_demo_plays_back_what_arrived() {
    std::env::set_var("COGGG_FAKE_MICROPHONE", "tone:440");
    let mut t = Test::new(false, "done('');");
    t.app
        .navigate_to(Url::parse("coggg://demo/call.html").unwrap());
    t.until(|t| t == "A call with yourself");
    let said = |t: &Test, what: &str| {
        let d = &t.app.page.as_ref().unwrap().styled.doc;
        let p = d.get_element_by_id("said").unwrap();
        d.text_content(p).contains(what)
    };
    let end = Instant::now() + Duration::from_secs(25);
    t.app.key(Key::Tab, Mods::default());
    t.app.key(Key::Enter, Mods::default());
    asked(&mut t);
    let yes = t.app.asking_parts().unwrap().yes;
    t.click_at(yes.x + 5.0, yes.y + 5.0);
    while !said(&t, "That was it") {
        assert!(!said(&t, "work"), "it didn't work");
        assert!(Instant::now() < end, "it took too long");
        t.turn();
    }
    assert!(said(&t, "This is what arrived") && said(&t, ", 0 lost"));
}

#[test]
#[ignore]
fn tried_by_hand() {
    let s = std::fs::read_to_string(std::env::var("SCRIPT").unwrap()).unwrap();
    let mut t = both(std::env::var("ROOMS").is_ok(), &s);
    println!("{}", t.until(|t| t.starts_with("done") || t == "click"));
    t.click();
    if std::env::var_os("ALLOW").is_some() {
        println!("{}", asked(&mut t));
        let yes = t.app.asking_parts().unwrap().yes;
        t.click_at(yes.x + 5.0, yes.y + 5.0);
    }
    println!("{}", t.until(|t| t.starts_with("done")));
}
