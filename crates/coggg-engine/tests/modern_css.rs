//! CSS that real sites lean on (CoGgg 1.0): custom properties and var(),
//! calc() and friends, viewport units, box-sizing.

use coggg_engine::layout::Dimensions;
use coggg_engine::style::{computed_text, Property, Size};
use coggg_engine::{FixedMeasurer, StyledDocument};

fn doc(html: &str) -> StyledDocument {
    StyledDocument::from_html(html)
}

fn text(s: &StyledDocument, id: &str, p: Property) -> String {
    let n = s.doc.get_element_by_id(id).unwrap();
    computed_text(p, s.styles.get(n).unwrap())
}

#[test]
fn custom_properties_cascade_inherit_and_fall_back() {
    let s = doc(r#"<style>
        :root { --brand: #ff0000; --pad: 4px 8px; --Case: 3px }
        .card { --brand: #00ff00; color: var(--brand); padding: var(--pad); }
        .inner { background-color: var(--brand); margin-top: var(--missing, 7px); border-top-width: var(--Case) }
        .broken { color: var(--nope); }
        #a { color: blue }
        </style>
        <div id=card class=card><p id=inner class=inner style="border-top-style: solid">x</p></div>
        <p id=root-color style="color: var(--brand)">y</p>
        <div id=a><p id=broken class=broken>z</p></div>"#);
    assert_eq!(text(&s, "card", Property::Color), "#00ff00");
    assert_eq!(text(&s, "card", Property::PaddingRight), "8px");
    assert_eq!(text(&s, "inner", Property::BackgroundColor), "#00ff00");
    assert_eq!(text(&s, "inner", Property::MarginTop), "7px");
    assert_eq!(text(&s, "inner", Property::BorderTopWidth), "3px");
    assert_eq!(text(&s, "root-color", Property::Color), "#ff0000");
    // An unset variable makes the declaration unset: color inherits.
    assert_eq!(text(&s, "broken", Property::Color), "#0000ff");
}

#[test]
fn calc_min_max_clamp_and_viewport_units() {
    let s = doc(r#"<style>
        html { font-size: 10px }
        #a { width: calc(100% - 40px); margin-left: calc(2rem + 1px); }
        #b { width: 50vw; font-size: clamp(12px, 2vw, 40px); }
        #c { width: min(300px, 20rem); height: max(10px, 5vh); }
        </style><div id=a></div><div id=b></div><div id=c></div>"#);
    let st = |id| {
        s.styles
            .get(s.doc.get_element_by_id(id).unwrap())
            .unwrap()
            .clone()
    };
    assert_eq!(st("a").width, Size::Calc(100.0, -40.0));
    assert_eq!(text(&s, "a", Property::MarginLeft), "21px");
    // Default viewport: 1280px wide, 800px assumed high.
    let vw = s.styles.viewport_width;
    assert_eq!(st("b").width, Size::Px(vw / 2.0));
    assert_eq!(st("b").font_size, (vw * 0.02).clamp(12.0, 40.0));
    assert_eq!(st("c").width, Size::Px(200.0));
    assert_eq!(st("c").height, Size::Px(40.0));
    // Layout resolves calc() against the containing block.
    let r = s.render(800.0, &FixedMeasurer);
    let a = r
        .layout
        .find(s.doc.get_element_by_id("a").unwrap())
        .unwrap();
    assert_eq!(a.dims.content.width, 800.0 - 16.0 - 40.0);
}

/// The boxes of the elements with these IDs, on a page `width` wide.
fn boxes<const N: usize>(html: &str, width: f32, ids: [&str; N]) -> [Dimensions; N] {
    let s = doc(html);
    let r = s.render(width, &FixedMeasurer);
    ids.map(|id| {
        let n = s.doc.get_element_by_id(id).unwrap();
        r.layout.find(n).unwrap().dims
    })
}

#[test]
fn min_max_and_clamp_compare_percentages_with_lengths() {
    let html = r#"<body style="margin: 0">
        <div id=a style="width: min(600px,100% - 40px)"></div>
        <div id=b style="width: min(600px, calc(100% - 40px))"></div>
        <div id=c style="width: min(600px, 50%)"></div>
        <div id=d style="width: max(200px, min(700px, 100% - 2 * clamp(20px, 5%, 60px)))"></div>
        <div id=e style="max-width: min(600px, 100% - 40px)"></div>
        <div id=f style="width: 10px; min-width: max(300px, 50%)"></div>
        <div id=g style="width: min(1180px, 100% - 40px); margin: 0 auto"></div>"#;
    let ids = ["a", "b", "c", "d", "e", "f", "g"];
    let widths = |page| boxes(html, page, ids).map(|d| d.content.width);
    assert_eq!(
        widths(1000.0),
        [600.0, 600.0, 500.0, 700.0, 600.0, 500.0, 960.0]
    );
    assert_eq!(
        widths(200.0),
        [160.0, 160.0, 100.0, 200.0, 160.0, 300.0, 160.0]
    );
    // The usual column of a page: the same room on both sides.
    assert_eq!(boxes(html, 1440.0, ["g"])[0].content.x, 130.0);
    assert_eq!(boxes(html, 1000.0, ["g"])[0].content.x, 20.0);
}

#[test]
fn margins_and_padding_take_min_max_and_clamp() {
    let html = r#"<body style="margin: 0">
        <div id=m style="margin: 0 max(20px, (100% - 800px) / 2)"></div>
        <div id=p style="padding: 0 clamp(10px, 5%, 30px)"></div>
        <div id=b style="box-sizing: border-box; width: min(600px, 100% - 40px);
            padding: 0 max(20px, 3%)"></div>"#;
    for (page, margin, padding, border_box, inside) in [
        (1000.0, 100.0, 30.0, 600.0, 540.0),
        (200.0, 20.0, 10.0, 160.0, 120.0),
    ] {
        let [m, p, b] = boxes(html, page, ["m", "p", "b"]);
        assert_eq!((m.margin.left, m.margin.right), (margin, margin));
        assert_eq!(m.content.width, page - 2.0 * margin);
        assert_eq!((p.padding.left, p.padding.right), (padding, padding));
        assert_eq!(p.content.width, page - 2.0 * padding);
        assert_eq!(b.border_box().width, border_box);
        assert_eq!(b.content.width, inside);
    }
}

#[test]
fn gaps_flex_bases_and_tracks_take_percentages_and_functions() {
    let html = r#"<body style="margin: 0">
        <div style="display: flex; gap: min(40px, 3%)">
          <i id=a style="flex: 0 0 min(300px, 50%)"></i><i id=b style="flex: 1"></i></div>
        <div style="display: grid; gap: 2%;
            grid-template-columns: repeat(auto-fit, minmax(min(100%, 300px), 1fr))">
          <i id=c></i><i id=d></i></div>
        <div style="display: flex; flex-direction: column; height: 400px; gap: max(10px, 5%)">
          <i style="height: 50px"></i><i id=e></i></div>
        <div id=top style="display: flex; flex-direction: column; gap: max(10px, 5%)">
          <i style="height: 50px"></i><i id=f></i></div>"#;
    let [a, b, c, d, e, f, top] = boxes(html, 1000.0, ["a", "b", "c", "d", "e", "f", "top"]);
    assert_eq!((a.content.width, b.content.x), (300.0, 330.0));
    assert_eq!((c.content.width, d.content.x), (490.0, 510.0));
    // A row gap's percentage is of the height, if that is known.
    let start = e.content.y - (top.content.y - 400.0);
    assert_eq!(start, 70.0);
    assert_eq!(f.content.y - top.content.y, 60.0);
    let [a, b, c, d] = boxes(html, 200.0, ["a", "b", "c", "d"]);
    assert_eq!((a.content.width, b.content.x), (100.0, 106.0));
    assert_eq!((c.content.width, d.content.x), (200.0, 0.0));
}

#[test]
fn widths_and_padding_stop_at_nothing() {
    let html = r#"<body style="margin: 0">
        <div id=a style="width: min(600px, 100% - 1100px)"></div>
        <div id=b style="width: calc(10% - 500px)"></div>
        <div id=c style="max-width: calc(100% - 1100px)"></div>
        <div id=d style="padding: 0 calc(50% - 600px)"></div>
        <div id=e style="margin: 0 min(10px, 50% - 600px)"></div>"#;
    let [a, b, c, d, e] = boxes(html, 1000.0, ["a", "b", "c", "d", "e"]);
    assert_eq!([a, b, c].map(|d| d.content.width), [0.0; 3]);
    assert_eq!((d.padding.left, d.content.width), (0.0, 1000.0));
    // Margins may be negative.
    assert_eq!((e.margin.left, e.content.width), (-100.0, 1200.0));
}

#[test]
fn the_inspector_explains_functions_with_percentages() {
    let s = doc(r#"<body style="margin: 0">
        <div id=a style="width: min(600px,100% - 40px)"></div>
        <div id=b style="box-sizing: border-box; padding: 0 20px; width: min(600px, 50%)"></div>
        <div id=c style="max-width: min(37.5em, 100%)"></div>
        <div id=d style="box-sizing: border-box; padding: 0 max(20px, 3%);
            width: min(600px, 100% - 40px)"></div>"#);
    let r = s.render(1000.0, &FixedMeasurer);
    let explained = |id| {
        let e = s.explain(&r, s.doc.get_element_by_id(id).unwrap()).unwrap();
        [e.layout_notes, e.style_notes].concat().join("\n")
    };
    let has = |id, note: &str| {
        let all = explained(id);
        assert!(all.contains(note), "{note} is not in:\n{all}");
    };
    has(
        "a",
        "Width 600px: width is min(600px, 100% - 40px), where 100% is the containing block's 1000px",
    );
    has(
        "b",
        "width min(600px, 50%) includes padding and border, so the content box is calc(min(600px, 50%) - 40px)",
    );
    has(
        "b",
        "Width 460px: width is calc(min(600px, 50%) - 40px), where 100% is the containing block's 1000px",
    );
    has("c", "max-width clamps the width from 1000px to 600px");
    has(
        "d",
        "Width 540px: width is calc(min(600px, 100% - 40px) - 2 * max(20px, 3%)), where",
    );
    assert_eq!(text(&s, "a", Property::Width), "min(600px, 100% - 40px)");
    assert_eq!(text(&s, "c", Property::MaxWidth), "min(600px, 100%)");
}

#[test]
fn border_box_sizes_include_padding_and_border() {
    let s = doc(r#"<style>
        * { box-sizing: border-box }
        #a { width: 300px; padding: 10px 20px; border: 5px solid black; height: 100px }
        #b { width: 50%; padding: 0 10px; }
        </style><div id=a></div><div id=b></div>"#);
    let r = s.render(800.0, &FixedMeasurer);
    let b = |id| {
        r.layout
            .find(s.doc.get_element_by_id(id).unwrap())
            .unwrap()
            .dims
    };
    let a = b("a");
    assert_eq!(a.border_box().width, 300.0);
    assert_eq!(a.border_box().height, 100.0);
    assert_eq!(a.content.width, 250.0);
    let bb = b("b");
    assert_eq!(bb.border_box().width, (800.0 - 16.0) / 2.0);
}

#[test]
fn inline_blocks_sit_on_the_line_and_size_to_content() {
    let s = doc(
        r#"<style>a { display: inline-block; padding: 4px 8px; background: blue }
        .w { display: inline-block; width: 100px; height: 40px }</style>
        <p id=p><a id=a>Home</a> <a id=b>About us</a> text <span id=w class=w>box</span> end</p>"#,
    );
    let r = s.render(800.0, &FixedMeasurer);
    let find = |id| {
        r.layout
            .find(s.doc.get_element_by_id(id).unwrap())
            .unwrap()
            .dims
    };
    let (a, b, w) = (find("a"), find("b"), find("w"));
    // FixedMeasurer: 8px a character at 16px.
    assert_eq!(a.content.width, 32.0);
    assert_eq!(a.border_box().width, 48.0);
    assert_eq!(b.content.width, 64.0);
    // Side by side on one line, in order.
    assert!((a.border_box().y - b.border_box().y).abs() < 0.01);
    assert!(b.border_box().x > a.border_box().right());
    assert_eq!(w.content.width, 100.0);
    assert_eq!(w.content.height, 40.0);
    // The 40px box's last line baseline sits on the paragraph's baseline,
    // so the line grows.
    let p = find("p");
    assert!(p.content.height > 40.0);
    // The background is painted once, before the text.
    let a_node = s.doc.get_element_by_id("a").unwrap();
    let rects = r
        .display
        .items
        .iter()
        .filter(|i| {
            i.node == Some(a_node)
                && matches!(i.paint, coggg_engine::Paint::Rect { color, .. } if color.b == 255 && color.r == 0)
        })
        .count();
    assert_eq!(rects, 1);
}

#[test]
fn grid_columns_spans_and_stretch() {
    let s = doc(r#"<style>
        .g { display: grid; grid-template-columns: 100px 1fr 2fr; column-gap: 10px; row-gap: 5px; width: 520px }
        .span { grid-column: span 2 } .full { grid-column: 1 / -1 }
        .tall { height: 50px }
        </style><div class=g id=g>
          <div id=a>a</div><div id=b class=tall>b</div><div id=c>c</div>
          <div id=d class=span>d</div><div id=e>e</div>
          <div id=f class=full>f</div>
        </div>"#);
    let r = s.render(800.0, &FixedMeasurer);
    let bb = |id| {
        r.layout
            .find(s.doc.get_element_by_id(id).unwrap())
            .unwrap()
            .dims
            .border_box()
    };
    // 520 − 20 gaps − 100 = 400 for 1fr + 2fr.
    assert_eq!(bb("a").width, 100.0);
    assert!((bb("b").width - 133.333).abs() < 0.01);
    assert!((bb("c").width - 266.667).abs() < 0.01);
    assert!((bb("c").x - (8.0 + 100.0 + 10.0 + 133.333 + 10.0)).abs() < 0.01);
    // Row 1 is 50px tall; a stretches to it.
    assert_eq!(bb("a").height, 50.0);
    assert_eq!(bb("d").y, 8.0 + 50.0 + 5.0);
    assert!((bb("d").width - 243.333).abs() < 0.01);
    assert_eq!(bb("f").width, 520.0);
    assert!(bb("f").y > bb("e").y);
}

/// `currentcolor` inside something larger, and colours in shorthands (2.2).
#[test]
fn new_colours_work_wherever_a_colour_goes() {
    let s = doc(
        "<style>
           p { color: hsl(120 100% 25%); }
           #a { background: color-mix(in srgb, currentcolor 50%, transparent); border: 2px solid oklch(62.3% .214 259.815); }
           #b { background: linear-gradient(to right in oklab, currentcolor, oklch(1 0 0)); }
           #c { --c: oklch(62.3% .214 259.815); background-color: var(--c); text-decoration: underline color-mix(in srgb, currentcolor, red); }
           @supports (color: oklch(0 0 0)) { #d { color: darkgoldenrod } }
         </style><p id=a>x<p id=b>x<p id=c>x<p id=d>x",
    );
    assert_eq!(
        text(&s, "a", Property::BackgroundColor),
        "rgba(0, 128, 0, 0.50)"
    );
    assert_eq!(text(&s, "a", Property::BorderTopColor), "#2b7fff");
    let b = s.styles.get(s.doc.get_element_by_id("b").unwrap()).unwrap();
    let g = b.background_gradient.as_ref().expect("a gradient");
    assert_eq!(g.stops[0].1.to_string(), "rgb(0, 128, 0)");
    assert_eq!(text(&s, "c", Property::BackgroundColor), "#2b7fff");
    assert_eq!(text(&s, "c", Property::TextDecoration), "underline");
    assert_eq!(text(&s, "d", Property::Color), "#b8860b");
}
