//! 2.1: what live pages needed that 2.0.1 lacked. Named grid lines, areas
//! and rows, `display: contents`, `aspect-ratio`, `object-fit`,
//! `translate()`, masks, and clipping of positioned boxes.
//! `FixedMeasurer`: 8px per character at 16px, lines 19.2px.

use coggg_engine::css::values::Color;
use coggg_engine::image::{ImageEntry, ImageFormat, ImageSet, ImageStatus, RgbaImage};
use coggg_engine::layout::Rect;
use coggg_engine::{FixedMeasurer, NodeId, Paint, Rendering, StyledDocument};
use std::sync::Arc;

fn render(css: &str, body: &str) -> (StyledDocument, Rendering) {
    let s = StyledDocument::from_html(&format!(
        "<!DOCTYPE html><style>body {{ margin: 0 }} {css}</style>{body}"
    ));
    let r = s.render(600.0, &FixedMeasurer);
    (s, r)
}

fn id(s: &StyledDocument, i: &str) -> NodeId {
    s.doc.get_element_by_id(i).unwrap()
}

/// Border box of `#i` as (x, y, width, height).
fn at(p: &(StyledDocument, Rendering), i: &str) -> (f32, f32, f32, f32) {
    let b =
        p.1.layout
            .find(id(&p.0, i))
            .unwrap_or_else(|| panic!("no box for #{i}"))
            .dims
            .border_box();
    (b.x, b.y, b.width, b.height)
}

#[test]
fn areas_place_items_out_of_order() {
    let p = render(
        "#g { display: grid; grid-template: 'head head' 40px 'side main' 100px 'side foot' 20px / 100px 1fr; gap: 10px }
         #m { grid-area: main } #s { grid-area: side } #h { grid-area: head } #f { grid-area: foot }",
        "<div id=g><div id=m></div><div id=f></div><div id=s></div><div id=h></div></div>",
    );
    assert_eq!(at(&p, "h"), (0.0, 0.0, 600.0, 40.0));
    assert_eq!(at(&p, "s"), (0.0, 50.0, 100.0, 130.0));
    assert_eq!(at(&p, "m"), (110.0, 50.0, 490.0, 100.0));
    assert_eq!(at(&p, "f"), (110.0, 160.0, 490.0, 20.0));
    assert_eq!(at(&p, "g").3, 180.0);
}

#[test]
fn areas_as_longhands_and_an_unknown_name() {
    let p = render(
        "#g { display: grid; grid-template-columns: 200px 400px; grid-template-areas: 'a b' }
         #x { grid-area: b } #y { grid-area: nowhere }",
        "<div id=g><div id=x>x</div><div id=y>y</div></div>",
    );
    assert_eq!(at(&p, "x").0, 200.0);
    // Lines past the grid have every name: an area that doesn't exist begins
    // at the second of them.
    assert_eq!(at(&p, "y").0, 600.0);
    // Rows of different lengths make the whole value invalid.
    let p = render(
        "#g { display: grid; grid-template-areas: 'a b' 'c' }",
        "<div id=g></div>",
    );
    let g = p.1.styles.get(id(&p.0, "g")).unwrap().grid.clone();
    assert_eq!(g.template_areas, "none");
}

#[test]
fn named_lines_centre_a_page() {
    let p = render(
        "#g { display: grid; grid-template-columns: [full-start] 1fr [main-start] 400px [main-end] 1fr [full-end] }
         #m { grid-column: main } #w { grid-column: full } #c { grid-column: main-start / full-end }",
        "<div id=g><div id=m>m</div><div id=w>w</div><div id=c>c</div></div>",
    );
    assert_eq!((at(&p, "m").0, at(&p, "m").2), (100.0, 400.0));
    assert_eq!((at(&p, "w").0, at(&p, "w").2), (0.0, 600.0));
    assert_eq!((at(&p, "c").0, at(&p, "c").2), (100.0, 500.0));
}

#[test]
fn rows_spans_and_column_flow() {
    let p = render(
        "#g { display: grid; grid-template-columns: 100px 100px; grid-auto-rows: 30px }
         #a { grid-row: span 2 } #d { grid-row: 4; grid-column: 2 }",
        "<div id=g><div id=a></div><div id=b></div><div id=c></div><div id=d></div></div>",
    );
    assert_eq!(at(&p, "a"), (0.0, 0.0, 100.0, 60.0));
    assert_eq!(at(&p, "b"), (100.0, 0.0, 100.0, 30.0));
    assert_eq!(at(&p, "c"), (100.0, 30.0, 100.0, 30.0));
    assert_eq!(at(&p, "d"), (100.0, 90.0, 100.0, 30.0));
    assert_eq!(at(&p, "g").3, 120.0);

    let p = render(
        "#g { display: grid; grid-template-rows: 20px 20px; grid-auto-flow: column; grid-auto-columns: 50px }",
        "<div id=g><div id=a></div><div id=b></div><div id=c></div></div>",
    );
    assert_eq!(at(&p, "b"), (0.0, 20.0, 50.0, 20.0));
    assert_eq!(at(&p, "c"), (50.0, 0.0, 50.0, 20.0));
}

#[test]
fn fractional_rows_share_a_fixed_height() {
    let p = render(
        "#g { display: grid; height: 300px; grid-template-rows: 60px 1fr 2fr }",
        "<div id=g><div id=a></div><div id=b></div><div id=c></div></div>",
    );
    assert_eq!((at(&p, "b").1, at(&p, "b").3), (60.0, 80.0));
    assert_eq!((at(&p, "c").1, at(&p, "c").3), (140.0, 160.0));
}

#[test]
fn items_align_in_their_cells() {
    let p = render(
        "#g { display: grid; grid-template-columns: 200px 200px 200px; grid-auto-rows: 100px }
         #g > div { width: 50px; height: 20px }
         #a { place-self: center } #b { justify-self: end; align-self: end } #c { margin: auto 0 auto auto }",
        "<div id=g><div id=a></div><div id=b></div><div id=c></div></div>",
    );
    assert_eq!(at(&p, "a"), (75.0, 40.0, 50.0, 20.0));
    assert_eq!(at(&p, "b"), (350.0, 80.0, 50.0, 20.0));
    assert_eq!(at(&p, "c"), (550.0, 40.0, 50.0, 20.0));
    // The tracks as a whole.
    let p = render(
        "#g { display: grid; grid-template-columns: 100px 100px; justify-content: space-between }",
        "<div id=g><div id=a>a</div><div id=b>b</div></div>",
    );
    assert_eq!(at(&p, "b").0, 500.0);
}

#[test]
fn positioned_children_are_not_grid_items() {
    let p = render(
        "#g { display: grid; position: relative; grid-template-columns: 100px 100px }
         #x { position: absolute; right: 0; top: 5px; width: 30px; height: 10px }",
        "<div id=g><div id=x></div><div id=a>a</div><div id=b>b</div></div>",
    );
    assert_eq!(at(&p, "x"), (570.0, 5.0, 30.0, 10.0));
    assert_eq!(at(&p, "a").0, 0.0);
    assert_eq!(at(&p, "b").0, 100.0);
}

#[test]
fn hostile_grids_finish() {
    for css in [
        "grid-template-columns: repeat(999, repeat(999, 1px))",
        "grid-template-columns: repeat(auto-fill, 0.0001px)",
        "grid-template-columns: repeat(auto-fill, minmax(0, 1fr))",
        "grid-template-areas: ''",
        "grid-template: '' / ''",
        "grid: / /",
    ] {
        let p = render(
            &format!("#g {{ display: grid; {css} }} #a {{ grid-area: 99999999 / 99999999 / span 99999999 / span 99999999 }}"),
            "<div id=g><div id=a>a</div><div id=b>b</div></div>",
        );
        assert!(at(&p, "g").3.is_finite(), "{css}");
    }
}

#[test]
fn css_wide_keywords_reach_every_part_of_grid_area() {
    let p = render(
        "#a { grid-area: 1 / 2 / 3 / 4; grid-area: initial }",
        "<div id=a></div>",
    );
    let st = p.1.styles.get(id(&p.0, "a")).unwrap();
    assert!(st.grid.lines.iter().all(|l| l == "auto"));
}

#[test]
fn contents_children_take_the_wrappers_place() {
    let p = render(
        "#f { display: flex } #w { display: contents; color: red; padding: 50px } i { display: block; width: 100px; height: 10px }",
        "<div id=f><i id=a></i><div id=w><i id=b></i><i id=c></i></div></div>",
    );
    assert_eq!(at(&p, "b").0, 100.0);
    assert_eq!(at(&p, "c").0, 200.0);
    assert!(
        p.1.layout.find(id(&p.0, "w")).is_none(),
        "no box of its own"
    );
    // Children still inherit from it.
    let c = p.1.styles.get(id(&p.0, "c")).unwrap().color;
    assert_eq!(c, Color::rgb(255, 0, 0));
}

#[test]
fn aspect_ratio_gives_the_missing_side() {
    let p = render(
        "#a { width: 160px; aspect-ratio: 16 / 9 } #b { height: 50px; aspect-ratio: 2; float: left }",
        "<div id=a></div><div id=b></div>",
    );
    assert_eq!(at(&p, "a").3, 90.0);
    assert_eq!(at(&p, "b").2, 100.0);
}

#[test]
fn translate_moves_the_box_and_nothing_else() {
    let p = render(
        "#a { width: 100px; height: 40px; transform: translate(-50%, 10px) } #b { height: 5px }",
        "<div id=a><span id=t>x</span></div><div id=b></div>",
    );
    assert_eq!(at(&p, "a"), (-50.0, 10.0, 100.0, 40.0));
    assert_eq!(at(&p, "b").1, 40.0, "what follows stays put");
}

fn picture(w: u32, h: u32, alpha: u8) -> Arc<RgbaImage> {
    let pixels = (0..w * h).flat_map(|_| [1, 2, 3, alpha]).collect();
    Arc::new(RgbaImage::still(w, h, pixels, ImageFormat::Png))
}

fn entry(status: ImageStatus) -> ImageEntry {
    ImageEntry {
        src: "a.png".into(),
        url: None,
        status,
    }
}

fn image_items(r: &Rendering, n: NodeId) -> Vec<(Rect, Arc<RgbaImage>, Option<Rect>)> {
    r.display
        .items
        .iter()
        .filter(|i| i.node == Some(n))
        .filter_map(|i| match &i.paint {
            Paint::Image { rect, image } => Some((*rect, image.clone(), i.clip.map(|c| c.rect))),
            _ => None,
        })
        .collect()
}

#[test]
fn object_fit_keeps_the_pictures_shape() {
    for (fit, want) in [
        ("fill", (0.0, 0.0, 100.0, 100.0)),
        ("cover", (-50.0, 0.0, 200.0, 100.0)),
        ("contain", (0.0, 25.0, 100.0, 50.0)),
        ("none", (30.0, 40.0, 40.0, 20.0)),
        ("scale-down", (30.0, 40.0, 40.0, 20.0)),
    ] {
        let s = StyledDocument::from_html(&format!(
            "<!DOCTYPE html><style>body {{ margin: 0 }} img {{ display: block; width: 100px; height: 100px; object-fit: {fit} }}</style><img id=i src=a.png>"
        ));
        let n = id(&s, "i");
        let mut set = ImageSet::default();
        set.entries
            .insert(n, entry(ImageStatus::Loaded(picture(40, 20, 255))));
        let r = s.render_with_images(600.0, &FixedMeasurer, &set);
        let (b, _, clip) = image_items(&r, n).remove(0);
        assert_eq!((b.x, b.y, b.width, b.height), want, "{fit}");
        if fit == "cover" {
            let c = clip.expect("cut to the box");
            assert_eq!((c.x, c.width), (0.0, 100.0));
        }
    }
}

#[test]
fn a_mask_shows_the_background_colour_through_the_picture() {
    let html = "<!DOCTYPE html><style>#i { width: 20px; height: 20px; background-color: #ff0000;
        -webkit-mask: url(a.svg) no-repeat center / 10px 10px }</style><div id=i></div>";
    let s = StyledDocument::from_html(html);
    let n = id(&s, "i");
    let mut set = ImageSet::default();
    set.backgrounds.insert(n, entry(ImageStatus::Pending));
    let r = s.render_with_images(600.0, &FixedMeasurer, &set);
    assert!(
        !r.display.items.iter().any(|i| i.node == Some(n)),
        "no solid square while the mask loads"
    );
    set.backgrounds
        .insert(n, entry(ImageStatus::Loaded(picture(10, 10, 128))));
    let r = s.render_with_images(600.0, &FixedMeasurer, &set);
    let items = image_items(&r, n);
    assert_eq!(items.len(), 1);
    assert_eq!(&items[0].1.pixels[..4], &[255, 0, 0, 128]);
    assert_eq!(items[0].0.width, 10.0);
    assert!(!r
        .display
        .items
        .iter()
        .any(|i| i.node == Some(n) && matches!(i.paint, Paint::Rect { .. })));
}

#[test]
fn hidden_overflow_cuts_positioned_boxes_and_their_clicks() {
    let html = "<!DOCTYPE html><style>body { margin: 0 }
        #o { overflow: hidden; position: relative; width: 100px; height: 20px }
        #x { position: absolute; left: 0; top: 0; width: 300px; height: 200px; background: red }</style>
        <div id=o><div id=x></div></div><p id=p>below</p>";
    let s = StyledDocument::from_html(html);
    let r = s.render(600.0, &FixedMeasurer);
    let x = id(&s, "x");
    let item = r
        .display
        .items
        .iter()
        .find(|i| i.node == Some(x))
        .expect("painted");
    let c = item.clip.expect("clipped");
    assert_eq!((c.width, c.height), (100.0, 20.0));
    let hit = |x: f32, y: f32| coggg_engine::hit::hit_test(&r.layout, x, y);
    assert_eq!(hit(50.0, 10.0), Some(x));
    assert_ne!(hit(50.0, 100.0), Some(x));
}

#[test]
fn hidden_overflow_on_the_body_does_not_hide_the_page() {
    let html = "<!DOCTYPE html><style>body { margin: 0; position: relative; overflow-x: hidden }
        #x { position: absolute; width: 50px; height: 90px; background: red }</style><div id=x></div>";
    let s = StyledDocument::from_html(html);
    let r = s.render(600.0, &FixedMeasurer);
    let x = id(&s, "x");
    let item = r.display.items.iter().find(|i| i.node == Some(x)).unwrap();
    assert!(item.clip.is_none(), "{:?}", item.clip);
    assert_eq!(coggg_engine::hit::hit_test(&r.layout, 10.0, 80.0), Some(x));
}

#[test]
fn an_unclipped_ancestor_does_not_cut_a_positioned_box() {
    // The menu's containing block is outside the box that clips.
    let p = render(
        "#o { overflow: hidden; width: 100px; height: 20px } #x { position: absolute; width: 50px; height: 90px; background: red }",
        "<div id=o><div id=x></div></div>",
    );
    let x = id(&p.0, "x");
    let item =
        p.1.display
            .items
            .iter()
            .find(|i| i.node == Some(x))
            .unwrap();
    assert!(item.clip.is_none_or(|c| c.height >= 90.0));
}

#[test]
fn self_closing_shapes_do_not_nest() {
    let s = StyledDocument::from_html(
        "<svg id=s viewBox='0 0 9 9'><path id=a d='M0 0'/><path id=b d='M1 1'/></svg><p id=p>after</p>",
    );
    let svg = id(&s, "s");
    assert_eq!(s.doc.parent_element(id(&s, "a")), Some(svg));
    assert_eq!(s.doc.parent_element(id(&s, "b")), Some(svg));
    assert_ne!(s.doc.parent_element(id(&s, "p")), Some(svg));
}
