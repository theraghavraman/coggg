//! Text in drawings (3.3): the letters are written into the drawing as
//! shapes, in the fonts the page's text has, since the rasterizer knows
//! none.

use coggg_engine::dom::{Document, NodeData, NodeId};
use coggg_engine::style::{ComputedStyle, Property, Styles};
use coggg_engine::webfont::Seg;
use coggg_engine::{FontSet, TextMeasurer};
use std::collections::HashMap;
use std::fmt::Write;

/// Most letters of one drawing.
const MOST_LETTERS: usize = 20_000;

thread_local! {
    static FONTS: FontSet = FontSet::new();
}

/// Numbers of an attribute such as `x="10 20"`, in the drawing's units.
fn numbers(v: Option<&str>, em: f32) -> Vec<f32> {
    let one = |t: &str| {
        let (n, k) = match t {
            t if t.ends_with("em") => (&t[..t.len() - 2], em),
            t if t.ends_with("ex") => (&t[..t.len() - 2], em / 2.0),
            t if t.ends_with("px") => (&t[..t.len() - 2], 1.0),
            t => (t, 1.0),
        };
        n.parse::<f32>()
            .ok()
            .map(|n| n * k)
            .filter(|n| n.is_finite())
    };
    let all = v.unwrap_or_default().split([' ', ',', '\t', '\n']);
    all.filter(|t| !t.is_empty()).map_while(one).collect()
}

/// An element around the text, and how many letters it has had.
struct Level {
    x: Vec<f32>,
    y: Vec<f32>,
    dx: Vec<f32>,
    dy: Vec<f32>,
    had: usize,
}

struct Letter {
    /// A character, or a word whose letters join.
    text: String,
    node: NodeId,
    owner: NodeId,
    x: f32,
    y: f32,
}

struct Placer<'a> {
    doc: &'a Document,
    styles: &'a Styles,
    fonts: &'a FontSet,
    levels: Vec<Level>,
    letters: Vec<Letter>,
    pen: (f32, f32),
    /// Where the part began that is lined up as one, and how.
    chunk: usize,
    anchor: String,
    /// `textLength`: how long the first part is to be.
    long: Option<f32>,
    /// The last letter was a space, or there was none.
    blank: bool,
}

impl Placer<'_> {
    fn end_chunk(&mut self) {
        let Some(first) = self.letters.get(self.chunk) else {
            return;
        };
        let mut wide = self.pen.0 - first.x;
        let n = self.letters.len() - self.chunk;
        if let Some(l) = self.long.take().filter(|l| *l > 0.0 && n > 1) {
            let more = (l - wide) / (n - 1) as f32;
            let part = self.letters[self.chunk..].iter_mut();
            part.enumerate().for_each(|(i, k)| k.x += more * i as f32);
            wide = l;
        }
        let by = match self.anchor.as_str() {
            "middle" => wide / 2.0,
            "end" => wide,
            _ => 0.0,
        };
        for l in &mut self.letters[self.chunk..] {
            l.x -= by;
        }
        self.chunk = self.letters.len();
    }

    fn element(&mut self, node: NodeId, depth: usize) {
        let (Some(el), Some(st)) = (self.doc.element(node), self.styles.get(node)) else {
            return;
        };
        if depth > 20 || st.display == coggg_engine::style::Display::None {
            return;
        }
        let of = |k: &str| numbers(el.attr(k), st.font_size);
        self.levels.push(Level {
            x: of("x"),
            y: of("y"),
            dx: of("dx"),
            dy: of("dy"),
            had: 0,
        });
        for &c in &self.doc.node(node).children {
            match &self.doc.node(c).data {
                NodeData::Text(t) => self.text(c, node, st, t),
                NodeData::Element(e) if matches!(e.tag.as_str(), "tspan" | "a" | "textpath") => {
                    self.element(c, depth + 1)
                }
                _ => {}
            }
        }
        self.levels.pop();
    }

    fn text(&mut self, node: NodeId, owner: NodeId, st: &ComputedStyle, t: &str) {
        let font = st.font();
        let m = self.fonts.metrics(&font);
        let down = match st
            .drawn_text(Property::DominantBaseline)
            .unwrap_or_default()
        {
            "middle" => font.size * 0.26,
            "central" => (m.ascent - m.descent) / 2.0,
            "hanging" => m.ascent * 0.8,
            "text-top" | "text-before-edge" => m.ascent,
            "text-bottom" | "text-after-edge" | "ideographic" => -m.descent,
            _ => 0.0,
        };
        let mut before = String::new();
        // Letters that join stay together.
        let joined = t.chars().any(coggg_engine::shape::is_complex);
        let mut units: Vec<String> = Vec::new();
        for c in t.chars() {
            let c = if c.is_whitespace() { ' ' } else { c };
            match units.last_mut() {
                Some(u) if joined && c != ' ' && u != " " => u.push(c),
                _ => units.push(c.to_string()),
            }
        }
        for c in units {
            if c == " " && self.blank || self.letters.len() >= MOST_LETTERS {
                continue;
            }
            self.blank = c == " ";
            let get = |f: fn(&Level) -> &Vec<f32>| {
                let mut inner = self.levels.iter().rev();
                inner.find_map(|l| f(l).get(l.had).copied())
            };
            let (x, y) = (get(|l| &l.x), get(|l| &l.y));
            let by = (get(|l| &l.dx), get(|l| &l.dy));
            if x.is_some() || y.is_some() || self.letters.is_empty() {
                self.end_chunk();
                let anchor = st.drawn_text(Property::TextAnchor).unwrap_or("start");
                self.anchor = anchor.to_string();
                self.pen = (x.unwrap_or(self.pen.0), y.unwrap_or(self.pen.1));
                before.clear();
            }
            self.pen.0 += by.0.unwrap_or(0.0);
            self.pen.1 += by.1.unwrap_or(0.0);
            // With the one before it, for pairs that stand closer.
            let was = self.fonts.width(&before, &font);
            let now = {
                before.push_str(&c);
                self.fonts.width(&before, &font)
            };
            let alone = self.fonts.width(&c, &font);
            let closer = if was > 0.0 { now - was - alone } else { 0.0 };
            before.clear();
            before.push_str(&c);
            self.letters.push(Letter {
                text: c,
                node,
                owner,
                x: self.pen.0 + closer,
                y: self.pen.1 + down,
            });
            self.pen.0 += closer + alone;
            self.levels.iter_mut().for_each(|l| l.had += 1);
        }
    }
}

/// The shapes of the letters of a `<text>`, by the text they come from.
pub fn shapes(doc: &Document, styles: &Styles, text: NodeId) -> HashMap<NodeId, String> {
    FONTS.with(|fonts| {
        let mut p = Placer {
            doc,
            styles,
            fonts,
            levels: Vec::new(),
            letters: Vec::new(),
            pen: (0.0, 0.0),
            chunk: 0,
            anchor: String::new(),
            long: None,
            blank: true,
        };
        // Small letters in a page, as written in a file.
        let long = doc.element(text);
        let long = long.and_then(|e| e.attr("textlength").or(e.attr("textLength")));
        p.long = numbers(long, 0.0).first().copied();
        p.element(text, 0);
        // A space at the end doesn't count.
        if let Some(l) = p.letters.pop_if(|l| l.text == " ") {
            p.pen.0 = l.x;
        }
        p.end_chunk();
        let mut out: HashMap<NodeId, String> = HashMap::new();
        type Shapes = Vec<(Vec<Seg>, f32, (f32, f32))>;
        let mut known: HashMap<(&str, NodeId), Shapes> = HashMap::new();
        for l in &p.letters {
            let Some(st) = styles.get(l.owner) else {
                continue;
            };
            let font = st.font();
            let shapes = known.entry((&l.text, l.owner)).or_insert_with(|| {
                let all = fonts.letters(&l.text, &font).into_iter();
                all.map(|k| {
                    let lean = if fonts.slants(k.face, &font) {
                        0.249
                    } else {
                        0.0
                    };
                    (fonts.outline(k.face, k.glyph), lean, (k.x, k.y))
                })
                .collect()
            });
            let d = out.entry(l.node).or_default();
            for (segs, lean, from) in shapes.iter() {
                let s = font.size;
                let at = |x: f32, y: f32| (l.x + from.0 + (x + y * lean) * s, l.y - from.1 - y * s);
                for seg in segs.iter() {
                    let _ = match *seg {
                        Seg::Move(x, y) => {
                            let p = at(x, y);
                            write!(d, "M{:.2} {:.2}", p.0, p.1)
                        }
                        Seg::Line(x, y) => {
                            let p = at(x, y);
                            write!(d, "L{:.2} {:.2}", p.0, p.1)
                        }
                        Seg::Quad(a, b, x, y) => {
                            let (c, p) = (at(a, b), at(x, y));
                            write!(d, "Q{:.2} {:.2} {:.2} {:.2}", c.0, c.1, p.0, p.1)
                        }
                        Seg::Cubic(a, b, e, f, x, y) => {
                            let (c, k, p) = (at(a, b), at(e, f), at(x, y));
                            write!(
                                d,
                                "C{:.2} {:.2} {:.2} {:.2} {:.2} {:.2}",
                                c.0, c.1, k.0, k.1, p.0, p.1
                            )
                        }
                        Seg::Close => write!(d, "Z"),
                    };
                }
            }
        }
        out
    })
}
