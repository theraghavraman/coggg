//! `position: sticky`, `letter-spacing`, `word-spacing`, `text-indent` and
//! `text-overflow` (2.3). `FixedMeasurer`: a character is half its font size
//! wide.

use cognet_engine::{FixedMeasurer, NodeId, Rendering, StyledDocument};

const RESET: &str = "<!DOCTYPE html><style>* { margin: 0; padding: 0 } body { font-size: 10px; line-height: 10px }</style>";

fn page(html: &str) -> (StyledDocument, Rendering) {
    let mut s = StyledDocument::from_html(&format!("{RESET}{html}"));
    s.viewport_height = 100.0;
    let r = s.render(200.0, &FixedMeasurer);
    (s, r)
}

fn id(s: &StyledDocument, i: &str) -> NodeId {
    s.doc.get_element_by_id(i).unwrap()
}

/// Where each element is in the window with the page scrolled to `y`.
fn tops(p: &mut (StyledDocument, Rendering), y: f32, ids: &[&str]) -> Vec<i32> {
    p.0.scroll_to(&mut p.1, y);
    ids.iter()
        .map(|i| {
            let b = p.1.layout.find(id(&p.0, i)).unwrap();
            (b.dims.border_box().y - y).round() as i32
        })
        .collect()
}

#[test]
fn sticky_boxes_follow_the_page_within_their_block() {
    let mut p = page(
        "<header id=h style='position:sticky;top:0;height:10px'></header>
         <section><h2 id=a style='position:sticky;top:10px;height:10px'>A</h2><p style='height:90px'></p></section>
         <section><h2 id=b style='position:sticky;top:10px;height:10px'>B</h2><p style='height:300px'></p></section>
         <footer id=f style='position:sticky;bottom:0;height:10px'></footer><p style='height:200px'></p>",
    );
    let ids = ["h", "a", "b", "f"];
    assert_eq!(tops(&mut p, 0.0, &ids), [0, 10, 110, 90]);
    assert_eq!(tops(&mut p, 50.0, &ids), [0, 10, 60, 90]);
    // The next section pushes its heading out.
    assert_eq!(tops(&mut p, 95.0, &ids), [0, 5, 15, 90]);
    assert_eq!(tops(&mut p, 150.0, &ids), [0, -50, 10, 90]);
    // Past its own place, the footer scrolls away.
    assert_eq!(tops(&mut p, 400.0, &ids)[3], 20);
    // And back again.
    assert_eq!(tops(&mut p, 0.0, &ids), [0, 10, 110, 90]);
}

#[test]
fn what_is_in_a_sticky_box_goes_along() {
    let mut p = page(
        "<div id=s style='position:sticky;top:5px'><b id=t>word</b>
           <div id=c style='overflow:hidden;height:10px'><i>cut</i></div></div>
         <p style='height:900px'></p>",
    );
    tops(&mut p, 100.0, &["s"]);
    let (s, r) = (&p.0, &p.1);
    let t = r.layout.inline_rects(id(s, "t"))[0];
    assert_eq!(t.y.round(), 105.0);
    assert_eq!(r.layout.clips[&id(s, "c")].y, 115.0);
    // Clicks land on it where it is drawn.
    let hit = cognet_engine::hit::hit_test_scrolled(&r.layout, 5.0, 108.0, 100.0);
    assert_eq!(hit, Some(id(s, "t")));
}

#[test]
fn sticky_in_scrolling_boxes_tables_grids_and_overflow() {
    // In a box that scrolls, against that box.
    let mut p = page(
        "<div id=box style='height:50px;overflow:auto'><p style='height:20px'></p>
           <h3 id=h style='position:sticky;top:0;height:10px'>x</h3><p style='height:200px'></p></div>
         <p style='height:300px'></p>",
    );
    assert_eq!(tops(&mut p, 0.0, &["h"]), [20]);
    let b = id(&p.0, "box");
    p.0.doc.scroll.insert(b, 60.0);
    p.1 = p.0.render(200.0, &FixedMeasurer);
    assert_eq!(tops(&mut p, 0.0, &["h"]), [0]);
    assert_eq!(
        tops(&mut p, 30.0, &["h"]),
        [-30],
        "it scrolls away with the box"
    );

    // A header cell stays until the table ends.
    let mut p = page(
        "<table style='border-spacing:0'><thead><tr><th id=th style='position:sticky;top:0;height:10px'>H</th></tr></thead>
         <tr><td style='height:200px'></td></tr></table><p style='height:300px'></p>",
    );
    assert_eq!(tops(&mut p, 120.0, &["th"]), [0]);
    assert_eq!(tops(&mut p, 205.0, &["th"]), [-5]);

    // A grid item stays in its row.
    let mut p = page(
        "<div style='display:grid;grid-template-rows:100px 200px'>
           <nav id=n style='position:sticky;top:0;height:20px;align-self:start'></nav><p></p></div>
         <p style='height:300px'></p>",
    );
    assert_eq!(tops(&mut p, 50.0, &["n"]), [0]);
    assert_eq!(tops(&mut p, 90.0, &["n"]), [-10]);

    // `overflow: hidden` holds it, `clip` and the page's own don't.
    for (css, want) in [("hidden", -40), ("clip", 0), ("visible", 0)] {
        let mut p = page(&format!(
            "<style>body {{ overflow-x: hidden }}</style><div style='overflow:{css}'>
             <h3 id=h style='position:sticky;top:0;height:10px'>x</h3><p style='height:500px'></p></div>"
        ));
        assert_eq!(tops(&mut p, 40.0, &["h"]), [want], "{css}");
    }
}

fn lines(p: &(StyledDocument, Rendering), i: &str) -> Vec<(i32, i32, String)> {
    let b = p.1.layout.find(id(&p.0, i)).unwrap();
    b.lines
        .iter()
        .map(|l| {
            let text: String = l.fragments.iter().map(|f| f.text.as_str()).collect();
            let end = l.fragments.last().unwrap().rect.right();
            (l.fragments[0].rect.x as i32, end as i32, text)
        })
        .collect()
}

#[test]
fn spaced_letters_and_words() {
    let p = page(
        "<p id=a style='letter-spacing:2px'>ab cd</p>
         <p id=b style='word-spacing:1em'>ab cd</p>
         <p id=c style='letter-spacing:.1em'><span style='letter-spacing:normal'>abc</span></p>
         <p id=d style='letter-spacing:5px;width:50px'>abcd efg</p>
         <p style='display:inline-block' id=e><b style='letter-spacing:-1px'>abcd</b></p>",
    );
    assert_eq!(lines(&p, "a"), [(0, 35, "ab cd".into())]);
    assert_eq!(lines(&p, "b"), [(0, 35, "ab cd".into())]);
    assert_eq!(lines(&p, "c"), [(0, 15, "abc".into())]);
    assert_eq!(lines(&p, "d").len(), 2);
    let e = p.1.layout.find(id(&p.0, "e")).unwrap();
    assert_eq!(e.dims.content.width, 16.0);
}

#[test]
fn the_first_line_can_be_indented_and_a_long_one_cut() {
    let p = page(
        "<p id=a style='text-indent:20px;width:50px'>aaaa bbbb cccc</p>
         <div id=b style='text-indent:10%'><p id=c>x</p></div>
         <h1 id=logo style='text-indent:-9999px;font-size:10px'>Name</h1>
         <p id=e style='width:50px;overflow:hidden;white-space:nowrap;text-overflow:ellipsis'>aaaa <b>bbbb</b> cccc</p>
         <p id=s style='width:50px;overflow:hidden;white-space:nowrap;text-overflow:ellipsis'>aaaa</p>
         <p id=v style='width:50px;white-space:nowrap;text-overflow:ellipsis'>aaaa bbbb cccc</p>",
    );
    assert_eq!(
        lines(&p, "a"),
        [(20, 40, "aaaa".into()), (0, 45, "bbbb cccc".into())]
    );
    assert_eq!(lines(&p, "c")[0].0, 20);
    assert_eq!(lines(&p, "logo")[0].0, -9999);
    let q = page("<b id=i style='display:inline-block;text-indent:20px'>aa bb</b>");
    assert_eq!(lines(&q, "i"), [(20, 45, "aa bb".into())]);
    assert_eq!(lines(&p, "e"), [(0, 50, "aaaa bbbb…".into())]);
    assert_eq!(lines(&p, "s"), [(0, 20, "aaaa".into())]);
    assert_eq!(lines(&p, "v"), [(0, 70, "aaaa bbbb cccc".into())]);
}

#[test]
fn clicks_go_to_what_is_on_top() {
    let p = page(
        "<style>.over { position: absolute; left: 0; top: 0; width: 100px; height: 50px }</style>
         <div id=menu class=over><a id=item href=x>menu item</a></div>
         <div id=glass class=over style='z-index:5;height:20px;pointer-events:none'><b id=knob style='pointer-events:auto'>k</b></div>
         <div id=ghost class=over style='z-index:6;visibility:hidden'>ghost</div>
         <div id=back class=over style='z-index:-1;height:90px'></div>
         <p id=text>some text behind the menu</p>
         <p id=low style='margin-top:20px'>lower down</p>",
    );
    let at = |x, y| {
        let n = cognet_engine::hit::hit_test(&p.1.layout, x, y).unwrap();
        p.0.doc.element(n).unwrap().id().unwrap_or("-").to_string()
    };
    assert_eq!(at(2.0, 5.0), "knob");
    assert_eq!(at(20.0, 5.0), "item", "through the glass and the ghost");
    assert_eq!(at(90.0, 35.0), "menu", "over the text further down");
    assert_eq!(at(150.0, 35.0), "low");
    assert_eq!(at(50.0, 70.0), "back");
}
