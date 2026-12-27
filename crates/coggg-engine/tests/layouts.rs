//! Where boxes go: hand-written cases of one rule each, and random layouts.
//!
//! The random ones (`tests/layouts/*.txt`) are pairs of lines: a piece of
//! HTML, and the border box of every element in it (x, y, width, height).
//! CoGgg and an independent layout library worked these out separately and
//! came to the same numbers, so a difference here is a mistake made since.
//! Letters are 8 pixels wide.

use coggg_engine::{FixedMeasurer, NodeId, StyledDocument};

fn boxes(html: &str, take: &dyn Fn(&StyledDocument, NodeId) -> bool) -> Vec<(NodeId, [f32; 4])> {
    let s = StyledDocument::from_html(html);
    let r = s.render(400.0, &FixedMeasurer);
    let mut out = Vec::new();
    let mut todo = vec![s.doc.document_element().unwrap()];
    while let Some(n) = todo.pop() {
        if take(&s, n) {
            let b = r.layout.find(n).map(|b| b.dims.border_box());
            // What is in lines of text has a part on each.
            let b = b.or_else(|| r.layout.inline_rects(n).first().copied());
            let b = b.map_or([-1.0; 4], |b| [b.x, b.y, b.width, b.height]);
            out.push((n, b));
        }
        todo.extend(s.doc.node(n).children.iter().rev());
    }
    out
}

const SETUP: &str =
    "body{margin:0} main{display:flow-root;position:relative;width:400px;height:300px}
    div{box-sizing:border-box;border:0 solid;line-height:10px}";

fn check_file(name: &str, cases: &str) {
    let lines: Vec<&str> = cases.lines().collect();
    assert!(lines.len() > 100 && lines.len().is_multiple_of(2));
    let mut wrong = Vec::new();
    for pair in lines.chunks(2) {
        let page = format!(
            "<!DOCTYPE html><style>{SETUP}</style><main>{}</main>",
            pair[0]
        );
        let got = boxes(&page, &|s, n| s.doc.tag(n) == Some("div"));
        let want: Vec<[f32; 4]> = pair[1]
            .trim_start_matches("= ")
            .split(", ")
            .map(|b| {
                let v: Vec<f32> = b.split(' ').map(|v| v.parse().unwrap()).collect();
                [v[0], v[1], v[2], v[3]]
            })
            .collect();
        let near = |a: &[f32; 4], b: &[f32; 4]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.2);
        let same = got.len() == want.len() && got.iter().zip(&want).all(|(g, w)| near(&g.1, w));
        if !same {
            let got: Vec<_> = got.iter().map(|g| g.1).collect();
            wrong.push(format!("{}\n  want {want:?}\n  got  {got:?}", pair[0]));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} of {} in {name} are wrong, among them\n{}",
        wrong.len(),
        lines.len() / 2,
        wrong[..wrong.len().min(3)].join("\n")
    );
}

#[test]
fn random_blocks_and_floats() {
    check_file("block.txt", include_str!("layouts/block.txt"));
}

#[test]
fn random_flex_containers() {
    check_file("flex.txt", include_str!("layouts/flex.txt"));
}

#[test]
fn random_grids() {
    check_file("grid.txt", include_str!("layouts/grid.txt"));
}

#[test]
fn random_layouts_of_all_kinds_in_each_other() {
    check_file("mixed.txt", include_str!("layouts/mixed.txt"));
}

/// The boxes of the elements with these ids. Letters are 8 pixels wide and
/// lines 20 high.
fn check(html: &str, want: &[(&str, [f32; 4])]) {
    let page =
        format!("<!DOCTYPE html><style>body{{margin:0;font:16px/20px x}}</style><body>{html}");
    let s = StyledDocument::from_html(&page);
    let got = boxes(&page, &|s, n| {
        s.doc.element(n).is_some_and(|e| e.attr("id").is_some())
    });
    for (id, w) in want {
        let n = s.doc.get_element_by_id(id).expect(id);
        let g = got.iter().find(|g| g.0 == n).unwrap().1;
        let near = g.iter().zip(w).all(|(a, b)| (a - b).abs() < 0.05);
        assert!(near, "#{id} is at {g:?}, not {w:?}, in\n{html}");
    }
}

#[test]
fn widths_by_content() {
    let two = "xxxxxxxxxx xxxxx"; // 80 and 40 wide, 128 together
    check(
        &format!(
            "<div id=a style='width:min-content'>{two}</div>
             <div id=b style='width:max-content'>{two}</div>
             <div id=c style='width:fit-content'>{two}</div>
             <div id=d style='width:fit-content(100px)'>{two}</div>
             <div id=e style='width:fit-content(60px)'>{two}</div>
             <div style='width:90px'><div id=f style='width:fit-content'>{two}</div></div>
             <div style='width:10px'><div id=g style='min-width:min-content'>{two}</div></div>
             <div id=h style='width:300px;max-width:max-content'>{two}</div>
             <div id=i style='float:left;width:stretch;margin:0 10px'>x</div>"
        ),
        &[
            ("a", [0.0, 0.0, 80.0, 40.0]),
            ("b", [0.0, 40.0, 128.0, 20.0]),
            ("c", [0.0, 60.0, 128.0, 20.0]),
            ("d", [0.0, 80.0, 100.0, 40.0]),
            ("e", [0.0, 120.0, 80.0, 40.0]),
            ("f", [0.0, 160.0, 90.0, 40.0]),
            ("g", [0.0, 200.0, 80.0, 40.0]),
            ("h", [0.0, 240.0, 128.0, 20.0]),
            ("i", [10.0, 260.0, 380.0, 20.0]),
        ],
    );
}

#[test]
fn stretch_fills_what_is_left() {
    check(
        "<div style='height:100px;display:flow-root'>
           <div id=a style='height:stretch;margin:5px;border:2px solid'></div></div>
         <div><div id=b style='height:stretch'>x</div></div>
         <div style='position:relative;height:100px'>
           <div id=c style='position:absolute;inset:10px;width:stretch;height:stretch'>x</div></div>",
        &[
            ("a", [5.0, 5.0, 390.0, 90.0]),
            // Not known how high that is: as if it was `auto`.
            ("b", [0.0, 100.0, 400.0, 20.0]),
            ("c", [10.0, 130.0, 380.0, 80.0]),
        ],
    );
}

#[test]
fn shapes_follow_their_ratio() {
    check(
        "<div id=a style='width:100px;aspect-ratio:2'></div>
         <div id=b style='width:100px;aspect-ratio:2'><div style='height:80px'></div></div>
         <div id=c style='width:100px;aspect-ratio:2;min-height:0'><div style='height:80px'></div></div>
         <div style='height:40px'><div id=d style='height:100%;aspect-ratio:3/1;float:left'></div></div>
         <div id=e style='float:left;aspect-ratio:1;min-height:150px'></div>
         <div id=f style='float:left;aspect-ratio:1;min-height:150px;max-height:25px'></div>",
        &[
            ("a", [0.0, 0.0, 100.0, 50.0]),
            // Room for the content, unless `min-height` says it needs none.
            ("b", [0.0, 50.0, 100.0, 80.0]),
            ("c", [0.0, 130.0, 100.0, 50.0]),
            ("d", [0.0, 180.0, 120.0, 40.0]),
            ("e", [0.0, 220.0, 150.0, 150.0]),
            ("f", [150.0, 220.0, 150.0, 150.0]),
        ],
    );
}

#[test]
fn content_that_has_no_say_in_the_size() {
    check(
        "<div id=a style='contain:size;contain-intrinsic-size:100px 50px;float:left'>xxxxxxxxxxxxxxxx</div>
         <div id=b style='contain:size'>x</div>
         <div id=c style='contain:inline-size;float:left'>xx</div>
         <div id=d style='content-visibility:hidden;contain-intrinsic-height:auto 70px;clear:both'>x</div>
         <div id=e style='contain:layout'><p style='margin:10px 0'>x</p></div>",
        &[
            ("a", [0.0, 0.0, 100.0, 50.0]),
            ("b", [0.0, 0.0, 400.0, 0.0]),
            ("c", [100.0, 0.0, 0.0, 20.0]),
            ("d", [0.0, 50.0, 400.0, 70.0]),
            ("e", [0.0, 120.0, 400.0, 40.0]),
        ],
    );
}

#[test]
fn content_of_a_block_can_be_centred() {
    check(
        "<div style='height:100px;align-content:center'><div id=a>x</div></div>
         <div style='min-height:100px;align-content:end'><div id=b>x</div></div>
         <div style='display:flex;height:60px'><div style='align-content:end'><div id=c>x</div></div></div>",
        &[
            ("a", [0.0, 40.0, 400.0, 20.0]),
            ("b", [0.0, 180.0, 400.0, 20.0]),
            ("c", [0.0, 240.0, 8.0, 20.0]),
        ],
    );
}

#[test]
fn floats_among_the_words() {
    // The float is met on the second line, and goes beside that.
    check(
        "<div id=p style='width:80px'>xxxxx xxxxx xx<i id=a style='float:right;width:10px;height:30px'></i>
           xxxxx xxxxxxx xxxx</div>",
        &[
            ("a", [70.0, 20.0, 10.0, 30.0]),
            ("p", [0.0, 0.0, 80.0, 100.0]),
        ],
    );
    // It doesn't fit beside what is on the line already: below it.
    check(
        "<div style='width:80px'>xxxxxxxx<i id=a style='float:left;width:20px;height:20px'></i> x</div>",
        &[("a", [0.0, 20.0, 20.0, 20.0])],
    );
    // A word that is too long for the space beside a float goes under it.
    check(
        "<div id=p style='width:80px'><i style='float:left;width:50px;height:35px'></i>xxxxxxxxx</div>",
        &[("p", [0.0, 0.0, 80.0, 55.0])],
    );
    // Tall lines count with their real height: the third line is clear.
    check(
        "<div style='width:80px'><i style='float:left;width:40px;height:50px'></i>
           <b style='display:inline-block;width:30px;height:50px;vertical-align:top'></b>
           <b id=a style='display:inline-block;width:70px;height:10px'></b></div>",
        &[("a", [0.0, 54.8, 70.0, 10.0])],
    );
    // `clear` on a line break.
    check(
        "<i style='float:left;width:50px;height:70px'></i>x<br clear=all><b id=a style='display:inline-block;width:9px;height:9px'></b>",
        &[("a", [0.0, 75.8, 9.0, 9.0])],
    );
}

#[test]
fn blocks_beside_floats() {
    let float = "<i style='float:left;width:100px;height:50px'></i>";
    // As wide as the room that is left; its margin can be under the float.
    check(
        &format!("{float}<div id=a style='overflow:hidden;margin-left:30px'>x</div>"),
        &[("a", [100.0, 0.0, 300.0, 20.0])],
    );
    // Percentages are still of the block around both.
    check(
        &format!("{float}<div id=a style='display:flow-root;width:50%'>x</div>"),
        &[("a", [100.0, 0.0, 200.0, 20.0])],
    );
    // No room beside it: below.
    check(
        &format!("{float}<div id=a style='display:flex;width:350px'>x</div>"),
        &[("a", [0.0, 50.0, 350.0, 20.0])],
    );
    // It is higher than the first float, and the second is in its way.
    check(
        "<i style='float:left;width:100px;height:10px'></i>
         <i style='float:left;clear:left;width:200px;height:50px'></i>
         <div id=a style='overflow:hidden;width:250px;height:30px'></div>",
        &[("a", [0.0, 60.0, 250.0, 30.0])],
    );
}

#[test]
fn margins_that_come_together() {
    // Percentages are of the block they are in.
    check(
        "<div id=a style='width:100px'><div style='margin-top:10%'>x</div></div>",
        &[("a", [0.0, 10.0, 100.0, 20.0])],
    );
    // The margin of the last block is lost in the room `min-height` makes.
    check(
        "<div id=a style='min-height:100px'><div style='margin-bottom:50px'>x</div></div><div id=b>x</div>",
        &[("a", [0.0, 0.0, 400.0, 100.0]), ("b", [0.0, 100.0, 400.0, 20.0])],
    );
    // Too wide for its container: `margin: auto` is nothing.
    check(
        "<div style='width:100px'><div id=a style='width:150px;margin-left:auto'></div></div>",
        &[("a", [0.0, 0.0, 150.0, 0.0])],
    );
}

#[test]
fn flex_items_and_what_they_need() {
    // A sum of `flex-grow` below one leaves some of the space.
    check(
        "<div style='display:flex'><div id=a style='flex-grow:.5'></div><div id=b style='width:100px'></div></div>",
        &[("a", [0.0, 0.0, 150.0, 0.0]), ("b", [150.0, 0.0, 100.0, 0.0])],
    );
    // Parts of the height it is stretched to.
    check(
        "<div style='display:flex'><div style='width:50px;height:80px'></div>
           <div><div id=a style='height:50%;width:10px'></div></div></div>",
        &[("a", [50.0, 0.0, 10.0, 40.0])],
    );
    // `safe` centring keeps the beginning in sight.
    check(
        "<div style='display:flex;height:20px;align-items:center'><div id=a style='height:40px'>x</div>
           <div id=b style='height:40px;align-self:safe center'>x</div></div>",
        &[("a", [0.0, -10.0, 8.0, 40.0]), ("b", [8.0, 0.0, 8.0, 40.0])],
    );
    // As small as its content or its width, whichever is less.
    check(
        "<div style='display:flex;width:50px'><div id=a style='width:200px'>xxxxxxxxxx</div></div>",
        &[("a", [0.0, 0.0, 80.0, 20.0])],
    );
    // The last lines of text on one level.
    check(
        "<div style='display:flex;align-items:last baseline;width:100px'><div id=a style='width:40px'>x x x x x x</div>
           <div id=b style='width:40px'>x</div></div>",
        &[("a", [0.0, 0.0, 40.0, 40.0]), ("b", [40.0, 20.0, 40.0, 20.0])],
    );
    // An absolutely positioned child is aligned as if it was the only item.
    check(
        "<div style='display:flex;position:relative;height:100px;align-items:center;justify-content:flex-end'>
           <div id=a style='position:absolute;width:20px;height:20px'></div></div>",
        &[("a", [380.0, 40.0, 20.0, 20.0])],
    );
}

#[test]
fn grid_lines_and_tracks() {
    // Lines before the first one make tracks there.
    check(
        "<div style='display:grid;grid-template-columns:100px;grid-auto-columns:50px'>
           <div id=a style='grid-column:-3'>x</div><div id=b style='grid-column:1'>x</div></div>",
        &[
            ("a", [0.0, 0.0, 50.0, 20.0]),
            ("b", [50.0, 0.0, 100.0, 20.0]),
        ],
    );
    // Empty tracks of `auto-fit` are gone, wherever they are.
    check(
        "<div style='display:grid;grid-template-columns:repeat(auto-fit,100px)'>
           <div id=a style='grid-column:1'>x</div><div id=b style='grid-column:4'>x</div></div>",
        &[
            ("a", [0.0, 0.0, 100.0, 20.0]),
            ("b", [100.0, 0.0, 100.0, 20.0]),
        ],
    );
    // Items on one baseline.
    check(
        "<div style='display:grid;grid-template-columns:50px 50px;align-items:baseline'>
           <div id=a>x</div><div id=b style='padding-top:15px'>x</div></div>",
        &[
            ("a", [0.0, 15.0, 50.0, 20.0]),
            ("b", [50.0, 0.0, 50.0, 35.0]),
        ],
    );
    // A row of `0fr` closes over what is cut off, one of `1fr` opens.
    check(
        "<div id=a style='display:grid;grid-template-rows:0fr'><div style='overflow:hidden'>x</div></div>
         <div id=b style='display:grid;grid-template-rows:1fr'><div style='overflow:hidden'>x</div></div>",
        &[("a", [0.0, 0.0, 400.0, 0.0]), ("b", [0.0, 0.0, 400.0, 20.0])],
    );
    // Placed against the lines it names.
    check(
        "<div style='display:grid;position:relative;grid-template-columns:50px 100px 50px;grid-template-rows:30px 40px'>
           <div id=a style='position:absolute;grid-area:2/2/3/3;inset:0'></div>
           <div id=b style='position:absolute;grid-column:2;right:0;width:10px;height:10px'></div></div>",
        &[("a", [50.0, 30.0, 100.0, 40.0]), ("b", [390.0, 0.0, 10.0, 10.0])],
    );
    // Offsets are parts of the cell.
    check(
        "<div style='display:grid;grid-template:40px / 100px'>
           <div id=a style='position:relative;left:50%;top:25%'></div></div>",
        &[("a", [50.0, 10.0, 100.0, 40.0])],
    );
}

#[test]
fn sides_that_follow_the_direction() {
    check(
        "<div dir=rtl><div id=a style='float:inline-start;width:10px'>x</div>
           <div id=b style='clear:inline-start;width:300px;margin-inline-start:10px'>y</div></div>",
        &[
            ("a", [390.0, 0.0, 10.0, 20.0]),
            ("b", [90.0, 20.0, 300.0, 20.0]),
        ],
    );
}

const PICTURE: &str = "<canvas width=40 height=20";

#[test]
fn form_fields_fill_their_place() {
    for field in ["input", "textarea", "select", "button"] {
        check(
            &format!(
                "<div style='display:grid;grid-template-columns:300px 20px'><{field} id=a></{field}><div style='height:60px'></div></div>"
            ),
            &[("a", [0.0, 0.0, 300.0, 60.0])],
        );
        // The width of the column, and the height it says.
        check(
            &format!(
                "<div style='display:flex;flex-direction:column;width:200px'><{field} id=b style='height:30px;box-sizing:border-box'></{field}></div>"
            ),
            &[("b", [0.0, 0.0, 200.0, 30.0])],
        );
    }
}

#[test]
fn a_box_to_tick_stays_as_it_is() {
    check(
        "<div style='display:flex;height:50px'><input type=checkbox id=a style='margin:0'></div>
         <div style='display:grid;height:50px'><input type=checkbox id=b style='margin:0'></div>
         <div style='display:flex;flex-direction:column'><input type=radio id=c style='margin:0'></div>",
        &[
            ("a", [0.0, 0.0, 13.0, 13.0]),
            ("b", [0.0, 50.0, 13.0, 13.0]),
            ("c", [0.0, 100.0, 13.0, 13.0]),
        ],
    );
}

#[test]
fn heights_in_percent_of_pictures_and_fields() {
    let a = format!("{PICTURE} style='height:100%' id=a></canvas>");
    let b = format!("{PICTURE} style='height:50%;display:block' id=b></canvas>");
    let in_grid = a.replace("id=a", "id=c");
    let later = a.replace("id=a", "id=d");
    check(
        &format!(
            "<div style='display:flex;height:80px'><p style='margin:0'>{a}</p><p style='margin:0'>{b}</p></div>
             <div style='display:grid;height:80px;grid-template-columns:100px 100px'>{in_grid}</div>
             <div style='display:flex'><div style='height:90px'></div><div id=e>{later}</div></div>
             <div style='height:40px'><input id=f style='height:100%;width:50px;box-sizing:border-box;display:block'></div>"
        ),
        &[
            ("a", [0.0, 0.0, 160.0, 80.0]),
            ("b", [160.0, 0.0, 80.0, 40.0]),
            ("c", [0.0, 80.0, 160.0, 80.0]),
            // The height comes from beside it.
            ("d", [0.0, 160.0, 180.0, 90.0]),
            ("f", [0.0, 250.0, 50.0, 40.0]),
        ],
    );
}
