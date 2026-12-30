//! Grid layout (a working subset of CSS Grid): tracks from
//! `grid-template-columns` and `-rows` (lengths, percentages, `fr`, `auto`,
//! `minmax()`, `repeat()` including `auto-fill` and `auto-fit`), named
//! lines, `grid-template-areas`, items placed by line, name, area or span
//! or automatically (`grid-auto-flow`, `dense`), implicit tracks, gaps, and
//! alignment of items (`justify-*`, `align-*`, auto margins, baselines) and
//! of the tracks as a whole. A `subgrid` lies in the tracks of the grid
//! around it. Not supported: masonry (`grid-lanes`), and `justify-self:
//! baseline` (treated as start).

use super::align::{self, Sides, StaticAt};
use super::tracks::{self, split_top, track, Need, Room, Track, Units};
use super::{
    flex, horizontal_extras, layout_block, size, AbsPending, BuildBlock, BuildChild, Ctx, LayoutBox,
};
use crate::dom::NodeId;
use crate::style::{
    format_px as px, ComputedStyle, ContentAlign, ItemAlign, Property, Safety, Size,
};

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
    /// The tracks an `auto-fit` repetition made: those that stay empty
    /// disappear.
    auto_fit: std::ops::Range<usize>,
    /// How many of the tracks (in front) the page didn't write down.
    before: usize,
    /// Tracks of `auto-fit` that are gone, by their place among all.
    gone: Vec<usize>,
    /// The names of all lines, if some tracks are gone.
    shown: Vec<Vec<String>>,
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
    let parts = split_top(&t, ' ');
    // What is there besides the tracks that are repeated to fill the space.
    let others: f32 = (parts.iter())
        .filter(|p| !p.starts_with('[') && !p.contains("auto-fi"))
        .map(
            |p| match p.strip_prefix("repeat(").and_then(|r| r.strip_suffix(')')) {
                Some(inner) => {
                    let (count, list) = inner.split_once(',').unwrap_or(("0", ""));
                    let n = count.trim().parse::<usize>().unwrap_or(0).min(MAX_LINES);
                    let list = split_top(list, ' ');
                    let one = list.iter().filter_map(|x| track(x, units));
                    n as f32 * one.map(|t| t.known() + gap).sum::<f32>()
                }
                None => track(p, units).map_or(0.0, |t| t.known() + gap),
            },
        )
        .sum();
    for part in parts {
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
                // Tracks of no size count as one pixel.
                let one = one.max(1.0);
                let n = match units.fill {
                    Some(size) => ((size - others + gap + 0.01) / (one + gap)).floor(),
                    // As many as it takes to fill the least size.
                    None => ((units.least - others + gap - 0.01) / (one + gap)).ceil(),
                };
                let n = (n.max(1.0) as usize).min(MAX_LINES);
                if k == "auto-fit" {
                    let from = out.tracks.len();
                    out.auto_fit = from..from + n * tracks.len();
                }
                n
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
    /// At least `n` tracks, the added ones of the implicit sizes.
    fn grow_to(&mut self, n: usize, implicit: &[Track]) {
        let from = self.tracks.len();
        while self.tracks.len() < n {
            let k = self.tracks.len() - from;
            self.tracks.push(implicit[k % implicit.len()]);
        }
        self.names.resize(self.tracks.len() + 1, Vec::new());
    }

    /// `n` more tracks in front.
    fn grow_before(&mut self, n: usize, implicit: &[Track]) {
        for k in 0..n {
            let i = implicit.len() - 1 - k % implicit.len();
            self.tracks.insert(0, implicit[i]);
            self.names.insert(0, Vec::new());
        }
        self.before = n;
        self.auto_fit = self.auto_fit.start + n..self.auto_fit.end + n;
    }

    /// Name the lines around an area.
    fn name_area(&mut self, name: &str, start: usize, end: usize) {
        self.names[start].push(format!("{name}-start"));
        self.names[end].push(format!("{name}-end"));
    }

    /// Where one side of a placement points, given the explicit grid. Lines
    /// are counted from its first one.
    fn edge(&self, s: &str, start: bool) -> Edge {
        let s = s.trim().to_ascii_lowercase();
        let words: Vec<&str> = s.split_whitespace().collect();
        let number = words.iter().find_map(|w| w.parse::<i32>().ok());
        if words.is_empty() || words == ["auto"] || number == Some(0) {
            return Edge::Auto;
        }
        let name = (words.iter()).find(|w| w.parse::<i32>().is_err() && **w != "span");
        if words.contains(&"span") {
            let n = number.map_or(1, |n| n.max(1) as usize).min(MAX_SPAN);
            return match name {
                Some(name) => Edge::SpanTo(n, name.to_string()),
                None => Edge::Span(n),
            };
        }
        let most = MAX_LINES as i32;
        let last = self.names.len().saturating_sub(1) as i32;
        let Some(name) = name else {
            // Counted from the start, or from the end when negative.
            let n = number.unwrap_or(1).clamp(-most, most);
            return Edge::At(if n > 0 { n - 1 } else { last + 1 + n });
        };
        let mut lines = Vec::new();
        if number.is_none() {
            lines = self.named(&format!("{name}-{}", if start { "start" } else { "end" }));
        }
        if lines.is_empty() {
            lines = self.named(name);
        }
        // Lines beyond the grid that was written down have every name.
        let k = number.unwrap_or(1).clamp(-most, most);
        let have = lines.len() as i32;
        Edge::At(if k > have {
            last + k - have
        } else if k > 0 {
            lines[k as usize - 1] as i32
        } else if -k > have {
            k + have
        } else {
            lines[(have + k) as usize] as i32
        })
    }

    /// The lines with a name.
    fn named(&self, wanted: &str) -> Vec<usize> {
        (0..self.names.len())
            .filter(|&i| self.names[i].iter().any(|n| n == wanted))
            .collect()
    }

    /// The line `n` lines of a name after `from`, or before it.
    fn reach(&self, from: i32, n: usize, name: &str, forward: bool) -> i32 {
        let last = self.names.len().saturating_sub(1) as i32;
        let lines = self.named(name);
        let mut left = n;
        let mut at = from;
        while left > 0 && (at - from).unsigned_abs() < MAX_SPAN as u32 {
            at += if forward { 1 } else { -1 };
            let inside = (0..=last).contains(&at);
            if !inside || lines.contains(&(at as usize)) {
                left -= 1;
            }
        }
        at
    }

    /// The start track (if fixed) and span of an item.
    fn place(&self, start: &str, end: &str) -> Wish {
        let (a, b) = (self.edge(start, true), self.edge(end, false));
        match (a, b) {
            (Edge::At(a), Edge::At(b)) if a == b => (Some(a), 1),
            (Edge::At(a), Edge::At(b)) => (Some(a.min(b)), (a.abs_diff(b) as usize).min(MAX_SPAN)),
            (Edge::At(a), Edge::Span(n)) => (Some(a), n),
            (Edge::At(a), Edge::SpanTo(n, name)) => {
                let b = self.reach(a, n, &name, true);
                (Some(a), (b - a).max(1) as usize)
            }
            (Edge::At(a), Edge::Auto) => (Some(a), 1),
            (Edge::Span(n), Edge::At(b)) => (Some(b - n as i32), n),
            (Edge::SpanTo(n, name), Edge::At(b)) => {
                let a = self.reach(b, n, &name, false);
                (Some(a), (b - a).max(1) as usize)
            }
            (Edge::Auto, Edge::At(b)) => (Some(b - 1), 1),
            (Edge::Span(n), _) | (Edge::Auto, Edge::Span(n)) => (None, n),
            _ => (None, 1),
        }
    }

    /// Take the empty tracks of `auto-fit` away. `used` says which are not
    /// empty. The result says where each line is now.
    fn collapse(&mut self, used: &[bool]) -> Vec<usize> {
        let goes = |i: usize| self.auto_fit.contains(&i) && !used.get(i).is_some_and(|u| *u);
        let gone: Vec<usize> = (0..self.tracks.len()).filter(|&i| goes(i)).collect();
        let mut lines = Vec::with_capacity(self.tracks.len() + 1);
        let (mut tracks, mut names) = (Vec::new(), vec![Vec::new()]);
        for i in 0..self.tracks.len() {
            let l = names.len() - 1;
            names[l].extend(self.names[i].iter().cloned());
            lines.push(l);
            if !gone.contains(&i) {
                tracks.push(self.tracks[i]);
                names.push(Vec::new());
            }
        }
        let l = names.len() - 1;
        names[l].extend(self.names[self.tracks.len()].iter().cloned());
        lines.push(l);
        if !gone.is_empty() {
            (self.tracks, self.gone) = (tracks, gone);
            self.shown = std::mem::replace(&mut self.names, names);
        }
        lines
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Edge {
    Auto,
    Span(usize),
    /// So many lines of a name.
    SpanTo(usize, String),
    /// A line, counted from 0, the first that was written down.
    At(i32),
}

/// Start and span along one axis.
type Wish = (Option<i32>, usize);

/// Which cells are taken; grows as needed.
#[derive(Default)]
struct Taken(Vec<Vec<bool>>);

impl Taken {
    fn free(&self, (a, b): (usize, usize), (sa, sb): (usize, usize)) -> bool {
        (a..a + sa).all(|r| match self.0.get(r) {
            Some(row) => row.iter().skip(b).take(sb).all(|t| !t),
            None => true,
        })
    }

    fn take(&mut self, (a, b): (usize, usize), (sa, sb): (usize, usize)) {
        if self.0.len() < a + sa {
            self.0.resize(a + sa, Vec::new());
        }
        for row in &mut self.0[a..a + sa] {
            if row.len() < b + sb {
                row.resize(b + sb, false);
            }
            row[b..b + sb].fill(true);
        }
    }
}

/// Where an item is to begin, if that is said, and how many tracks it spans.
type Wanted = (Option<usize>, usize);

/// Auto-placement (CSS Grid, 8.5). `items` are (major, minor) wishes, where
/// tracks along the minor axis are filled first (columns, for
/// `grid-auto-flow: row`). There are `minors` of these; more are added if
/// needed. Returns each item's (major, minor) start.
fn auto_place(items: &[(Wanted, Wanted)], minors: &mut usize, dense: bool) -> Vec<(usize, usize)> {
    for (_, (start, span)) in items {
        *minors = (*minors).max(start.unwrap_or(0) + span);
    }
    *minors = (*minors).max(1);
    let mut taken = Taken::default();
    let mut out: Vec<Option<(usize, usize)>> = vec![None; items.len()];
    // Fully placed items first, then those fixed to a major track.
    for (i, ((a, sa), (b, sb))) in items.iter().enumerate() {
        if let (Some(a), Some(b)) = (a, b) {
            taken.take((*a, *b), (*sa, *sb));
            out[i] = Some((*a, *b));
        }
    }
    let mut after = std::collections::HashMap::new();
    for (i, ((a, sa), (b, sb))) in items.iter().enumerate() {
        if let (Some(a), None) = (a, b) {
            let from = after.get(a).copied().filter(|_| !dense).unwrap_or(0);
            let b = (from..from + MAX_LINES)
                .find(|&b| taken.free((*a, b), (*sa, *sb)))
                .unwrap_or(from);
            taken.take((*a, b), (*sa, *sb));
            after.insert(*a, b + sb);
            *minors = (*minors).max(b + sb);
            out[i] = Some((*a, b));
        }
    }
    let n = *minors;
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
                while !taken.free((row, col), (*sa, *sb)) {
                    row += 1;
                }
            }
            None => loop {
                if col + sb > n {
                    row += 1;
                    col = 0;
                } else if taken.free((row, col), (*sa, *sb)) {
                    break;
                } else {
                    col += 1;
                }
            },
        }
        taken.take((row, col), (*sa, *sb));
        out[i] = Some((row, col));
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
    /// Absolutely positioned children, and the lines they are placed
    /// between: columns, then rows.
    beside: Vec<(NodeId, [[Option<usize>; 2]; 2])>,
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
        fill: size,
        least: 0.0,
        em: st.font_size,
        rem: ctx.root_font_size(),
    };
    let sub = ctx.subgrids.borrow().get(&b.node).cloned();
    let sub = sub.unwrap_or_default();
    let mut read = |name: &str, value: &str, units: &Units, gap: f32| {
        axis(value, units, gap).unwrap_or_else(|| {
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
        &units(width),
        column_gap,
    );
    // Without a height of its own, the grid has as many rows as fit in
    // `max-height`, or fill `min-height`.
    let mut down = units(height);
    let known = ctx.heights.borrow().last().copied().flatten();
    if let (Some(w), None) = (width, known) {
        let sz = st.sizes(w);
        let of = |s: &Size| ctx.height_for(st, s, w);
        down.least = of(&sz.min_height).unwrap_or(0.0);
        // A `min-height` above `max-height` wins, as it does for the size.
        down.fill = of(&sz.max_height).map(|m| m.max(down.least));
    }
    let mut rows = read("grid-template-rows", &g.template_rows, &down, row_gap);
    // Its tracks are those of the grid around it, with names of its own.
    for (sub, axis) in [(&sub.cols, &mut cols), (&sub.rows, &mut rows)] {
        if let Some(s) = sub {
            axis.tracks = vec![Track::AUTO; s.names.len() - 1];
            axis.names.clone_from(&s.names);
            axis.auto_fit = 0..0;
        }
    }
    let (sub_cols, sub_rows) = (sub.cols.is_some(), sub.rows.is_some());
    let implicit = |v: &str, size: Option<f32>| -> Vec<Track> {
        let all = split_top(v, ' ');
        let all: Option<Vec<Track>> = all.iter().map(|t| track(t, &units(size))).collect();
        all.filter(|a| !a.is_empty()).unwrap_or(vec![Track::AUTO])
    };
    let auto_col = implicit(&g.auto_columns, width);
    let auto_row = implicit(&g.auto_rows, height);
    if let Some(areas) = grid_template_areas(&g.template_areas) {
        if !sub_cols {
            cols.grow_to(areas[0].len(), &auto_col);
        }
        if !sub_rows {
            rows.grow_to(areas.len(), &auto_row);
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

    let wishes: Vec<(Wish, Wish)> = items
        .iter()
        .map(|it| {
            let BuildChild::Block(cb) = it else {
                return ((None, 1), (None, 1));
            };
            if cb.anon_table {
                return ((None, 1), (None, 1));
            }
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
                w.0 = w.0.map(|s| s.clamp(0, (n - w.1) as i32));
            };
            if sub_rows {
                within(&mut r, rows.tracks.len());
            }
            if sub_cols {
                within(&mut c, cols.tracks.len());
            }
            (r, c)
        })
        .collect();
    // Absolutely positioned children only name lines that are there.
    let mut beside: Vec<(NodeId, [[Edge; 2]; 2])> = Vec::new();
    for c in &b.children {
        if let BuildChild::Block(cb) = c {
            let s = (!cb.anon_table).then(|| ctx.style(cb.node));
            if let Some(s) = s.filter(|s| s.is_out_of_flow()) {
                let l = &s.grid.lines;
                if l.iter().any(|l| l != "auto") {
                    let of =
                        |a: &Axis, i: usize, j: usize| [a.edge(&l[i], true), a.edge(&l[j], false)];
                    beside.push((cb.node, [of(&cols, 1, 3), of(&rows, 0, 2)]));
                }
            }
        }
    }
    // Lines before the first one that was written down.
    let least = |of: &dyn Fn(&(Wish, Wish)) -> Option<i32>| {
        let first = wishes.iter().filter_map(of).min().unwrap_or(0);
        (-first.min(0)) as usize
    };
    let (up, over) = (least(&|w| w.0 .0), least(&|w| w.1 .0));
    rows.grow_before(up, &auto_row);
    cols.grow_before(over, &auto_col);
    let shift = |w: &Wish, by: usize| (w.0.map(|s| (s + by as i32).max(0) as usize), w.1);
    let wishes: Vec<_> = (wishes.iter())
        .map(|(r, c)| {
            let (r, c) = (shift(r, up), shift(c, over));
            if g.flow_column {
                (c, r)
            } else {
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
    cols.grow_to(used_cols, &auto_col);
    rows.grow_to(used_rows, &auto_row);
    let beside: Vec<(NodeId, [[Option<usize>; 2]; 2])> = (beside.into_iter())
        .map(|(n, [c, r])| {
            let of = |e: [Edge; 2], a: &Axis| {
                let [mut x, mut y] = e.map(|e| match e {
                    Edge::At(i) => {
                        let i = i + a.before as i32;
                        (0..=a.tracks.len() as i32)
                            .contains(&i)
                            .then_some(i as usize)
                    }
                    _ => None,
                });
                if let (Some(i), Some(j)) = (x, y) {
                    (x, y) = (Some(i.min(j)), Some(i.max(j)));
                    if i == j {
                        y = None;
                    }
                }
                [x, y]
            };
            (n, [of(c, &cols), of(r, &rows)])
        })
        .collect();
    let mut beside = beside;
    // Empty `auto-fit` tracks take no space.
    for (axis, across) in [(&mut cols, true), (&mut rows, false)] {
        if axis.auto_fit.is_empty() {
            continue;
        }
        let mut used = vec![false; axis.tracks.len()];
        for c in &cells {
            let (from, n) = if across {
                (c.col, c.cols)
            } else {
                (c.row, c.rows)
            };
            used[from..from + n].fill(true);
        }
        let lines = axis.collapse(&used);
        for c in &mut cells {
            let at = if across { &mut c.col } else { &mut c.row };
            *at = lines[*at];
        }
        for (_, l) in &mut beside {
            for l in &mut l[usize::from(!across)] {
                *l = l.map(|l| lines[l]);
            }
        }
    }
    Arranged {
        items,
        cells,
        cols,
        rows,
        note,
        beside,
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
/// and max-content. `one`: it lies in one track, or in none that is
/// flexible.
fn contribution(
    ctx: &Ctx,
    b: &BuildBlock,
    it: &BuildChild,
    one: bool,
    depth: usize,
) -> (f32, bool, f32, f32) {
    let cb = match it {
        BuildChild::Block(cb) => cb,
        BuildChild::Inline(inl) => {
            let min = super::inline::min_content_width(ctx, inl);
            return (min, true, min, flex::inline_max_width(ctx, inl, b.node));
        }
    };
    let own = |max| size::asked_width(ctx, cb, max, depth + 1);
    if cb.anon_table {
        return (own(false), true, own(false), own(true));
    }
    let st = ctx.style(cb.node);
    let (ex, mg) = horizontal_extras(st, 0.0);
    let edges = ex + mg;
    let (min, max) = (own(false) + edges, own(true) + edges);
    let sz = st.sizes(0.0);
    let free = sz.width == Size::Auto || sz.width.is_relative();
    let (least, soft) = match &sz.min_width {
        _ if !free => (min, false),
        Size::Auto if ctx.is_image(cb.node) => (min, false),
        // What is cut off can be as small as it has to be.
        Size::Auto if !size::shows_all(st) || !one => (edges, false),
        Size::Auto => (min, true),
        Size::Px(m) => (m + edges, false),
        s if s.is_relative() => (edges, false),
        _ => (min, false),
    };
    (least.min(min), soft, min, max)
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
                cut: false,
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
        let over = &a.cols.tracks[c.col..c.col + c.cols];
        let one = c.cols == 1 || !over.iter().any(|t| t.fr() > 0.0);
        let (least, soft, min, max) = contribution(ctx, b, it, one, depth);
        out.push(Need {
            start: c.col,
            span: c.cols,
            least,
            soft,
            cut: is_cut(ctx, it),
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
/// Whether a grid's rows can be others once its height is known.
pub(super) fn waits_for_height(st: &ComputedStyle) -> bool {
    let g = &st.grid;
    let part = |s: &str| s.contains('%') || s.contains("auto-fi");
    part(&g.template_rows) || part(&g.auto_rows) || st.row_gap.is_relative()
}

/// Whether what sticks out of an item is cut off.
fn is_cut(ctx: &Ctx, it: &BuildChild) -> bool {
    match it {
        BuildChild::Block(cb) if !cb.anon_table => !size::shows_all(ctx.style(cb.node)),
        _ => false,
    }
}

fn row_sizes(
    tracks: &[Track],
    needs: &[Need],
    gap: f32,
    height: Option<f32>,
    stretch: bool,
) -> Vec<f32> {
    let room = height.map_or(Room::Open, Room::Px);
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
fn offsets(
    sizes: &[f32],
    gap: f32,
    room: Option<f32>,
    (how, safety): (ContentAlign, Safety),
    sides: Sides,
) -> Vec<f32> {
    let n = sizes.len();
    let used = sizes.iter().sum::<f32>() + gap * (n as f32 - 1.0).max(0.0);
    let free = room.map_or(0.0, |r| r - used);
    let (before, between) = align::content(how, safety, sides, free, n);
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
    /// The grid areas of absolutely positioned children that name lines.
    pub areas: Vec<(NodeId, [f32; 4])>,
    /// How high it would be if nothing said so.
    pub natural: f32,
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
        ctx.wait(AbsPending {
            block: cb.clone(),
            at: StaticAt::point(cb.node, x, y),
        });
    }

    // The height to share out: a fixed one, or a minimum to reach.
    let min_h = match st.sizes(width).min_height {
        Size::Px(h) if h > 0.0 => Some(h),
        _ => None,
    };
    let sub = ctx.subgrids.borrow().get(&b.node).cloned();
    let sub = sub.unwrap_or_default();
    let a = arrange(ctx, b, Some(width), fixed_h);
    // The height that percentages are of.
    let around = ctx.heights.borrow().last().copied().flatten();
    let (row_gap, column_gap) = st.gaps(width, around);
    let mut notes: Vec<String> = a.note.iter().cloned().collect();
    let n = a.cols.tracks.len();
    let fills = |a: ContentAlign| matches!(a, ContentAlign::Normal | ContentAlign::Stretch);
    let col_stretch = fills(st.justify_content);
    let columns = (st.justify_content, st.safeties.of(Property::JustifyContent));
    let lines = (st.align_content, st.safeties.of(Property::AlignContent));
    let (sizes, col_x): (Vec<f32>, Vec<f32>) = match sub.cols.as_ref().and_then(|c| c.at.as_ref()) {
        Some(at) => {
            tell_subgrids(ctx, &a);
            at.iter().map(|(x, w)| (*w, *x)).unzip()
        }
        None => {
            let needs = column_needs(ctx, b, &a, width, depth);
            let room = Room::Px(width);
            let sizes = tracks::size(&a.cols.tracks, &needs, column_gap, room, col_stretch);
            let sides = Sides::across(st.rtl, st.rtl);
            let at = offsets(&sizes, column_gap, Some(width), columns, sides);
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

    // Lay out each item in its cell's width. How tall the cells are is only
    // known where the rows are of a fixed size.
    let tall = |c: &Cell| -> Option<f32> {
        let rows = a.rows.tracks.get(c.row..c.row + c.rows)?;
        let all: Option<f32> = rows.iter().map(Track::fixed).sum();
        all.filter(|_| sub.rows.is_none())
            .map(|h| h + row_gap * (c.rows - 1) as f32)
    };
    let mut boxes: Vec<(LayoutBox, f32, f32)> = Vec::new();
    for (it, c) in a.items.iter().zip(&a.cells) {
        let last = c.col + c.cols - 1;
        let left = col_x[c.col];
        let w = col_x[last] + sizes[last] - left;
        ctx.heights.borrow_mut().push(tall(c));
        let (lb, dx) = match it {
            BuildChild::Block(cb) if cb.anon_table => {
                (layout_block(ctx, cb, 0.0, w, 0.0, depth + 1, None), 0.0)
            }
            BuildChild::Block(cb) => layout_item(ctx, cb, st, w, depth),
            BuildChild::Inline(inl) => (flex::text_item(ctx, inl, b.node, w), 0.0),
        };
        ctx.heights.borrow_mut().pop();
        boxes.push((lb, left + dx, w));
    }

    // Items that share a baseline are moved down to it.
    let mut shims = vec![0.0f32; boxes.len()];
    // How high each group reaches, and who is in it, how high each.
    type Group = (f32, Vec<(usize, f32)>);
    let mut groups: std::collections::BTreeMap<(bool, usize), Group> = Default::default();
    for (i, ((lb, ..), c)) in boxes.iter().zip(&a.cells).enumerate() {
        let Some(ist) = lb.node.map(|n| ctx.style(n)) else {
            continue;
        };
        let last = match ist.align_self.unwrap_or(st.align_items) {
            ItemAlign::Baseline => false,
            ItemAlign::LastBaseline => true,
            _ => continue,
        };
        if ist.margin[0] == Size::Auto || ist.margin[2] == Size::Auto {
            continue;
        }
        let (above, below) = flex::baselines(lb, last);
        let (row, d) = if last {
            (c.row + c.rows - 1, below)
        } else {
            (c.row, above)
        };
        let g = groups.entry((last, row)).or_default();
        g.0 = g.0.max(d);
        g.1.push((i, d));
    }
    for (most, all) in groups.values() {
        for (i, d) in all {
            shims[*i] = most - d;
        }
    }

    // How high each has to be, and in subgrids of its rows each of theirs.
    let mut needs = Vec::new();
    for ((((lb, ..), c), it), shim) in boxes.iter().zip(&a.cells).zip(&a.items).zip(&shims) {
        let mut add = |start: usize, span: usize, h: f32, least: Option<f32>| {
            needs.push(Need {
                start,
                span,
                least: least.unwrap_or(h).min(h),
                soft: least.is_none(),
                cut: false,
                min: h,
                max: h,
            });
        };
        match subgrid(ctx, it).filter(|(_, g)| is_sub(&g.template_rows)) {
            Some((node, _)) => {
                let ist = ctx.style(node);
                let (above, below) = edges(ist, width, false);
                let half = (sub_gap(ist, row_gap, width, false) - row_gap) / 2.0;
                add(c.row, c.rows, above + below, Some(above + below));
                let own = ctx.subgrids.borrow().get(&node).map(|s| s.needs.clone());
                for (row, rows, h) in own.unwrap_or_default() {
                    let a = if row == 0 { above } else { half };
                    let b = if row + rows == c.rows { below } else { half };
                    let h = (h + a + b).max(0.0);
                    add(c.row + row, rows, h, None);
                }
            }
            None => {
                let ist = lb.node.map(|n| ctx.style(n));
                let all = lb.dims.margin_box().height;
                // One that is cut off can be as low as it has to be.
                let small = ist.filter(|s| {
                    s.height == Size::Auto
                        && s.min_height == Size::Auto
                        && !size::shows_all(s)
                        && s.aspect_ratio.is_none()
                });
                let least = small.map(|_| all - lb.dims.content.height + shim);
                let least = least.or_else(|| {
                    let s =
                        ist.filter(|s| !ctx.is_image(lb.node.unwrap()) || s.height != Size::Auto)?;
                    let free = s.height == Size::Auto || s.height.is_relative();
                    if !free {
                        return Some(all + shim);
                    }
                    if s.min_height == Size::Auto {
                        return None;
                    }
                    // As low as `min-height` lets it be.
                    let w = lb.dims.content.width;
                    let own = lb.fit.natural;
                    let low = ctx.clamp_height(s, &s.sizes(w), 0.0, own, w);
                    Some(all - lb.dims.content.height + low + shim)
                });
                add(c.row, c.rows, all + shim, least);
            }
        }
    }
    if sub.rows.is_some() {
        if let Some(s) = ctx.subgrids.borrow_mut().get_mut(&b.node) {
            s.needs = needs.iter().map(|n| (n.start, n.span, n.min)).collect();
        }
    }
    let row_stretch = fills(st.align_content);
    let rows = &a.rows.tracks;
    let given = sub.rows.as_ref().and_then(|r| r.at.clone());
    let (row_h, row_y, total) = match given {
        Some(at) => {
            let total = at.last().map_or(0.0, |l| l.0 + l.1);
            let (y, h): (Vec<f32>, Vec<f32>) = at.into_iter().unzip();
            (h, y, total)
        }
        None => {
            let mut gap = row_gap;
            let mut row_h = row_sizes(rows, &needs, gap, fixed_h, row_stretch);
            let sum = |row_h: &[f32], gap: f32| {
                row_h.iter().sum::<f32>() + gap * (row_h.len() as f32 - 1.0).max(0.0)
            };
            let mut total = sum(&row_h, gap);
            let mut room = fixed_h;
            if let (None, Some(m)) = (fixed_h, min_h) {
                if total < m {
                    row_h = row_sizes(rows, &needs, gap, min_h, row_stretch);
                    total = sum(&row_h, gap);
                    room = min_h;
                }
            }
            // Percentages of a height that goes by the rows count now that
            // it is known.
            let part = st.grid.template_rows.contains('%') || st.grid.auto_rows.contains('%');
            if around.is_none() && (part || st.row_gap.is_relative()) {
                let h = fixed_h.unwrap_or(total);
                let again = arrange(ctx, b, Some(width), Some(h));
                gap = st.gaps(width, Some(h)).0;
                if again.rows.tracks.len() == rows.len() {
                    row_h = row_sizes(&again.rows.tracks, &needs, gap, Some(h), row_stretch);
                    room = Some(h);
                }
            }
            let row_y = offsets(&row_h, gap, room, lines, Sides::DOWN);
            (row_h, row_y, total)
        }
    };
    // What scripts read back: every track's size, and the lines' names.
    let list = |sizes: &[f32], axis: &Axis, own: &str, sub: bool| {
        let mut all = sizes.to_vec();
        for i in &axis.gone {
            all.insert(*i, 0.0);
        }
        let sizes = &all[..];
        let written = if axis.gone.is_empty() {
            &axis.names
        } else {
            &axis.shown
        };
        let names = |i: usize| {
            let implied =
                |n: &&String| !(own == "none" || own.is_empty()) || !n.ends_with(['t', 'd']);
            let l: Vec<&str> = written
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
    if let Some(t) = ctx.told.borrow_mut().last_mut() {
        t.tracks.push((b.node, used));
    }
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
        let (new, dx) = layout_item(ctx, cb, st, *w, depth);
        ctx.heights.borrow_mut().pop();
        *lb = new;
        *left = col_x[c.col] + dx;
    }
    let mut children = Vec::new();
    let all = boxes.into_iter().zip(&a.cells).zip(&a.items).zip(&shims);
    for ((((mut lb, mut left, w), c), item), shim) in all {
        let last = c.row + c.rows - 1;
        let top = row_y[c.row];
        let h = row_y[last] + row_h[last] - top;
        let mut dy = 0.0;
        if let (Some(n), BuildChild::Block(cb)) = (lb.node, item) {
            let ist = ctx.style(n);
            let how = ist.align_self.unwrap_or(st.align_items);
            let safety = match ist.align_self {
                Some(_) => ist.safeties.of(Property::AlignSelf),
                None => st.safeties.of(Property::AlignItems),
            };
            let auto = (ist.margin[0] == Size::Auto, ist.margin[2] == Size::Auto);
            // An item with height auto fills its row; pictures and boxes
            // with a shape keep it.
            let by_cell =
                |s: &Size| *s == Size::Auto || *s == Size::Key(crate::style::SizeKey::Stretch);
            let stretch = match how {
                ItemAlign::Stretch => !ctx.keeps_size(n),
                ItemAlign::Normal => ist.aspect_ratio.is_none() && !ctx.keeps_size(n),
                _ => false,
            };
            if stretch && by_cell(&ist.height) && auto == (false, false) && !cb.anon_table {
                let edges = lb.dims.margin_box().height - lb.dims.content.height;
                ctx.heights.borrow_mut().push(Some(h));
                let tall = (h - edges).max(0.0);
                let tall = ctx.clamp_height(ist, &ist.sizes(w), tall, lb.fit.natural, w);
                ctx.heights.borrow_mut().pop();
                super::fit_height(ctx, cb, &mut lb, tall, depth + 1);
            } else if super::by_height(ist) && ctx.keeps_size(n) {
                // Its width can follow from its height.
                ctx.heights.borrow_mut().push(Some(h));
                let (new, dx) = layout_item(ctx, cb, st, w, depth);
                ctx.heights.borrow_mut().pop();
                (lb, left) = (new, col_x[c.col] + dx);
            } else if !cb.anon_table && super::by_height(ist) {
                // Percentages of the cell's height.
                ctx.heights.borrow_mut().push(Some(h));
                let wanted = super::again_height(ctx, ist, &lb, w);
                ctx.heights.borrow_mut().pop();
                super::fit_height(ctx, cb, &mut lb, wanted, depth + 1);
            }
            let free = h - lb.dims.margin_box().height;
            dy = match auto {
                (true, true) if free > 0.0 => free / 2.0,
                (true, false) if free > 0.0 => free,
                (false, true) if free > 0.0 => 0.0,
                _ if how == ItemAlign::Baseline => *shim,
                _ if how == ItemAlign::LastBaseline => free - shim,
                _ => align::item(how, safety, Sides::DOWN).offset(free),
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
        // Relative offsets are parts of the cell.
        ctx.heights.borrow_mut().push(Some(h));
        super::place_positioned_item(ctx, &mut lb, w);
        ctx.heights.borrow_mut().pop();
        children.push(lb);
    }
    // Between which lines absolutely positioned children are placed; from
    // the edge of the padding on where they don't say.
    let pad = |i: usize| st.padding[i].resolve_size(width).unwrap_or(0.0);
    let height = fixed_h.unwrap_or(total);
    let mut areas = Vec::new();
    for (node, [c, r]) in &a.beside {
        let span = |l: &[Option<usize>; 2], at: &[f32], size: &[f32], from: f32, to: f32| {
            let n = size.len();
            let begin = l[0].map_or(from, |i| match i {
                _ if n == 0 => 0.0,
                i if i == n => at[n - 1] + size[n - 1],
                i => at[i],
            });
            let end = l[1].map_or(to, |i| match i {
                0 => at.first().copied().unwrap_or(0.0),
                i => at[i - 1] + size[i - 1],
            });
            (begin, (end - begin).max(0.0))
        };
        let (before, after) = if st.rtl {
            (pad(1), pad(3))
        } else {
            (pad(3), pad(1))
        };
        let (cx, cw) = span(c, &col_x, &sizes, -before, width + after);
        let (ry, rh) = span(r, &row_y, &row_h, -pad(0), height + pad(2));
        let left = if st.rtl { x + width - cx - cw } else { x + cx };
        areas.push((*node, [left, y + ry, cw, rh]));
    }
    let natural = match fixed_h {
        Some(_) if sub.rows.is_none() => {
            let rows = row_sizes(&a.rows.tracks, &needs, row_gap, None, false);
            rows.iter().sum::<f32>() + row_gap * rows.len().saturating_sub(1) as f32
        }
        _ => total,
    };
    GridOutput {
        children,
        natural,
        areas,
        content_height: if row_h.is_empty() { 0.0 } else { total },
        notes,
    }
}

/// Lay out one item in a cell `w` wide, and say how far from the side where
/// columns begin its margin box goes. The cell's height is on the list of
/// heights if it is known.
fn layout_item(
    ctx: &Ctx,
    cb: &BuildBlock,
    container: &ComputedStyle,
    w: f32,
    depth: usize,
) -> (LayoutBox, f32) {
    let ist = ctx.style(cb.node);
    let justify = ist.justify_self.unwrap_or(container.justify_items);
    let safety = match ist.justify_self {
        Some(_) => ist.safeties.of(Property::JustifySelf),
        None => container.safeties.of(Property::JustifyItems),
    };
    let auto = (ist.margin[3] == Size::Auto, ist.margin[1] == Size::Auto);
    // How far from the left (or for the other direction, the right).
    let place = |lb: &LayoutBox| {
        let free = w - lb.dims.margin_box().width;
        let at = match auto {
            // Without room for them, auto margins are nothing.
            (true, true) if free > 0.0 => free / 2.0,
            (true, false) if free > 0.0 => free,
            (false, true) if free > 0.0 => 0.0,
            _ => align::item(justify, safety, Sides::across(container.rtl, ist.rtl)).offset(free),
        };
        if container.rtl {
            free - at
        } else {
            at
        }
    };
    if ctx.keeps_size(cb.node) {
        // Pictures and small controls keep their own size. Auto margins were
        // already worked out against the cell.
        let lb = layout_block(ctx, cb, 0.0, w, 0.0, depth + 1, None);
        let dx = if auto.0 || auto.1 { 0.0 } else { place(&lb) };
        return (lb, dx);
    }
    let sz = ist.sizes(w);
    let room = (w, size::free_width(ist, w));
    let of = |s: &Size| size::width_for(ctx, cb, s, room, depth + 1);
    let stretch = match justify {
        ItemAlign::Stretch => true,
        ItemAlign::Normal => ist.aspect_ratio.is_none(),
        _ => false,
    };
    let align = ist.align_self.unwrap_or(container.align_items);
    let mut by_ratio = false;
    let content = of(&sz.width)
        .or_else(|| (stretch && auto == (false, false)).then_some(room.1.max(0.0)))
        .or_else(|| {
            by_ratio = ist.aspect_ratio.is_some();
            let h = size::width_from_height(ctx, cb, &sz, w, depth + 1);
            h.or_else(|| {
                // As high as its cell, if that is known.
                let up = ist.margin[0] != Size::Auto && ist.margin[2] != Size::Auto;
                if !by_ratio || !up || align != ItemAlign::Stretch || sz.height != Size::Auto {
                    return None;
                }
                let h = ctx.height_for(ist, &Size::Key(crate::style::SizeKey::Stretch), w)?;
                size::ratio_width(ist, w, ctx.clamp_height(ist, &sz, h, h, w))
            })
        });
    let content = content
        .or_else(|| of(&Size::Key(crate::style::SizeKey::Fit)))
        .unwrap_or(0.0);
    let content = size::clamp_width(ctx, cb, &sz, content, room, by_ratio, depth + 1);
    let lb = layout_block(
        ctx,
        cb,
        0.0,
        w,
        0.0,
        depth + 1,
        Some((content, format!("set by its grid cell ({} wide)", px(w)))),
    );
    let dx = place(&lb);
    (lb, dx)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn units(width: f32) -> Units {
        Units {
            size: Some(width),
            fill: Some(width),
            least: 0.0,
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
        assert_eq!(three.place("-5", "auto"), (Some(-1), 1));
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
        assert_eq!(a.place("col 1", "span col 2"), (Some(1), 4));
        // Lines after the last one have every name.
        assert_eq!(a.place("nowhere", "nowhere"), (Some(5), 1));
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
        assert_eq!(a.place("2000000000", "auto").0, Some(MAX_LINES as i32 - 1));
        assert_eq!(a.place("span 2000000000", "auto").1, MAX_SPAN);
        assert!(a.place("-2000000000", "auto").0 >= Some(-(MAX_LINES as i32)));
        assert!(axis("repeat(999, 1fr 1fr)", &units(100.0), 0.0).is_none());
    }
}
