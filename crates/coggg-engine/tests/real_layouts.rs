//! Layouts taken from live sites (2.2): text measured to the pixel, heights
//! that reach what is inside a box, buttons with contents, `<details>`, and
//! borders that meet at an angle. `FixedMeasurer`: a character is half its
//! font size wide, a line 1.2 times as tall.

use coggg_engine::layout::LayoutBox;
use coggg_engine::{FixedMeasurer, FontSet, NodeId, Paint, Rect, Rendering, StyledDocument};

const RESET: &str = "<!DOCTYPE html><style>* { margin: 0; padding: 0 } body { font-size: 10px; line-height: 10px }</style>";

fn page(html: &str) -> (StyledDocument, Rendering) {
    page_in(html, 400.0, 300.0)
}

fn page_in(html: &str, w: f32, h: f32) -> (StyledDocument, Rendering) {
    let mut s = StyledDocument::from_html(&format!("{RESET}{html}"));
    s.viewport_height = h;
    let r = s.render(w, &FixedMeasurer);
    (s, r)
}

fn id(s: &StyledDocument, i: &str) -> NodeId {
    s.doc.get_element_by_id(i).unwrap()
}

fn boxed<'a>(p: &'a (StyledDocument, Rendering), i: &str) -> &'a LayoutBox {
    p.1.layout
        .find(id(&p.0, i))
        .unwrap_or_else(|| panic!("no box for #{i}"))
}

/// An element's border box as whole numbers.
fn at(p: &(StyledDocument, Rendering), i: &str) -> [i32; 4] {
    let b = boxed(p, i).dims.border_box();
    [b.x, b.y, b.width, b.height].map(|v| v.round() as i32)
}

#[test]
fn text_that_exactly_fits_its_box_stays_on_one_line() {
    // Shrink-to-fit with real fonts, whose widths aren't whole pixels and
    // whose letters are kerned.
    let fonts = FontSet::new();
    for align in ["left", "center", "right"] {
        for text in [
            "Get Started",
            "Blog",
            "A tool for transforming CSS with JavaScript",
            "To AV Ty P. Yo",
        ] {
            let s = StyledDocument::from_html(&format!(
                "<div style='text-align:{align}'><a id=a style='display:inline-block;font-size:17.3px'>{text}</a></div>"
            ));
            let r = s.render(1200.0, &fonts);
            let b = r.layout.find(id(&s, "a")).unwrap();
            assert_eq!(b.lines.len(), 1, "{text:?} {align}");
        }
    }
}

#[test]
fn a_box_given_its_height_centres_what_is_in_it() {
    let p = page(
        "<div style='display:flex;min-height:100px;align-items:center;justify-content:center'><b id=a>ab</b></div>
         <div style='display:flex;height:60px'><div style='display:flex;align-items:center'><b id=b>ab</b></div></div>
         <div style='display:flex;flex-direction:column;height:60px'><p>x</p><div style='flex:1;display:flex;align-items:flex-end'><b id=c>ab</b></div></div>
         <div style='display:grid;height:40px'><div style='display:flex;align-items:center'><b id=d>ab</b></div></div>",
    );
    assert_eq!(at(&p, "a"), [195, 45, 10, 10]);
    assert_eq!(at(&p, "b")[1], 100 + 25);
    assert_eq!(at(&p, "c")[1], 160 + 50);
    assert_eq!(at(&p, "d")[1], 220 + 15);
}

#[test]
fn stretching_reaches_every_level_and_the_boxes_placed_in_them() {
    let p = page(
        "<div style='display:flex;height:80px'><div style='display:flex'><div style='display:flex;position:relative'>
           <div id=in style='display:flex;align-items:center'><b id=t>ab</b></div>
           <i id=corner style='position:absolute;right:0;bottom:0'>c</i>
         </div></div></div>",
    );
    assert_eq!(at(&p, "in")[3], 80);
    assert_eq!(at(&p, "t")[1], 35);
    let c = at(&p, "corner");
    assert_eq!(c[1] + c[3], 80);
}

#[test]
fn percentage_heights() {
    let p = page(
        "<div style='height:100px'><div id=a style='height:50%'>x</div><div id=b style='height:calc(50% - 10px)'>x</div></div>
         <div><div id=c style='height:50%'>x</div></div>
         <div style='position:relative;height:70px'><div id=d style='position:absolute;width:100%;height:100%'></div></div>
         <div style='display:flex;height:50px'><div style='width:20px'><div id=e style='height:100%'></div></div></div>
         <div style='display:grid;grid-template-rows:30px'><div id=f style='height:100%'></div></div>",
    );
    assert_eq!(at(&p, "a"), [0, 0, 400, 50]);
    assert_eq!(at(&p, "b"), [0, 50, 400, 40]);
    // The parent's height depends on the child: the percentage is ignored.
    assert_eq!(at(&p, "c"), [0, 100, 400, 10]);
    assert_eq!(at(&p, "d"), [0, 110, 400, 70]);
    assert_eq!(at(&p, "e")[3], 50);
    assert_eq!(at(&p, "f")[3], 30);
}

#[test]
fn the_window_decides_vw_vh_fixed_boxes_and_the_root() {
    let html = "<style>html, body { height: 100% }</style><div id=a style='width:50vw;height:50vh'></div>
        <div id=b style='position:fixed;left:0;right:0;bottom:0;height:20px'></div>
        <div id=c style='position:absolute;top:0;width:10px;height:100%'></div><div style='height:900px'></div>";
    let p = page_in(html, 640.0, 480.0);
    assert_eq!(at(&p, "a"), [0, 0, 320, 240]);
    assert_eq!(at(&p, "b"), [0, 460, 640, 20]);
    assert_eq!(at(&p, "c")[3], 480);
    // The page scrolls to the end of its content, not of its root element.
    assert_eq!(p.1.layout.height, 240.0 + 900.0);
    // Another window size gives other sizes, with no `@media` involved.
    let mut s = p.0;
    s.viewport_height = 200.0;
    let r = s.render(300.0, &FixedMeasurer);
    let b = r.layout.find(id(&s, "a")).unwrap().dims.border_box();
    assert_eq!((b.width, b.height), (150.0, 100.0));
}

#[test]
fn inset_and_flow_relative_properties() {
    let p = page(
        "<div style='position:relative;height:100px'><div id=a style='position:absolute;inset:10px 20px'></div></div>
         <div id=b style='margin-inline:auto;inline-size:100px;padding-block:5px 7px;border-inline-start:3px solid red'>x</div>",
    );
    assert_eq!(at(&p, "a"), [20, 10, 360, 80]);
    let b = at(&p, "b");
    assert_eq!((b[2], b[3]), (103, 22));
    assert_eq!(b[0], (400 - 103) / 2 + 1);
}

#[test]
fn min_and_max_width_hold_for_shrunk_boxes() {
    let p = page(
        "<p><a id=a style='display:inline-block;min-width:80px'>ab</a></p>
         <div id=b style='float:left;max-width:30px'>aaaa bbbb cccc</div>",
    );
    assert_eq!(at(&p, "a")[2], 80);
    assert_eq!(at(&p, "b")[2], 30);
}

#[test]
fn a_button_lays_out_what_is_in_it() {
    let button = "font-size:10px;line-height:10px;border:0;padding:0";
    let p = page(&format!(
        "<style>.sr {{ position:absolute; width:1px; height:1px; overflow:hidden }}</style>
         <button id=a style='{button};width:100px;height:50px'><img id=i width=20 height=10><span class=sr>Search</span></button>
         <button id=b style='{button};display:block'>ab</button>
         <div style='display:flex;height:40px'><button id=c style='{button}'><b id=t>ab</b></button></div>",
    ));
    assert_eq!(at(&p, "a")[2..], [100, 50]);
    // The picture is in the middle; the hidden label takes no room.
    let i = p.1.layout.inline_rects(id(&p.0, "i"))[0];
    // (standing on the baseline, with a little room below for letters).
    assert_eq!((i.x, i.y), (40.0, 19.0));
    assert_eq!(at(&p, "b")[2..], [10, 10], "no wider than its label");
    let c = boxed(&p, "c");
    assert_eq!(c.dims.border_box().height, 40.0);
    assert_eq!(c.lines[0].rect.y, c.dims.border_box().y + 15.0);
    // Its label can't be selected with the page's text.
    let map = coggg_engine::textmap::TextMap::build(&p.1.layout);
    assert!(map.runs.is_empty(), "{:?}", map.runs);
}

#[test]
fn a_closed_details_shows_only_its_summary() {
    let html = "<details id=d><summary id=s>More</summary>loose text<p id=p>inside</p><summary>second</summary></details>";
    let p = page(html);
    assert_eq!(at(&p, "d")[3], 10);
    assert!(p.1.layout.find(id(&p.0, "p")).is_none());
    let m = boxed(&p, "s").marker.clone().unwrap();
    let text = &boxed(&p, "s").lines[0].fragments.last().unwrap().rect;
    assert!(
        m.x >= 0.0 && m.rect.right() <= text.x,
        "the marker is inside"
    );
    let mut s = p.0;
    let d = id(&s, "d");
    s.doc.set_attr(d, "open", "");
    s.restyle();
    let r = s.render(400.0, &FixedMeasurer);
    assert_eq!(r.layout.find(d).unwrap().dims.border_box().height, 40.0);
}

#[test]
fn vertical_align_in_a_line() {
    let p = page(
        "<p id=p>x<img id=m width=10 height=30 style='vertical-align:middle'><img id=t width=10 height=20 style='vertical-align:top'><img id=b width=10 height=20 style='vertical-align:bottom'><sup id=s>2</sup><sub id=u>2</sub></p>",
    );
    let line = &boxed(&p, "p").lines[0];
    let img = |i: &str| p.1.layout.inline_rects(id(&p.0, i))[0];
    let mid = |r: Rect| r.y + r.height / 2.0;
    // Half an x-height above the baseline.
    assert!((mid(img("m")) - (line.baseline - 2.5)).abs() < 0.01);
    assert_eq!(img("t").y, line.rect.y);
    assert_eq!(img("b").bottom(), line.rect.bottom());
    let of = |i: &str| {
        let n = id(&p.0, i);
        line.fragments.iter().find(|f| f.owner == n).unwrap()
    };
    assert!(of("s").baseline < line.baseline && of("u").baseline > line.baseline);
    assert!(of("s").font.size < 10.0);
}

#[test]
fn a_box_with_one_coloured_border_is_a_triangle() {
    let p = page(
        "<div id=a style='width:0;border:5px solid transparent;border-top-color:red'></div>
         <div id=b style='width:20px;height:20px;border:1px solid blue'></div>
         <div id=c style='width:20px;height:20px;border:4px solid #ddd;border-top-color:red;border-radius:50%'></div>",
    );
    let of = |i: &str| -> Vec<Paint> {
        let n = id(&p.0, i);
        let mine = p.1.display.items.iter().filter(|d| d.node == Some(n));
        mine.map(|d| d.paint.clone()).collect()
    };
    let [Paint::Polygon { points, .. }] = &of("a")[..] else {
        panic!("{:?}", of("a"));
    };
    assert_eq!(
        points[..],
        [(0.0, 0.0), (10.0, 0.0), (5.0, 5.0), (5.0, 5.0)]
    );
    // One colour all round: four rectangles that don't overlap.
    let area: f32 = of("b")
        .iter()
        .map(|p| match p {
            Paint::Rect { rect, .. } => rect.width * rect.height,
            other => panic!("{other:?}"),
        })
        .sum();
    assert_eq!(area, 22.0 * 22.0 - 20.0 * 20.0);
    assert_eq!(of("c").len(), 4, "each side of the ring by itself");
}

/// Every box measures its contents before laying them out. Nested 200 deep,
/// anything that measures twice per level would never finish.
#[test]
fn nesting_doesnt_multiply_the_work() {
    let styles = [
        "display:flex",
        "display:flex;flex-direction:column",
        "display:flex;position:relative;height:100%;align-items:center",
        "display:grid",
        "display:inline-block",
        "display:inline-flex",
        "display:table",
        "float:left",
        "position:absolute;inset:0",
        "display:grid;grid-template-columns:auto 1fr;min-height:50%",
    ];
    // As much stack as a page gets in the browser. Unless the compiler makes
    // them better, functions need several times as much.
    let stack = if cfg!(debug_assertions) { 64 } else { 8 };
    let work = move || {
        let mixed: String = (0..230)
            .map(|i| format!("<div style='{}'><i>a</i>", styles[i % styles.len()]))
            .collect();
        let pages = styles
            .iter()
            .map(|s| format!("<div style='{s}'><i>a</i>").repeat(230))
            .chain([mixed, "<button><i>a</i><span>".repeat(100)]);
        for html in pages {
            let t = std::time::Instant::now();
            page(&format!(
                "<div style='display:flex;height:9000px'>{html}</div>"
            ));
            let took = t.elapsed();
            assert!(took.as_secs() < 20, "{took:?} for {}", &html[..60]);
        }
    };
    std::thread::Builder::new()
        .stack_size(stack * 1024 * 1024)
        .spawn(work)
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn a_box_fits_around_boxes_with_margins_and_percentages() {
    let p = page(
        "<div id=a style='float:left'><b style='display:inline-block;margin:0 7px'>ab</b><b style='display:inline-block;margin:0 7px'>cd</b></div>
         <div style='clear:both'></div>
         <div id=b style='float:left'><b style='display:inline-block;width:100%'>ab</b></div>",
    );
    assert_eq!(at(&p, "a"), [0, 0, 48, 10]);
    assert_eq!(at(&p, "b")[2], 10);
}

#[test]
fn space_around_unbroken_content_takes_no_room() {
    let p = page(
        "<div style='display:flex;flex-wrap:wrap;width:min-content;white-space:nowrap'><p id=a>  ab cd  </p></div>
         <div style='float:left'><div style='display:flex;flex-wrap:wrap'><i>abcd</i><p id=b style='white-space:nowrap'>  <b>ab</b>  </p></div></div>",
    );
    assert_eq!(at(&p, "a")[2], 25);
    assert_eq!(at(&p, "b"), [20, 10, 10, 10]);
}

#[test]
fn floats_stay_inside_an_inline_block() {
    let p = page(
        "<div id=l style='display:inline-block;width:40%;vertical-align:top'><b id=f style='float:right;width:50px;height:60px'></b></div><div id=r style='display:inline-block;width:60%;vertical-align:top'>abcd</div>",
    );
    assert_eq!(at(&p, "l"), [0, 0, 160, 60]);
    assert_eq!(at(&p, "f")[0], 110);
    let r = boxed(&p, "r");
    assert_eq!(r.lines[0].fragments[0].rect.x, 160.0);
}

#[test]
fn ordinary_children_of_a_table_share_one_cell() {
    // Blocks, floats and text directly in `display: table`: one anonymous
    // cell holds them all, one below the other.
    let p = page(
        "<div id=t style='display:table;width:300px'>
           <div id=a style='height:20px'></div>some text
           <div id=f style='float:left;width:50px;height:10px'></div>
           <div id=b style='height:30px'></div></div>",
    );
    assert_eq!(at(&p, "a"), [0, 0, 300, 20]);
    assert_eq!(at(&p, "b"), [0, 30, 300, 30]);
    assert_eq!(at(&p, "f"), [0, 20, 50, 10], "beside the text");
    assert_eq!(at(&p, "t"), [0, 0, 300, 60]);
    // Cells either side of a run: three columns, whatever is in the middle.
    let p = page(
        "<div style='display:table;width:300px'><div style='display:table-row'>
           <div id=x style='display:table-cell;width:50px'></div>
           <p id=y>one</p><p id=z>two</p>
           <div id=w style='display:table-cell;width:50px'></div></div></div>",
    );
    assert_eq!(at(&p, "x")[..3], [0, 0, 50]);
    assert_eq!(at(&p, "y"), [50, 0, 200, 10]);
    assert_eq!(at(&p, "z"), [50, 10, 200, 10]);
    assert_eq!(at(&p, "w")[..3], [250, 0, 50]);
}

#[test]
fn widths_that_follow_the_content() {
    let words = "aaaa bb cccccc";
    let p = page(&format!(
        "<div id=max style='width:max-content'>{words}</div>
         <div id=min style='width:min-content'>{words}</div>
         <div id=fit style='width:fit-content;padding:0 5px;margin:0 auto'>{words}</div>
         <div style='width:50px'><div id=cap style='width:fit-content'>{words}</div></div>
         <div style='display:flex;flex-direction:column'><div id=item style='width:max-content'>{words}</div></div>
         <div style='display:grid;grid-template-columns:200px'><div id=cell style='width:fit-content'>{words}</div></div>"
    ));
    assert_eq!(at(&p, "max")[2..], [70, 10]);
    assert_eq!(at(&p, "min")[2..], [30, 30]);
    let fit = at(&p, "fit");
    assert_eq!(fit[2], 80);
    assert_eq!(fit[0], 160, "auto margins centre it");
    assert_eq!(at(&p, "cap")[2], 50);
    assert_eq!(at(&p, "item")[2], 70);
    assert_eq!(at(&p, "cell")[2], 70);
}

#[test]
fn what_is_in_a_noscript() {
    let html = "<!DOCTYPE html><head><noscript><style>#a { color: red }</style></noscript></head>
        <body><p id=a>x</p><noscript><p id=b>Turn scripts on</p></noscript>
        <template><style>#a { color: blue }</style><p id=c></p></template>";
    for scripts in [false, true] {
        let doc = if scripts {
            coggg_engine::html::parse_scripted(html)
        } else {
            coggg_engine::html::parse(html)
        };
        let sheets = coggg_engine::style::sheet_sources(&doc)
            .iter()
            .map(|s| match s {
                coggg_engine::style::SheetSource::StyleElement { index, text, .. } => {
                    coggg_engine::style::style_element_sheet(*index, text)
                }
                _ => unreachable!(),
            })
            .collect();
        let s = StyledDocument::new(doc, sheets);
        let r = s.render(400.0, &FixedMeasurer);
        let color = s.styles.get(id(&s, "a")).unwrap().color;
        // With scripts on, all of it is only text: not styled, not shown.
        assert_eq!((color.r, color.b), if scripts { (0, 0) } else { (255, 0) });
        let b = s.doc.get_element_by_id("b");
        assert_eq!(b.is_some(), !scripts);
        assert_eq!(b.is_some_and(|b| r.layout.find(b).is_some()), !scripts);
        let held = s.doc.find_all("noscript")[1];
        let text = s.doc.inner_html(held).replace('"', "");
        assert_eq!(text, "<p id=b>Turn scripts on</p>");
    }
}

#[test]
fn sheets_can_be_switched_off_and_rewritten() {
    let mut s = StyledDocument::from_html(
        "<style id=one>p { color: red }</style><style id=two>p { color: blue }</style><p id=p>x</p>",
    );
    let color = |s: &StyledDocument| {
        let c = s.styles.get(id(s, "p")).unwrap().color;
        (c.r, c.g, c.b)
    };
    assert_eq!(color(&s), (0, 0, 255));
    let two = id(&s, "two");
    s.doc.set_attr(two, "disabled", "");
    s.restyle();
    assert_eq!(color(&s), (0, 0, 255), "disabled means nothing on <style>");
    let parent = s.doc.parent(two).unwrap();
    s.doc.detach(two);
    s.restyle();
    assert_eq!(color(&s), (255, 0, 0));
    s.doc.set_text_children(two, "p { color: rgb(0, 128, 0) }");
    s.doc.append(parent, two);
    s.restyle();
    assert_eq!(color(&s), (0, 128, 0));
}

#[test]
fn grid_columns_that_follow_their_content() {
    let words = "aaaa bb cccccc";
    let grid = |cols: &str| {
        page(&format!(
            "<div style='display:grid;width:300px;grid-template-columns:{cols}'>
             <div id=a>{words}</div><div id=b></div></div>"
        ))
    };
    for (cols, want) in [
        ("fit-content(50%) 1fr", 70),
        ("fit-content(40px) 1fr", 40),
        ("fit-content(10px) 1fr", 30),
        ("max-content 1fr", 70),
        ("min-content 1fr", 30),
        ("max-content max-content", 70),
        ("auto 1fr", 70),
    ] {
        assert_eq!(at(&grid(cols), "a")[2], want, "{cols}");
    }
    // Lengths relative to the root's and the grid's own font size.
    let p = page(
        "<style>html { font-size: 20px }</style>
         <div style='display:grid;font-size:10px;grid-template-columns:2rem 3em calc(1rem + 1em) 1fr'>
         <div id=a></div><div id=b></div><div id=c></div><div id=d></div></div>",
    );
    assert_eq!(["a", "b", "c"].map(|i| at(&p, i)[2]), [40, 30, 30]);
}

#[test]
fn an_inline_box_is_a_line_of_its_own_text_tall() {
    // Only an image in it, or smaller text: its line height still counts.
    let tall = "<span style='line-height:50px'><img id=i width=16 height=16></span>";
    let p = page(&format!("<div id=d>{tall}</div>"));
    assert_eq!(at(&p, "d")[3], 50);
    let p =
        page("<div id=d><b style='line-height:40px'><i style='line-height:10px'>x</i></b></div>");
    assert_eq!(at(&p, "d")[3], 40);
    // Not without a standards doctype.
    let s = StyledDocument::from_html(&format!(
        "<style>* {{ margin: 0; font-size: 10px; line-height: 10px }}</style><div id=d>{tall}</div>"
    ));
    let r = s.render(400.0, &FixedMeasurer);
    assert_eq!(
        r.layout.find(id(&s, "d")).unwrap().dims.content.height,
        18.0
    );
}

#[test]
fn a_box_is_as_wide_as_the_floats_side_by_side_in_it() {
    // The classic menu: floated items in a floated list.
    let li = "<li style='float:left;list-style:none;padding:0 5px'>";
    let p = page(&format!(
        "<ul id=menu style='float:left'>{li}aaaa</li>{li}bb</li>
         <li id=last style='float:left;list-style:none;position:relative'>cc
           <div style='position:absolute;width:200px'>drop-down</div></li></ul>"
    ));
    assert_eq!(at(&p, "menu"), [0, 0, 60, 10]);
    assert_eq!(at(&p, "last"), [50, 0, 10, 10]);
    // To the left and right of some text; cleared; and a block below.
    let p = page(
        "<div id=a style='display:inline-block'>
           <div style='float:left;width:30px;height:10px'></div>
           <div style='float:right;width:40px;height:10px'></div>
           <p style='display:inline'>aaaa bbbb</p></div>
         <div id=b style='display:table'>
           <div style='float:left;width:30px;height:10px'></div>
           <div style='float:left;clear:left;width:50px;height:10px'></div></div>
         <div id=c style='float:left'>
           <div style='float:left;width:30px;height:10px'></div>
           <div style='height:10px;width:20px'></div>
           <div style='float:left;width:35px;height:10px'></div></div>",
    );
    assert_eq!(at(&p, "a")[2..], [115, 10]);
    assert_eq!(at(&p, "b")[2..], [50, 20]);
    assert_eq!(at(&p, "c")[2], 35);
}

/// What a negative margin puts above the first column is still in it (4.0).
#[test]
fn columns_keep_what_begins_above_them() {
    let p = coggg_engine::StyledDocument::from_html(
        "<!DOCTYPE html><style>body { margin: 0 } section { column-count: 2; margin-top: 20px }
         ol { margin: -4px 0; opacity: .5 }</style><section><ol id=o>one</ol>two</section>",
    );
    let r = p.render(400.0, &coggg_engine::FixedMeasurer);
    let ol = p.doc.get_element_by_id("o").unwrap();
    assert!(r.layout.find(ol).is_some());
}
