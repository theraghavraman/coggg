//! CoGgg 2.0 beta: ::before/::after, interaction pseudo-classes,
//! gradients, shadows, opacity, visibility and text-transform.

use coggg_engine::dom::DynamicState;
use coggg_engine::style::{computed_text, Property};
use coggg_engine::{FixedMeasurer, Paint, StyledDocument};

fn doc(html: &str) -> StyledDocument {
    StyledDocument::from_html(html)
}

fn id(s: &StyledDocument, i: &str) -> coggg_engine::NodeId {
    s.doc.get_element_by_id(i).unwrap()
}

/// All text the page paints, in order.
fn painted_text(s: &StyledDocument) -> String {
    let r = s.render(800.0, &FixedMeasurer);
    r.display
        .items
        .iter()
        .filter_map(|i| match &i.paint {
            Paint::Text { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("|")
}

#[test]
fn before_and_after_generate_text() {
    let s = doc(r#"<style>
        .q::before { content: "<<" } .q::after { content: ">>" attr(data-x) }
        .no::before { content: none } .plain::before { box-sizing: border-box }
        </style><p id=q class=q data-x="!">mid</p><p class="no plain">only</p>"#);
    let t = painted_text(&s);
    assert!(t.contains("<<|mid|>>!") || t.contains("<<mid>>!"), "{t}");
    assert!(!t.contains("<<only"), "{t}");
    // Only rules with content create elements.
    let generated = s
        .doc
        .descendants(s.doc.root())
        .into_iter()
        .filter(|&n| s.doc.is_generated(n))
        .count();
    assert_eq!(generated, 2);
}

#[test]
fn generated_elements_dont_disturb_structural_selectors() {
    let s = doc(r#"<style>
        li::before { content: "- " }
        li:first-child { color: red } li:last-child { color: blue }
        div:empty { color: green } div::after { content: "x" }
        </style><ul><li id=a>a</li><li id=b>b</li></ul><div id=e></div>"#);
    assert_eq!(
        computed_text(Property::Color, s.styles.get(id(&s, "a")).unwrap()),
        "#ff0000"
    );
    assert_eq!(
        computed_text(Property::Color, s.styles.get(id(&s, "b")).unwrap()),
        "#0000ff"
    );
    assert_eq!(
        computed_text(Property::Color, s.styles.get(id(&s, "e")).unwrap()),
        "#008000"
    );
}

#[test]
fn hover_focus_and_target_follow_the_state() {
    let mut s = doc(r#"<style>
        a { color: black } a:hover { color: red } .box:hover a { text-decoration: underline }
        input:focus { color: blue } p:target { color: green }
        .card:hover::after { content: "!" }
        </style><div class=box id=box><a id=a href=#>link</a></div><input id=i><p id=t>t</p>
        <div class=card id=card>card</div>"#);
    assert!(s.uses_dynamic_state());
    let color =
        |s: &StyledDocument, i| computed_text(Property::Color, s.styles.get(id(s, i)).unwrap());
    assert_eq!(color(&s, "a"), "#000000");
    let a = id(&s, "a");
    assert!(s.set_dynamic_state(DynamicState {
        hover: Some(a),
        ..Default::default()
    }));
    assert_eq!(color(&s, "a"), "#ff0000");
    // Setting the same state again does no work.
    assert!(!s.set_dynamic_state(DynamicState {
        hover: Some(a),
        ..Default::default()
    }));
    let input = id(&s, "i");
    s.set_dynamic_state(DynamicState {
        focus: Some(input),
        target: Some("t".into()),
        ..Default::default()
    });
    assert_eq!(color(&s, "a"), "#000000");
    assert_eq!(color(&s, "i"), "#0000ff");
    assert_eq!(color(&s, "t"), "#008000");
    // A :hover::after box shows only while hovered.
    assert!(!painted_text(&s).contains('!'));
    let card = id(&s, "card");
    s.set_dynamic_state(DynamicState {
        hover: Some(card),
        ..Default::default()
    });
    assert!(painted_text(&s).contains('!'), "{}", painted_text(&s));
}

#[test]
fn a_page_without_dynamic_rules_never_restyles() {
    let mut s = doc("<style>a { color: red }</style><a id=a>x</a>");
    assert!(!s.uses_dynamic_state());
    let a = id(&s, "a");
    assert!(!s.set_dynamic_state(DynamicState {
        hover: Some(a),
        ..Default::default()
    }));
}

#[test]
fn gradients_and_shadows_become_paint_commands() {
    let s = doc(r#"<style>
        #g { background: linear-gradient(to right, red, blue); height: 20px }
        #r { background-image: radial-gradient(circle, #fff, #000); height: 20px }
        #s { box-shadow: 0 2px 4px rgba(0,0,0,.5), inset 0 0 3px red; height: 20px }
        </style><div id=g></div><div id=r></div><div id=s></div>"#);
    let r = s.render(400.0, &FixedMeasurer);
    let grads = r
        .display
        .items
        .iter()
        .filter(|i| matches!(i.paint, Paint::Gradient { .. }))
        .count();
    assert_eq!(grads, 2);
    let shadows: Vec<bool> = r
        .display
        .items
        .iter()
        .filter_map(|i| match i.paint {
            Paint::Shadow { inset, .. } => Some(inset),
            _ => None,
        })
        .collect();
    assert_eq!(shadows, vec![false, true]);
    assert!(computed_text(
        Property::BackgroundImage,
        s.styles.get(id(&s, "g")).unwrap()
    )
    .starts_with("linear-gradient(90deg"));
}

#[test]
fn opacity_visibility_and_text_transform() {
    let s = doc(r#"<style>
        #o { opacity: .5; color: rgb(0,0,0) } #h { visibility: hidden }
        #h span { visibility: visible } #u { text-transform: uppercase }
        #c { text-transform: capitalize }
        </style><p id=o>fade</p><p id=h>gone <span>back</span></p><p id=u>loud</p><p id=c>two words</p>"#);
    let r = s.render(400.0, &FixedMeasurer);
    let alpha = r
        .display
        .items
        .iter()
        .find_map(|i| match &i.paint {
            Paint::Text { text, color, .. } if text.contains("fade") => Some(color.a),
            _ => None,
        })
        .unwrap();
    assert_eq!(alpha, 128);
    let t = painted_text(&s);
    assert!(!t.contains("gone"), "{t}");
    assert!(t.contains("back"), "{t}");
    assert!(t.contains("LOUD"), "{t}");
    assert!(t.contains("Two Words"), "{t}");
}

#[test]
fn inline_padding_margin_and_border_take_room_on_the_line() {
    let s = doc(r#"<style>
        p { font-size: 10px }
        .tag { padding: 0 8px; margin-left: 5px; border: 2px solid red; background: yellow }
        </style><p>ab<span class=tag id=t>cd</span>ef</p><p>ab<span>cd</span>ef</p>"#);
    let r = s.render(800.0, &FixedMeasurer);
    let texts: Vec<(String, f32)> = r
        .display
        .items
        .iter()
        .filter_map(|i| match &i.paint {
            Paint::Text { text, x, .. } => Some((text.to_string(), *x)),
            _ => None,
        })
        .collect();
    let x_of = |t: &str, nth: usize| {
        texts
            .iter()
            .filter(|(s, _)| s == t)
            .nth(nth)
            .map(|(_, x)| *x)
            .unwrap()
    };
    // margin 5 + border 2 + padding 8 before "cd"; the same after it.
    let shift = x_of("cd", 0) - x_of("cd", 1);
    assert!((shift - 15.0).abs() < 0.5, "{texts:?}");
    let shift_after = x_of("ef", 0) - x_of("ef", 1);
    assert!((shift_after - 25.0).abs() < 0.5, "{texts:?}");
    // The background covers padding and border but not the margin.
    let t = id(&s, "t");
    let bg = r
        .display
        .items
        .iter()
        .find_map(|i| match &i.paint {
            Paint::Rect { rect, color } if i.node == Some(t) && color.g > 200 && color.b < 50 => {
                Some(*rect)
            }
            _ => None,
        })
        .expect("background painted");
    assert!(
        (bg.x - (x_of("cd", 0) - 10.0)).abs() < 0.5,
        "{bg:?} {texts:?}"
    );
    assert!(r.display.items.iter().any(|i| i.node == Some(t)
        && matches!(i.paint, Paint::Rect { color, .. } if color.r > 200 && color.g < 50)));
}

#[test]
fn overflow_auto_boxes_scroll_their_content() {
    let mut s = doc(r#"<style>
        body { margin: 0 } p { margin: 0; height: 20px }
        #box { height: 50px; overflow: auto }
        </style><div id=box><p id=a>a</p><p>b</p><p>c</p><p id=d>d</p><p>e</p></div><p id=after>after</p>"#);
    let boxn = id(&s, "box");
    let r = s.render(800.0, &FixedMeasurer);
    let sc = r
        .layout
        .scrollers
        .iter()
        .find(|x| x.node == boxn)
        .expect("scroller");
    assert!((sc.max - 50.0).abs() < 0.5, "{sc:?}");
    assert_eq!(sc.offset, 0.0);
    // The box keeps its height; the page doesn't grow with its content.
    assert_eq!(
        coggg_engine::hit::hit_test(&r.layout, 5.0, 55.0),
        Some(id(&s, "after"))
    );
    // Scrolled by 30px: "d" (at 60px) shows at 30px, "a" can't be clicked.
    s.doc.scroll.insert(boxn, 30.0);
    let r = s.render(800.0, &FixedMeasurer);
    let d = r.layout.find(id(&s, "d")).unwrap();
    assert!((d.dims.content.y - 30.0).abs() < 0.5, "{:?}", d.dims);
    assert_eq!(
        coggg_engine::hit::hit_test(&r.layout, 5.0, 35.0),
        Some(id(&s, "d"))
    );
    assert_eq!(
        coggg_engine::hit::scroller_at(&r.layout, 5.0, 10.0, 10.0),
        Some(boxn)
    );
    // Past the end it stops at the end, and a bar shows where it is.
    s.doc.scroll.insert(boxn, 999.0);
    let r = s.render(800.0, &FixedMeasurer);
    let sc = r.layout.scrollers.iter().find(|x| x.node == boxn).unwrap();
    assert_eq!(sc.offset, sc.max);
    assert_eq!(
        coggg_engine::hit::scroller_at(&r.layout, 5.0, 10.0, 10.0),
        None
    );
    assert!(r
        .display
        .items
        .iter()
        .any(|i| i.node == Some(boxn) && matches!(i.paint, Paint::RoundedRect { .. })));
}

#[test]
fn outlines_are_drawn_around_the_box_and_take_no_room() {
    let s = doc(r#"<style>
        div { width: 100px; height: 40px; margin: 20px; border: 2px solid #999 }
        #o { outline: 4px solid red }
        #f { outline: rgb(0, 0, 255) dashed 0.25em; outline-offset: -10px }
        </style><div id=o></div><div id=f></div><div id=n></div>"#);
    let st = |i| s.styles.get(id(&s, i)).unwrap();
    assert_eq!(computed_text(Property::OutlineWidth, st("o")), "4px");
    assert_eq!(computed_text(Property::OutlineStyle, st("o")), "solid");
    assert_eq!(computed_text(Property::OutlineWidth, st("f")), "4px");
    assert_eq!(computed_text(Property::OutlineOffset, st("f")), "-10px");
    assert_eq!(computed_text(Property::OutlineStyle, st("n")), "none");
    assert!(coggg_engine::style::accepts("outline", "auto 2px"));
    assert!(!coggg_engine::style::accepts("outline-style", "hidden"));
    let r = s.render(400.0, &FixedMeasurer);
    let of = |node, color: coggg_engine::css::values::Color| {
        let mut b = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for i in r.display.items.iter().filter(|i| i.node == Some(node)) {
            if let Paint::Rect { rect, color: c } = &i.paint {
                if *c == color {
                    b = (
                        b.0.min(rect.x),
                        b.1.min(rect.y),
                        b.2.max(rect.right()),
                        b.3.max(rect.bottom()),
                    );
                }
            }
        }
        b
    };
    let red = coggg_engine::css::values::Color {
        r: 255,
        g: 0,
        b: 0,
        a: 255,
    };
    // The border box is 104 by 44 at (28, 20); the outline is 4px around it.
    assert_eq!(of(id(&s, "o"), red), (24.0, 16.0, 136.0, 68.0));
    let blue = coggg_engine::css::values::Color {
        r: 0,
        g: 0,
        b: 255,
        a: 255,
    };
    let (x0, y0, x1, y1) = of(id(&s, "f"), blue);
    // Inside the border box, 10px in from it.
    let near = |a: f32, b: f32| (a - b).abs() < 0.01;
    assert!(
        near(x0, 34.0) && near(x1, 126.0) && y0 > 80.0 && y1 < 150.0,
        "{x0} {y0} {x1} {y1}"
    );
    // The boxes are where they would be without outlines.
    let without = doc(
        r#"<style>div { width: 100px; height: 40px; margin: 20px; border: 2px solid #999 }</style><div></div><div></div><div></div>"#,
    );
    assert_eq!(
        r.layout.height,
        without.render(400.0, &FixedMeasurer).layout.height
    );
}

#[test]
fn cursor_is_inherited_and_takes_the_window_s_own_pointers_only() {
    let s = doc(r#"<div id=a style="cursor: zoom-in"><span id=b>x</span></div><p id=c>y</p>"#);
    let st = |i| s.styles.get(id(&s, i)).unwrap();
    assert_eq!(computed_text(Property::Cursor, st("b")), "zoom-in");
    assert_eq!(computed_text(Property::Cursor, st("c")), "auto");
    assert!(coggg_engine::style::accepts("cursor", "nwse-resize"));
    // Pictures of a page's own aren't shown yet, so they aren't taken.
    assert!(!coggg_engine::style::accepts("cursor", "url(a.png), auto"));
    assert!(!coggg_engine::style::accepts("cursor", "hand"));
}

#[test]
fn opacity_multiplies_down_a_deep_tree() {
    let mut inner = String::from("<p id=d style='opacity: .5'>deep</p><p>near</p>");
    for _ in 0..30 {
        inner = format!("<div>{inner}</div>");
    }
    let s = doc(&format!(
        "<style>p {{ color: rgb(0,0,0) }}</style><div style='opacity: .5'>{inner}</div><p>plain</p>"
    ));
    let r = s.render(400.0, &FixedMeasurer);
    let alpha = |w: &str| {
        r.display.items.iter().find_map(|i| match &i.paint {
            Paint::Text { text, color, .. } if text.contains(w) => Some(color.a),
            _ => None,
        })
    };
    assert_eq!(alpha("deep"), Some(64));
    assert_eq!(alpha("near"), Some(128));
    assert_eq!(alpha("plain"), Some(255));
}

#[test]
fn decoration_lines_take_their_box_s_style_color_and_place() {
    let s = doc(
        "<style>body { margin: 0; font-size: 20px } p { margin: 0; color: rgb(0,0,0) }</style>\
        <p id=a style='text-decoration: underline dashed rgb(255,0,0) 4px'>ab cd</p>\
        <p id=b style='text-decoration: underline double; text-underline-offset: 6px'>ab</p>\
        <p id=c style='text-decoration-line: overline'>ab</p>\
        <p id=d style='text-decoration: none wavy'>ab</p>",
    );
    let r = s.render(400.0, &FixedMeasurer);
    let a = id(&s, "a");
    let b = id(&s, "b");
    let c = id(&s, "c");
    let rects = |n| -> Vec<(coggg_engine::layout::Rect, coggg_engine::css::values::Color)> {
        r.display
            .items
            .iter()
            .filter(|i| {
                i.node
                    .is_some_and(|o| o == n || s.doc.flat_parent(o) == Some(n))
            })
            .filter_map(|i| match &i.paint {
                Paint::Rect { rect, color } => Some((*rect, *color)),
                _ => None,
            })
            .collect()
    };
    // Dashes 12px long, 4px thick, red, below the text.
    let a = rects(a);
    assert!(a.len() >= 3, "{a:?}");
    assert!(a
        .iter()
        .all(|(r, c)| r.height == 4.0 && r.width <= 12.0 && c.r == 255));
    // Two lines, the first 6px below the baseline.
    let b = rects(b);
    assert_eq!(b.len(), 2, "{b:?}");
    assert!((b[1].0.y - b[0].0.y - 2.0 * b[0].0.height).abs() < 1e-3);
    // Overline over the text, in the text's color.
    let c = rects(c);
    assert_eq!(c.len(), 1);
    assert_eq!(c[0].1.r, 0);
    assert!(c[0].0.y < 60.0 && c[0].0.y >= 40.0);
    // `none` draws nothing, wavy or not.
    let d = id(&s, "d");
    assert!(r
        .display
        .items
        .iter()
        .all(|i| i.node != Some(d) || !matches!(i.paint, Paint::Polyline { .. })));
}

#[test]
fn a_clip_path_box_keeps_the_box_s_round_corners() {
    let s = doc(
        "<style>body { margin: 0 } div { width: 50px; height: 50px; border: 25px solid green; \
        border-radius: 50px; clip-path: border-box; outline: 8px solid red }\
        #p { clip-path: padding-box; margin-top: 10px }</style><div id=b></div><div id=p></div>",
    );
    let r = s.render(400.0, &FixedMeasurer);
    let shapes: Vec<_> = r
        .display
        .items
        .iter()
        .filter_map(|i| match &i.paint {
            Paint::Begin(g) => g.shape.clone(),
            _ => None,
        })
        .collect();
    assert_eq!(shapes.len(), 2);
    // A circle 100px across: the middle is in, the corner of its square isn't.
    assert!(shapes[0].contains(50.0, 50.0));
    assert!(!shapes[0].contains(3.0, 3.0));
    // The padding box's corners are rounded by what the border leaves: 25px.
    let p = &shapes[1];
    let top = 110.0 + 25.0;
    assert!(p.contains(25.0 + 25.0, top + 25.0));
    assert!(!p.contains(25.0 + 2.0, top + 2.0));
}
