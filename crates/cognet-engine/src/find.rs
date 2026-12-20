//! Find in page: search the text that layout placed in line boxes, and
//! return where each match is drawn. Because matches are taken from the
//! layout tree, text hidden with `display: none` is never found, and the
//! rectangles line up with what is painted; after a resize or an image
//! load the caller searches the new layout again.
//!
//! Matching is case-insensitive. A match may run across the fragments of a
//! line (bold text inside a sentence, a link) and across a line wrap inside
//! one block; it never spans two blocks. Alt text of images that failed to
//! load and list markers are not searched.

use crate::dom::NodeId;
use crate::layout::{LayoutTree, Rect};
use crate::text::TextMeasurer;
use crate::textmap::TextMap;

/// One match: the rectangles that cover it (one per fragment piece, so a
/// match across a line wrap has two) and the element that holds its start.
#[derive(Clone, Debug, PartialEq)]
pub struct TextMatch {
    pub rects: Vec<Rect>,
    pub node: NodeId,
}

impl TextMatch {
    /// The smallest rectangle around the whole match.
    pub fn bounds(&self) -> Rect {
        let mut r = self.rects[0];
        for o in &self.rects[1..] {
            r = r.union(o);
        }
        r
    }
}

/// Lower-case one char for comparison; keeps a 1:1 char mapping so match
/// offsets map straight back to the text.
fn fold(c: char) -> char {
    let mut l = c.to_lowercase();
    match (l.next(), l.next()) {
        (Some(a), None) => a,
        _ => c,
    }
}

/// Find every case-insensitive occurrence of `query` in the page text, in
/// document order. Whitespace in the query matches one or more spaces or
/// line breaks.
pub fn find_text(layout: &LayoutTree, measurer: &dyn TextMeasurer, query: &str) -> Vec<TextMatch> {
    let needle: Vec<char> = query
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .map(fold)
        .collect();
    if needle.is_empty() {
        return Vec::new();
    }
    let map = TextMap::build(layout);
    let mut out = Vec::new();
    for (ri, run) in map.runs.iter().enumerate() {
        let chars: Vec<char> = run.chars.iter().map(|&c| fold(c)).collect();
        let n = chars.len();
        let mut i = 0;
        while i < n {
            let mut j = i;
            let mut k = 0;
            while k < needle.len() && j < n {
                if needle[k] == ' ' {
                    if !chars[j].is_whitespace() {
                        break;
                    }
                    while j < n && chars[j].is_whitespace() {
                        j += 1;
                    }
                    k += 1;
                } else if chars[j] == needle[k] {
                    j += 1;
                    k += 1;
                } else {
                    break;
                }
            }
            if k == needle.len() {
                let rects = map.run_rects(ri, i, j, measurer);
                if let (false, Some(node)) = (rects.is_empty(), map.owner_at(ri, i)) {
                    out.push(TextMatch { rects, node });
                }
                i = j.max(i + 1);
            } else {
                i += 1;
            }
        }
    }
    out
}
