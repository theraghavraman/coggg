//! Cutting a page laid out for paper into sheets (3.8).
//!
//! The page is laid out once, at the width of the paper less its margins,
//! with `@media print`. Then it is cut where a sheet is full: not through a
//! line of text, a picture or a box that says `break-inside: avoid`, and
//! leaving at least `orphans` lines of a paragraph before the cut and
//! `widows` after it. `break-before` and `break-after` (and their
//! `page-break-` names) start a new sheet. Something taller than a sheet is
//! cut where the sheet ends. A table cut in two gets its head (`<thead>`)
//! again at the top of the next sheet.

use crate::dom::{Document, NodeId};
use crate::layout::{BoxKind, LayoutBox, LayoutTree};
use crate::style::{Display, Styles};

/// A sheet's part of the page.
#[derive(Clone, Debug, PartialEq)]
pub struct Sheet {
    /// Top and bottom, in CSS px of the page.
    pub top: f32,
    pub bottom: f32,
    /// The head of a table that goes on from the sheet before: its node
    /// and where it is on the page, top and bottom. It is drawn again at
    /// the top of this sheet, and the rest comes below it.
    pub head: Option<(NodeId, f32, f32)>,
}

/// Where the page is cut: the top and bottom of each sheet's part, in CSS
/// px of the page.
pub fn cut(layout: &LayoutTree, styles: &Styles, sheet: f32) -> Vec<(f32, f32)> {
    sheets(None, layout, styles, sheet)
        .into_iter()
        .map(|s| (s.top, s.bottom))
        .collect()
}

/// The sheets of a page. With its document, the heads of tables are
/// repeated.
pub fn sheets(
    doc: Option<&Document>,
    layout: &LayoutTree,
    styles: &Styles,
    sheet: f32,
) -> Vec<Sheet> {
    let height = layout.height.max(1.0);
    let whole = |top, bottom| Sheet {
        top,
        bottom,
        head: None,
    };
    if sheet < 8.0 {
        return vec![whole(0.0, height)];
    }
    let mut marks = Marks {
        doc,
        ..Marks::default()
    };
    if let Some(root) = &layout.root {
        marks.read(root, styles, sheet, None);
    }
    marks.forced.sort_by(f32::total_cmp);
    marks.forced.dedup_by(|a, b| (*a - *b).abs() < 0.5);
    let mut out: Vec<Sheet> = Vec::new();
    let mut top = 0.0f32;
    while top < height - 0.5 && out.len() < 10_000 {
        // A table that began above and goes on: its head comes first, if
        // it leaves room.
        let head = marks
            .heads
            .iter()
            .find(|h| h.2 <= top + 0.5 && h.3 > top + 0.5 && h.2 - h.1 < sheet / 3.0)
            .map(|h| (h.0, h.1, h.2));
        let room = head.map_or(0.0, |h| h.2 - h.1);
        let limit = top + sheet - room;
        let forced = marks
            .forced
            .iter()
            .copied()
            .find(|&f| f > top + 0.5 && f < limit - 0.5);
        let mut end = match forced {
            Some(f) => f,
            None if limit >= height => height,
            None => marks.fit(top, limit),
        };
        if end <= top + 0.5 {
            end = limit.min(height);
        }
        out.push(Sheet {
            top,
            bottom: end,
            head,
        });
        top = end;
    }
    if out.is_empty() {
        out.push(whole(0.0, height));
    }
    out
}

/// The lines of a paragraph, top and bottom, its orphans and its widows.
type Paragraph = (Vec<(f32, f32)>, usize, usize);

#[derive(Default)]
struct Marks<'a> {
    doc: Option<&'a Document>,
    /// Heads of tables: the head's node, its top and bottom, and the
    /// bottom of its table.
    heads: Vec<(NodeId, f32, f32, f32)>,
    /// What may not be cut through: lines, pictures, boxes that avoid it.
    whole: Vec<(f32, f32)>,
    /// The lines of each paragraph, top and bottom, with its orphans and
    /// widows.
    paragraphs: Vec<Paragraph>,
    /// Where a new sheet must start.
    forced: Vec<f32>,
    /// Where a cut should rather not be (`break-before: avoid` and the
    /// like): the cut moves above.
    avoid: Vec<f32>,
}

impl Marks<'_> {
    /// `table`: the bottom of the table `b` is in.
    fn read(&mut self, b: &LayoutBox, styles: &Styles, sheet: f32, table: Option<f32>) {
        let bb = b.dims.border_box();
        let style = b.node.and_then(|n| styles.get(n));
        let table = match style.map(|s| s.display) {
            Some(Display::Table) => Some(bb.bottom()),
            _ => table,
        };
        if let (BoxKind::TableRow, Some(doc), Some(node), Some(end)) =
            (b.kind, self.doc, b.node, table)
        {
            let group = doc.parent(node).filter(|g| {
                styles
                    .get(*g)
                    .is_some_and(|s| s.display == Display::TableHeaderGroup)
            });
            if let Some(g) = group {
                match self.heads.iter_mut().find(|h| h.0 == g) {
                    Some(h) => h.2 = h.2.max(bb.bottom()),
                    None => self.heads.push((g, bb.y, bb.bottom(), end)),
                }
            }
        }
        if let Some(v) = style.and_then(|s| s.visual.as_ref()) {
            if v.breaks.before && bb.y > 0.5 {
                self.forced.push(bb.y);
            }
            if v.breaks.after {
                self.forced.push(bb.bottom());
            }
            if v.breaks.avoid_inside && bb.height <= sheet {
                self.whole.push((bb.y, bb.bottom()));
            }
            if v.breaks.avoid_before {
                self.avoid.push(bb.y);
            }
            if v.breaks.avoid_after {
                self.avoid.push(bb.bottom());
            }
        }
        // A row of a table, or a button, stays together when it can.
        let one = matches!(b.kind, BoxKind::TableRow | BoxKind::Button);
        if one && bb.height <= sheet {
            self.whole.push((bb.y, bb.bottom()));
        }
        if !b.lines.is_empty() {
            let lines: Vec<(f32, f32)> = b
                .lines
                .iter()
                .map(|l| (l.rect.y, l.rect.bottom()))
                .collect();
            for &l in &lines {
                self.whole.push(l);
            }
            let (o, w) = style.map_or((2, 2), |s| (s.orphans as usize, s.widows as usize));
            self.paragraphs.push((lines, o.max(1), w.max(1)));
        }
        for c in &b.children {
            self.read(c, styles, sheet, table);
        }
    }

    /// The lowest place above `limit` (and below `top`) to cut at.
    fn fit(&self, top: f32, limit: f32) -> f32 {
        let mut cut = limit;
        for _ in 0..64 {
            let before = cut;
            for &(a, b) in &self.whole {
                if a > top + 0.5 && a < cut - 0.01 && b > cut + 0.01 {
                    cut = a;
                }
            }
            for (lines, orphans, widows) in &self.paragraphs {
                let above = lines.iter().filter(|l| l.1 <= cut + 0.01).count();
                let below = lines.len() - above;
                if above == 0 || below == 0 {
                    continue;
                }
                let first = lines[0].0;
                if above < *orphans && first > top + 0.5 {
                    // Too few lines of it would stay: all of it goes on.
                    cut = cut.min(first);
                } else if below < *widows {
                    // Too few would go on: more of it does.
                    let keep = lines.len().saturating_sub(*widows);
                    if keep >= *orphans && lines[keep].0 > top + 0.5 {
                        cut = cut.min(lines[keep].0);
                    } else if first > top + 0.5 {
                        cut = cut.min(first);
                    }
                }
            }
            for &a in &self.avoid {
                if (a - cut).abs() < 0.5 {
                    // Rather a little above.
                    if let Some(&(l, _)) = self
                        .whole
                        .iter()
                        .filter(|w| w.1 <= cut + 0.01 && w.0 > top + 0.5)
                        .max_by(|x, y| x.0.total_cmp(&y.0))
                    {
                        cut = l;
                    }
                }
            }
            if cut == before {
                break;
            }
        }
        if cut <= top + 0.5 {
            limit
        } else {
            cut
        }
    }
}

#[cfg(test)]
mod tests {
    use super::cut;
    use crate::layout::LayoutTree;
    use crate::text::FixedMeasurer;
    use crate::StyledDocument;

    fn layout(html: &str) -> (LayoutTree, std::sync::Arc<crate::style::Styles>) {
        let s = StyledDocument::from_html(html);
        let r = crate::css::for_paper(|| s.render(400.0, &FixedMeasurer));
        ((*r.layout).clone(), r.styles)
    }

    #[test]
    fn sheets_are_cut_between_lines() {
        let (l, s) = layout(
            "<body style='margin:0;font-size:10px;line-height:20px'>\
             <p style='margin:0'>a<br>b<br>c<br>d<br>e<br>f<br>g<br>h<br>i<br>j</p>",
        );
        // 10 lines of 20 px on sheets of 50: two lines each, never a half.
        let cuts = cut(&l, &s, 50.0);
        assert!(cuts.len() >= 5, "{cuts:?}");
        for (a, b) in &cuts {
            assert_eq!(a % 20.0, 0.0, "{cuts:?}");
            assert!(
                b - a <= 50.0 && (b % 20.0 == 0.0 || *b == l.height),
                "{cuts:?}"
            );
        }
    }

    #[test]
    fn a_break_before_starts_a_sheet() {
        let (l, s) = layout(
            "<body style='margin:0'><div style='height:30px'></div>\
             <div style='height:30px;break-before:page'></div>\
             <div style='height:30px;page-break-before:always'></div>",
        );
        assert_eq!(
            cut(&l, &s, 1000.0),
            vec![(0.0, 30.0), (30.0, 60.0), (60.0, 90.0)]
        );
    }

    #[test]
    fn print_styles_apply() {
        let s = StyledDocument::from_html(
            "<style>@media print { p { display: none } } @media screen { b { display: none } }</style><p>a</p><b>b</b>",
        );
        let screen = s.render(400.0, &FixedMeasurer);
        let paper = crate::css::for_paper(|| s.render(400.0, &FixedMeasurer));
        let texts = |r: &crate::Rendering| {
            r.display
                .items
                .iter()
                .filter_map(|i| match &i.paint {
                    crate::display::Paint::Text { text, .. } => Some(text.clone()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("")
        };
        assert_eq!(texts(&screen), "a");
        assert_eq!(texts(&paper), "b");
    }

    #[test]
    fn the_head_of_a_table_comes_again_on_the_next_sheet() {
        let rows: String = (0..20).map(|i| format!("<tr><td>{i}</td></tr>")).collect();
        let s = StyledDocument::from_html(&format!(
            "<body style='margin:0;font-size:10px;line-height:20px'><table style='border-spacing:0'>\
             <thead><tr><th>head</th></tr></thead><tbody>{rows}</tbody></table>"
        ));
        let r = crate::css::for_paper(|| s.render(400.0, &FixedMeasurer));
        let sheets = super::sheets(Some(&s.doc), &r.layout, &r.styles, 100.0);
        assert!(sheets.len() >= 4, "{sheets:?}");
        assert_eq!(sheets[0].head, None);
        for sh in &sheets[1..] {
            let (_, top, bottom) = sh.head.expect("a head");
            // The head takes room: less of the table fits.
            assert!(
                sh.bottom - sh.top <= 100.0 - (bottom - top) + 0.5,
                "{sheets:?}"
            );
        }
    }
}
