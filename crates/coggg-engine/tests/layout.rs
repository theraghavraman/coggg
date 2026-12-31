//! Layout tests use `FixedMeasurer`: every character is 0.5 × font-size wide
//! (8px at 16px), ascent 0.8, descent 0.2, so positions are exact.

use coggg_engine::layout::LayoutBox;
use coggg_engine::{FixedMeasurer, NodeId, Rendering, StyledDocument};

fn render(html: &str, width: f32) -> (StyledDocument, Rendering) {
    let s = StyledDocument::from_html(html);
    let r = s.render(width, &FixedMeasurer);
    (s, r)
}

fn id(s: &StyledDocument, i: &str) -> NodeId {
    s.doc.get_element_by_id(i).unwrap()
}

fn boxed<'a>(r: &'a Rendering, s: &StyledDocument, i: &str) -> &'a LayoutBox {
    r.layout.find(id(s, i)).unwrap()
}

const RESET: &str = "<style>body { margin: 0 } p { margin: 0 } </style>";

#[test]
fn text_wraps_at_spaces() {
    // 10 chars per 80px line at 8px per char.
    let (s, r) = render(&format!("{RESET}<p id=p>aaaa bbbb cccc dddd</p>"), 80.0);
    let p = boxed(&r, &s, "p");
    let lines: Vec<String> = p
        .lines
        .iter()
        .map(|l| {
            l.fragments
                .iter()
                .map(|f| f.text.clone())
                .collect::<String>()
        })
        .collect();
    assert_eq!(lines, ["aaaa bbbb", "cccc dddd"]);
    // line-height normal = 1.2 × 16 = 19.2
    assert!((p.dims.content.height - 38.4).abs() < 0.01);
    assert_eq!(p.lines[1].fragments[0].rect.x, 0.0);
    assert!((p.lines[1].rect.y - 19.2).abs() < 0.01);
}

#[test]
fn whitespace_collapses_and_is_trimmed() {
    let (s, r) = render(
        &format!("{RESET}<p id=p>\n   hello     world  \n</p>"),
        400.0,
    );
    let p = boxed(&r, &s, "p");
    assert_eq!(p.lines.len(), 1);
    assert_eq!(p.lines[0].fragments[0].text, "hello world");
    assert_eq!(p.lines[0].fragments[0].rect.width, 88.0);
}

#[test]
fn a_long_word_is_cut_only_where_the_style_says_so() {
    let lines = |style: &str| -> Vec<String> {
        let html = format!("{RESET}<p id=p style='{style}'>ab abcdefghijklmnop</p>");
        let (s, r) = render(&html, 80.0);
        let p = boxed(&r, &s, "p");
        let first = p.lines.iter().map(|l| l.fragments[0].text.clone());
        first.collect()
    };
    // Otherwise it goes over the edge, as in other browsers.
    assert_eq!(lines(""), ["ab", "abcdefghijklmnop"]);
    let cut = ["ab", "abcdefghij", "klmnop"];
    assert_eq!(lines("overflow-wrap: break-word"), cut);
    assert_eq!(lines("word-wrap: break-word"), cut);
    assert_eq!(lines("overflow-wrap: anywhere"), cut);
    // Even though it would fit on a line of its own.
    assert_eq!(lines("word-break: break-all"), ["ab abcdefg", "hijklmnop"]);
}

#[test]
fn inline_elements_share_lines_and_keep_owners() {
    let (s, r) = render(
        &format!("{RESET}<p id=p>one <a id=a href=x>two three</a> four</p>"),
        1000.0,
    );
    let p = boxed(&r, &s, "p");
    assert_eq!(p.lines.len(), 1);
    let owners: Vec<NodeId> = p.lines[0].fragments.iter().map(|f| f.owner).collect();
    assert_eq!(owners, [id(&s, "p"), id(&s, "a"), id(&s, "p")]);
    let a_rects = r.layout.inline_rects(id(&s, "a"));
    assert_eq!(a_rects.len(), 1);
    assert_eq!(a_rects[0].x, 32.0);
    assert_eq!(a_rects[0].width, 72.0);
    assert!(p.lines[0].fragments[1].decoration.underline);
}

#[test]
fn br_forces_a_line_break() {
    let (s, r) = render(&format!("{RESET}<p id=p>a<br>b<br><br>c</p>"), 400.0);
    assert_eq!(boxed(&r, &s, "p").lines.len(), 4);
}

#[test]
fn block_width_padding_border_margin() {
    let html = "<style>body{margin:0} #b { margin: 10px 20px; padding: 5px; border: 3px solid black }</style><div id=b>x</div>";
    let (s, r) = render(html, 500.0);
    let b = boxed(&r, &s, "b");
    // 500 - 40 margin - 10 padding - 6 border
    assert_eq!(b.dims.content.width, 444.0);
    assert_eq!(b.dims.content.x, 28.0);
    assert_eq!(b.dims.content.y, 18.0);
    assert_eq!(b.dims.border_box().width, 460.0);
    assert!(b.notes[0].contains("width is auto"));
}

#[test]
fn explicit_width_auto_margins_center() {
    let html = "<style>body{margin:0} #b { width: 200px; margin: 0 auto; padding: 0 10px }</style><div id=b>x</div>";
    let (s, r) = render(html, 600.0);
    let b = boxed(&r, &s, "b");
    assert_eq!(b.dims.content.width, 200.0);
    assert_eq!(b.dims.margin.left, 190.0);
    assert_eq!(b.dims.margin.right, 190.0);
    assert!(b.notes.iter().any(|n| n.contains("centred")));
}

#[test]
fn max_width_and_percent_width() {
    let html = "<style>body{margin:0} #a { max-width: 100px } #b { width: 25% }</style><div id=a>x</div><div id=b>y</div>";
    let (s, r) = render(html, 800.0);
    assert_eq!(boxed(&r, &s, "a").dims.content.width, 100.0);
    assert_eq!(boxed(&r, &s, "b").dims.content.width, 200.0);
}

#[test]
fn sibling_margins_collapse() {
    let html = "<style>body{margin:0} div { height: 10px } #a { margin-bottom: 20px } #b { margin-top: 30px }</style><div id=a></div><div id=b></div>";
    let (s, r) = render(html, 300.0);
    let a = boxed(&r, &s, "a");
    let b = boxed(&r, &s, "b");
    assert_eq!(a.dims.border_box().bottom(), 10.0);
    assert_eq!(b.dims.border_box().y, 40.0, "gap is max(20, 30), not 50");
    assert!(b.notes.iter().any(|n| n.contains("collapsed")));
}

#[test]
fn nested_blocks_stack_inside_padding() {
    let html = "<style>body{margin:0} #o { padding: 10px; border: 1px solid red } #i { height: 50px; margin: 5px }</style><div id=o><div id=i></div></div>";
    let (s, r) = render(html, 300.0);
    let o = boxed(&r, &s, "o");
    let i = boxed(&r, &s, "i");
    assert_eq!(i.dims.content.x, 16.0);
    assert_eq!(i.dims.content.y, 16.0);
    assert_eq!(i.dims.content.width, 268.0);
    assert_eq!(o.dims.content.height, 60.0);
}

#[test]
fn mixed_inline_and_block_children_get_anonymous_boxes() {
    let (s, r) = render(
        &format!("{RESET}<div id=d>before<p>para</p>after</div>"),
        300.0,
    );
    let d = boxed(&r, &s, "d");
    assert_eq!(d.children.len(), 3);
    assert!(d.children[0].node.is_none());
    assert_eq!(d.children[1].node, s.doc.find_first("p"));
    assert!(d.children[2].node.is_none());
}

#[test]
fn list_markers() {
    let (s, r) = render(
        "<ol start=3><li id=a>x</li><li id=b>y</li></ol><ul><li id=c>z</li></ul>",
        400.0,
    );
    assert_eq!(boxed(&r, &s, "a").marker.as_ref().unwrap().text, "3.");
    assert_eq!(boxed(&r, &s, "b").marker.as_ref().unwrap().text, "4.");
    let c = boxed(&r, &s, "c");
    let m = c.marker.as_ref().unwrap();
    assert_eq!(m.text, "•");
    assert!(m.x < c.dims.content.x);
}

#[test]
fn lists_number_in_the_ready_made_counter_styles() {
    let (s, r) = render(
        "<ol start=11 style='list-style: inside hebrew'><li id=a>x</li></ol>\
         <ol start=12 style='list-style-type: trad-chinese-informal'><li id=b>y</li></ol>\
         <ul style='list-style-type: klingon'><li id=c>z</li></ul>",
        400.0,
    );
    assert_eq!(boxed(&r, &s, "a").marker.as_ref().unwrap().text, "יא.");
    assert_eq!(boxed(&r, &s, "b").marker.as_ref().unwrap().text, "十二、");
    // A style CoGgg doesn't know leaves the list as it was.
    assert_eq!(boxed(&r, &s, "c").marker.as_ref().unwrap().text, "•");
}

#[test]
fn text_align_center_and_right() {
    let html = "<style>body{margin:0} p{margin:0} #c{text-align:center} #r{text-align:right}</style><p id=c>abcd</p><p id=r>abcd</p>";
    let (s, r) = render(html, 100.0);
    assert_eq!(boxed(&r, &s, "c").lines[0].fragments[0].rect.x, 34.0);
    assert_eq!(boxed(&r, &s, "r").lines[0].fragments[0].rect.x, 68.0);
}

#[test]
fn pre_preserves_whitespace_and_newlines() {
    let (s, r) = render("<pre id=p>a  b\nc</pre>", 400.0);
    let p = boxed(&r, &s, "p");
    assert_eq!(p.lines.len(), 2);
    assert_eq!(p.lines[0].fragments[0].text, "a  b");
}

#[test]
fn display_none_generates_no_box() {
    let (s, r) = render("<div id=a style='display:none'>x</div><p id=b>y</p>", 400.0);
    assert!(r.layout.find(id(&s, "a")).is_none());
    assert!(r.layout.find(id(&s, "b")).is_some());
}

#[test]
fn display_list_keeps_node_ids_and_paint_order() {
    let html = "<style>body{margin:0} #b { background-color: red; border: 1px solid blue }</style><div id=b>hi</div>";
    let (s, r) = render(html, 200.0);
    let b = id(&s, "b");
    let items: Vec<_> = r
        .display
        .items
        .iter()
        .filter(|i| i.node == Some(b))
        .collect();
    // background, 4 border sides, text
    assert_eq!(items.len(), 6);
    assert!(matches!(items[0].paint, coggg_engine::Paint::Rect { .. }));
    assert!(
        matches!(items[5].paint, coggg_engine::Paint::Text { ref text, .. } if &**text == "hi")
    );
}

#[test]
fn body_background_propagates_to_canvas() {
    let (_, r) = render(
        "<style>body { background-color: #abcdef }</style><p>x</p>",
        200.0,
    );
    assert_eq!(
        r.display.canvas,
        coggg_engine::css::values::Color::rgb(0xab, 0xcd, 0xef)
    );
}

#[test]
fn layout_is_deterministic() {
    let html = include_str!("../../../demo/index.html");
    let a = StyledDocument::from_html(html).render(900.0, &FixedMeasurer);
    let b = StyledDocument::from_html(html).render(900.0, &FixedMeasurer);
    assert_eq!(a.display.items, b.display.items);
    assert_eq!(a.layout.height, b.layout.height);
}

#[test]
fn real_fonts_measure_consistently() {
    let fonts = coggg_engine::FontSet::new();
    let f = coggg_engine::FontSpec {
        size: 16.0,
        bold: false,
        mono: false,
        italic: false,
        serif: false,
        ..coggg_engine::FontSpec::PLAIN
    };
    use coggg_engine::TextMeasurer;
    let w = fonts.width("Hello, world", &f);
    assert!(w > 80.0 && w < 110.0, "{w}");
    let last = fonts.letters("Hello, world", &f).last().unwrap().x;
    assert!(last < w);
    let bold = coggg_engine::FontSpec { bold: true, ..f };
    assert!(fonts.width("Hello, world", &bold) > w);
}

/// Top and height of the box of each element with an id, in order.
fn boxes(html: &str, width: f32) -> Vec<(String, f32, f32)> {
    let s = StyledDocument::from_html(&format!(
        "<style>* {{ margin: 0; line-height: 20px }}</style>{html}"
    ));
    let r = s.render(width, &FixedMeasurer);
    let mut out = Vec::new();
    let mut todo: Vec<&LayoutBox> = r.layout.root.iter().collect();
    while let Some(b) = todo.pop() {
        let id = b.node.and_then(|n| s.doc.element(n)?.id());
        if let Some(id) = id {
            let r = b.dims.border_box();
            out.push((id.to_string(), r.y, r.height));
        }
        todo.extend(b.children.iter().rev());
    }
    out
}

#[test]
fn margins_come_out_of_blocks() {
    let is = |html: &str, want: &[(&str, f32, f32)]| {
        let got = boxes(html, 300.0);
        let got: Vec<_> = got.iter().map(|(i, y, h)| (i.as_str(), *y, *h)).collect();
        assert_eq!(got, want, "{html}");
    };
    // The first and last child's margins are one with their parent's.
    is(
        "<div id=a style='margin: 10px 0'><p id=b style='margin: 30px 0 25px'>x</p></div><p id=c style='margin-top: 5px'>y</p>",
        &[("a", 30.0, 20.0), ("b", 30.0, 20.0), ("c", 75.0, 20.0)],
    );
    // Padding, a border or a context of its own keeps them in.
    for keeps in ["padding: 1px 0", "border: solid; border-width: 1px 0"] {
        is(
            &format!("<div id=a style='{keeps}'><p id=b style='margin: 10px 0'>x</p></div>"),
            &[("a", 0.0, 42.0), ("b", 11.0, 20.0)],
        );
    }
    for keeps in ["overflow: hidden", "display: flow-root", "display: flex"] {
        is(
            &format!("<div id=a style='{keeps}'><p id=b style='margin: 10px 0'>x</p></div>"),
            &[("a", 0.0, 40.0), ("b", 10.0, 20.0)],
        );
    }
    // All margins of an empty block are one, negative ones taken off.
    is(
        "<p id=a>x</p><div id=b style='margin: 10px 0 30px'></div><p id=c style='margin-top: -5px'>y</p>",
        &[("a", 0.0, 20.0), ("b", 30.0, 0.0), ("c", 45.0, 20.0)],
    );
    // `min-height` that isn't reached makes room for the last margin.
    is(
        "<div id=a style='min-height: 50px'><p style='margin-bottom: 10px'>x</p></div><p id=c>y</p>",
        &[("a", 0.0, 50.0), ("c", 50.0, 20.0)],
    );
    // A float with `clear` goes below the floats before it.
    is(
        "<div id=a style='float: left; width: 50px; height: 30px'></div><div id=b style='float: left; clear: left; width: 50px; height: 10px'></div>",
        &[("a", 0.0, 30.0), ("b", 30.0, 10.0)],
    );
}

/// 5.3.0 ended a page that had a `<body>` with `overflow: hidden` in a shadow
/// tree: what it is in, the shadow root, has no style.
#[test]
fn a_body_in_a_shadow_tree_is_laid_out_like_any_element() {
    use coggg_engine::dom::{ElementData, NodeData, Ns};
    use coggg_engine::shadow::Shadow;
    let mut s = StyledDocument::from_html("<div id=h></div><p id=after>after</p>");
    let host = id(&s, "h");
    let root = s.doc.attach_shadow(
        host,
        Shadow {
            open: true,
            ..Default::default()
        },
    );
    for overflow in ["hidden", "scroll", "clip"] {
        let body = s.doc.create(NodeData::Element(ElementData {
            tag: "body".into(),
            attrs: vec![("style".into(), format!("overflow: {overflow}"))],
            ns: Ns::Html,
        }));
        let text = s.doc.create(NodeData::Text("inside".into()));
        s.doc.append(body, text);
        s.doc.append(root, body);
    }
    s.restyle();
    let r = s.render(400.0, &FixedMeasurer);
    assert!(r.layout.find(id(&s, "after")).is_some());
}
