use cognet_engine::css::selector::parse_selector;
use cognet_engine::css::values::Color;
use cognet_engine::css::{parse_stylesheet, Origin};
use cognet_engine::style::{computed_text, Property, Size, Source};
use cognet_engine::{NodeId, StyledDocument};

fn styled(html: &str) -> StyledDocument {
    StyledDocument::from_html(html)
}

fn by_id(s: &StyledDocument, id: &str) -> NodeId {
    s.doc
        .get_element_by_id(id)
        .unwrap_or_else(|| panic!("#{id}"))
}

fn color(s: &StyledDocument, id: &str) -> String {
    computed_text(Property::Color, s.styles.get(by_id(s, id)).unwrap())
}

#[test]
fn parses_rules_comments_and_line_numbers() {
    let sheet = parse_stylesheet(
        "/* c */\nh1, .a { color: red; margin: 1px 2px }\n\n#b{padding:0 !important}\n@media x { p { color: blue } }\na:hover { color: green }\n",
        Origin::Author,
        "t.css",
        None,
    );
    // Since v0.2 the @media block is parsed: its rule is kept, linked to an
    // unsupported (never matching) media query. Since v0.9 the :hover rule
    // is kept too; it just never matches.
    assert_eq!(sheet.rules.len(), 4);
    assert_eq!(sheet.rules[2].media, Some(0));
    assert!(sheet.media[0].is_unsupported());
    let r0 = &sheet.rules[0];
    assert_eq!(r0.selectors.len(), 2);
    assert_eq!(r0.line, 2);
    let props: Vec<_> = r0
        .declarations
        .iter()
        .map(|d| d.property.as_str())
        .collect();
    assert_eq!(
        props,
        [
            "color",
            "margin-top",
            "margin-right",
            "margin-bottom",
            "margin-left"
        ]
    );
    assert_eq!(r0.declarations[2].value, "2px");
    assert_eq!(r0.declarations[2].shorthand.as_deref(), Some("margin"));
    let d = &sheet.rules[1].declarations[0];
    assert!(d.important);
    assert_eq!(d.line, 4);
}

#[test]
fn selector_specificity() {
    let s = |t: &str| parse_selector(t).unwrap().specificity();
    assert!(s("#a") > s(".a.b.c"));
    assert!(s(".a") > s("div p span"));
    assert!(s("div.a") > s(".a"));
    assert_eq!(s("ul li > a").types, 3);
    assert_eq!(s("a:hover").classes, 1);
    assert_eq!(s("a[href]").classes, 1);
    assert_eq!(s(":where(#x) a").types, 1);
    assert_eq!(s(":where(#x) a").ids, 0);
    assert_eq!(s(":not(#x, .y)").ids, 1);
    assert!(parse_selector("a:bogus").is_none());
    assert!(parse_selector("> a").is_none());
}

#[test]
fn id_beats_class_beats_type() {
    let s = styled(
        r#"<style>
        p { color: red }
        .c { color: green }
        #i { color: blue }
        </style><p id=i class=c>x</p><p id=j class=c>y</p><p id=k>z</p>"#,
    );
    assert_eq!(color(&s, "i"), "#0000ff");
    assert_eq!(color(&s, "j"), "#008000");
    assert_eq!(color(&s, "k"), "#ff0000");
}

#[test]
fn source_order_breaks_ties_and_important_wins() {
    let s = styled(
        r#"<style>
        .a { color: red }
        .a { color: green }
        .b { color: blue !important }
        #x { color: black }
        </style><p id=t class=a>x</p><p id=x class=b>y</p>"#,
    );
    assert_eq!(color(&s, "t"), "#008000");
    assert_eq!(color(&s, "x"), "#0000ff");
}

#[test]
fn inline_style_beats_id_but_not_important() {
    let s = styled(
        r#"<style>#a { color: red } #b { color: red !important }</style>
        <p id=a style="color: green">x</p><p id=b style="color: green">y</p>"#,
    );
    assert_eq!(color(&s, "a"), "#008000");
    assert_eq!(color(&s, "b"), "#ff0000");
}

#[test]
fn later_sheet_wins_at_equal_specificity() {
    let doc = cognet_engine::html::parse("<p id=p>x</p>");
    let a = parse_stylesheet("p { color: red }", Origin::Author, "a.css", None);
    let b = parse_stylesheet("p { color: blue }", Origin::Author, "b.css", None);
    let s = StyledDocument::new(doc, vec![a, b]);
    assert_eq!(color(&s, "p"), "#0000ff");
}

#[test]
fn inheritance_and_initial_values() {
    let s = styled(
        r#"<style>div { color: #123456; font-size: 20px; background-color: yellow; margin-left: 5px }</style>
        <div id=d><span id=s>x</span></div>"#,
    );
    let span = by_id(&s, "s");
    let st = s.styles.get(span).unwrap();
    assert_eq!(st.color, Color::rgb(0x12, 0x34, 0x56));
    assert_eq!(st.font_size, 20.0);
    assert!(
        st.background_color.is_transparent(),
        "background is not inherited"
    );
    assert_eq!(st.margin[3], Size::Px(0.0), "margin is not inherited");
    let ns = s.styles.node(span).unwrap();
    assert_eq!(
        ns.source(Property::Color),
        Source::Inherited {
            from: by_id(&s, "d")
        }
    );
    assert_eq!(ns.source(Property::BackgroundColor), Source::Initial);
}

#[test]
fn inherited_source_points_at_declaring_ancestor() {
    let s = styled(r#"<style>body { color: red }</style><div><p><span id=s>x</span></p></div>"#);
    let body = s.doc.body().unwrap();
    let ns = s.styles.node(by_id(&s, "s")).unwrap();
    assert_eq!(ns.source(Property::Color), Source::Inherited { from: body });
}

#[test]
fn invalid_declaration_falls_back_to_next_candidate() {
    let s = styled(
        r#"<style>p { color: green } #x { color: notacolor } #x { margin-top: -5 }</style><p id=x>y</p>"#,
    );
    assert_eq!(color(&s, "x"), "#008000");
    let st = s.styles.get(by_id(&s, "x")).unwrap();
    assert_eq!(
        st.margin[0],
        Size::Px(16.0),
        "unitless -5 is invalid, so the UA 1em wins"
    );
}

#[test]
fn em_rem_percent_and_keywords() {
    let s = styled(
        r#"<style>
        html { font-size: 10px }
        #a { font-size: 2em; padding-left: 1.5em; margin-top: 2rem; width: 50% }
        #b { font-size: 150% }
        #c { font-size: larger; color: inherit }
        #d { font-weight: bold; line-height: 1.5 }
        </style><div id=a><div id=b><div id=c><div id=d>x</div></div></div></div>"#,
    );
    let a = s.styles.get(by_id(&s, "a")).unwrap();
    assert_eq!(a.font_size, 20.0);
    assert_eq!(
        a.padding[3],
        Size::Px(30.0),
        "em is relative to the element's own font size"
    );
    assert_eq!(a.margin[0], Size::Px(20.0), "rem uses the root font size");
    assert_eq!(a.width, Size::Percent(50.0));
    assert_eq!(s.styles.get(by_id(&s, "b")).unwrap().font_size, 30.0);
    assert!((s.styles.get(by_id(&s, "c")).unwrap().font_size - 36.0).abs() < 0.01);
    let d = s.styles.get(by_id(&s, "d")).unwrap();
    assert_eq!(d.font_weight, 700);
    assert!((d.line_height_px() - 54.0).abs() < 0.01);
}

#[test]
fn user_agent_defaults() {
    let s = styled("<h1 id=h>x</h1><a id=l href=#>y</a><ul><li id=li>z</li></ul>");
    let h = s.styles.get(by_id(&s, "h")).unwrap();
    assert_eq!(h.font_size, 32.0);
    assert_eq!(h.font_weight, 700);
    assert_eq!(h.margin[0], Size::Px(32.0 * 0.67));
    let l = s.styles.get(by_id(&s, "l")).unwrap();
    assert_eq!(l.color, Color::rgb(0, 0, 0xee));
    assert!(l.text_decoration.underline);
    let li = s.styles.get(by_id(&s, "li")).unwrap();
    assert_eq!(li.display, cognet_engine::style::Display::ListItem);
}

#[test]
fn shorthands_expand_and_border_style_none_zeroes_width() {
    let s = styled(
        r#"<style>
        #a { border: 2px solid red; padding: 1px 2px 3px; background: #eee url(x.png) }
        #b { border-width: 4px }
        </style><div id=a>x</div><div id=b>y</div>"#,
    );
    let a = s.styles.get(by_id(&s, "a")).unwrap();
    assert_eq!(a.border_width, [2.0; 4]);
    assert_eq!(a.border_color[2], Color::rgb(255, 0, 0));
    assert_eq!(
        a.padding,
        [Size::Px(1.0), Size::Px(2.0), Size::Px(3.0), Size::Px(2.0)]
    );
    assert_eq!(a.background_color, Color::rgb(0xee, 0xee, 0xee));
    let b = s.styles.node(by_id(&s, "b")).unwrap();
    assert_eq!(b.computed.border_width, [0.0; 4]);
    assert!(b
        .notes
        .iter()
        .any(|n| n.contains("border-top-style is none")));
}

#[test]
fn descendant_and_child_combinators() {
    let s = styled(
        r#"<style>
        .outer p { color: red }
        .outer > p { color: green }
        section > .deep { color: blue }
        </style>
        <div class=outer><p id=direct>x</p><div><p id=nested>y</p></div></div>
        <section><div><span id=notchild class=deep>z</span></div></section>"#,
    );
    assert_eq!(color(&s, "direct"), "#008000");
    assert_eq!(color(&s, "nested"), "#ff0000");
    assert_eq!(color(&s, "notchild"), "#000000");
}

#[test]
fn candidates_are_ordered_by_cascade_priority() {
    let s = styled(
        r#"<style>p { color: red } .c { color: green } #i { color: blue }</style><p id=i class=c>x</p>"#,
    );
    let ns = s.styles.node(by_id(&s, "i")).unwrap();
    let order: Vec<String> = s
        .styles
        .candidates(ns, Property::Color)
        .into_iter()
        .map(|i| s.styles.selector_text(&ns.matched[i]))
        .collect();
    assert_eq!(order, ["#i", ".c", "p"]);
}
