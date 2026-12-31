use coggg_engine::css::{
    parse_media_query_list, parse_stylesheet, MediaFeature, MediaQuery, Origin,
};
use coggg_engine::inspect::DeclStatus;
use coggg_engine::style::{computed_text, FlexDirection, Property};
use coggg_engine::{FixedMeasurer, StyledDocument};

const PAGE: &str = r#"<style>
.box { color: red; }
@media (min-width: 720px) {
  .box { color: green; }
}
@media (max-width: 719px) {
  .box { background-color: yellow; }
}
</style><div class=box id=b>x</div>"#;

fn color_at(s: &StyledDocument, width: f32) -> String {
    let styles = s.styles_at(width);
    computed_text(
        Property::Color,
        styles.get(s.doc.get_element_by_id("b").unwrap()).unwrap(),
    )
}

#[test]
fn parses_supported_queries() {
    assert_eq!(
        parse_media_query_list("(min-width: 720px)"),
        vec![MediaQuery::Supported {
            kind: 0,
            features: vec![MediaFeature::MinWidth(720.0)]
        }]
    );
    let q = parse_media_query_list("screen and (min-width: 400px) and (max-width: 800px)");
    assert!(q[0].matches(400.0) && q[0].matches(800.0));
    assert!(!q[0].matches(399.0) && !q[0].matches(801.0));
    assert!(!parse_media_query_list("print")[0].matches(1000.0));
    // On paper (3.8) it is the other way round.
    coggg_engine::css::for_paper(|| {
        assert!(parse_media_query_list("print")[0].matches(1000.0));
        assert!(!parse_media_query_list("screen")[0].matches(1000.0));
        assert!(parse_media_query_list("all")[0].matches(1000.0));
    });
    assert!(parse_media_query_list("only screen")[0].matches(10.0));
    // 2.0.1: `not`, em/rem lengths and range syntax are supported now
    // (tests/modern_cascade.rs).
    for bad in [
        "(orientation: landscape)",
        "not",
        "(min-width: 40vw)",
        "(height >= 600px)",
        "screen (min-width: 1px)",
        "(min-width 1px)",
        "fancy",
    ] {
        assert!(
            matches!(parse_media_query_list(bad)[0], MediaQuery::Unsupported(_)),
            "{bad}"
        );
    }
    // A list matches if any member matches; unsupported members never do.
    let list = parse_media_query_list("(orientation: portrait), (max-width: 500px)");
    assert!(!list[0].matches(400.0) && list[1].matches(400.0));
}

#[test]
fn below_at_and_above_the_breakpoint() {
    let s = StyledDocument::from_html(PAGE);
    assert_eq!(color_at(&s, 719.0), "#ff0000");
    assert_eq!(color_at(&s, 720.0), "#008000", "min-width is inclusive");
    assert_eq!(color_at(&s, 721.0), "#008000");
    let bg = |w: f32| {
        let st = s.styles_at(w);
        computed_text(
            Property::BackgroundColor,
            st.get(s.doc.get_element_by_id("b").unwrap()).unwrap(),
        )
    };
    assert_eq!(bg(719.0), "#ffff00", "max-width is inclusive");
    assert_eq!(bg(720.0), "transparent");
}

#[test]
fn rules_keep_order_lines_and_media_links() {
    let sheet = parse_stylesheet(
        PAGE.split("<style>")
            .nth(1)
            .unwrap()
            .split("</style>")
            .next()
            .unwrap(),
        Origin::Author,
        "t",
        None,
    );
    assert_eq!(sheet.rules.len(), 3);
    assert_eq!(sheet.media.len(), 2);
    let lines: Vec<usize> = sheet.rules.iter().map(|r| r.line).collect();
    assert_eq!(lines, [2, 4, 7]);
    assert_eq!(sheet.rules[0].media, None);
    assert_eq!(sheet.rules[1].media, Some(0));
    assert_eq!(sheet.media[0].line, 3);
    assert_eq!(sheet.media[0].text, "(min-width: 720px)");
    assert_eq!(sheet.rules[1].declarations[0].line, 4);
}

#[test]
fn unsupported_blocks_are_skipped_but_neighbours_survive() {
    let css = "
        a { color: red }
        @media (orientation: landscape) { a { color: blue } }
        @media print { a { color: purple } }
        @supports (made-up: grid) { a { color: orange } }
        @font-face { font-family: x; src: url(x.woff) }
        a { background-color: yellow }
        @media screen and (min-width: 0px) { a { margin-left: 3px } }
    ";
    let doc = coggg_engine::html::parse("<a id=a>x</a>");
    let s = StyledDocument::new(
        doc,
        vec![parse_stylesheet(css, Origin::Author, "t.css", None)],
    );
    let st = s.styles_at(1000.0);
    let a = st.get(s.doc.get_element_by_id("a").unwrap()).unwrap();
    assert_eq!(computed_text(Property::Color, a), "#ff0000");
    assert_eq!(computed_text(Property::BackgroundColor, a), "#ffff00");
    assert_eq!(computed_text(Property::MarginLeft, a), "3px");
    assert!(s.sheets[0].media[0].is_unsupported());
    assert!(
        !s.sheets[0].media[1].is_unsupported(),
        "print is supported, just false"
    );
}

#[test]
fn media_rules_follow_normal_cascade_order() {
    // Equal specificity: the later rule wins whether or not it is in a media
    // block; a more specific rule wins regardless of media.
    let html = r#"<style>
    #x { color: blue }
    p { color: red }
    @media (min-width: 100px) { p { color: green } }
    p { background-color: red }
    @media (min-width: 100px) { p { background-color: green } }
    p { background-color: black }
    </style><p id=x>t</p>"#;
    let s = StyledDocument::from_html(html);
    let st = s.styles_at(500.0);
    let p = st.get(s.doc.get_element_by_id("x").unwrap()).unwrap();
    assert_eq!(computed_text(Property::Color, p), "#0000ff");
    assert_eq!(computed_text(Property::BackgroundColor, p), "#000000");
}

#[test]
fn nested_media_blocks_require_both_conditions() {
    let html = r#"<style>
    @media (min-width: 500px) { @media (max-width: 800px) { p { color: green } } }
    </style><p id=p>t</p>"#;
    let s = StyledDocument::from_html(html);
    let c = |w: f32| {
        let st = s.styles_at(w);
        computed_text(
            Property::Color,
            st.get(s.doc.get_element_by_id("p").unwrap()).unwrap(),
        )
    };
    assert_eq!(c(499.0), "#000000");
    assert_eq!(c(600.0), "#008000");
    assert_eq!(c(801.0), "#000000");
    assert_eq!(
        s.sheets[0].media_text(s.sheets[0].rules[0].media).unwrap(),
        "(min-width: 500px) and (max-width: 800px)"
    );
}

#[test]
fn styles_are_reused_until_the_breakpoint_changes() {
    let s = StyledDocument::from_html(PAGE);
    let a = s.styles_at(800.0);
    let b = s.styles_at(800.0);
    assert!(std::sync::Arc::ptr_eq(&a, &b));
    let c = s.styles_at(900.0);
    assert_eq!(
        c.viewport_width, 900.0,
        "recorded width follows the viewport"
    );
    let d = s.styles_at(700.0);
    assert_eq!(d.viewport_width, 700.0);
}

#[test]
fn inspector_reports_condition_viewport_and_source() {
    let s = StyledDocument::from_html(PAGE);
    let node = s.doc.get_element_by_id("b").unwrap();

    let wide = s.render(900.0, &FixedMeasurer);
    let e = s.explain(&wide, node).unwrap();
    assert_eq!(e.viewport_width, 900.0);
    let c = e.property(Property::Color).unwrap();
    let w = c.winner.as_ref().unwrap();
    assert_eq!(w.media.as_deref(), Some("(min-width: 720px)"));
    assert_eq!(w.media_line, Some(3));
    assert_eq!(w.location, "<style> block #1, line 4");
    assert!(coggg_engine::inspect::media_summary(w, e.viewport_width)
        .unwrap()
        .contains("matches at viewport width 900px"));
    assert!(e
        .to_text()
        .contains("@media (min-width: 720px) (line 3): matches at viewport width 900px"));

    let narrow = s.render(600.0, &FixedMeasurer);
    let e = s.explain(&narrow, node).unwrap();
    let c = e.property(Property::Color).unwrap();
    assert_eq!(c.winner.as_ref().unwrap().media, None);
    let inactive = c
        .others
        .iter()
        .find(|o| o.status == DeclStatus::MediaInactive)
        .unwrap();
    assert_eq!(inactive.declaration, "color: green");
    assert!(e
        .to_text()
        .contains("does not match at viewport width 600px"));
}

#[test]
fn bundled_responsive_demo_switches_direction() {
    let html = include_str!("../../../demo/responsive.html");
    let s = StyledDocument::from_html(html);
    let cards = s.doc.get_element_by_id("cards").unwrap();
    for (w, dir) in [
        (719.0, FlexDirection::Column),
        (720.0, FlexDirection::Row),
        (721.0, FlexDirection::Row),
    ] {
        assert_eq!(
            s.styles_at(w).get(cards).unwrap().flex_direction,
            dir,
            "at {w}"
        );
    }
}

#[test]
fn color_bits_monochrome_and_palette_are_those_of_a_color_screen() {
    let yes = |q: &str| parse_media_query_list(q).iter().any(|q| q.matches(1000.0));
    assert!(yes("all and (min-color: 0)"));
    assert!(yes("(min-color: 1), (min-monochrome: 1)"));
    assert!(yes(
        "(color: 8) and (monochrome: 0) and (max-color-index: 0)"
    ));
    assert!(!yes("(max-color: 0)"));
    assert!(!yes("(min-monochrome: 1)"));
    assert!(!yes("(min-color: -1)"));
    assert!(!yes("(min-color: bogus)"));
}
