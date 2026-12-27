use coggg_engine::dom::NodeData;
use coggg_engine::html::{parse, tokenizer::tokenize, tokenizer::Token};

fn tags(doc: &coggg_engine::Document) -> Vec<String> {
    doc.descendants(doc.root())
        .into_iter()
        .filter_map(|n| doc.tag(n).map(str::to_string))
        .collect()
}

#[test]
fn tokenizes_tags_attributes_and_entities() {
    let toks = tokenize(
        r#"<A HREF='x.html' class=big data-x="a&amp;b">Fish &amp; chips &copy &#x41;&#66;</a>"#,
    );
    assert_eq!(
        toks[0],
        Token::StartTag {
            name: "a".into(),
            attrs: vec![
                ("href".into(), "x.html".into()),
                ("class".into(), "big".into()),
                ("data-x".into(), "a&b".into())
            ],
            self_closing: false
        }
    );
    assert_eq!(toks[1], Token::Text("Fish & chips © AB".into()));
    assert_eq!(toks[2], Token::EndTag { name: "a".into() });
    assert_eq!(toks[3], Token::Eof);
}

#[test]
fn raw_text_elements_are_not_parsed_as_markup() {
    let toks = tokenize("<style>p > a { color: red } </p></style><p>x");
    assert_eq!(toks[1], Token::Text("p > a { color: red } </p>".into()));
    assert_eq!(
        toks[2],
        Token::EndTag {
            name: "style".into()
        }
    );
}

#[test]
fn builds_implied_html_head_body() {
    let doc = parse("<title>T</title><p>Hello");
    assert_eq!(tags(&doc), ["html", "head", "title", "body", "p"]);
    assert_eq!(doc.title().as_deref(), Some("T"));
    let p = doc.find_first("p").unwrap();
    assert_eq!(doc.text_content(p), "Hello");
}

#[test]
fn implied_end_tags_for_p_and_li() {
    let doc = parse("<p>one<p>two<div>block</div><ul><li>a<li>b</ul>");
    let body = doc.body().unwrap();
    let children: Vec<String> = doc
        .node(body)
        .children
        .iter()
        .map(|&c| doc.label(c))
        .collect();
    assert_eq!(children, ["p", "p", "div", "ul"]);
    let ul = doc.find_first("ul").unwrap();
    assert_eq!(doc.node(ul).children.len(), 2);
    for li in doc.find_all("li") {
        assert_eq!(doc.parent(li), Some(ul));
    }
}

#[test]
fn stray_end_tags_and_void_elements() {
    let doc = parse("<div>a</span></div></div><br/>b<img src=x>c<p>d</p></p>");
    let body = doc.body().unwrap();
    // </span> and the second </div> are ignored; </p> without an open p
    // becomes an empty paragraph.
    let labels: Vec<String> = doc
        .node(body)
        .children
        .iter()
        .map(|&c| doc.label(c))
        .collect();
    assert_eq!(labels, ["div", "br", "#text", "img", "#text", "p", "p"]);
    let br = doc.find_first("br").unwrap();
    assert!(doc.node(br).children.is_empty());
}

#[test]
fn headings_and_links_do_not_nest() {
    let doc = parse("<h1>a<h2>b</h1><a href=1>x<a href=2>y</a>");
    let h1 = doc.find_first("h1").unwrap();
    let h2 = doc.find_first("h2").unwrap();
    assert_ne!(doc.parent(h2), Some(h1));
    let links = doc.find_all("a");
    assert_eq!(links.len(), 2);
    assert_ne!(doc.parent(links[1]), Some(links[0]));
}

#[test]
fn comments_doctype_and_whitespace() {
    let doc =
        parse("<!DOCTYPE html>\n<!-- hi --><html>\n <head> </head> <body> <p>x</p></body></html>");
    assert!(
        matches!(doc.node(doc.node(doc.root()).children[0]).data, NodeData::Doctype(ref d) if d == "html")
    );
    assert!(doc
        .descendants(doc.root())
        .iter()
        .any(|&n| matches!(doc.node(n).data, NodeData::Comment(ref c) if c == " hi ")));
    let head = doc.find_first("head").unwrap();
    assert_eq!(doc.node(head).children.len(), 1, "space stays where it is");
}

#[test]
fn head_and_what_follows_the_page() {
    let doc = parse(
        "<html><head><script>1</script><template><div><p>in</p></div></template></head>\n\
         <script>2</script><!-- a --><body>x</body><!-- b --></html><!-- c -->",
    );
    let kids = |n| doc.node(n).children.iter().map(|&c| doc.start_tag(c));
    let head = doc.find_first("head").unwrap();
    let names: Vec<String> = kids(head).collect();
    assert_eq!(names, ["<script>", "<template>", "<script>"]);
    let html = doc.document_element().unwrap();
    assert_eq!(kids(html).count(), 5, "head, space, comment, body, comment");
    assert_eq!(kids(doc.root()).count(), 2, "html and the last comment");
    // What a template has isn't on the page, but it is written with it.
    let t = doc.find_first("template").unwrap();
    assert!(doc.node(t).children.is_empty());
    assert_eq!(doc.inner_html(t), "<div><p>in</p></div>");
    assert!(doc.find_first("div").is_none());
}

#[test]
fn malformed_input_never_panics() {
    let nasty = [
        "",
        "<",
        "</",
        "<a",
        "<a href=\"unterminated",
        "<!--",
        "<!-- never closed <p>",
        "<!DOCTYPE",
        "&",
        "&#",
        "&#x;",
        "&#99999999999;",
        "<p <p <p>",
        "</p></p></body></html>text",
        "<table><tr><td>a<td>b<tr><td>c</table>",
        "<b><i>x</b>y</i>",
        "\0\0<\0>",
        "<style>unclosed {",
        "<script>if (a < b) {}",
        "<title>a &amp b",
        "<<<>>><><//>",
    ];
    for input in nasty {
        let doc = parse(input);
        assert!(doc.document_element().is_some(), "{input:?}");
        assert!(doc.body().is_some(), "{input:?}");
    }
    // Pseudo-random bytes.
    let mut seed: u32 = 0x1234_5678;
    for _ in 0..200 {
        let mut s = String::new();
        for _ in 0..200 {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let alphabet = b"<>/!-=\"'& abcdpli#;x\n";
            s.push(alphabet[(seed % alphabet.len() as u32) as usize] as char);
        }
        let _ = parse(&s);
    }
}

#[test]
fn deep_nesting_is_capped() {
    let html = "<div>".repeat(5000) + "deep";
    let doc = parse(&html);
    let text = doc
        .descendants(doc.root())
        .into_iter()
        .find(|&n| matches!(doc.node(n).data, NodeData::Text(_)))
        .unwrap();
    assert!(doc.element_path(text).len() <= coggg_engine::html::MAX_DEPTH + 1);
}

/// How deep the deepest node of a document is.
fn depth(doc: &coggg_engine::Document) -> usize {
    let mut deepest = 0;
    let mut todo = vec![(doc.root(), 0)];
    while let Some((n, d)) = todo.pop() {
        deepest = deepest.max(d);
        todo.extend(doc.node(n).children.iter().map(|c| (*c, d + 1)));
    }
    deepest
}

/// Pages made to be too deep, or to take a time that grows with the square
/// of their length.
#[test]
fn hostile_markup_stays_shallow_and_quick() {
    let numbered = |s: &str, n: usize| -> String {
        let one = |i: usize| s.replace('#', &i.to_string());
        (0..n).map(one).collect()
    };
    let pages = [
        "<svg><g>".repeat(50_000),
        "<table><td>".repeat(50_000),
        "<table><td><object></table>".repeat(20_000),
        "<form><div></form>".repeat(50_000),
        "<b><i><a><div></b></i></a>".repeat(20_000),
        "<select><option><div>".repeat(30_000),
        "<template>".repeat(50_000),
        numbered("<p><b id=#>", 50_000),
        numbered("<b id=#>", 150) + "<div>".repeat(40).as_str() + &"</b>".repeat(200),
        numbered("<body a#>", 50_000),
        format!("<p {}>", numbered("a# ", 50_000)),
        "<table>".to_string() + &"<tr>x<b>y".repeat(50_000),
        "<b><div>".to_string() + &"<i></i>".repeat(100_000) + "</b>",
        "<template>".to_string() + &"<i></i>".repeat(100_000) + "</template>",
        "<script>".to_string() + &"<!--<script>".repeat(50_000),
    ];
    for p in pages {
        let start = std::time::Instant::now();
        let doc = parse(&p);
        let what = &p[..p.len().min(40)];
        assert!(depth(&doc) <= coggg_engine::html::MAX_DEPTH + 2, "{what}");
        // Each takes about 50 ms where nothing is checked twice.
        assert!(start.elapsed().as_secs() < 10, "{what}");
        assert!(doc.nodes.len() < p.len() + 20_000, "{what}");
    }
}

#[test]
fn html_is_read_as_the_content_of_its_element() {
    use coggg_engine::dom::{ElementData, Ns};
    use coggg_engine::html::{parse_fragment, parse_inside, Context};
    let inside = |tag: &str, ns, html: &str| {
        let element = ElementData {
            tag: tag.into(),
            attrs: Vec::new(),
            ns,
        };
        let context = Context {
            element,
            quirks: false,
            in_form: false,
        };
        let (doc, nodes) = parse_inside(html, context);
        nodes.iter().map(|n| doc.outer_html(*n)).collect::<String>()
    };
    let cell = "<td>x</td>";
    assert_eq!(inside("tr", Ns::Html, cell), cell);
    assert_eq!(inside("div", Ns::Html, cell), "x");
    let row = "<tbody><tr><td>x</td></tr></tbody>";
    assert_eq!(inside("table", Ns::Html, cell), row);
    assert_eq!(inside("textarea", Ns::Html, "<b>"), "&lt;b&gt;");
    // Names are written as SVG has them, and `/>` ends an element there.
    let drawing = "<g viewBox=\"0\"></g><linearGradient></linearGradient>";
    let written = "<g VIEWBOX=0 /><LINEARGRADIENT />";
    assert_eq!(inside("svg", Ns::Svg, written), drawing);
    assert_eq!(parse_fragment("<p>a<p>b").1.len(), 2);
}

#[test]
fn broken_document_types_mean_the_old_rules() {
    for (html, quirks) in [
        ("<!DOCTYPE html>", false),
        ("<!doctype HTML system 'about:legacy-compat'>", false),
        ("<!DOCTYPE html nonsense>", true),
        ("<!DOCTYPE", true),
        ("<!DOCTYPE svg>", true),
        ("<p>", true),
        (
            "<!DOCTYPE HTML PUBLIC \"-//W3C//DTD HTML 4.01 Transitional//EN\">",
            true,
        ),
        (
            "<!DOCTYPE HTML PUBLIC \"-//W3C//DTD HTML 4.01 Transitional//EN\" \"a.dtd\">",
            false,
        ),
    ] {
        assert_eq!(parse(html).quirks_mode(), quirks, "{html}");
    }
}

#[test]
fn bundled_malformed_demo_parses() {
    let work = || {
        let html = include_str!("../../../demo/malformed.html");
        let styled = coggg_engine::StyledDocument::from_html(html);
        let r = styled.render(800.0, &coggg_engine::FixedMeasurer);
        assert!(r.layout.height > 0.0);
        assert!(!r.display.items.is_empty());
    };
    // As much stack as a page gets in the browser: a test has only 2 MB,
    // too little for deep nesting before the compiler makes functions better.
    std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(work)
        .unwrap()
        .join()
        .unwrap();
}
