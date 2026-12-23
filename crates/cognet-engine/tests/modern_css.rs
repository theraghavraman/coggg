//! CSS that real sites lean on (Cognet 1.0): custom properties and var(),
//! calc() and friends, viewport units, box-sizing.

use cognet_engine::style::{computed_text, Property, Size};
use cognet_engine::{FixedMeasurer, StyledDocument};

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
                && matches!(i.paint, cognet_engine::Paint::Rect { color, .. } if color.b == 255 && color.r == 0)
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
