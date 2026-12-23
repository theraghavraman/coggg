use cognet_engine::inspect::{BoxInfo, DeclStatus, ValueKind};
use cognet_engine::style::Property;
use cognet_engine::{FixedMeasurer, NodeId, StyledDocument};

const PAGE: &str = r#"<style>
body { margin: 0; color: #222222 }
.card { padding: 10px; border: 2px solid gray; margin: 20px }
p { margin: 0; color: red }
.card p { color: green }
#lead { color: blue }
</style>
<div class=card id=card><p id=lead>Hello <a id=link href="next.html">link</a> text</p><p id=plain>Plain</p></div>"#;

fn setup() -> (StyledDocument, cognet_engine::Rendering) {
    let s = StyledDocument::from_html(PAGE);
    let r = s.render(400.0, &FixedMeasurer);
    (s, r)
}

fn id(s: &StyledDocument, i: &str) -> NodeId {
    s.doc.get_element_by_id(i).unwrap()
}

#[test]
fn hit_test_finds_text_owner() {
    let (s, r) = setup();
    // Card content starts at 20 + 2 + 10 = 32. "Hello " = 6 chars → 48px.
    let hit = |x, y| cognet_engine::hit::hit_test(&r.layout, x, y);
    assert_eq!(hit(35.0, 40.0), Some(id(&s, "lead")));
    assert_eq!(hit(32.0 + 50.0, 40.0), Some(id(&s, "link")));
    // Second paragraph is one line (19.2px) further down.
    assert_eq!(hit(35.0, 32.0 + 19.2 + 5.0), Some(id(&s, "plain")));
}

#[test]
fn hit_test_padding_and_outside() {
    let (s, r) = setup();
    let hit = |x, y| cognet_engine::hit::hit_test(&r.layout, x, y);
    // Inside the card's padding, not on text.
    assert_eq!(hit(25.0, 25.0), Some(id(&s, "card")));
    // To the right of the short text but inside the paragraph box.
    assert_eq!(hit(300.0, 40.0), Some(id(&s, "lead")));
    // In the card's margin: beside it is the body, and above it, where its
    // margin comes out of the body, the page's root.
    assert_eq!(hit(5.0, 25.0), s.doc.body());
    assert_eq!(hit(5.0, 5.0), s.doc.document_element());
    // Below everything: html.
    assert_eq!(hit(5.0, 5000.0), s.doc.document_element());
}

#[test]
fn link_at_walks_up_to_anchor() {
    let (s, _) = setup();
    let text = s.doc.node(id(&s, "link")).children[0];
    let (a, href) = cognet_engine::hit::link_at(&s.doc, text).unwrap();
    assert_eq!(a, id(&s, "link"));
    assert_eq!(href, "next.html");
    assert!(cognet_engine::hit::link_at(&s.doc, id(&s, "plain")).is_none());
}

#[test]
fn explanation_reports_winner_losers_and_sources() {
    let (s, r) = setup();
    let e = s.explain(&r, id(&s, "lead")).unwrap();
    assert_eq!(e.start_tag, r#"<p id="lead">"#);
    let c = e.property(Property::Color).unwrap();
    assert_eq!(c.kind, ValueKind::Declared);
    assert_eq!(c.value, "#0000ff");
    let w = c.winner.as_ref().unwrap();
    assert_eq!(w.selector, "#lead");
    assert_eq!(w.specificity, "(1,0,0)");
    assert_eq!(w.location, "<style> block #1, line 6");
    let losers: Vec<(&str, DeclStatus)> = c
        .others
        .iter()
        .map(|o| (o.selector.as_str(), o.status))
        .collect();
    assert_eq!(
        losers,
        [
            (".card p", DeclStatus::Overridden),
            ("p", DeclStatus::Overridden)
        ]
    );
    // Defaults and UA rules.
    let bg = e.property(Property::BackgroundColor).unwrap();
    assert_eq!(bg.kind, ValueKind::Default);
    let disp = e.property(Property::Display).unwrap();
    assert_eq!(
        disp.winner.as_ref().unwrap().location.split(',').next(),
        Some("user-agent stylesheet")
    );
}

#[test]
fn explanation_reports_inherited_values_with_origin() {
    let (s, r) = setup();
    let e = s.explain(&r, id(&s, "link")).unwrap();
    let fs = e.property(Property::LineHeight).unwrap();
    assert_eq!(fs.kind, ValueKind::Default);
    // Color is declared by the UA sheet for links.
    let c = e.property(Property::Color).unwrap();
    assert_eq!(c.winner.as_ref().unwrap().selector, "a[href]");
    // An element with no own rules inherits from body.
    let s2 = StyledDocument::from_html(
        "<style>body { color: #222222 }</style><div><span id=x>t</span></div>",
    );
    let r2 = s2.render(300.0, &FixedMeasurer);
    let e2 = s2
        .explain(&r2, s2.doc.get_element_by_id("x").unwrap())
        .unwrap();
    let c2 = e2.property(Property::Color).unwrap();
    assert_eq!(c2.kind, ValueKind::Inherited);
    assert_eq!(c2.inherited_from.as_ref().unwrap().1, "body");
    assert_eq!(
        c2.inherited_decl.as_ref().unwrap().declaration,
        "color: #222222"
    );
}

#[test]
fn explanation_box_model_matches_layout() {
    let (s, r) = setup();
    let e = s.explain(&r, id(&s, "card")).unwrap();
    let BoxInfo::Block(d) = e.box_info else {
        panic!("block")
    };
    assert_eq!(d.margin.left, 20.0);
    assert_eq!(d.border.top, 2.0);
    assert_eq!(d.padding.right, 10.0);
    assert_eq!(d.content.width, 400.0 - 64.0);
    assert!(e.layout_notes.iter().any(|n| n.contains("width is auto")));
    assert!(e.paint_items >= 4, "border sides are painted for the card");
    // Inline element: per-line rectangles.
    let e = s.explain(&r, id(&s, "link")).unwrap();
    assert!(matches!(e.box_info, BoxInfo::Inline(ref v) if v.len() == 1));
}

#[test]
fn invalid_declarations_are_reported_as_ignored() {
    let s = StyledDocument::from_html(
        "<style>p { color: green } #x { color: bogus }</style><p id=x>t</p>",
    );
    let r = s.render(300.0, &FixedMeasurer);
    let e = s
        .explain(&r, s.doc.get_element_by_id("x").unwrap())
        .unwrap();
    let c = e.property(Property::Color).unwrap();
    assert_eq!(c.winner.as_ref().unwrap().selector, "p");
    assert_eq!(c.others[0].status, DeclStatus::Invalid);
    assert_eq!(c.others[0].selector, "#x");
}

#[test]
fn explain_text_node_explains_parent() {
    let (s, r) = setup();
    let text = s.doc.node(id(&s, "plain")).children[0];
    assert_eq!(s.explain(&r, text).unwrap().node, id(&s, "plain"));
}
