//! Drawing with a graphics card (4.3). The context stays as it is, with all
//! that scripts gave it in its own memory. The card gets copies of what a
//! drawing needs; of what it drew itself it alone has the pixels, until
//! somebody asks for them. What it can't do, or a card that breaks, ends
//! this: everything comes back and the processor goes on.

use crate::card::*;
use crate::context::*;
use crate::format::*;
use crate::ir::*;
use crate::raster::{Blend, Face, State};
use crate::tex::*;
use crate::ty::{Dim, Ty};
use crate::wgsl::{self, Eye, AHEAD};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

/// Whether a level is as it was, and who has its pixels.
#[derive(Clone, Copy, Debug, Default)]
pub struct Mark {
    pub stamp: u64,
    /// Only the card has them.
    pub away: bool,
}

impl PartialEq for Mark {
    fn eq(&self, _: &Mark) -> bool {
        true
    }
}

/// A number nobody had before.
pub fn stamp() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

impl Mark {
    pub fn new() -> Mark {
        Mark {
            stamp: stamp(),
            away: false,
        }
    }
}

/// A picture the card has a copy of.
struct Held {
    id: u64,
    form: Form,
    /// Of each level's sides, which state of it the card has.
    stamps: Vec<u64>,
}

/// Which numbers a stream is made of.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Wanted {
    buffer: u32,
    ty: u32,
    size: u32,
    normal: bool,
    whole: bool,
    stride: usize,
    from: usize,
    /// How many the shader takes.
    count: usize,
    /// For copies: how many for each, and of how many.
    each: Option<(u32, usize)>,
    /// Without a buffer the same again and again.
    constant: Option<[u32; 4]>,
}

struct Stream {
    id: u64,
    stamp: u64,
    used: u64,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct Listed {
    /// Buffer, type and where it begins; or the first corner.
    elements: Option<(u32, u32, usize)>,
    first: usize,
    count: usize,
    mode: u32,
}

struct Listing {
    id: u64,
    stamp: u64,
    used: u64,
    count: u32,
    high: u32,
}

pub struct Carded {
    card: Box<dyn Card>,
    textures: HashMap<u32, Held>,
    renders: HashMap<u32, Held>,
    screen: Option<(Held, Option<Held>)>,
    streams: HashMap<Wanted, Stream>,
    lists: HashMap<Listed, Listing>,
    shaders: HashMap<(u64, Vec<Eye>, u32), u64>,
    pipes: HashMap<Pipe, u64>,
    /// Pictures shown.
    shows: u64,
}

impl Drop for Carded {
    fn drop(&mut self) {
        let pictures = self.textures.values().chain(self.renders.values());
        let mut ids: Vec<u64> = pictures.map(|h| h.id).collect();
        if let Some((c, d)) = &self.screen {
            ids.push(c.id);
            ids.extend(d.iter().map(|d| d.id));
        }
        ids.extend(self.streams.values().map(|s| s.id));
        ids.extend(self.lists.values().map(|s| s.id));
        ids.extend(self.shaders.values());
        ids.extend(self.pipes.values());
        self.card.say(Order::Drop { ids });
        self.card.say(Order::Flush {});
    }
}

/// The card can't do this: the processor takes over.
struct No;
type Can<T> = Result<T, No>;

fn kind(l: &Level, samples: usize) -> Can<Kind> {
    Ok(match &l.texels {
        Texels::Byte(_) if l.srgb => Kind::Srgb,
        Texels::Byte(_) => Kind::Byte,
        Texels::Float(_) => {
            // Those with 32 bits, but where samples have to be mixed.
            let large = matches!(l.format, 0x822e | 0x8230 | 0x8814 | 0x8815);
            if large && samples == 1 {
                Kind::Float
            } else {
                Kind::Half
            }
        }
        Texels::Int(_) if samples > 1 => return Err(No),
        Texels::Int(_) => Kind::Int,
        Texels::Depth(_) => Kind::Depth,
    })
}

/// A level's pixels as the card wants them.
fn bytes(l: &Level, kind: Kind) -> Vec<u8> {
    match &l.texels {
        Texels::Byte(v) => v.as_flattened().to_vec(),
        Texels::Float(v) if kind == Kind::Half => v
            .as_flattened()
            .iter()
            .flat_map(|f| to_half(*f).to_le_bytes())
            .collect(),
        Texels::Float(v) => {
            let v = v.as_flattened().iter();
            v.flat_map(|f| f.to_le_bytes()).collect()
        }
        Texels::Int(v) => {
            let v = v.as_flattened().iter();
            v.flat_map(|f| f.to_le_bytes()).collect()
        }
        Texels::Depth(_) => Vec::new(),
    }
}

/// The card's bytes as pixels.
fn texels(b: &[u8], kind: Kind) -> Texels {
    match kind {
        Kind::Byte | Kind::Srgb => Texels::Byte(b.as_chunks::<4>().0.to_vec()),
        Kind::Half => {
            let all = b.as_chunks::<8>().0.iter();
            let one =
                |p: &[u8; 8], k: usize| from_half(u16::from_le_bytes([p[k * 2], p[k * 2 + 1]]));
            Texels::Float(all.map(|p| std::array::from_fn(|k| one(p, k))).collect())
        }
        Kind::Float => {
            let all = b.as_chunks::<16>().0.iter();
            let one = |p: &[u8; 16], k: usize| f32::from_le_bytes(p.as_chunks::<4>().0[k]);
            Texels::Float(all.map(|p| std::array::from_fn(|k| one(p, k))).collect())
        }
        Kind::Int => {
            let all = b.as_chunks::<16>().0.iter();
            let one = |p: &[u8; 16], k: usize| u32::from_le_bytes(p.as_chunks::<4>().0[k]);
            Texels::Int(all.map(|p| std::array::from_fn(|k| one(p, k))).collect())
        }
        Kind::Depth | Kind::Both => Texels::Depth(Vec::new()),
    }
}

/// Where a drawing goes, with what each target is.
struct Goal {
    place: Place,
    colors: Vec<Option<(Kind, [bool; 4])>>,
    deep: Option<Kind>,
    samples: u32,
    stencil: bool,
}

impl Carded {
    fn new(card: Box<dyn Card>) -> Carded {
        Carded {
            card,
            textures: HashMap::new(),
            renders: HashMap::new(),
            screen: None,
            streams: HashMap::new(),
            lists: HashMap::new(),
            shaders: HashMap::new(),
            pipes: HashMap::new(),
            shows: 0,
        }
    }

    fn forget(&mut self, ids: Vec<u64>) {
        if !ids.is_empty() {
            self.card.say(Order::Drop { ids });
        }
    }

    /// A target that begins all the same.
    fn wipe_new(&mut self, id: u64, form: &Form, level: u32, layer: u32, l: Option<&Level>) {
        let part = Part { id, level, layer };
        let size = |n: u32| (n >> level).max(1);
        let (width, height) = (size(form.size[0]), size(form.size[1]));
        let deep = !form.kind.is_color();
        let color = Color {
            kind: form.kind,
            write: [true; 4],
        };
        let c = l.map_or([0; 4], |l| {
            if l.texels.is_empty() {
                [0; 4]
            } else {
                l.bits(0)
            }
        });
        self.card.say(Order::Wipe {
            place: Place {
                colors: if deep { vec![] } else { vec![Some(part)] },
                depth: deep.then_some(part),
                width,
                height,
            },
            colors: if deep { vec![] } else { vec![Some(color)] },
            color: c,
            depth: deep.then_some(f32::from_bits(c[0])),
            stencil: (form.kind == Kind::Both).then_some(0),
            stencil_mask: 255,
            scissor: [0, 0, width, height],
        });
    }

    /// Bring the card's copy of a texture up to date.
    fn texture(&mut self, id: u32, t: &mut Texture) -> Can<u64> {
        let first = t.levels.iter().flatten().flatten().next().ok_or(No)?;
        let largest = t.level(0, 0).ok_or(No);
        // Without the largest: as large as it would be.
        let (w, h, d, kind) = match largest {
            Ok(l) => (l.width, l.height, l.depth, kind(l, 1)?),
            Err(_) => {
                let n = t.levels.iter().position(|l| l.iter().any(Option::is_some));
                let n = n.unwrap_or(0) as u32;
                (
                    first.width << n,
                    first.height << n,
                    first.depth,
                    kind(first, 1)?,
                )
            }
        };
        let deep = if t.dim == Dim::Cube { 6 } else { d };
        let most = w.max(h).max(if t.dim == Dim::D3 { d } else { 1 });
        if w == 0 || h == 0 || d == 0 || most > self.card.can().longest || deep > 2048 {
            return Err(No);
        }
        let full = 32 - most.leading_zeros();
        let form = Form {
            dim: t.dim,
            kind,
            size: [w, h, deep],
            levels: (t.levels.len() as u32).clamp(1, full),
            samples: 1,
        };
        let sides = if t.dim == Dim::Cube { 6 } else { 1 };
        let held = self.textures.get(&id);
        // More levels than now are no reason for a new one.
        let good = held.is_some_and(|h| {
            let same = Form {
                levels: h.form.levels,
                ..form
            };
            h.form == same && h.form.levels >= form.levels
        });
        if !good {
            // What only the old one has goes on to the new.
            let old = self.textures.remove(&id);
            let new = stamp();
            self.card.say(Order::Make { id: new, form });
            let mut stamps = vec![0; form.levels as usize * sides];
            if let Some(old) = old {
                for (i, l) in t.levels.iter_mut().flatten().enumerate() {
                    let Some(l) = l.as_mut().filter(|l| l.mark.away) else {
                        continue;
                    };
                    let (level, side) = ((i / sides) as u32, (i % sides) as u32);
                    let fits = old.form.kind == form.kind
                        && level < form.levels
                        && form.kind.is_color()
                        && (old.form.size[0] >> level).max(1) == l.width
                        && (old.form.size[1] >> level).max(1) == l.height;
                    if !fits || t.dim == Dim::D3 {
                        return Err(No);
                    }
                    let layers = if t.dim == Dim::Array { d } else { 1 };
                    for k in 0..layers {
                        let layer = side + k;
                        let part = |id| Part { id, level, layer };
                        let all = [0.0, 0.0, l.width as f32, l.height as f32];
                        self.card.say(Order::Blit {
                            from: part(old.id),
                            to: part(new),
                            source: all,
                            goal: all,
                            smooth: false,
                            scissor: [0, 0, l.width, l.height],
                            write: [true; 4],
                        });
                    }
                    stamps[i] = l.mark.stamp;
                }
                self.forget(vec![old.id]);
            }
            let held = Held {
                id: new,
                form,
                stamps,
            };
            self.textures.insert(id, held);
        }
        let held = self.textures.get_mut(&id).ok_or(No)?;
        let (new, form) = (held.id, held.form);
        let mut fresh = Vec::new();
        for (level, all) in t.levels.iter().enumerate() {
            for (side, l) in all.iter().enumerate() {
                let Some(l) = l else { continue };
                let Some(s) = held.stamps.get_mut(level * sides + side) else {
                    continue;
                };
                if *s == l.mark.stamp {
                    continue;
                }
                let size = |n: u32| (n >> level).max(1);
                let deep = if t.dim == Dim::D3 { size(d) } else { d };
                if [l.width, l.height, l.depth] != [size(w), size(h), deep]
                    || self::kind(l, 1)? != form.kind
                {
                    // One that doesn't belong to the others is never read.
                    continue;
                }
                *s = l.mark.stamp;
                fresh.push((level as u32, side as u32, l));
            }
        }
        for (level, side, l) in fresh {
            if form.kind.is_color() {
                self.card.say(Order::Fill {
                    id: new,
                    level,
                    layer: side,
                    size: [l.width, l.height, l.depth],
                    bytes: Lump(bytes(l, form.kind)),
                });
                continue;
            }
            // Depths can only be drawn: all the same is no problem.
            let Texels::Depth(v) = &l.texels else {
                return Err(No);
            };
            if v.iter().any(|d| *d != v[0]) {
                return Err(No);
            }
            for k in 0..if t.dim == Dim::Array { d } else { 1 } {
                self.wipe_new(new, &form, level, side + k, Some(l));
            }
        }
        Ok(new)
    }

    fn render(&mut self, id: u32, r: &Render) -> Can<u64> {
        let l = &r.level;
        let mut kind = kind(l, r.samples)?;
        if kind == Kind::Depth && r.stencil.is_some() {
            kind = Kind::Both;
        }
        let form = Form {
            dim: Dim::D2,
            kind,
            size: [l.width, l.height, 1],
            levels: 1,
            samples: r.samples as u32,
        };
        if l.width == 0 || l.height == 0 || l.width.max(l.height) > self.card.can().longest {
            return Err(No);
        }
        if let Some(h) = self.renders.get(&id) {
            if h.form == form && h.stamps[0] == l.mark.stamp {
                return Ok(h.id);
            }
            let old = h.id;
            self.renders.remove(&id);
            self.forget(vec![old]);
        }
        let new = stamp();
        self.card.say(Order::Make { id: new, form });
        self.wipe_new(new, &form, 0, 0, Some(l));
        let stamps = vec![l.mark.stamp];
        let held = Held {
            id: new,
            form,
            stamps,
        };
        self.renders.insert(id, held);
        Ok(new)
    }

    fn stream(&mut self, w: Wanted, b: Option<&Buffer>, make: impl FnOnce() -> Vec<u8>) -> u64 {
        let stamp_now = b.map_or(0, |b| b.stamp);
        let shows = self.shows;
        let new = match self.streams.get_mut(&w) {
            Some(s) => {
                s.used = shows;
                if s.stamp == stamp_now {
                    return s.id;
                }
                s.stamp = stamp_now;
                s.id
            }
            None => {
                let id = stamp();
                let s = Stream {
                    id,
                    stamp: stamp_now,
                    used: shows,
                };
                self.streams.insert(w, s);
                id
            }
        };
        self.card.say(Order::Stream {
            id: new,
            bytes: Lump(make()),
        });
        new
    }

    /// Leave what wasn't used for a while.
    fn tidy(&mut self) {
        self.shows += 1;
        if !self.shows.is_multiple_of(64) {
            return;
        }
        let old = self.shows - 64;
        let mut ids = Vec::new();
        self.streams.retain(|_, s| {
            if s.used < old {
                ids.push(s.id);
            }
            s.used >= old
        });
        self.lists.retain(|_, s| {
            if s.used < old {
                ids.push(s.id);
            }
            s.used >= old
        });
        self.forget(ids);
    }
}

/// The part of a list of corners in the order the card wants: of a triangle
/// the last corner first, whose values go for all of it.
fn turned(s: &Shapes) -> Vec<u32> {
    match s {
        Shapes::Points(v) => v.clone(),
        Shapes::Lines(v) => v.iter().flat_map(|l| [l[1], l[0]]).collect(),
        Shapes::Triangles(v) => v.iter().flat_map(|t| [t[2], t[0], t[1]]).collect(),
    }
}

fn overlap(a: [i32; 4], b: [i32; 4]) -> [i32; 4] {
    let (x, y) = (a[0].max(b[0]), a[1].max(b[1]));
    let r = a[0].saturating_add(a[2]).min(b[0].saturating_add(b[2]));
    let t = a[1].saturating_add(a[3]).min(b[1].saturating_add(b[3]));
    [x, y, (r - x).max(0), (t - y).max(0)]
}

impl Context {
    /// Draw with `card` from now on.
    pub fn use_card(&mut self, card: Box<dyn Card>) {
        self.card = Some(Box::new(Carded::new(card)));
    }

    /// Whether a card draws.
    pub fn on_card(&self) -> bool {
        self.card.is_some()
    }

    /// What `f` makes of the card. If the card can't, or is gone, the
    /// processor has everything afterwards.
    pub(crate) fn by_card(
        &mut self,
        f: impl FnOnce(&mut Context, &mut Carded) -> Result<Does, NotThis>,
    ) -> Option<Does> {
        let mut c = self.card.take()?;
        let r = f(self, &mut c);
        let gone = c.card.gone();
        self.card = Some(c);
        match r {
            Ok(d) if !gone => Some(d),
            d => {
                if std::env::var_os("COGGG_GPU_ERRORS").is_some() {
                    eprintln!(
                        "coggg graphics: back to the processor ({}, gone: {gone})",
                        if d.is_err() { "not this" } else { "done" }
                    );
                }
                self.go_home();
                None
            }
        }
    }

    /// Everything back from the card; it isn't used any more.
    pub fn go_home(&mut self) {
        let Some(mut c) = self.card.take() else {
            return;
        };
        let read =
            |c: &mut Carded, h: &Held, l: &mut Level, level: u32, layer: u32, samples: usize| {
                let layers = if h.form.dim == Dim::Cube { 1 } else { l.depth };
                let mut all = Vec::new();
                for k in 0..layers {
                    let from = Part {
                        id: h.id,
                        level,
                        layer: layer + k,
                    };
                    let at = [0, 0, l.width, l.height];
                    let b = if h.form.kind.is_color() && !c.card.gone() {
                        c.card.ask(Order::Read { from, at })
                    } else {
                        None
                    };
                    let one = (l.width * l.height) as usize;
                    let b = b.filter(|b| b.len() == one * h.form.kind.bytes());
                    match b {
                        Some(b) => all.push(texels(&b, h.form.kind)),
                        None if h.form.kind.is_color() => all.push(l.texels.like(one)),
                        None => all.push(Texels::Depth(vec![1.0; one])),
                    }
                }
                l.texels = joined(all, samples);
                l.mark = Mark::new();
            };
        for (id, h) in std::mem::take(&mut c.textures) {
            let Some(t) = self.textures.get_mut(&id) else {
                continue;
            };
            for (level, all) in t.levels.iter_mut().enumerate() {
                for (side, l) in all.iter_mut().enumerate() {
                    if let Some(l) = l.as_mut().filter(|l| l.mark.away) {
                        read(&mut c, &h, l, level as u32, side as u32, 1);
                    }
                }
            }
            c.forget(vec![h.id]);
        }
        for (id, h) in std::mem::take(&mut c.renders) {
            if let Some(r) = self.renders.get_mut(&id).filter(|r| r.level.mark.away) {
                read(&mut c, &h, &mut r.level, 0, 0, r.samples);
            }
            c.forget(vec![h.id]);
        }
        if let Some((h, d)) = c.screen.take() {
            let (w, height, n) = (self.screen.width, self.screen.height, self.screen.samples);
            let mut l = Level {
                width: w as u32,
                height: height as u32,
                depth: 1,
                format: 0x8058,
                srgb: false,
                texels: Texels::Byte(Vec::new()),
                mark: Mark::new(),
            };
            read(&mut c, &h, &mut l, 0, 0, n);
            if let Some(Some(s)) = self.screen.colors.first_mut() {
                if s.texels.len() == l.texels.len() {
                    s.texels = l.texels;
                }
            }
            c.forget(vec![h.id]);
            c.forget(d.iter().map(|d| d.id).collect());
        }
    }

    /// The colours of a target from the card: a part of it, one sample a
    /// pixel. `None` if the processor has them itself.
    pub(crate) fn read_by_card(
        &mut self,
        at: Option<[i32; 4]>,
    ) -> Option<Option<(Level, [i32; 2])>> {
        self.card.as_ref()?;
        let mut got = None;
        let id = self.read_frame;
        let _ = self.by_card(|gl, c| {
            let (_, w, h, _) = gl.status(id);
            let (part, format, srgb, kind) = if id == 0 {
                gl.ready_screen(c)?;
                let h = &c.screen.as_ref().ok_or(NotThis)?.0;
                let part = Part {
                    id: h.id,
                    level: 0,
                    layer: 0,
                };
                let format = if gl.wishes.alpha { 0x8058 } else { 0x8051 };
                (part, format, false, h.form.kind)
            } else {
                let f = &gl.frames[&id];
                let i = f.reads.wrapping_sub(0x8ce0) as usize;
                let Some(a) = f.colors.get(i).copied() else {
                    return Ok(Err(INVALID_OPERATION));
                };
                let (l, away) = match a {
                    Attached::None => return Ok(Err(INVALID_OPERATION)),
                    Attached::Render(r) => {
                        let l = &gl.renders.get(&r).ok_or(NotThis)?.level;
                        (l, l.mark.away)
                    }
                    Attached::Texture(t, level, side, _) => {
                        let t = gl.textures.get(&t).ok_or(NotThis)?;
                        let l = t.level(side, level).ok_or(NotThis)?;
                        (l, l.mark.away)
                    }
                };
                if !away {
                    return Ok(Ok(()));
                }
                let (format, srgb) = (l.format, l.srgb);
                let (part, kind, _) = gl.part(c, a)?;
                (part, format, srgb, kind)
            };
            let whole = [0, 0, w as i32, h as i32];
            let [x, y, w, h] = overlap(at.unwrap_or(whole), whole);
            let none = w == 0 || h == 0;
            let b = if none {
                Some(Vec::new())
            } else {
                let at = [x, y, w, h].map(|v| v as u32);
                c.card.ask(Order::Read { from: part, at })
            };
            let b = b.filter(|b| b.len() == (w * h) as usize * kind.bytes());
            let l = Level {
                width: w as u32,
                height: h as u32,
                depth: 1,
                format,
                srgb,
                texels: texels(&b.ok_or(NotThis)?, kind),
                mark: Mark::new(),
            };
            got = Some((l, [x, y]));
            Ok(Ok(()))
        })?;
        Some(got)
    }

    /// The screen's targets on the card, empty if it was shown.
    fn ready_screen(&mut self, c: &mut Carded) -> Result<(), NotThis> {
        let s = &self.screen;
        let kinds = (
            Kind::Byte,
            match (&s.depth, &s.stencil) {
                (_, Some(_)) => Some(Kind::Both),
                (Some(_), None) => Some(Kind::Depth),
                _ => None,
            },
        );
        let form = |kind| Form {
            dim: Dim::D2,
            kind,
            size: [s.width as u32, s.height as u32, 1],
            levels: 1,
            samples: s.samples as u32,
        };
        if s.width == 0 || s.height == 0 || s.width.max(s.height) as u32 > c.card.can().longest {
            return Err(NotThis);
        }
        let good = c
            .screen
            .as_ref()
            .is_some_and(|(a, _)| a.form == form(kinds.0));
        if !good {
            if let Some((a, b)) = c.screen.take() {
                c.forget(vec![a.id]);
                c.forget(b.iter().map(|b| b.id).collect());
            }
            let make = |c: &mut Carded, kind| {
                let id = stamp();
                let form = form(kind);
                c.card.say(Order::Make { id, form });
                Held {
                    id,
                    form,
                    stamps: Vec::new(),
                }
            };
            let color = make(c, kinds.0);
            let depth = kinds.1.map(|k| make(c, k));
            c.screen = Some((color, depth));
        }
        if std::mem::take(&mut self.shown) || !good {
            let (w, h) = (s.width as u32, s.height as u32);
            let (a, b) = c.screen.as_ref().ok_or(NotThis)?;
            let part = |id| Part {
                id,
                level: 0,
                layer: 0,
            };
            let write = [true; 4];
            let opaque = if self.wishes.alpha { 0 } else { 1f32.to_bits() };
            let o = Order::Wipe {
                place: Place {
                    colors: vec![Some(part(a.id))],
                    depth: b.as_ref().map(|b| part(b.id)),
                    width: w,
                    height: h,
                },
                colors: vec![Some(Color {
                    kind: Kind::Byte,
                    write,
                })],
                color: [0, 0, 0, opaque],
                depth: Some(1.0),
                stencil: Some(0),
                stencil_mask: 255,
                scissor: [0, 0, w, h],
            };
            c.card.say(o);
        }
        Ok(())
    }

    /// The canvas has another size, or the same again.
    pub(crate) fn renew_screen(&mut self) {
        if let Some(c) = &mut self.card {
            if let Some((a, b)) = c.screen.take() {
                c.forget(vec![a.id]);
                c.forget(b.iter().map(|b| b.id).collect());
            }
        }
    }

    /// Where something attached is on the card, what it is and which
    /// channels it has.
    fn part(&mut self, c: &mut Carded, a: Attached) -> Result<(Part, Kind, [bool; 4]), NotThis> {
        let has = |f: u32| kept(f).map_or([true; 4], |k| k.2);
        match a {
            Attached::None => Err(NotThis),
            Attached::Render(r) => {
                let x = self.renders.get(&r).ok_or(NotThis)?;
                let id = c.render(r, x)?;
                let part = Part {
                    id,
                    level: 0,
                    layer: 0,
                };
                Ok((part, c.renders[&r].form.kind, has(x.level.format)))
            }
            Attached::Texture(t, level, side, layer) => {
                let x = self.textures.get_mut(&t).ok_or(NotThis)?;
                let id = c.texture(t, x)?;
                let form = c.textures[&t].form;
                let l = x.level(side, level).ok_or(NotThis)?;
                if level as u32 >= form.levels || (form.size[0] >> level).max(1) != l.width {
                    return Err(NotThis);
                }
                let part = Part {
                    id,
                    level: level as u32,
                    layer: (side + layer) as u32,
                };
                Ok((part, form.kind, has(l.format)))
            }
        }
    }

    /// The same for what is copied from: a slice of a solid can't be.
    fn source(&mut self, c: &mut Carded, a: Attached) -> Result<(Part, Kind), NotThis> {
        if let Attached::Texture(t, ..) = a {
            if self.textures.get(&t).is_some_and(|t| t.dim == Dim::D3) {
                return Err(NotThis);
            }
        }
        self.part(c, a).map(|p| (p.0, p.1))
    }

    /// Where drawing goes. All of it is the card's from now on.
    fn goal(&mut self, c: &mut Carded) -> Result<Goal, NotThis> {
        let id = self.draw_frame;
        let (_, w, h, samples) = self.status(id);
        let mut g = Goal {
            place: Place {
                width: w as u32,
                height: h as u32,
                ..Default::default()
            },
            colors: Vec::new(),
            deep: None,
            samples: samples as u32,
            stencil: false,
        };
        if id == 0 {
            self.ready_screen(c)?;
            self.fresh = true;
            let (a, b) = c.screen.as_ref().ok_or(NotThis)?;
            let part = |h: &Held| Part {
                id: h.id,
                level: 0,
                layer: 0,
            };
            g.place.colors.push(Some(part(a)));
            let has = [true, true, true, self.wishes.alpha];
            g.colors.push(Some((Kind::Byte, has)));
            g.place.depth = b.as_ref().map(part);
            g.deep = b.as_ref().map(|b| b.form.kind);
            g.stencil = self.screen.stencil.is_some();
            // A stencil alone: nothing tests depths.
            return Ok(g);
        }
        let f = self.frames[&id].clone();
        let last = f.colors.iter().rposition(|a| *a != Attached::None);
        for (i, a) in f.colors.iter().enumerate().take(last.map_or(0, |l| l + 1)) {
            let on = f.draws[i] == 0x8ce0 + i as u32;
            if !on || *a == Attached::None {
                g.place.colors.push(None);
                g.colors.push(None);
                continue;
            }
            let (part, kind, has) = self.part(c, *a)?;
            g.place.colors.push(Some(part));
            g.colors.push(Some((kind, has)));
            self.taken_away(*a);
        }
        let deep = match (f.depth, f.stencil) {
            (Attached::None, Attached::None) => None,
            (d, Attached::None) => Some(d),
            (Attached::None, s) => Some(s),
            (d, s) if d == s => Some(d),
            _ => return Err(NotThis),
        };
        if let Some(d) = deep {
            let (part, kind, _) = self.part(c, d)?;
            g.place.depth = Some(part);
            g.deep = Some(kind);
            g.stencil = kind == Kind::Both && f.stencil != Attached::None;
            self.taken_away(d);
        }
        Ok(g)
    }

    /// Only the card has the pixels of this now.
    fn taken_away(&mut self, a: Attached) {
        let l = match a {
            Attached::None => None,
            Attached::Render(r) => self.renders.get_mut(&r).map(|r| &mut r.level),
            Attached::Texture(t, level, side, _) => {
                let t = self.textures.get_mut(&t);
                t.and_then(|t| t.levels.get_mut(level)?.get_mut(side)?.as_mut())
            }
        };
        if let Some(l) = l {
            l.mark.away = true;
        }
    }

    /// The pixels of a texture that only the card has, if any.
    pub(crate) fn fetch(&mut self, id: u32) {
        let t = self.textures.get(&id);
        if !t.is_some_and(|t| t.levels.iter().flatten().flatten().any(|l| l.mark.away)) {
            return;
        }
        self.by_card(|gl, c| {
            let h = c.textures.get_mut(&id).ok_or(NotThis)?;
            let t = gl.textures.get_mut(&id).ok_or(NotThis)?;
            let sides = if t.dim == Dim::Cube { 6 } else { 1 };
            for (i, l) in t.levels.iter_mut().flatten().enumerate() {
                let Some(l) = l.as_mut().filter(|l| l.mark.away) else {
                    continue;
                };
                if !h.form.kind.is_color() {
                    return Err(NotThis);
                }
                let mut all = Vec::new();
                for k in 0..l.depth {
                    let from = Part {
                        id: h.id,
                        level: (i / sides) as u32,
                        layer: (i % sides) as u32 + k,
                    };
                    let at = [0, 0, l.width, l.height];
                    let b = c.card.ask(Order::Read { from, at }).ok_or(NotThis)?;
                    all.push(texels(&b, h.form.kind));
                }
                l.texels = joined(all, 1);
                l.mark.away = false;
            }
            Ok(Ok(()))
        });
    }

    pub(crate) fn show_by_card(&mut self) -> Option<Vec<u8>> {
        self.card.as_ref()?;
        let mut out = None;
        let _ = self.by_card(|gl, c| {
            gl.ready_screen(c)?;
            gl.shown = !gl.wishes.keep;
            let id = c.screen.as_ref().ok_or(NotThis)?.0.id;
            let from = Part {
                id,
                level: 0,
                layer: 0,
            };
            let multiply = gl.wishes.alpha && !gl.wishes.multiplied;
            let b = c.card.ask(Order::Show { from, multiply });
            let n = gl.screen.width * gl.screen.height * 4;
            out = Some(b.filter(|b| b.len() == n).ok_or(NotThis)?);
            c.tidy();
            Ok(Ok(()))
        })?;
        out
    }

    pub(crate) fn wipe_by_card(
        &mut self,
        only: Option<usize>,
        color: Option<[u32; 4]>,
        depth: Option<f32>,
        stencil: Option<u8>,
    ) -> Option<Does> {
        self.card.as_ref()?;
        let on = self.is_on(0xc11).then_some(self.scissor);
        self.by_card(|gl, c| {
            if gl.status(gl.draw_frame).0 != 0x8cd5 {
                return Ok(Err(INVALID_FRAMEBUFFER));
            }
            let g = gl.goal(c)?;
            let whole = [0, 0, g.place.width as i32, g.place.height as i32];
            let s = overlap(on.unwrap_or(whole), whole);
            if s[2] == 0 || s[3] == 0 {
                return Ok(Ok(()));
            }
            let mask = gl.mask;
            let one = |(i, x): (usize, &Option<(Kind, [bool; 4])>)| {
                let (kind, has) = (*x)?;
                if color.is_none() || only.is_some_and(|o| o != i) {
                    return None;
                }
                let write = [0, 1, 2, 3].map(|k| mask[k] && has[k]);
                Some(Color { kind, write })
            };
            let colors = g.colors.iter().enumerate().map(one).collect();
            c.card.say(Order::Wipe {
                colors,
                color: color.unwrap_or_default(),
                depth: depth
                    .filter(|_| gl.depth_mask && g.deep.is_some())
                    .map(|d| d.clamp(0.0, 1.0)),
                stencil: stencil.filter(|_| g.stencil).map(|s| s as u32),
                stencil_mask: gl.faces[0].write as u32,
                scissor: s.map(|v| v as u32),
                place: g.place,
            });
            Ok(Ok(()))
        })
    }

    /// `blitFramebuffer`, from corner to corner.
    pub(crate) fn blit_by_card(
        &mut self,
        from: [i32; 4],
        to: [i32; 4],
        what: u32,
        smooth: bool,
    ) -> Option<Does> {
        self.card.as_ref()?;
        let on = self.is_on(0xc11).then_some(self.scissor);
        self.by_card(|gl, c| {
            let bad = |gl: &Context, f| gl.status(f).0 != 0x8cd5;
            if bad(gl, gl.read_frame) || bad(gl, gl.draw_frame) {
                return Ok(Err(INVALID_FRAMEBUFFER));
            }
            let mut pairs = Vec::new();
            let read = gl.read_frame;
            if what & 0x4000 != 0 {
                let part = if read == 0 {
                    gl.ready_screen(c)?;
                    let h = &c.screen.as_ref().ok_or(NotThis)?.0;
                    let part = Part {
                        id: h.id,
                        level: 0,
                        layer: 0,
                    };
                    Some((part, h.form.kind))
                } else {
                    let f = &gl.frames[&read];
                    let i = f.reads.wrapping_sub(0x8ce0) as usize;
                    let a = f.colors.get(i).copied().unwrap_or_default();
                    if a == Attached::None {
                        return Ok(Err(INVALID_OPERATION));
                    }
                    Some(gl.source(c, a)?)
                };
                pairs.push((part, true));
            }
            if what & 0x100 != 0 && read != gl.draw_frame {
                let part = if read == 0 {
                    gl.ready_screen(c)?;
                    let h = c.screen.as_ref().ok_or(NotThis)?.1.as_ref();
                    h.map(|h| {
                        let part = Part {
                            id: h.id,
                            level: 0,
                            layer: 0,
                        };
                        (part, h.form.kind)
                    })
                } else {
                    match gl.frames[&read].depth {
                        Attached::None => None,
                        a => Some(gl.source(c, a)?),
                    }
                };
                pairs.push((part, false));
            }
            let g = gl.goal(c)?;
            let whole = [0, 0, g.place.width as i32, g.place.height as i32];
            let s = overlap(on.unwrap_or(whole), whole);
            for (part, color) in pairs {
                let Some((part, kind)) = part else { continue };
                let goals: Vec<(Part, Kind, [bool; 4])> = if color {
                    let all = g.place.colors.iter().zip(&g.colors);
                    all.filter_map(|(p, k)| Some(((*p)?, (*k)?.0, (*k)?.1)))
                        .collect()
                } else {
                    let d = g.place.depth.zip(g.deep);
                    d.map(|(p, k)| (p, k, [true; 4])).into_iter().collect()
                };
                for (to_part, k, has) in goals {
                    let same = k == kind || color && (k == Kind::Int) == (kind == Kind::Int);
                    if part == to_part || !same && color {
                        return Err(NotThis);
                    }
                    c.card.say(Order::Blit {
                        from: part,
                        to: to_part,
                        source: from.map(|v| v as f32),
                        goal: to.map(|v| v as f32),
                        smooth: smooth && color,
                        scissor: s.map(|v| v as u32),
                        write: has,
                    });
                }
            }
            Ok(Ok(()))
        })
    }

    /// `copyTexSubImage2D`: from the target that is read.
    pub(crate) fn copy_by_card(
        &mut self,
        id: u32,
        (level, side): (usize, usize),
        to: [i32; 3],
        [x, y, w, h]: [i32; 4],
    ) -> Option<Does> {
        self.card.as_ref()?;
        self.by_card(|gl, c| {
            let read = gl.read_frame;
            if gl.status(read).0 != 0x8cd5 {
                return Ok(Err(INVALID_FRAMEBUFFER));
            }
            let from = if read == 0 {
                gl.ready_screen(c)?;
                Part {
                    id: c.screen.as_ref().ok_or(NotThis)?.0.id,
                    level: 0,
                    layer: 0,
                }
            } else {
                let f = &gl.frames[&read];
                let i = f.reads.wrapping_sub(0x8ce0) as usize;
                let a = f.colors.get(i).copied().unwrap_or_default();
                gl.source(c, a)?.0
            };
            let a = Attached::Texture(id, level, side, to[2].max(0) as usize);
            let (part, kind, has) = gl.part(c, a)?;
            let l = gl.textures[&id].level(side, level).ok_or(NotThis)?;
            let size = [l.width as i32, l.height as i32];
            if to[0] < 0 || to[1] < 0 || to[0] + w > size[0] || to[1] + h > size[1] {
                return Ok(Err(INVALID_VALUE));
            }
            if part.id == from.id || kind == Kind::Int || !kind.is_color() {
                return Err(NotThis);
            }
            let (_, rw, rh, _) = gl.status(read);
            // What is outside of the source stays as it is.
            let s = overlap([x, y, w, h], [0, 0, rw as i32, rh as i32]);
            if s[2] > 0 && s[3] > 0 {
                let at = [s[0] - x + to[0], s[1] - y + to[1]];
                c.card.say(Order::Blit {
                    from,
                    to: part,
                    source: [s[0], s[1], s[0] + s[2], s[1] + s[3]].map(|v| v as f32),
                    goal: [at[0], at[1], at[0] + s[2], at[1] + s[3]].map(|v| v as f32),
                    smooth: false,
                    scissor: [at[0], at[1], s[2], s[3]].map(|v| v as u32),
                    write: has,
                });
            }
            gl.taken_away(a);
            Ok(Ok(()))
        })
    }

    /// `generateMipmap` for a texture that the card drew.
    pub(crate) fn halve_by_card(&mut self, id: u32) -> Option<Does> {
        let t = self.textures.get(&id)?;
        let all = t.levels.get(t.base)?;
        let away = all.iter().any(|l| l.as_ref().is_some_and(|l| l.mark.away));
        if self.card.is_none() || !away || t.base != 0 || t.dim == Dim::D3 {
            return None;
        }
        self.by_card(|gl, c| {
            let t = gl.textures.get_mut(&id).ok_or(NotThis)?;
            let sides = if t.dim == Dim::Cube { 6 } else { 1 };
            let l = t.level(0, 0).ok_or(NotThis)?;
            let (w, h, d, format) = (l.width, l.height, l.depth, l.format);
            let k = kind(l, 1)?;
            if !k.is_color() || k == Kind::Int || k == Kind::Float && !c.card.can().smooth_floats {
                return Err(NotThis);
            }
            let full = 32 - w.max(h).leading_zeros();
            let count = full.min(t.last as u32 + 1);
            for n in 1..count {
                let size = [
                    (w >> n).max(1) as usize,
                    (h >> n).max(1) as usize,
                    d as usize,
                ];
                for side in 0..sides {
                    let good = t.level(side, n as usize).is_some_and(|l| {
                        [l.width as usize, l.height as usize] == [size[0], size[1]]
                            && l.format == format
                    });
                    if !good {
                        let new = blank(format, size).ok_or(NotThis)?;
                        t.put(side, n as usize, new);
                    }
                }
            }
            let new = c.texture(id, t)?;
            for n in 1..count {
                let size = |n: u32| [(w >> n).max(1), (h >> n).max(1)];
                let (a, b) = (size(n - 1), size(n));
                for layer in 0..if sides == 6 { 6 } else { d } {
                    let part = |level| Part {
                        id: new,
                        level,
                        layer,
                    };
                    c.card.say(Order::Blit {
                        from: part(n - 1),
                        to: part(n),
                        source: [0.0, 0.0, a[0] as f32, a[1] as f32],
                        goal: [0.0, 0.0, b[0] as f32, b[1] as f32],
                        smooth: true,
                        scissor: [0, 0, b[0], b[1]],
                        write: [true; 4],
                    });
                }
                for side in 0..sides {
                    if let Some(l) = &mut t.levels[n as usize][side] {
                        l.mark.away = true;
                    }
                }
            }
            Ok(Ok(()))
        })
    }

    /// One drawing. `p` has its uniforms in place.
    pub(crate) fn draw_by_card(
        &mut self,
        c: &mut Carded,
        p: &Linked,
        arrays: &Arrays,
        mode: u32,
        (first, count): (usize, usize),
        elements: Option<(u32, usize)>,
        copies: usize,
    ) -> Result<Does, NotThis> {
        let state = self.state();
        let squares = mode == 0;
        if squares && (elements.is_some() || copies > 1) || mode == 2 && self.line != 1.0 {
            return Err(NotThis);
        }
        // Which corners belong together.
        let flat: Vec<bool> = p.inputs.cols.iter().skip(1).map(|c| c.1).collect();
        let plain = mode == 4 && elements.is_none() && !flat.contains(&true) || squares;
        let mut listing = None;
        let high;
        if plain {
            high = (first + count - 1) as u32;
        } else {
            let l = self.list(c, arrays, mode, (first, count), elements)?;
            let l = match l {
                Err(e) => return Ok(Err(e)),
                Ok(None) => return Ok(Ok(())),
                Ok(Some(l)) => l,
            };
            high = l.2;
            listing = Some((l.0, l.1));
        }
        // The numbers of the corners.
        let (mut feeds, mut streams, mut given) = (Vec::new(), Vec::new(), Vec::new());
        for a in &p.attribs {
            let (n, size) = match &a.ty {
                Ty::Mat(c, r) => (*c as usize, *r as usize),
                t => (1, t.size()),
            };
            for i in 0..n {
                let at = a.location as usize + i;
                let ptr = arrays.pointers.get(at).filter(|p| p.on);
                let constant = self.constants.get(at).copied().unwrap_or_default();
                let cols = &a.cols[i * size..(i + 1) * size];
                let whole = a.ty.base() != Some(crate::ty::B::Float);
                let each = squares || ptr.is_none_or(|p| p.divisor > 0);
                feeds.push(Feed {
                    count: size as u32,
                    whole,
                    each,
                });
                given.push((cols, whole));
                let Some(ptr) = ptr else {
                    let n = if squares { first + count } else { copies };
                    let w = Wanted {
                        buffer: 0,
                        ty: 0,
                        size: 0,
                        normal: false,
                        whole,
                        stride: 0,
                        from: 0,
                        count: size,
                        each: Some((0, n)),
                        constant: Some(constant),
                    };
                    let make = || {
                        let one = constant[..size].iter().flat_map(|v| v.to_le_bytes());
                        let one: Vec<u8> = one.collect();
                        one.repeat(n)
                    };
                    streams.push(c.stream(w, None, make));
                    continue;
                };
                let Some(b) = self.buffers.get(&ptr.buffer) else {
                    return Ok(Err(INVALID_OPERATION));
                };
                let one = pixel_size(RED_ONE, ptr.ty).unwrap_or(4);
                let packed = matches!(ptr.ty, 0x8368 | 0x8d9f);
                let bytes = if packed { 4 } else { one * ptr.size as usize };
                let step = match ptr.stride {
                    0 => bytes,
                    s => s as usize,
                };
                let last = match ptr.divisor {
                    0 => high as usize,
                    d => (copies - 1) / d as usize,
                };
                if ptr.from + last * step + bytes > b.data.len() {
                    return Ok(Err(INVALID_OPERATION));
                }
                if squares && ptr.divisor > 0 {
                    return Err(NotThis);
                }
                let w = Wanted {
                    buffer: ptr.buffer,
                    ty: ptr.ty,
                    size: ptr.size,
                    normal: ptr.normal,
                    whole: ptr.whole,
                    stride: step,
                    from: ptr.from,
                    count: size,
                    each: (ptr.divisor > 0).then_some((ptr.divisor, copies)),
                    constant: None,
                };
                let make = || {
                    let get = |d: &[u8], k: usize| {
                        if k < ptr.size as usize {
                            part(ptr, d, k, one)
                        } else if k < 3 {
                            0
                        } else if ptr.whole {
                            1
                        } else {
                            1f32.to_bits()
                        }
                    };
                    let mut out = Vec::new();
                    let mut push = |i: usize| {
                        let d = &b.data[ptr.from + i * step..];
                        (0..size).for_each(|k| out.extend(get(d, k).to_le_bytes()));
                    };
                    match ptr.divisor {
                        0 => {
                            let n = (b.data.len() - ptr.from - bytes) / step + 1;
                            (0..n).for_each(&mut push);
                        }
                        d => (0..copies).for_each(|i| push(i / d as usize)),
                    }
                    out
                };
                streams.push(c.stream(w, Some(b), make));
            }
        }
        if feeds.len() as u32 > c.card.can().feeds {
            return Err(NotThis);
        }
        // The pictures the shaders read.
        let g = self.goal(c)?;
        let mut eyes: [Vec<Eye>; 2] = Default::default();
        let mut calls: [Vec<usize>; 2] = Default::default();
        let (mut uses, mut slots) = (Vec::new(), Vec::new());
        for s in 0..2 {
            let before = uses.len();
            for t in &p.code[s].tex {
                let unit = p.ready[s][t.sampler as usize][0] as usize;
                let shadow = t.compare.is_some();
                let seen = eyes[s].iter().position(|e| {
                    let compares = matches!(e.seen, Some((_, Taste::Compare)));
                    e.unit == unit && e.dim == t.dim && (compares == shadow || e.seen.is_none())
                });
                if let Some(i) = seen {
                    if matches!(eyes[s][i].seen, Some((_, Taste::Whole)))
                        && !matches!(t.lod, Lod::Fetch(_) | Lod::Size(_))
                    {
                        return Err(NotThis);
                    }
                    calls[s].push(i);
                    continue;
                }
                let found = self.look_at(c, &g, unit, t)?;
                calls[s].push(eyes[s].len());
                eyes[s].push(Eye {
                    unit,
                    dim: t.dim,
                    seen: found.map(|f| (uses.len() as u32, f.1)),
                });
                if let Some((u, taste)) = found {
                    uses.push(u);
                    slots.push(Slot {
                        dim: t.dim,
                        taste,
                        vertex: s == 0,
                    });
                }
            }
            if uses.len() - before > 16 {
                return Err(NotThis);
            }
        }
        // The shaders, as they are for such pictures and targets.
        let whole: Vec<Option<bool>> = g
            .colors
            .iter()
            .map(|c| c.map(|c| c.0 == Kind::Int))
            .collect();
        for (i, w) in whole.iter().enumerate() {
            let mut ports = p.code[1].outputs.iter();
            let port = ports.find(|p| p.location.unwrap_or(0) as usize == i);
            if let (Some(w), Some(port)) = (w, port) {
                let base = port.ty.base().or(match &port.ty {
                    Ty::Array(t, _) => t.base(),
                    _ => None,
                });
                if *w != (base != Some(crate::ty::B::Float)) {
                    return Err(NotThis);
                }
            }
        }
        let (_, smooth, flats) = wgsl::places(&flat);
        if smooth + flats + squares as usize > 15 {
            return Err(NotThis);
        }
        let targets = whole.iter().fold(squares as u32, |a, w| {
            a << 2 | w.map_or(0, |w| 1 + w as u32)
        });
        let mut ids = [0; 2];
        for s in 0..2 {
            let key = (p.numbers[s], eyes[s].clone(), targets);
            if let Some(id) = c.shaders.get(&key) {
                ids[s] = *id;
                continue;
            }
            let seen = (&eyes[s][..], &calls[s][..]);
            let text = if s == 0 {
                wgsl::vertex(&p.code[0], &given, (&p.sent, &flat), squares, seen)
            } else {
                let cols: Vec<Col> = p.inputs.cols.iter().skip(1).map(|c| c.0).collect();
                wgsl::fragment(&p.code[1], (&cols, &flat), squares, &whole, seen)
            };
            ids[s] = stamp();
            c.card.say(Order::Shader { id: ids[s], text });
            c.shaders.insert(key, ids[s]);
        }
        let port = |i: usize| {
            let mut all = p.code[1].outputs.iter();
            all.any(|p| p.location.unwrap_or(0) as usize == i)
        };
        let can = c.card.can().clone();
        let mixes = state.blend.is_some();
        let colors: Vec<Option<Color>> = g
            .colors
            .iter()
            .enumerate()
            .map(|(i, x)| {
                let (kind, has) = (*x)?;
                let write = [0, 1, 2, 3].map(|k| state.mask[k] && has[k] && port(i));
                Some(Color { kind, write })
            })
            .collect();
        if mixes && !can.mix_floats && colors.iter().flatten().any(|c| c.kind == Kind::Float) {
            return Err(NotThis);
        }
        let pipe = Pipe {
            vertex: ids[0],
            fragment: ids[1],
            feeds,
            shape: match mode {
                0 => 2,
                1..=3 => 1,
                _ => 0,
            },
            cull: match state.cull {
                _ if mode < 4 => 0,
                [false, false] => 0,
                [true, false] => 1,
                [false, true] => 2,
                _ => return Ok(Ok(())),
            },
            ccw: state.ccw,
            depth: state
                .depth
                .filter(|_| g.deep.is_some())
                .map(|(f, w)| [f, w as u32]),
            offset: state
                .offset
                .filter(|_| mode >= 4 && g.deep.is_some())
                .map(|o| o.map(f32::to_bits)),
            stencil: stencil(&state, g.stencil)?,
            stencil_masks: state
                .stencil
                .filter(|_| g.stencil)
                .map_or([0; 2], |s| [s[0].mask as u32, s[0].write as u32]),
            blend: state.blend.map(blend).transpose()?,
            colors,
            deep: g.deep,
            samples: g.samples,
            alpha_to_coverage: state.alpha_to_coverage && g.samples > 1,
            slots,
        };
        let reference = state.stencil.map_or(0, |s| s[0].reference as u32);
        let color = state.blend.map_or([0.0; 4], |b| {
            // For colours either the constant's colour or its alpha.
            let alone = [b.from[0], b.to[0]]
                .iter()
                .any(|f| matches!(f, 0x8003 | 0x8004));
            if alone {
                [b.color[3]; 4]
            } else {
                b.color
            }
        });
        let id = match c.pipes.get(&pipe) {
            Some(id) => *id,
            None => {
                let id = stamp();
                c.card.say(Order::Pipe {
                    id,
                    pipe: pipe.clone(),
                });
                c.pipes.insert(pipe, id);
                id
            }
        };
        // What can be seen, and how the view lies in the target.
        let (w, h) = (g.place.width as i32, g.place.height as i32);
        let mut seen = overlap(state.viewport, [0, 0, w, h]);
        if let Some(s) = state.scissor {
            seen = overlap(seen, s);
        }
        if seen[2] == 0 || seen[3] == 0 {
            return Ok(Ok(()));
        }
        let [vx, vy, vw, vh] = state.viewport.map(|v| v as f32);
        let (tw, th) = (w as f32, h as f32);
        let mut ahead = [
            vw / tw,
            (2.0 * vx + vw) / tw - 1.0,
            vh / th,
            (2.0 * vy + vh) / th - 1.0,
            2.0 / vw,
            2.0 / vh,
            0.0,
            0.0,
        ]
        .map(f32::to_bits);
        ahead[6] = first as u32;
        debug_assert_eq!(ahead.len(), AHEAD as usize);
        let uniforms = [0, 1].map(|s: usize| {
            let code = &p.code[s];
            let mut v = ahead.to_vec();
            let cols = &p.ready[s][code.consts.len()..code.settled];
            v.extend(cols.iter().map(|c| c[0]));
            Words(v)
        });
        if uniforms
            .iter()
            .any(|u| u.0.len() * 4 > can.uniforms as usize)
        {
            return Err(NotThis);
        }
        let [near, far] = state.range;
        if near > far {
            return Err(NotThis);
        }
        let (list, count) = match listing {
            Some((id, n)) => (Some(id), n),
            None => (None, count as u32),
        };
        c.card.say(Order::Draw {
            pipe: id,
            place: g.place,
            uniforms,
            textures: uses,
            streams,
            list,
            first: first as u32,
            count,
            copies: copies as u32,
            range: [near, far],
            scissor: seen.map(|v| v as u32),
            reference,
            color,
        });
        self.any_drawn = true;
        Ok(Ok(()))
    }

    /// The list of corners for a drawing: its number, how many, and the
    /// highest.
    #[allow(clippy::type_complexity)]
    fn list(
        &mut self,
        c: &mut Carded,
        arrays: &Arrays,
        mode: u32,
        (first, count): (usize, usize),
        elements: Option<(u32, usize)>,
    ) -> Result<Does<Option<(u64, u32, u32)>>, NotThis> {
        let key = Listed {
            elements: elements.map(|(ty, from)| (arrays.elements, ty, from)),
            first,
            count,
            mode,
        };
        let b = elements.and_then(|_| self.buffers.get(&arrays.elements));
        let now = b.map_or(0, |b| b.stamp);
        let shows = c.shows;
        if let Some(l) = c.lists.get_mut(&key).filter(|l| l.stamp == now) {
            l.used = shows;
            return Ok(Ok((l.count > 0).then_some((l.id, l.count, l.high))));
        }
        let all: Vec<u32> = match elements {
            None => (first as u32..(first + count) as u32).collect(),
            Some((ty, from)) => {
                let size = match ty {
                    BYTE => 1,
                    0x1403 => 2,
                    0x1405 => 4,
                    _ => return Ok(Err(INVALID_ENUM)),
                };
                let d = b.and_then(|b| b.data.get(from..from + count.checked_mul(size)?));
                let Some(d) = d else {
                    return Ok(Err(INVALID_OPERATION));
                };
                let cut = (self.wishes.newer && size < 4).then(|| (1u32 << (8 * size)) - 1);
                let one = |p: &[u8]| p.iter().rev().fold(0u32, |a, b| a << 8 | *b as u32);
                d.chunks_exact(size)
                    .map(one)
                    .map(|i| if Some(i) == cut { u32::MAX } else { i })
                    .collect()
            }
        };
        let turned = turned(&shapes(mode, &all, &|i| i));
        let used = all.iter().copied().filter(|i| *i != u32::MAX);
        let high = used.max().unwrap_or(0);
        let old = c.lists.remove(&key);
        let id = old.map_or_else(stamp, |o| o.id);
        let n = turned.len() as u32;
        if n > 0 {
            let bytes = turned.iter().flat_map(|i| i.to_le_bytes()).collect();
            c.card.say(Order::Stream {
                id,
                bytes: Lump(bytes),
            });
        }
        let l = Listing {
            id,
            stamp: now,
            used: shows,
            count: n,
            high,
        };
        c.lists.insert(key, l);
        Ok(Ok((n > 0).then_some((id, n, high))))
    }

    /// A texture as a shader's call reads it; none if nothing is there.
    fn look_at(
        &mut self,
        c: &mut Carded,
        g: &Goal,
        unit: usize,
        call: &TexCall,
    ) -> Result<Option<(Use, Taste)>, NotThis> {
        if unit >= UNITS {
            return Ok(None);
        }
        let dim = call.dim;
        let id = self.units[unit][dim as usize];
        let how = self.samplers.get(&self.unit_samplers[unit]).copied();
        let Some(t) = self.textures.get_mut(&id) else {
            return Ok(None);
        };
        let how = how.unwrap_or(t.how);
        let Some((first, count)) = t.bind(how).map(|b| b.range()) else {
            return Ok(None);
        };
        let held = c.texture(id, t)?;
        let form = c.textures[&id].form;
        if first as u32 >= form.levels {
            return Err(NotThis);
        }
        let count = (count as u32).min(form.levels - first as u32);
        // What is drawn into can't be read at the same time.
        let parts = g.place.colors.iter().flatten().chain(&g.place.depth);
        let reads = first as u32..first as u32 + count;
        if parts
            .into_iter()
            .any(|p| p.id == held && reads.contains(&p.level))
        {
            return Ok(None);
        }
        let fetch = matches!(call.lod, Lod::Fetch(_) | Lod::Size(_));
        let smooth = how.smooth_large || how.smooth_small || how.mip == Some(true);
        let taste = match form.kind {
            Kind::Int if fetch => Taste::Whole,
            Kind::Int => return Err(NotThis),
            Kind::Depth | Kind::Both => {
                if dim == Dim::D3 {
                    return Err(NotThis);
                }
                if call.compare.is_some() && how.compare.is_some() {
                    Taste::Compare
                } else {
                    Taste::Depth
                }
            }
            _ if call.compare.is_some() && how.compare.is_some() => return Err(NotThis),
            Kind::Float if !smooth => Taste::Sharp,
            Kind::Float if !c.card.can().smooth_floats => return Err(NotThis),
            _ => Taste::Smooth,
        };
        let sharp = matches!(taste, Taste::Sharp | Taste::Whole | Taste::Depth);
        let least = how.least.clamp(0.0, 32.0);
        let u = Use {
            id: held,
            first: first as u32,
            count,
            wrap: how.wrap.map(|w| w as u8),
            large: how.smooth_large && !sharp,
            small: how.smooth_small && !sharp,
            mip: match how.mip {
                None => 0,
                Some(true) if !sharp => 2,
                _ => 1,
            },
            least,
            most: how.most.clamp(least, 32.0),
            compare: how.compare.filter(|_| taste == Taste::Compare).unwrap_or(0),
        };
        Ok(Some((u, taste)))
    }

    /// A texture was deleted.
    pub(crate) fn dropped_texture(&mut self, id: u32) {
        if let Some(c) = &mut self.card {
            if let Some(h) = c.textures.remove(&id) {
                c.forget(vec![h.id]);
            }
        }
    }

    pub(crate) fn dropped_render(&mut self, id: u32) {
        if let Some(c) = &mut self.card {
            if let Some(h) = c.renders.remove(&id) {
                c.forget(vec![h.id]);
            }
        }
    }
}

/// The card doesn't do this.
pub(crate) struct NotThis;

impl From<No> for NotThis {
    fn from(_: No) -> NotThis {
        NotThis
    }
}

fn stencil(s: &State, there: bool) -> Result<Option<[u32; 8]>, NotThis> {
    let Some([a, b]) = s.stencil.filter(|_| there) else {
        return Ok(None);
    };
    let same = |a: Face, b: Face| (a.reference, a.mask, a.write) == (b.reference, b.mask, b.write);
    if !same(a, b) {
        return Err(NotThis);
    }
    let one = |f: Face| [f.func, f.ops[0], f.ops[1], f.ops[2]];
    let (a, b) = (one(a), one(b));
    Ok(Some([a[0], a[1], a[2], a[3], b[0], b[1], b[2], b[3]]))
}

fn blend(b: Blend) -> Result<[u32; 6], NotThis> {
    // The card has one constant for all: colour or alpha.
    let colors = [b.from[0], b.to[0]];
    let of = |all: [u32; 2]| colors.iter().any(|f| all.contains(f));
    if of([0x8001, 0x8002]) && of([0x8003, 0x8004]) {
        return Err(NotThis);
    }
    Ok([b.from[0], b.to[0], b.how[0], b.from[1], b.to[1], b.how[1]])
}

/// Layers one after another, and each pixel as often as there are samples.
fn joined(all: Vec<Texels>, samples: usize) -> Texels {
    macro_rules! join {
        ($k:ident) => {
            Texels::$k(
                all.into_iter()
                    .flat_map(|t| match t {
                        Texels::$k(v) => v,
                        _ => Vec::new(),
                    })
                    .flat_map(|p| std::iter::repeat_n(p, samples))
                    .collect(),
            )
        };
    }
    match all.first() {
        Some(Texels::Float(_)) => join!(Float),
        Some(Texels::Int(_)) => join!(Int),
        Some(Texels::Depth(_)) => join!(Depth),
        _ => join!(Byte),
    }
}
