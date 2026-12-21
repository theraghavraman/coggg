//! Flex layout tests. `FixedMeasurer` makes every character 0.5 × font-size
//! wide (8px at 16px), so sizes are exact.

use cognet_engine::layout::LayoutBox;
use cognet_engine::style::FlexDirection;
use cognet_engine::{FixedMeasurer, NodeId, Rendering, StyledDocument};

const RESET: &str = "body { margin: 0 } p { margin: 0 }";

fn render(css: &str, body: &str, width: f32) -> (StyledDocument, Rendering) {
    let s = StyledDocument::from_html(&format!("<style>{RESET} {css}</style>{body}"));
    let r = s.render(width, &FixedMeasurer);
    (s, r)
}

fn id(s: &StyledDocument, i: &str) -> NodeId {
    s.doc.get_element_by_id(i).unwrap()
}

fn bx<'a>(r: &'a Rendering, s: &StyledDocument, i: &str) -> &'a LayoutBox {
    r.layout.find(id(s, i)).unwrap()
}

const THREE: &str = "<div id=c><div id=a>a</div><div id=b>b</div><div id=d>d</div></div>";

#[test]
fn row_distributes_free_space_by_grow() {
    let css = "#c { display: flex; gap: 10px } #a, #d { flex-grow: 1; flex-basis: 100px } #b { flex-grow: 2; flex-basis: 100px }";
    let (s, r) = render(css, THREE, 620.0);
    // free = 620 - 300 - 20 = 300, shares 75 / 150 / 75
    let (a, b, d) = (bx(&r, &s, "a"), bx(&r, &s, "b"), bx(&r, &s, "d"));
    assert_eq!(a.dims.content.width, 175.0);
    assert_eq!(b.dims.content.width, 250.0);
    assert_eq!(d.dims.content.width, 175.0);
    assert_eq!(a.dims.content.x, 0.0);
    assert_eq!(b.dims.content.x, 185.0);
    assert_eq!(d.dims.content.x, 445.0);
    assert_eq!(a.dims.content.y, b.dims.content.y, "single line");
    let f = b.flex_item.as_ref().unwrap();
    assert_eq!(f.flex_base, 100.0);
    assert_eq!(f.free_space, 300.0);
    assert_eq!(f.share, 150.0);
    assert_eq!(f.total_grow, 4.0);
    assert_eq!(f.main_size, 250.0);
    assert!((f.share_fraction() - 0.5).abs() < 1e-6);
}

#[test]
fn basis_sources_percent_width_and_content() {
    let css =
        "#c { display: flex } #a { flex-basis: 25% } #b { width: 50px } #d { padding: 0 5px }";
    let body = "<div id=c><div id=a>a</div><div id=b>b</div><div id=d>hello</div></div>";
    let (s, r) = render(css, body, 400.0);
    let fa = bx(&r, &s, "a").flex_item.clone().unwrap();
    assert_eq!(fa.flex_base, 100.0);
    assert!(fa.basis_source.contains("25%"));
    let fb = bx(&r, &s, "b").flex_item.clone().unwrap();
    assert_eq!(fb.flex_base, 50.0);
    assert!(fb.basis_source.contains("width property"));
    let fd = bx(&r, &s, "d").flex_item.clone().unwrap();
    assert_eq!(fd.flex_base, 40.0, "max-content of 'hello' = 5 × 8px");
    assert_eq!(fd.main_extras, 10.0);
    assert!(fd.basis_source.contains("max-content"));
    // No flex-grow: items keep their bases and pack at the start.
    assert_eq!(bx(&r, &s, "d").dims.content.width, 40.0);
    assert_eq!(bx(&r, &s, "d").dims.content.x, 155.0);
}

#[test]
fn total_grow_below_one_hands_out_a_fraction() {
    let css = "#c { display: flex } #a { flex-basis: 100px; flex-grow: 0.5 } #b, #d { flex-basis: 100px }";
    let (s, r) = render(css, THREE, 500.0);
    // free 200, only half distributed
    assert_eq!(bx(&r, &s, "a").dims.content.width, 200.0);
    assert_eq!(bx(&r, &s, "b").dims.content.width, 100.0);
}

#[test]
fn overflowing_items_shrink() {
    let css = "#c { display: flex } #a, #b, #d { flex-basis: 200px; flex-grow: 1 }";
    let (s, r) = render(css, THREE, 500.0);
    let w = bx(&r, &s, "d").dims.content.width;
    assert!((w - 500.0 / 3.0).abs() < 0.01, "{w}");
    let f = bx(&r, &s, "d").flex_item.clone().unwrap();
    assert_eq!(f.free_space, -100.0);
    assert!((f.share + 100.0 / 3.0).abs() < 0.01);
    assert!(bx(&r, &s, "c")
        .notes
        .iter()
        .any(|n| n.contains("shrink in proportion to flex-shrink")));
}

#[test]
fn row_items_stretch_to_tallest() {
    let css = "#c { display: flex } #a, #b, #d { flex-grow: 1 } #x { height: 50px }";
    let body = "<div id=c><div id=a>a</div><div id=b><div id=x></div></div><div id=d style='height: 10px'>d</div></div>";
    let (s, r) = render(css, body, 300.0);
    assert_eq!(bx(&r, &s, "a").dims.content.height, 50.0);
    assert!(bx(&r, &s, "a")
        .flex_item
        .as_ref()
        .unwrap()
        .cross_note
        .is_some());
    assert_eq!(
        bx(&r, &s, "d").dims.content.height,
        10.0,
        "explicit height is not stretched"
    );
    assert_eq!(bx(&r, &s, "c").dims.content.height, 50.0);
}

#[test]
fn items_lay_out_their_own_content() {
    // Text inside a 100px item wraps at the item's width.
    let css = "#c { display: flex } #a { flex-basis: 100px } #b { flex-grow: 1 }";
    let body = "<div id=c><div id=a><p id=p>aaaa bbbb cccc</p></div><div id=b>x</div></div>";
    let (s, r) = render(css, body, 400.0);
    assert_eq!(bx(&r, &s, "p").lines.len(), 2);
    assert_eq!(bx(&r, &s, "p").dims.content.width, 100.0);
}

#[test]
fn column_with_auto_height_stacks_with_gaps() {
    let css = "#c { display: flex; flex-direction: column; gap: 5px } #b { flex-grow: 3 }";
    let (s, r) = render(css, THREE, 300.0);
    let (a, b, d) = (bx(&r, &s, "a"), bx(&r, &s, "b"), bx(&r, &s, "d"));
    // line height 19.2 each, no free space to grow into
    assert_eq!(a.dims.content.y, 0.0);
    assert!((b.dims.content.y - 24.2).abs() < 0.01);
    assert!((d.dims.content.y - 48.4).abs() < 0.01);
    assert_eq!(b.dims.content.width, 300.0, "stretched across");
    assert!((bx(&r, &s, "c").dims.content.height - 67.6).abs() < 0.01);
    assert_eq!(b.flex_item.as_ref().unwrap().available_main, None);
    assert_eq!(
        b.flex_item.as_ref().unwrap().direction,
        FlexDirection::Column
    );
}

#[test]
fn column_with_definite_height_grows() {
    let css = "#c { display: flex; flex-direction: column; height: 200px } #a { flex-basis: 20px } #b { flex-basis: 20px; flex-grow: 1 } #d { flex-basis: 20px; flex-grow: 3 }";
    let (s, r) = render(css, THREE, 300.0);
    // free = 200 - 60 = 140 → b +35, d +105
    assert_eq!(bx(&r, &s, "b").dims.content.height, 55.0);
    assert_eq!(bx(&r, &s, "d").dims.content.height, 125.0);
    assert_eq!(bx(&r, &s, "d").dims.content.y, 75.0);
    // Text inside moved with its box.
    let line = &bx(&r, &s, "d").lines[0];
    assert!(line.rect.y >= 75.0);
}

#[test]
fn inline_children_are_blockified_and_text_is_an_item() {
    let css = "#c { display: flex } #s { flex-grow: 1 }";
    let body = "<div id=c>hi <span id=s>span</span></div>";
    let (s, r) = render(css, body, 300.0);
    let span = bx(&r, &s, "s");
    assert_eq!(span.dims.content.x, 16.0, "after the 2-char anonymous item");
    assert_eq!(span.dims.content.width, 284.0);
}

#[test]
fn hit_testing_finds_flex_items() {
    let css = "#c { display: flex } #a, #b, #d { flex-grow: 1 }";
    let (s, r) = render(css, THREE, 300.0);
    assert_eq!(
        cognet_engine::hit::hit_test(&r.layout, 150.0, 10.0),
        Some(id(&s, "b"))
    );
    assert_eq!(
        cognet_engine::hit::hit_test(&r.layout, 250.0, 10.0),
        Some(id(&s, "d"))
    );
}

#[test]
fn explanation_carries_flex_numbers_from_layout() {
    let css = "#c { display: flex; gap: 10px } #a, #d { flex-grow: 1; flex-basis: 100px } #b { flex-grow: 2; flex-basis: 100px }";
    let (s, r) = render(css, THREE, 620.0);
    let e = s.explain(&r, id(&s, "b")).unwrap();
    let f = e.flex_item.as_ref().unwrap();
    assert_eq!(f, bx(&r, &s, "b").flex_item.as_ref().unwrap());
    let text = e.to_text();
    assert!(
        text.contains("flex: Flex base size 100px: flex-basis: 100px"),
        "{text}"
    );
    assert!(
        text.contains("Grew by 150px: free space × flex-grow 2 / 4 (50%)"),
        "{text}"
    );
    assert!(text.contains("Resulting width 250px"), "{text}");
    let c = s.explain(&r, id(&s, "c")).unwrap();
    assert!(c.layout_notes.iter().any(|n| n.contains("ratio 1 : 2 : 1")));
}

#[test]
fn flex_shorthands() {
    let css =
        "#c { display: flex; gap: 4px 8px } #a { flex: 2 } #b { flex: none } #d { flex: 1 1 30px }";
    let (s, _) = render(css, THREE, 300.0);
    let st = &s.styles;
    let c = st.get(id(&s, "c")).unwrap();
    assert_eq!((c.row_gap, c.column_gap), (4.0, 8.0));
    let a = st.get(id(&s, "a")).unwrap();
    assert_eq!(a.flex_grow, 2.0);
    assert_eq!(a.flex_basis, cognet_engine::style::Size::Percent(0.0));
    assert_eq!(st.get(id(&s, "b")).unwrap().flex_grow, 0.0);
    assert_eq!(
        st.get(id(&s, "d")).unwrap().flex_basis,
        cognet_engine::style::Size::Px(30.0)
    );
}

#[test]
fn bundled_demo_card_widths_follow_grow_factors() {
    let html = include_str!("../../../demo/responsive.html");
    let s = StyledDocument::from_html(html);
    // Above the breakpoint: a row; B gets twice A's share.
    let r = s.render(900.0, &FixedMeasurer);
    let fa = bx(&r, &s, "card-a").flex_item.clone().unwrap();
    let fb = bx(&r, &s, "card-b").flex_item.clone().unwrap();
    let fc = bx(&r, &s, "card-c").flex_item.clone().unwrap();
    assert_eq!(fa.direction, FlexDirection::Row);
    assert!((fb.share - 2.0 * fa.share).abs() < 0.01);
    assert!((fc.share - fa.share).abs() < 0.01);
    assert_eq!(fc.flex_base, 160.0);
    let (a, b) = (bx(&r, &s, "card-a"), bx(&r, &s, "card-b"));
    assert_eq!(a.dims.content.y, b.dims.content.y);
    assert!(b.dims.content.x > a.dims.content.x);
    // Below it: a column, full width, stacked.
    let r = s.render(600.0, &FixedMeasurer);
    let (a, b) = (bx(&r, &s, "card-a"), bx(&r, &s, "card-b"));
    assert_eq!(
        a.flex_item.as_ref().unwrap().direction,
        FlexDirection::Column
    );
    assert_eq!(a.dims.content.x, b.dims.content.x);
    assert!(b.dims.content.y > a.dims.border_box().bottom());
    assert_eq!(a.dims.content.width, b.dims.content.width);
}
