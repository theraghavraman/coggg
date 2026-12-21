//! Cognet 2.0 beta: ::before/::after, interaction pseudo-classes,
//! gradients, shadows, opacity, visibility and text-transform.

use cognet_engine::dom::DynamicState;
use cognet_engine::style::{computed_text, Property};
use cognet_engine::{FixedMeasurer, Paint, StyledDocument};

fn doc(html: &str) -> StyledDocument {
    StyledDocument::from_html(html)
}

fn id(s: &StyledDocument, i: &str) -> cognet_engine::NodeId {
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
