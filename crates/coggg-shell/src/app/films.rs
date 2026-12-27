//! Films in the page (3.6): their controls, drawn and used without the
//! page's scripts, and how large their pictures are wanted. What the user
//! does goes to `media.js`, which has the state of each film.

use super::{BrowserApp, Key, Mods};
use crate::canvas::{rgb, rgba, Canvas};
use coggg_browser::{Page, Place};
use coggg_engine::dom::NodeId;
use coggg_engine::film::{Film, State};
use coggg_engine::{FontSpec, Rect, TextMeasurer};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Controls over a film that plays go when the mouse rests for so long.
const REST: Duration = Duration::from_secs(3);
/// The bar with the controls, and its buttons.
const BAR: f32 = 40.0;
const BUTTON: f32 = 32.0;
const PAD: f32 = 6.0;

/// A part of the controls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Part {
    Play,
    /// The time line.
    Line,
    Mute,
    Volume,
    Full,
}

#[derive(Default)]
pub(crate) struct Films {
    /// The size each film was last told to come in.
    sizes: HashMap<u64, (u32, u32)>,
    /// What the mouse holds.
    held: Option<(NodeId, Part)>,
    moved: Option<Instant>,
}

/// Where the parts are.
struct Places {
    bar: Rect,
    play: Rect,
    line: Rect,
    /// The time in words begins here, if there is room for it.
    words: Option<f32>,
    mute: Option<Rect>,
    volume: Option<Rect>,
    full: Option<Rect>,
}

fn places(r: Rect, film: bool, state: &State) -> Places {
    let bar = match film {
        true => Rect::new(r.x, (r.bottom() - BAR).max(r.y), r.width, BAR.min(r.height)),
        false => r,
    };
    let mid = bar.y + bar.height / 2.0;
    let button = |x: f32| Rect::new(x, mid - BUTTON / 2.0, BUTTON, BUTTON);
    let play = button(bar.x + PAD);
    let mut right = bar.right() - PAD;
    let mut take = |w: f32, room: f32| {
        // What matters less goes where there is little room.
        (bar.width >= room).then(|| {
            right -= w;
            right
        })
    };
    let full = take(BUTTON, 120.0).filter(|_| film).map(button);
    let sound = state.sound;
    let volume = take(56.0, 260.0).filter(|_| sound);
    let volume = volume.map(|x| Rect::new(x, mid - 8.0, 48.0, 16.0));
    let mute = take(BUTTON, 160.0).filter(|_| sound).map(button);
    let wide = words(state).len() as f32 * 6.2 + 10.0;
    let words = (bar.width >= 200.0 + wide).then(|| play.right() + 4.0);
    let from = words.map_or(play.right() + 6.0, |x| x + wide);
    let to = right - 8.0;
    Places {
        bar,
        play,
        line: Rect::new(from, mid - 8.0, (to - from).max(0.0), 16.0),
        words,
        mute,
        volume,
        full,
    }
}

fn clock(t: f64) -> String {
    let t = if t.is_finite() { t.max(0.0) as u64 } else { 0 };
    let (h, m, s) = (t / 3600, t / 60 % 60, t % 60);
    match h {
        0 => format!("{m}:{s:02}"),
        _ => format!("{h}:{m:02}:{s:02}"),
    }
}

/// `0:05 / 3:20`
fn words(s: &State) -> String {
    match s.duration {
        Some(d) if d.is_finite() => format!("{} / {}", clock(s.time), clock(d)),
        _ => clock(s.time),
    }
}

/// How far along `r` something is, from 0 to 1.
fn along(r: Rect, x: f32) -> f64 {
    f64::from(((x - r.x) / r.width.max(1.0)).clamp(0.0, 1.0))
}

/// Every page may make a sound: the public web tests ask for that.
static FREE: AtomicBool = AtomicBool::new(false);

pub fn allow_sound() {
    FREE.store(true, Ordering::Relaxed);
}

impl BrowserApp {
    /// Whether the page may make a sound: its user has done something in it,
    /// or in another page of its site that led here.
    pub(crate) fn may_sound(&self) -> bool {
        let known = |p: &Page| self.touched_site.as_ref() == Some(&p.url.site_text());
        FREE.load(Ordering::Relaxed) || self.page.as_ref().is_some_and(known)
    }

    fn film(&self, n: NodeId) -> Option<(&Film, bool)> {
        let doc = &self.page.as_ref()?.styled.doc;
        Some((doc.films.get(&n)?, doc.tag(n) == Some("video")))
    }

    /// Whether the controls of a film are to be seen now.
    fn shows_controls(&self, n: NodeId, film: bool, s: &State) -> bool {
        let rests = self.films.moved.is_none_or(|m| m.elapsed() > REST);
        let over = self.hover_node == Some(n) && !rests;
        let held = self.films.held.is_some_and(|h| h.0 == n);
        let keys = self.script_focus == Some(n) && self.by_keys;
        !film || s.paused || s.ended || over || held || keys
    }

    pub(crate) fn draw_film_controls(
        &mut self,
        n: NodeId,
        canvas: &mut Canvas,
        r: Rect,
        clip: Rect,
    ) {
        let video = self.page.as_ref().map(|p| p.styled.doc.tag(n)) == Some(Some("video"));
        let film = self.film(n).map(|f| (f.0.state.clone(), f.0.words.clone()));
        let (state, captions) = film.unwrap_or_default();
        let Some(clip) = clip.intersection(&r) else {
            return;
        };
        let shown = self.controlled(n).is_some() && self.shows_controls(n, video, &state);
        if video && !captions.is_empty() {
            let above = if shown { BAR } else { 0.0 };
            self.draw_captions(&captions, canvas, r, above, clip);
        }
        if !shown {
            return;
        }
        let p = places(r, video, &state);
        let (ink, dim, faint) = match video {
            true => (rgb(0xffffff), rgba(0xffffff, 0x99), rgba(0xffffff, 0x4d)),
            false => (rgb(0x1f2329), rgba(0x1f2329, 0x80), rgba(0x1f2329, 0x33)),
        };
        if video {
            canvas.fill_rect(p.bar, rgba(0x000000, 0xa6), clip);
        } else {
            let round = [(p.bar.height / 2.0).min(27.0); 4];
            canvas.fill_rounded(p.bar, round, rgb(0xf1f3f4), clip);
        }
        let icon = |b: Rect, points: &[(f32, f32)]| -> Vec<(f32, f32)> {
            let (cx, cy) = (b.x + b.width / 2.0, b.y + b.height / 2.0);
            points.iter().map(|(x, y)| (cx + x, cy + y)).collect()
        };
        // To play, to stop, or to begin again.
        if state.failed {
            let cross = [[(-6.0, -6.0), (6.0, 6.0)], [(6.0, -6.0), (-6.0, 6.0)]];
            for l in cross {
                canvas.stroke_polyline(&icon(p.play, &l), 2.0, dim, clip);
            }
        } else if state.paused || state.ended {
            let t = [(-5.0, -8.0), (8.0, 0.0), (-5.0, 8.0)];
            canvas.fill_polygon(&icon(p.play, &t), ink, clip);
        } else {
            for x in [-6.0, 2.0] {
                let t = [(x, -7.0), (x + 4.0, -7.0), (x + 4.0, 7.0), (x, 7.0)];
                canvas.fill_polygon(&icon(p.play, &t), ink, clip);
            }
        }
        if let Some(x) = p.words {
            let font = FontSpec {
                size: 12.0,
                ..FontSpec::PLAIN
            };
            let base = p.bar.y + p.bar.height / 2.0 + 4.0;
            // Why it can't be played, as far as there is room for it.
            let text = match state.failed && !state.why.is_empty() {
                true => {
                    let room = (p.bar.x + p.bar.width - x - 8.0).max(0.0);
                    let most = (room / 6.5) as usize;
                    let mut t: String = state.why.chars().take(most).collect();
                    if t.len() < state.why.len() && most > 1 {
                        t.pop();
                        t.push('…');
                    }
                    t
                }
                false => words(&state),
            };
            canvas.draw_text(&self.fonts, &text, x, base, font, ink, clip);
        }
        let mut slide = |r: Rect, done: f64, there: &[(f64, f64)]| {
            if r.width <= 0.0 {
                return;
            }
            let y = r.y + r.height / 2.0 - 2.0;
            let w = f64::from(r.width);
            let mut part = |a: f64, b: f64, c| {
                let (a, b) = (
                    (a.clamp(0.0, 1.0) * w) as f32,
                    (b.clamp(0.0, 1.0) * w) as f32,
                );
                let r = Rect::new(r.x + a, y, (b - a).max(0.0), 4.0);
                canvas.fill_rounded(r, [2.0; 4], c, clip);
            };
            part(0.0, 1.0, faint);
            there.iter().for_each(|(a, b)| part(*a, *b, faint));
            part(0.0, done, ink);
            let x = r.x + (done.clamp(0.0, 1.0) * w) as f32;
            let knob = Rect::new(x - 5.0, y - 3.0, 10.0, 10.0);
            canvas.fill_rounded(knob, [5.0; 4], ink, clip);
        };
        let long = state.duration.filter(|d| d.is_finite() && *d > 0.0);
        let of = |t: f64| long.map_or(0.0, |d| t / d);
        let there: Vec<_> = state.buffered.iter().map(|b| (of(b.0), of(b.1))).collect();
        slide(p.line, of(state.time), &there);
        let volume = if state.muted { 0.0 } else { state.volume };
        if let Some(r) = p.volume {
            slide(r, volume, &[]);
        }
        if let Some(b) = p.mute {
            let horn = [
                (-8.0, -3.0),
                (-4.0, -3.0),
                (1.0, -8.0),
                (1.0, 8.0),
                (-4.0, 3.0),
                (-8.0, 3.0),
            ];
            canvas.fill_polygon(&icon(b, &horn), ink, clip);
            if volume <= 0.0 {
                for l in [[(4.0, -3.0), (10.0, 3.0)], [(10.0, -3.0), (4.0, 3.0)]] {
                    canvas.stroke_polyline(&icon(b, &l), 1.6, ink, clip);
                }
            } else {
                let waves = if volume > 0.5 { 2 } else { 1 };
                for w in 1..=waves {
                    let k = w as f32;
                    let arc = [
                        (2.5 + k, -2.2 * k - 1.0),
                        (3.5 + 1.6 * k, 0.0),
                        (2.5 + k, 2.2 * k + 1.0),
                    ];
                    canvas.stroke_polyline(&icon(b, &arc), 1.6, ink, clip);
                }
            }
        }
        if let Some(b) = p.full {
            for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                let l = [(x * 3.0, y * 7.0), (x * 7.0, y * 7.0), (x * 7.0, y * 3.0)];
                canvas.stroke_polyline(&icon(b, &l), 1.8, ink, clip);
            }
        }
    }

    /// Captions, line by line, in the middle of the lower edge.
    fn draw_captions(&self, text: &str, canvas: &mut Canvas, r: Rect, above: f32, clip: Rect) {
        let font = FontSpec {
            size: (r.height * 0.055).clamp(11.0, 44.0).round(),
            ..FontSpec::PLAIN
        };
        let high = (font.size * 1.35).round();
        let wide = |t: &str| self.fonts.width(t, &font);
        // What is too long goes on in the next line.
        let mut lines: Vec<String> = Vec::new();
        for line in text.lines() {
            let mut now = String::new();
            for word in line.split(' ') {
                let longer = match now.is_empty() {
                    true => word.to_string(),
                    false => format!("{now} {word}"),
                };
                if !now.is_empty() && wide(&longer) > r.width * 0.9 {
                    lines.push(std::mem::replace(&mut now, word.to_string()));
                } else {
                    now = longer;
                }
            }
            lines.push(now);
        }
        let mut y = r.bottom() - above - r.height * 0.04 - high * lines.len() as f32;
        for line in lines.iter().filter(|l| !l.is_empty()) {
            let w = wide(line);
            let x = r.x + (r.width - w) / 2.0;
            let back = Rect::new(x - 6.0, y, w + 12.0, high);
            canvas.fill_rect(back, rgba(0x000000, 0xc0), clip);
            let base = y + high * 0.5 + font.size * 0.36;
            canvas.draw_text(&self.fonts, line, x, base, font, rgb(0xffffff), clip);
            y += high;
        }
    }

    /// A film's picture is drawn so many pixels wide: that is the size its
    /// pictures should come in, unless a script wants to see them.
    pub(crate) fn film_drawn(&mut self, n: NodeId, width: f32, height: f32) {
        let Some((film, _)) = self.film(n) else {
            return;
        };
        let (Some(own), number) = (film.size, film.number) else {
            return;
        };
        let enough = film.whole || width >= own.0 as f32 || height >= own.1 as f32;
        // In even numbers, and not smaller again for every little change.
        let even = |v: f32| ((v.max(2.0) / 2.0).ceil() * 2.0) as u32;
        let want = match enough {
            true => (0, 0),
            false => (even(width), even(height)),
        };
        let was = self.films.sizes.get(&number).copied();
        let fits = |w: (u32, u32)| {
            w == want || w.0 >= want.0 && want.0 > 0 && f64::from(w.0) < f64::from(want.0) * 1.3
        };
        if was.is_some_and(fits) {
            return;
        }
        self.films.sizes.insert(number, want);
        if let Some(c) = &self.crew {
            c.borrow().size_film(number, want);
        }
    }

    /// The film a page's node is, if it has controls.
    fn controlled(&self, n: NodeId) -> Option<bool> {
        let doc = &self.page.as_ref()?.styled.doc;
        let e = doc.element(n)?;
        let film = matches!(e.tag.as_str(), "video" | "audio");
        (film && e.attr("controls").is_some()).then_some(e.tag == "video")
    }

    /// A press on a film at a point of the document: whether it was for its
    /// controls.
    pub(crate) fn press_film(&mut self, n: NodeId, x: f32, y: f32) -> bool {
        let Some(video) = self.controlled(n) else {
            return false;
        };
        let Some((_, r)) = self.control_boxes(n) else {
            return false;
        };
        let state = self.film(n).map(|f| f.0.state.clone()).unwrap_or_default();
        let p = places(r, video, &state);
        let on = |r: Option<Rect>| r.is_some_and(|r| r.contains(x, y));
        // A line is thin; near it is good enough.
        let near = |r: Rect| Rect::new(r.x - 4.0, p.bar.y, r.width + 8.0, p.bar.height);
        let part = if !p.bar.contains(x, y) {
            // The picture itself: as in other browsers, that is the button.
            Part::Play
        } else if on(Some(p.play)) {
            Part::Play
        } else if on(p.mute) {
            Part::Mute
        } else if on(p.full) {
            Part::Full
        } else if on(p.volume.map(near)) {
            Part::Volume
        } else if on(Some(near(p.line))) {
            Part::Line
        } else {
            return true;
        };
        self.focus_pressed(Some(n));
        self.films.held = Some((n, part));
        match part {
            Part::Play => self.do_to_film(n, "toggle", 0.0),
            Part::Mute => self.do_to_film(n, "mute", 0.0),
            Part::Full => self.do_to_film(n, "full", 0.0),
            Part::Line | Part::Volume => self.drag_film(x),
        }
        true
    }

    /// The mouse moved: whether a film's time line or volume follows it.
    pub(crate) fn film_mouse(&mut self) -> bool {
        self.films.moved = Some(Instant::now());
        if self.films.held.is_none() {
            return false;
        }
        if let Some((x, _)) = self.to_doc(self.mouse) {
            self.drag_film(x);
        }
        true
    }

    fn drag_film(&mut self, x: f32) {
        let Some((n, part @ (Part::Line | Part::Volume))) = self.films.held else {
            return;
        };
        let Some((_, r)) = self.control_boxes(n) else {
            return;
        };
        let Some((film, video)) = self.film(n) else {
            return;
        };
        let state = film.state.clone();
        let p = places(r, video, &state);
        match (part, p.volume, state.duration) {
            (Part::Volume, Some(v), _) => self.do_to_film(n, "volume", along(v, x)),
            (Part::Line, _, Some(d)) if d.is_finite() => {
                self.do_to_film(n, "seek", along(p.line, x) * d)
            }
            _ => {}
        }
    }

    /// Whether the mouse held a part of a film's controls until now.
    pub(crate) fn release_film(&mut self) -> bool {
        self.films.held.take().is_some()
    }

    /// Keys for the film that has the keyboard.
    pub(crate) fn film_key(&mut self, key: &Key, mods: Mods) -> bool {
        let Some(n) = self.script_focus else {
            return false;
        };
        if self.controlled(n).is_none() || mods.primary() || mods.alt {
            return false;
        }
        let state = self.film(n).map(|f| f.0.state.clone()).unwrap_or_default();
        let seek = |t: f64| Some(("seek", t));
        let louder = |by: f64| Some(("volume", (state.volume + by).clamp(0.0, 1.0)));
        let end = state.duration.filter(|d| d.is_finite());
        let what = match key {
            Key::Space | Key::Enter => Some(("toggle", 0.0)),
            Key::Left => seek((state.time - 5.0).max(0.0)),
            Key::Right => seek((state.time + 5.0).min(end.unwrap_or(f64::MAX))),
            Key::Home => seek(0.0),
            Key::End => end.map(|e| ("seek", e)),
            Key::Up => louder(0.1),
            Key::Down => louder(-0.1),
            Key::Char(c) if c.eq_ignore_ascii_case("m") => Some(("mute", 0.0)),
            Key::Char(c) if c.eq_ignore_ascii_case("f") => Some(("full", 0.0)),
            _ => None,
        };
        let Some((what, value)) = what else {
            return false;
        };
        self.do_to_film(n, what, value);
        true
    }

    fn do_to_film(&mut self, n: NodeId, what: &str, value: f64) {
        let out = self.with_scripts(|ps, doc, env| ps.film(doc, env, n, what, value));
        if let Some(out) = out {
            self.apply_script_outcome(out);
        }
    }

    /// The films of the page, in its order.
    fn nth_film(&self, n: usize) -> Option<&Film> {
        let films = &self.page.as_ref()?.styled.doc.films;
        let mut all: Vec<_> = films.iter().collect();
        all.sort_by_key(|f| f.0 .0);
        all.get(n).map(|f| f.1)
    }

    /// What the controls of a film show, for tests.
    pub fn film_state(&self, n: usize) -> Option<State> {
        self.nth_film(n).map(|f| f.state.clone())
    }

    /// The captions a film has now, for tests.
    pub fn film_words(&self, n: usize) -> Option<String> {
        self.nth_film(n).map(|f| f.words.clone())
    }

    /// Another page is shown.
    pub(crate) fn drop_films(&mut self) {
        self.films = Films::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_in_words() {
        assert_eq!((clock(5.9), clock(65.0)), ("0:05".into(), "1:05".into()));
        assert_eq!(
            (clock(3725.0), clock(f64::NAN)),
            ("1:02:05".into(), "0:00".into())
        );
        let mut s = State {
            time: 3.0,
            ..State::default()
        };
        assert_eq!(words(&s), "0:03");
        s.duration = Some(200.0);
        assert_eq!(words(&s), "0:03 / 3:20");
        s.duration = Some(f64::INFINITY);
        assert_eq!(words(&s), "0:03");
    }

    #[test]
    fn parts_have_their_places() {
        let s = State {
            duration: Some(100.0),
            ..State::default()
        };
        for (w, h) in [(640.0, 360.0), (300.0, 54.0), (150.0, 100.0), (20.0, 10.0)] {
            for film in [true, false] {
                let p = places(Rect::new(10.0, 20.0, w, h), film, &s);
                let all = [Some(p.play), p.mute, p.volume, p.full, Some(p.line)];
                let mut last = p.play.x;
                // None covers another one, from left to right.
                for r in [Some(p.play), Some(p.line), p.mute, p.volume, p.full] {
                    let Some(r) = r.filter(|r| r.width > 0.0) else {
                        continue;
                    };
                    assert!(r.x >= last - 0.01, "{w}×{h}: {r:?} after {last}");
                    last = r.right();
                }
                assert!(p.full.is_none() || film);
                assert!(w < 200.0 || all[..3].iter().all(|r| r.is_some()) || w < 260.0);
            }
        }
        assert_eq!(along(Rect::new(10.0, 0.0, 100.0, 5.0), 60.0), 0.5);
    }
}
