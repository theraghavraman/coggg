//! Canvases, paths and pictures that scripts hold: what `canvas.js` asks
//! for. The drawing itself is done by the `coggg-canvas` crate.

use crate::{arg_str, array, host, s, type_err, Does, Host, Wrong};
use coggg_canvas::{
    fits, from_straight, straighten, Align, Along, Area, Baseline, Canvas, Gradient, Letters,
    Matrix, Pattern, Picture, Shape, Style, With,
};
use coggg_engine::css::values::{parse_color, Color};
use coggg_engine::dom::NodeId;
use coggg_engine::image::{ImageStatus, Live, RgbaImage};
use coggg_engine::text::{FontSet, FontSpec};
use coggg_js::heap::{Args, P};
use coggg_js::value::Value;
use coggg_js::vm::{Res, Vm};
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

/// Most pixels all of a page's canvases and pictures may have: half a
/// gigabyte of memory.
const MOST_PIXELS: u64 = 128 << 20;

/// Canvases on their way from one thread to another.
static LENT: Mutex<BTreeMap<u64, Live>> = Mutex::new(BTreeMap::new());

pub(crate) enum Item {
    Canvas(Box<Canvas>),
    Shape(Shape),
    /// And whether scripts may read it.
    Picture(Rc<Picture>, bool),
}

/// All the things a page's scripts hold.
#[derive(Default)]
pub(crate) struct Store {
    pub(crate) items: HashMap<u32, Item>,
    last: u32,
    /// Pixels in use.
    pixels: u64,
    letters: Option<Letters>,
    /// `<img>` pictures as canvases want them, used lately.
    ready: Vec<(Arc<RgbaImage>, Rc<Picture>)>,
    /// The 3D contexts of canvases, by the canvases' numbers.
    pub(crate) gl: HashMap<u32, Box<coggg_gl::Context>>,
}

impl Store {
    fn add(&mut self, item: Item) -> f64 {
        self.last += 1;
        self.items.insert(self.last, item);
        self.last as f64
    }

    /// Room for so many more pixels.
    fn room(&mut self, w: u32, h: u32) -> Does<()> {
        let n = w as u64 * h as u64;
        if !fits(w, h) || self.pixels + n > MOST_PIXELS {
            return Err(Wrong::Plain("the page's canvases are too large".into()));
        }
        self.pixels += n;
        Ok(())
    }

    fn picture(&mut self, w: u32, h: u32, p: Rc<Picture>, clean: bool) -> Does<f64> {
        self.room(w, h)?;
        Ok(self.add(Item::Picture(p, clean)))
    }

    fn free(&mut self, id: u32) {
        self.gl.remove(&id);
        let pixels = |w: u32, h: u32| w as u64 * h as u64;
        let n = match self.items.remove(&id) {
            Some(Item::Canvas(c)) => pixels(c.size().0, c.size().1),
            Some(Item::Picture(p, _)) => pixels(p.width, p.height),
            _ => 0,
        };
        self.pixels = self.pixels.saturating_sub(n);
    }

    fn canvas(&mut self, id: f64) -> Does<&mut Canvas> {
        match self.items.get_mut(&(id as u32)) {
            Some(Item::Canvas(c)) => Ok(c),
            _ => Err(type_err("not a canvas")),
        }
    }

    fn shape(&self, id: f64) -> Option<&Shape> {
        match self.items.get(&(id as u32)) {
            Some(Item::Shape(s)) => Some(s),
            _ => None,
        }
    }

    /// The path of a canvas, or one that stands for itself.
    fn path(&mut self, id: f64) -> Does<(&mut Shape, Matrix)> {
        match self.items.get_mut(&(id as u32)) {
            Some(Item::Canvas(c)) => Ok(c.path()),
            Some(Item::Shape(s)) => Ok((s, Matrix::ONE)),
            _ => Err(type_err("not a path")),
        }
    }

    /// An `<img>`'s first picture, with its colours as canvases have them.
    fn ready(&mut self, img: &Arc<RgbaImage>) -> Rc<Picture> {
        if let Some(i) = self.ready.iter().position(|r| Arc::ptr_eq(&r.0, img)) {
            let r = self.ready.remove(i);
            let p = r.1.clone();
            self.ready.push(r);
            return p;
        }
        let p = Rc::new(match &img.live {
            Some(live) => live.get().clone(),
            None => from_straight(img.width, img.height, img.pixels.clone()),
        });
        // Large ones and many of them would fill the memory twice.
        let held = |r: &[(Arc<RgbaImage>, Rc<Picture>)]| -> usize {
            r.iter().map(|r| r.1.data.len()).sum()
        };
        while !self.ready.is_empty() && held(&self.ready) + p.data.len() > 256 << 20 {
            self.ready.remove(0);
        }
        self.ready.push((img.clone(), p.clone()));
        p
    }
}

/// The pictures and fonts of the page, for its scripts.
pub trait Looks {
    /// What an element shows, and whether scripts may read it.
    fn picture(&self, node: NodeId) -> Option<(ImageStatus, bool)>;
    /// The size of what an `<img>` shows, in CSS pixels, and its address.
    fn natural(&self, _: NodeId) -> Option<(u32, u32)> {
        None
    }
    fn address(&self, _: NodeId) -> Option<String> {
        None
    }
    /// A font by its CSS name, for an element, and how the script reads it.
    fn font(&self, name: &str, node: Option<NodeId>) -> Option<(FontSpec, String)>;
    fn fonts(&self) -> Rc<FontSet>;
    /// Counts the fonts that arrived.
    fn font_count(&self) -> usize;
    fn decode(&self, bytes: &[u8]) -> Result<RgbaImage, String>;
}

fn letters(h: &mut Host) -> &mut Letters {
    let looks = h.env.looks.clone();
    h.store.letters.get_or_insert_with(|| {
        let fonts = looks.map_or_else(|| Rc::new(FontSet::new()), |l| l.0.fonts());
        Letters::new(fonts)
    })
}

/// A number, as few steps as can be; what isn't one is `NaN`.
fn num(vm: &Vm, a: Args, i: usize) -> f64 {
    vm.arg(a, i).num().unwrap_or(f64::NAN)
}

fn nums<const N: usize>(vm: &Vm, a: Args, from: usize) -> [f64; N] {
    let mut out = [0.0; N];
    for (i, v) in out.iter_mut().enumerate() {
        *v = num(vm, a, from + i);
    }
    out
}

/// The numbers in an array.
pub(crate) fn list(vm: &mut Vm, v: &Value) -> Res<Vec<f64>> {
    let Value::Obj(o) = v else {
        return Ok(Vec::new());
    };
    let n = vm.length_of(*o)?.min(100_000) as u32;
    let mut out = Vec::with_capacity(n as usize);
    for i in 0..n {
        out.push(vm.get(*o, i)?.num().unwrap_or(0.0));
    }
    Ok(out)
}

fn packed(c: Color) -> f64 {
    u32::from_be_bytes([c.r, c.g, c.b, c.a]) as f64
}

fn unpacked(v: f64) -> Color {
    let [r, g, b, a] = (v as u32).to_be_bytes();
    Color { r, g, b, a }
}

/// The text a script reads back for a colour.
fn written(c: Color) -> String {
    if c.a == 255 {
        return format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b);
    }
    // As few digits as give the same colour again.
    let a = c.a as f64 / 255.0;
    let two = (a * 100.0).round() / 100.0;
    let a = if (two * 255.0).round() as u8 == c.a {
        two
    } else {
        (a * 1000.0).round() / 1000.0
    };
    format!("rgba({}, {}, {}, {a})", c.r, c.g, c.b)
}

/// The canvas changed: if it is on the page, the page has to be shown again.
fn drawn(h: &mut Host) {
    h.out.painted = true;
}

/// Lend a picture that changes to another thread, by a number for it.
pub(crate) fn lend(live: Live) -> u64 {
    let n = crate::unique();
    let mut lent = LENT.lock().unwrap_or_else(|e| e.into_inner());
    lent.insert(n, live);
    n
}

/// What was lent by that number, once.
pub(crate) fn borrow(n: u64) -> Option<Live> {
    let mut lent = LENT.lock().unwrap_or_else(|e| e.into_inner());
    lent.remove(&n)
}

/// A picture a script draws or makes something of: its kind (0 an element,
/// 1 a canvas, 2 a picture) and its number. `None` while there is none.
pub(crate) fn source(h: &mut Host, kind: f64, id: f64) -> Does<Option<(Rc<Picture>, bool, f64)>> {
    if kind == 0.0 {
        let node = NodeId(id.max(0.0) as usize);
        if h.doc.tag(node) == Some("video") {
            return Ok(crate::film::picture(h, node));
        }
        let looks = h.env.looks.clone();
        return Ok(match looks.and_then(|l| l.0.picture(node)) {
            Some((ImageStatus::Loaded(img), clean)) => {
                let density = img.density.max(1) as f64;
                Some((h.store.ready(&img), clean, density))
            }
            _ => None,
        });
    }
    h.store.show(id as u32);
    Ok(match h.store.items.get(&(id as u32)) {
        Some(Item::Canvas(c)) => Some((Rc::new(c.picture()), c.clean, 1.0)),
        Some(Item::Picture(p, clean)) => Some((p.clone(), *clean, 1.0)),
        _ => None,
    })
}

/// Everything about drawing whose arguments are only numbers.
fn draw(vm: &mut Vm, a: Args) -> Res<Value> {
    let op = num(vm, a, 0) as u32;
    let id = num(vm, a, 1);
    let v: [f64; 9] = nums(vm, a, 2);
    let all = |n: usize| v[..n].iter().all(|v| v.is_finite());
    host(vm, |h| {
        // Paths first: they are not only for canvases.
        let done = {
            let store = &mut h.store;
            match op {
                5 | 6 if all(2) => {
                    let (p, m) = store.path(id)?;
                    if op == 5 {
                        p.move_to(&m, v[0], v[1]);
                    } else {
                        p.line_to(&m, v[0], v[1]);
                    }
                    true
                }
                7 if all(4) => {
                    let (p, m) = store.path(id)?;
                    p.quad_to(&m, [v[0], v[1], v[2], v[3]]);
                    true
                }
                8 if all(6) => {
                    let (p, m) = store.path(id)?;
                    p.cubic_to(&m, [v[0], v[1], v[2], v[3], v[4], v[5]]);
                    true
                }
                9 => {
                    store.path(id)?.0.close();
                    true
                }
                10 if all(4) => {
                    let (p, m) = store.path(id)?;
                    p.rect(&m, v[0], v[1], v[2], v[3]);
                    true
                }
                12 if all(7) => {
                    let (p, m) = store.path(id)?;
                    let (center, radii) = ((v[0], v[1]), (v[2], v[3]));
                    p.ellipse(&m, center, radii, v[4], (v[5], v[6]), v[7] == 1.0);
                    true
                }
                13 if all(5) => {
                    let (p, m) = store.path(id)?;
                    p.arc_to(&m, (v[0], v[1]), (v[2], v[3]), v[4]);
                    true
                }
                5..=13 => true,
                _ => false,
            }
        };
        if done {
            return Ok(Value::Undefined);
        }
        let Host { store, .. } = h;
        // The path given instead of the canvas's own.
        let own = |store: &Store, id: f64| store.shape(id).cloned();
        let mut shows = false;
        let mut result = Value::Undefined;
        match op {
            0 => store.canvas(id)?.save(),
            1 => store.canvas(id)?.restore(),
            2 if all(6) => {
                let m = Matrix::new([v[0], v[1], v[2], v[3], v[4], v[5]]);
                store.canvas(id)?.transform(&m);
            }
            3 if all(6) => {
                let m = Matrix::new([v[0], v[1], v[2], v[3], v[4], v[5]]);
                store.canvas(id)?.set_matrix(m);
            }
            4 => store.canvas(id)?.begin_path(),
            14 if all(4) => {
                store.canvas(id)?.fill_rect(v[0], v[1], v[2], v[3]);
                shows = true;
            }
            15 if all(4) => {
                store.canvas(id)?.stroke_rect(v[0], v[1], v[2], v[3]);
                shows = true;
            }
            16 if all(4) => {
                store.canvas(id)?.clear_rect(v[0], v[1], v[2], v[3]);
                shows = true;
            }
            // Fill, clip: even-odd or not, another path or none.
            17 | 19 => {
                let path = own(store, v[1]);
                let c = store.canvas(id)?;
                if op == 17 {
                    c.fill(path.as_ref(), v[0] == 1.0);
                    shows = true;
                } else {
                    c.clip(path.as_ref(), v[0] == 1.0);
                }
            }
            18 => {
                let path = own(store, v[1]);
                store.canvas(id)?.stroke(path.as_ref());
                shows = true;
            }
            20 => store.canvas(id)?.set_alpha(v[0]),
            21 => store.canvas(id)?.set_line(v[0], v[1], v[2]),
            22 => store.canvas(id)?.set_smooth(v[0] == 1.0),
            23 => {
                let c = store.canvas(id)?;
                c.set_shadow(unpacked(v[0]), v[1], v[2], v[3]);
            }
            24 => store
                .canvas(id)?
                .set_style(With::Fill, Style::Color(unpacked(v[0]))),
            25 => store
                .canvas(id)?
                .set_style(With::Stroke, Style::Color(unpacked(v[0]))),
            // Whether a point is in a path, or on its line.
            26 if all(2) => {
                let path = own(store, v[3]);
                let c = store.canvas(id)?;
                let hit = c.has_point(path.as_ref(), v[0], v[1], v[2] == 1.0);
                result = Value::from(hit);
            }
            27 if all(2) => {
                let path = own(store, v[3]);
                let c = store.canvas(id)?;
                result = Value::from(c.has_point_on_line(path.as_ref(), v[0], v[1]));
            }
            28 => store.free(id as u32),
            // How large it is.
            30 => {
                let (w, h) = store.canvas(id)?.size();
                result = Value::from((w << 16 | h) as f64);
            }
            // Another size.
            29 => {
                let (w, h) = (v[0] as u32, v[1] as u32);
                let (ow, oh) = store.canvas(id)?.size();
                store.pixels = store.pixels.saturating_sub(ow as u64 * oh as u64);
                let fits = store.room(w, h).is_ok();
                let c = store.canvas(id)?;
                let (w, h) = if fits { (w, h) } else { (0, 0) };
                c.reset(w, h);
                if let Some(gl) = store.gl.get_mut(&(id as u32)) {
                    gl.resize(w, h);
                }
                shows = true;
            }
            _ => {}
        }
        if shows {
            drawn(h);
        }
        Ok(result)
    })
}

/// The rest.
fn ink(vm: &mut Vm, a: Args) -> Res<Value> {
    let kind = arg_str(vm, a, 0)?;
    let id = num(vm, a, 1);
    match kind.as_str() {
        // A canvas of some size, for an element or for none.
        "new" => {
            let [w, h, node] = nums(vm, a, 2);
            let made = host(vm, |host| {
                let (w, h) = (w as u32, h as u32);
                let ok = host.store.room(w, h).is_ok();
                let c = Canvas::new(if ok { w } else { 0 }, if ok { h } else { 0 });
                if node >= 0.0 {
                    let node = NodeId(node as usize);
                    host.doc.canvases.insert(node, c.live.clone());
                    if crate::connected(&host.doc, node) {
                        host.changed();
                    }
                }
                Ok(host.store.add(Item::Canvas(Box::new(c))))
            })?;
            Ok(Value::from(made))
        }
        "path" => {
            let d = arg_str(vm, a, 2)?;
            let made = host(vm, |h| {
                let shape = if id > 0.0 {
                    h.store.shape(id).cloned().unwrap_or_default()
                } else {
                    Shape::from_svg(&d)
                };
                Ok(h.store.add(Item::Shape(shape)))
            })?;
            Ok(Value::from(made))
        }
        "addPath" => {
            let other = num(vm, a, 2);
            let m: [f64; 6] = nums(vm, a, 3);
            host(vm, |h| {
                let other = h.store.shape(other).cloned();
                if let (Some(o), true) = (other, m.iter().all(|v| v.is_finite())) {
                    h.store.path(id)?.0.add(&o, &Matrix::new(m));
                }
                Ok(Value::Undefined)
            })
        }
        "roundRect" => {
            let v = vm.arg(a, 2);
            let v = list(vm, &v)?;
            host(vm, |h| {
                if v.len() == 12 && v.iter().all(|v| v.is_finite()) {
                    let (p, m) = h.store.path(id)?;
                    let r = |i: usize| (v[4 + 2 * i], v[5 + 2 * i]);
                    p.round_rect(&m, [v[0], v[1], v[2], v[3]], [r(0), r(1), r(2), r(3)]);
                }
                Ok(Value::Undefined)
            })
        }
        // A colour as one number, and as it is read back.
        "color" => {
            let text = arg_str(vm, a, 2)?;
            let node = num(vm, a, 1);
            let c = if text.trim().eq_ignore_ascii_case("currentcolor") {
                host(vm, |h| {
                    let styles = h.env.styles.clone();
                    let own = styles.and_then(|s| Some(s.get(NodeId(node as usize))?.color));
                    Ok(Some(own.unwrap_or(Color::BLACK)))
                })?
            } else {
                parse_color(&text)
            };
            Ok(match c {
                Some(c) => array(vm, vec![Value::from(packed(c)), s(&written(c))]),
                None => Value::Null,
            })
        }
        // Which style, how it runs, its numbers, its stops.
        "gradient" => {
            let [which, way] = nums(vm, a, 2);
            let (at, stops) = (vm.arg(a, 4), vm.arg(a, 5));
            let (n, stops) = (list(vm, &at)?, list(vm, &stops)?);
            let stops: Vec<(f64, Color)> = stops
                .as_chunks::<2>()
                .0
                .iter()
                .map(|p| (p[0], unpacked(p[1])))
                .collect();
            host(vm, |h| {
                let along = match (way as u32, n.as_slice()) {
                    (0, &[x0, y0, x1, y1]) => Along::Line {
                        from: (x0, y0),
                        to: (x1, y1),
                    },
                    (1, &[x0, y0, r0, x1, y1, r1]) => Along::Circles {
                        from: (x0, y0, r0),
                        to: (x1, y1, r1),
                    },
                    (2, &[angle, x, y]) => Along::Round {
                        angle,
                        center: (x, y),
                    },
                    _ => return Ok(Value::Undefined),
                };
                let g = Style::Gradient(Rc::new(Gradient::new(along, &stops)));
                h.store.canvas(id)?.set_style(with(which), g);
                Ok(Value::Undefined)
            })
        }
        // A picture of its own from a source: for patterns and bitmaps.
        "picture" => {
            let [kind, x, y, w, h] = nums(vm, a, 2);
            let made = host(vm, |host| {
                let Some((p, clean, density)) = source(host, kind, id)? else {
                    return Ok(None);
                };
                let whole = w.is_nan() || density == 1.0 && x == 0.0 && y == 0.0;
                let same = whole && (w.is_nan() || (w, h) == (p.width as f64, p.height as f64));
                if same && density == 1.0 {
                    let id = host.store.picture(p.width, p.height, p.clone(), clean)?;
                    return Ok(Some((id, p.width, p.height)));
                }
                // Part of it, or as many pixels as it takes on the page.
                let (w, h) = if w.is_nan() {
                    (p.width as f64 / density, p.height as f64 / density)
                } else {
                    (w, h)
                };
                let (x, y) = if x.is_nan() { (0.0, 0.0) } else { (x, y) };
                let (cw, ch) = (w.abs().round() as u32, h.abs().round() as u32);
                if cw == 0 || ch == 0 || !fits(cw, ch) {
                    return Ok(None);
                }
                let mut c = Canvas::new(cw, ch);
                let from = [x * density, y * density, w * density, h * density];
                c.draw_picture(&p, from, [0.0, 0.0, cw as f64, ch as f64]);
                let id = host.store.picture(cw, ch, Rc::new(c.picture()), clean)?;
                Ok(Some((id, cw, ch)))
            })?;
            Ok(sized(vm, made))
        }
        // The same from raw pixels, and from a picture file.
        "pixels" => {
            let [w, h] = nums(vm, a, 2).map(|v: f64| v as u32);
            let data = vm.arg(a, 4);
            let data = vm.source_bytes(&data).unwrap_or_default();
            let made = host(vm, |host| {
                if data.len() < w as usize * h as usize * 4 || w == 0 || h == 0 {
                    return Ok(None);
                }
                let p = Rc::new(from_straight(w, h, data));
                Ok(Some((host.store.picture(w, h, p, true)?, w, h)))
            })?;
            Ok(sized(vm, made))
        }
        "decode" => {
            let data = vm.arg(a, 2);
            let data = vm.source_bytes(&data).unwrap_or_default();
            let made = host(vm, |host| {
                let Some(looks) = host.env.looks.clone() else {
                    return Ok(None);
                };
                let Ok(img) = looks.0.decode(&data) else {
                    return Ok(None);
                };
                let p = Rc::new(from_straight(img.width, img.height, img.pixels));
                let (w, h) = (p.width, p.height);
                Ok(Some((host.store.picture(w, h, p, true)?, w, h)))
            })?;
            Ok(sized(vm, made))
        }
        "pattern" => {
            let [which, picture, across, down] = nums(vm, a, 2);
            let m: [f64; 6] = nums(vm, a, 6);
            host(vm, |h| {
                let Some(Item::Picture(p, clean)) = h.store.items.get(&(picture as u32)) else {
                    return Ok(Value::Undefined);
                };
                let (p, clean) = (p.clone(), *clean);
                let c = h.store.canvas(id)?;
                c.set_style(
                    with(which),
                    Style::Pattern(Rc::new(Pattern {
                        picture: p,
                        across: across == 1.0,
                        down: down == 1.0,
                        matrix: Matrix::new(m),
                    })),
                );
                c.clean &= clean;
                Ok(Value::Undefined)
            })
        }
        "blend" | "cap" | "join" => {
            let name = arg_str(vm, a, 2)?;
            host(vm, |h| {
                let c = h.store.canvas(id)?;
                Ok(Value::from(match kind.as_str() {
                    "blend" => c.set_blend(&name),
                    "cap" => c.set_cap(&name),
                    _ => c.set_join(&name),
                }))
            })
        }
        "dash" => {
            let v = vm.arg(a, 2);
            let v = list(vm, &v)?;
            host(vm, |h| {
                h.store.canvas(id)?.set_dash(&v);
                Ok(Value::Undefined)
            })
        }
        // The font by name, for an element; the room between letters and
        // words. Answers with its name as it is read back.
        "font" => {
            let name = arg_str(vm, a, 2)?;
            let [node, letter, word] = nums(vm, a, 3);
            host(vm, |h| {
                let node = (node >= 0.0).then_some(NodeId(node as usize));
                let found = match &h.env.looks {
                    Some(l) => l.0.font(&name, node),
                    None => {
                        let plain = coggg_engine::style::ComputedStyle::initial();
                        coggg_engine::style::canvas_font(&name, &plain)
                            .map(|(cs, read)| (cs.font(), read))
                    }
                };
                let Some((mut spec, read)) = found else {
                    return Ok(Value::Null);
                };
                (spec.letter, spec.word) = (letter as f32, word as f32);
                h.store.canvas(id)?.set_font(spec);
                Ok(s(&read))
            })
        }
        "align" => {
            let [side, line] = nums(vm, a, 2);
            host(vm, |h| {
                use Baseline::*;
                let side = [Align::Left, Align::Center, Align::Right][(side as usize).min(2)];
                let lines = [Top, Hanging, Middle, Alphabetic, Ideographic, Bottom];
                h.store
                    .canvas(id)?
                    .set_align(side, lines[(line as usize).min(5)]);
                Ok(Value::Undefined)
            })
        }
        "text" => {
            let text = arg_str(vm, a, 2)?;
            let [which, x, y, most] = nums(vm, a, 3);
            host(vm, |h| {
                if !(x.is_finite() && y.is_finite()) || most.is_infinite() {
                    return Ok(Value::Undefined);
                }
                letters(h);
                let Store { items, letters, .. } = &mut h.store;
                let (Some(Item::Canvas(c)), Some(l)) =
                    (items.get_mut(&(id as u32)), letters.as_mut())
                else {
                    return Ok(Value::Undefined);
                };
                let most = (!most.is_nan()).then_some(most);
                c.text(l, &text, (x, y), most, with(which));
                drawn(h);
                Ok(Value::Undefined)
            })
        }
        "measure" => {
            let text = arg_str(vm, a, 2)?;
            let m = host(vm, |h| {
                letters(h);
                let Store { items, letters, .. } = &h.store;
                match (items.get(&(id as u32)), letters) {
                    (Some(Item::Canvas(c)), Some(l)) => Ok(c.measure(l, &text)),
                    _ => Err(type_err("not a canvas")),
                }
            })?;
            let all = [
                m.width,
                m.left,
                m.right,
                m.up,
                m.down,
                m.font_up,
                m.font_down,
                m.hanging,
                m.alphabetic,
                m.ideographic,
            ];
            Ok(array(vm, all.map(Value::from).to_vec()))
        }
        // `drawImage`: the source's kind and number, the part of it, where.
        "image" => {
            let [kind, from] = nums(vm, a, 2);
            let v: [f64; 8] = nums(vm, a, 4);
            host(vm, |h| {
                if !v.iter().all(|v| v.is_finite()) {
                    return Ok(Value::Undefined);
                }
                // Another canvas is drawn from as it is, not from a copy.
                if kind == 1.0 {
                    h.store.show(from as u32);
                }
                let other = match h.store.items.get(&(from as u32)) {
                    Some(Item::Canvas(c)) if kind == 1.0 && from != id => {
                        Some((c.live.clone(), c.clean))
                    }
                    _ => None,
                };
                if let Some((live, clean)) = other {
                    let c = h.store.canvas(id)?;
                    if !live.same(&c.live) {
                        let part = [v[0], v[1], v[2], v[3]];
                        c.draw_picture(&live.get(), part, [v[4], v[5], v[6], v[7]]);
                        c.clean &= clean;
                        drawn(h);
                        return Ok(Value::Undefined);
                    }
                }
                let Some((p, clean, k)) = source(h, kind, from)? else {
                    return Ok(Value::Undefined);
                };
                let c = h.store.canvas(id)?;
                let part = [v[0] * k, v[1] * k, v[2] * k, v[3] * k];
                c.draw_picture(&p, part, [v[4], v[5], v[6], v[7]]);
                c.clean &= clean;
                drawn(h);
                Ok(Value::Undefined)
            })
        }
        // What is there: the pixels, or null if some aren't the page's.
        "read" => {
            let [x, y, w, hh] = nums(vm, a, 2);
            let (w, hh) = (w as u32, hh as u32);
            if !fits(w, hh) {
                return vm.throw(P::RangeError, "the part asked for is too large");
            }
            vm.room_for(w as usize * hh as usize * 4)?;
            let data = host(vm, |h| {
                let c = h.store.canvas(id)?;
                Ok(c.clean.then(|| c.read(x as i32, y as i32, w, hh)))
            })?;
            match data {
                Some(d) => vm.bytes_value(&d),
                None => Ok(Value::Null),
            }
        }
        "write" => {
            let [w, hh, x, y, px, py, pw, ph] = nums(vm, a, 3);
            let data = vm.arg(a, 2);
            let data = vm.source_bytes(&data).unwrap_or_default();
            host(vm, |h| {
                let part = Area::around(px, py, px + pw, py + ph);
                let c = h.store.canvas(id)?;
                c.write(&data, w as u32, hh as u32, x as i32, y as i32, part);
                drawn(h);
                Ok(Value::Undefined)
            })
        }
        "png" => {
            let data = host(vm, |h| {
                h.store.show(id as u32);
                let c = h.store.canvas(id)?;
                let (w, hh) = c.size();
                let read = |c: &Canvas| coggg_canvas::png(w, hh, &c.read(0, 0, w, hh));
                Ok(c.clean.then(|| read(c).unwrap_or_default()))
            })?;
            match data {
                Some(d) => vm.bytes_value(&d),
                None => Ok(Value::Null),
            }
        }
        "read-picture" => {
            let data = host(vm, |h| match h.store.items.get(&(id as u32)) {
                Some(Item::Picture(p, true)) => {
                    let mut data = p.data.clone();
                    data.as_chunks_mut::<4>().0.iter_mut().for_each(straighten);
                    Ok(data)
                }
                _ => Err(type_err("the picture can't be read")),
            })?;
            vm.bytes_value(&data)
        }
        // A canvas for another thread to draw on, by a number for it.
        "lend" => {
            let live = host(vm, |h| Ok(h.store.canvas(id)?.live.clone()))?;
            Ok(Value::from(lend(live) as f64))
        }
        "borrow" => {
            let Some(live) = borrow(id as u64) else {
                return vm.throw(P::Error, "the canvas is gone");
            };
            let made = host(vm, |h| {
                let c = Canvas::on(live);
                let (w, hh) = c.size();
                h.store.pixels += w as u64 * hh as u64;
                Ok(h.store.add(Item::Canvas(Box::new(c))))
            })?;
            Ok(Value::from(made))
        }
        "matrix" => {
            let m = host(vm, |h| Ok(h.store.canvas(id)?.matrix().parts()))?;
            Ok(array(vm, m.map(Value::from).to_vec()))
        }
        // How far an `<img>` is: 0 nothing to load, 1 on its way, 2 here,
        // 3 failed; and its size.
        "state" => {
            let r = host(vm, |h| {
                let node = NodeId(id.max(0.0) as usize);
                let src = h.doc.element(node).and_then(|e| e.attr("src"));
                if src.is_none_or(|s| s.trim().is_empty())
                    && !coggg_engine::choice::has_choices(&h.doc, node)
                {
                    return Ok([0, 0, 0]);
                }
                let looks = h.env.looks.clone();
                // One whose `src` just changed hasn't begun yet.
                if h.out.images.contains(&node) {
                    return Ok([1, 0, 0]);
                }
                let natural = looks.as_ref().and_then(|l| l.0.natural(node));
                Ok(match looks.and_then(|l| l.0.picture(node)) {
                    Some((ImageStatus::Loaded(img), _)) => {
                        let (w, h) = natural.unwrap_or(img.css_size());
                        [2, w, h]
                    }
                    Some((ImageStatus::Failed(_), _)) => [3, 0, 0],
                    _ => [1, 0, 0],
                })
            })?;
            Ok(array(vm, r.map(|v| Value::from(v as f64)).to_vec()))
        }
        // Where the picture it shows is from.
        "address" => {
            let node = NodeId(id.max(0.0) as usize);
            let url = host(vm, |h| {
                let looks = h.env.looks.as_ref();
                Ok(looks.and_then(|l| l.0.address(node)))
            })?;
            Ok(s(&url.unwrap_or_default()))
        }
        "fonts" => {
            let n = host(vm, |h| {
                Ok(h.env.looks.as_ref().map_or(0, |l| l.0.font_count()))
            })?;
            Ok(Value::from(n))
        }
        _ => Ok(Value::Undefined),
    }
}

fn with(which: f64) -> With {
    if which == 1.0 {
        With::Stroke
    } else {
        With::Fill
    }
}

/// A new picture's number and size.
fn sized(vm: &mut Vm, made: Option<(f64, u32, u32)>) -> Value {
    match made {
        Some((id, w, h)) => {
            let v = [id, w as f64, h as f64].map(Value::from).to_vec();
            array(vm, v)
        }
        None => Value::Null,
    }
}

pub(crate) fn install(vm: &mut Vm) {
    native!(vm, "__c_draw", 2, draw);
    native!(vm, "__c_ink", 2, ink);
}
