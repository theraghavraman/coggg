//! v0.6 tables: parser table modes, attribute hints, table layout and
//! italic text. Layout uses `FixedMeasurer` (8px per character at 16px).

use cognet_engine::layout::LayoutBox;
use cognet_engine::{FixedMeasurer, NodeId, Rendering, StyledDocument};

fn render(html: &str, width: f32) -> (StyledDocument, Rendering) {
    let s = StyledDocument::from_html(html);
    let r = s.render(width, &FixedMeasurer);
    (s, r)
}

fn id(s: &StyledDocument, i: &str) -> NodeId {
    s.doc.get_element_by_id(i).unwrap()
}

fn boxed<'a>(r: &'a Rendering, s: &StyledDocument, i: &str) -> &'a LayoutBox {
    r.layout
        .find(id(s, i))
        .unwrap_or_else(|| panic!("no box for #{i}"))
}

const RESET: &str = "<!DOCTYPE html><style>body { margin: 0 } table { border-spacing: 0 } td { padding: 0 }</style>";

#[test]
fn parser_inserts_implied_tbody_and_tr() {
    let s = StyledDocument::from_html("<table><td id=a>x</table>");
    let a = id(&s, "a");
    let tr = s.doc.parent(a).unwrap();
    let tbody = s.doc.parent(tr).unwrap();
    assert_eq!(s.doc.tag(tr), Some("tr"));
    assert_eq!(s.doc.tag(tbody), Some("tbody"));
    assert_eq!(s.doc.tag(s.doc.parent(tbody).unwrap()), Some("table"));
}

#[test]
fn parser_closes_cells_and_rows() {
    let s = StyledDocument::from_html("<table><tr><td id=a>1<td id=b>2<tr><td id=c>3</table>");
    let (a, b, c) = (id(&s, "a"), id(&s, "b"), id(&s, "c"));
    assert_eq!(s.doc.parent(a), s.doc.parent(b));
    assert_ne!(s.doc.parent(a), s.doc.parent(c));
    assert_eq!(s.doc.tag(s.doc.parent(c).unwrap()), Some("tr"));
}

#[test]
fn parser_foster_parents_content_before_the_table() {
    let s = StyledDocument::from_html(
        "<div id=d><table><p id=p>hi</p><tr><td>x</td></tr></table></div>",
    );
    let d = id(&s, "d");
    let kids: Vec<_> = s.doc.node(d).children.clone();
    assert_eq!(s.doc.tag(kids[0]), Some("p"));
    assert_eq!(s.doc.tag(kids[1]), Some("table"));
}

#[test]
fn nested_table_stays_in_its_cell() {
    let s = StyledDocument::from_html(
        "<table><tr><td id=outer><table id=inner><tr><td>in</td></tr></table></td><td id=next>n</td></tr></table>",
    );
    let inner = id(&s, "inner");
    assert_eq!(s.doc.parent(inner), Some(id(&s, "outer")));
    let next = id(&s, "next");
    assert_eq!(s.doc.parent(next), s.doc.parent(id(&s, "outer")));
}

#[test]
fn columns_line_up_across_rows() {
    let (s, r) = render(
        &format!("{RESET}<table><tr><td id=a>aa</td><td id=b>b</td></tr><tr><td id=c>c</td><td id=d>dddd</td></tr></table>"),
        800.0,
    );
    // Column 1 is 16px (aa), column 2 is 32px (dddd).
    let (a, b, c, d) = (
        boxed(&r, &s, "a"),
        boxed(&r, &s, "b"),
        boxed(&r, &s, "c"),
        boxed(&r, &s, "d"),
    );
    assert_eq!(a.dims.content.width, 16.0);
    assert_eq!(c.dims.content.width, 16.0);
    assert_eq!(b.dims.content.x, 16.0);
    assert_eq!(d.dims.content.x, 16.0);
    assert_eq!(d.dims.content.width, 32.0);
    // Rows stack.
    assert!(c.dims.content.y > a.dims.content.y);
}

#[test]
fn colspan_cell_covers_its_columns() {
    let (s, r) = render(
        &format!("{RESET}<table><tr><td>aaaa</td><td>bbbb</td></tr><tr><td id=w colspan=2>x</td></tr></table>"),
        800.0,
    );
    assert_eq!(boxed(&r, &s, "w").dims.content.width, 64.0);
}

#[test]
fn wide_spanning_cell_widens_its_columns() {
    let (s, r) = render(
        &format!("{RESET}<table><tr><td id=a>aa</td><td id=b>bb</td></tr><tr><td colspan=2>xxxxxxxxxxxx</td></tr></table>"),
        800.0,
    );
    // 96px of spanning content spread evenly over two 16px columns.
    let a = boxed(&r, &s, "a").dims.content.width;
    let b = boxed(&r, &s, "b").dims.content.width;
    assert!((a + b - 96.0).abs() < 0.01, "{a} + {b}");
    assert!((a - b).abs() < 0.01);
}

#[test]
fn rowspan_cell_spans_rows() {
    let (s, r) = render(
        &format!("{RESET}<table><tr><td>a</td><td id=tall rowspan=2>t</td></tr><tr><td id=c>c</td></tr></table>"),
        800.0,
    );
    let tall = boxed(&r, &s, "tall");
    let c = boxed(&r, &s, "c");
    // Two rows of 19.2px each.
    assert!((tall.dims.border_box().height - 38.4).abs() < 0.01);
    // The second row's first cell is in column 1, not pushed right.
    assert_eq!(c.dims.content.x, 0.0);
}

#[test]
fn table_shrinks_to_fit_but_wraps_when_too_wide() {
    let (s, r) = render(
        &format!(
            "{RESET}<table id=t><tr><td id=a>aaaa aaaa aaaa aaaa</td><td>bb</td></tr></table>"
        ),
        100.0,
    );
    let t = boxed(&r, &s, "t");
    assert!(t.dims.border_box().width <= 100.0 + 0.01);
    let a = boxed(&r, &s, "a");
    assert!(a.lines.len() > 1, "the long cell wraps");
}

#[test]
fn percentage_table_width() {
    let (s, r) = render(
        &format!("{RESET}<table id=t width=50%><tr><td>a</td></tr></table>"),
        600.0,
    );
    assert!((boxed(&r, &s, "t").dims.border_box().width - 300.0).abs() < 0.01);
}

#[test]
fn border_spacing_and_cellpadding() {
    let (s, r) = render(
        "<!DOCTYPE html><style>body{margin:0}</style><table cellspacing=5 cellpadding=3><tr><td id=a>a</td><td id=b>b</td></tr></table>",
        800.0,
    );
    let a = boxed(&r, &s, "a");
    let b = boxed(&r, &s, "b");
    assert_eq!(a.dims.padding.left, 3.0);
    assert_eq!(a.dims.border_box().x, 5.0);
    // 5 + (8 + 6) + 5
    assert_eq!(b.dims.border_box().x, 24.0);
}

#[test]
fn collapsed_borders_take_the_wider_border() {
    let (s, r) = render(
        &format!("{RESET}<style>table{{border-collapse:collapse}} td{{border:1px solid gray}} #b{{border:5px solid red}}</style><table><tr><td id=a>a</td><td id=b>b</td></tr></table>"),
        800.0,
    );
    let a = boxed(&r, &s, "a");
    // a's right edge is shared with b's 5px border: a draws half of it.
    assert_eq!(a.dims.border.right, 2.5);
    assert_eq!(
        a.border_colors.unwrap()[1],
        cognet_engine::css::values::Color::rgb(255, 0, 0)
    );
    // On the table's edge a cell draws the whole outer border itself.
    assert_eq!(a.dims.border.left, 1.0);
}

#[test]
fn collapsed_outer_border_colour_stays_beside_its_cell() {
    // A red cell on the right edge of the first row: the table's right edge
    // beside the second row must stay grey (1.0.0 painted the whole edge in
    // the widest border's colour). The edge d shares with the red cell above
    // it is red, as the wider border wins there.
    let (s, r) = render(
        &format!("{RESET}<style>table{{border-collapse:collapse}} td{{border:1px solid gray; height:20px}} #red{{border:3px solid red}}</style><table id=t><tr><td>a</td><td id=red>b</td></tr><tr><td>c</td><td id=d>d</td></tr></table>"),
        800.0,
    );
    let red = cognet_engine::css::values::Color::rgb(255, 0, 0);
    let t = id(&s, "t");
    let d = boxed(&r, &s, "d");
    let bb = d.dims.border_box();
    // d's right border, below its (red) top border.
    let below_top = bb.y + d.dims.border.top + 0.01;
    let right_edge = bb.right() - d.dims.border.right - 0.01;
    for item in &r.display.items {
        if let cognet_engine::display::Paint::Rect { rect, color } = &item.paint {
            if *color != red {
                continue;
            }
            assert_ne!(
                item.node,
                Some(t),
                "the table box paints no border of its own"
            );
            let beside_d = rect.right() > right_edge && rect.bottom() > below_top;
            assert!(
                !beside_d,
                "red painted on the right edge beside d: {rect:?}"
            );
        }
    }
    assert_eq!(d.dims.border.right, 1.0);
}

#[test]
fn vertical_align_middle_and_bottom() {
    let (s, r) = render(
        &format!("{RESET}<table><tr><td>a<br>b<br>c</td><td id=m style=\"vertical-align:middle\"><span id=ms>m</span></td><td id=bt style=\"vertical-align:bottom\">b</td></tr></table>"),
        800.0,
    );
    let m = boxed(&r, &s, "m");
    let line_y = m.lines[0].rect.y;
    // Row is 3 lines (57.6px); one line (19.2px) centred: 19.2px down.
    assert!((line_y - 19.2).abs() < 0.01, "{line_y}");
    let bt = boxed(&r, &s, "bt");
    assert!((bt.lines[0].rect.y - 38.4).abs() < 0.01);
    // The cell box itself spans the whole row.
    assert!((m.dims.border_box().height - 57.6).abs() < 0.01);
}

#[test]
fn header_group_first_footer_group_last() {
    let (s, r) = render(
        &format!("{RESET}<table><tfoot><tr><td id=f>f</td></tr></tfoot><tbody><tr><td id=b>b</td></tr></tbody><thead><tr><td id=h>h</td></tr></thead></table>"),
        800.0,
    );
    let (h, b, f) = (boxed(&r, &s, "h"), boxed(&r, &s, "b"), boxed(&r, &s, "f"));
    assert!(h.dims.content.y < b.dims.content.y);
    assert!(b.dims.content.y < f.dims.content.y);
}

#[test]
fn caption_sits_above_the_table() {
    let (s, r) = render(
        &format!("{RESET}<table id=t><caption id=c>cap</caption><tr><td>a</td></tr></table><p id=after>x</p>"),
        800.0,
    );
    let c = boxed(&r, &s, "c");
    let t = boxed(&r, &s, "t");
    assert!(c.dims.content.y < t.dims.content.y);
    let after = boxed(&r, &s, "after");
    assert!(after.dims.content.y >= t.dims.border_box().bottom());
}

#[test]
fn stray_cells_get_an_anonymous_table() {
    let (s, r) = render(
        &format!("{RESET}<div id=wrap><div id=x style=\"display:table-cell\">one</div><div id=y style=\"display:table-cell\">two</div></div>"),
        800.0,
    );
    let x = boxed(&r, &s, "x");
    let y = boxed(&r, &s, "y");
    assert_eq!(x.dims.content.y, y.dims.content.y, "side by side");
    assert_eq!(y.dims.content.x, 24.0);
}

#[test]
fn cell_attributes_become_styles() {
    let (s, r) = render(
        &format!("{RESET}<table width=200><tr><td id=a align=right valign=top bgcolor=\"#ff6600\" nowrap>a b</td></tr></table>"),
        800.0,
    );
    let st = r.styles.get(id(&s, "a")).unwrap();
    assert_eq!(st.text_align, cognet_engine::style::TextAlign::Right);
    assert_eq!(st.vertical_align, cognet_engine::style::VerticalAlign::Top);
    assert_eq!(st.white_space, cognet_engine::style::WhiteSpace::NoWrap);
    assert_eq!(
        st.background_color,
        cognet_engine::css::values::Color::rgb(0xff, 0x66, 0)
    );
}

#[test]
fn author_css_beats_attribute_hints() {
    let (s, r) = render(
        &format!("{RESET}<style>td {{ background-color: blue }}</style><table><tr><td id=a bgcolor=red>a</td></tr></table>"),
        800.0,
    );
    let st = r.styles.get(id(&s, "a")).unwrap();
    assert_eq!(
        st.background_color,
        cognet_engine::css::values::Color::rgb(0, 0, 255)
    );
}

#[test]
fn quirks_mode_tables_do_not_inherit_text_align() {
    let (s, r) = render(
        "<center><table><tr><td id=a>x</td></tr></table></center>",
        800.0,
    );
    assert_eq!(
        r.styles.get(id(&s, "a")).unwrap().text_align,
        cognet_engine::style::TextAlign::Left
    );
    let (s, r) = render(
        "<!DOCTYPE html><center><table><tr><td id=a>x</td></tr></table></center>",
        800.0,
    );
    assert_eq!(
        r.styles.get(id(&s, "a")).unwrap().text_align,
        cognet_engine::style::TextAlign::Center
    );
}

#[test]
fn italic_text_uses_an_italic_font_spec() {
    let (s, r) = render(
        &format!("{RESET}<p id=p><em>slanted</em> upright</p>"),
        800.0,
    );
    let p = boxed(&r, &s, "p");
    let frags = &p.lines[0].fragments;
    assert!(frags[0].font.italic);
    assert!(!frags.last().unwrap().font.italic);
    // Same advances as upright text.
    assert_eq!(frags[0].rect.width, 56.0);
}

#[test]
fn font_shorthand_sets_font_style() {
    let (s, r) = render(
        &format!("{RESET}<p id=p style=\"font: italic bold 12px serif\">x</p>"),
        800.0,
    );
    let st = r.styles.get(id(&s, "p")).unwrap();
    assert!(st.is_italic());
    assert!(st.is_bold());
}
