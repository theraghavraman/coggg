//! Full flexbox (Cognet 0.6.2): wrapping, shrinking, alignment, order,
//! reversed directions, auto margins and min/max sizes. `FixedMeasurer`
//! makes characters 8px wide and lines 19.2px tall at 16px.

use cognet_engine::layout::LayoutBox;
use cognet_engine::{FixedMeasurer, NodeId, Rendering, StyledDocument};

const RESET: &str = "body { margin: 0 } p { margin: 0 }";

fn render(css: &str, body: &str, width: f32) -> (StyledDocument, Rendering) {
    let s = StyledDocument::from_html(&format!("<style>{RESET} {css}</style>{body}"));
    let r = s.render(width, &FixedMeasurer);
    (s, r)
}

fn bx<'a>(r: &'a Rendering, s: &StyledDocument, i: &str) -> &'a LayoutBox {
    let id: NodeId = s.doc.get_element_by_id(i).unwrap();
    r.layout.find(id).unwrap()
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.05
}

const FOUR: &str =
    "<div id=c><div id=a></div><div id=b></div><div id=d></div><div id=e></div></div>";

#[test]
fn wrap_breaks_items_onto_new_lines() {
    let css = "#c { display: flex; flex-wrap: wrap; gap: 10px 20px } #c > div { width: 100px; height: 30px }";
    let (s, r) = render(css, FOUR, 350.0);
    // 100 + 20 + 100 + 20 + 100 = 340 fits; the fourth goes to line 2.
    assert_eq!(bx(&r, &s, "d").dims.content.x, 240.0);
    assert_eq!(bx(&r, &s, "e").dims.content.x, 0.0);
    assert_eq!(bx(&r, &s, "e").dims.content.y, 40.0);
    assert_eq!(bx(&r, &s, "c").dims.content.height, 70.0);
    let f = bx(&r, &s, "e").flex_item.clone().unwrap();
    assert_eq!((f.line, f.line_count), (1, 2));
}

#[test]
fn wrap_reverse_stacks_lines_upwards() {
    let css =
        "#c { display: flex; flex-wrap: wrap-reverse } #c > div { width: 100px; height: 30px }";
    let (s, r) = render(css, FOUR, 250.0);
    // Two per line: the first line sits at the bottom.
    assert_eq!(bx(&r, &s, "a").dims.content.y, 30.0);
    assert_eq!(bx(&r, &s, "b").dims.content.y, 30.0);
    assert_eq!(bx(&r, &s, "d").dims.content.y, 0.0);
}

#[test]
fn shrink_is_weighted_by_base_size() {
    let css = "#c { display: flex; width: 300px } #a { flex: 0 1 200px } #b { flex: 0 1 400px } #a, #b { min-width: 0 }";
    let (s, r) = render(
        css,
        "<div id=c><div id=a></div><div id=b></div></div>",
        800.0,
    );
    // Overflow 300, scaled factors 200 : 400.
    assert!(close(bx(&r, &s, "a").dims.content.width, 100.0));
    assert!(close(bx(&r, &s, "b").dims.content.width, 200.0));
}

#[test]
fn flex_shrink_zero_keeps_the_base() {
    let css = "#c { display: flex; width: 300px } #a { flex: 0 0 200px } #b { flex: 0 1 200px; min-width: 0 }";
    let (s, r) = render(
        css,
        "<div id=c><div id=a></div><div id=b></div></div>",
        800.0,
    );
    assert_eq!(bx(&r, &s, "a").dims.content.width, 200.0);
    assert_eq!(bx(&r, &s, "b").dims.content.width, 100.0);
}

#[test]
fn automatic_minimum_stops_text_from_squashing() {
    // "abcdefghij" is 80px of unbreakable text.
    let css = "#c { display: flex; width: 100px } #a, #b { flex: 1 1 100px }";
    let body = "<div id=c><div id=a>abcdefghij</div><div id=b>x</div></div>";
    let (s, r) = render(css, body, 800.0);
    let a = bx(&r, &s, "a");
    assert_eq!(a.dims.content.width, 80.0);
    assert_eq!(bx(&r, &s, "b").dims.content.width, 20.0);
    let f = a.flex_item.clone().unwrap();
    assert!(f.clamp_note.unwrap().contains("minimum size"));
    assert!(f.min_source.contains("min-content"));
}

#[test]
fn max_width_freezes_and_others_take_the_rest() {
    let css = "#c { display: flex; width: 400px } #a, #b { flex: 1 1 0 } #a { max-width: 50px }";
    let (s, r) = render(
        css,
        "<div id=c><div id=a></div><div id=b></div></div>",
        800.0,
    );
    assert_eq!(bx(&r, &s, "a").dims.content.width, 50.0);
    assert_eq!(bx(&r, &s, "b").dims.content.width, 350.0);
}

#[test]
fn justify_content_values() {
    let base = "#c { display: flex; width: 400px } #c > div { width: 50px; height: 10px }";
    let body = "<div id=c><div id=a></div><div id=b></div><div id=d></div></div>";
    let xs = |jc: &str| {
        let (s, r) = render(
            &format!("{base} #c {{ justify-content: {jc} }}"),
            body,
            800.0,
        );
        ["a", "b", "d"].map(|i| bx(&r, &s, i).dims.content.x)
    };
    assert_eq!(xs("flex-start"), [0.0, 50.0, 100.0]);
    assert_eq!(xs("flex-end"), [250.0, 300.0, 350.0]);
    assert_eq!(xs("center"), [125.0, 175.0, 225.0]);
    assert_eq!(xs("space-between"), [0.0, 175.0, 350.0]);
    let around = xs("space-around");
    for (got, want) in around.iter().zip([250.0 / 6.0, 175.0, 350.0 - 250.0 / 6.0]) {
        assert!(close(*got, want), "{around:?}");
    }
    assert_eq!(xs("space-evenly"), [62.5, 175.0, 287.5]);
}

#[test]
fn align_items_and_align_self() {
    let css = "#c { display: flex; height: 100px; align-items: center } #c > div { width: 20px; height: 20px } #b { align-self: flex-end } #d { align-self: flex-start } #c > #e { align-self: stretch; height: auto }";
    let (s, r) = render(css, FOUR, 400.0);
    assert_eq!(bx(&r, &s, "a").dims.content.y, 40.0);
    assert_eq!(bx(&r, &s, "b").dims.content.y, 80.0);
    assert_eq!(bx(&r, &s, "d").dims.content.y, 0.0);
    assert_eq!(bx(&r, &s, "e").dims.content.height, 100.0);
}

#[test]
fn baseline_alignment_lines_up_first_lines() {
    let css = "#c { display: flex; align-items: baseline } #a { font-size: 32px } #b { padding-top: 5px }";
    let body = "<div id=c><div id=a>Big</div><div id=b>small</div></div>";
    let (s, r) = render(css, body, 400.0);
    let bl = |i: &str| bx(&r, &s, i).lines[0].baseline;
    assert!(close(bl("a"), bl("b")), "{} vs {}", bl("a"), bl("b"));
}

#[test]
fn order_reorders_items() {
    let css = "#c { display: flex } #c > div { width: 10px; height: 10px } #a { order: 2 } #d { order: -1 }";
    let body = "<div id=c><div id=a></div><div id=b></div><div id=d></div></div>";
    let (s, r) = render(css, body, 400.0);
    assert_eq!(bx(&r, &s, "d").dims.content.x, 0.0);
    assert_eq!(bx(&r, &s, "b").dims.content.x, 10.0);
    assert_eq!(bx(&r, &s, "a").dims.content.x, 20.0);
}

#[test]
fn reversed_directions() {
    let css =
        "#c { display: flex; flex-direction: row-reverse } #c > div { width: 10px; height: 10px }";
    let body = "<div id=c><div id=a></div><div id=b></div></div>";
    let (s, r) = render(css, body, 400.0);
    assert_eq!(bx(&r, &s, "a").dims.content.x, 390.0);
    assert_eq!(bx(&r, &s, "b").dims.content.x, 380.0);

    let css = "#c { display: flex; flex-direction: column-reverse } #c > div { height: 10px }";
    let (s, r) = render(css, body, 400.0);
    assert_eq!(bx(&r, &s, "a").dims.content.y, 10.0);
    assert_eq!(bx(&r, &s, "b").dims.content.y, 0.0);
}

#[test]
fn auto_margins_absorb_free_space() {
    let css = "#c { display: flex; height: 100px } #c > div { width: 20px; height: 20px } #b { margin-left: auto } #d { margin: auto }";
    let body = "<div id=c><div id=a></div><div id=b></div><div id=d></div></div>";
    let (s, r) = render(css, body, 400.0);
    // Free 340 shared by three auto margins (b left, d left and right).
    let share = 340.0 / 3.0;
    assert!(close(bx(&r, &s, "b").dims.content.x, 20.0 + share));
    assert!(close(bx(&r, &s, "d").dims.content.x, 40.0 + 2.0 * share));
    // margin: auto also centres d vertically.
    assert_eq!(bx(&r, &s, "d").dims.content.y, 40.0);
}

#[test]
fn align_content_spreads_lines() {
    let css = "#c { display: flex; flex-wrap: wrap; height: 200px; align-content: space-between } #c > div { width: 150px; height: 20px }";
    let (s, r) = render(css, FOUR, 300.0);
    assert_eq!(bx(&r, &s, "a").dims.content.y, 0.0);
    assert_eq!(bx(&r, &s, "d").dims.content.y, 180.0);

    // Default stretch: lines share the space and items stretch into them.
    let css = "#c { display: flex; flex-wrap: wrap; height: 200px } #c > div { width: 150px }";
    let (s, r) = render(css, FOUR, 300.0);
    assert_eq!(bx(&r, &s, "a").dims.content.height, 100.0);
    assert_eq!(bx(&r, &s, "d").dims.content.y, 100.0);
}

#[test]
fn column_wrap_makes_columns() {
    let css = "#c { display: flex; flex-flow: column wrap; height: 50px; align-content: flex-start } #c > div { height: 20px; width: 30px }";
    let (s, r) = render(css, FOUR, 400.0);
    assert_eq!(bx(&r, &s, "b").dims.content.y, 20.0);
    assert_eq!(bx(&r, &s, "d").dims.content.x, 30.0);
    assert_eq!(bx(&r, &s, "d").dims.content.y, 0.0);
    // With the default (stretch) the two columns share the 400px.
    let css = "#c { display: flex; flex-flow: column wrap; height: 50px } #c > div { height: 20px; width: 30px }";
    let (s, r) = render(css, FOUR, 400.0);
    assert_eq!(bx(&r, &s, "d").dims.content.x, 200.0);
}

#[test]
fn absolute_children_are_not_items() {
    let css = "#c { display: flex; position: relative; width: 300px } #a, #d { flex: 1 } #b { position: absolute; right: 0; top: 0; width: 10px; height: 10px }";
    let body = "<div id=c><div id=a>a</div><div id=b></div><div id=d>d</div></div>";
    let (s, r) = render(css, body, 400.0);
    assert_eq!(bx(&r, &s, "a").dims.content.width, 150.0);
    assert_eq!(bx(&r, &s, "b").dims.content.x, 290.0);
}

#[test]
fn shorthands_and_computed_values() {
    use cognet_engine::style::{computed_text, Property};
    let css =
        "#a { flex: 2 3 10px; flex-flow: row-reverse wrap; place-content: center space-between }";
    let (s, _) = render(css, "<div id=a></div>", 400.0);
    let id = s.doc.get_element_by_id("a").unwrap();
    let cs = s.styles.get(id).unwrap();
    assert_eq!(computed_text(Property::FlexGrow, cs), "2");
    assert_eq!(computed_text(Property::FlexShrink, cs), "3");
    assert_eq!(computed_text(Property::FlexBasis, cs), "10px");
    assert_eq!(computed_text(Property::FlexDirection, cs), "row-reverse");
    assert_eq!(computed_text(Property::FlexWrap, cs), "wrap");
    assert_eq!(computed_text(Property::AlignContent, cs), "center");
    assert_eq!(computed_text(Property::JustifyContent, cs), "space-between");
}

#[test]
fn min_and_max_height_on_blocks() {
    let css =
        "#a { min-height: 50px } #b { max-height: 10px } #d { min-width: 500px; width: 100px }";
    let body = "<div id=a>x</div><div id=b>x</div><div id=d>x</div>";
    let (s, r) = render(css, body, 400.0);
    assert_eq!(bx(&r, &s, "a").dims.content.height, 50.0);
    assert_eq!(bx(&r, &s, "b").dims.content.height, 10.0);
    assert_eq!(bx(&r, &s, "d").dims.content.width, 500.0);
}

#[test]
fn bundled_flexbox_demo() {
    let s = StyledDocument::from_html(include_str!("../../../demo/flexbox.html"));
    let r = s.render(1000.0, &FixedMeasurer);
    let nav = bx(&r, &s, "nav");
    let button = bx(&r, &s, "nav-button");
    // margin-left: auto pushes the button to the end of the bar.
    let end = nav.dims.content.x + nav.dims.content.width;
    assert!(close(button.dims.border_box().right(), end), "{end}");
    // The 400px item gives up twice as much as each 200px one.
    let f = bx(&r, &s, "shrink-wide").flex_item.clone().unwrap();
    assert!(close(f.share_fraction(), 0.5));
    // order: -1 puts the last item first.
    let first = bx(&r, &s, "ordered-first");
    assert!(first.flex_item.as_ref().unwrap().index == 0);
}
