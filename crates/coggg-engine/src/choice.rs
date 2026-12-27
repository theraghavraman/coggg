//! Which picture an `<img>` shows (3.9): its `src`, or one its `srcset` or
//! the `<source>`s of its `<picture>` offer for a window like this one.
//! Follows the HTML standard's rules for reading `srcset` and `sizes`; of
//! those that are sharp enough for the screen, the smallest is taken.

use crate::css::parse_media_query_list;
use crate::css::values::{parse_length, Length};
use crate::dom::{Document, NodeId};
use crate::style::vars::{resolve_units, UnitCtx};

/// What the page is shown in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    /// The page's width and height, in CSS pixels.
    pub width: f32,
    pub height: f32,
    /// How many pixels of the screen make a CSS pixel.
    pub ratio: f32,
}

impl Default for View {
    fn default() -> Self {
        View {
            width: crate::style::DEFAULT_VIEWPORT_WIDTH,
            height: crate::style::DEFAULT_VIEWPORT_HEIGHT,
            ratio: 1.0,
        }
    }
}

/// One picture on offer.
#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    /// Its address, as written.
    pub src: String,
    /// How many of its pixels make a CSS pixel.
    pub density: f32,
}

/// The kinds of picture CoGgg shows, as a `<source>` names them.
const KINDS: &[&str] = &[
    "image/png",
    "image/apng",
    "image/jpeg",
    "image/jpg",
    "image/gif",
    "image/webp",
    "image/avif",
    "image/svg+xml",
];

/// At most this many are looked at for one element.
const MOST: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Size {
    Density(f32),
    Width(f32),
}

/// The addresses of a `srcset` and what it says of each.
fn read_srcset(text: &str) -> Vec<(String, Size)> {
    let mut out = Vec::new();
    let mut rest = text;
    while out.len() < MOST {
        rest = rest.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == ',');
        if rest.is_empty() {
            break;
        }
        let end = rest
            .find(|c: char| c.is_ascii_whitespace())
            .unwrap_or(rest.len());
        let (url, after) = rest.split_at(end);
        rest = after;
        let bare = url.trim_end_matches(',');
        let mut words = "";
        if bare.len() == url.len() {
            let mut depth = 0i32;
            let end = rest
                .find(|c| {
                    match c {
                        '(' => depth += 1,
                        ')' => depth = (depth - 1).max(0),
                        _ => {}
                    }
                    c == ',' && depth == 0
                })
                .unwrap_or(rest.len());
            (words, rest) = rest.split_at(end);
        }
        let (mut width, mut density, mut height, mut wrong) = (None, None, false, false);
        for w in words.split_ascii_whitespace() {
            let mut chars = w.chars();
            let unit = chars.next_back();
            let n = chars.as_str().parse::<f32>().ok().filter(|n| n.is_finite());
            match (unit, n) {
                (Some('w'), Some(n)) if n > 0.0 && n.fract() == 0.0 && width.is_none() => {
                    width = Some(n)
                }
                (Some('x'), Some(n)) if n >= 0.0 && density.is_none() => density = Some(n),
                (Some('h'), Some(n)) if n > 0.0 && !height => height = true,
                _ => wrong = true,
            }
        }
        let size = match (width, density) {
            (Some(_), Some(_)) => continue,
            (None, _) if height => continue,
            _ if wrong => continue,
            (Some(w), None) => Size::Width(w),
            (None, d) => Size::Density(d.unwrap_or(1.0)),
        };
        out.push((bare.to_string(), size));
    }
    out
}

/// The parts of a list, at the commas outside brackets.
fn parts(text: &str) -> Vec<&str> {
    let (mut out, mut depth, mut from) = (Vec::new(), 0i32, 0);
    for (i, c) in text.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => {
                out.push(&text[from..i]);
                from = i + 1;
            }
            _ => {}
        }
    }
    out.push(&text[from..]);
    out
}

/// A size in CSS pixels, if it is one that doesn't need a layout.
fn pixels(text: &str, view: &View) -> Option<f32> {
    let u = UnitCtx {
        em: 16.0,
        rem: 16.0,
        vw: view.width,
        vh: view.height,
        cq: (view.width, view.height),
    };
    match parse_length(&resolve_units(text, &u))? {
        Length::Px(n) if n >= 0.0 && n.is_finite() => Some(n),
        _ => None,
    }
}

/// How wide `sizes` says the picture will be; as wide as the window where it
/// says nothing that is understood.
fn read_sizes(text: &str, view: &View) -> f32 {
    for part in parts(text) {
        let part = part.trim();
        // The size is the last thing in it, with its brackets.
        let start = if part.ends_with(')') {
            let mut depth = 0i32;
            let open = part.char_indices().rev().find(|(_, c)| {
                match c {
                    ')' => depth += 1,
                    '(' => depth -= 1,
                    _ => {}
                }
                depth == 0
            });
            let open = open.map_or(0, |o| o.0);
            part[..open]
                .rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
                .map_or(0, |i| i + 1)
        } else {
            part.rfind(|c: char| c.is_ascii_whitespace() || c == ')')
                .map_or(0, |i| i + 1)
        };
        let (condition, size) = part.split_at(start);
        let Some(size) = pixels(size, view) else {
            continue;
        };
        let condition = condition.trim();
        if condition.is_empty()
            || parse_media_query_list(condition)
                .iter()
                .any(|q| q.matches(view.width))
        {
            return size;
        }
    }
    view.width
}

/// The `<source>`s that come before `img` in its `<picture>`.
fn sources(doc: &Document, img: NodeId) -> Vec<NodeId> {
    let Some(p) = doc.parent(img).filter(|&p| doc.tag(p) == Some("picture")) else {
        return Vec::new();
    };
    let all = doc.nodes[p.0].children.iter().copied();
    all.take_while(|&n| n != img)
        .filter(|&n| doc.tag(n) == Some("source"))
        .collect()
}

/// Whether what `img` shows depends on the window.
pub fn has_choices(doc: &Document, img: NodeId) -> bool {
    doc.tag(img) == Some("img")
        && (doc.element(img).is_some_and(|e| e.attr("srcset").is_some())
            || !sources(doc, img).is_empty())
}

/// What `img` shows in `view`, or `None` where it names no picture. One it
/// shows already (`now`, its address as written) stays when it is at least as
/// sharp as is needed, so that a smaller window loads nothing new.
pub fn choose(doc: &Document, img: NodeId, view: &View, now: Option<&str>) -> Option<Choice> {
    let e = doc.element(img)?;
    let attr = |n: NodeId, name: &str| {
        let v = doc.element(n).and_then(|e| e.attr(name));
        v.map(str::to_string)
    };
    let src = e.attr("src").map(str::trim).filter(|s| !s.is_empty());
    let mut found = Vec::new();
    for s in sources(doc, img) {
        let kind = attr(s, "type").unwrap_or_default();
        let kind = kind.split(';').next().unwrap_or("").trim();
        if !kind.is_empty() && !KINDS.iter().any(|k| k.eq_ignore_ascii_case(kind)) {
            continue;
        }
        let media = attr(s, "media").unwrap_or_default();
        if !media.trim().is_empty()
            && !parse_media_query_list(&media)
                .iter()
                .any(|q| q.matches(view.width))
        {
            continue;
        }
        let list = read_srcset(&attr(s, "srcset").unwrap_or_default());
        if !list.is_empty() {
            found = measured(list, attr(s, "sizes"), view);
            break;
        }
    }
    if found.is_empty() {
        let mut list = read_srcset(e.attr("srcset").unwrap_or(""));
        let widths = list.iter().any(|c| matches!(c.1, Size::Width(_)));
        let plain = list.iter().any(|c| c.1 == Size::Density(1.0));
        if let (Some(s), false, false) = (src, widths, plain) {
            list.push((s.to_string(), Size::Density(1.0)));
        }
        found = measured(list, attr(img, "sizes"), view);
    }
    let enough = |c: &&Choice| c.density >= view.ratio;
    if let Some(c) = found.iter().filter(enough).find(|c| Some(&*c.src) == now) {
        return Some(c.clone());
    }
    let least = found
        .iter()
        .filter(enough)
        .min_by(|a, b| a.density.total_cmp(&b.density));
    let most = || {
        let mut l = found.iter();
        let first = l.next()?;
        Some(l.fold(first, |a, b| if b.density > a.density { b } else { a }))
    };
    least.or_else(most).cloned()
}

fn measured(list: Vec<(String, Size)>, sizes: Option<String>, view: &View) -> Vec<Choice> {
    let widths = list.iter().any(|c| matches!(c.1, Size::Width(_)));
    let shown = widths.then(|| read_sizes(sizes.as_deref().unwrap_or(""), view));
    list.into_iter()
        .map(|(src, size)| Choice {
            src,
            density: match size {
                Size::Density(d) => d,
                // A picture that takes no room could be any.
                Size::Width(w) => w / shown.unwrap_or(view.width).max(1.0),
            },
        })
        .filter(|c| c.density > 0.0)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pick(html: &str, width: f32, ratio: f32) -> Option<(String, f32)> {
        let doc = crate::html::parse(html);
        let img = doc
            .live_nodes()
            .into_iter()
            .find(|&n| doc.tag(n) == Some("img"))
            .unwrap();
        let view = View {
            width,
            height: 600.0,
            ratio,
        };
        choose(&doc, img, &view, None).map(|c| (c.src, c.density))
    }

    fn src(html: &str, width: f32, ratio: f32) -> String {
        pick(html, width, ratio).map_or("none".into(), |c| c.0)
    }

    #[test]
    fn density_descriptors_go_by_the_screen() {
        let h = "<img src=1.png srcset='2.png 2x, 3.png 3x'>";
        assert_eq!(src(h, 800.0, 1.0), "1.png");
        assert_eq!(src(h, 800.0, 1.5), "2.png");
        assert_eq!(src(h, 800.0, 2.0), "2.png");
        assert_eq!(src(h, 800.0, 5.0), "3.png");
        assert_eq!(src("<img srcset='a.png'>", 800.0, 2.0), "a.png");
        assert_eq!(src("<img>", 800.0, 1.0), "none");
        assert_eq!(src("<img src=' '>", 800.0, 1.0), "none");
    }

    #[test]
    fn width_descriptors_go_by_sizes() {
        let h = "<img src=s.png sizes='(max-width: 600px) 100vw, calc(50vw - 20px)' srcset='s.png 300w, m.png 600w,l.png 1200w'>";
        assert_eq!(src(h, 500.0, 1.0), "m.png");
        assert_eq!(src(h, 640.0, 1.0), "s.png");
        assert_eq!(src(h, 1000.0, 1.0), "m.png");
        assert_eq!(src(h, 1000.0, 2.0), "l.png");
        assert_eq!(src(h, 5000.0, 2.0), "l.png");
        // Without sizes it is as wide as the window.
        let h = "<img src=x srcset='s.png 300w, l.png 1200w'>";
        assert_eq!(pick(h, 600.0, 1.0), Some(("l.png".into(), 2.0)));
        // What isn't understood is passed over.
        let h =
            "<img sizes='auto, 40%, (max-width: 1px) 9px, 300px' srcset='s.png 300w, l.png 1200w'>";
        assert_eq!(src(h, 1000.0, 1.0), "s.png");
    }

    #[test]
    fn addresses_with_commas_and_odd_descriptors() {
        let l = read_srcset(" ,a,b.png 1x , data:,x 2x,c.png, d.png 3q, e.png 5w 2x, f.png 9h, g.png 7w 9h, h.png 1.5x");
        let l: Vec<_> = l.iter().map(|c| (c.0.as_str(), c.1)).collect();
        assert_eq!(
            l,
            [
                ("a,b.png", Size::Density(1.0)),
                ("data:,x", Size::Density(2.0)),
                ("c.png", Size::Density(1.0)),
                ("g.png", Size::Width(7.0)),
                ("h.png", Size::Density(1.5)),
            ]
        );
    }

    #[test]
    fn a_picture_offers_by_kind_and_window() {
        let h = "<picture><source type=image/nothing srcset=no.x><source media='(max-width: 500px)' srcset=tall.png><source type='image/webp' srcset='wide.webp, wide2.webp 2x'><img src=old.png></picture>";
        assert_eq!(src(h, 400.0, 1.0), "tall.png");
        assert_eq!(src(h, 900.0, 1.0), "wide.webp");
        assert_eq!(src(h, 900.0, 2.0), "wide2.webp");
        let h = "<picture><source srcset=''><source media=print srcset=p.png><img src=old.png></picture>";
        assert_eq!(src(h, 900.0, 1.0), "old.png");
    }

    #[test]
    fn a_sharper_one_stays() {
        let doc = crate::html::parse("<img sizes=100vw srcset='s.png 300w, l.png 1200w'>");
        let img = doc
            .live_nodes()
            .into_iter()
            .find(|&n| doc.tag(n) == Some("img"))
            .unwrap();
        let view = View {
            width: 200.0,
            ..View::default()
        };
        let c = choose(&doc, img, &view, Some("l.png")).unwrap();
        assert_eq!((&*c.src, c.density), ("l.png", 6.0));
        assert_eq!(choose(&doc, img, &view, None).unwrap().src, "s.png");
    }
}
