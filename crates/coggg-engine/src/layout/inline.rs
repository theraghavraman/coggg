//! Inline layout: whitespace processing, greedy line breaking, vertical
//! alignment on the baseline and `text-align`.

use super::align::{Put, StaticAt};
use super::{Ctx, Fragment, InlineBox, InlineItem, ItemKind, LineBox, LineEnd, Rect};
use crate::dom::NodeId;
use crate::shape;
use crate::style::visual::{Justify, LineBreak, Tab};
use crate::style::{Bidi, Cutting, TextAlign, TextDecoration};
use crate::style::{Cuts, Spaces};
use crate::text::FontSpec;
use std::collections::HashMap;

#[derive(Debug, Clone)]
enum Tok {
    Word {
        item: usize,
        text: String,
    },
    /// A collapsible space (break opportunity, dropped at line edges).
    Space {
        item: usize,
        /// There is a line break in it.
        broken: bool,
    },
    /// A preserved tab.
    Tab {
        item: usize,
    },
    /// A preserved space (`pre`, `pre-wrap`): always painted.
    Hard {
        item: usize,
        text: String,
    },
    /// The item that has it.
    Break {
        item: usize,
    },
    /// The line may end here, within a word, with a hyphen or without.
    Chance {
        item: usize,
        hyphen: bool,
    },
    /// An inline image: one atomic box, with break opportunities around it.
    Replaced {
        item: usize,
    },
    Float {
        item: usize,
    },
    /// The start or end edge of an inline element: room for its margin,
    /// or its padding and border, glued to the content beside it.
    Edge {
        item: usize,
        start: bool,
    },
}

/// Placeholder text for an inline element's edge.
const EDGE: &str = "\u{E000}";

/// Width of an inline element's start or end edge on the line.
fn edge_width(ctx: &Ctx, it: &InlineItem, base: f32) -> f32 {
    let (start, pad) = match it.kind {
        ItemKind::Edge { start, pad } => (start, pad),
        ItemKind::MarkerSpace => return super::marker_space(ctx, it.owner),
        _ => return 0.0,
    };
    let st = ctx.style(it.owner);
    let side = if start { 3 } else { 1 };
    if pad {
        st.padding[side].resolve_size(base).unwrap_or(0.0) + st.used_border()[side]
    } else {
        st.margin[side].resolve(base).unwrap_or(0.0)
    }
}

/// Placeholder text for an image piece.
const OBJ: &str = "\u{FFFC}";

/// Box geometry of an inline image.
#[derive(Debug, Clone, Copy)]
struct ReplacedBox {
    /// Margin-box size on the line.
    outer_w: f32,
    outer_h: f32,
    /// top, right, bottom, left
    margin: [f32; 4],
    /// Padding + border per side.
    inset: [f32; 4],
    content_w: f32,
    content_h: f32,
    /// How far the bottom margin edge hangs below the baseline: 0 for an
    /// image; a one-line control lines its text up with the line's text.
    below: f32,
}

#[derive(Debug, Clone)]
struct Piece {
    item: usize,
    text: String,
    /// How wide it is, if it is a tab.
    tab: f32,
    /// How deep it is in text of the other direction: odd from right to left.
    level: u8,
    /// Its place in the order the line is read in.
    order: u32,
}

/// Where a line may end within the words of an element.
fn rules(ctx: &Ctx, owner: NodeId) -> shape::Rules {
    let st = ctx.style(owner);
    let strictness = st.text().breaks;
    let mut cjk = false;
    if !matches!(strictness, LineBreak::Auto | LineBreak::Anywhere) {
        let around = std::iter::successors(Some(owner), |n| ctx.doc.flat_parent(*n));
        let lang = around
            .filter_map(|n| ctx.doc.element(n)?.attr("lang"))
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        cjk = ["zh", "ja"].contains(&lang.split('-').next().unwrap_or(""));
    }
    shape::Rules {
        any: strictness == LineBreak::Anywhere,
        all: st.cutting == Cutting::All,
        keep: st.cutting == Cutting::Keep,
        strictness,
        cjk,
    }
}

/// Cut words where a line may end within them.
fn with_chances(ctx: &Ctx, items: &[InlineItem], toks: Vec<Tok>) -> Vec<Tok> {
    let quick = |t: &Tok| match t {
        Tok::Word { text, .. } => text
            .bytes()
            .all(|b| b.is_ascii() && !matches!(b, b'-' | b'?')),
        _ => true,
    };
    let plain = |it: &InlineItem| {
        let st = ctx.style(it.owner);
        st.cutting == Cutting::Normal && st.text().breaks != LineBreak::Anywhere
    };
    if toks.iter().all(quick) && items.iter().all(plain) {
        return toks;
    }
    let mut known: Option<(NodeId, shape::Rules)> = None;
    let mut out: Vec<Tok> = Vec::with_capacity(toks.len());
    for t in toks {
        let Tok::Word { item, text } = t else {
            out.push(t);
            continue;
        };
        let owner = items[item].owner;
        let st = ctx.style(owner);
        let soft = |t: &str| t.replace('\u{ad}', "");
        if !st.white_space.wraps() {
            let text = soft(&text);
            out.push(Tok::Word { item, text });
            continue;
        }
        let r = match known {
            Some((n, r)) if n == owner => r,
            _ => rules(ctx, owner),
        };
        known = Some((owner, r));
        // Between two elements, too.
        if let Some(Tok::Word { text: before, .. }) = out.last() {
            let (a, b) = (before.chars().next_back(), text.chars().next());
            if let (Some(a), Some(b)) = (a, b) {
                let pair = format!("{a}{b}");
                let cut = shape::breaks_in(&pair, &r);
                if (r.any || r.all || !pair.is_ascii()) && cut.iter().any(|c| c.0 == a.len_utf8()) {
                    out.push(Tok::Chance {
                        item,
                        hyphen: false,
                    });
                }
            }
        }
        let no_hyphens = st.text().no_hyphens;
        let mut from = 0;
        for (at, hyphen) in shape::breaks_in(&text, &r) {
            if hyphen && no_hyphens {
                continue;
            }
            let part = soft(&text[from..at]);
            if part.is_empty() {
                continue;
            }
            out.push(Tok::Word { item, text: part });
            out.push(Tok::Chance { item, hyphen });
            from = at;
        }
        let rest = soft(&text[from..]);
        if rest.is_empty() {
            if matches!(out.last(), Some(Tok::Chance { .. })) {
                out.pop();
            }
        } else {
            out.push(Tok::Word { item, text: rest });
        }
    }
    out
}

/// `unicode-bidi`: what goes around the text of an element, for the rules
/// about direction.
fn bidi_marks(ctx: &Ctx, n: NodeId) -> (&'static str, &'static str) {
    let st = ctx.style(n);
    match (st.bidi, st.rtl) {
        (Bidi::Normal, _) => ("", ""),
        (Bidi::Isolate, false) => ("\u{2066}", "\u{2069}"),
        (Bidi::Isolate, true) => ("\u{2067}", "\u{2069}"),
        (Bidi::Plaintext, _) => ("\u{2068}", "\u{2069}"),
        (Bidi::Embed, false) => ("\u{202a}", "\u{202c}"),
        (Bidi::Embed, true) => ("\u{202b}", "\u{202c}"),
        (Bidi::Override, false) => ("\u{202d}", "\u{202c}"),
        (Bidi::Override, true) => ("\u{202e}", "\u{202c}"),
        (Bidi::IsolateOverride, false) => ("\u{2066}\u{202d}", "\u{202c}\u{2069}"),
        (Bidi::IsolateOverride, true) => ("\u{2067}\u{202e}", "\u{202c}\u{2069}"),
    }
}

/// Put the pieces of each line in the order they stand in from left to
/// right (UAX #9). `rtl` is the direction of the block; returns that of each
/// line, which `plaintext` leaves to its first letter.
fn put_in_order(
    ctx: &Ctx,
    items: &[InlineItem],
    lines: &mut [Vec<Piece>],
    ends: &[LineEnd],
    rtl: bool,
    plaintext: bool,
) -> Vec<bool> {
    for l in lines.iter_mut() {
        for (i, p) in l.iter_mut().enumerate() {
            p.order = i as u32;
        }
    }
    let turns = |it: &InlineItem| {
        it.path.iter().any(|n| {
            let st = ctx.style(*n);
            st.rtl || matches!(st.bidi, Bidi::Override | Bidi::IsolateOverride)
        })
    };
    let other = lines
        .iter()
        .flatten()
        .any(|p| p.text.chars().any(shape::is_rtl));
    let mut sides = vec![rtl; lines.len()];
    if !rtl && !other && !items.iter().any(turns) {
        return sides;
    }
    let mut first = 0;
    while first < lines.len() {
        // A paragraph: up to a line that a line break ends.
        let last = (first..lines.len())
            .find(|i| ends[*i] == LineEnd::Hard)
            .unwrap_or(lines.len() - 1);
        let mut text = String::new();
        let mut open: Vec<(NodeId, &str)> = Vec::new();
        let mut places: Vec<Vec<std::ops::Range<usize>>> = Vec::new();
        for l in &lines[first..=last] {
            let mut own = Vec::with_capacity(l.len());
            for p in l {
                let path = &items[p.item].path;
                let same = open
                    .iter()
                    .zip(path)
                    .take_while(|(a, b)| a.0 == **b)
                    .count();
                while open.len() > same {
                    text.push_str(open.pop().map_or("", |o| o.1));
                }
                for n in &path[same..] {
                    let (a, b) = bidi_marks(ctx, *n);
                    text.push_str(a);
                    open.push((*n, b));
                }
                let from = text.len();
                if p.text != EDGE {
                    text.push_str(&p.text);
                }
                own.push(from..text.len());
            }
            places.push(own);
        }
        let base = match plaintext {
            true => None,
            false if rtl => Some(unicode_bidi::Level::rtl()),
            false => Some(unicode_bidi::Level::ltr()),
        };
        let info = unicode_bidi::BidiInfo::new(&text, base);
        let level = info.paragraphs.first().map(|p| p.level);
        let level = level.unwrap_or(match rtl {
            true => unicode_bidi::Level::rtl(),
            false => unicode_bidi::Level::ltr(),
        });
        for (l, own) in lines[first..=last].iter_mut().zip(&places) {
            let range = own.first().map_or(0, |r| r.start)..own.last().map_or(0, |r| r.end);
            let levels = match info.paragraphs.first() {
                Some(p) if info.paragraphs.len() == 1 && !range.is_empty() => {
                    info.reordered_levels(p, range.clone())
                }
                _ => info.levels.clone(),
            };
            let at = |i: usize| levels.get(i).map_or(level.number(), |l| l.number());
            let mut out: Vec<Piece> = Vec::with_capacity(l.len());
            for (p, r) in std::mem::take(l).into_iter().zip(own) {
                if r.is_empty() {
                    // An element's edge goes with what is beside it.
                    let start = matches!(items[p.item].kind, ItemKind::Edge { start: true, .. });
                    let i = if start || r.start == range.start {
                        r.start
                    } else {
                        r.start - 1
                    };
                    let near = if range.contains(&i) {
                        at(i)
                    } else {
                        level.number()
                    };
                    out.push(Piece { level: near, ..p });
                    continue;
                }
                let mut from = 0;
                for (i, _) in p.text.char_indices().skip(1) {
                    if at(r.start + i) != at(r.start + from) {
                        out.push(Piece {
                            text: p.text[from..i].to_string(),
                            level: at(r.start + from),
                            ..p
                        });
                        from = i;
                    }
                }
                out.push(Piece {
                    text: p.text[from..].to_string(),
                    level: at(r.start + from),
                    ..p
                });
            }
            for (i, p) in out.iter_mut().enumerate() {
                p.order = i as u32;
            }
            // From the deepest level on, turn round what is at least as deep.
            let most = out.iter().map(|p| p.level).max().unwrap_or(0);
            for deep in (1..=most).rev() {
                let mut i = 0;
                while i < out.len() {
                    let n = out[i..].iter().take_while(|p| p.level >= deep).count();
                    out[i..i + n].reverse();
                    i += n.max(1);
                }
            }
            *l = out;
        }
        sides[first..=last].fill(level.is_rtl());
        first = last + 1;
    }
    sides
}

fn tokenize(ctx: &Ctx, items: &[InlineItem]) -> Vec<Tok> {
    let mut toks: Vec<Tok> = Vec::new();
    for (idx, it) in items.iter().enumerate() {
        match &it.kind {
            ItemKind::Break => toks.push(Tok::Break { item: idx }),
            ItemKind::Float(_) => toks.push(Tok::Float { item: idx }),
            ItemKind::Replaced | ItemKind::InlineBlock(_) => toks.push(Tok::Replaced { item: idx }),
            ItemKind::Edge { start, .. } => toks.push(Tok::Edge {
                item: idx,
                start: *start,
            }),
            ItemKind::MarkerSpace | ItemKind::Mark { .. } | ItemKind::Here => {
                toks.push(Tok::Edge {
                    item: idx,
                    start: true,
                })
            }
            ItemKind::Text(t) => {
                let ws = ctx.style(it.owner).white_space;
                let real = ws.spaces == Spaces::BreakSpaces && ws.wraps();
                for c in t.chars() {
                    let is_space = matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0c');
                    if c == '\n' && ws.preserves_newlines() {
                        toks.push(Tok::Break { item: idx });
                        continue;
                    }
                    if is_space {
                        if ws.collapses_spaces() {
                            match toks.last_mut() {
                                Some(Tok::Space { broken, .. }) => *broken |= c == '\n',
                                _ => toks.push(Tok::Space {
                                    item: idx,
                                    broken: c == '\n',
                                }),
                            }
                        } else if c == '\t' && ws.spaces != Spaces::PreserveSpaces {
                            toks.push(Tok::Tab { item: idx });
                        } else if real {
                            // It takes room like a letter, and the line may
                            // end after it.
                            match toks.last_mut() {
                                Some(Tok::Word { item, text }) if *item == idx => text.push(' '),
                                _ => toks.push(Tok::Word {
                                    item: idx,
                                    text: " ".into(),
                                }),
                            }
                            toks.push(Tok::Chance {
                                item: idx,
                                hyphen: false,
                            });
                        } else {
                            toks.push(Tok::Hard {
                                item: idx,
                                text: " ".into(),
                            });
                        }
                        continue;
                    }
                    match toks.last_mut() {
                        Some(Tok::Word { item, text }) if *item == idx => text.push(c),
                        _ => toks.push(Tok::Word {
                            item: idx,
                            text: c.to_string(),
                        }),
                    }
                }
            }
        }
    }
    drop_breaks(&mut toks);
    with_chances(ctx, items, toks)
}

/// A line break in the source between two Chinese or Japanese letters is no
/// space, nor is one beside a zero width space (CSS Text 3, 4.1.3).
fn drop_breaks(toks: &mut Vec<Tok>) {
    let near = |t: Option<&Tok>, last: bool| match t {
        Some(Tok::Word { text, .. }) if last => text.chars().next_back(),
        Some(Tok::Word { text, .. }) => text.chars().next(),
        _ => None,
    };
    let mut keep = vec![true; toks.len()];
    for (i, t) in toks.iter().enumerate() {
        if !matches!(t, Tok::Space { broken: true, .. }) {
            continue;
        }
        let edge = |t: &&Tok| matches!(t, Tok::Edge { .. });
        let a = near(toks[..i].iter().rev().find(|t| !edge(t)), true);
        let b = near(toks[i + 1..].iter().find(|t| !edge(t)), false);
        let none = '\u{200b}';
        keep[i] = !(a == Some(none)
            || b == Some(none)
            || a.is_some_and(shape::is_wide) && b.is_some_and(shape::is_wide));
    }
    if keep.contains(&false) {
        let mut keep = keep.into_iter();
        toks.retain(|_| keep.next().unwrap_or(true));
    }
}

/// Min-content width of a run of inline content: the widest piece that
/// can't be broken (a word, an image, or a whole line where white-space
/// doesn't wrap).
pub(crate) fn min_content_width(ctx: &Ctx, items: &[InlineItem]) -> f32 {
    ctx.width_of(super::WidthKey::run(items, false), || {
        measure_min_content(ctx, items)
    })
}

/// The line width [`layout_lines`] is given to find out how wide the content
/// is by itself. Each line's `rect` is then as wide as what is on it.
pub(crate) const MEASURING: f32 = 1.0e7;

/// What shows where a word is cut at a soft hyphen.
fn hyphen_of<'s>(ctx: &'s Ctx, owner: NodeId) -> &'s str {
    ctx.style(owner).text().hyphen.as_deref().unwrap_or("-")
}

/// How wide a tab is that begins `at` pixels from the start of its line.
fn tab_width(ctx: &Ctx, owner: NodeId, at: f32) -> f32 {
    let font = ctx.font(owner);
    let every = match ctx.style(owner).text().tab {
        Tab::Px(w) => w,
        Tab::Spaces(n) => n * ctx.measurer.width(" ", &font),
    };
    if every <= 0.0 {
        return 0.0;
    }
    let next = ((at / every + 0.001).floor() + 1.0) * every - at;
    // One that is hardly there takes the next stop.
    if next < ctx.measurer.width("0", &font) / 2.0 {
        return next + every;
    }
    next
}

/// How wide a float among the text is, with its margins, at least or at
/// most.
fn float_width(ctx: &Ctx, it: &InlineItem, max: bool) -> f32 {
    let ItemKind::Float(b) = &it.kind else {
        return 0.0;
    };
    let (ex, mg) = super::horizontal_extras(ctx.style(b.node), 0.0);
    super::size::asked_width(ctx, b, max, 1) + ex + mg
}

/// The widths of the floats among the text together.
pub(crate) fn floats_width(ctx: &Ctx, items: &[InlineItem]) -> f32 {
    items.iter().map(|i| float_width(ctx, i, true)).sum()
}

fn measure_min_content(ctx: &Ctx, items: &[InlineItem]) -> f32 {
    let toks = tokenize(ctx, items);
    let fonts: Vec<FontSpec> = items.iter().map(|it| ctx.font(it.owner)).collect();
    let wraps = |item: usize| ctx.style(items[item].owner).white_space.wraps();
    let mut best = 0.0f32;
    let mut run = 0.0f32;
    // A space that doesn't wrap counts between two things, not at an end of
    // the line.
    let mut space = 0.0f32;
    for t in &toks {
        if !matches!(t, Tok::Space { .. } | Tok::Break { .. }) {
            run += std::mem::take(&mut space);
        }
        match t {
            Tok::Word { item, text } => {
                let st = ctx.style(items[*item].owner);
                if st.cuts_long == Cuts::Anywhere && st.white_space.wraps() {
                    use unicode_segmentation::UnicodeSegmentation;
                    let one = text.graphemes(true);
                    let one = one.map(|g| ctx.measurer.width(g, &fonts[*item]));
                    best = best.max(run).max(one.fold(0.0, f32::max));
                    run = 0.0;
                } else {
                    run += ctx.measurer.width(text, &fonts[*item]);
                }
            }
            Tok::Chance { item, hyphen } => {
                if *hyphen {
                    let hyphen = hyphen_of(ctx, items[*item].owner);
                    best = best.max(run + ctx.measurer.width(hyphen, &fonts[*item]));
                }
                best = best.max(run);
                run = 0.0;
            }
            Tok::Tab { item } => {
                if wraps(*item) {
                    best = best.max(run);
                    run = 0.0;
                } else {
                    run += tab_width(ctx, items[*item].owner, run);
                }
            }
            Tok::Space { item, .. } => {
                if wraps(*item) {
                    best = best.max(run);
                    run = 0.0;
                } else if run > 0.0 {
                    space = ctx.measurer.width(" ", &fonts[*item]);
                }
            }
            Tok::Hard { item, text } => {
                if wraps(*item) {
                    best = best.max(run);
                    run = 0.0;
                } else {
                    run += ctx.measurer.width(text, &fonts[*item]);
                }
            }
            Tok::Break { .. } => {
                best = best.max(run);
                run = 0.0;
                space = 0.0;
            }
            Tok::Edge { item, .. } => run += edge_width(ctx, &items[*item], 0.0),
            Tok::Float { item } => best = best.max(float_width(ctx, &items[*item], false)),
            Tok::Replaced { item } => {
                let it = &items[*item];
                let st = ctx.style(it.owner);
                if let ItemKind::InlineBlock(b) = &it.kind {
                    let (ex, mg) = super::horizontal_extras(st, 0.0);
                    let w = super::size::asked_width(ctx, b, false, 1) + ex + mg;
                    if wraps(*item) {
                        best = best.max(run).max(w);
                        run = 0.0;
                    } else {
                        run += w;
                    }
                    continue;
                }
                let info = ctx.size_image(it.owner, None, None);
                let b = st.used_border();
                let extra = st.padding[1].resolve_size(0.0).unwrap_or(0.0)
                    + st.padding[3].resolve_size(0.0).unwrap_or(0.0)
                    + b[1]
                    + b[3]
                    + st.margin[1].resolve(0.0).unwrap_or(0.0)
                    + st.margin[3].resolve(0.0).unwrap_or(0.0);
                let w = info.width + extra;
                if wraps(*item) {
                    best = best.max(run).max(w);
                    run = 0.0;
                } else {
                    run += w;
                }
            }
        }
    }
    best.max(run)
}

/// Where `vertical-align` puts something on its line.
#[derive(Clone, Copy, Debug)]
enum Place {
    /// Its baseline is this far above the line's.
    Raised(f32),
    Top,
    Bottom,
}

/// Work out `vertical-align` for an item: its own and that of the inline
/// elements around it, each relative to its parent. `boxed` gives the height
/// above and below the baseline of an image, control or inline-block.
///
/// Also returns how far the inline elements around it reach above and below
/// the line's baseline: each is at least one line of its own text tall.
fn placement(
    ctx: &Ctx,
    path: &[NodeId],
    owner: NodeId,
    block: NodeId,
    boxed: Option<(f32, f32)>,
) -> (Place, (f32, f32)) {
    use crate::style::VerticalAlign as V;
    let inside = path.iter().copied();
    // An inline-block isn't in its own path.
    let own = (boxed.is_some() && path.last() != Some(&owner)).then_some(owner);
    let mut raised = 0.0;
    let mut reach = (0.0f32, 0.0f32);
    let mut parent = block;
    for n in inside.chain(own) {
        let st = ctx.style(n);
        let (pst, pvm) = (ctx.style(parent), ctx.measurer.metrics(&ctx.font(parent)));
        // Height of the element above and below its own baseline.
        let (a, d) = match boxed {
            Some(b) if n == owner => b,
            _ => {
                let vm = ctx.measurer.metrics(&ctx.font(n));
                let half = (st.line_height_px() - (vm.ascent + vm.descent)) / 2.0;
                (vm.ascent + half, vm.descent + half)
            }
        };
        raised += match st.vertical_align {
            V::Baseline => 0.0,
            V::Top => return (Place::Top, reach),
            V::Bottom => return (Place::Bottom, reach),
            // The middle of the box half an x-height above the baseline.
            V::Middle => pst.font_size * 0.25 - (a - d) / 2.0,
            V::Sub => -(pst.font_size / 5.0 + 1.0),
            V::Super => pst.font_size / 3.0 + 1.0,
            V::TextTop => pvm.ascent - a,
            V::TextBottom => d - pvm.descent,
            V::Raise(px) => px,
            V::RaisePart(p) => p * st.line_height_px(),
        };
        if boxed.is_none() || n != owner {
            reach = (reach.0.max(a + raised), reach.1.max(d - raised));
        }
        parent = n;
    }
    (Place::Raised(raised), reach)
}

/// What is at the end of a line so far, apart from edges and spaces that
/// may be dropped.
#[derive(Clone, Copy, Debug)]
enum Last {
    Nothing,
    /// A space or tab that is kept.
    Hard(usize),
    Box(usize),
    Word(usize, char),
}

/// Where a line goes when there are floats beside it.
struct Beside {
    /// The top of the line, and those of the lines before it.
    top: f32,
    tops: Vec<f32>,
    /// How high it is so far, at least.
    tall: f32,
    /// The block's content box.
    x: f32,
    width: f32,
    /// Floats that go below the line.
    late: Vec<(usize, super::LayoutBox)>,
    /// The height above and below the baseline that every line has.
    strut: (f32, f32),
    block: NodeId,
}

struct Breaker<'a, 'b> {
    ctx: &'a Ctx<'b>,
    items: &'a [InlineItem],
    fonts: &'a [FontSpec],
    replaced: &'a [Option<ReplacedBox>],
    /// Width of each edge item (0 for other items).
    edges: &'a [f32],
    width: f32,
    /// The width without floats.
    whole: f32,
    /// Space left by floats for each line: (offset, width).
    bands: Vec<(f32, f32)>,
    /// What `text-indent` takes from a line, and from which side.
    indent: (f32, f32),
    /// The block's first line is among them.
    first_of_block: bool,
    /// All lines but the first, and those after a line break too.
    indents: (bool, bool),
    /// There are floats.
    beside: Option<Beside>,
    lines: Vec<Vec<Piece>>,
    ends: Vec<LineEnd>,
    /// What ends the line now, if it is a line break, and what ended those
    /// before it.
    cut: Option<NodeId>,
    cuts: Vec<Option<NodeId>>,
    cur: Vec<Piece>,
    cur_w: f32,
}

impl Breaker<'_, '_> {
    /// How much longer the line gets with `text` at its end. Kerning with
    /// the character before it counts, as it does when the line is drawn.
    fn added(&self, before: Option<(usize, char)>, item: usize, text: &str) -> f32 {
        match before {
            Some((i, c)) if i == item && text != EDGE && self.replaced[item].is_none() => {
                self.measure(item, &format!("{c}{text}"))
                    - self.measure(item, c.encode_utf8(&mut [0; 4]))
            }
            _ => self.measure(item, text),
        }
    }

    /// The item and character at the end of the line.
    fn last_char(&self) -> Option<(usize, char)> {
        let p = self.cur.last()?;
        Some((p.item, p.text.chars().next_back()?))
    }

    /// How much longer the line gets with a space and `cluster` at its end.
    fn cluster_width(&self, space: Option<usize>, cluster: &[(usize, String)]) -> f32 {
        let mut last = self.last_char();
        let mut w = 0.0;
        if let Some(s) = space {
            w += self.added(last, s, " ");
            last = Some((s, ' '));
        }
        for (i, t) in cluster {
            w += self.added(last, *i, t);
            last = t.chars().next_back().map(|c| (*i, c));
        }
        w
    }

    fn measure(&self, item: usize, text: &str) -> f32 {
        if text == EDGE {
            return self.edges[item];
        }
        match &self.replaced[item] {
            Some(r) if text == OBJ => r.outer_w,
            _ => self.ctx.measurer.width(text, &self.fonts[item]),
        }
    }

    fn push_piece(&mut self, item: usize, text: &str) {
        self.cur_w += self.added(self.last_char(), item, text);
        match self.cur.last_mut() {
            Some(p) if p.item == item && p.text != "\t" => p.text.push_str(text),
            _ => self.cur.push(Piece {
                item,
                text: text.to_string(),
                tab: 0.0,
                level: 0,
                order: 0,
            }),
        }
    }

    fn push_tab(&mut self, item: usize) {
        let from = self.bands.last().map_or(0.0, |b| b.0);
        let w = tab_width(self.ctx, self.items[item].owner, from + self.cur_w);
        self.cur_w += w;
        self.cur.push(Piece {
            item,
            text: "\t".into(),
            tab: w,
            level: 0,
            order: 0,
        });
    }

    /// What is taken from the line that comes next.
    fn indent_now(&self) -> (f32, f32) {
        let first = match self.ends.last() {
            None => self.first_of_block,
            Some(end) => self.indents.1 && *end == LineEnd::Hard,
        };
        if first != self.indents.0 {
            self.indent
        } else {
            (0.0, 0.0)
        }
    }

    fn finish_line(&mut self, end: LineEnd) {
        let line = std::mem::take(&mut self.cur);
        self.lines.push(line);
        self.ends.push(end);
        self.cuts.push(self.cut.take());
        self.cur_w = 0.0;
        self.below();
        self.bands.push((0.0, 0.0));
        self.look();
    }

    /// The line is done: the next one goes below it, and below the floats a
    /// `<br>` clears. Floats that didn't fit beside it come first.
    fn below(&mut self) {
        let Some(b) = &self.beside else { return };
        let (line, end) = (self.lines.last().unwrap(), self.ends.last().unwrap());
        let mark = |p: &Piece| self.items[p.item].kind.is_nothing();
        let nothing = !line.is_empty() && *end != LineEnd::Hard && line.iter().all(mark);
        let tall = if nothing { 0.0 } else { self.height(line, b) };
        let broken = self.cuts.last().copied().flatten();
        let clear = broken.map(|n| self.ctx.style(n).clear);
        let b = self.beside.as_mut().unwrap();
        b.tops.push(b.top);
        b.top += tall;
        b.tall = 0.0;
        if let Some(c) = clear.filter(|c| *c != crate::style::Clear::None) {
            let floats = self.ctx.floats.borrow();
            if let Some(y) = floats.last().and_then(|f| f.clear_y(c)) {
                b.top = b.top.max(y);
            }
        }
        for (item, lb) in std::mem::take(&mut b.late) {
            put_float(self.ctx, &self.items[item], lb, b);
        }
    }

    /// How high a line is.
    fn height(&self, line: &[Piece], b: &Beside) -> f32 {
        let (mut up, mut down) = b.strut;
        let (mut top, mut bottom) = (0.0f32, 0.0f32);
        for p in line.iter().filter(|p| p.text != EDGE) {
            let it = &self.items[p.item];
            let st = self.ctx.style(it.owner);
            let own = self.replaced[p.item].as_ref().filter(|_| p.text == OBJ);
            let (a, d) = match own {
                Some(r) => (r.outer_h - r.below, r.below),
                None => {
                    let vm = self.ctx.measurer.metrics(&self.fonts[p.item]);
                    let half = (st.line_height_px() - (vm.ascent + vm.descent)) / 2.0;
                    (vm.ascent + half, vm.descent + half)
                }
            };
            let (place, reach) =
                placement(self.ctx, &it.path, it.owner, b.block, own.map(|_| (a, d)));
            if !(own.is_some() && self.ctx.quirks) {
                up = up.max(reach.0);
                down = down.max(reach.1);
            }
            match place {
                Place::Raised(r) => {
                    up = up.max(a + r);
                    down = down.max(d - r);
                }
                Place::Top => top = top.max(a + d),
                Place::Bottom => bottom = bottom.max(a + d),
            }
        }
        down = down.max(top - up);
        up = up.max(bottom - down);
        up + down
    }

    /// Look up what space the floats leave for the line.
    fn look(&mut self) {
        let mut band = match &self.beside {
            Some(b) => {
                let tall = b.tall.max(b.strut.0 + b.strut.1).max(1.0);
                self.ctx.float_band(b.top, tall, b.x, b.width)
            }
            None => (0.0, self.whole),
        };
        let indent = self.indent_now();
        band = (band.0 + indent.1, band.1 - indent.0);
        self.width = band.1;
        *self.bands.last_mut().expect("a line has a band") = band;
    }

    /// Before the first thing on a line, `w` wide: go down past floats until
    /// there is room for it.
    fn make_room(&mut self, w: f32) {
        while self.cur.is_empty() && w > self.width + 0.01 {
            let most = self.whole - self.indent_now().0;
            let Some(b) = self.beside.as_mut().filter(|_| self.width < most - 0.01) else {
                return;
            };
            let next = self
                .ctx
                .floats
                .borrow()
                .last()
                .and_then(|f| f.next_end(b.top));
            let Some(y) = next else { return };
            b.top = y;
            self.look();
        }
    }

    /// A float in the middle of the line: beside it if there is room.
    fn meet_float(&mut self, item: usize) {
        let ItemKind::Float(block) = &self.items[item].kind else {
            return;
        };
        let Some(b) = &mut self.beside else { return };
        let lb = super::float_box(self.ctx, block, b.width, 1);
        let w = lb.dims.margin_box().width;
        if b.late.is_empty() && (self.cur.is_empty() || self.cur_w + w <= self.width + 0.01) {
            put_float(self.ctx, &self.items[item], lb, b);
            self.look();
        } else {
            b.late.push((item, lb));
        }
    }

    /// Place an unbreakable cluster of words, splitting it by characters only
    /// when it cannot fit on an empty line and the style allows that.
    fn place_cluster(&mut self, cluster: &[(usize, String)], wraps: bool) {
        let total = self.cluster_width(None, cluster);
        if wraps {
            self.make_room(total);
        }
        if !wraps || self.cur_w + total <= self.width + 0.01 {
            for (i, t) in cluster {
                self.push_piece(*i, t);
            }
            return;
        }
        // Emergency break: character by character.
        for (i, t) in cluster {
            if t == EDGE || self.ctx.style(self.items[*i].owner).cuts_long == Cuts::No {
                self.push_piece(*i, t);
                continue;
            }
            for s in unicode_segmentation::UnicodeSegmentation::graphemes(t.as_str(), true) {
                let w = self.added(self.last_char(), *i, s);
                if !self.cur.is_empty() && self.cur_w + w > self.width + 0.01 {
                    self.finish_line(LineEnd::MidWord);
                }
                self.push_piece(*i, s);
            }
        }
    }

    /// Whether something sticks out at the end of a line.
    fn is_too_long(&self) -> bool {
        self.lines.iter().zip(&self.bands).any(|(l, band)| {
            let wide = |p: &Piece| match p.text == "\t" {
                true => p.tab,
                false => self.measure(p.item, p.text.trim_end_matches(' ')),
            };
            l.iter().map(wide).sum::<f32>() > band.1 + 0.5
        })
    }

    /// Whether a line may end where a text and a box meet, or two boxes.
    fn meets(&self, before: Last, next: Option<char>, item: usize) -> bool {
        let wraps = |i: usize| self.ctx.style(self.items[i].owner).white_space.wraps();
        match before {
            Last::Nothing => false,
            Last::Hard(i) => wraps(i),
            Last::Box(i) => {
                wraps(i) && wraps(item) && next.is_none_or(|c| shape::breaks_beside_box(c, false))
            }
            Last::Word(i, c) => {
                next.is_none() && wraps(i) && wraps(item) && shape::breaks_beside_box(c, true)
            }
        }
    }

    /// How much there is after `last` that the line can't end before, as far
    /// as it matters: up to `most` pixels.
    fn stuck(&self, toks: &[Tok], mut last: Last, most: f32) -> f32 {
        let wraps = |i: usize| self.ctx.style(self.items[i].owner).white_space.wraps();
        let mut w = 0.0;
        // A space came last that holds what is around it together.
        let mut held = false;
        for t in toks {
            if w > most {
                break;
            }
            match t {
                Tok::Edge { item, .. } => w += self.edges[*item],
                Tok::Space { item, .. } if !wraps(*item) => {
                    w += if held { 0.0 } else { self.measure(*item, " ") };
                    held = true;
                }
                Tok::Hard { item, text } if !wraps(*item) => {
                    w += self.measure(*item, text);
                    last = Last::Hard(*item);
                }
                Tok::Chance { item, .. } if !wraps(*item) => {}
                Tok::Word { item, text } => {
                    let first = text.chars().next();
                    if !held && !matches!(last, Last::Word(..)) && self.meets(last, first, *item) {
                        break;
                    }
                    w += self.measure(*item, text);
                    last = text
                        .chars()
                        .next_back()
                        .map_or(last, |c| Last::Word(*item, c));
                    held = false;
                }
                Tok::Replaced { item } => {
                    if !held && self.meets(last, None, *item) {
                        break;
                    }
                    w += self.measure(*item, OBJ);
                    (last, held) = (Last::Box(*item), false);
                }
                _ => break,
            }
        }
        w
    }

    fn break_lines(&mut self, toks: &[Tok]) {
        self.look();
        // Whether the next token that isn't an edge is a word: a start edge
        // before a word belongs to the word's cluster.
        let word_follows = |from: usize| {
            toks[from..]
                .iter()
                .find(|t| !matches!(t, Tok::Edge { .. }))
                .is_some_and(|t| matches!(t, Tok::Word { .. }))
        };
        let (ctx, items) = (self.ctx, self.items);
        let wraps_at = |i: usize| ctx.style(items[i].owner).white_space.wraps();
        let mut pending_space: Option<usize> = None;
        // The line may end here though there is no space.
        let mut chance: Option<(usize, bool)> = None;
        // Start edges waiting for the content they open.
        let mut prefix: Vec<usize> = Vec::new();
        let mut last = Last::Nothing;
        let mut i = 0;
        while i < toks.len() {
            match &toks[i] {
                Tok::Edge { item, start } => {
                    let item = *item;
                    if *start {
                        if word_follows(i) {
                            // Taken with the word's cluster below.
                            while let Some(Tok::Edge { item, .. }) = toks.get(i) {
                                prefix.push(*item);
                                i += 1;
                            }
                            continue;
                        }
                        prefix.push(item);
                    } else {
                        for p in std::mem::take(&mut prefix) {
                            self.push_piece(p, EDGE);
                        }
                        self.push_piece(item, EDGE);
                    }
                    i += 1;
                }
                Tok::Break { item } => {
                    self.cut = Some(items[*item].source);
                    for p in std::mem::take(&mut prefix) {
                        self.push_piece(p, EDGE);
                    }
                    if matches!(items[*item].kind, ItemKind::Break) {
                        // A place for the `<br>` itself.
                        self.push_piece(*item, EDGE);
                    }
                    self.finish_line(LineEnd::Hard);
                    pending_space = None;
                    (chance, last) = (None, Last::Nothing);
                    i += 1;
                }
                Tok::Float { item } => {
                    self.meet_float(*item);
                    i += 1;
                }
                Tok::Chance { item, hyphen } => {
                    chance = Some((*item, *hyphen));
                    i += 1;
                }
                Tok::Space { item, .. } => {
                    if !self.cur.is_empty() {
                        // One that lets the line end wins over one that doesn't.
                        if !pending_space.is_some_and(wraps_at) {
                            pending_space = Some(*item);
                        }
                    }
                    i += 1;
                }
                Tok::Tab { .. } | Tok::Hard { .. } => {
                    if let Some(s) = pending_space.take() {
                        self.push_piece(s, " ");
                    }
                    for p in std::mem::take(&mut prefix) {
                        self.push_piece(p, EDGE);
                    }
                    match &toks[i] {
                        Tok::Tab { item } => {
                            let st = ctx.style(items[*item].owner);
                            let real = st.white_space.spaces == Spaces::BreakSpaces;
                            if real && self.cur_w >= self.width - 0.01 && !self.cur.is_empty() {
                                self.finish_line(LineEnd::MidWord);
                            }
                            self.push_tab(*item);
                            last = Last::Hard(*item);
                        }
                        Tok::Hard { item, text } => {
                            self.push_piece(*item, text);
                            last = Last::Hard(*item);
                        }
                        _ => {}
                    }
                    chance = None;
                    i += 1;
                }
                Tok::Replaced { item } => {
                    let item = *item;
                    let pre = std::mem::take(&mut prefix);
                    let w =
                        self.measure(item, OBJ) + pre.iter().map(|p| self.edges[*p]).sum::<f32>();
                    let space_w = pending_space.map(|s| self.measure(s, " ")).unwrap_or(0.0);
                    let may_end = pending_space.is_some_and(wraps_at)
                        || chance.is_some_and(|c| wraps_at(c.0))
                        || pending_space.is_none() && self.meets(last, None, item);
                    let tall = self.replaced[item].as_ref().map_or(0.0, |r| r.outer_h);
                    let mut before = 0.0;
                    if let Some(b) = &mut self.beside {
                        before = b.tall;
                        b.tall = b.tall.max(tall);
                        self.look();
                    }
                    if !self.cur.is_empty() {
                        let mut all = self.cur_w + space_w + w;
                        if may_end && all <= self.width {
                            all += self.stuck(&toks[i + 1..], Last::Box(item), self.width - all);
                        }
                        if !may_end || all <= self.width + 0.01 {
                            if let Some(s) = pending_space {
                                self.push_piece(s, " ");
                            }
                        } else {
                            if let Some(b) = &mut self.beside {
                                b.tall = before;
                                self.look();
                            }
                            self.finish_line(match pending_space {
                                Some(_) => LineEnd::Wrap,
                                None => LineEnd::MidWord,
                            });
                            if let Some(b) = &mut self.beside {
                                b.tall = tall;
                                self.look();
                            }
                        }
                    }
                    self.make_room(w);
                    for p in pre {
                        self.push_piece(p, EDGE);
                    }
                    self.push_piece(item, OBJ);
                    pending_space = None;
                    (chance, last) = (None, Last::Box(item));
                    i += 1;
                }
                Tok::Word {
                    item: word_item,
                    text: first,
                } => {
                    let mut cluster: Vec<(usize, String)> = std::mem::take(&mut prefix)
                        .into_iter()
                        .map(|p| (p, EDGE.to_string()))
                        .collect();
                    let first = first.chars().next();
                    let may_end = pending_space.is_some_and(wraps_at)
                        || chance.is_some_and(|c| wraps_at(c.0))
                        || pending_space.is_none()
                            && !matches!(last, Last::Word(..))
                            && self.meets(last, first, *word_item);
                    loop {
                        match toks.get(i) {
                            Some(Tok::Word { item, text }) => {
                                let c = text.chars().next_back();
                                last = c.map_or(last, |c| Last::Word(*item, c));
                                cluster.push((*item, text.clone()));
                            }
                            // An end edge sticks to the word before it; a
                            // start edge joins only a word right after it.
                            Some(Tok::Edge { item, start: false }) => {
                                cluster.push((*item, EDGE.into()))
                            }
                            Some(Tok::Edge { item, start: true }) if word_follows(i) => {
                                cluster.push((*item, EDGE.into()))
                            }
                            _ => break,
                        }
                        i += 1;
                    }
                    let wraps = wraps_at(*word_item);
                    let mut cluster_w = self.cluster_width(pending_space, &cluster);
                    if may_end && !self.cur.is_empty() {
                        let left = self.width - self.cur_w - cluster_w;
                        if left >= 0.0 {
                            cluster_w += self.stuck(&toks[i..], last, left);
                        }
                    }
                    if self.cur.is_empty() {
                        self.place_cluster(&cluster, wraps);
                    } else if !may_end || self.cur_w + cluster_w <= self.width + 0.01 {
                        if let Some(s) = pending_space {
                            self.push_piece(s, " ");
                        }
                        self.place_cluster(&cluster, wraps);
                    } else {
                        let end = match (chance, pending_space) {
                            (Some((item, hyphen)), None) => {
                                if hyphen {
                                    self.push_piece(item, hyphen_of(ctx, items[item].owner));
                                }
                                LineEnd::MidWord
                            }
                            (_, Some(_)) => LineEnd::Wrap,
                            _ => LineEnd::MidWord,
                        };
                        self.finish_line(end);
                        self.place_cluster(&cluster, wraps);
                    }
                    chance = None;
                    pending_space = None;
                }
            }
        }
        for p in std::mem::take(&mut prefix) {
            self.push_piece(p, EDGE);
        }
        if !self.cur.is_empty() {
            self.finish_line(LineEnd::Last);
        }
    }
}

/// Place a float at the top of a line.
fn put_float(ctx: &Ctx, it: &InlineItem, lb: super::LayoutBox, at: &Beside) {
    if let ItemKind::Float(block) = &it.kind {
        let lb = super::place_float(ctx, block, lb, (at.x, at.width), at.top);
        ctx.inline_blocks.borrow_mut().push(lb);
    }
}

/// How wide the spaces at the end of a line are that are kept, but have no
/// say in how long the line is.
fn hanging(ctx: &Ctx, items: &[InlineItem], fonts: &[FontSpec], pieces: &[Piece]) -> f32 {
    let mut w = 0.0;
    let mut order: Vec<&Piece> = pieces.iter().filter(|p| p.text != EDGE).collect();
    order.sort_by_key(|p| std::cmp::Reverse(p.order));
    for p in order {
        let ws = ctx.style(items[p.item].owner).white_space;
        let hangs = matches!(ws.spaces, Spaces::Preserve | Spaces::PreserveSpaces) && ws.wraps();
        if !hangs || p.text == OBJ {
            break;
        }
        if p.text == "\t" {
            w += p.tab;
            continue;
        }
        let rest = p.text.trim_end_matches(' ');
        w += ctx.measurer.width(&p.text[rest.len()..], &fonts[p.item]);
        if !rest.is_empty() {
            break;
        }
    }
    w
}

/// Break `items` into line boxes starting at (`x`, `y`), `width` wide.
/// `block` is the block container whose style supplies the strut and
/// `text-align`; `first_of_block` when its first line is among them, which
/// `text-indent` moves. Returns the lines and their total height.
pub(crate) fn layout_lines(
    ctx: &Ctx,
    items: &[InlineItem],
    block: NodeId,
    x: f32,
    y: f32,
    width: f32,
    first_of_block: bool,
) -> (Vec<LineBox>, f32) {
    let measuring = width >= MEASURING;
    let toks = tokenize(ctx, items);
    let fonts: Vec<FontSpec> = items.iter().map(|it| ctx.font(it.owner)).collect();
    // Inline-blocks are laid out on their own first (shrink-to-fit unless
    // they have a width), then placed on the line like an image.
    let blocks: Vec<Option<super::LayoutBox>> = items
        .iter()
        .map(|it| {
            let ItemKind::InlineBlock(b) = &it.kind else {
                return None;
            };
            if measuring {
                return None;
            }
            let st = ctx.style(it.owner);
            let avail = width;
            let forced = if ctx.is_image(b.node)
                || st.display == crate::style::Display::Table
                || st.width.resolve_size(avail).is_some()
            {
                None
            } else {
                Some((
                    super::shrink_to_fit(ctx, b, avail, 1),
                    "shrink-to-fit: an inline-block with width auto is as wide as its content needs, up to the line".to_string(),
                ))
            };
            Some(super::layout_block(ctx, b, 0.0, avail, 0.0, 1, forced))
        })
        .collect();
    // Size inline images against the line width (their containing block).
    let replaced: Vec<Option<ReplacedBox>> = items
        .iter()
        .enumerate()
        .map(|(idx, it)| {
            if let Some(lb) = &blocks[idx] {
                let d = &lb.dims;
                let mb = d.margin_box();
                let bb = d.border_box();
                // Baseline: the last line box inside, else the bottom
                // margin edge.
                let below = match last_baseline(lb) {
                    Some(b)
                        if ctx.style(it.owner).overflow() == crate::style::Overflow::Visible =>
                    {
                        (mb.bottom() - b).max(0.0)
                    }
                    _ => 0.0,
                };
                return Some(ReplacedBox {
                    below,
                    outer_w: mb.width,
                    outer_h: mb.height,
                    margin: [d.margin.top, d.margin.right, d.margin.bottom, d.margin.left],
                    inset: [
                        d.content.y - bb.y,
                        bb.right() - d.content.right(),
                        bb.bottom() - d.content.bottom(),
                        d.content.x - bb.x,
                    ],
                    content_w: d.content.width,
                    content_h: d.content.height,
                });
            }
            if let (ItemKind::InlineBlock(b), true) = (&it.kind, measuring) {
                // Only its width matters.
                let st = ctx.style(it.owner);
                let (extras, margins) = super::horizontal_extras(st, 0.0);
                return Some(ReplacedBox {
                    below: 0.0,
                    outer_w: super::size::asked_width(ctx, b, true, 1) + extras + margins,
                    outer_h: 0.0,
                    margin: [0.0; 4],
                    inset: [0.0; 4],
                    content_w: 0.0,
                    content_h: 0.0,
                });
            }
            if !matches!(it.kind, ItemKind::Replaced) {
                return None;
            }
            // Percentages don't count towards the content's own width.
            let (around, width) = if measuring {
                (None, 0.0)
            } else {
                (Some(width), width)
            };
            let info = ctx.size_image(it.owner, around, None);
            let st = ctx.style(it.owner);
            let pad: [f32; 4] =
                std::array::from_fn(|i| st.padding[i].resolve_size(width).unwrap_or(0.0));
            let b = st.used_border();
            let margin: [f32; 4] =
                std::array::from_fn(|i| st.margin[i].resolve(width).unwrap_or(0.0));
            let inset: [f32; 4] = std::array::from_fn(|i| pad[i] + b[i]);
            let below = match &info.control {
                Some(c)
                    if c.lines.len() == 1
                        && c.rows.is_empty()
                        && c.kind != crate::forms::ControlType::TextArea =>
                {
                    let text_top = (info.height - c.line_height) / 2.0;
                    (info.height - text_top - c.baseline).max(0.0) + inset[2] + margin[2]
                }
                _ => 0.0,
            };
            Some(ReplacedBox {
                below,
                outer_w: info.width + inset[1] + inset[3] + margin[1] + margin[3],
                outer_h: info.height + inset[0] + inset[2] + margin[0] + margin[2],
                margin,
                inset,
                content_w: info.width,
                content_h: info.height,
            })
        })
        .collect();
    // Strut from the block container.
    let bst = ctx.style(block);
    let bfont = ctx.font(block);
    let bvm = ctx.measurer.metrics(&bfont);
    let blh = bst.line_height_px();
    let bhalf = (blh - (bvm.ascent + bvm.descent)) / 2.0;
    let (strut_a, strut_d) = (bvm.ascent + bhalf, bvm.descent + bhalf);

    // Floats beside the lines. Measurements of the content's own width
    // ignore them.
    let floated = |i: &InlineItem| matches!(i.kind, ItemKind::Float(_));
    let some = || {
        ctx.floats
            .borrow()
            .last()
            .is_some_and(|f| !f.boxes.is_empty())
    };
    let beside = (!measuring && (items.iter().any(floated) || some())).then(|| Beside {
        top: y,
        tops: Vec::new(),
        tall: 0.0,
        x,
        width,
        late: Vec::new(),
        strut: (strut_a, strut_d),
        block,
    });
    let mut indent = (0.0, 0.0);
    if bst.text_indent != crate::style::Size::Px(0.0) {
        let around = if measuring { 0.0 } else { width };
        let by = bst.text_indent.resolve(around).unwrap_or(0.0);
        indent = (by, if bst.rtl { 0.0 } else { by });
    }
    let br_edges: Vec<f32> = items
        .iter()
        .map(|it| edge_width(ctx, it, if measuring { 0.0 } else { width }))
        .collect();
    let within = |width: f32, beside: Option<Beside>| {
        let mut br = Breaker {
            ctx,
            items,
            fonts: &fonts,
            replaced: &replaced,
            edges: &br_edges,
            width,
            whole: width,
            bands: vec![(0.0, width)],
            indent,
            first_of_block,
            indents: bst.indents,
            beside,
            lines: Vec::new(),
            ends: Vec::new(),
            cut: None,
            cuts: Vec::new(),
            cur: Vec::new(),
            cur_w: 0.0,
        };
        br.break_lines(&toks);
        br
    };
    let plain = beside.is_none();
    let mut br = within(width, beside);
    let n = br.lines.len();
    if bst.text().balance && plain && !measuring && (2..=10).contains(&n) {
        // The narrowest that makes no more lines of it: they are all about
        // as long then.
        let (mut low, mut high) = (width / n as f32 * 0.5, width);
        while high - low > 1.0 {
            let w = (low + high) / 2.0;
            let b = within(w, None);
            if b.lines.len() > n || b.is_too_long() {
                low = w;
            } else {
                high = w;
                br = b;
            }
        }
        for b in &mut br.bands {
            b.1 += width - br.whole;
        }
    }
    let mut lines = std::mem::take(&mut br.lines);
    let ends = std::mem::take(&mut br.ends);
    let bands = std::mem::take(&mut br.bands);
    let cuts = std::mem::take(&mut br.cuts);
    let tops = br.beside.take().map(|b| b.tops);

    for pieces in &mut lines {
        // Trim trailing collapsible space (before any closing edges).
        if let Some(last) = pieces.iter_mut().rev().find(|p| p.text != EDGE) {
            let ws = ctx.style(items[last.item].owner).white_space;
            if ws.collapses_spaces() {
                let trimmed = last.text.trim_end_matches(' ').to_string();
                last.text = trimmed;
            }
        }
        pieces.retain(|p| !p.text.is_empty());
    }
    let plain = bst.bidi == Bidi::Plaintext;
    let sides = put_in_order(ctx, items, &mut lines, &ends, bst.rtl, plain);

    let quirks = ctx.quirks;
    let mut deco_cache: HashMap<NodeId, TextDecoration> = HashMap::new();
    let mut out = Vec::new();
    let mut top = y;
    for (li, (pieces, end)) in lines.into_iter().zip(ends).enumerate() {
        let rtl = sides[li];
        if let Some(t) = &tops {
            top = t[li];
        }
        let (band_off, band_w) = bands.get(li).copied().unwrap_or((0.0, width));
        let edge = x;
        let line_room = width;
        let (x, width) = (x + band_off, band_w);
        let hang = if measuring {
            0.0
        } else {
            hanging(ctx, items, &fonts, &pieces)
        };
        let ways = bst.text();
        let align = match (end, bst.text_align) {
            (LineEnd::Hard | LineEnd::Last, a) => ways.last.unwrap_or(match a {
                TextAlign::Justify => TextAlign::Start,
                TextAlign::JustifyAll => TextAlign::Justify,
                a => a,
            }),
            (_, TextAlign::JustifyAll) => TextAlign::Justify,
            (_, a) => a,
        };
        // Justified lines: what is left over goes into the spaces, or
        // between all letters.
        let (mut more, mut apart) = (0.0, 0.0);
        if align == TextAlign::Justify && ways.justify != Justify::None && !measuring {
            let is_text = |p: &&Piece| p.text != EDGE && p.text != OBJ && p.text != "\t";
            let texts = || pieces.iter().filter(is_text);
            let wide = |p: &Piece| match &replaced[p.item] {
                _ if p.text == "\t" => p.tab,
                Some(r) if p.text == OBJ => r.outer_w,
                _ if p.text == EDGE => br_edges[p.item],
                _ => ctx.measurer.width(&p.text, &fonts[p.item]),
            };
            let used: f32 = pieces.iter().map(wide).sum::<f32>() - hang;
            let left = (width - used).max(0.0);
            let count = |c: fn(char) -> bool| {
                texts()
                    .map(|p| p.text.chars().filter(|x| c(*x)).count())
                    .sum::<usize>()
            };
            if ways.justify == Justify::Letters {
                let n = count(|_| true);
                if n > 1 {
                    apart = left / (n - 1) as f32;
                }
            } else {
                let n = count(|c| matches!(c, ' ' | '\u{a0}'));
                if n > 0 {
                    more = left / n as f32;
                }
            }
        }
        let font_of = |p: &Piece| {
            let mut f = fonts[p.item];
            f.rtl = p.level % 2 == 1;
            f.word += more;
            f.letter += apart;
            f.tab = p.tab;
            f
        };

        let mut max_a = strut_a;
        let mut max_d = strut_d;
        // Each piece's width, glyph area and place, and its height above and
        // below its own baseline.
        let mut measured = Vec::new();
        // Heights of the pieces aligned to the line's top or bottom.
        let (mut top_h, mut bottom_h) = (0.0f32, 0.0f32);
        for p in &pieces {
            let font = font_of(p);
            let st = ctx.style(items[p.item].owner);
            let is_box = p.text == OBJ && replaced[p.item].is_some();
            let (w, vm, a, d) = if p.text == EDGE {
                let none = crate::text::VMetrics {
                    ascent: 0.0,
                    descent: 0.0,
                };
                // From right to left, an element begins at its right edge.
                let w = match &items[p.item].kind {
                    ItemKind::Edge { start, pad } if p.level % 2 == 1 => {
                        let (start, pad) = (!start, *pad);
                        let it = InlineItem {
                            kind: ItemKind::Edge { start, pad },
                            ..items[p.item].clone()
                        };
                        edge_width(ctx, &it, if measuring { 0.0 } else { width })
                    }
                    _ => br_edges[p.item],
                };
                (w, none, 0.0, 0.0)
            } else if let (Some(r), true) = (&replaced[p.item], is_box) {
                // The image's bottom margin edge sits on the baseline (a
                // control's text baseline does).
                let (a, d) = (r.outer_h - r.below, r.below);
                let vm = crate::text::VMetrics {
                    ascent: a,
                    descent: d,
                };
                (r.outer_w, vm, a, d)
            } else {
                let vm = ctx.measurer.metrics(&font);
                let half = (st.line_height_px() - (vm.ascent + vm.descent)) / 2.0;
                let w = ctx.measurer.width(&p.text, &font);
                (w, vm, vm.ascent + half, vm.descent + half)
            };
            let it = &items[p.item];
            let boxed = is_box.then_some((a, d));
            let (place, reach) = placement(ctx, &it.path, it.owner, block, boxed);
            // In quirks mode only text counts.
            if p.text != EDGE && !(is_box && quirks) {
                max_a = max_a.max(reach.0);
                max_d = max_d.max(reach.1);
            }
            match place {
                Place::Raised(r) if p.text != EDGE => {
                    max_a = max_a.max(a + r);
                    max_d = max_d.max(d - r);
                }
                Place::Raised(_) => {}
                Place::Top => top_h = top_h.max(a + d),
                Place::Bottom => bottom_h = bottom_h.max(a + d),
            }
            measured.push((w, vm, place, a, d));
        }
        max_d = max_d.max(top_h - max_a);
        max_a = max_a.max(bottom_h - max_d);
        let line_h = max_a + max_d;
        let line_baseline = top + max_a;
        let line_w: f32 = measured.iter().map(|m| m.0).sum();
        // Spaces at the end that there is no room for stick out.
        let hang = match end {
            LineEnd::Wrap | LineEnd::MidWord => hang,
            _ => hang.min((line_w - width).max(0.0)),
        };
        let line_w = line_w - hang;
        let offset = match align {
            // At the far end of a line millions of pixels wide, positions are
            // rounded to whole pixels and the width measured is wrong.
            _ if measuring => 0.0,
            // What is too long goes over the edge that lines end at.
            TextAlign::Start | TextAlign::Justify | TextAlign::JustifyAll | TextAlign::Right
                if rtl =>
            {
                width - line_w
            }
            TextAlign::End if rtl => 0.0f32.min(width - line_w),
            TextAlign::Left if rtl => 0.0f32.min(width - line_w),
            TextAlign::Center if rtl && line_w > width => width - line_w,
            TextAlign::Start | TextAlign::Left | TextAlign::Justify | TextAlign::JustifyAll => 0.0,
            TextAlign::Center => ((width - line_w) / 2.0).max(0.0),
            TextAlign::Right | TextAlign::End => (width - line_w).max(0.0),
        };
        let mut pen = x + offset - if rtl { hang } else { 0.0 };
        let mark = |p: &Piece| items[p.item].kind.is_nothing();
        // Marks alone don't make a line.
        let empty = !pieces.is_empty() && end != LineEnd::Hard && pieces.iter().all(mark);
        let mut fragments = Vec::new();
        // From where to where each of them takes room.
        let mut spans = Vec::new();
        for (p, (w, vm, place, a, d)) in pieces.iter().zip(measured) {
            let it = &items[p.item];
            let owner = it.owner;
            if let ItemKind::Mark { block } = it.kind {
                if measuring {
                } else if !block {
                    ctx.mark(StaticAt {
                        across: Put::at(if rtl { 1.0 } else { 0.0 }),
                        ..StaticAt::point(it.source, pen, top)
                    });
                } else {
                    let below = if fragments.is_empty() { 0.0 } else { line_h };
                    ctx.mark(StaticAt {
                        w: line_room,
                        across: Put::at(if rtl { 1.0 } else { 0.0 }),
                        ..StaticAt::point(it.source, edge, top + below)
                    });
                }
                continue;
            }
            // This piece's own baseline.
            let baseline = match place {
                Place::Raised(r) => line_baseline - r,
                Place::Top => top + a,
                Place::Bottom => top + line_h - d,
            };
            if p.text == EDGE {
                // Room for the element's margin or padding: an empty
                // fragment as tall as its text, so the inline box covers it.
                let evm = ctx.measurer.metrics(&fonts[p.item]);
                fragments.push(Fragment {
                    source: it.source,
                    owner,
                    inline_path: it.path.clone(),
                    rect: Rect::new(pen, baseline - evm.ascent, w, evm.ascent + evm.descent),
                    baseline,
                    text: String::new(),
                    font: fonts[p.item],
                    color: ctx.style(owner).color,
                    decoration: TextDecoration::default(),
                    order: p.order,
                    image_content: None,
                });
                spans.push((pen, pen + w));
                pen += w;
                continue;
            }
            if let (Some(r), true) = (&replaced[p.item], p.text == OBJ) {
                let border_box = Rect::new(
                    pen + r.margin[3],
                    baseline + r.below - r.margin[2] - (r.content_h + r.inset[0] + r.inset[2]),
                    r.content_w + r.inset[1] + r.inset[3],
                    r.content_h + r.inset[0] + r.inset[2],
                );
                let content = Rect::new(
                    border_box.x + r.inset[3],
                    border_box.y + r.inset[0],
                    r.content_w,
                    r.content_h,
                );
                let is_block = blocks[p.item].is_some();
                if let Some(lb) = &blocks[p.item] {
                    let mut placed = lb.clone();
                    let old = placed.dims.border_box();
                    placed.translate(border_box.x - old.x, border_box.y - old.y);
                    ctx.inline_blocks.borrow_mut().push(placed);
                }
                fragments.push(Fragment {
                    source: it.source,
                    owner,
                    inline_path: it.path.clone(),
                    rect: border_box,
                    baseline,
                    text: String::new(),
                    font: fonts[p.item],
                    color: ctx.style(owner).color,
                    decoration: TextDecoration::default(),
                    order: p.order,
                    // An inline-block paints itself (its box is a child of
                    // the block holding the line).
                    image_content: (!is_block).then_some(content),
                });
                spans.push((pen, pen + w));
                pen += w;
                continue;
            }
            let decoration = *deco_cache.entry(owner).or_insert_with(|| {
                std::iter::successors(Some(owner), |n| ctx.doc.flat_parent(*n))
                    .filter_map(|n| ctx.styles.get(n))
                    .fold(TextDecoration::default(), |acc, s| {
                        acc.union(s.text_decoration)
                    })
            });
            fragments.push(Fragment {
                source: it.source,
                owner,
                inline_path: it.path.clone(),
                rect: Rect::new(pen, baseline - vm.ascent, w, vm.ascent + vm.descent),
                baseline,
                text: p.text.clone(),
                font: font_of(p),
                color: ctx.style(owner).color,
                decoration,
                order: p.order,
                image_content: None,
            });
            spans.push((pen, pen + w));
            pen += w;
        }
        if empty {
            continue;
        }
        if apart != 0.0 {
            // There is nothing after the last letter to keep away from it.
            let text = |f: &(&mut Fragment, &mut (f32, f32))| !f.0.text.is_empty();
            if let Some((f, span)) = fragments.iter_mut().zip(&mut spans).rev().find(text) {
                f.rect.width -= apart;
                span.1 -= apart;
            }
        }
        let mut inline_boxes =
            boxes_of(
                ctx,
                &fragments,
                &spans,
                block,
                width,
                |place, a, d| match place {
                    Place::Raised(r) => line_baseline - r,
                    Place::Top => top + a,
                    Place::Bottom => top + line_h - d,
                },
            );
        if bst.ellipsis && bst.overflow() != crate::style::Overflow::Visible && line_w > width + 0.5
        {
            if rtl {
                cut_at_left(ctx, &mut fragments, x, false);
            } else {
                cut_with_ellipsis(ctx, &mut fragments, x + width, false);
            }
            cut_boxes(&fragments, &mut inline_boxes);
        }
        out.push(LineBox {
            rect: Rect::new(
                x,
                top,
                if measuring { line_w + band_off } else { width },
                line_h,
            ),
            baseline: line_baseline,
            fragments,
            inline_boxes,
            end,
            cut: cuts[li],
        });
        top += line_h;
    }
    (out, top - y)
}

/// A line was cut off: so are the elements on it.
fn cut_boxes(fragments: &[Fragment], boxes: &mut Vec<InlineBox>) {
    boxes.retain_mut(|b| {
        let mine = fragments.iter().filter(|f| f.inline_path.contains(&b.node));
        let ends = |(a, z): (f32, f32), f: &Fragment| (a.min(f.rect.x), z.max(f.rect.right()));
        let (from, to) = mine.fold((f32::MAX, f32::MIN), ends);
        let (from, to) = (from.min(b.rect.right()), to.min(b.rect.right()));
        (b.rect.x, b.rect.width) = (from.max(b.rect.x), (to - from.max(b.rect.x)).max(0.0));
        from <= to
    });
}

/// The border box of each inline element with something among `fragments`.
/// How high it is depends on its own font alone, not on what is in it.
/// `baseline` tells where a place with something this high above and below
/// it is.
fn boxes_of(
    ctx: &Ctx,
    fragments: &[Fragment],
    spans: &[(f32, f32)],
    block: NodeId,
    width: f32,
    baseline: impl Fn(Place, f32, f32) -> f32,
) -> Vec<InlineBox> {
    let mut boxes: Vec<InlineBox> = Vec::new();
    for (f, &(from, to)) in fragments.iter().zip(spans) {
        for (i, &n) in f.inline_path.iter().enumerate() {
            let mut r = f.rect;
            if f.image_content.is_some() && n == f.owner {
                boxes.push(InlineBox { node: n, rect: r });
                continue;
            }
            (r.x, r.width) = (from, to - from);
            if let Some(b) = boxes.iter_mut().find(|b| b.node == n) {
                let right = b.rect.right().max(r.right());
                b.rect.x = b.rect.x.min(r.x);
                b.rect.width = right - b.rect.x;
                continue;
            }
            let st = ctx.style(n);
            let vm = ctx.measurer.metrics(&ctx.font(n));
            let half = (st.line_height_px() - (vm.ascent + vm.descent)) / 2.0;
            let (place, _) = placement(ctx, &f.inline_path[..=i], n, block, None);
            let y = baseline(place, vm.ascent + half, vm.descent + half) - vm.ascent;
            let edges = st.used_border();
            let edge = |i: usize| st.padding[i].resolve_size(width).unwrap_or(0.0) + edges[i];
            r.y = y - edge(0);
            r.height = vm.ascent + vm.descent + edge(0) + edge(2);
            boxes.push(InlineBox { node: n, rect: r });
        }
    }
    boxes
}

/// `-webkit-line-clamp`: if there are more than `most` lines, end the last
/// of them with `…` and tell where it ends.
pub(crate) fn clamp(
    ctx: &Ctx,
    kids: &mut super::Kids,
    lines: &mut [LineBox],
    most: usize,
) -> Option<f32> {
    let mut left = most;
    match count(kids, lines, most + 1) > most {
        true => clamp_in(ctx, kids, lines, &mut left),
        false => None,
    }
}

/// Whether the lines of a box count for the block it is in.
fn is_plain(k: &super::LayoutBox) -> bool {
    k.layer == super::Layer::Normal && k.kind != super::BoxKind::Button && !k.fit.apart
}

/// How many lines there are, but no more than `enough`.
fn count(kids: &super::Kids, lines: &[LineBox], enough: usize) -> usize {
    let mut n = lines.len();
    if n > 0 {
        // The boxes beside lines are on them.
        return n;
    }
    for k in kids.kids().iter().filter(|k| is_plain(k.arc())) {
        n += count(&k.arc().children, &k.arc().lines, enough - n);
        if n >= enough {
            break;
        }
    }
    n
}

fn clamp_in(
    ctx: &Ctx,
    kids: &mut super::Kids,
    lines: &mut [LineBox],
    left: &mut usize,
) -> Option<f32> {
    if !lines.is_empty() {
        if lines.len() < *left {
            *left -= lines.len();
            return None;
        }
        let l = &mut lines[*left - 1];
        let first = l.fragments.iter().min_by_key(|f| f.order);
        if first.is_some_and(|f| f.font.rtl) {
            cut_at_left(ctx, &mut l.fragments, l.rect.x, true);
        } else {
            cut_with_ellipsis(ctx, &mut l.fragments, l.rect.right(), true);
        }
        cut_boxes(&l.fragments, &mut l.inline_boxes);
        return Some(l.rect.bottom());
    }
    for i in 0..kids.len() {
        let k = kids.kids()[i].arc();
        if !is_plain(k) {
            continue;
        }
        let n = count(&k.children, &k.lines, *left);
        if n < *left {
            *left -= n;
            continue;
        }
        let k = kids.edit(i);
        let y = clamp_in(ctx, &mut k.children, &mut k.lines, left);
        kids.done(i);
        return y;
    }
    None
}

/// `text-overflow: ellipsis`: end the line with `…` before `edge`, leaving
/// out what doesn't fit, or only if something doesn't.
fn cut_with_ellipsis(ctx: &Ctx, fragments: &mut Vec<Fragment>, edge: f32, always: bool) {
    let over = fragments.iter().position(|f| f.rect.right() > edge + 0.5);
    let Some(i) = over.or(fragments.len().checked_sub(1).filter(|_| always)) else {
        return;
    };
    // The piece that crosses the edge, or one before it when `…` alone
    // doesn't fit there.
    for i in (0..=i).rev() {
        let f = &fragments[i];
        if f.image_content.is_some() || (f.text.is_empty() && i > 0) {
            continue;
        }
        let room = edge - f.rect.x;
        let fits = |t: &str| ctx.measurer.width(t, &f.font) <= room;
        let ends = f.text.char_indices().map(|(n, _)| n).chain([f.text.len()]);
        let ends = ends.collect::<Vec<_>>();
        let kept = ends
            .partition_point(|&n| fits(&format!("{}…", f.text[..n].trim_end())))
            .checked_sub(1);
        if let Some(k) = kept.or((i == 0).then_some(0)) {
            let end = ends.get(k).copied().unwrap_or(0);
            let text = format!("{}…", f.text[..end].trim_end());
            let w = ctx.measurer.width(&text, &f.font);
            let f = &mut fragments[i];
            f.rect.width = w;
            f.text = text;
            fragments.truncate(i + 1);
            return;
        }
    }
}

/// The same for a line that is read from right to left.
fn cut_at_left(ctx: &Ctx, fragments: &mut Vec<Fragment>, edge: f32, always: bool) {
    let over = fragments.iter().rposition(|f| f.rect.x < edge - 0.5);
    let Some(i) = over.or((always && !fragments.is_empty()).then_some(0)) else {
        return;
    };
    for i in i..fragments.len() {
        let f = &fragments[i];
        if f.image_content.is_some() || (f.text.is_empty() && i + 1 < fragments.len()) {
            continue;
        }
        let right = f.rect.right();
        let font = FontSpec {
            rtl: true,
            ..f.font
        };
        let with_dots = |n: usize| match f.font.rtl {
            true => format!("{}…", f.text[..n].trim_end()),
            // Of a word from the other direction, the end is cut.
            false => format!("…{}", f.text[f.text.len() - n..].trim_start()),
        };
        let ends = f.text.char_indices().map(|(n, _)| n).chain([f.text.len()]);
        let ends = ends.filter(|n| f.font.rtl || f.text.is_char_boundary(f.text.len() - n));
        let ends: Vec<usize> = ends.collect();
        let fits = |n: usize| ctx.measurer.width(&with_dots(n), &font) <= right - edge;
        let kept = ends.partition_point(|n| fits(*n)).checked_sub(1);
        if let Some(k) = kept.or((i + 1 == fragments.len()).then_some(0)) {
            let text = with_dots(ends.get(k).copied().unwrap_or(0));
            let font = f.font;
            let w = ctx.measurer.width(&text, &font);
            let f = &mut fragments[i];
            f.rect = Rect::new(right - w, f.rect.y, w, f.rect.height);
            f.text = text;
            fragments.drain(..i);
            return;
        }
    }
}

/// The baseline of the last line box inside `lb` (absolute y).
pub(crate) fn last_baseline(lb: &super::LayoutBox) -> Option<f32> {
    for k in lb.children.kids().iter().rev() {
        if k.arc().layer == super::Layer::Normal {
            if let Some(b) = last_baseline(k.arc()) {
                return Some(b + k.by().1);
            }
        }
    }
    lb.lines.last().map(|l| l.baseline)
}
