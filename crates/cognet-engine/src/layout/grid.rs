//! Grid layout (a working subset of CSS Grid): column tracks from
//! `grid-template-columns` (lengths, percentages, `fr`, `auto`,
//! `minmax()`, `repeat()` including `auto-fill` and `auto-fit`), items
//! placed in source order row by row, `grid-column: span N` and
//! `a / b` (including `1 / -1`), `row-gap` and `column-gap`. Rows are as
//! tall as their tallest item and items stretch to the row's height.
//! Not supported: row templates, named areas and lines, explicit rows,
//! dense packing, and alignment other than stretch.

use super::{flex, layout_block, BuildChild, Ctx, Layer, LayoutBox};
use crate::style::{format_px as px, Size};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Track {
    Px(f32),
    Fr(f32),
    /// `auto`: as wide as its widest item's max-content, sharing leftover
    /// space like 1fr when there is room.
    Auto,
    /// `minmax(min, max)` with a length min and an fr or length max.
    MinMax(f32, Max),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Max {
    Px(f32),
    Fr(f32),
}

fn split_top(s: &str, sep: char) -> Vec<String> {
    let mut out = Vec::new();
    let mut depth = 0;
    let mut cur = String::new();
    for c in s.chars() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        if depth == 0 && (c == sep || (sep == ' ' && c.is_whitespace())) {
            if !cur.trim().is_empty() {
                out.push(cur.trim().to_string());
            }
            cur.clear();
        } else {
            cur.push(c);
        }
    }
    if !cur.trim().is_empty() {
        out.push(cur.trim().to_string());
    }
    out
}

fn length(t: &str, width: f32) -> Option<f32> {
    let t = t.trim();
    if let Some(p) = t.strip_suffix('%') {
        return p.parse::<f32>().ok().map(|p| p / 100.0 * width);
    }
    match crate::css::values::parse_length(t)? {
        crate::css::values::Length::Px(v) => Some(v),
        crate::css::values::Length::Em(e) | crate::css::values::Length::Rem(e) => Some(e * 16.0),
        crate::css::values::Length::Percent(p) => Some(p / 100.0 * width),
        crate::css::values::Length::Calc(p, n) => Some(p / 100.0 * width + n),
    }
}

fn track(t: &str, width: f32) -> Option<Track> {
    let t = t.trim().to_ascii_lowercase();
    if let Some(fr) = t.strip_suffix("fr") {
        return fr.parse().ok().map(Track::Fr);
    }
    if t == "auto" || t == "min-content" || t == "max-content" {
        return Some(Track::Auto);
    }
    if let Some(inner) = t.strip_prefix("minmax(").and_then(|r| r.strip_suffix(')')) {
        let parts = split_top(inner, ',');
        if parts.len() != 2 {
            return None;
        }
        let min = if parts[0] == "auto" || parts[0].ends_with("content") {
            0.0
        } else {
            length(&parts[0], width)?
        };
        let max = match track(&parts[1], width)? {
            Track::Fr(f) => Max::Fr(f),
            Track::Px(p) => Max::Px(p),
            Track::Auto => Max::Fr(1.0),
            Track::MinMax(..) => return None,
        };
        return Some(Track::MinMax(min, max));
    }
    if let Some(inner) = t
        .strip_prefix("fit-content(")
        .and_then(|r| r.strip_suffix(')'))
    {
        return length(inner, width).map(|p| Track::MinMax(0.0, Max::Px(p)));
    }
    length(&t, width).map(Track::Px)
}

/// The smallest size a track can take (for `auto-fill` counting).
fn min_size(t: Track) -> f32 {
    match t {
        Track::Px(p) => p,
        Track::MinMax(m, _) => m,
        _ => 0.0,
    }
}

/// Parse `grid-template-columns` for a container `width` wide.
fn columns(template: &str, width: f32, gap: f32) -> Option<Vec<Track>> {
    let t = template.trim();
    if t.is_empty() || t == "none" {
        return None;
    }
    let mut out = Vec::new();
    for part in split_top(t, ' ') {
        // Line names: `[main-start]`.
        if part.starts_with('[') {
            continue;
        }
        let lower = part.to_ascii_lowercase();
        if let Some(inner) = lower
            .strip_prefix("repeat(")
            .and_then(|r| r.strip_suffix(')'))
        {
            let args = split_top(inner, ',');
            if args.len() != 2 {
                return None;
            }
            let tracks: Vec<Track> = split_top(&args[1], ' ')
                .iter()
                .filter(|x| !x.starts_with('['))
                .map(|x| track(x, width))
                .collect::<Option<_>>()?;
            if tracks.is_empty() {
                return None;
            }
            let n = match args[0].trim() {
                "auto-fill" | "auto-fit" => {
                    let one: f32 = tracks.iter().map(|t| min_size(*t)).sum::<f32>()
                        + gap * (tracks.len() as f32 - 1.0);
                    if one <= 0.0 {
                        1
                    } else {
                        (((width + gap) / (one + gap)).floor() as usize).max(1)
                    }
                }
                k => k.parse::<usize>().ok().filter(|&k| k > 0 && k < 1000)?,
            };
            for _ in 0..n {
                out.extend_from_slice(&tracks);
            }
        } else {
            out.push(track(&part, width)?);
        }
    }
    (!out.is_empty()).then_some(out)
}

/// Where an item goes: an explicit start column (0-based) and a span.
fn placement(gc: &str, ncols: usize) -> (Option<usize>, usize) {
    let gc = gc.trim().to_ascii_lowercase();
    if gc == "auto" || gc.is_empty() {
        return (None, 1);
    }
    let (a, b) = match gc.split_once('/') {
        Some((a, b)) => (a.trim().to_string(), Some(b.trim().to_string())),
        None => (gc.clone(), None),
    };
    let span_of = |s: &str| {
        s.strip_prefix("span")
            .and_then(|n| n.trim().parse::<usize>().ok())
            .filter(|&n| n > 0)
    };
    let line = |s: &str| -> Option<i32> { s.parse::<i32>().ok().filter(|&n| n != 0) };
    // A line number counted from the end: -1 is the last line.
    let to_index = |n: i32| -> usize {
        if n > 0 {
            (n - 1) as usize
        } else {
            (ncols as i32 + 1 + n).max(0) as usize
        }
    };
    if let Some(n) = span_of(&a) {
        return (None, n.min(ncols));
    }
    let start = line(&a).map(to_index);
    let span = match (&b, start) {
        (Some(b), Some(s)) => match span_of(b) {
            Some(n) => n,
            None => line(b)
                .map(to_index)
                .map_or(1, |e| e.saturating_sub(s).max(1)),
        },
        _ => 1,
    };
    (start, span.min(ncols).max(1))
}

pub(crate) struct GridOutput {
    pub children: Vec<LayoutBox>,
    pub content_height: f32,
    pub notes: Vec<String>,
}

pub(crate) fn layout_grid(
    ctx: &Ctx,
    b: &super::BuildBlock,
    x: f32,
    y: f32,
    width: f32,
    depth: usize,
) -> GridOutput {
    let st = ctx.style(b.node);
    let col_gap = st.column_gap;
    let row_gap = st.row_gap;
    let mut notes = Vec::new();
    let tracks = columns(&st.grid_template_columns, width, col_gap).unwrap_or_else(|| {
        if st.grid_template_columns != "none" {
            notes.push(format!(
                "grid-template-columns: {} is not understood; one column is used",
                st.grid_template_columns
            ));
        }
        vec![Track::Fr(1.0)]
    });
    let n = tracks.len();

    // Items in order (text runs become anonymous items).
    let items: Vec<&BuildChild> = b
        .children
        .iter()
        .filter(|c| match c {
            BuildChild::Block(cb) => {
                let s = ctx.style(cb.node);
                !s.is_out_of_flow()
            }
            BuildChild::Inline(_) => true,
        })
        .collect();

    // Auto tracks: the widest max-content of the single-column items in them
    // (worked out after placement below, so place first).
    let mut placed: Vec<(usize, usize, usize)> = Vec::new(); // (row, col, span)
    let (mut row, mut col) = (0usize, 0usize);
    for it in &items {
        let gc = match it {
            BuildChild::Block(cb) => ctx.style(cb.node).grid_column.clone(),
            BuildChild::Inline(_) => "auto".into(),
        };
        let (start, span) = placement(&gc, n);
        match start {
            Some(s) => {
                let s = s.min(n - 1);
                if s < col {
                    row += 1;
                }
                col = s;
            }
            None => {
                if col + span > n {
                    row += 1;
                    col = 0;
                }
            }
        }
        let span = span.min(n - col);
        placed.push((row, col, span));
        col += span;
        if col >= n {
            row += 1;
            col = 0;
        }
    }

    let max_content = |it: &BuildChild| -> f32 {
        match it {
            BuildChild::Block(cb) => {
                let (ex, mg) = super::horizontal_extras(ctx.style(cb.node), width);
                flex::max_content_width(ctx, cb, depth + 1) + ex + mg
            }
            BuildChild::Inline(inl) => flex::inline_max_width(ctx, inl, b.node),
        }
    };

    // Track sizes: fixed first, then auto tracks at their content, then
    // the fr tracks share what's left (never below their minimum).
    let gaps = col_gap * (n as f32 - 1.0);
    let mut sizes: Vec<f32> = vec![0.0; n];
    let mut fr_total = 0.0;
    for (i, t) in tracks.iter().enumerate() {
        match *t {
            Track::Px(p) => sizes[i] = p,
            Track::MinMax(m, Max::Px(p)) => sizes[i] = p.max(m),
            Track::Auto => {
                let w = items
                    .iter()
                    .zip(&placed)
                    .filter(|(_, (_, c, s))| *c == i && *s == 1)
                    .map(|(it, _)| max_content(it))
                    .fold(0.0, f32::max);
                sizes[i] = w;
            }
            Track::Fr(f) | Track::MinMax(_, Max::Fr(f)) => fr_total += f,
        }
    }
    let used: f32 = sizes.iter().sum();
    let mut free = (width - gaps - used).max(0.0);
    // Auto tracks shrink when the content doesn't fit.
    if used + gaps > width {
        let autos: f32 = tracks
            .iter()
            .zip(&sizes)
            .filter(|(t, _)| **t == Track::Auto)
            .map(|(_, s)| *s)
            .sum();
        let over = used + gaps - width;
        if autos > 0.0 {
            for (t, s) in tracks.iter().zip(sizes.iter_mut()) {
                if *t == Track::Auto {
                    *s = (*s - over * (*s / autos)).max(0.0);
                }
            }
        }
        free = 0.0;
    }
    if fr_total > 0.0 {
        // Tracks whose share is below their minimum keep the minimum, and
        // the rest share what remains.
        let mut frozen = vec![false; n];
        for _ in 0..n {
            let mut changed = false;
            let flex_sum: f32 = tracks
                .iter()
                .enumerate()
                .filter(|(i, _)| !frozen[*i])
                .map(|(_, t)| match t {
                    Track::Fr(f) | Track::MinMax(_, Max::Fr(f)) => *f,
                    _ => 0.0,
                })
                .sum();
            let frozen_px: f32 = (0..n).filter(|&i| frozen[i]).map(|i| sizes[i]).sum();
            let avail = (free - frozen_px).max(0.0);
            for (i, t) in tracks.iter().enumerate() {
                if frozen[i] {
                    continue;
                }
                if let Track::Fr(f) | Track::MinMax(_, Max::Fr(f)) = *t {
                    let share = if flex_sum > 0.0 {
                        avail * f / flex_sum
                    } else {
                        0.0
                    };
                    let min = min_size(*t);
                    if share < min {
                        sizes[i] = min;
                        frozen[i] = true;
                        changed = true;
                    } else {
                        sizes[i] = share;
                    }
                }
            }
            if !changed {
                break;
            }
        }
    } else if free > 0.0 {
        // No fr tracks: auto tracks take the leftover space.
        let autos = tracks.iter().filter(|t| **t == Track::Auto).count();
        if autos > 0 {
            for (t, s) in tracks.iter().zip(sizes.iter_mut()) {
                if *t == Track::Auto {
                    *s += free / autos as f32;
                }
            }
        }
    }
    let col_x: Vec<f32> = sizes
        .iter()
        .scan(0.0, |acc, s| {
            let here = *acc;
            *acc += s + col_gap;
            Some(here)
        })
        .collect();
    notes.push(format!(
        "Grid with {n} column{}: {}",
        if n == 1 { "" } else { "s" },
        sizes.iter().map(|s| px(*s)).collect::<Vec<_>>().join(", ")
    ));

    // Lay out each item in its cell, then size the rows.
    let mut boxes: Vec<(usize, LayoutBox)> = Vec::new();
    for (it, &(r, c, span)) in items.iter().zip(&placed) {
        let w = sizes[c..c + span].iter().sum::<f32>() + col_gap * (span as f32 - 1.0);
        let lb = match it {
            BuildChild::Block(cb) => {
                let ist = ctx.style(cb.node);
                let (ex, mg) = super::horizontal_extras(ist, w);
                let content = match ist.width.resolve(w) {
                    Some(cw) => cw,
                    None => (w - ex - mg).max(0.0),
                };
                let mut lb = layout_block(
                    ctx,
                    cb,
                    0.0,
                    w,
                    0.0,
                    depth + 1,
                    Some((content, format!("set by its grid cell ({} wide)", px(w)))),
                );
                lb.layer = Layer::Normal;
                lb
            }
            BuildChild::Inline(inl) => {
                let mark = ctx.inline_mark();
                let (lines, h) = super::inline::layout_lines(ctx, inl, b.node, 0.0, 0.0, w);
                let mut a = flex::anonymous_box(lines, w, h);
                a.children = ctx.take_inline_blocks(mark);
                a
            }
        };
        let _ = c;
        boxes.push((r, lb));
    }
    let rows = placed.iter().map(|p| p.0 + 1).max().unwrap_or(0);
    let mut row_h = vec![0.0f32; rows];
    for (r, lb) in &boxes {
        row_h[*r] = row_h[*r].max(lb.dims.margin_box().height);
    }
    let row_y: Vec<f32> = row_h
        .iter()
        .scan(0.0, |acc, h| {
            let here = *acc;
            *acc += h + row_gap;
            Some(here)
        })
        .collect();
    let mut children = Vec::new();
    for ((r, mut lb), &(_, c, _)) in boxes.into_iter().zip(&placed) {
        // Stretch: an item with height auto fills its row.
        if let Some(n) = lb.node {
            let ist = ctx.style(n);
            if ist.height == Size::Auto {
                let extra = row_h[r] - lb.dims.margin_box().height;
                if extra > 0.0 {
                    lb.dims.content.height += extra;
                }
            }
        }
        let mb = lb.dims.margin_box();
        lb.translate(x + col_x[c] - mb.x, y + row_y[r] - mb.y);
        children.push(lb);
    }
    let content_height = if rows == 0 {
        0.0
    } else {
        row_h.iter().sum::<f32>() + row_gap * (rows as f32 - 1.0)
    };
    GridOutput {
        children,
        content_height,
        notes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracks_and_placement() {
        assert_eq!(
            columns("repeat(3, 1fr)", 300.0, 0.0).unwrap(),
            vec![Track::Fr(1.0); 3]
        );
        assert_eq!(
            columns("200px 1fr", 600.0, 0.0).unwrap(),
            vec![Track::Px(200.0), Track::Fr(1.0)]
        );
        // auto-fill: as many 200px-minimum columns as fit in 650px with 16px gaps.
        assert_eq!(
            columns("repeat(auto-fill, minmax(200px, 1fr))", 650.0, 16.0)
                .unwrap()
                .len(),
            3
        );
        assert_eq!(placement("span 2", 3), (None, 2));
        assert_eq!(placement("1 / -1", 4), (Some(0), 4));
        assert_eq!(placement("2 / 4", 4), (Some(1), 2));
    }
}
