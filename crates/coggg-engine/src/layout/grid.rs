//! Grid layout (a working subset of CSS Grid): tracks from
//! `grid-template-columns` and `-rows` (lengths, percentages, `fr`, `auto`,
//! `minmax()`, `repeat()` including `auto-fill` and `auto-fit`), named
//! lines, `grid-template-areas`, items placed by line, name, area or span
//! or automatically (`grid-auto-flow`, `dense`), implicit tracks, gaps, and
//! alignment of items (`justify-*`, `align-*`, auto margins) and of the
//! tracks as a whole.
//! Not supported: subgrid, masonry, baseline alignment (treated as start),
//! and content-based minimums for `fr` tracks.

use super::{
    flex, horizontal_extras, layout_block, min_content_width, shrink_to_fit, AbsPending,
    BuildBlock, BuildChild, Ctx, LayoutBox,
};
use crate::style::{format_px as px, ContentAlign, ItemAlign, Position, Size};

/// Line numbers and spans beyond these are cut down, so a hostile page
/// can't ask for millions of cells.
const MAX_LINES: usize = 1000;
const MAX_SPAN: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Track {
    Px(f32),
    Fr(f32),
    /// `auto`: as wide as its widest item's max-content, sharing leftover
    /// space like 1fr when there is room.
    Auto,
    /// `fit-content(limit)`: as wide as its content needs, up to the limit
    /// but never narrower than its longest word. `max-content` is the same
    /// without a limit, and `min-content` with a limit of 0.
    Fit(f32),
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
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            _ => {}
        }
        if depth == 0 && (c == sep || (sep == ' ' && c.is_whitespace())) {
            if !cur.trim().is_empty() {
                out.push(cur.trim().to_string());
            }
            cur.clear();
        } else {
            cur.push(c);
            // `[a]1fr[b]` needs no spaces.
            if depth == 0 && c == ']' && sep == ' ' {
                out.push(cur.trim().to_string());
                cur.clear();
            }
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
        crate::css::values::Length::Calc(p, n) => Some((p / 100.0 * width + n).max(0.0)),
        crate::css::values::Length::Math(m) => Some(m.resolve(width).max(0.0)),
    }
}

fn track(t: &str, width: f32) -> Option<Track> {
    let t = t.trim().to_ascii_lowercase();
    if let Some(fr) = t.strip_suffix("fr") {
        return fr.parse().ok().map(Track::Fr);
    }
    match t.as_str() {
        "auto" => return Some(Track::Auto),
        "min-content" => return Some(Track::Fit(0.0)),
        "max-content" => return Some(Track::Fit(f32::INFINITY)),
        _ => {}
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
            Track::Fit(_) => Max::Fr(1.0),
            Track::MinMax(..) => return None,
        };
        return Some(Track::MinMax(min, max));
    }
    if let Some(inner) = t
        .strip_prefix("fit-content(")
        .and_then(|r| r.strip_suffix(')'))
    {
        return length(inner, width).map(Track::Fit);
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

/// One axis of the explicit grid.
#[derive(Clone, Debug, Default)]
struct Axis {
    tracks: Vec<Track>,
    /// Names of each line; one more entry than there are tracks.
    names: Vec<Vec<String>>,
    /// The tracks end in an `auto-fit` repetition that starts here: the
    /// empty ones at the end disappear.
    auto_fit_from: Option<usize>,
}

fn line_names(token: &str) -> Option<Vec<String>> {
    let inner = token.strip_prefix('[')?.strip_suffix(']')?;
    Some(inner.split_whitespace().map(str::to_string).collect())
}

/// Parse `grid-template-columns` or `-rows` for a container `size` long
/// along that axis.
fn axis(template: &str, size: f32, gap: f32) -> Option<Axis> {
    let t = template.trim().to_ascii_lowercase();
    if t.is_empty() || t == "none" {
        return None;
    }
    let mut out = Axis {
        names: vec![Vec::new()],
        ..Axis::default()
    };
    fn add(out: &mut Axis, part: &str, size: f32) -> Option<()> {
        if let Some(n) = line_names(part) {
            out.names.last_mut()?.extend(n);
        } else {
            out.tracks.push(track(part, size)?);
            out.names.push(Vec::new());
        }
        Some(())
    }
    for part in split_top(&t, ' ') {
        out.auto_fit_from = None;
        let Some(inner) = part
            .strip_prefix("repeat(")
            .and_then(|r| r.strip_suffix(')'))
        else {
            add(&mut out, &part, size)?;
            continue;
        };
        let (count, list) = inner.split_once(',')?;
        let list = split_top(list, ' ');
        let tracks: Vec<Track> = list
            .iter()
            .filter(|x| !x.starts_with('['))
            .map(|x| track(x, size))
            .collect::<Option<_>>()?;
        if tracks.is_empty() {
            return None;
        }
        let n = match count.trim() {
            k @ ("auto-fill" | "auto-fit") => {
                let one: f32 = tracks.iter().map(|t| min_size(*t)).sum::<f32>()
                    + gap * (tracks.len() as f32 - 1.0);
                if k == "auto-fit" {
                    out.auto_fit_from = Some(out.tracks.len());
                }
                if one <= 0.0 {
                    1
                } else {
                    (((size + gap) / (one + gap)).floor() as usize).clamp(1, MAX_LINES)
                }
            }
            k => k.parse::<usize>().ok().filter(|&k| k > 0 && k < 1000)?,
        };
        for _ in 0..n {
            for part in &list {
                add(&mut out, part, size)?;
            }
            if out.tracks.len() > MAX_LINES {
                return None;
            }
        }
    }
    (!out.tracks.is_empty()).then_some(out)
}

/// `grid-template-areas`: the names in each row, or `None` when the value
/// is not valid (rows of different lengths).
pub fn grid_template_areas(v: &str) -> Option<Vec<Vec<String>>> {
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut rest = v.trim();
    while let Some(q) = rest.chars().next() {
        if q != '"' && q != '\'' {
            return None;
        }
        let end = rest[1..].find(q)? + 1;
        rows.push(
            rest[1..end]
                .split_whitespace()
                .map(|s| s.to_ascii_lowercase())
                .collect(),
        );
        rest = rest[end + 1..].trim_start();
    }
    let n = rows.first()?.len();
    (n > 0 && n <= MAX_LINES && rows.iter().all(|r| r.len() == n)).then_some(rows)
}

impl Axis {
    /// At least `n` tracks, the added ones of the implicit size.
    fn grow_to(&mut self, n: usize, implicit: Track) {
        while self.tracks.len() < n {
            self.tracks.push(implicit);
        }
        self.names.resize(self.tracks.len() + 1, Vec::new());
    }

    /// Name the lines around an area.
    fn name_area(&mut self, name: &str, start: usize, end: usize) {
        self.names[start].push(format!("{name}-start"));
        self.names[end].push(format!("{name}-end"));
    }

    /// Where one side of a placement points, given the explicit grid.
    fn edge(&self, s: &str, start: bool) -> Edge {
        let s = s.trim().to_ascii_lowercase();
        let words: Vec<&str> = s.split_whitespace().collect();
        let number = words.iter().find_map(|w| w.parse::<i32>().ok());
        if words.is_empty() || words == ["auto"] || number == Some(0) {
            return Edge::Auto;
        }
        if words.contains(&"span") {
            return Edge::Span(number.map_or(1, |n| n.max(1) as usize).min(MAX_SPAN));
        }
        let last = self.names.len().saturating_sub(1) as i32;
        let name = words.iter().find(|w| w.parse::<i32>().is_err());
        let Some(name) = name else {
            // Counted from the start, or from the end when negative.
            let n = number.unwrap_or(1);
            let at = if n > 0 { n - 1 } else { last + 1 + n };
            return Edge::At((at.max(0) as usize).min(MAX_LINES));
        };
        let find = |wanted: &str| -> Vec<usize> {
            (0..self.names.len())
                .filter(|&i| self.names[i].iter().any(|n| n == wanted))
                .collect()
        };
        let mut lines = Vec::new();
        if number.is_none() {
            lines = find(&format!("{name}-{}", if start { "start" } else { "end" }));
        }
        if lines.is_empty() {
            lines = find(name);
        }
        let k = number.unwrap_or(1);
        let i = if k > 0 {
            k as usize - 1
        } else {
            match lines.len().checked_sub(k.unsigned_abs() as usize) {
                Some(i) => i,
                None => return Edge::Auto,
            }
        };
        // A name the grid doesn't have: let the item flow.
        lines.get(i).map_or(Edge::Auto, |&l| Edge::At(l))
    }

    /// The start track (if fixed) and span of an item.
    fn place(&self, start: &str, end: &str) -> (Option<usize>, usize) {
        match (self.edge(start, true), self.edge(end, false)) {
            (Edge::At(a), Edge::At(b)) if a == b => (Some(a), 1),
            (Edge::At(a), Edge::At(b)) => (Some(a.min(b)), a.abs_diff(b).min(MAX_SPAN)),
            (Edge::At(a), Edge::Span(n)) => (Some(a), n),
            (Edge::At(a), Edge::Auto) => (Some(a), 1),
            (Edge::Span(n), Edge::At(b)) => (Some(b.saturating_sub(n)), n.min(b).max(1)),
            (Edge::Auto, Edge::At(b)) => (Some(b.saturating_sub(1)), 1),
            (Edge::Span(n), _) | (Edge::Auto, Edge::Span(n)) => (None, n),
            (Edge::Auto, Edge::Auto) => (None, 1),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Edge {
    Auto,
    Span(usize),
    /// A line, counted from 0.
    At(usize),
}

/// Start and span along one axis.
type Wish = (Option<usize>, usize);

/// Auto-placement. `items` are (major, minor) wishes, where tracks along
/// the minor axis are filled first (columns, for `grid-auto-flow: row`).
/// Returns each item's (major, minor) start; `minors` grows if needed.
fn auto_place(items: &[(Wish, Wish)], minors: &mut usize, dense: bool) -> Vec<(usize, usize)> {
    for (_, (start, span)) in items {
        *minors = (*minors).max(start.unwrap_or(0) + span);
    }
    let n = (*minors).max(1);
    *minors = n;
    let mut taken: Vec<Vec<bool>> = Vec::new();
    let free = |taken: &Vec<Vec<bool>>, a: usize, b: usize, sa: usize, sb: usize| {
        (a..a + sa).all(|r| {
            taken
                .get(r)
                .is_none_or(|row| row[b..b + sb].iter().all(|t| !t))
        })
    };
    let take = |taken: &mut Vec<Vec<bool>>, a: usize, b: usize, sa: usize, sb: usize| {
        while taken.len() < a + sa {
            taken.push(vec![false; n]);
        }
        for row in &mut taken[a..a + sa] {
            row[b..b + sb].fill(true);
        }
    };
    let mut out: Vec<Option<(usize, usize)>> = vec![None; items.len()];
    // Fully placed items first, then those fixed to a major track.
    for (i, ((a, sa), (b, sb))) in items.iter().enumerate() {
        if let (Some(a), Some(b)) = (a, b) {
            take(&mut taken, *a, *b, *sa, *sb);
            out[i] = Some((*a, *b));
        }
    }
    for (i, ((a, sa), (b, sb))) in items.iter().enumerate() {
        if let (Some(a), None) = (a, b) {
            let b = (0..=n - sb)
                .find(|&b| free(&taken, *a, b, *sa, *sb))
                .unwrap_or(0);
            take(&mut taken, *a, b, *sa, *sb);
            out[i] = Some((*a, b));
        }
    }
    let (mut row, mut col) = (0usize, 0usize);
    for (i, ((a, sa), (b, sb))) in items.iter().enumerate() {
        if a.is_some() {
            continue;
        }
        if dense {
            (row, col) = (0, 0);
        }
        match b {
            Some(b) => {
                if *b < col {
                    row += 1;
                }
                col = *b;
                while !free(&taken, row, col, *sa, *sb) {
                    row += 1;
                }
            }
            None => loop {
                if col + sb > n {
                    row += 1;
                    col = 0;
                } else if free(&taken, row, col, *sa, *sb) {
                    break;
                } else {
                    col += 1;
                }
            },
        }
        take(&mut taken, row, col, *sa, *sb);
        out[i] = Some((row, col));
        col += sb;
    }
    out.into_iter().map(|p| p.unwrap_or((0, 0))).collect()
}

/// A placed item.
#[derive(Clone, Copy, Debug)]
struct Cell {
    row: usize,
    rows: usize,
    col: usize,
    cols: usize,
}

struct Arranged<'a> {
    items: Vec<&'a BuildChild>,
    cells: Vec<Cell>,
    cols: Axis,
    rows: Axis,
    note: Option<String>,
}

/// Work out the tracks and where every item goes, for a container `width`
/// wide and (when known) `height` tall.
fn arrange<'a>(ctx: &Ctx, b: &'a BuildBlock, width: f32, height: Option<f32>) -> Arranged<'a> {
    let st = ctx.style(b.node);
    let g = &st.grid;
    let (row_gap, column_gap) = st.gaps(width, height);
    let mut note = None;
    let mut read = |name: &str, value: &str, size: f32, gap: f32| {
        axis(value, size, gap).unwrap_or_else(|| {
            if value != "none" {
                note = Some(format!(
                    "{name}: {value} is not understood; automatic tracks are used"
                ));
            }
            Axis {
                names: vec![Vec::new()],
                ..Axis::default()
            }
        })
    };
    let mut cols = read(
        "grid-template-columns",
        &g.template_columns,
        width,
        column_gap,
    );
    let mut rows = read(
        "grid-template-rows",
        &g.template_rows,
        height.unwrap_or(0.0),
        row_gap,
    );
    if height.is_none() && g.template_rows.contains('%') {
        // Percentages of an unknown height count as auto.
        for t in &mut rows.tracks {
            if matches!(t, Track::Px(p) if *p == 0.0) {
                *t = Track::Auto;
            }
        }
    }
    let implicit = |v: &str, size: f32| {
        split_top(v, ' ')
            .first()
            .and_then(|t| track(t, size))
            .unwrap_or(Track::Auto)
    };
    let auto_col = implicit(&g.auto_columns, width);
    let auto_row = implicit(&g.auto_rows, height.unwrap_or(0.0));
    if let Some(areas) = grid_template_areas(&g.template_areas) {
        cols.grow_to(areas[0].len(), auto_col);
        rows.grow_to(areas.len(), auto_row);
        let mut done: Vec<&str> = Vec::new();
        for (r, line) in areas.iter().enumerate() {
            for (c, name) in line.iter().enumerate() {
                if name.starts_with('.') || done.contains(&name.as_str()) {
                    continue;
                }
                done.push(name);
                let w = line[c..].iter().take_while(|n| *n == name).count();
                let h = areas[r..]
                    .iter()
                    .take_while(|l| l.get(c) == Some(name))
                    .count();
                cols.name_area(name, c, c + w);
                rows.name_area(name, r, r + h);
            }
        }
    }
    if cols.tracks.is_empty() && !g.flow_column {
        // One column that fills the container.
        let only = if g.auto_columns == "auto" {
            Track::Fr(1.0)
        } else {
            auto_col
        };
        cols.grow_to(1, only);
    }

    // Items in `order`, then document order; out-of-flow children wait for
    // their containing block (see `layout_grid`).
    let mut items: Vec<(i32, &BuildChild)> = b
        .children
        .iter()
        .filter_map(|c| match c {
            BuildChild::Block(cb) if cb.anon_table => Some((0, c)),
            BuildChild::Block(cb) => {
                let s = ctx.style(cb.node);
                (!s.is_out_of_flow()).then_some((s.order, c))
            }
            BuildChild::Inline(_) => Some((0, c)),
        })
        .collect();
    items.sort_by_key(|(o, _)| *o);
    let items: Vec<&BuildChild> = items.into_iter().map(|(_, c)| c).collect();

    let explicit_cols = cols.tracks.len();
    let wishes: Vec<(Wish, Wish)> = items
        .iter()
        .map(|it| {
            let (r, c) = match it {
                BuildChild::Block(cb) if !cb.anon_table => {
                    let l = &ctx.style(cb.node).grid.lines;
                    (rows.place(&l[0], &l[2]), cols.place(&l[1], &l[3]))
                }
                _ => ((None, 1), (None, 1)),
            };
            if g.flow_column {
                (c, r)
            } else {
                // A span wider than a fixed set of columns is cut to fit.
                let c = match c {
                    (None, s) => (None, s.min(explicit_cols.max(1))),
                    c => c,
                };
                (r, c)
            }
        })
        .collect();
    let mut minors = if g.flow_column {
        rows.tracks.len()
    } else {
        cols.tracks.len()
    };
    let at = auto_place(&wishes, &mut minors, g.dense);
    let cells: Vec<Cell> = at
        .iter()
        .zip(&wishes)
        .map(|(&(major, minor), ((_, sa), (_, sb)))| {
            if g.flow_column {
                Cell {
                    row: minor,
                    rows: *sb,
                    col: major,
                    cols: *sa,
                }
            } else {
                Cell {
                    row: major,
                    rows: *sa,
                    col: minor,
                    cols: *sb,
                }
            }
        })
        .collect();
    let used_cols = cells.iter().map(|c| c.col + c.cols).max().unwrap_or(0);
    let used_rows = cells.iter().map(|c| c.row + c.rows).max().unwrap_or(0);
    if let Some(from) = cols.auto_fit_from {
        // Empty auto-fit columns at the end take no space.
        let keep = used_cols.max(from).max(1).min(cols.tracks.len());
        cols.tracks.truncate(keep);
        cols.names.truncate(keep + 1);
    }
    cols.grow_to(used_cols.max(1), auto_col);
    rows.grow_to(used_rows, auto_row);
    Arranged {
        items,
        cells,
        cols,
        rows,
        note,
    }
}

/// An item's width contribution including its margins, borders and padding.
fn contribution(
    ctx: &Ctx,
    b: &BuildBlock,
    it: &BuildChild,
    width: f32,
    depth: usize,
    max: bool,
) -> f32 {
    match it {
        BuildChild::Block(cb) => {
            let (ex, mg) = if cb.anon_table {
                (0.0, 0.0)
            } else {
                horizontal_extras(ctx.style(cb.node), width)
            };
            let w = if max {
                flex::max_content_width(ctx, cb, depth + 1)
            } else {
                min_content_width(ctx, cb, depth + 1)
            };
            w + ex + mg
        }
        BuildChild::Inline(inl) if max => flex::inline_max_width(ctx, inl, b.node),
        BuildChild::Inline(inl) => super::inline::min_content_width(ctx, inl),
    }
}

/// Max-content or min-content width of a grid container's content box.
pub(crate) fn intrinsic_width(ctx: &Ctx, b: &BuildBlock, depth: usize, max: bool) -> f32 {
    let st = ctx.style(b.node);
    let a = arrange(ctx, b, 0.0, None);
    let n = a.cols.tracks.len();
    let (_, gap) = st.gaps(0.0, None);
    let mut sizes: Vec<f32> = a
        .cols
        .tracks
        .iter()
        .map(|t| match *t {
            Track::Px(p) => p,
            Track::MinMax(m, Max::Px(p)) if max => p.max(m),
            t => min_size(t),
        })
        .collect();
    let mut widest = 0.0f32;
    for (it, c) in a.items.iter().zip(&a.cells) {
        let w = contribution(ctx, b, it, 0.0, depth, max);
        if c.cols == 1 && !matches!(a.cols.tracks[c.col], Track::Px(_)) {
            sizes[c.col] = sizes[c.col].max(w);
        } else if c.cols > 1 {
            widest = widest.max(w);
        }
    }
    (sizes.iter().sum::<f32>() + gap * (n as f32 - 1.0)).max(widest)
}

/// Column widths for a container `width` wide.
fn column_sizes(
    ctx: &Ctx,
    b: &BuildBlock,
    a: &Arranged,
    width: f32,
    depth: usize,
    stretch: bool,
) -> Vec<f32> {
    let st = ctx.style(b.node);
    let (_, gap) = st.gaps(width, None);
    let tracks = &a.cols.tracks;
    let n = tracks.len();
    // Fixed tracks first, then auto tracks at their content, then the fr
    // tracks share what's left (never below their minimum).
    let gaps = gap * (n as f32 - 1.0);
    let mut sizes: Vec<f32> = vec![0.0; n];
    let mut fr_total = 0.0;
    let of_track = |i: usize, max: bool| -> f32 {
        a.items
            .iter()
            .zip(&a.cells)
            .filter(|(_, c)| c.col == i && c.cols == 1)
            .map(|(it, _)| contribution(ctx, b, it, width, depth, max))
            .fold(0.0, f32::max)
    };
    for (i, t) in tracks.iter().enumerate() {
        match *t {
            Track::Px(p) => sizes[i] = p,
            Track::MinMax(m, Max::Px(p)) => sizes[i] = p.max(m),
            Track::Auto => sizes[i] = of_track(i, true),
            Track::Fit(limit) => {
                sizes[i] = of_track(i, true).min(limit.max(of_track(i, false)));
            }
            Track::Fr(f) | Track::MinMax(_, Max::Fr(f)) => fr_total += f,
        }
    }
    // Items across several tracks: what doesn't fit widens the auto ones.
    for (it, c) in a.items.iter().zip(&a.cells).filter(|(_, c)| c.cols > 1) {
        let span = c.col..c.col + c.cols;
        let autos = tracks[span.clone()]
            .iter()
            .filter(|t| matches!(t, Track::Auto | Track::Fit(_)))
            .count();
        let flexible = tracks[span.clone()]
            .iter()
            .any(|t| matches!(t, Track::Fr(_) | Track::MinMax(_, Max::Fr(_))));
        if autos == 0 || flexible {
            continue;
        }
        let have = sizes[span.clone()].iter().sum::<f32>() + gap * (c.cols as f32 - 1.0);
        let extra = contribution(ctx, b, it, width, depth, true) - have;
        if extra > 0.0 {
            for i in span {
                if matches!(tracks[i], Track::Auto | Track::Fit(_)) {
                    sizes[i] += extra / autos as f32;
                }
            }
        }
    }
    let used: f32 = sizes.iter().sum();
    let mut free = (width - gaps - used).max(0.0);
    // Auto tracks shrink towards their narrowest when they don't fit.
    if used + gaps > width {
        let room: Vec<f32> = (0..n)
            .map(|i| match tracks[i] {
                Track::Auto => (sizes[i] - of_track(i, false)).max(0.0),
                _ => 0.0,
            })
            .collect();
        let total: f32 = room.iter().sum();
        let over = (used + gaps - width).min(total);
        if total > 0.0 {
            for (s, r) in sizes.iter_mut().zip(&room) {
                *s -= over * r / total;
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
                    // Fractions adding up to less than 1 leave space over.
                    let share = avail * f / flex_sum.max(1.0);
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
    } else if free > 0.0 && stretch {
        // No fr tracks: auto tracks take the leftover space.
        let autos = tracks.iter().filter(|t| **t == Track::Auto).count();
        for (t, s) in tracks.iter().zip(sizes.iter_mut()) {
            if *t == Track::Auto {
                *s += free / autos as f32;
            }
        }
    }
    sizes
}

/// Row heights from the laid-out items' heights.
fn row_sizes(
    a: &Arranged,
    heights: &[f32],
    gap: f32,
    height: Option<f32>,
    stretch: bool,
) -> Vec<f32> {
    let tracks = &a.rows.tracks;
    let n = tracks.len();
    let mut sizes: Vec<f32> = tracks
        .iter()
        .map(|t| match *t {
            // A length max only caps the row when the content is smaller.
            Track::Px(p) => p,
            t => min_size(t),
        })
        .collect();
    let fixed = |i: usize| matches!(tracks[i], Track::Px(_));
    for (h, c) in heights.iter().zip(&a.cells) {
        if c.rows == 1 && !fixed(c.row) {
            sizes[c.row] = sizes[c.row].max(*h);
        }
    }
    for (h, c) in heights.iter().zip(&a.cells).filter(|(_, c)| c.rows > 1) {
        let span = c.row..c.row + c.rows;
        let have = sizes[span.clone()].iter().sum::<f32>() + gap * (c.rows as f32 - 1.0);
        let open: Vec<usize> = span.filter(|&i| !fixed(i)).collect();
        if h - have > 0.0 && !open.is_empty() {
            let each = (h - have) / open.len() as f32;
            for i in open {
                sizes[i] += each;
            }
        }
    }
    let fr = |t: Track| match t {
        Track::Fr(f) | Track::MinMax(_, Max::Fr(f)) => f,
        _ => 0.0,
    };
    let fr_sum: f32 = tracks.iter().map(|t| fr(*t)).sum();
    let gaps = gap * (n as f32 - 1.0).max(0.0);
    if fr_sum > 0.0 {
        // One fr is as tall as the most demanding row needs, or as the
        // known height allows.
        let mut unit = tracks
            .iter()
            .zip(&sizes)
            .filter(|(t, _)| fr(**t) > 0.0)
            .map(|(t, s)| s / fr(*t).max(1.0))
            .fold(0.0, f32::max);
        if let Some(h) = height {
            let others: f32 = tracks
                .iter()
                .zip(&sizes)
                .filter(|(t, _)| fr(**t) == 0.0)
                .map(|(_, s)| *s)
                .sum();
            unit = (h - gaps - others).max(0.0) / fr_sum.max(1.0);
        }
        for (t, s) in tracks.iter().zip(sizes.iter_mut()) {
            if fr(*t) > 0.0 {
                *s = s.max(unit * fr(*t));
            }
        }
    } else if let (Some(h), true) = (height, stretch) {
        let free = h - gaps - sizes.iter().sum::<f32>();
        let autos = tracks.iter().filter(|t| **t == Track::Auto).count();
        if free > 0.0 && autos > 0 {
            for (t, s) in tracks.iter().zip(sizes.iter_mut()) {
                if *t == Track::Auto {
                    *s += free / autos as f32;
                }
            }
        }
    }
    sizes
}

/// Offsets of each track, after `justify-content` or `align-content` has
/// spread the free space.
fn offsets(sizes: &[f32], gap: f32, room: Option<f32>, align: ContentAlign) -> Vec<f32> {
    let n = sizes.len();
    let used = sizes.iter().sum::<f32>() + gap * (n as f32 - 1.0).max(0.0);
    let free = room.map_or(0.0, |r| (r - used).max(0.0));
    let count = n as f32;
    let (before, between) = match align {
        ContentAlign::Start | ContentAlign::Stretch => (0.0, 0.0),
        ContentAlign::End => (free, 0.0),
        ContentAlign::Center => (free / 2.0, 0.0),
        ContentAlign::SpaceBetween if n > 1 => (0.0, free / (count - 1.0)),
        ContentAlign::SpaceBetween => (0.0, 0.0),
        ContentAlign::SpaceAround => (free / count / 2.0, free / count),
        ContentAlign::SpaceEvenly => (free / (count + 1.0), free / (count + 1.0)),
    };
    let mut at = before;
    sizes
        .iter()
        .map(|s| {
            let here = at;
            at += s + gap + between;
            here
        })
        .collect()
}

pub(crate) struct GridOutput {
    pub children: Vec<LayoutBox>,
    pub content_height: f32,
    pub notes: Vec<String>,
}

pub(crate) fn layout_grid(
    ctx: &Ctx,
    b: &BuildBlock,
    x: f32,
    y: f32,
    width: f32,
    fixed_h: Option<f32>,
    depth: usize,
) -> GridOutput {
    let st = ctx.style(b.node);
    // Absolutely positioned children are not grid items.
    for c in &b.children {
        let BuildChild::Block(cb) = c else { continue };
        if cb.anon_table || !ctx.style(cb.node).is_out_of_flow() {
            continue;
        }
        let pending = AbsPending {
            block: cb.clone(),
            static_x: x,
            static_y: y,
        };
        let mut abs = ctx.abs.borrow_mut();
        let list = if ctx.style(cb.node).position == Position::Fixed {
            abs.first_mut()
        } else {
            abs.last_mut()
        };
        if let Some(l) = list {
            l.push(pending);
        }
    }

    // The height to share out: a fixed one, or a minimum to reach.
    let min_h = match st.min_height {
        Size::Px(h) if h > 0.0 => Some(h),
        _ => None,
    };
    let a = arrange(ctx, b, width, fixed_h);
    let (row_gap, column_gap) = st.gaps(width, fixed_h);
    let mut notes: Vec<String> = a.note.iter().cloned().collect();
    let n = a.cols.tracks.len();
    let col_stretch = matches!(
        st.justify_content,
        ContentAlign::Start | ContentAlign::Stretch
    );
    let sizes = column_sizes(ctx, b, &a, width, depth, col_stretch);
    let col_x = offsets(&sizes, column_gap, Some(width), st.justify_content);
    notes.push(format!(
        "Grid with {n} column{}: {}",
        if n == 1 { "" } else { "s" },
        sizes.iter().map(|s| px(*s)).collect::<Vec<_>>().join(", ")
    ));

    // Lay out each item in its cell's width. How tall the cells are isn't
    // known yet.
    ctx.heights.borrow_mut().push(None);
    let mut boxes: Vec<(LayoutBox, f32, f32)> = Vec::new();
    for (it, c) in a.items.iter().zip(&a.cells) {
        let last = c.col + c.cols - 1;
        let left = col_x[c.col];
        let w = col_x[last] + sizes[last] - left;
        let (lb, dx) = match it {
            BuildChild::Block(cb) if cb.anon_table => {
                (layout_block(ctx, cb, 0.0, w, 0.0, depth + 1, None), 0.0)
            }
            BuildChild::Block(cb) => layout_item(ctx, cb, st.justify_items, w, depth),
            BuildChild::Inline(inl) => {
                let mark = ctx.inline_mark();
                let (lines, h) = super::inline::layout_lines(ctx, inl, b.node, 0.0, 0.0, w, true);
                let mut a = flex::anonymous_box(lines, w, h);
                a.children = ctx.take_inline_blocks(mark);
                a.fit.statics = ctx.marked.take();
                (a, 0.0)
            }
        };
        boxes.push((lb, left + dx, w));
    }
    ctx.heights.borrow_mut().pop();

    let heights: Vec<f32> = boxes
        .iter()
        .map(|(lb, ..)| lb.dims.margin_box().height)
        .collect();
    let row_stretch = st.align_content == ContentAlign::Stretch;
    let mut row_h = row_sizes(&a, &heights, row_gap, fixed_h, row_stretch);
    let gaps = row_gap * (row_h.len() as f32 - 1.0).max(0.0);
    let mut total = row_h.iter().sum::<f32>() + gaps;
    let mut room = fixed_h;
    if let (None, Some(m)) = (fixed_h, min_h) {
        if total < m {
            row_h = row_sizes(&a, &heights, row_gap, min_h, row_stretch);
            total = row_h.iter().sum::<f32>() + gaps;
            room = min_h;
        }
    }
    let row_y = offsets(&row_h, row_gap, room, st.align_content);
    let mut children = Vec::new();
    for (((mut lb, left, _), c), item) in boxes.into_iter().zip(&a.cells).zip(&a.items) {
        let last = c.row + c.rows - 1;
        let top = row_y[c.row];
        let h = row_y[last] + row_h[last] - top;
        let mut dy = 0.0;
        if let Some(n) = lb.node {
            let ist = ctx.style(n);
            if let BuildChild::Block(cb) = item {
                let sizes = [&ist.height, &ist.min_height, &ist.max_height];
                if !cb.anon_table && sizes.iter().any(|s| s.is_relative()) {
                    // Percentages of the cell's height.
                    ctx.heights.borrow_mut().push(Some(h));
                    let own = lb.fit.own;
                    let wanted = ctx.known_height(&ist.height).unwrap_or(own);
                    let wanted = ctx.clamp_height(ist, wanted);
                    ctx.heights.borrow_mut().pop();
                    super::fit_height(ctx, cb, &mut lb, wanted, depth + 1);
                }
            }
            let free = h - lb.dims.margin_box().height;
            let auto = (ist.margin[0] == Size::Auto, ist.margin[2] == Size::Auto);
            dy = match (auto, ist.align_self.unwrap_or(st.align_items)) {
                ((true, true), _) => (free / 2.0).max(0.0),
                ((true, false), _) => free.max(0.0),
                ((false, true), _) => 0.0,
                (_, ItemAlign::Center) => free / 2.0,
                (_, ItemAlign::End) => free,
                (_, ItemAlign::Stretch) => {
                    // An item with height auto fills its row; pictures keep
                    // their shape.
                    if ist.height == Size::Auto
                        && !ist.height_of_content
                        && ist.aspect_ratio.is_none()
                        && free > 0.0
                        && !ctx.is_image(n)
                    {
                        let tall = lb.dims.content.height + free;
                        match item {
                            BuildChild::Block(cb) => {
                                super::fit_height(ctx, cb, &mut lb, tall, depth + 1)
                            }
                            BuildChild::Inline(_) => lb.dims.content.height = tall,
                        }
                    }
                    0.0
                }
                _ => 0.0,
            };
        }
        let mb = lb.dims.margin_box();
        lb.translate(x + left - mb.x, y + top + dy - mb.y);
        lb.area = Some((y + top, y + top + h));
        children.push(lb);
    }
    GridOutput {
        children,
        content_height: if row_h.is_empty() { 0.0 } else { total },
        notes,
    }
}

/// Lay out one item in a cell `w` wide, and say how far from the cell's
/// left edge its margin box goes.
fn layout_item(
    ctx: &Ctx,
    cb: &BuildBlock,
    container: ItemAlign,
    w: f32,
    depth: usize,
) -> (LayoutBox, f32) {
    let ist = ctx.style(cb.node);
    let justify = ist.justify_self.unwrap_or(container);
    let auto = (ist.margin[3] == Size::Auto, ist.margin[1] == Size::Auto);
    if ctx.is_image(cb.node) {
        // Pictures and controls keep their own size. Auto margins were
        // already worked out against the cell.
        let lb = layout_block(ctx, cb, 0.0, w, 0.0, depth + 1, None);
        let free = w - lb.dims.margin_box().width;
        let dx = match justify {
            _ if auto.0 || auto.1 => 0.0,
            ItemAlign::Center => free / 2.0,
            ItemAlign::End => free,
            _ => 0.0,
        };
        return (lb, dx);
    }
    let (ex, mg) = horizontal_extras(ist, w);
    let fill = (w - ex - mg).max(0.0);
    let mut content = match ist.width.resolve_size(w) {
        Some(cw) => cw,
        None if ist.width_keyword.is_some() => super::content_width(ctx, cb, w, depth + 1),
        None if justify == ItemAlign::Stretch && auto == (false, false) => fill,
        None => shrink_to_fit(ctx, cb, w, depth + 1),
    };
    if let Some(m) = ist.max_width.resolve_size(w) {
        content = content.min(m);
    }
    if let Some(m) = ist.min_width.resolve_size(w) {
        content = content.max(m);
    }
    let lb = layout_block(
        ctx,
        cb,
        0.0,
        w,
        0.0,
        depth + 1,
        Some((content, format!("set by its grid cell ({} wide)", px(w)))),
    );
    let free = w - lb.dims.margin_box().width;
    let dx = match (auto, justify) {
        ((true, true), _) => (free / 2.0).max(0.0),
        ((true, false), _) => free.max(0.0),
        ((false, true), _) => 0.0,
        (_, ItemAlign::Center) => free / 2.0,
        (_, ItemAlign::End) => free,
        _ => 0.0,
    };
    (lb, dx)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tracks(t: &str, width: f32, gap: f32) -> Vec<Track> {
        axis(t, width, gap).unwrap().tracks
    }

    #[test]
    fn tracks_and_placement() {
        assert_eq!(tracks("repeat(3, 1fr)", 300.0, 0.0), [Track::Fr(1.0); 3]);
        assert_eq!(
            tracks("200px 1fr", 600.0, 0.0),
            [Track::Px(200.0), Track::Fr(1.0)]
        );
        // auto-fill: as many 200px-minimum columns as fit in 650px with 16px gaps.
        assert_eq!(
            tracks("repeat(auto-fill, minmax(200px, 1fr))", 650.0, 16.0).len(),
            3
        );
        let three = axis("repeat(3, 1fr)", 300.0, 0.0).unwrap();
        let four = axis("repeat(4, 1fr)", 300.0, 0.0).unwrap();
        assert_eq!(three.place("span 2", "auto"), (None, 2));
        assert_eq!(four.place("1", "-1"), (Some(0), 4));
        assert_eq!(four.place("2", "4"), (Some(1), 2));
        assert_eq!(four.place("4", "2"), (Some(1), 2));
        assert_eq!(four.place("span 2", "-1"), (Some(2), 2));
        assert_eq!(four.place("auto", "3"), (Some(1), 1));
    }

    #[test]
    fn named_lines_repeat_and_pair_up() {
        let a = axis(
            "[full-start] 1fr [main-start] repeat(2, [col] 100px) [main-end] 1fr [full-end]",
            800.0,
            0.0,
        )
        .unwrap();
        assert_eq!(a.tracks.len(), 4);
        assert_eq!(a.place("main", "main"), (Some(1), 2));
        assert_eq!(a.place("full-start", "full-end"), (Some(0), 4));
        assert_eq!(a.place("col 2", "auto"), (Some(2), 1));
        assert_eq!(a.place("col -1", "auto"), (Some(2), 1));
        // A name the grid doesn't have leaves the item to auto-placement.
        assert_eq!(a.place("nowhere", "nowhere"), (None, 1));
    }

    #[test]
    fn auto_placement_fills_around_fixed_items() {
        let free = (None, 1);
        let items = [
            ((Some(0), 1), (Some(1), 1)),
            (free, free),
            (free, free),
            (free, (None, 2)),
            (free, free),
        ];
        let mut n = 3;
        assert_eq!(
            auto_place(&items, &mut n, false),
            [(0, 1), (0, 0), (0, 2), (1, 0), (1, 2)]
        );
        // Dense goes back for the hole a wide item left.
        let items = [(free, (None, 2)), (free, (None, 2)), (free, free)];
        assert_eq!(auto_place(&items, &mut 3, false)[2], (1, 2));
        assert_eq!(auto_place(&items, &mut 3, true)[2], (0, 2));
    }

    #[test]
    fn hostile_numbers_stay_small() {
        let a = axis("1fr", 100.0, 0.0).unwrap();
        assert_eq!(a.place("2000000000", "auto").0, Some(MAX_LINES));
        assert_eq!(a.place("span 2000000000", "auto").1, MAX_SPAN);
        assert_eq!(a.place("-2000000000", "auto").0, Some(0));
        assert!(axis("repeat(999, 1fr 1fr)", 100.0, 0.0).is_none());
    }
}
