//! Printing (3.8): a page laid out for paper, cut into sheets
//! (`coggg_engine::paper`) and written as a PDF by CoGgg's own writer.
//!
//! Text stays text: each face that is used becomes a font of the PDF with
//! only the letters used, drawn from the face's outlines, and a table that
//! says which characters each letter stands for, so the text can be found,
//! copied and read aloud. Links stay links. Pictures go in as they are.
//! Shadows, filters, frames of other pages and films are left out.

use coggg_engine::css::values::Color;
use coggg_engine::display::{DisplayItem, DisplayList, GradientGeometry, Paint};
use coggg_engine::dom::NodeId;
use coggg_engine::layout::Rect;
use coggg_engine::paper::Sheet;
use coggg_engine::text::{FontSet, FontSpec};
use coggg_engine::webfont::Seg;
use std::collections::HashMap;
use std::fmt::Write as _;

/// CSS px in a millimetre.
pub const PX_PER_MM: f32 = 96.0 / 25.4;

/// A sheet and how the page goes on it. Lengths in CSS px (96 to an inch).
#[derive(Clone, Debug, PartialEq)]
pub struct Paper {
    pub width: f32,
    pub height: f32,
    /// Top, right, bottom, left.
    pub margins: [f32; 4],
    /// How much larger than on the screen the page is drawn.
    pub scale: f32,
    /// Backgrounds and their pictures are printed only if asked for.
    pub backgrounds: bool,
    /// The sheets to keep, counted from 1, both ends kept; `None`: all.
    pub range: Option<(usize, usize)>,
}

impl Default for Paper {
    fn default() -> Paper {
        Paper::sized("a4", false)
    }
}

impl Paper {
    /// A4, A3, A5, Letter, Legal or Tabloid, upright or turned.
    pub fn sized(name: &str, landscape: bool) -> Paper {
        let (w, h) = match name.to_ascii_lowercase().as_str() {
            "a3" => (297.0, 420.0),
            "a5" => (148.0, 210.0),
            "letter" => (215.9, 279.4),
            "legal" => (215.9, 355.6),
            "tabloid" | "ledger" => (279.4, 431.8),
            _ => (210.0, 297.0),
        };
        let (w, h) = if landscape { (h, w) } else { (w, h) };
        Paper {
            width: w * PX_PER_MM,
            height: h * PX_PER_MM,
            margins: [10.0 * PX_PER_MM; 4],
            scale: 1.0,
            backgrounds: false,
            range: None,
        }
    }

    /// What the page's own `@page` rules say: the size of the sheet and
    /// its margins. The later rule wins, as in CSS.
    pub fn with_page_rules(mut self, rules: &[coggg_engine::css::Declaration]) -> Paper {
        use coggg_engine::css::values::{parse_length, Length};
        let px = |v: &str| match parse_length(v)? {
            Length::Px(n) => Some(n),
            Length::Em(n) | Length::Rem(n) => Some(n * 16.0),
            _ => None,
        };
        for d in rules {
            let v = d.value.trim().to_ascii_lowercase();
            match d.property.as_str() {
                "size" => {
                    let words: Vec<&str> = v.split_whitespace().collect();
                    let turned = words.contains(&"landscape");
                    let lengths: Vec<f32> = words.iter().filter_map(|w| px(w)).collect();
                    let named = words.iter().find(|w| {
                        !matches!(**w, "landscape" | "portrait" | "auto") && px(w).is_none()
                    });
                    let (mut w, mut h) = match (lengths.as_slice(), named) {
                        ([a], _) => (*a, *a),
                        ([a, b, ..], _) => (*a, *b),
                        (_, Some(n)) => {
                            let p = Paper::sized(n, false);
                            (p.width, p.height)
                        }
                        _ => (self.width.min(self.height), self.width.max(self.height)),
                    };
                    if turned && w < h {
                        std::mem::swap(&mut w, &mut h);
                    }
                    if w > 50.0 && h > 50.0 {
                        (self.width, self.height) = (w, h);
                    }
                }
                "margin-top" | "margin-right" | "margin-bottom" | "margin-left" => {
                    let i = ["margin-top", "margin-right", "margin-bottom", "margin-left"]
                        .iter()
                        .position(|p| *p == d.property)
                        .unwrap_or(0);
                    if let Some(n) = px(&v) {
                        self.margins[i] = n.clamp(0.0, self.width.min(self.height) / 3.0);
                    }
                }
                _ => {}
            }
        }
        self
    }

    /// How wide the page is laid out: the paper less its margins.
    pub fn layout_width(&self) -> f32 {
        ((self.width - self.margins[1] - self.margins[3]) / self.scale.max(0.1)).max(50.0)
    }

    /// How much of the page goes on a sheet.
    pub fn sheet_height(&self) -> f32 {
        ((self.height - self.margins[0] - self.margins[2]) / self.scale.max(0.1)).max(50.0)
    }
}

/// A link: where it is on the page, and where it goes.
pub type Link = (Rect, String);

/// A sheet as written: what draws it, its width and height, and its links
/// (left, bottom, right, top, address) in the PDF's units.
type Page = (String, f32, f32, Vec<(f32, f32, f32, f32, String)>);

/// The PDF of a page laid out for paper (`list`), cut into `sheets`.
/// `inside(node, head)` says whether a node is in a table's head, which is
/// drawn again on every sheet the table goes on to.
pub fn pdf(
    list: &DisplayList,
    sheets: &[Sheet],
    inside: &dyn Fn(NodeId, NodeId) -> bool,
    links: &[Link],
    fonts: &FontSet,
    paper: &Paper,
    title: &str,
) -> Vec<u8> {
    let mut w = Writer::new(fonts);
    let kept: Vec<&Sheet> = sheets
        .iter()
        .enumerate()
        .filter(|(i, _)| paper.range.is_none_or(|(a, b)| (a..=b).contains(&(i + 1))))
        .map(|(_, s)| s)
        .collect();
    let mut pages = Vec::new();
    for sheet in kept {
        let (top, bottom) = (sheet.top, sheet.bottom);
        let room = sheet.head.map_or(0.0, |h| h.2 - h.1);
        let mut c = String::new();
        let pt = 0.75;
        let (wp, hp) = (paper.width * pt, paper.height * pt);
        // From here on in CSS px of the page, y going down.
        let _ = writeln!(c, "{} 0 0 {} 0 {} cm", f(pt), f(-pt), f(hp));
        let s = paper.scale.max(0.1);
        let _ = writeln!(
            c,
            "{} 0 0 {} {} {} cm",
            f(s),
            f(s),
            f(paper.margins[3]),
            f(paper.margins[0])
        );
        let sheet_w = paper.layout_width();
        let tall = bottom - top + room;
        if list.canvas.a > 0 && list.canvas != Color::WHITE {
            w.fill(&mut c, list.canvas);
            let _ = writeln!(c, "0 0 {} {} re f", f(sheet_w), f(tall));
        }
        let _ = writeln!(c, "q 0 0 {} {} re W n", f(sheet_w), f(tall));
        if let Some((head, head_top, head_bottom)) = sheet.head {
            let _ = writeln!(c, "q 0 0 {} {} re W n", f(sheet_w), f(room));
            let _ = writeln!(c, "q 1 0 0 1 0 {} cm", f(-head_top));
            let items: Vec<DisplayItem> = list
                .items
                .iter()
                .filter(|i| match (&i.paint, i.node) {
                    (Paint::Begin(_) | Paint::End, _) => true,
                    (_, Some(n)) => inside(n, head),
                    _ => false,
                })
                .cloned()
                .collect();
            w.items(&mut c, &items, head_top, head_bottom);
            c.push_str("Q Q\n");
        }
        let _ = writeln!(
            c,
            "q 0 {} {} {} re W n",
            f(room),
            f(sheet_w),
            f(tall - room)
        );
        let _ = writeln!(c, "q 1 0 0 1 0 {} cm", f(room - top));
        w.items(&mut c, &list.items, top, bottom);
        c.push_str("Q Q\n");
        // What is fixed to the window is on every sheet.
        w.items(&mut c, &list.fixed, 0.0, tall);
        c.push_str("Q\n");
        // Links of this sheet, in the PDF's own units.
        let mut annots = Vec::new();
        for (r, url) in links {
            let (y0, y1) = (r.y.max(top), r.bottom().min(bottom));
            if y1 <= y0 || r.width <= 0.0 {
                continue;
            }
            let x = |v: f32| (paper.margins[3] + v * s) * pt;
            let y = |v: f32| hp - (paper.margins[0] + (v - top + room) * s) * pt;
            annots.push((x(r.x), y(y1), x(r.right()), y(y0), url.clone()));
        }
        pages.push((c, wp, hp, annots));
    }
    w.finish(pages, title)
}

/// A number for a PDF: short, never in exponent form.
fn f(v: f32) -> String {
    if !v.is_finite() {
        return "0".into();
    }
    let r = (v * 1000.0).round() / 1000.0;
    let mut s = format!("{r:.3}");
    while s.ends_with('0') {
        s.pop();
    }
    if s.ends_with('.') {
        s.pop();
    }
    if s == "-0" {
        s = "0".into();
    }
    s
}

/// The letter of a space, which has no shape.
const SPACE: u16 = u16::MAX;

/// A letter as one of the PDF's fonts has it.
#[derive(Clone, Copy)]
struct Code {
    font: usize,
    code: u8,
}

/// One of the PDF's fonts: up to 256 letters of one face.
struct Type3 {
    face: usize,
    /// The letters, by their code: the face's number for it, its advance in
    /// thousandths of an em, and the characters it stands for.
    letters: Vec<(u16, f32, String)>,
}

struct Writer<'a> {
    fonts: &'a FontSet,
    type3: Vec<Type3>,
    codes: HashMap<(usize, u16), Code>,
    /// The face whose newest font still has room.
    open: HashMap<usize, usize>,
    /// Pictures, by where their pixels are, and their names.
    images: Vec<std::sync::Arc<coggg_engine::image::RgbaImage>>,
    image_names: HashMap<usize, usize>,
    /// How see-through: names of graphics states by alpha.
    alphas: Vec<u8>,
    shadings: Vec<String>,
}

impl<'a> Writer<'a> {
    fn new(fonts: &'a FontSet) -> Self {
        Writer {
            fonts,
            type3: Vec::new(),
            codes: HashMap::new(),
            open: HashMap::new(),
            images: Vec::new(),
            image_names: HashMap::new(),
            alphas: Vec::new(),
            shadings: Vec::new(),
        }
    }

    fn alpha(&mut self, c: &mut String, a: u8) {
        if a == 255 {
            return;
        }
        let i = match self.alphas.iter().position(|&x| x == a) {
            Some(i) => i,
            None => {
                self.alphas.push(a);
                self.alphas.len() - 1
            }
        };
        let _ = writeln!(c, "/A{i} gs");
    }

    fn fill(&mut self, c: &mut String, color: Color) {
        let _ = writeln!(
            c,
            "{} {} {} rg",
            f(color.r as f32 / 255.0),
            f(color.g as f32 / 255.0),
            f(color.b as f32 / 255.0)
        );
        self.alpha(c, color.a);
    }

    fn stroke(&mut self, c: &mut String, color: Color) {
        let _ = writeln!(
            c,
            "{} {} {} RG",
            f(color.r as f32 / 255.0),
            f(color.g as f32 / 255.0),
            f(color.b as f32 / 255.0)
        );
        self.alpha(c, color.a);
    }

    fn items(&mut self, c: &mut String, items: &[DisplayItem], top: f32, bottom: f32) {
        // Groups (opacity, transforms) nest; what is in one is skipped with
        // it when the group is off the sheet.
        for item in items {
            if let Paint::Begin(g) = &item.paint {
                c.push_str("q\n");
                if let Some(m) = &g.matrix {
                    let m = &m.0;
                    let _ = writeln!(
                        c,
                        "{} {} {} {} {} {} cm",
                        f(m[0]),
                        f(m[1]),
                        f(m[4]),
                        f(m[5]),
                        f(m[12]),
                        f(m[13])
                    );
                }
                if g.opacity < 1.0 {
                    self.alpha(c, (g.opacity.clamp(0.0, 1.0) * 255.0).round() as u8);
                }
                continue;
            }
            if let Paint::End = item.paint {
                c.push_str("Q\n");
                continue;
            }
            if !on_sheet(&item.paint, top, bottom) {
                continue;
            }
            let clipped = item.clip.is_some();
            if let Some(clip) = &item.clip {
                let r = clip.rect;
                let _ = writeln!(
                    c,
                    "q {} {} {} {} re W n",
                    f(r.x),
                    f(r.y),
                    f(r.width),
                    f(r.height)
                );
            }
            self.paint(c, &item.paint);
            if clipped {
                c.push_str("Q\n");
            }
        }
    }

    fn paint(&mut self, c: &mut String, p: &Paint) {
        match p {
            Paint::Rect { rect, color } => {
                if color.a == 0 {
                    return;
                }
                c.push_str("q\n");
                self.fill(c, *color);
                let _ = writeln!(
                    c,
                    "{} {} {} {} re f Q",
                    f(rect.x),
                    f(rect.y),
                    f(rect.width),
                    f(rect.height)
                );
            }
            Paint::RoundedRect { rect, radii, color } => {
                if color.a == 0 {
                    return;
                }
                c.push_str("q\n");
                self.fill(c, *color);
                rounded(c, *rect, *radii);
                c.push_str("f Q\n");
            }
            Paint::RoundedBorder {
                rect,
                radii,
                widths,
                color,
                part,
            } => {
                if color.a == 0 {
                    return;
                }
                c.push_str("q\n");
                if part.len() >= 3 {
                    shape(c, part);
                    c.push_str("W n\n");
                }
                self.fill(c, *color);
                rounded(c, *rect, *radii);
                let inner = Rect::new(
                    rect.x + widths[3],
                    rect.y + widths[0],
                    (rect.width - widths[1] - widths[3]).max(0.0),
                    (rect.height - widths[0] - widths[2]).max(0.0),
                );
                let ir = [
                    (radii[0] - widths[3].max(widths[0])).max(0.0),
                    (radii[1] - widths[1].max(widths[0])).max(0.0),
                    (radii[2] - widths[1].max(widths[2])).max(0.0),
                    (radii[3] - widths[3].max(widths[2])).max(0.0),
                ];
                rounded(c, inner, ir);
                c.push_str("f* Q\n");
            }
            Paint::Polygon { points, color } => {
                c.push_str("q\n");
                self.fill(c, *color);
                shape(c, points);
                c.push_str("f Q\n");
            }
            Paint::Polyline {
                points,
                width,
                color,
            } => {
                c.push_str("q\n");
                self.stroke(c, *color);
                let _ = writeln!(c, "{} w 1 J 1 j", f(*width));
                for (i, (x, y)) in points.iter().enumerate() {
                    let op = if i == 0 { "m" } else { "l" };
                    let _ = writeln!(c, "{} {} {op}", f(*x), f(*y));
                }
                c.push_str("S Q\n");
            }
            Paint::Gradient {
                rect,
                radii,
                geometry,
                stops,
                ..
            } => {
                if let Some(sh) = shading(geometry, stops) {
                    self.shadings.push(sh);
                    c.push_str("q\n");
                    rounded(c, *rect, *radii);
                    let _ = writeln!(c, "W n /S{} sh Q", self.shadings.len() - 1);
                }
            }
            Paint::Image { rect, image } => {
                if image.width == 0 || image.height == 0 {
                    return;
                }
                let key = std::sync::Arc::as_ptr(image) as usize;
                let n = match self.image_names.get(&key) {
                    Some(&n) => n,
                    None => {
                        self.images.push(image.clone());
                        let n = self.images.len() - 1;
                        self.image_names.insert(key, n);
                        n
                    }
                };
                // A picture's square goes from its bottom left corner up.
                let _ = writeln!(
                    c,
                    "q {} 0 0 {} {} {} cm /I{n} Do Q",
                    f(rect.width),
                    f(-rect.height),
                    f(rect.x),
                    f(rect.bottom())
                );
            }
            Paint::Text {
                x,
                baseline,
                text,
                font,
                color,
            } => self.text(c, *x, *baseline, text, font, *color),
            Paint::ClippedText {
                clip,
                x,
                baseline,
                text,
                font,
                color,
            } => {
                let _ = writeln!(
                    c,
                    "q {} {} {} {} re W n",
                    f(clip.x),
                    f(clip.y),
                    f(clip.width),
                    f(clip.height)
                );
                self.text(c, *x, *baseline, text, font, *color);
                c.push_str("Q\n");
            }
            _ => {}
        }
    }

    fn text(
        &mut self,
        c: &mut String,
        x: f32,
        baseline: f32,
        text: &str,
        font: &FontSpec,
        color: Color,
    ) {
        if color.a == 0 || text.is_empty() {
            return;
        }
        let letters = self.fonts.letters(text, font);
        if letters.is_empty() {
            return;
        }
        c.push_str("q\n");
        self.fill(c, color);
        c.push_str("BT\n");
        let mut current = usize::MAX;
        for (i, l) in letters.iter().enumerate() {
            // The characters it stands for: up to where the next letter's
            // begin.
            let end = letters
                .iter()
                .skip(i + 1)
                .map(|n| n.at)
                .find(|&a| a > l.at)
                .unwrap_or(text.len());
            let all = text.get(l.at..end).unwrap_or("");
            let chars = all.trim_end().to_string();
            // Its own width, without the space after it, so that what
            // reads the PDF sees the gap as a space.
            let width = coggg_engine::TextMeasurer::width(self.fonts, &chars, font);
            let advance = width / font.size.max(0.1) * 1000.0;
            let spaced = all.len() > chars.len() && !chars.is_empty();
            let code = self.code(l.face, l.glyph, advance, chars);
            if code.font != current {
                let _ = writeln!(c, "/F{} {} Tf", code.font, f(font.size));
                current = code.font;
            }
            let lean = if self.fonts.slants(l.face, font) {
                0.21
            } else {
                0.0
            };
            let _ = writeln!(
                c,
                "1 0 {} -1 {} {} Tm <{:02x}> Tj",
                f(lean),
                f(x + l.x),
                f(baseline - l.y),
                code.code
            );
            // A space after it, which draws nothing, so that what reads
            // the PDF finds the words.
            if spaced {
                let gap = coggg_engine::TextMeasurer::width(self.fonts, " ", font);
                let space = self.code(l.face, SPACE, gap / font.size.max(0.1) * 1000.0, " ".into());
                if space.font != current {
                    let _ = writeln!(c, "/F{} {} Tf", space.font, f(font.size));
                    current = space.font;
                }
                let _ = writeln!(
                    c,
                    "1 0 {} -1 {} {} Tm <{:02x}> Tj",
                    f(lean),
                    f(x + l.x + width),
                    f(baseline - l.y),
                    space.code
                );
            }
        }
        c.push_str("ET Q\n");
    }

    fn code(&mut self, face: usize, glyph: u16, advance: f32, chars: String) -> Code {
        if let Some(&c) = self.codes.get(&(face, glyph)) {
            return c;
        }
        let font = match self.open.get(&face) {
            Some(&i) if self.type3[i].letters.len() < 256 => i,
            _ => {
                self.type3.push(Type3 {
                    face,
                    letters: Vec::new(),
                });
                let i = self.type3.len() - 1;
                self.open.insert(face, i);
                i
            }
        };
        let t = &mut self.type3[font];
        t.letters.push((glyph, advance.max(0.0), chars));
        let code = Code {
            font,
            code: (t.letters.len() - 1) as u8,
        };
        self.codes.insert((face, glyph), code);
        code
    }

    fn finish(self, pages: Vec<Page>, title: &str) -> Vec<u8> {
        let mut doc = Doc::default();
        let catalog = doc.reserve();
        let tree = doc.reserve();
        // Fonts.
        let mut font_ids = Vec::new();
        for t in &self.type3 {
            let mut procs = String::from("<<");
            let mut widths = Vec::new();
            let mut cmap = String::new();
            let (mut lo, mut hi) = (f32::MAX, f32::MIN);
            for (code, (glyph, advance, chars)) in t.letters.iter().enumerate() {
                let mut path = format!("{} 0 d0\n", f(*advance));
                let shape = if *glyph == SPACE {
                    Vec::new()
                } else {
                    self.fonts.outline(t.face, *glyph)
                };
                for seg in shape {
                    let k = 1000.0;
                    match seg {
                        Seg::Move(x, y) => {
                            let _ = writeln!(path, "{} {} m", f(x * k), f(y * k));
                        }
                        Seg::Line(x, y) => {
                            let _ = writeln!(path, "{} {} l", f(x * k), f(y * k));
                        }
                        Seg::Quad(x1, y1, x, y) => {
                            // As a cubic curve, which PDF has.
                            let _ = writeln!(
                                path,
                                "{} {} {} {} v",
                                f(x1 * k),
                                f(y1 * k),
                                f(x * k),
                                f(y * k)
                            );
                        }
                        Seg::Cubic(x1, y1, x2, y2, x, y) => {
                            let _ = writeln!(
                                path,
                                "{} {} {} {} {} {} c",
                                f(x1 * k),
                                f(y1 * k),
                                f(x2 * k),
                                f(y2 * k),
                                f(x * k),
                                f(y * k)
                            );
                        }
                        Seg::Close => path.push_str("h\n"),
                    }
                    if let Seg::Move(x, y) | Seg::Line(x, y) = seg {
                        lo = lo.min(x.min(y) * 1000.0);
                        hi = hi.max(x.max(y) * 1000.0);
                    }
                }
                path.push_str("f\n");
                let id = doc.stream("", path.as_bytes());
                let _ = write!(procs, " /g{code} {id} 0 R");
                widths.push(f(*advance));
                if !chars.is_empty() {
                    let utf16: String = chars.encode_utf16().map(|u| format!("{u:04x}")).collect();
                    let _ = writeln!(cmap, "<{code:02x}> <{utf16}>");
                }
            }
            procs.push_str(" >>");
            let n = t.letters.len();
            let mut diffs = String::from("[0");
            for code in 0..n {
                let _ = write!(diffs, " /g{code}");
            }
            diffs.push(']');
            let to_unicode = doc.stream(
                "",
                format!(
                    "/CIDInit /ProcSet findresource begin 12 dict begin begincmap\n\
                     /CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n\
                     /CMapName /CoGgg-UCS def /CMapType 2 def\n\
                     1 begincodespacerange <00> <ff> endcodespacerange\n\
                     {} beginbfchar\n{cmap}endbfchar\n\
                     endcmap CMapName currentdict /CMap defineresource pop end end\n",
                    cmap.lines().count()
                )
                .as_bytes(),
            );
            let (lo, hi) = if lo > hi { (0.0, 1000.0) } else { (lo, hi) };
            let id = doc.object(&format!(
                "<< /Type /Font /Subtype /Type3 /FontBBox [{} {} {} {}] \
                 /FontMatrix [0.001 0 0 0.001 0 0] /CharProcs {procs} \
                 /Encoding << /Type /Encoding /Differences {diffs} >> \
                 /FirstChar 0 /LastChar {} /Widths [{}] /ToUnicode {to_unicode} 0 R \
                 /Resources << >> >>",
                f(lo),
                f(lo),
                f(hi),
                f(hi),
                n.saturating_sub(1),
                widths.join(" ")
            ));
            font_ids.push(id);
        }
        // Pictures, with what can be seen through as a mask of their own.
        let mut image_ids = Vec::new();
        for img in &self.images {
            let mut rgb = Vec::with_capacity((img.width * img.height * 3) as usize);
            let mut alpha = Vec::with_capacity((img.width * img.height) as usize);
            for px in img.pixels.chunks_exact(4) {
                rgb.extend_from_slice(&px[..3]);
                alpha.push(px[3]);
            }
            let mask = img.has_alpha.then(|| {
                doc.stream(
                    &format!(
                        "/Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceGray /BitsPerComponent 8",
                        img.width, img.height
                    ),
                    &alpha,
                )
            });
            let id = doc.stream(
                &format!(
                    "/Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceRGB /BitsPerComponent 8{}",
                    img.width,
                    img.height,
                    mask.map(|m| format!(" /SMask {m} 0 R")).unwrap_or_default()
                ),
                &rgb,
            );
            image_ids.push(id);
        }
        let mut resources = String::from("<< /Font <<");
        for (i, id) in font_ids.iter().enumerate() {
            let _ = write!(resources, " /F{i} {id} 0 R");
        }
        resources.push_str(" >> /XObject <<");
        for (i, id) in image_ids.iter().enumerate() {
            let _ = write!(resources, " /I{i} {id} 0 R");
        }
        resources.push_str(" >> /ExtGState <<");
        for (i, a) in self.alphas.iter().enumerate() {
            let a = f(*a as f32 / 255.0);
            let _ = write!(resources, " /A{i} << /ca {a} /CA {a} >>");
        }
        resources.push_str(" >> /Shading <<");
        for (i, s) in self.shadings.iter().enumerate() {
            let _ = write!(resources, " /S{i} {s}");
        }
        resources.push_str(" >> >>");
        let resources = doc.object(&resources);
        let mut kids = Vec::new();
        for (content, wp, hp, annots) in pages {
            let content = doc.stream("", content.as_bytes());
            let mut annot_ids = Vec::new();
            for (x0, y0, x1, y1, url) in annots {
                annot_ids.push(doc.object(&format!(
                    "<< /Type /Annot /Subtype /Link /Rect [{} {} {} {}] /Border [0 0 0] \
                     /A << /S /URI /URI {} >> >>",
                    f(x0),
                    f(y0),
                    f(x1),
                    f(y1),
                    literal(url.as_bytes())
                )));
            }
            let annots = if annot_ids.is_empty() {
                String::new()
            } else {
                format!(
                    " /Annots [{}]",
                    annot_ids
                        .iter()
                        .map(|i| format!("{i} 0 R"))
                        .collect::<Vec<_>>()
                        .join(" ")
                )
            };
            kids.push(doc.object(&format!(
                "<< /Type /Page /Parent {tree} 0 R /MediaBox [0 0 {} {}] /Resources {resources} 0 R \
                 /Contents {content} 0 R{annots} >>",
                f(wp),
                f(hp)
            )));
        }
        doc.set(
            tree,
            &format!(
                "<< /Type /Pages /Count {} /Kids [{}] >>",
                kids.len(),
                kids.iter()
                    .map(|k| format!("{k} 0 R"))
                    .collect::<Vec<_>>()
                    .join(" ")
            ),
        );
        doc.set(catalog, &format!("<< /Type /Catalog /Pages {tree} 0 R >>"));
        let info = doc.object(&format!(
            "<< /Title {} /Producer (CoGgg {}) >>",
            text_string(title),
            env!("CARGO_PKG_VERSION")
        ));
        doc.write(catalog, info)
    }
}

/// Whether a paint is on the sheet from `top` to `bottom`. A line of text
/// is on the sheet its baseline is on, so that it is never on two.
fn on_sheet(p: &Paint, top: f32, bottom: f32) -> bool {
    match p {
        Paint::Text { baseline, .. } | Paint::ClippedText { baseline, .. } => {
            *baseline > top && *baseline <= bottom + 1.0
        }
        p => bounds(p).is_none_or(|b| b.bottom() > top + 0.5 && b.y < bottom - 0.5),
    }
}

/// Where a paint lands, to leave out what is on no sheet.
fn bounds(p: &Paint) -> Option<Rect> {
    match p {
        Paint::Rect { rect, .. }
        | Paint::Image { rect, .. }
        | Paint::RoundedRect { rect, .. }
        | Paint::RoundedBorder { rect, .. }
        | Paint::Gradient { rect, .. }
        | Paint::Shadow { rect, .. }
        | Paint::Frame { rect }
        | Paint::Controls { rect } => Some(*rect),
        _ => None,
    }
}

/// A rectangle with round corners (top left, top right, bottom right,
/// bottom left) as a path.
fn rounded(c: &mut String, r: Rect, radii: [f32; 4]) {
    if radii.iter().all(|&x| x <= 0.0) {
        let _ = writeln!(c, "{} {} {} {} re", f(r.x), f(r.y), f(r.width), f(r.height));
        return;
    }
    let k = 0.552_284_8;
    let lim = (r.width / 2.0).min(r.height / 2.0);
    let [a, b, d, e] = radii.map(|x| x.clamp(0.0, lim));
    let (x0, y0, x1, y1) = (r.x, r.y, r.right(), r.bottom());
    let _ = writeln!(c, "{} {} m", f(x0 + a), f(y0));
    let _ = writeln!(c, "{} {} l", f(x1 - b), f(y0));
    let _ = writeln!(
        c,
        "{} {} {} {} {} {} c",
        f(x1 - b + b * k),
        f(y0),
        f(x1),
        f(y0 + b - b * k),
        f(x1),
        f(y0 + b)
    );
    let _ = writeln!(c, "{} {} l", f(x1), f(y1 - d));
    let _ = writeln!(
        c,
        "{} {} {} {} {} {} c",
        f(x1),
        f(y1 - d + d * k),
        f(x1 - d + d * k),
        f(y1),
        f(x1 - d),
        f(y1)
    );
    let _ = writeln!(c, "{} {} l", f(x0 + e), f(y1));
    let _ = writeln!(
        c,
        "{} {} {} {} {} {} c",
        f(x0 + e - e * k),
        f(y1),
        f(x0),
        f(y1 - e + e * k),
        f(x0),
        f(y1 - e)
    );
    let _ = writeln!(c, "{} {} l", f(x0), f(y0 + a));
    let _ = writeln!(
        c,
        "{} {} {} {} {} {} c h",
        f(x0),
        f(y0 + a - a * k),
        f(x0 + a - a * k),
        f(y0),
        f(x0 + a),
        f(y0)
    );
}

fn shape(c: &mut String, points: &[(f32, f32)]) {
    for (i, (x, y)) in points.iter().enumerate() {
        let op = if i == 0 { "m" } else { "l" };
        let _ = writeln!(c, "{} {} {op}", f(*x), f(*y));
    }
    c.push_str("h\n");
}

/// A gradient as a shading of the PDF, written inline.
fn shading(geometry: &GradientGeometry, stops: &[(f32, Color)]) -> Option<String> {
    if stops.is_empty() {
        return None;
    }
    let rgb = |c: &Color| {
        format!(
            "{} {} {}",
            f(c.r as f32 / 255.0),
            f(c.g as f32 / 255.0),
            f(c.b as f32 / 255.0)
        )
    };
    let mut stops = stops.to_vec();
    if stops.len() == 1 {
        stops.push((1.0, stops[0].1));
    }
    let pieces: Vec<String> = stops
        .windows(2)
        .map(|w| {
            format!(
                "<< /FunctionType 2 /Domain [0 1] /C0 [{}] /C1 [{}] /N 1 >>",
                rgb(&w[0].1),
                rgb(&w[1].1)
            )
        })
        .collect();
    let first = stops[0].0;
    let last = stops[stops.len() - 1].0.max(first + 0.0001);
    let bounds: Vec<String> = stops[1..stops.len() - 1]
        .iter()
        .map(|s| f(s.0.clamp(first, last)))
        .collect();
    let encode = vec!["0 1"; pieces.len()].join(" ");
    let function = format!(
        "<< /FunctionType 3 /Domain [{} {}] /Functions [{}] /Bounds [{}] /Encode [{encode}] >>",
        f(first),
        f(last),
        pieces.join(" "),
        bounds.join(" ")
    );
    Some(match *geometry {
        GradientGeometry::Linear { x0, y0, x1, y1 } => {
            // The line's ends at the first and last stops.
            let at = |t: f32| (x0 + (x1 - x0) * t, y0 + (y1 - y0) * t);
            let (a, b) = (at(first), at(last));
            format!(
                "<< /ShadingType 2 /ColorSpace /DeviceRGB /Coords [{} {} {} {}] /Domain [{} {}] /Function {function} /Extend [true true] >>",
                f(a.0),
                f(a.1),
                f(b.0),
                f(b.1),
                f(first),
                f(last)
            )
        }
        GradientGeometry::Radial { cx, cy, rx, ry } => format!(
            "<< /ShadingType 3 /ColorSpace /DeviceRGB /Coords [{} {} {} {} {} {}] /Domain [{} {}] /Function {function} /Extend [true true] >>",
            f(cx),
            f(cy),
            f(rx.max(ry) * first),
            f(cx),
            f(cy),
            f(rx.max(ry) * last),
            f(first),
            f(last)
        ),
    })
}

/// A string of the PDF in brackets.
fn literal(bytes: &[u8]) -> String {
    let mut s = String::from("(");
    for &b in bytes {
        match b {
            b'(' | b')' | b'\\' => {
                s.push('\\');
                s.push(b as char);
            }
            0x20..=0x7e => s.push(b as char),
            _ => {
                let _ = write!(s, "\\{b:03o}");
            }
        }
    }
    s.push(')');
    s
}

/// Text in any script, as the PDF wants it.
fn text_string(text: &str) -> String {
    let mut s = String::from("<feff");
    for u in text.encode_utf16() {
        let _ = write!(s, "{u:04x}");
    }
    s.push('>');
    s
}

/// The objects of a PDF.
#[derive(Default)]
struct Doc {
    objects: Vec<Vec<u8>>,
}

impl Doc {
    fn reserve(&mut self) -> usize {
        self.objects.push(Vec::new());
        self.objects.len()
    }

    fn set(&mut self, id: usize, body: &str) {
        self.objects[id - 1] = body.as_bytes().to_vec();
    }

    fn object(&mut self, body: &str) -> usize {
        self.objects.push(body.as_bytes().to_vec());
        self.objects.len()
    }

    /// A stream, packed with Deflate.
    fn stream(&mut self, dict: &str, data: &[u8]) -> usize {
        use std::io::Write;
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        let _ = z.write_all(data);
        let packed = z.finish().unwrap_or_default();
        let mut o = format!(
            "<< {dict} /Length {} /Filter /FlateDecode >>\nstream\n",
            packed.len()
        )
        .into_bytes();
        o.extend_from_slice(&packed);
        o.extend_from_slice(b"\nendstream");
        self.objects.push(o);
        self.objects.len()
    }

    fn write(self, root: usize, info: usize) -> Vec<u8> {
        let mut out = b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n".to_vec();
        let mut at = Vec::new();
        for (i, o) in self.objects.iter().enumerate() {
            at.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
            out.extend_from_slice(o);
            out.extend_from_slice(b"\nendobj\n");
        }
        let xref = out.len();
        out.extend_from_slice(
            format!("xref\n0 {}\n0000000000 65535 f \n", self.objects.len() + 1).as_bytes(),
        );
        for a in at {
            out.extend_from_slice(format!("{a:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root {root} 0 R /Info {info} 0 R >>\nstartxref\n{xref}\n%%EOF\n",
                self.objects.len() + 1
            )
            .as_bytes(),
        );
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_short() {
        assert_eq!(f(1.0), "1");
        assert_eq!(f(0.75), "0.75");
        assert_eq!(f(-0.0001), "0");
        assert_eq!(f(12.3456), "12.346");
    }

    #[test]
    fn strings_are_escaped() {
        assert_eq!(literal(b"a(b)\\"), "(a\\(b\\)\\\\)");
        assert_eq!(text_string("é"), "<feff00e9>");
    }

    #[test]
    fn page_rules_give_the_paper() {
        let d = |p: &str, v: &str| coggg_engine::css::Declaration {
            property: p.into(),
            value: v.into(),
            important: false,
            line: 1,
            shorthand: None,
        };
        let p = Paper::default()
            .with_page_rules(&[d("size", "letter landscape"), d("margin-top", "1in")]);
        assert!(
            (p.width - 1056.0).abs() < 0.5 && (p.height - 816.0).abs() < 0.5,
            "{p:?}"
        );
        assert_eq!(p.margins[0], 96.0);
        let p = Paper::default().with_page_rules(&[d("size", "100mm 50mm")]);
        assert!((p.width - 100.0 * PX_PER_MM).abs() < 0.5);
        let p = Paper::default().with_page_rules(&[d("size", "landscape")]);
        assert!(p.width > p.height);
    }
}
