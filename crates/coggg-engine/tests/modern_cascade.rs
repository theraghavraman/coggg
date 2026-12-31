//! 2.0.1 regression tests for pages whose layout fell apart in 2.0.0:
//! session notices marked `hidden` were drawn, navigation styled inside
//! `@layer` or `@supports` blocks was dropped (a bulleted list, a menu
//! filling the window), em-based and range media queries never matched,
//! and `media="print"` sheets applied on screen. See
//! fixtures/rendering/repo-page.html for the page-sized reproduction.

use coggg_engine::css::{parse_media_query_list, supports_condition};
use coggg_engine::style::{computed_text, sheet_sources, Property, SheetSource};
use coggg_engine::StyledDocument;

fn prop_at(html: &str, id: &str, p: Property, width: f32) -> String {
    let s = StyledDocument::from_html(html);
    let st = s.styles_at(width);
    computed_text(p, st.get(s.doc.get_element_by_id(id).unwrap()).unwrap())
}

fn display(html: &str, id: &str) -> String {
    prop_at(html, id, Property::Display, 1024.0)
}

fn color(html: &str, id: &str) -> String {
    prop_at(html, id, Property::Color, 1024.0)
}

#[test]
fn hidden_attribute_hides_by_default() {
    let html = r#"<div id=n hidden>You signed in with another tab or window.</div>
        <p id=v hidden=until-found>findable</p><span id=s>shown</span>"#;
    assert_eq!(display(html, "n"), "none");
    assert_eq!(
        display(html, "v"),
        "block",
        "until-found stays in the layout"
    );
    assert_eq!(display(html, "s"), "inline");
    // As in other browsers, a page's own display value still wins over the
    // user-agent rule...
    let html = r#"<style>.notice { display: flex }</style><div id=n class=notice hidden>x</div>"#;
    assert_eq!(display(html, "n"), "flex");
    // ...unless the page reinforces [hidden], as most frameworks do.
    let html = r#"<style>[hidden] { display: none !important } .notice { display: flex }</style>
        <div id=n class=notice hidden>x</div>"#;
    assert_eq!(display(html, "n"), "none");
}

#[test]
fn layered_rules_apply_and_unlayered_rules_win() {
    let html = r#"<style>
        @layer components { #x .tabs { display: flex; color: red } }
        .tabs { color: green }
    </style><div id=x><ul id=t class=tabs><li>Code</li></ul></div>"#;
    assert_eq!(
        display(html, "t"),
        "flex",
        "rules inside @layer are applied"
    );
    assert_eq!(
        color(html, "t"),
        "#008000",
        "an unlayered rule beats a layered one whatever its specificity"
    );
}

#[test]
fn layer_order_comes_from_first_mention() {
    // The statement fixes the order: base < components, even though the
    // components block comes first in the sheet.
    let html = r#"<style>
        @layer base, components;
        @layer components { p { color: green } }
        @layer base { #p { color: red } }
    </style><p id=p>x</p>"#;
    assert_eq!(color(html, "p"), "#008000");
    // Without a statement, the later layer wins.
    let html = r#"<style>
        @layer one { #p { color: red } }
        @layer two { p { color: green } }
    </style><p id=p>x</p>"#;
    assert_eq!(color(html, "p"), "#008000");
}

#[test]
fn important_reverses_layer_order() {
    let html = r#"<style>
        @layer base { [hidden] { display: none !important } }
        @layer components { .notice { display: flex !important } }
        .notice { display: flex }
    </style><div id=n class=notice hidden>x</div>"#;
    assert_eq!(
        display(html, "n"),
        "none",
        "an !important rule in an earlier layer beats later layers and unlayered rules"
    );
}

#[test]
fn nested_layers_rank_below_their_parent() {
    let html = r#"<style>
        @layer a { p { color: green } @layer b { #p { color: red } } }
        @layer c.d { span { color: blue } }
    </style><p id=p>x</p><span id=s>y</span>"#;
    assert_eq!(color(html, "p"), "#008000", "a's own rules beat a.b");
    assert_eq!(color(html, "s"), "#0000ff");
}

#[test]
fn layers_are_ordered_across_sheets() {
    let html = r#"<style>@layer reset, base;</style>
        <style>@layer base { p { color: green } }</style>
        <style>@layer reset { #p { color: red } }</style><p id=p>x</p>"#;
    assert_eq!(color(html, "p"), "#008000");
}

#[test]
fn supports_blocks_are_evaluated() {
    let html = r#"<style>
        @supports (display: grid) { #g { display: grid } }
        @supports not (display: grid) { #g { color: red } }
        @supports (display: flex) and (gap: 1px) { #f { display: flex } }
        @supports (-webkit-made-up: 1) or (display: flex) { #o { display: flex } }
        @supports (made-up-property: 1) { #u { display: flex } }
        @supports selector(:is(a, b)) { #s { color: green } }
    </style><div id=g>g</div><div id=f>f</div><div id=o>o</div><div id=u>u</div><p id=s>s</p>"#;
    assert_eq!(display(html, "g"), "grid");
    assert_eq!(color(html, "g"), "#000000");
    assert_eq!(display(html, "f"), "flex");
    assert_eq!(display(html, "o"), "flex");
    assert_eq!(display(html, "u"), "block");
    assert_eq!(color(html, "s"), "#008000");
    // `contents` is laid out since 2.1; `ruby` still isn't.
    assert_eq!(supports_condition("(display: contents)"), Some(true));
    assert_eq!(supports_condition("(display: ruby)"), Some(false));
    assert_eq!(supports_condition("((display: flex))"), Some(true));
    assert_eq!(supports_condition("(display: flex) and"), None);
    assert_eq!(supports_condition("(--brand: red)"), Some(true));
    // A value it doesn't understand isn't supported, though the property is.
    assert_eq!(supports_condition("(color: notacolor)"), Some(false));
    assert_eq!(supports_condition("(color: rgb(1 2 3 / 50%))"), Some(true));
    assert_eq!(supports_condition("(outline-style: bogus)"), Some(false));
    assert_eq!(
        supports_condition("(gap: 1rem) and (aspect-ratio: 16 / 9)"),
        Some(true)
    );
    assert_eq!(supports_condition("not (width: banana)"), Some(true));
}

#[test]
fn em_rem_range_and_not_media_queries() {
    let matches = |q: &str, w: f32| parse_media_query_list(q).iter().any(|m| m.matches(w));
    // 48em = 768px.
    assert!(matches("(min-width: 48em)", 768.0) && !matches("(min-width: 48em)", 767.0));
    assert!(matches("(max-width: 47.99em)", 767.0) && !matches("(max-width: 47.99em)", 768.0));
    assert!(matches("screen and (min-width: 40rem)", 640.0));
    // Range syntax.
    assert!(matches("(width >= 768px)", 768.0) && !matches("(width >= 768px)", 767.0));
    assert!(matches("(width < 768px)", 767.0) && !matches("(width < 768px)", 768.0));
    assert!(matches("(768px <= width)", 800.0));
    assert!(matches("(400px <= width <= 700px)", 400.0));
    assert!(!matches("(400px < width < 700px)", 400.0));
    assert!(
        !matches("(400px <= width >= 700px)", 800.0),
        "mixed directions are invalid"
    );
    // not.
    assert!(matches("not print", 100.0));
    assert!(!matches("not screen and (min-width: 500px)", 600.0));
    assert!(matches("not screen and (min-width: 500px)", 400.0));
    // Features answered for a desktop window.
    assert!(matches("(prefers-color-scheme: light)", 1.0));
    assert!(!matches("(prefers-color-scheme: dark)", 1.0));
    assert!(matches("(-webkit-min-device-pixel-ratio: 0)", 1.0));
    assert!(!matches("(-webkit-min-device-pixel-ratio: 1.5)", 1.0));
    assert!(!matches("(min-resolution: 192dpi)", 1.0));
    assert!(matches("(max-resolution: 1dppx)", 1.0));
    assert!(matches("(hover: hover) and (pointer: fine)", 1.0));
    assert!(!matches("(prefers-reduced-motion: reduce)", 1.0));
    // Still unsupported: never matches.
    assert!(!matches("(orientation: landscape)", 1000.0));
    assert!(!matches("(min-height: 1px)", 1000.0));
}

#[test]
fn responsive_navigation_collapses_on_narrow_windows() {
    let html = r#"<style>
        .menu { display: flex }
        @media (max-width: 47.99em) { .menu { display: none } }
        @media (width < 768px) { .toggle { display: block } }
        .toggle { display: none }
    </style><button id=t class=toggle>Menu</button><ul id=m class=menu><li>a</li></ul>"#;
    assert_eq!(prop_at(html, "m", Property::Display, 600.0), "none");
    assert_eq!(prop_at(html, "m", Property::Display, 1280.0), "flex");
}

#[test]
fn media_attribute_limits_a_sheet() {
    let html = r#"<style media="print">#p { display: none }</style>
        <style media="screen and (min-width: 600px)">#p { color: green }</style>
        <p id=p>x</p>"#;
    assert_eq!(prop_at(html, "p", Property::Display, 1024.0), "block");
    assert_eq!(prop_at(html, "p", Property::Color, 1024.0), "#008000");
    assert_eq!(prop_at(html, "p", Property::Color, 500.0), "#000000");
}

#[test]
fn alternate_and_disabled_link_sheets_are_not_listed() {
    let doc = coggg_engine::html::parse(
        r#"<link rel=stylesheet href=a.css media=print>
           <link rel="alternate stylesheet" title=x href=b.css>
           <link rel=stylesheet href=c.css disabled>
           <link rel=stylesheet href=d.css>"#,
    );
    let links: Vec<(String, Option<String>)> = sheet_sources(&doc)
        .into_iter()
        .filter_map(|s| match s {
            SheetSource::Link { href, media, .. } => Some((href, media)),
            _ => None,
        })
        .collect();
    assert_eq!(
        links,
        vec![
            ("a.css".to_string(), Some("print".to_string())),
            ("d.css".to_string(), None)
        ]
    );
}

#[test]
fn inspector_names_the_winning_layer() {
    let s = StyledDocument::from_html(
        r#"<style>@layer components { #p { color: green } }</style><p id=p>x</p>"#,
    );
    let st = s.styles_at(1024.0);
    let ns = st.node(s.doc.get_element_by_id("p").unwrap()).unwrap();
    let coggg_engine::style::Source::Declared(i) = ns.source(Property::Color) else {
        panic!("declared");
    };
    assert_eq!(
        st.location(ns, &ns.matched[i]),
        "<style> block #1, line 1, @layer components"
    );
}
