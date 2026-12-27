//! The public web tests (web-platform-tests): `coggg --web-tests` reads what
//! to run from its standard input, a line each, and answers each line with a
//! line of JSON. `scripts/web-tests.py` starts the tests' server, hands the
//! work to several of these processes and adds up the score.
//!
//! ```text
//! script SECONDS ADDRESS
//! picture SECONDS ADDRESS REFERENCE == 0-0 0-0
//! ```
//!
//! A script test says itself what passed. A picture test passes when the page
//! looks like its reference (or, with `!=`, doesn't); the two ranges at the
//! end are how much a colour may differ and in how many pixels.

use crate::app::{BrowserApp, Key, Mods};
use crate::headless;
use coggg_browser::Fetcher;
use std::io::{BufRead, Write};
use std::time::{Duration, Instant};
use url::Url;

/// The window the tests are written for.
const WINDOW: (u32, u32) = (800, 600);
/// How much of a page's time goes by between two looks at it.
const STEP_MS: f64 = 50.0;

/// Text as a JSON string.
fn quoted(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

struct Test {
    app: BrowserApp,
    fetcher: Fetcher,
    begun: Instant,
    limit: Duration,
    /// How much of the page's own time has gone by, in milliseconds. It runs
    /// ahead of the clock, as nobody waits for a timer here.
    gone: f64,
}

impl Test {
    fn open(url: &Url, limit: Duration) -> Test {
        let fetcher = Fetcher::new();
        fetcher.set_download_dir(None);
        let mut app = BrowserApp::with_fetcher(fetcher.clone());
        // Drawn without the browser's own controls: the window is the page.
        let (w, h) = (WINDOW.0 as f32, WINDOW.1 as f32);
        app.set_size(w, h);
        let page = app.page_rect();
        app.set_size(2.0 * w - page.width, 2.0 * h - page.height);
        app.navigate_to(url.clone());
        let mut t = Test {
            app,
            fetcher,
            begun: Instant::now(),
            limit,
            gone: 0.0,
        };
        t.settle();
        t
    }

    fn settle(&mut self) {
        headless::settle(&mut self.app, &self.fetcher);
        // A test's helper windows open as tabs; the test itself is the first.
        if self.app.active_tab() != 0 {
            self.app.select_tab(0);
        }
    }

    fn late(&self) -> bool {
        // The tests' own time limit is a timer of the page. A page that hasn't
        // come to an end when that is long over never will.
        self.begun.elapsed() > self.limit || self.gone > self.limit.as_secs_f64() * 1000.0 + 3000.0
    }

    fn step(&mut self) {
        // In longer steps after a while: most tests are over soon or late.
        let step = STEP_MS.max(self.gone / 10.0).min(500.0);
        self.gone += step;
        headless::wait(&mut self.app, &self.fetcher, step);
        self.settle();
    }

    /// What the page's `testdriver.js` asks for: clicks and keys.
    fn drive(&mut self) {
        let asked = self
            .app
            .eval_script("self.__cogggTake ? __cogggTake() : ''");
        for line in asked.lines() {
            let mut parts = line.splitn(3, '\t');
            let (Some(id), Some(what)) = (parts.next(), parts.next()) else {
                continue;
            };
            let rest = parts.next().unwrap_or("");
            let page = self.app.page_rect();
            let at = || {
                let (x, y) = rest.split_once(',')?;
                let (x, y): (f32, f32) = (x.parse().ok()?, y.parse().ok()?);
                Some((page.x + x, page.y + y))
            };
            match (what, at()) {
                ("move", Some((x, y))) => self.app.mouse_move(x, y),
                ("down", _) => {
                    let (x, y) = self.app.mouse_position();
                    self.app.mouse_down(x, y);
                }
                ("up", _) => self.app.mouse_up(),
                ("key", _) => {
                    let (name, shift) = match rest.strip_prefix("Shift+") {
                        Some(n) => (n, true),
                        None => (rest, false),
                    };
                    let mods = Mods {
                        shift,
                        ..Mods::default()
                    };
                    if name.chars().count() == 1 {
                        let key = match name {
                            " " => Key::Space,
                            n => Key::Char(n.to_string()),
                        };
                        self.app.key(key, mods);
                    } else {
                        let _ = headless::press_key(&mut self.app, &self.fetcher, rest);
                    }
                }
                _ => {}
            }
            self.settle();
            if !id.is_empty() {
                self.app
                    .eval_script(&format!("self.__cogggDone && __cogggDone({id})"));
                self.settle();
            }
        }
    }

    /// Until `done` says something, or the time is over.
    fn until(&mut self, done: &str) -> Option<String> {
        loop {
            let said = self.app.eval_script(done);
            if !said.is_empty() {
                return Some(said);
            }
            if self.late() {
                return None;
            }
            self.drive();
            self.step();
        }
    }

    fn picture(&mut self) -> Option<Vec<u8>> {
        // The page's own time: `reftest-wait` on the root, then what loads.
        let ready = "var r = document.documentElement; \
            r && (r.classList.contains('reftest-wait') || r.classList.contains('test-wait')) \
            ? '' : 'yes'";
        self.app.eval_script(
            "document.documentElement?.dispatchEvent(new Event('TestRendered', {bubbles: true}))",
        );
        self.until(ready)?;
        headless::settle(&mut self.app, &self.fetcher);
        let r = self.app.page_rect();
        let (w, h) = self.app.size();
        let canvas = headless::frame(&mut self.app, w as u32, h as u32);
        let row = canvas.pixmap.width() as usize * 4;
        let data = canvas.pixmap.data();
        let mut out = Vec::with_capacity((WINDOW.0 * WINDOW.1 * 4) as usize);
        for y in r.y as usize..(r.y + r.height) as usize {
            let from = y * row + r.x as usize * 4;
            out.extend_from_slice(data.get(from..from + r.width as usize * 4)?);
        }
        Some(out)
    }
}

fn script_test(url: &Url, limit: Duration) -> String {
    let mut t = Test::open(url, limit);
    // A page whose scripts didn't get as far as the tests' own never will.
    if t.app.eval_script("self.add_completion_callback ? '1' : ''") != "1" {
        t.step();
        if t.app.eval_script("self.add_completion_callback ? '1' : ''") != "1" {
            let (_, errors) = t.app.script_console();
            let error = errors.first().map(String::as_str).unwrap_or("");
            let said = format!("the tests didn't start. {error}");
            return format!("{{\"status\":\"ERROR\",\"message\":{}}}", quoted(&said));
        }
    }
    match t.until("self.__cogggResult || ''") {
        Some(json) => json,
        None => {
            let part = t.app.eval_script("self.__cogggSoFar ? __cogggSoFar() : ''");
            if part.is_empty() {
                let (_, errors) = t.app.script_console();
                let error = errors.first().map(String::as_str).unwrap_or("");
                format!("{{\"status\":\"TIMEOUT\",\"message\":{}}}", quoted(error))
            } else {
                part
            }
        }
    }
}

/// How far two pictures are apart: the most that one colour of a pixel
/// differs, and how many pixels do.
fn difference(a: &[u8], b: &[u8]) -> (u8, usize) {
    if a.len() != b.len() {
        return (255, usize::MAX);
    }
    let mut most = 0;
    let mut count = 0;
    for (p, q) in a.chunks_exact(4).zip(b.chunks_exact(4)) {
        if p != q {
            count += 1;
            for i in 0..3 {
                most = most.max(p[i].abs_diff(q[i]));
            }
        }
    }
    (most, count)
}

fn range(s: Option<&str>) -> (usize, usize) {
    let s = s.unwrap_or("0");
    let (a, b) = s.split_once('-').unwrap_or((s, s));
    (a.parse().unwrap_or(0), b.parse().unwrap_or(0))
}

fn picture_test(
    url: &Url,
    reference: &Url,
    equal: bool,
    colour: (usize, usize),
    pixels: (usize, usize),
    limit: Duration,
) -> String {
    let keep = std::env::var_os("COGGG_WEB_TESTS_PICTURES");
    let shoot = |u: &Url, name: &str| {
        let mut t = Test::open(u, limit);
        let shot = t.picture();
        if let (Some(dir), Some(p)) = (&keep, &shot) {
            let rows = p.len() / (WINDOW.0 as usize * 4);
            let size = tiny_skia::IntSize::from_wh(WINDOW.0, rows as u32);
            let map = size.and_then(|s| tiny_skia::Pixmap::from_vec(p.clone(), s));
            if let Some(m) = map {
                let _ = m.save_png(std::path::Path::new(dir).join(name));
            }
        }
        shot
    };
    let (Some(a), Some(b)) = (shoot(url, "test.png"), shoot(reference, "reference.png")) else {
        return "{\"status\":\"TIMEOUT\"}".to_string();
    };
    let (most, count) = difference(&a, &b);
    let same = count == 0
        || (most as usize <= colour.1
            && count <= pixels.1
            && (most as usize) >= colour.0
            && count >= pixels.0);
    if same == equal {
        "{\"status\":\"PASS\"}".to_string()
    } else {
        format!("{{\"status\":\"FAIL\",\"message\":\"{count} pixels differ, by up to {most}\"}}")
    }
}

fn run_line(line: &str) -> Result<String, String> {
    let mut words = line.split_whitespace();
    let kind = words.next().unwrap_or("");
    let seconds: f64 = words
        .next()
        .and_then(|s| s.parse().ok())
        .ok_or("no time limit")?;
    let limit = Duration::from_secs_f64(seconds.clamp(0.1, 600.0));
    let mut address = || {
        let a = words.next().ok_or("no address")?;
        Url::parse(a).map_err(|e| e.to_string())
    };
    match kind {
        "script" => Ok(script_test(&address()?, limit)),
        "picture" => {
            let (test, reference) = (address()?, address()?);
            let equal = words.next() != Some("!=");
            let colour = range(words.next());
            let pixels = range(words.next());
            Ok(picture_test(
                &test, &reference, equal, colour, pixels, limit,
            ))
        }
        _ => Err(format!("unknown kind of test: {kind}")),
    }
}

/// Run what comes in until there is no more.
pub fn run() {
    crate::app::films::allow_sound();
    let input = std::io::stdin().lock();
    for line in input.lines().map_while(Result::ok) {
        if line.trim().is_empty() {
            continue;
        }
        let begun = Instant::now();
        let done = std::panic::catch_unwind(|| run_line(&line));
        let result = match done {
            Ok(Ok(json)) => json,
            Ok(Err(e)) => format!("{{\"status\":\"ERROR\",\"message\":{}}}", quoted(&e)),
            Err(p) => {
                let said = p
                    .downcast_ref::<String>()
                    .map(String::as_str)
                    .or(p.downcast_ref::<&str>().copied())
                    .unwrap_or("");
                format!("{{\"status\":\"CRASH\",\"message\":{}}}", quoted(said))
            }
        };
        let mut out = std::io::stdout().lock();
        // On a line of its own, whatever the page made the engine print.
        let took = begun.elapsed().as_millis();
        let _ = writeln!(out, "\u{1}{{\"ms\":{took},\"result\":{result}}}");
        let _ = out.flush();
    }
}
