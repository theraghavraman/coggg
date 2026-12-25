//! Grid layout (a working subset of CSS Grid): tracks from
//! `grid-template-columns` and `-rows` (lengths, percentages, `fr`, `auto`,
//! `minmax()`, `repeat()` including `auto-fill` and `auto-fit`), named
//! lines, `grid-template-areas`, items placed by line, name, area or span
//! or automatically (`grid-auto-flow`, `dense`), implicit tracks, gaps, and
//! alignment of items (`justify-*`, `align-*`, auto margins) and of the
//! tracks as a whole. A `subgrid` lies in the tracks of the grid around it.
//! Not supported: masonry, and baseline alignment (treated as start).

use super::tracks::{self, split_top, track, Need, Room, Track, Units};
use super::{
    flex, horizontal_extras, layout_block, min_content_width, shrink_to_fit, AbsPending,
    BuildBlock, BuildChild, Ctx, LayoutBox,
};
use crate::dom::NodeId;
use crate::style::{format_px as px, ComputedStyle, ContentAlign, ItemAlign, Overflow, Size};

/// Line numbers and spans beyond these are cut down, so a hostile page
/// can't ask for millions of cells.
const MAX_LINES: usize = 1000;
const MAX_SPAN: usize = 200;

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
fn axis(template: &str, units: &Units, gap: f32) -> Option<Axis> {
    let t = template.trim().to_ascii_lowercase();
    if t.is_empty() || t == "none" {
        return None;
    }
    let mut out = Axis {
        names: vec![Vec::new()],
        ..Axis::default()
    };
    fn add(out: &mut Axis, part: &str, units: &Units) -> Option<()> {
        if let Some(n) = line_names(part) {
            out.names.last_mut()?.extend(n);
        } else {
            out.tracks.push(track(part, units)?);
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
            add(&mut out, &part, units)?;
            continue;
        };
        let (count, list) = inner.split_once(',')?;
        let list = split_top(list, ' ');
        let tracks: Vec<Track> = list
            .iter()
            .filter(|x| !x.starts_with('['))
            .map(|x| track(x, units))
            .collect::<Option<_>>()?;
        if tracks.is_empty() {
            return None;
        }
        let n = match count.trim() {
            k @ ("auto-fill" | "auto-fit") => {
                let one: f32 = tracks.iter().map(Track::known).sum::<f32>()
                    + gap * (tracks.len() as f32 - 1.0);
                if k == "auto-fit" {
                    out.auto_fit_from = Some(out.tracks.len());
                }
                // Beside the tracks that are there once.
                let others: f32 = out.tracks.iter().map(|t| t.known() + gap).sum();
                let size = units.size.unwrap_or(0.0) - others;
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
                add(&mut out, part, units)?;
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
fn arrange<'a>(
    ctx: &Ctx,
    b: &'a BuildBlock,
    width: Option<f32>,
    height: Option<f32>,
) -> Arranged<'a> {
    let st = ctx.style(b.node);
    let g = &st.grid;
    let (row_gap, column_gap) = st.gaps(width.unwrap_or(0.0), height);
    let mut note = None;
    let units = |size: Option<f32>| Units {
        size,
        em: st.font_size,
        rem: ctx.root_font_size(),
    };
    let sub = ctx.subgrids.borrow().get(&b.node).cloned();
    let sub = sub.unwrap_or_default();
    let mut read = |name: &str, value: &str, size: Option<f32>, gap: f32| {
        axis(value, &units(size), gap).unwrap_or_else(|| {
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
    let mut rows = read("grid-template-rows", &g.template_rows, height, row_gap);
    // Its tracks are those of the grid around it, with names of its own.
    for (sub, axis) in [(&sub.cols, &mut cols), (&sub.rows, &mut rows)] {
        if let Some(s) = sub {
            axis.tracks = vec![Track::AUTO; s.names.len() - 1];
            axis.names.clone_from(&s.names);
            axis.auto_fit_from = None;
        }
    }
    let (sub_cols, sub_rows) = (sub.cols.is_some(), sub.rows.is_some());
    let implicit = |v: &str, size: Option<f32>| {
        split_top(v, ' ')
            .first()
            .and_then(|t| track(t, &units(size)))
            .unwrap_or(Track::AUTO)
    };
    let auto_col = implicit(&g.auto_columns, width);
    let auto_row = implicit(&g.auto_rows, height);
    if let Some(areas) = grid_template_areas(&g.template_areas) {
        if !sub_cols {
            cols.grow_to(areas[0].len(), auto_col);
        }
        if !sub_rows {
            rows.grow_to(areas.len(), auto_row);
        }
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
                let (c1, r1) = (c + w, r + h);
                if c1 < cols.names.len() {
                    cols.name_area(name, c, c1);
                }
                if r1 < rows.names.len() {
                    rows.name_area(name, r, r1);
                }
            }
        }
    }
    if cols.tracks.is_empty() && !g.flow_column {
        cols.grow_to(1, auto_col);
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
                    let ig = &ctx.style(cb.node).grid;
                    let l = &ig.lines;
                    let (mut r, mut c) = (rows.place(&l[0], &l[2]), cols.place(&l[1], &l[3]));
                    // A subgrid that names its lines has as many tracks.
                    let lines = |t: &str| (own_names(t).len()).saturating_sub(1).max(1);
                    let open = |a: &str, b: &str| a == "auto" && b == "auto";
                    if is_sub(&ig.template_rows) && open(&l[0], &l[2]) {
                        r.1 = lines(&ig.template_rows);
                    }
                    if is_sub(&ig.template_columns) && open(&l[1], &l[3]) {
                        c.1 = lines(&ig.template_columns);
                    }
                    // Nothing lies outside of a subgrid.
                    let within = |w: &mut Wish, n: usize| {
                        w.1 = w.1.min(n);
                        w.0 = w.0.map(|s| s.min(n - w.1));
                    };
                    if sub_rows {
                        within(&mut r, rows.tracks.len());
                    }
                    if sub_cols {
                        within(&mut c, cols.tracks.len());
                    }
                    (r, c)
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
    let mut cells: Vec<Cell> = at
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
    for c in &mut cells {
        if sub_rows {
            c.row = c.row.min(rows.tracks.len() - c.rows);
        }
        if sub_cols {
            c.col = c.col.min(cols.tracks.len() - c.cols);
        }
    }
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

/// `subgrid`, with or without names of lines.
fn is_sub(template: &str) -> bool {
    template
        .trim_start()
        .to_ascii_lowercase()
        .starts_with("subgrid")
}

/// The names of lines after `subgrid`.
fn own_names(template: &str) -> Vec<Vec<String>> {
    let t = template.trim().to_ascii_lowercase();
    let mut out = Vec::new();
    for part in split_top(t.strip_prefix("subgrid").unwrap_or(""), ' ') {
        if let Some(n) = line_names(&part) {
            out.push(n);
        } else if let Some((count, list)) = part
            .strip_prefix("repeat(")
            .and_then(|r| r.strip_suffix(')'))
            .and_then(|r| r.split_once(','))
        {
            let names: Vec<Vec<String>> = split_top(list, ' ')
                .iter()
                .filter_map(|n| line_names(n))
                .collect();
            let n = count.trim().parse::<usize>().unwrap_or(1).min(MAX_SPAN);
            for _ in 0..n {
                out.extend(names.iter().cloned());
            }
        }
    }
    out
}

/// One axis of a subgrid: the names of the lines it covers, and once they
/// are known where its tracks begin (from its content box) and their sizes.
#[derive(Clone, Debug, Default)]
pub(crate) struct SubAxis {
    names: Vec<Vec<String>>,
    at: Option<Vec<(f32, f32)>>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Subgrid {
    cols: Option<SubAxis>,
    rows: Option<SubAxis>,
    /// What its items need of the rows, found when it was laid out: the
    /// first row, how many, and how high.
    needs: Vec<(usize, usize, f32)>,
}

/// The names of the lines from `start` on that a subgrid sees, and its own.
fn seen_names(outer: &Axis, start: usize, span: usize, template: &str) -> Vec<Vec<String>> {
    let own = own_names(template);
    (0..=span)
        .map(|i| {
            let mut n = outer.names.get(start + i).cloned().unwrap_or_default();
            n.extend(own.get(i).cloned().unwrap_or_default());
            n
        })
        .collect()
}

/// Tell the subgrids among the items which tracks they lie in.
fn tell_subgrids(ctx: &Ctx, a: &Arranged) {
    for (it, c) in a.items.iter().zip(&a.cells) {
        let Some((node, g)) = subgrid(ctx, it) else {
            continue;
        };
        let mut all = ctx.subgrids.borrow_mut();
        let s = all.entry(node).or_default();
        let mut axis = |sub: bool, slot: fn(&mut Subgrid) -> &mut Option<SubAxis>, names| {
            if sub {
                let slot = slot(s);
                let at = slot.take().and_then(|o: SubAxis| o.at);
                *slot = Some(SubAxis { names, at });
            }
        };
        let cols = seen_names(&a.cols, c.col, c.cols, &g.template_columns);
        let rows = seen_names(&a.rows, c.row, c.rows, &g.template_rows);
        axis(is_sub(&g.template_columns), |s| &mut s.cols, cols);
        axis(is_sub(&g.template_rows), |s| &mut s.rows, rows);
    }
}

/// The element and grid properties of an item that is a subgrid.
fn subgrid<'a>(ctx: &'a Ctx, it: &BuildChild) -> Option<(NodeId, &'a crate::style::GridStyle)> {
    let BuildChild::Block(cb) = it else {
        return None;
    };
    let st = ctx.style(cb.node);
    let g = &st.grid;
    let is = !cb.anon_table
        && st.display == crate::style::Display::Grid
        && (is_sub(&g.template_columns) || is_sub(&g.template_rows));
    is.then_some((cb.node, g))
}

/// Left and right (or top and bottom) margin, border and padding.
fn edges(st: &ComputedStyle, width: f32, across: bool) -> (f32, f32) {
    let bw = st.used_border();
    let side = |i: usize| {
        st.margin[i].resolve(width).unwrap_or(0.0)
            + st.padding[i].resolve_size(width).unwrap_or(0.0)
            + bw[i]
    };
    if across {
        (side(3), side(1))
    } else {
        (side(0), side(2))
    }
}

/// The gap of a subgrid, which is that of the grid around it unless it has
/// one of its own. `width` is that of the grid around it.
fn sub_gap(st: &ComputedStyle, outer: f32, width: f32, across: bool) -> f32 {
    let (row, column) = st.gaps(width, None);
    let (own, normal) = if across {
        (column, st.normal_gap)
    } else {
        (row, st.normal_row_gap)
    };
    if normal {
        outer
    } else {
        own
    }
}

/// An item's width contributions, including its margins, borders and
/// padding: the least, whether that goes by its content, and its min-content
/// and max-content.
fn contribution(
    ctx: &Ctx,
    b: &BuildBlock,
    it: &BuildChild,
    width: f32,
    depth: usize,
) -> (f32, bool, f32, f32) {
    match it {
        BuildChild::Block(cb) => {
            let (ex, mg) = if cb.anon_table {
                (0.0, 0.0)
            } else {
                horizontal_extras(ctx.style(cb.node), width)
            };
            let max = flex::max_content_width(ctx, cb, depth + 1) + ex + mg;
            let min = min_content_width(ctx, cb, depth + 1) + ex + mg;
            if cb.anon_table {
                return (min, true, min, max);
            }
            let st = ctx.style(cb.node);
            let free = matches!(st.width, Size::Auto | Size::Percent(_) | Size::Calc(..))
                && st.width_keyword.is_none();
            let (least, soft) = match st.min_width.resolve_size(width) {
                _ if !free || ctx.is_image(cb.node) => (min, false),
                Some(m) => (m + ex + mg, false),
                // What is cut off can be as small as it has to be.
                None if st.overflow != Overflow::Visible => (ex + mg, false),
                None => (min, true),
            };
            (least.min(min), soft, min, max)
        }
        BuildChild::Inline(inl) => {
            let min = super::inline::min_content_width(ctx, inl);
            (min, true, min, flex::inline_max_width(ctx, inl, b.node))
        }
    }
}

/// What all items need of the columns, those of subgrids among them.
fn column_needs(ctx: &Ctx, b: &BuildBlock, a: &Arranged, width: f32, depth: usize) -> Vec<Need> {
    tell_subgrids(ctx, a);
    let (_, gap) = ctx.style(b.node).gaps(width, None);
    let mut out = Vec::new();
    for (it, c) in a.items.iter().zip(&a.cells) {
        let sub = subgrid(ctx, it).filter(|(_, g)| is_sub(&g.template_columns));
        if let (Some(_), BuildChild::Block(cb)) = (sub, it) {
            let st = ctx.style(cb.node);
            let (left, right) = edges(st, width, true);
            let half = (sub_gap(st, gap, width, true) - gap) / 2.0;
            let inner = arrange(ctx, cb, None, None);
            let all = left + right;
            out.push(Need {
                start: c.col,
                span: c.cols,
                least: all,
                soft: false,
                min: all,
                max: all,
            });
            for mut n in column_needs(ctx, cb, &inner, width, depth + 1) {
                let mut more = 0.0;
                more += if n.start == 0 { left } else { half };
                more += if n.start + n.span == c.cols {
                    right
                } else {
                    half
                };
                n.start += c.col;
                for v in [&mut n.least, &mut n.min, &mut n.max] {
                    *v = (*v + more).max(0.0);
                }
                out.push(n);
            }
            continue;
        }
        let (least, soft, min, max) = contribution(ctx, b, it, width, depth);
        out.push(Need {
            start: c.col,
            span: c.cols,
            least,
            soft,
            min,
            max,
        });
    }
    out
}

/// Max-content or min-content width of a grid container's content box.
pub(crate) fn intrinsic_width(ctx: &Ctx, b: &BuildBlock, depth: usize, max: bool) -> f32 {
    let (_, gap) = ctx.style(b.node).gaps(0.0, None);
    let a = arrange(ctx, b, None, None);
    let needs = column_needs(ctx, b, &a, 0.0, depth);
    let room = if max {
        Room::MaxContent
    } else {
        Room::MinContent
    };
    let sizes = tracks::size(&a.cols.tracks, &needs, gap, room, false);
    sizes.iter().sum::<f32>() + gap * sizes.len().saturating_sub(1) as f32
}

/// Row heights from the laid-out items' heights.
fn row_sizes(
    tracks: &[Track],
    needs: &[Need],
    gap: f32,
    height: Option<f32>,
    stretch: bool,
) -> Vec<f32> {
    let room = height.map_or(Room::MaxContent, Room::Px);
    tracks::size(tracks, needs, gap, room, stretch)
}

/// Where the tracks that a subgrid covers are, from its content box on.
fn inner_tracks(
    at: &[f32],
    sizes: &[f32],
    (start, span): (usize, usize),
    (before, after): (f32, f32),
    (gap, own): (f32, f32),
) -> Vec<(f32, f32)> {
    let d = (gap - own) / 2.0;
    (0..span)
        .map(|k| {
            let i = start + k;
            let mut from = at[i] - at[start] - before;
            let mut to = from + sizes[i];
            if k == 0 {
                from = 0.0;
            } else {
                from -= d;
            }
            if k + 1 == span {
                to -= after;
            } else {
                to += d;
            }
            (from, (to - from).max(0.0))
        })
        .collect()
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
        ctx.wait(pending);
    }

    // The height to share out: a fixed one, or a minimum to reach.
    let min_h = match st.min_height {
        Size::Px(h) if h > 0.0 => Some(h),
        _ => None,
    };
    let sub = ctx.subgrids.borrow().get(&b.node).cloned();
    let sub = sub.unwrap_or_default();
    let a = arrange(ctx, b, Some(width), fixed_h);
    let (row_gap, column_gap) = st.gaps(width, fixed_h);
    let mut notes: Vec<String> = a.note.iter().cloned().collect();
    let n = a.cols.tracks.len();
    let col_stretch = matches!(
        st.justify_content,
        ContentAlign::Start | ContentAlign::Stretch
    );
    let (sizes, col_x): (Vec<f32>, Vec<f32>) = match sub.cols.as_ref().and_then(|c| c.at.as_ref()) {
        Some(at) => {
            tell_subgrids(ctx, &a);
            at.iter().map(|(x, w)| (*w, *x)).unzip()
        }
        None => {
            let needs = column_needs(ctx, b, &a, width, depth);
            let room = Room::Px(width);
            let sizes = tracks::size(&a.cols.tracks, &needs, column_gap, room, col_stretch);
            let at = offsets(&sizes, column_gap, Some(width), st.justify_content);
            (sizes, at)
        }
    };
    for (it, c) in a.items.iter().zip(&a.cells) {
        let Some((node, g)) = subgrid(ctx, it) else {
            continue;
        };
        let ist = ctx.style(node);
        let mut all = ctx.subgrids.borrow_mut();
        let s = all.entry(node).or_default();
        // Their rows aren't known yet.
        if let Some(r) = &mut s.rows {
            r.at = None;
        }
        if let (true, Some(cols)) = (is_sub(&g.template_columns), &mut s.cols) {
            cols.at = Some(inner_tracks(
                &col_x,
                &sizes,
                (c.col, c.cols),
                edges(ist, width, true),
                (column_gap, sub_gap(ist, column_gap, width, true)),
            ));
        }
    }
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

    // How high each has to be, and in subgrids of its rows each of theirs.
    let mut needs = Vec::new();
    for (((lb, ..), c), it) in boxes.iter().zip(&a.cells).zip(&a.items) {
        let mut add = |start: usize, span: usize, h: f32| {
            needs.push(Need {
                start,
                span,
                least: h,
                soft: false,
                min: h,
                max: h,
            });
        };
        match subgrid(ctx, it).filter(|(_, g)| is_sub(&g.template_rows)) {
            Some((node, _)) => {
                let ist = ctx.style(node);
                let (above, below) = edges(ist, width, false);
                let half = (sub_gap(ist, row_gap, width, false) - row_gap) / 2.0;
                add(c.row, c.rows, above + below);
                let own = ctx.subgrids.borrow().get(&node).map(|s| s.needs.clone());
                for (row, rows, h) in own.unwrap_or_default() {
                    let a = if row == 0 { above } else { half };
                    let b = if row + rows == c.rows { below } else { half };
                    add(c.row + row, rows, (h + a + b).max(0.0));
                }
            }
            None => add(c.row, c.rows, lb.dims.margin_box().height),
        }
    }
    if sub.rows.is_some() {
        if let Some(s) = ctx.subgrids.borrow_mut().get_mut(&b.node) {
            s.needs = needs.iter().map(|n| (n.start, n.span, n.min)).collect();
        }
    }
    let row_stretch = st.align_content == ContentAlign::Stretch;
    let rows = &a.rows.tracks;
    let given = sub.rows.as_ref().and_then(|r| r.at.clone());
    let (row_h, row_y, total) = match given {
        Some(at) => {
            let total = at.last().map_or(0.0, |l| l.0 + l.1);
            let (y, h): (Vec<f32>, Vec<f32>) = at.into_iter().unzip();
            (h, y, total)
        }
        None => {
            let mut row_h = row_sizes(rows, &needs, row_gap, fixed_h, row_stretch);
            let gaps = row_gap * (row_h.len() as f32 - 1.0).max(0.0);
            let mut total = row_h.iter().sum::<f32>() + gaps;
            let mut room = fixed_h;
            if let (None, Some(m)) = (fixed_h, min_h) {
                if total < m {
                    row_h = row_sizes(rows, &needs, row_gap, min_h, row_stretch);
                    total = row_h.iter().sum::<f32>() + gaps;
                    room = min_h;
                }
            }
            let row_y = offsets(&row_h, row_gap, room, st.align_content);
            (row_h, row_y, total)
        }
    };
    // What scripts read back: every track's size, and the lines' names.
    let list = |sizes: &[f32], axis: &Axis, own: &str, sub: bool| {
        let names = |i: usize| {
            let implied =
                |n: &&String| !(own == "none" || own.is_empty()) || !n.ends_with(['t', 'd']);
            let l: Vec<&str> = axis
                .names
                .get(i)?
                .iter()
                .filter(implied)
                .map(String::as_str)
                .collect();
            (!l.is_empty() || sub).then(|| format!("[{}]", l.join(" ")))
        };
        let mut out: Vec<String> = Vec::new();
        if sub {
            out.push("subgrid".into());
            let own = own_names(own);
            out.extend(
                (0..=sizes.len())
                    .map(|i| format!("[{}]", own.get(i).cloned().unwrap_or_default().join(" "))),
            );
        } else {
            for (i, s) in sizes.iter().enumerate() {
                out.extend(names(i));
                out.push(px(*s));
            }
            out.extend(names(sizes.len()));
        }
        if sizes.is_empty() {
            "none".to_string()
        } else {
            out.join(" ")
        }
    };
    let used = (
        list(
            &sizes,
            &a.cols,
            &st.grid.template_columns,
            sub.cols.is_some(),
        ),
        list(&row_h, &a.rows, &st.grid.template_rows, sub.rows.is_some()),
    );
    ctx.tracks.borrow_mut().insert(b.node, used);
    // Now that the rows are known, their subgrids can be laid out.
    for (((lb, left, w), c), it) in boxes.iter_mut().zip(&a.cells).zip(&a.items) {
        let sub = subgrid(ctx, it).filter(|(_, g)| is_sub(&g.template_rows));
        let (Some((node, _)), BuildChild::Block(cb)) = (sub, it) else {
            continue;
        };
        let ist = ctx.style(node);
        let at = inner_tracks(
            &row_y,
            &row_h,
            (c.row, c.rows),
            edges(ist, width, false),
            (row_gap, sub_gap(ist, row_gap, width, false)),
        );
        if let Some(r) = ctx
            .subgrids
            .borrow_mut()
            .get_mut(&node)
            .and_then(|s| s.rows.as_mut())
        {
            r.at = Some(at);
        }
        ctx.heights.borrow_mut().push(None);
        let (new, dx) = layout_item(ctx, cb, st.justify_items, *w, depth);
        ctx.heights.borrow_mut().pop();
        *lb = new;
        *left = col_x[c.col] + dx;
    }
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
        // From right to left, the first column is the one on the right.
        let to = match st.rtl {
            true => x + width - left - mb.width,
            false => x + left,
        };
        lb.translate(to - mb.x, y + top + dy - mb.y);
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

    fn units(width: f32) -> Units {
        Units {
            size: Some(width),
            em: 16.0,
            rem: 16.0,
        }
    }

    fn tracks(t: &str, width: f32, gap: f32) -> Vec<Track> {
        axis(t, &units(width), gap).unwrap().tracks
    }

    #[test]
    fn tracks_and_placement() {
        let one = track("1fr", &units(300.0)).unwrap();
        assert_eq!(tracks("repeat(3, 1fr)", 300.0, 0.0), [one; 3]);
        assert_eq!(tracks("200px 1fr", 600.0, 0.0), [Track::px(200.0), one]);
        // auto-fill: as many 200px-minimum columns as fit in 650px with 16px gaps.
        assert_eq!(
            tracks("repeat(auto-fill, minmax(200px, 1fr))", 650.0, 16.0).len(),
            3
        );
        let three = axis("repeat(3, 1fr)", &units(300.0), 0.0).unwrap();
        let four = axis("repeat(4, 1fr)", &units(300.0), 0.0).unwrap();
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
            &units(800.0),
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
        let a = axis("1fr", &units(100.0), 0.0).unwrap();
        assert_eq!(a.place("2000000000", "auto").0, Some(MAX_LINES));
        assert_eq!(a.place("span 2000000000", "auto").1, MAX_SPAN);
        assert_eq!(a.place("-2000000000", "auto").0, Some(0));
        assert!(axis("repeat(999, 1fr 1fr)", &units(100.0), 0.0).is_none());
    }
}
