//! `:has()` and other later selectors, custom properties in any order, and
//! styles asked for one at a time (2.3).

use coggg_engine::css::selector::{parse_selector, parse_selector_list};
use coggg_engine::css::{parse_stylesheet, Origin};
use coggg_engine::dom::Document;
use coggg_engine::hit::hit_test;
use coggg_engine::style::{accepts, compute_styles, computed_by_name, Probe, Styles};
use coggg_engine::{html, FixedMeasurer, StyledDocument};

fn found(doc: &Document, selector: &str) -> String {
    let list = parse_selector_list(selector).unwrap_or_else(|| panic!("{selector}"));
    let hits = doc
        .live_nodes()
        .into_iter()
        .filter(|n| doc.element(*n).is_some() && list.iter().any(|s| s.matches(doc, *n)));
    let name = |n| doc.element(n).unwrap().id().unwrap_or("?").to_string();
    hits.map(name).collect::<Vec<_>>().join(" ")
}

#[test]
fn has_looks_down_and_ahead() {
    let doc = html::parse(
        "<div id=a class=x><p id=p1><img id=i></p><p id=p2>t</p><span id=s></span></div>\
         <div id=b><ul id=u><li id=l1><ul id=v><li id=l2></ul></ul></div>",
    );
    for (selector, want) in [
        ("div:has(img)", "a"),
        ("div:has(> img)", ""),
        ("p:has(> img)", "p1"),
        ("p:has(+ p)", "p1"),
        ("p:has(~ span)", "p1 p2"),
        ("div:has(p + span)", "a"),
        ("div:not(:has(img))", "b"),
        ("div:has(.x)", ""),
        ("div:has(p #i, #l2)", "a b"),
        ("li:has(li)", "l1"),
        ("div:has(> p > img)", "a"),
    ] {
        assert_eq!(found(&doc, selector), want, "{selector}");
    }
    // Not inside itself, as CSS says.
    assert!(parse_selector(":has(:has(a))").is_none());
    let weight = |s: &str| parse_selector(s).unwrap().specificity();
    assert_eq!(weight("a:has(#x, .y)"), weight("a#x"));
}

#[test]
fn languages_directions_and_custom_elements() {
    let mut doc = html::parse(
        "<html id=h lang=en-GB><body id=o><p id=p>x</p><div id=b dir=rtl><i id=i></i></div>\
         <p id=f lang=fr></p><my-el id=m></my-el><x-y id=n></x-y>",
    );
    assert_eq!(found(&doc, "p:lang(en)"), "p");
    assert_eq!(found(&doc, "p:lang(de, 'fr')"), "f");
    assert_eq!(found(&doc, ":dir(rtl)"), "b i");
    assert_eq!(found(&doc, "p:dir(ltr)"), "p f");
    doc.custom_elements.insert("my-el".into());
    assert_eq!(found(&doc, ":not(:defined)"), "n");
    // `:host` is for shadow trees: it matches nothing, but the rest of the
    // rule stands.
    assert_eq!(found(&doc, ":root, :host"), "h");
    assert_eq!(found(&doc, ":scope"), "h");
    doc.scope = doc.get_element_by_id("b");
    assert_eq!(found(&doc, ":scope > i"), "i");
}

fn styles(css: &str, doc: &Document) -> Styles {
    let sheet = parse_stylesheet(css, Origin::Author, "t.css", None);
    compute_styles(doc, vec![sheet], 1000.0, 700.0)
}

fn var(s: &Styles, doc: &Document, id: &str, name: &str) -> Option<String> {
    let n = doc.get_element_by_id(id).unwrap();
    s.node(n).unwrap().custom.get(name).cloned()
}

#[test]
fn variables_may_be_declared_in_any_order() {
    let doc = html::parse("<html id=r><body><div id=d></div>");
    let s = styles(
        ":root{--a:var(--b);--b:var(--c) solid;--c:1px;--x:var(--y);--y:var(--x);--z:var(--no,4px);\
         --s:var(--s);--k:7;--n:8}\
         div{--c:9px;--d:var(--a);--k:inherit;--x:2px;--n:initial;--f:var(--x2,var(--c));\
             border-left:var(--a) red}",
        &doc,
    );
    let of = |id: &str, name: &str| var(&s, &doc, id, name);
    assert_eq!(of("r", "--a").as_deref(), Some("1px solid"));
    // Round in circles: not set at all.
    for name in ["--x", "--y", "--s"] {
        assert_eq!(of("r", name), None, "{name}");
    }
    assert_eq!(of("r", "--z").as_deref(), Some("4px"));
    // `--a` was worked out where it was declared.
    assert_eq!(of("d", "--d").as_deref(), Some("1px solid"));
    assert_eq!(of("d", "--k").as_deref(), Some("7"));
    assert_eq!(of("d", "--n"), None);
    assert_eq!(of("d", "--f").as_deref(), Some("9px"));
    let d = s.get(doc.get_element_by_id("d").unwrap()).unwrap();
    assert_eq!(d.border_width[3], 1.0);
}

#[test]
fn variables_that_double_each_time_are_stopped() {
    let doc = html::parse("<html id=r><body><p id=p>x</p>");
    let mut css = String::from(":root{--v0:aaaaaaaaaaaaaaaa;");
    for i in 1..60 {
        css += &format!("--v{i}:var(--v{}) var(--v{});", i - 1, i - 1);
    }
    let s = styles(&(css + "}p{color:var(--v59,red)}"), &doc);
    assert!(var(&s, &doc, "r", "--v5").is_some());
    assert_eq!(var(&s, &doc, "r", "--v59"), None);
    // One value with very many of them.
    let many = format!(":root{{--a:1;--b:{}}}", "var(--a)".repeat(100_000));
    let s = styles(&many, &doc);
    assert_eq!(var(&s, &doc, "r", "--b").map(|v| v.len()), Some(100_000));
}

#[test]
fn light_dark_is_the_light_one() {
    let doc = html::parse("<p id=p>x</p>");
    let s = styles(
        ":root{--c:light-dark(rgb(1, 2, 3),#fff)}\
         p{color:var(--c);background:light-dark(light-dark(red,blue),lime);\
           box-shadow:0 0 2px light-dark(#00000080,#fff)}",
        &doc,
    );
    let p = s.get(doc.get_element_by_id("p").unwrap()).unwrap();
    let of = |n: &str| computed_by_name(n, p).unwrap();
    assert_eq!(of("color"), "rgb(1, 2, 3)");
    assert_eq!(of("background-color"), "rgb(255, 0, 0)");
    assert_eq!(p.box_shadow.len(), 1);
}

#[test]
fn one_elements_style_as_the_page_is_now() {
    let mut doc = html::parse("<div id=d class=a><p id=p style='margin:1px 2px'>x</p></div>");
    let s = styles(
        ".a p{color:rgb(1,1,1)} .b p{color:rgb(2,2,2);width:50%} .b{font-size:20px} p{padding:1em}",
        &doc,
    );
    let (d, p) = (
        doc.get_element_by_id("d").unwrap(),
        doc.get_element_by_id("p").unwrap(),
    );
    doc.set_attr(d, "class", "b");
    let new = doc.duplicate(p, true);
    doc.append(d, new);
    let mut probe = Probe::new(&std::sync::Arc::new(s.clone()));
    for n in [p, new] {
        let style = probe.node(&doc, n, 1).unwrap().computed.clone();
        let of = |name: &str| computed_by_name(name, &style).unwrap();
        assert_eq!(of("color"), "rgb(2, 2, 2)");
        assert_eq!(of("font-size"), "20px");
        assert_eq!(of("padding"), "20px");
        assert_eq!(of("margin"), "1px 2px");
    }
    assert_eq!(computed_by_name("no-such-thing", s.get(p).unwrap()), None);
}

#[test]
fn values_a_property_takes() {
    for (name, value, want) in [
        ("width", "10px", true),
        ("width", "calc(1px + 2%)", true),
        ("width", "zz", false),
        ("color", "rebeccapurple", true),
        ("color", "12px", false),
        ("margin", "1px auto", true),
        ("margin", "var(--x)", true),
        ("no-such-thing", "1", false),
        ("width", "", true),
    ] {
        assert_eq!(accepts(name, value), want, "{name}: {value}");
    }
}

/// Boxes on the same layer are above one another in document order, even
/// where layout puts the absolutely positioned ones after the others.
#[test]
fn a_later_float_is_above_an_earlier_absolute_box() {
    let page = StyledDocument::new(
        html::parse("<div id=f><ul id=u></ul><b id=b>Clear</b></div>"),
        vec![parse_stylesheet(
            "body{margin:0}#f{height:40px;position:relative}\
             #u{position:absolute;left:0;right:0;top:0;height:40px;margin:0;padding:0}\
             #b{float:right;position:relative}",
            Origin::Author,
            "t.css",
            None,
        )],
    );
    let r = page.render(400.0, &FixedMeasurer);
    let hit = hit_test(&r.layout, 390.0, 8.0).unwrap();
    assert_eq!(page.doc.element(hit).unwrap().id(), Some("b"));
    let hit = hit_test(&r.layout, 10.0, 8.0).unwrap();
    assert_eq!(page.doc.element(hit).unwrap().id(), Some("u"));
}

#[test]
fn elements_that_look_the_same_share_a_style() {
    use coggg_engine::style::{Property, Source};
    let page = StyledDocument::from_html(
        "<style>ul { color: red } .x { color: blue }</style>\
         <ul id=u><li id=a>1<li id=b>2<li id=c class=x>3</ul>\
         <ol><li id=d>4</ol>",
    );
    let doc = &page.doc;
    let id = |n: &str| doc.get_element_by_id(n).unwrap();
    let look = |n: &str| page.styles.get(id(n)).unwrap();
    assert!(std::ptr::eq(look("a"), look("b")));
    assert!(!std::ptr::eq(look("a"), look("c")));
    assert!(look("a") != look("d"));
    // Where each value is from is still known.
    let from = |n: &str, p| page.styles.node(id(n)).unwrap().source(p);
    let of_list = Source::Inherited { from: id("u") };
    assert_eq!(from("b", Property::Color), of_list);
    assert!(matches!(from("c", Property::Color), Source::Declared(_)));
    assert_eq!(from("d", Property::Color), Source::Initial);
}
