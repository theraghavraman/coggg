//! Sound that scripts make (5.0).

use coggg_browser::Fetcher;
use coggg_shell::app::BrowserApp;
use coggg_shell::canvas::Canvas;
use coggg_shell::headless;
use coggg_shell::room::host::Rooms;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};
use url::Url;

struct Test {
    app: BrowserApp,
    f: Fetcher,
    dir: std::path::PathBuf,
}

impl Test {
    /// A page with this script. It says how it went with `done(text)`.
    fn new(name: &str, rooms: bool, script: &str) -> Test {
        let dir = std::env::temp_dir().join(format!("coggg-{name}-{rooms}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let page = format!("<!DOCTYPE html><title>…</title><body style='margin:0;height:500px'><script>
            const done = (t) => {{ document.title = 'done ' + t; }};
            const near = (a, b, d = 0.01) => Math.abs(a - b) <= d;
            const check = (v, what) => {{ if (!v) throw new Error('not ' + what); }};
            const throws = async (f, name) => {{ try {{ await f(); }} catch (e) {{ return check(e.name === name, `${{name}} but ${{e}}`); }} throw new Error('no ' + name); }};
            (async () => {{ {script} }})().catch((e) => done(e.stack || e));
            </script></body>");
        let path = dir.join("page.html");
        std::fs::write(&path, page).unwrap();
        coggg_shell::media::line::program(env!("CARGO_BIN_EXE_coggg").into());
        let f = Fetcher::new();
        let mut app = BrowserApp::with_fetcher(f.clone());
        app.set_size(900.0, 600.0);
        if rooms {
            let exe = env!("CARGO_BIN_EXE_coggg").into();
            app.rooms = Some(Rc::new(Rooms::new(exe, f.clone(), Arc::new(|| {}))));
        }
        app.navigate_to(Url::from_file_path(&path).unwrap());
        Test { app, f, dir }
    }

    fn title(&self) -> String {
        self.app.tab_info(self.app.active_tab()).0
    }

    fn until(&mut self, done: impl Fn(&str) -> bool) -> String {
        let mut canvas = Canvas::new(900, 600, 1.0);
        let end = Instant::now() + Duration::from_secs(15);
        while Instant::now() < end {
            self.app.room_news();
            headless::settle(&mut self.app, &self.f);
            self.app.draw(&mut canvas);
            if done(&self.title()) {
                return self.title();
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("it came to {:?}", self.title());
    }

    fn click(&mut self) {
        self.app.mouse_move(100.0, 200.0);
        self.app.mouse_down(100.0, 200.0);
        self.app.mouse_up();
    }
}

impl Drop for Test {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn all_well(name: &str, script: &str) {
    let mut t = Test::new(name, false, script);
    assert_eq!(t.until(|t| t.starts_with("done")), "done well");
}

#[test]
fn an_offline_context_works_a_graph_out() {
    all_well(
        "offline",
        "const c = new OfflineAudioContext(2, 4800, 48000);
         check(c.state === 'suspended' && c.length === 4800 && c.destination.channelCount === 2, 'a context');
         const o = new OscillatorNode(c, { frequency: 1000 }), g = c.createGain(), p = c.createStereoPanner();
         g.gain.value = 0.5; p.pan.value = 1;
         check(near(g.gain.value, 0.5) && g.gain.defaultValue === 1 && g.gain instanceof AudioParam, 'a param');
         check(o.connect(g).connect(p).connect(c.destination) === c.destination, 'chaining');
         let ended = 0; o.onended = (e) => { ended++; check(e.target === o, 'the target'); };
         o.start(0); o.stop(0.05);
         g.gain.setValueAtTime(0.5, 0).linearRampToValueAtTime(0, 0.05);
         let complete; c.oncomplete = (e) => { complete = e.renderedBuffer; };
         const b = await c.startRendering();
         check(b instanceof AudioBuffer && b.length === 4800 && b.numberOfChannels === 2 && near(b.duration, 0.1), 'a buffer');
         const l = b.getChannelData(0), r = b.getChannelData(1);
         check(near(l[12], 0, 0.001) && near(r[12], 0.5, 0.01) && near(r[1212], 0.25, 0.01) && r[2500] === 0, 'the sound ' + [l[12], r[12], r[1212]]);
         await new Promise((f) => setTimeout(f));
         check(complete === b && ended === 1 && c.state === 'closed', 'the events ' + ended);
         await throws(() => c.startRendering(), 'InvalidStateError');
         done('well');",
    );
}

#[test]
fn buffers_filters_and_mistakes() {
    all_well(
        "nodes",
        "const c = new OfflineAudioContext(1, 256, 8000);
         const b = c.createBuffer(1, 4, 8000);
         b.copyToChannel(new Float32Array([1, 2, 3, 4]), 0);
         const out = new Float32Array(2); b.copyFromChannel(out, 0, 1);
         check(out[0] === 2 && out[1] === 3, 'copying');
         const s = new AudioBufferSourceNode(c, { buffer: b, loop: true, loopStart: 0.00025, loopEnd: 0.0005 });
         const m = c.createChannelMerger(2), sp = c.createChannelSplitter(2);
         s.connect(m, 0, 1); m.connect(sp); sp.connect(c.destination, 1); s.start();
         const l = (await c.startRendering()).getChannelData(0);
         check([1, 2, 3, 4, 3, 4, 3].every((v, i) => l[i] === v), 'a loop ' + l.slice(0, 7));
         const live = new AudioContext();
         const f = live.createBiquadFilter(); f.type = 'highpass'; f.frequency.value = 1000; f.type = 'nonsense';
         check(f.type === 'highpass' && f.Q.value === 1 && live.sampleRate === 48000, 'a filter');
         const hz = new Float32Array([10, 1000, 20000]), mag = new Float32Array(3), turn = new Float32Array(3);
         f.getFrequencyResponse(hz, mag, turn);
         check(mag[0] < 0.01 && near(mag[1], 1.12, 0.02) && near(mag[2], 1, 0.02), 'its answer ' + mag);
         const w = live.createWaveShaper(); w.curve = new Float32Array([-1, 0, 1]); check(w.curve.length === 3, 'a curve');
         const a = live.createAnalyser(); a.fftSize = 256;
         const bytes = new Uint8Array(a.frequencyBinCount); a.getByteTimeDomainData(bytes); check(bytes[5] === 128, 'silence');
         a.getByteFrequencyData(bytes); check(bytes[5] === 0, 'no tone');
         const db = new Float32Array(4); a.getFloatFrequencyData(db); check(db[0] === -Infinity, 'nothing in decibels');
         await throws(() => { a.fftSize = 100; }, 'IndexSizeError');
         await throws(() => new AudioContext({ sampleRate: 1 }), 'NotSupportedError');
         await throws(() => new AudioNode(), 'TypeError');
         await throws(() => f.connect(c.destination), 'InvalidAccessError');
         await throws(() => f.connect(live.destination, 3), 'IndexSizeError');
         await throws(() => f.frequency.exponentialRampToValueAtTime(0, 1), 'RangeError');
         const o = live.createOscillator();
         await throws(() => o.stop(), 'InvalidStateError');
         o.start(); await throws(() => o.start(), 'InvalidStateError');
         o.setPeriodicWave(live.createPeriodicWave([0, 1], [0, 0])); check(o.type === 'custom', 'its own wave');
         f.disconnect(); f.connect(live.destination); f.disconnect(live.destination, 0, 0);
         f.frequency.setValueCurveAtTime([1, 2], 1, 1);
         await throws(() => f.frequency.setValueAtTime(3, 1.5), 'NotSupportedError');
         live.listener.setPosition(1, 2, 3); check(live.listener.positionZ.value === 3, 'the listener');
         check(live.createPanner().distanceModel === 'inverse' && live.audioWorklet === undefined, 'the rest');
         await live.close(); check(live.state === 'closed', 'closed');
         await throws(() => live.resume(), 'InvalidStateError');
         live.createGain().gain.value = 1;
         done('well');",
    );
}

#[test]
fn files_are_unpacked() {
    let text = |b: &[u8]| coggg_browser::socket::base64(b);
    let wav = text(include_bytes!("../../coggg-media/tests/data/sound.wav"));
    let ogg = text(include_bytes!(
        "../../coggg-media/tests/data/sound.vorbis.ogg"
    ));
    all_well(
        "unpack",
        &format!(
            "const c = new OfflineAudioContext(1, 1, 48000);
             const file = (t) => Uint8Array.from(atob(t), (c) => c.charCodeAt(0)).buffer;
             for (const t of ['{wav}', '{ogg}']) {{
               const f = file(t); let called;
               const b = await c.decodeAudioData(f, (b) => {{ called = b; }});
               check(near(b.duration, 2, 0.01) && b.sampleRate === 48000, 'its length ' + b.duration + ' ' + b.sampleRate);
               const l = b.getChannelData(0); let top = 0; for (const v of l) top = Math.max(top, Math.abs(v));
               check(top > 0.05 && top <= 1.1, 'its sound ' + top);
               check(called === b && f.byteLength === 0, 'the old way');
             }}
             await throws(() => c.decodeAudioData(new ArrayBuffer(100)), 'EncodingError');
             done('well');"
        ),
    );
}

/// Only after a click; then time goes on, sources end, and a script's own
/// blocks are asked for.
fn it_plays(rooms: bool) {
    let mut t = Test::new(
        "live",
        rooms,
        "const c = new AudioContext(), o = c.createOscillator(), a = c.createAnalyser();
         await new Promise((f) => setTimeout(f, 50));
         check(c.state === 'suspended' && c.currentTime === 0, 'silent at first');
         let states = []; c.onstatechange = () => states.push(c.state);
         const s = c.createScriptProcessor(256, 1, 1); let blocks = 0, heard = 0;
         s.onaudioprocess = (e) => { blocks++; heard = Math.max(heard, ...e.inputBuffer.getChannelData(0)); e.outputBuffer.getChannelData(0).set(e.inputBuffer.getChannelData(0)); };
         o.connect(s); s.connect(a); a.connect(c.destination); o.start();
         const later = c.resume(); document.title = 'ready';
         await later; check(c.state === 'running', 'running');
         const begun = performance.now(), from = c.currentTime;
         await new Promise((f) => setTimeout(f, 600));
         const l = new Uint8Array(a.fftSize); a.getByteTimeDomainData(l);
         check(blocks > 50 && heard > 0.9 && Math.max(...l) > 200, 'heard ' + [blocks, heard, Math.max(...l)]);
         const went = c.currentTime - from, took = (performance.now() - begun) / 1000;
         // It stands still where a loudspeaker begins late, but never runs
         // ahead. That it doesn't stop for good is tried in calls.rs.
         check(went > 0.15 && went < took + 0.15, `in time: ${went} in ${took}`);
         const ended = new Promise((f) => { o.onended = f; }); o.stop(); await ended;
         await c.suspend(); const stood = c.currentTime;
         await new Promise((f) => setTimeout(f, 100));
         check(c.currentTime === stood && c.state === 'suspended', 'it stands');
         await new Promise((f) => setTimeout(f)); check(states.join() === 'running,suspended', states);
         done('well');",
    );
    t.until(|t| t == "ready");
    t.click();
    assert_eq!(t.until(|t| t.starts_with("done")), "done well");
}

#[test]
fn it_plays_after_a_click() {
    it_plays(false);
}

#[test]
fn it_plays_in_a_room() {
    it_plays(true);
}
