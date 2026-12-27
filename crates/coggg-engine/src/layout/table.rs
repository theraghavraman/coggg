//! Table layout (CSS 2.1 chapter 17).
//!
//! A table element (or an anonymous table around stray table parts) is
//! turned into a grid: captions, columns from `<col>`/`<colgroup>`, row
//! groups (header groups first, footer groups last), rows and cells with
//! `colspan`/`rowspan`. Column widths come from the automatic layout
//! algorithm (each cell's min-content and max-content widths, spanning cells
//! spread over their columns, then the table width shared out) or, with
//! `table-layout: fixed`, from the first row. Rows are as tall as their
//! tallest cell; cells are stretched to their rows and their content is
//! placed by `vertical-align`. Both border models are supported: separated
//! borders with `border-spacing`, and collapsed borders with the CSS 2.1
//! conflict-resolution rules.
//!
//! Every decision is written into the boxes' notes for the inspector.

use super::{
    horizontal_extras, inline, layout_block, size::asked_width, BoxKind, BuildBlock, BuildChild,
    Ctx, Dimensions, Edges, InlineItem, Layer, LayoutBox, Rect,
};
use crate::css::values::Color;
use crate::dom::NodeId;
use crate::style::{format_px as px, BorderStyle, ComputedStyle, Display, Size, VerticalAlign};

/// Where a table's parts come from.
pub(crate) enum TableSrc<'a> {
    /// A `display: table` element.
    Element(&'a BuildBlock),
    /// Stray table parts in a block container: an anonymous table whose
    /// style comes from `parent`.
    Anonymous {
        parent: NodeId,
        children: &'a [BuildChild],
    },
}

impl<'a> TableSrc<'a> {
    fn node(&self) -> Option<NodeId> {
        match self {
            TableSrc::Element(b) => Some(b.node),
            TableSrc::Anonymous { .. } => None,
        }
    }
    fn style_node(&self) -> NodeId {
        match self {
            TableSrc::Element(b) => b.node,
            TableSrc::Anonymous { parent, .. } => *parent,
        }
    }
    fn children(&self) -> &'a [BuildChild] {
        match self {
            TableSrc::Element(b) => &b.children,
            TableSrc::Anonymous { children, .. } => children,
        }
    }
}

#[derive(Clone, Copy)]
enum CellSrc<'a> {
    /// A `display: table-cell` element.
    Element(&'a BuildBlock),
    /// A non-cell block in a row: wrapped in an anonymous cell.
    Wrapped(&'a BuildBlock),
    /// Several things in a row that aren't cells, one after the other: they
    /// share an anonymous cell. With the row or table they are in, and the
    /// index there of the first one.
    Loose(&'a [BuildChild], NodeId, usize),
    /// Text directly in a row or table: an anonymous cell; `style` is the
    /// element whose style the text uses for its strut.
    Inline(&'a [InlineItem], NodeId),
}

struct Cell<'a> {
    src: CellSrc<'a>,
    row: usize,
    col: usize,
    colspan: usize,
    rowspan: usize,
}

impl Cell<'_> {
    fn node(&self) -> Option<NodeId> {
        match self.src {
            CellSrc::Element(b) => Some(b.node),
            _ => None,
        }
    }
}

struct Row {
    node: Option<NodeId>,
    group: usize,
}

struct Group {
    node: Option<NodeId>,
    rows: std::ops::Range<usize>,
}

struct Column {
    /// Specified width from a `<col>`/`<colgroup>` (or `display:
    /// table-column`) element.
    width: Option<Size>,
}

/// The table's structure, built from its box tree.
struct Grid<'a> {
    captions: Vec<&'a BuildBlock>,
    columns: Vec<Column>,
    groups: Vec<Group>,
    rows: Vec<Row>,
    cells: Vec<Cell<'a>>,
    ncols: usize,
}

fn span_attr(ctx: &Ctx, n: NodeId, name: &str, default: usize, max: usize) -> usize {
    ctx.doc
        .element(n)
        .and_then(|e| e.attr(name))
        .and_then(|v| {
            v.trim()
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect::<String>()
                .parse::<usize>()
                .ok()
        })
        .map(|v| v.min(max))
        .unwrap_or(default)
}

fn display_of(ctx: &Ctx, b: &BuildBlock) -> Display {
    ctx.style(b.node).display
}

/// Collect captions, columns, row groups, rows and cells.
fn build_grid<'a>(ctx: &Ctx, src: &TableSrc<'a>) -> Grid<'a> {
    let mut captions = Vec::new();
    let mut columns = Vec::new();
    // (group node, kind order, rows: each row = (row node, cells))
    type RowSrc<'b> = (Option<NodeId>, Vec<CellSrc<'b>>);
    let mut heads: Vec<(Option<NodeId>, Vec<RowSrc<'a>>)> = Vec::new();
    let mut bodies: Vec<(Option<NodeId>, Vec<RowSrc<'a>>)> = Vec::new();
    let mut foots: Vec<(Option<NodeId>, Vec<RowSrc<'a>>)> = Vec::new();
    // Rows and cells that sit directly in the table go into anonymous body
    // groups, one per consecutive run.
    let style_node = src.style_node();

    fn row_cells<'b>(ctx: &Ctx, row: &'b BuildBlock) -> Vec<CellSrc<'b>> {
        let mut cells = Vec::new();
        let mut loose = None;
        for (i, c) in row.children.iter().enumerate() {
            match c {
                BuildChild::Block(cb) if display_of(ctx, cb) == Display::TableCell => {
                    if let Some(from) = loose.take() {
                        cells.push(loose_cell(row.node, &row.children, from, i));
                    }
                    cells.push(CellSrc::Element(cb))
                }
                _ => {
                    loose.get_or_insert(i);
                }
            }
        }
        if let Some(from) = loose {
            cells.push(loose_cell(
                row.node,
                &row.children,
                from,
                row.children.len(),
            ));
        }
        cells
    }

    fn group_rows<'b>(ctx: &Ctx, g: &'b BuildBlock) -> Vec<(Option<NodeId>, Vec<CellSrc<'b>>)> {
        let mut rows: Vec<(Option<NodeId>, Vec<CellSrc<'b>>)> = Vec::new();
        let mut anon: Option<Vec<CellSrc<'b>>> = None;
        let mut loose = None;
        for (i, c) in g.children.iter().enumerate() {
            let part = matches!(c, BuildChild::Block(b)
                if matches!(display_of(ctx, b), Display::TableRow | Display::TableCell));
            if !part {
                loose.get_or_insert(i);
                continue;
            }
            if let Some(from) = loose.take() {
                anon.get_or_insert_with(Vec::new)
                    .push(loose_cell(g.node, &g.children, from, i));
            }
            match c {
                BuildChild::Block(rb) if display_of(ctx, rb) == Display::TableRow => {
                    if let Some(cells) = anon.take() {
                        rows.push((None, cells));
                    }
                    rows.push((Some(rb.node), row_cells(ctx, rb)));
                }
                BuildChild::Block(cb) if display_of(ctx, cb) == Display::TableCell => {
                    anon.get_or_insert_with(Vec::new).push(CellSrc::Element(cb));
                }
                _ => {}
            }
        }
        if let Some(from) = loose {
            anon.get_or_insert_with(Vec::new).push(loose_cell(
                g.node,
                &g.children,
                from,
                g.children.len(),
            ));
        }
        if let Some(cells) = anon.take() {
            rows.push((None, cells));
        }
        rows
    }

    let mut loose: Option<Vec<RowSrc<'a>>> = None;
    let mut loose_cells: Option<Vec<CellSrc<'a>>> = None;
    let flush_cells = |loose: &mut Option<Vec<RowSrc<'a>>>,
                       cells: &mut Option<Vec<CellSrc<'a>>>| {
        if let Some(c) = cells.take() {
            loose.get_or_insert_with(Vec::new).push((None, c));
        }
    };
    let children = src.children();
    let mut run = None;
    for (i, child) in children.iter().enumerate() {
        let part = matches!(child, BuildChild::Block(b)
            if display_of(ctx, b).is_table_part());
        if !part {
            run.get_or_insert(i);
            continue;
        }
        if let Some(from) = run.take() {
            loose_cells
                .get_or_insert_with(Vec::new)
                .push(loose_cell(style_node, children, from, i));
        }
        match child {
            BuildChild::Block(b) => {
                let d = display_of(ctx, b);
                match d {
                    Display::TableCaption => captions.push(&**b),
                    Display::TableColumn => {
                        let span = span_attr(ctx, b.node, "span", 1, 1000).max(1);
                        for _ in 0..span {
                            columns.push(Column {
                                width: Some(ctx.style(b.node).width.clone()),
                            });
                        }
                    }
                    Display::TableColumnGroup => {
                        let cols: Vec<&BuildBlock> = b
                            .children
                            .iter()
                            .filter_map(|c| match c {
                                BuildChild::Block(cb)
                                    if display_of(ctx, cb) == Display::TableColumn =>
                                {
                                    Some(&**cb)
                                }
                                _ => None,
                            })
                            .collect();
                        if cols.is_empty() {
                            let span = span_attr(ctx, b.node, "span", 1, 1000).max(1);
                            for _ in 0..span {
                                columns.push(Column {
                                    width: Some(ctx.style(b.node).width.clone()),
                                });
                            }
                        } else {
                            for c in cols {
                                let span = span_attr(ctx, c.node, "span", 1, 1000).max(1);
                                let w = match &ctx.style(c.node).width {
                                    Size::Auto => &ctx.style(b.node).width,
                                    w => w,
                                };
                                for _ in 0..span {
                                    columns.push(Column {
                                        width: Some(w.clone()),
                                    });
                                }
                            }
                        }
                    }
                    d if d.is_row_group() => {
                        flush_cells(&mut loose, &mut loose_cells);
                        if let Some(rows) = loose.take() {
                            bodies.push((None, rows));
                        }
                        let rows = group_rows(ctx, b);
                        match d {
                            Display::TableHeaderGroup => heads.push((Some(b.node), rows)),
                            Display::TableFooterGroup => foots.push((Some(b.node), rows)),
                            _ => bodies.push((Some(b.node), rows)),
                        }
                    }
                    Display::TableRow => {
                        flush_cells(&mut loose, &mut loose_cells);
                        loose
                            .get_or_insert_with(Vec::new)
                            .push((Some(b.node), row_cells(ctx, b)));
                    }
                    Display::TableCell => {
                        loose_cells
                            .get_or_insert_with(Vec::new)
                            .push(CellSrc::Element(b));
                    }
                    _ => {}
                }
            }
            BuildChild::Inline(_) => {}
        }
    }
    if let Some(from) = run {
        loose_cells.get_or_insert_with(Vec::new).push(loose_cell(
            style_node,
            children,
            from,
            children.len(),
        ));
    }
    flush_cells(&mut loose, &mut loose_cells);
    if let Some(rows) = loose.take() {
        bodies.push((None, rows));
    }

    // Place cells on the grid, honouring colspan and rowspan.
    let mut groups = Vec::new();
    let mut rows = Vec::new();
    let mut cells = Vec::new();
    let mut ncols = columns.len();
    for (gnode, grows) in heads.into_iter().chain(bodies).chain(foots) {
        let start = rows.len();
        let nrows = grows.len();
        // occupied[r][c] for rows of this group (rowspan stops at the end of
        // the group).
        let mut occupied: Vec<Vec<bool>> = vec![Vec::new(); nrows];
        for (ri, (rnode, rcells)) in grows.into_iter().enumerate() {
            let gi = groups.len();
            rows.push(Row {
                node: rnode,
                group: gi,
            });
            let mut col = 0;
            for csrc in rcells {
                while occupied[ri].get(col).copied().unwrap_or(false) {
                    col += 1;
                }
                let (colspan, rowspan) = match csrc {
                    CellSrc::Element(b) => {
                        let cs = span_attr(ctx, b.node, "colspan", 1, 1000).max(1);
                        let rs = span_attr(ctx, b.node, "rowspan", 1, 65534);
                        // rowspan=0 spans to the end of the group.
                        let rs = if rs == 0 { nrows - ri } else { rs };
                        (cs, rs.min(nrows - ri).max(1))
                    }
                    _ => (1, 1),
                };
                for row in occupied.iter_mut().skip(ri).take(rowspan) {
                    if row.len() < col + colspan {
                        row.resize(col + colspan, false);
                    }
                    for slot in row.iter_mut().skip(col).take(colspan) {
                        *slot = true;
                    }
                }
                cells.push(Cell {
                    src: csrc,
                    row: start + ri,
                    col,
                    colspan,
                    rowspan,
                });
                col += colspan;
                ncols = ncols.max(col);
            }
        }
        for r in &occupied {
            ncols = ncols.max(r.len());
        }
        groups.push(Group {
            node: gnode,
            rows: start..start + nrows,
        });
    }
    while columns.len() < ncols {
        columns.push(Column { width: None });
    }
    Grid {
        captions,
        columns,
        groups,
        rows,
        cells,
        ncols,
    }
}

// ---------------------------------------------------------------------------
// Collapsed borders

#[derive(Clone, Copy, Debug)]
struct EdgeBorder {
    width: f32,
    style: BorderStyle,
    color: Color,
}

fn style_rank(s: BorderStyle) -> u8 {
    match s {
        BorderStyle::Double => 7,
        BorderStyle::Solid => 6,
        BorderStyle::Dashed => 5,
        BorderStyle::Dotted => 4,
        BorderStyle::Ridge => 3,
        BorderStyle::Outset => 2,
        BorderStyle::Groove => 1,
        _ => 0,
    }
}

fn side_border(st: &ComputedStyle, side: usize) -> EdgeBorder {
    EdgeBorder {
        width: if st.border_style[side].is_visible() {
            st.border_width[side]
        } else {
            0.0
        },
        style: st.border_style[side],
        color: st.border_color[side],
    }
}

/// CSS 2.1 §17.6.2.1: pick the winning border among candidates, which are
/// given most-important element type first (cell, row, row group, table),
/// and within a type left/top first.
fn resolve(cands: &[EdgeBorder]) -> (EdgeBorder, &'static str) {
    if let Some(h) = cands.iter().find(|c| c.style == BorderStyle::Hidden) {
        return (
            EdgeBorder { width: 0.0, ..*h },
            "a hidden border wins over all others",
        );
    }
    let mut best: Option<EdgeBorder> = None;
    let mut why = "the only border";
    for c in cands {
        if c.style == BorderStyle::None || c.width <= 0.0 {
            continue;
        }
        match best {
            None => best = Some(*c),
            Some(b) => {
                if c.width > b.width {
                    best = Some(*c);
                    why = "the wider border wins";
                } else if c.width == b.width && style_rank(c.style) > style_rank(b.style) {
                    best = Some(*c);
                    why = "same width: the stronger style wins";
                } else if c.width == b.width {
                    why = "same width and style: the cell's border beats row, group and table";
                }
            }
        }
    }
    match best {
        Some(b) => (b, why),
        None => (
            EdgeBorder {
                width: 0.0,
                style: BorderStyle::None,
                color: Color::TRANSPARENT,
            },
            "no visible border",
        ),
    }
}

// ---------------------------------------------------------------------------
// Intrinsic widths

/// (min, max) content widths of a cell's border box (padding and borders
/// included), and whether its width was fixed by the `width` property.
fn cell_intrinsic(
    ctx: &Ctx,
    cell: &Cell,
    borders: [f32; 4],
    depth: usize,
) -> (f32, f32, Option<Size>) {
    match cell.src {
        CellSrc::Element(b) => {
            let st = ctx.style(b.node);
            let pad = st.padding[1].resolve_size(0.0).unwrap_or(0.0)
                + st.padding[3].resolve_size(0.0).unwrap_or(0.0);
            let extras = pad + borders[1] + borders[3];
            let min = asked_width(ctx, b, false, depth + 1) + extras;
            let mut max = asked_width(ctx, b, true, depth + 1).max(min - extras) + extras;
            let width = st.sizes(0.0).width;
            let spec = Some(width.clone()).filter(|w| *w != Size::Auto && !w.is_key());
            if let Size::Px(w) = width {
                max = max.max(min).max(w + extras);
                // A fixed width is also a floor, like browsers do.
                return (min.max(w + extras), max, spec);
            }
            (min, max.max(min), spec)
        }
        CellSrc::Wrapped(b) => {
            let st = ctx.style(b.node);
            let (ex, m) = horizontal_extras(st, 0.0);
            let min = asked_width(ctx, b, false, depth + 1) + ex + m;
            let max = asked_width(ctx, b, true, depth + 1) + ex + m;
            (min, max.max(min), None)
        }
        CellSrc::Loose(children, node, from) => {
            let b = loose_block(children, node, from);
            let min = asked_width(ctx, &b, false, depth + 1);
            (min, asked_width(ctx, &b, true, depth + 1).max(min), None)
        }
        CellSrc::Inline(items, _) => {
            let min = inline::min_content_width(ctx, items);
            let max = super::flex::inline_max_width(ctx, items, cell_style_node(cell));
            (min, max.max(min), None)
        }
    }
}

fn cell_style_node(cell: &Cell) -> NodeId {
    match cell.src {
        CellSrc::Element(b) | CellSrc::Wrapped(b) => b.node,
        CellSrc::Inline(_, n) | CellSrc::Loose(_, n, _) => n,
    }
}

/// The anonymous cell around `children[from..to]` of a row or table.
fn loose_cell(b_node: NodeId, children: &[BuildChild], from: usize, to: usize) -> CellSrc<'_> {
    match &children[from..to] {
        [BuildChild::Block(b)] => CellSrc::Wrapped(b),
        [BuildChild::Inline(items)] => CellSrc::Inline(items, b_node),
        several => CellSrc::Loose(several, b_node, from),
    }
}

fn loose_block(children: &[BuildChild], node: NodeId, from: usize) -> BuildBlock {
    BuildBlock {
        node,
        children: children.to_vec(),
        anon_table: false,
        anon_cell: Some(from),
    }
}

/// Per-column (min, max, fixed px, percent) from the cells.
struct ColumnMeasures {
    min: Vec<f32>,
    max: Vec<f32>,
    fixed: Vec<Option<f32>>,
    percent: Vec<Option<f32>>,
    /// Which cell set each column's min and max (for the inspector).
    min_from: Vec<Option<NodeId>>,
}

fn measure_columns(
    ctx: &Ctx,
    grid: &Grid,
    cell_borders: &[[f32; 4]],
    hs: f32,
    depth: usize,
) -> ColumnMeasures {
    let n = grid.ncols;
    let mut m = ColumnMeasures {
        min: vec![0.0; n],
        max: vec![0.0; n],
        fixed: vec![None; n],
        percent: vec![None; n],
        min_from: vec![None; n],
    };
    for (i, col) in grid.columns.iter().enumerate() {
        match col.width {
            Some(Size::Px(w)) => {
                m.fixed[i] = Some(w);
                m.max[i] = m.max[i].max(w);
            }
            Some(Size::Percent(p)) => m.percent[i] = Some(p),
            _ => {}
        }
    }
    let mut spanning = Vec::new();
    for (ci, cell) in grid.cells.iter().enumerate() {
        let (min, max, spec) = cell_intrinsic(ctx, cell, cell_borders[ci], depth);
        if cell.colspan == 1 {
            let c = cell.col;
            if min > m.min[c] {
                m.min[c] = min;
                m.min_from[c] = cell.node();
            }
            m.max[c] = m.max[c].max(max);
            match spec {
                Some(Size::Px(_)) => {
                    let w = max.max(min);
                    m.fixed[c] = Some(m.fixed[c].map_or(w, |f| f.max(w)));
                }
                Some(Size::Percent(p)) => {
                    m.percent[c] = Some(m.percent[c].map_or(p, |q| q.max(p)));
                }
                _ => {}
            }
        } else {
            spanning.push((cell.col, cell.colspan, min, max));
        }
    }
    for i in 0..n {
        m.max[i] = m.max[i].max(m.min[i]);
    }
    // Spanning cells: widen their columns so the cell fits, spreading the
    // extra in proportion to the columns' max widths (evenly if all zero).
    spanning.sort_by_key(|s| s.1);
    for (col, span, min, max) in spanning {
        let end = (col + span).min(n);
        let cols = col..end;
        let spacing = hs * (span.saturating_sub(1)) as f32;
        let cur_min: f32 = m.min[cols.clone()].iter().sum::<f32>() + spacing;
        let cur_max: f32 = m.max[cols.clone()].iter().sum::<f32>() + spacing;
        let weights: Vec<f32> = m.max[cols.clone()].to_vec();
        let wsum: f32 = weights.iter().sum();
        let k = cols.len().max(1) as f32;
        if min > cur_min {
            let extra = min - cur_min;
            for (j, c) in cols.clone().enumerate() {
                let share = if wsum > 0.0 {
                    weights[j] / wsum
                } else {
                    1.0 / k
                };
                m.min[c] += extra * share;
                m.max[c] = m.max[c].max(m.min[c]);
            }
        }
        let cur_max = cur_max.max(m.min[cols.clone()].iter().sum::<f32>() + spacing);
        if max > cur_max {
            let extra = max - cur_max;
            for (j, c) in cols.enumerate() {
                let share = if wsum > 0.0 {
                    weights[j] / wsum
                } else {
                    1.0 / k
                };
                m.max[c] += extra * share;
            }
        }
    }
    m
}

/// Table (min, max) width of its border box, for when the table itself is
/// inside something being measured (a cell, a flex item).
pub(crate) fn table_intrinsic(ctx: &Ctx, src: &TableSrc, depth: usize) -> (f32, f32) {
    if depth > crate::html::MAX_DEPTH {
        return (0.0, 0.0);
    }
    let st = ctx.style(src.style_node());
    let grid = build_grid(ctx, src);
    let (hs, _) = spacing(st);
    let borders = separated_cell_borders(ctx, &grid);
    let m = measure_columns(ctx, &grid, &borders, hs, depth + 1);
    let gaps = if grid.ncols > 0 {
        hs * (grid.ncols + 1) as f32
    } else {
        0.0
    };
    let extras = match src {
        TableSrc::Element(_) => {
            let (ex, _) = horizontal_extras(st, 0.0);
            ex
        }
        TableSrc::Anonymous { .. } => 0.0,
    };
    let min = m.min.iter().sum::<f32>() + gaps + extras;
    let max = m.max.iter().sum::<f32>() + gaps + extras;
    if let (TableSrc::Element(_), Size::Px(w)) = (src, &st.width) {
        return (min.max(*w), max.max(*w).max(min));
    }
    (min, max)
}

fn spacing(st: &ComputedStyle) -> (f32, f32) {
    if st.border_collapse {
        (0.0, 0.0)
    } else {
        st.border_spacing
    }
}

fn separated_cell_borders(ctx: &Ctx, grid: &Grid) -> Vec<[f32; 4]> {
    grid.cells
        .iter()
        .map(|c| match c.src {
            CellSrc::Element(b) => ctx.style(b.node).used_border(),
            _ => [0.0; 4],
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Layout

/// Natural height of a box's content (children and lines), measured from
/// its content top.
fn content_extent(lb: &LayoutBox) -> f32 {
    let top = lb.dims.content.y;
    let mut bottom = top;
    for k in lb.children.kids() {
        bottom = bottom.max(k.arc().dims.margin_box().bottom() + k.by().1);
    }
    for l in &lb.lines {
        bottom = bottom.max(l.rect.bottom());
    }
    bottom - top
}

/// Lay out a table. Returns the table box, or an anonymous wrapper box
/// (holding the captions and the table box) when the table has captions.
pub(crate) fn layout_table(
    ctx: &Ctx,
    src: TableSrc,
    cb_x: f32,
    cb_w: f32,
    y: f32,
    depth: usize,
    forced_width: Option<(f32, String)>,
) -> LayoutBox {
    let snode = src.style_node();
    let st = ctx.style(snode);
    let is_element = matches!(src, TableSrc::Element(_));
    let table_h = ctx.height_for(st, &st.height, cb_w).filter(|_| is_element);
    // A cell's own height depends on its row: percentages inside don't count.
    ctx.heights.borrow_mut().push(None);
    let mut table = layout_table_boxes(ctx, src, cb_x, cb_w, y, depth, forced_width, table_h);
    ctx.heights.borrow_mut().pop();
    table.fit.own = table.dims.content.height;
    table.fit.done = table.dims.content.height;
    table
}

#[allow(clippy::too_many_arguments)]
fn layout_table_boxes(
    ctx: &Ctx,
    src: TableSrc,
    cb_x: f32,
    cb_w: f32,
    y: f32,
    depth: usize,
    forced_width: Option<(f32, String)>,
    table_h: Option<f32>,
) -> LayoutBox {
    let snode = src.style_node();
    let st = ctx.style(snode);
    let is_element = matches!(src, TableSrc::Element(_));
    let grid = build_grid(ctx, &src);
    let collapse = st.border_collapse;
    let (hs, vs) = spacing(st);
    let mut notes = Vec::new();

    // --- borders --------------------------------------------------------
    let n = grid.ncols;
    let nrows = grid.rows.len();
    // Slot → cell index.
    let mut slot = vec![vec![None; n]; nrows];
    for (ci, c) in grid.cells.iter().enumerate() {
        for row in slot.iter_mut().skip(c.row).take(c.rowspan) {
            for s in row.iter_mut().skip(c.col).take(c.colspan) {
                *s = Some(ci);
            }
        }
    }
    let table_style = if is_element { Some(st) } else { None };
    // Used border widths and colours for each cell (collapsed model: half
    // of the resolved border on each side).
    let mut cell_borders: Vec<[f32; 4]> = separated_cell_borders(ctx, &grid);
    let mut cell_colors: Vec<Option<[Color; 4]>> = vec![None; grid.cells.len()];
    let mut cell_border_notes: Vec<Vec<String>> = vec![Vec::new(); grid.cells.len()];
    // Collapsed model: outer borders of the table box (half widths). The
    // table box takes the widest half for its size but paints nothing: each
    // cell on the edge paints its own outer border at full width, so a
    // border only shows beside the cell it belongs to.
    let mut table_outer = [0.0f32; 4];
    if collapse {
        let cell_style =
            |ci: usize| -> Option<&ComputedStyle> { grid.cells[ci].node().map(|nd| ctx.style(nd)) };
        let row_style = |r: usize| grid.rows[r].node.map(|nd| ctx.style(nd));
        let group_style = |r: usize| grid.groups[grid.rows[r].group].node.map(|nd| ctx.style(nd));
        let side_names = ["top", "right", "bottom", "left"];
        for (ci, c) in grid.cells.iter().enumerate() {
            let mut used = [0.0f32; 4];
            let mut colors = [Color::TRANSPARENT; 4];
            for side in 0..4 {
                let mut cands = Vec::new();
                if let Some(s) = cell_style(ci) {
                    cands.push(side_border(s, side));
                }
                // The neighbouring cell's opposite side.
                let opp = (side + 2) % 4;
                let neighbour = match side {
                    0 if c.row > 0 => slot[c.row - 1][c.col],
                    2 if c.row + c.rowspan < nrows => slot[c.row + c.rowspan][c.col],
                    3 if c.col > 0 => slot[c.row][c.col - 1],
                    1 if c.col + c.colspan < n => slot[c.row][c.col + c.colspan],
                    _ => None,
                };
                let outer = neighbour.is_none()
                    && match side {
                        0 => c.row == 0,
                        2 => c.row + c.rowspan >= nrows,
                        3 => c.col == 0,
                        _ => c.col + c.colspan >= n,
                    };
                if let Some(nb) = neighbour {
                    if let Some(s) = cell_style(nb) {
                        // Left/top neighbour comes first (it wins ties).
                        if side == 0 || side == 3 {
                            cands.insert(0, side_border(s, opp));
                        } else {
                            cands.push(side_border(s, opp));
                        }
                    }
                }
                // Rows: their top/bottom edges, and left/right at the table edge.
                let r_top = c.row;
                let r_bot = c.row + c.rowspan - 1;
                match side {
                    0 => {
                        if let Some(s) = row_style(r_top) {
                            cands.push(side_border(s, 0));
                        }
                        if r_top > 0 {
                            if let Some(s) = row_style(r_top - 1) {
                                cands.push(side_border(s, 2));
                            }
                        }
                        let g = grid.rows[r_top].group;
                        if grid.groups[g].rows.start == r_top {
                            if let Some(s) = group_style(r_top) {
                                cands.push(side_border(s, 0));
                            }
                        }
                    }
                    2 => {
                        if let Some(s) = row_style(r_bot) {
                            cands.push(side_border(s, 2));
                        }
                        let g = grid.rows[r_bot].group;
                        if grid.groups[g].rows.end == r_bot + 1 {
                            if let Some(s) = group_style(r_bot) {
                                cands.push(side_border(s, 2));
                            }
                        }
                    }
                    _ if outer => {
                        if let Some(s) = row_style(r_top) {
                            cands.push(side_border(s, side));
                        }
                        if let Some(s) = group_style(r_top) {
                            cands.push(side_border(s, side));
                        }
                    }
                    _ => {}
                }
                if outer {
                    if let Some(ts) = table_style {
                        cands.push(side_border(ts, side));
                    }
                }
                let (win, why) = resolve(&cands);
                used[side] = win.width / 2.0;
                colors[side] = win.color;
                if win.width > 0.0 && cands.len() > 1 {
                    cell_border_notes[ci].push(format!(
                        "Collapsed border-{}: {} wide ({} of {} candidates; {why}); {}",
                        side_names[side],
                        px(win.width),
                        if win.style == BorderStyle::Hidden {
                            "hidden"
                        } else {
                            "winner"
                        },
                        cands.len(),
                        if outer {
                            "on the table's edge, so this cell draws all of it"
                        } else {
                            "this cell draws half of it"
                        }
                    ));
                }
                if outer && table_outer[side] < win.width / 2.0 {
                    table_outer[side] = win.width / 2.0;
                }
            }
            cell_borders[ci] = used;
            cell_colors[ci] = Some(colors);
        }
        notes.push(
            "border-collapse: collapse: adjacent borders are merged by the CSS 2.1 conflict rules, and border-spacing and the table's padding are ignored".to_string(),
        );
    }

    // --- table box extras -------------------------------------------------
    let (pad, border, mut margin): ([f32; 4], [f32; 4], [Option<f32>; 4]) = if is_element {
        let pad: [f32; 4] = if collapse {
            [0.0; 4]
        } else {
            std::array::from_fn(|i| st.padding[i].resolve_size(cb_w).unwrap_or(0.0))
        };
        let border = if collapse {
            table_outer
        } else {
            st.used_border()
        };
        let margin: [Option<f32>; 4] = std::array::from_fn(|i| st.margin[i].resolve(cb_w));
        (pad, border, margin)
    } else {
        ([0.0; 4], [0.0; 4], [Some(0.0); 4])
    };
    let extras_h = pad[1] + pad[3] + border[1] + border[3];
    let gaps_h = if n > 0 { hs * (n + 1) as f32 } else { 0.0 };

    // --- column widths --------------------------------------------------
    let m = measure_columns(ctx, &grid, &cell_borders, hs, depth);
    let sum_min: f32 = m.min.iter().sum();
    let sum_max: f32 = m.max.iter().sum();
    let avail = cb_w - margin[1].unwrap_or(0.0) - margin[3].unwrap_or(0.0);
    let specified = if !is_element {
        None
    } else if let Some((w, _)) = &forced_width {
        Some(*w)
    } else {
        // The table's width is its border box (HTML's `box-sizing:
        // border-box` for tables), so subtract padding and borders.
        st.width.resolve_size(cb_w)
    };
    let fixed_layout = is_element && st.table_layout_fixed && specified.is_some();
    // Content width of the grid (columns plus spacing).
    let grid_min = sum_min + gaps_h;
    let grid_max = sum_max + gaps_h;
    let grid_w = match specified {
        Some(w) => {
            let inner = (w - extras_h).max(0.0);
            if fixed_layout {
                inner
            } else {
                inner.max(grid_min)
            }
        }
        None => (avail - extras_h).min(grid_max).max(grid_min),
    };
    let caption_min: f32 = grid
        .captions
        .iter()
        .map(|c| asked_width(ctx, c, false, depth + 1))
        .fold(0.0, f32::max);
    let grid_w = grid_w.max(caption_min - extras_h);
    let target = (grid_w - gaps_h).max(0.0);
    let mut widths = vec![0.0f32; n];
    if fixed_layout {
        // table-layout: fixed: widths from columns and the first row only.
        let mut set: Vec<Option<f32>> = grid
            .columns
            .iter()
            .map(|c| match c.width {
                Some(Size::Px(w)) => Some(w),
                Some(Size::Percent(p)) => Some(p / 100.0 * target),
                _ => None,
            })
            .collect();
        for c in grid.cells.iter().filter(|c| c.row == 0) {
            if let CellSrc::Element(b) = c.src {
                let cst = ctx.style(b.node);
                let ex = cst.padding[1].resolve_size(target).unwrap_or(0.0)
                    + cst.padding[3].resolve_size(target).unwrap_or(0.0);
                let w = cst.sizes(target).width.resolve_size(target);
                let w = w.map(|w| w + ex);
                if let Some(w) = w {
                    let per = w / c.colspan as f32;
                    for s in set.iter_mut().skip(c.col).take(c.colspan) {
                        if s.is_none() {
                            *s = Some(per);
                        }
                    }
                }
            }
        }
        let used: f32 = set.iter().flatten().sum();
        let free_cols = set.iter().filter(|s| s.is_none()).count();
        let rest = (target - used).max(0.0);
        for (w, s) in widths.iter_mut().zip(&set) {
            *w = s.unwrap_or(rest / free_cols.max(1) as f32);
        }
        let total: f32 = widths.iter().sum();
        if free_cols == 0 && total > 0.0 && total < target {
            for w in &mut widths {
                *w *= target / total;
            }
        }
        notes.push(format!(
            "table-layout: fixed: column widths come from the columns and the first row; {} column(s) without a width share the remaining {}",
            free_cols,
            px(rest)
        ));
    } else {
        // Percentage columns first, then the rest between min and max.
        let mut pct_used = 0.0;
        for (i, w) in widths.iter_mut().enumerate() {
            if let Some(p) = m.percent[i] {
                *w = (p / 100.0 * target).max(m.min[i]);
                pct_used += *w;
            }
        }
        let others: Vec<usize> = (0..n).filter(|&i| m.percent[i].is_none()).collect();
        let o_min: f32 = others.iter().map(|&i| m.min[i]).sum();
        let o_max: f32 = others.iter().map(|&i| m.max[i]).sum();
        let room = (target - pct_used).max(o_min);
        if room >= o_max {
            // Everyone gets their max; spread what's left over the auto
            // columns (or all columns when every column is fixed).
            let extra = room - o_max;
            let auto: Vec<usize> = others
                .iter()
                .copied()
                .filter(|&i| m.fixed[i].is_none())
                .collect();
            let pool = if auto.is_empty() { &others } else { &auto };
            let pool_max: f32 = pool.iter().map(|&i| m.max[i]).sum();
            for &i in &others {
                widths[i] = m.max[i];
            }
            for &i in pool {
                let share = if pool_max > 0.0 {
                    m.max[i] / pool_max
                } else {
                    1.0 / pool.len().max(1) as f32
                };
                widths[i] += extra * share;
            }
            if extra > 0.5 && !others.is_empty() {
                notes.push(format!(
                    "Every column got its max-content width, and the remaining {} was shared in proportion to those widths",
                    px(extra)
                ));
            }
        } else {
            // Between min and max: interpolate.
            let t = if o_max > o_min {
                (room - o_min) / (o_max - o_min)
            } else {
                0.0
            };
            for &i in &others {
                widths[i] = m.min[i] + (m.max[i] - m.min[i]) * t;
            }
            if !others.is_empty() {
                notes.push(format!(
                    "Not enough room for every column's max-content width ({} needed, {} available): each column got its min-content width plus {:.0}% of the difference",
                    px(o_max),
                    px(room),
                    t * 100.0
                ));
            }
        }
    }
    let col_x: Vec<f32> = {
        let mut xs = Vec::with_capacity(n);
        let mut acc = hs;
        for w in &widths {
            xs.push(acc);
            acc += w + hs;
        }
        xs
    };
    let grid_w = if n > 0 {
        widths.iter().sum::<f32>() + gaps_h
    } else {
        grid_w
    };

    // Margins: auto margins centre the table.
    let border_box_w = grid_w + extras_h;
    match (margin[3], margin[1]) {
        (None, None) => {
            let each = ((cb_w - border_box_w) / 2.0).max(0.0);
            margin[3] = Some(each);
            margin[1] = Some(each);
            notes.push(format!(
                "margin-left and margin-right are auto, so the table is centred with {} on each side",
                px(each)
            ));
        }
        (None, Some(r)) => margin[3] = Some((cb_w - border_box_w - r).max(0.0)),
        (Some(l), None) => margin[1] = Some(cb_w - border_box_w - l),
        _ => {}
    }
    let margin: [f32; 4] = margin.map(|v| v.unwrap_or(0.0));

    notes.insert(
        0,
        format!(
            "Table: {} column{} × {} row{}; {} layout; grid width {} (columns {} + spacing {})",
            n,
            if n == 1 { "" } else { "s" },
            nrows,
            if nrows == 1 { "" } else { "s" },
            if fixed_layout { "fixed" } else { "automatic" },
            px(grid_w),
            widths
                .iter()
                .map(|w| px(*w))
                .collect::<Vec<_>>()
                .join(" + "),
            px(gaps_h)
        ),
    );
    if let Some(w) = specified {
        notes.push(format!(
            "The table's width property asks for {} (border box){}",
            px(w),
            if w - extras_h < grid_min - 0.5 {
                format!(
                    ", but its columns need at least {}, so it is wider",
                    px(grid_min + extras_h)
                )
            } else {
                String::new()
            }
        ));
    } else if is_element {
        notes.push(format!(
            "Width is auto: the table is as wide as its columns' max-content widths ({}), but no wider than the containing block ({}) and no narrower than their min-content widths ({})",
            px(grid_max + extras_h),
            px(avail),
            px(grid_min + extras_h)
        ));
    }

    // --- captions above ---------------------------------------------------
    let outer_x = cb_x + margin[3];
    let mut cursor = y + margin[0];
    let mut caption_boxes = Vec::new();
    let cap_bottom = |c: &BuildBlock| ctx.style(c.node).caption_bottom;
    for c in grid.captions.iter().filter(|c| !cap_bottom(c)) {
        let mut lb = layout_block(ctx, c, outer_x, border_box_w, cursor, depth + 1, None);
        lb.notes.push(
            "Table caption: placed above the table (caption-side: top), as wide as the table"
                .into(),
        );
        cursor = lb.dims.margin_box().bottom();
        caption_boxes.push(lb);
    }
    let table_top = cursor;
    let content_x = outer_x + border[3] + pad[3];
    let content_y = table_top + border[0] + pad[0];

    let rtl = match &src {
        TableSrc::Element(b) => ctx.style(b.node).rtl,
        TableSrc::Anonymous { parent, .. } => ctx.style(*parent).rtl,
    };
    // --- cell content layout at final widths -------------------------------
    struct Laid {
        lb: LayoutBox,
        /// Baseline offset from the cell's border-box top.
        baseline: Option<f32>,
        /// Border-box height needed.
        height: f32,
    }
    let cell_w = |c: &Cell| -> f32 {
        let end = (c.col + c.colspan).min(n);
        widths[c.col..end].iter().sum::<f32>() + hs * (c.colspan.saturating_sub(1)) as f32
    };
    let mut laid: Vec<Laid> = Vec::with_capacity(grid.cells.len());
    for (ci, c) in grid.cells.iter().enumerate() {
        let w = cell_w(c);
        let left = col_x.get(c.col).copied().unwrap_or(0.0);
        let x = match rtl {
            true => content_x + grid_w - left - w,
            false => content_x + left,
        };
        let b = cell_borders[ci];
        let lb = match c.src {
            CellSrc::Element(bb) => {
                let cst = ctx.style(bb.node);
                let padh = cst.padding[1].resolve_size(grid_w).unwrap_or(0.0)
                    + cst.padding[3].resolve_size(grid_w).unwrap_or(0.0);
                let content_w = (w - padh - b[1] - b[3]).max(0.0);
                let sb = cst.used_border();
                let ml = cst.margin[3].resolve(grid_w).unwrap_or(0.0);
                let mt = cst.margin[0].resolve(grid_w).unwrap_or(0.0);
                let why = format!(
                    "set by the table: column{} {} {}",
                    if c.colspan > 1 { "s" } else { "" },
                    if c.colspan > 1 {
                        format!("{}–{}", c.col + 1, c.col + c.colspan)
                    } else {
                        format!("{}", c.col + 1)
                    },
                    if c.colspan > 1 {
                        format!("({} including spacing)", px(w))
                    } else {
                        format!("({} wide)", px(w))
                    }
                );
                let mut lb = layout_block(
                    ctx,
                    bb,
                    x + b[3] - sb[3] - ml,
                    grid_w,
                    0.0 + b[0] - sb[0] - mt,
                    depth + 1,
                    Some((content_w, why)),
                );
                lb.dims.border = Edges::from_array(b);
                lb.dims.margin = Edges::default();
                // The block layout applied `height` as an exact height; in a
                // table cell it is only a minimum.
                let natural = content_extent(&lb);
                let min_h = match cst.height {
                    Size::Px(h) => h,
                    _ => 0.0,
                };
                lb.dims.content.height = natural.max(min_h);
                // The table decides the cell's height (noted below).
                lb.notes.retain(|n| !n.starts_with("Height "));
                lb.border_colors = cell_colors[ci];
                lb.notes.append(&mut cell_border_notes[ci]);
                lb
            }
            CellSrc::Wrapped(bb) => {
                let inner = layout_block(ctx, bb, x, w, 0.0, depth + 1, None);
                let h = inner.dims.margin_box().bottom();
                LayoutBox {
                    node: None,
                    kind: BoxKind::Anonymous,
                    dims: Dimensions {
                        content: Rect::new(x, 0.0, w, h),
                        ..Default::default()
                    },
                    children: vec![inner].into(),
                    lines: Vec::new(),
                    marker: None,
                    notes: vec!["Anonymous table cell around a block that isn't a cell".into()],
                    flex_item: None,
                    border_colors: None,
                    layer: Layer::Normal,
                    stuck: (0.0, 0.0),
                    moved: (0.0, 0.0),
                    cut: (false, false),
                    rules: Vec::new(),
                    whole: Default::default(),
                    area: None,
                    fit: Default::default(),
                }
            }
            CellSrc::Loose(children, node, from) => {
                let b = loose_block(children, node, from);
                let why = "the width of its column".to_string();
                let mut lb = layout_block(ctx, &b, x, w, 0.0, depth + 1, Some((w, why)));
                lb.notes = vec!["Anonymous table cell around what isn't a cell".into()];
                lb
            }
            CellSrc::Inline(items, style) => {
                let mark = ctx.inline_mark();
                let (lines, h) = inline::layout_lines(ctx, items, style, x, 0.0, w, true);
                let blocks = ctx.take_inline_blocks(mark);
                LayoutBox {
                    node: None,
                    kind: BoxKind::Anonymous,
                    dims: Dimensions {
                        content: Rect::new(x, 0.0, w, h),
                        ..Default::default()
                    },
                    children: blocks.into(),
                    lines,
                    marker: None,
                    notes: vec!["Anonymous table cell around text".into()],
                    flex_item: None,
                    border_colors: None,
                    layer: Layer::Normal,
                    stuck: (0.0, 0.0),
                    moved: (0.0, 0.0),
                    cut: (false, false),
                    rules: Vec::new(),
                    whole: Default::default(),
                    area: None,
                    fit: super::Fit {
                        statics: ctx.marked.take(),
                        ..Default::default()
                    },
                }
            }
        };
        let bb = lb.dims.border_box();
        let baseline = lb.first_baseline().map(|b| b - bb.y);
        laid.push(Laid {
            height: bb.height,
            baseline,
            lb,
        });
    }

    // --- row heights --------------------------------------------------------
    let valign = |c: &Cell| -> VerticalAlign {
        match c.src {
            CellSrc::Element(b) => ctx.style(b.node).vertical_align,
            _ => VerticalAlign::Baseline,
        }
    };
    let is_baseline = |c: &Cell| {
        !matches!(
            valign(c),
            VerticalAlign::Top | VerticalAlign::Middle | VerticalAlign::Bottom
        )
    };
    let mut row_h = vec![0.0f32; nrows];
    let mut row_baseline = vec![0.0f32; nrows];
    for (ci, c) in grid.cells.iter().enumerate() {
        if c.rowspan == 1 && is_baseline(c) {
            if let Some(b) = laid[ci].baseline {
                row_baseline[c.row] = row_baseline[c.row].max(b);
            }
        }
    }
    for (ci, c) in grid.cells.iter().enumerate() {
        if c.rowspan != 1 {
            continue;
        }
        let mut need = laid[ci].height;
        if is_baseline(c) {
            if let Some(b) = laid[ci].baseline {
                need += row_baseline[c.row] - b;
            }
        }
        row_h[c.row] = row_h[c.row].max(need);
    }
    for (r, row) in grid.rows.iter().enumerate() {
        if let Some(rn) = row.node {
            if let Size::Px(h) = ctx.style(rn).height {
                row_h[r] = row_h[r].max(h);
            }
        }
    }
    // Cells spanning rows: grow the last spanned row if they don't fit.
    for (ci, c) in grid.cells.iter().enumerate() {
        if c.rowspan < 2 {
            continue;
        }
        let end = (c.row + c.rowspan).min(nrows);
        let have: f32 = row_h[c.row..end].iter().sum::<f32>() + vs * (c.rowspan - 1) as f32;
        if laid[ci].height > have {
            row_h[end - 1] += laid[ci].height - have;
        }
    }
    let mut row_y = Vec::with_capacity(nrows);
    let mut acc = vs;
    for h in &row_h {
        row_y.push(acc);
        acc += h + vs;
    }
    let grid_h_natural = if nrows > 0 { acc } else { 0.0 };
    let mut grid_h = grid_h_natural;
    if is_element {
        if let Some(h) = table_h {
            let inner = (h - pad[0] - pad[2] - border[0] - border[2]).max(0.0);
            if inner > grid_h && nrows > 0 {
                // Extra height goes to the rows evenly.
                let extra = (inner - grid_h) / nrows as f32;
                for (i, h) in row_h.iter_mut().enumerate() {
                    *h += extra;
                    row_y[i] += extra * i as f32;
                }
                grid_h = inner;
            }
        }
    }

    // --- place cells ----------------------------------------------------------
    let mut cell_boxes: Vec<Vec<LayoutBox>> = (0..nrows).map(|_| Vec::new()).collect();
    for (ci, (c, l)) in grid.cells.iter().zip(laid).enumerate() {
        let _ = ci;
        let mut lb = l.lb;
        lb.kind = BoxKind::TableCell;
        let end = (c.row + c.rowspan).min(nrows);
        let top = content_y + row_y[c.row];
        let span_h: f32 = row_h[c.row..end].iter().sum::<f32>() + vs * (c.rowspan - 1) as f32;
        let bb = lb.dims.border_box();
        let natural_h = bb.height;
        // Shift so the border box starts at the row top, then place the
        // content by vertical-align.
        let free = (span_h - natural_h).max(0.0);
        let va = valign(c);
        let dy_align = match va {
            VerticalAlign::Top => 0.0,
            VerticalAlign::Middle => free / 2.0,
            VerticalAlign::Bottom => free,
            _ => {
                if c.rowspan == 1 {
                    match l.baseline {
                        Some(b) => (row_baseline[c.row] - b).max(0.0).min(free),
                        None => 0.0,
                    }
                } else {
                    0.0
                }
            }
        };
        let content_top_before = lb.dims.content.y;
        lb.translate(0.0, top - bb.y + dy_align);
        // Stretch the box to the rows it spans; the content stays where
        // vertical-align put it.
        let d = &mut lb.dims;
        let new_content_y = top + d.border.top + d.padding.top;
        let _ = content_top_before;
        d.content.y = new_content_y;
        d.content.height =
            (span_h - d.border.top - d.border.bottom - d.padding.top - d.padding.bottom).max(0.0);
        lb.notes.push(format!(
            "Table cell: row {}, column {}{}{}",
            c.row + 1,
            c.col + 1,
            if c.colspan > 1 {
                format!(", spans {} columns", c.colspan)
            } else {
                String::new()
            },
            if c.rowspan > 1 {
                format!(", spans {} rows", c.rowspan)
            } else {
                String::new()
            }
        ));
        if c.colspan == 1 {
            let i = c.col;
            let from = m.min_from[i]
                .filter(|&nd| Some(nd) != c.node())
                .map(|nd| format!(" (set by <{}>)", ctx.doc.label(nd)))
                .unwrap_or_default();
            lb.notes.push(format!(
                "Column {}: min-content {}{}, max-content {}, used width {}",
                i + 1,
                px(m.min[i]),
                from,
                px(m.max[i]),
                px(widths[i])
            ));
        }
        lb.notes.push(format!(
            "Height {}: stretched to the row{} ({}); content {} tall, vertical-align: {} moves it down {}",
            px(span_h),
            if c.rowspan > 1 { "s it spans" } else { "" },
            px(span_h),
            px(natural_h),
            match va {
                VerticalAlign::Top => "top",
                VerticalAlign::Middle => "middle",
                VerticalAlign::Bottom => "bottom",
                VerticalAlign::Baseline => "baseline",
                _ => "baseline (other values act as baseline in cells)",
            },
            px(dy_align)
        ));
        if collapse {
            // Edge cells paint the table's outer border beside them: the
            // half outside the cell goes into the table's border area.
            let d = &mut lb.dims;
            if c.row == 0 {
                d.border.top *= 2.0;
            }
            if end >= nrows {
                d.border.bottom *= 2.0;
            }
            if c.col == 0 {
                d.border.left *= 2.0;
            }
            if c.col + c.colspan >= n {
                d.border.right *= 2.0;
            }
        }
        cell_boxes[c.row].push(lb);
    }

    // --- rows and groups ----------------------------------------------------------
    let row_x = content_x;
    let row_w = grid_w;
    let mut row_boxes: Vec<Option<LayoutBox>> = Vec::with_capacity(nrows);
    for (r, row) in grid.rows.iter().enumerate() {
        let rect = Rect::new(
            row_x + hs,
            content_y + row_y[r],
            (row_w - 2.0 * hs).max(0.0),
            row_h[r],
        );
        row_boxes.push(Some(LayoutBox {
            node: row.node,
            kind: BoxKind::TableRow,
            dims: Dimensions {
                content: rect,
                ..Default::default()
            },
            children: std::mem::take(&mut cell_boxes[r]).into(),
            lines: Vec::new(),
            marker: None,
            notes: vec![format!(
                "Table row {}: {} tall (its tallest cell{})",
                r + 1,
                px(row_h[r]),
                if row_baseline[r] > 0.0 {
                    format!(
                        "; baseline-aligned cells share a baseline {} below the row top",
                        px(row_baseline[r])
                    )
                } else {
                    String::new()
                }
            )],
            flex_item: None,
            border_colors: None,
            layer: Layer::Normal,
            stuck: (0.0, 0.0),
            moved: (0.0, 0.0),
            cut: (false, false),
            rules: Vec::new(),
            whole: Default::default(),
            area: None,
            fit: Default::default(),
        }));
    }
    let mut children = caption_boxes;
    let mut table_children = Vec::new();
    for g in &grid.groups {
        let rows: Vec<LayoutBox> = g.rows.clone().filter_map(|r| row_boxes[r].take()).collect();
        match g.node {
            Some(gn) => {
                let rect = match (rows.first(), rows.last()) {
                    (Some(a), Some(b)) => a.dims.content.union(&b.dims.content),
                    _ => Rect::new(content_x, content_y, grid_w, 0.0),
                };
                table_children.push(LayoutBox {
                    node: Some(gn),
                    kind: BoxKind::Block,
                    dims: Dimensions {
                        content: rect,
                        ..Default::default()
                    },
                    children: rows.into(),
                    lines: Vec::new(),
                    marker: None,
                    notes: vec![format!(
                        "Table row group ({}): {} row{}",
                        match ctx.style(gn).display {
                            Display::TableHeaderGroup => "header, placed first",
                            Display::TableFooterGroup => "footer, placed last",
                            _ => "body",
                        },
                        rows_len(&g.rows),
                        if rows_len(&g.rows) == 1 { "" } else { "s" }
                    )],
                    flex_item: None,
                    border_colors: None,
                    layer: Layer::Normal,
                    stuck: (0.0, 0.0),
                    moved: (0.0, 0.0),
                    cut: (false, false),
                    rules: Vec::new(),
                    whole: Default::default(),
                    area: None,
                    fit: Default::default(),
                });
            }
            None => table_children.extend(rows),
        }
    }

    let table_box = LayoutBox {
        node: src.node(),
        kind: if is_element {
            BoxKind::Block
        } else {
            BoxKind::Anonymous
        },
        dims: Dimensions {
            content: Rect::new(content_x, content_y, grid_w, grid_h),
            padding: Edges::from_array(pad),
            border: Edges::from_array(border),
            margin: if grid.captions.is_empty() {
                Edges::from_array(margin)
            } else {
                Edges::default()
            },
        },
        children: table_children.into(),
        lines: Vec::new(),
        marker: None,
        notes: {
            let mut nn = notes;
            if !is_element {
                nn.insert(
                    0,
                    "Anonymous table: table parts outside a table get one generated around them"
                        .into(),
                );
            }
            nn
        },
        flex_item: None,
        border_colors: if collapse && is_element {
            // Its outer border is painted by the edge cells (see above).
            Some([Color::TRANSPARENT; 4])
        } else {
            None
        },
        layer: Layer::Normal,
        stuck: (0.0, 0.0),
        moved: (0.0, 0.0),
        cut: (false, false),
        rules: Vec::new(),
        whole: Default::default(),
        area: None,
        fit: Default::default(),
    };
    if grid.captions.is_empty() {
        let mut tb = table_box;
        // Without captions the table box carries the margins itself; its
        // content already accounts for the top margin.
        let _ = &mut tb;
        return tb;
    }
    // With captions: an anonymous wrapper holds captions and the table.
    cursor = table_box.dims.border_box().bottom();
    children.push(table_box);
    for c in grid.captions.iter().filter(|c| cap_bottom(c)) {
        let mut lb = layout_block(ctx, c, outer_x, border_box_w, cursor, depth + 1, None);
        lb.notes
            .push("Table caption: placed below the table (caption-side: bottom)".into());
        cursor = lb.dims.margin_box().bottom();
        children.push(lb);
    }
    LayoutBox {
        node: None,
        kind: BoxKind::Anonymous,
        dims: Dimensions {
            content: Rect::new(
                outer_x,
                y + margin[0],
                border_box_w,
                cursor - (y + margin[0]),
            ),
            margin: Edges {
                top: margin[0],
                right: margin[1],
                bottom: margin[2],
                left: margin[3],
            },
            ..Default::default()
        },
        children: children.into(),
        lines: Vec::new(),
        marker: None,
        notes: vec![
            "Table wrapper box: holds the table and its captions, and carries the table's margins"
                .into(),
        ],
        flex_item: None,
        border_colors: None,
        layer: Layer::Normal,
        stuck: (0.0, 0.0),
        moved: (0.0, 0.0),
        cut: (false, false),
        rules: Vec::new(),
        whole: Default::default(),
        area: None,
        fit: Default::default(),
    }
}

fn rows_len(r: &std::ops::Range<usize>) -> usize {
    r.end - r.start
}
