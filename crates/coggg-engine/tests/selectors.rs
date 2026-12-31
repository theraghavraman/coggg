//! Selectors Level 4 matching: attributes, sibling combinators, structural
//! and form pseudo-classes, :not/:is/:where.

use coggg_engine::css::selector::parse_selector;
use coggg_engine::dom::{Document, NodeId};
use coggg_engine::html::parse;

fn doc(html: &str) -> Document {
    parse(html)
}

fn id(d: &Document, id: &str) -> NodeId {
    d.get_element_by_id(id).unwrap_or_else(|| panic!("#{id}"))
}

fn m(d: &Document, sel: &str, el: &str) -> bool {
    parse_selector(sel)
        .unwrap_or_else(|| panic!("parse {sel}"))
        .matches(d, id(d, el))
}

#[test]
fn attribute_selectors() {
    let d = doc(
        r#"<a id=a href="https://x.org/doc.pdf" lang="en-US" class="btn big" data-k="Hello">x</a><a id=b>y</a>"#,
    );
    assert!(m(&d, "a[href]", "a"));
    assert!(!m(&d, "a[href]", "b"));
    assert!(m(&d, "[href^=https]", "a"));
    assert!(m(&d, "[href$='.pdf']", "a"));
    assert!(m(&d, "[href*=\"x.org\"]", "a"));
    assert!(m(&d, "[lang|=en]", "a"));
    assert!(m(&d, "[class~=big]", "a"));
    assert!(!m(&d, "[class~=bi]", "a"));
    assert!(!m(&d, "[data-k=hello]", "a"));
    assert!(m(&d, "[data-k=hello i]", "a"));
}

#[test]
fn sibling_combinators() {
    let d =
        doc("<div><h2 id=h>t</h2><p id=p1>a</p><!-- c --><p id=p2>b</p><span id=s>c</span></div>");
    assert!(m(&d, "h2 + p", "p1"));
    assert!(!m(&d, "h2 + p", "p2"));
    assert!(m(&d, "p + p", "p2"));
    assert!(m(&d, "h2 ~ span", "s"));
    assert!(m(&d, "div > h2 ~ p", "p2"));
    assert!(!m(&d, "span ~ p", "p1"));
}

#[test]
fn structural_pseudo_classes() {
    let d = doc("<ul id=u><li id=l1>1</li><li id=l2>2</li><li id=l3>3</li><li id=l4>4</li></ul><p id=e></p>");
    assert!(m(&d, "li:first-child", "l1"));
    assert!(m(&d, "li:last-child", "l4"));
    assert!(m(&d, "li:nth-child(odd)", "l3"));
    assert!(!m(&d, "li:nth-child(odd)", "l2"));
    assert!(m(&d, "li:nth-child(2n)", "l4"));
    assert!(m(&d, "li:nth-child(-n+2)", "l2"));
    assert!(!m(&d, "li:nth-child(-n+2)", "l3"));
    assert!(m(&d, "li:nth-last-child(1)", "l4"));
    assert!(m(&d, "li:nth-of-type(3)", "l3"));
    assert!(m(&d, "p:empty", "e"));
    assert!(!m(&d, "li:empty", "l1"));
    assert!(m(&d, "ul:only-of-type", "u"));
    let root = d.document_element().unwrap();
    assert!(parse_selector(":root").unwrap().matches(&d, root));
}

#[test]
fn not_is_where() {
    let d = doc("<p id=a class=x>a</p><p id=b class=y>b</p><div id=c>c</div>");
    assert!(m(&d, "p:not(.x)", "b"));
    assert!(!m(&d, "p:not(.x)", "a"));
    assert!(m(&d, ":is(p, div).y", "b"));
    assert!(m(&d, ":where(div, span)", "c"));
    // Forgiving: the invalid member is dropped, the rest still matches.
    assert!(m(&d, ":is(p:bogus, div)", "c"));
    assert!(!m(&d, "p:hover", "a"));
    assert!(!m(&d, "p::before", "a"));
}

#[test]
fn form_pseudo_classes() {
    let d = doc(r#"<form><fieldset disabled><input id=f></fieldset>
        <input id=c type=checkbox checked><input id=r type=radio>
        <input id=q required placeholder="Name"><input id=v value="x" placeholder="Name" readonly>
        <textarea id=t placeholder="Say"></textarea><select><option id=o selected>1</option></select>
        <button id=b disabled>Go</button></form>"#);
    assert!(m(&d, "input:disabled", "f"));
    assert!(m(&d, "button:disabled", "b"));
    assert!(m(&d, "input:enabled", "c"));
    assert!(m(&d, ":checked", "c"));
    assert!(!m(&d, ":checked", "r"));
    assert!(m(&d, ":checked", "o"));
    assert!(m(&d, ":required", "q"));
    assert!(m(&d, ":optional", "c"));
    assert!(m(&d, ":placeholder-shown", "q"));
    assert!(!m(&d, ":placeholder-shown", "v"));
    assert!(m(&d, ":placeholder-shown", "t"));
    assert!(m(&d, ":read-only", "v"));
    assert!(m(&d, ":read-write", "q"));
}

#[test]
fn quotes_and_brackets_that_mean_nothing() {
    use coggg_engine::css::{parse_stylesheet, selector::parse_selector_list, Origin};
    let list = parse_selector_list(
        r#"[style^="a: url(\"data:image/gif;base64,"], .w-\[1px\,2px\], .q\"x, .\(, #end"#,
    );
    assert_eq!(list.map(|l| l.len()), Some(5));
    let sheet = parse_stylesheet(
        "[a=\"\\\"(\"] { color: red }\n.x\\{ { color: red }\n.y { content: \"open\n; color: red }\n.z\\:b, .z { color: red }",
        Origin::Author,
        "t",
        None,
    );
    assert_eq!(sheet.rules.len(), 4);
}

#[test]
fn escapes_in_names_stand_for_characters() {
    let d = doc("<p id=p class='a f&#x2003;g&#x3000;h md:flex'></p>");
    assert!(m(&d, ".a.f\\2003g\\3000h", "p"));
    // One white space after the hex digits belongs to the escape.
    assert!(m(&d, ".f\\2003 g\\003000 h", "p"));
    assert!(m(&d, ".md\\:flex", "p"));
    assert!(m(&d, "#\\70", "p"));
    assert!(!m(&d, ".f\\2003 g\\3000 h.zz", "p"));
}
