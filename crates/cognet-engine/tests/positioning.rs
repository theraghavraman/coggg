//! v0.6.1: floats, clear, relative and absolute positioning, overflow
//! clipping, border-radius and background images. `FixedMeasurer`: 8px per
//! character at 16px, lines 19.2px.

use cognet_engine::image::{ImageEntry, ImageFormat, ImageSet, ImageStatus, RgbaImage};
use cognet_engine::layout::{Layer, LayoutBox};
use cognet_engine::{FixedMeasurer, NodeId, Paint, Rendering, StyledDocument};
use std::sync::Arc;

fn render(html: &str, width: f32) -> (StyledDocument, Rendering) {
    let s = StyledDocument::from_html(html);
    let r = s.render(width, &FixedMeasurer);
    (s, r)
}

fn id(s: &StyledDocument, i: &str) -> NodeId {
    s.doc.get_element_by_id(i).unwrap()
}

fn boxed<'a>(r: &'a Rendering, s: &StyledDocument, i: &str) -> &'a LayoutBox {
    r.layout
        .find(id(s, i))
        .unwrap_or_else(|| panic!("no box for #{i}"))
}

const RESET: &str = "<!DOCTYPE html><style>body { margin: 0 } p { margin: 0 }</style>";

#[test]
fn left_float_sits_at_the_left_and_text_wraps_beside_it() {
    let (s, r) = render(
        &format!("{RESET}<div id=f style=\"float:left;width:100px;height:50px\"></div><p id=p>aaaa bbbb cccc dddd eeee</p>"),
        300.0,
    );
    let f = boxed(&r, &s, "f");
    assert_eq!(f.dims.content.x, 0.0);
    assert_eq!(f.layer, Layer::Float);
    let p = boxed(&r, &s, "p");
    // Lines beside the float start after it and are 200px wide.
    assert_eq!(p.lines[0].rect.x, 100.0);
    assert_eq!(p.lines[0].rect.width, 200.0);
    // The paragraph itself still starts at the left edge.
    assert_eq!(p.dims.content.x, 0.0);
}

#[test]
fn right_float_and_line_width() {
    let (s, r) = render(
        &format!(
            "{RESET}<div id=f style=\"float:right;width:80px;height:30px\"></div><p id=p>x</p>"
        ),
        300.0,
    );
    let f = boxed(&r, &s, "f");
    assert_eq!(f.dims.border_box().right(), 300.0);
    let p = boxed(&r, &s, "p");
    assert_eq!(p.lines[0].rect.x, 0.0);
    assert_eq!(p.lines[0].rect.width, 220.0);
}

#[test]
fn float_without_width_shrinks_to_fit() {
    let (s, r) = render(
        &format!("{RESET}<div id=f style=\"float:left\">abc</div>"),
        300.0,
    );
    assert_eq!(boxed(&r, &s, "f").dims.content.width, 24.0);
}

#[test]
fn second_float_goes_beside_the_first() {
    let (s, r) = render(
        &format!("{RESET}<div id=a style=\"float:left;width:100px;height:20px\"></div><div id=b style=\"float:left;width:100px;height:20px\"></div>"),
        300.0,
    );
    assert_eq!(boxed(&r, &s, "b").dims.content.x, 100.0);
    assert_eq!(boxed(&r, &s, "b").dims.content.y, 0.0);
}

#[test]
fn float_moves_down_when_there_is_no_room() {
    let (s, r) = render(
        &format!("{RESET}<div id=a style=\"float:left;width:200px;height:20px\"></div><div id=b style=\"float:left;width:200px;height:20px\"></div>"),
        300.0,
    );
    let b = boxed(&r, &s, "b");
    assert_eq!(b.dims.content.x, 0.0);
    assert_eq!(b.dims.content.y, 20.0);
}

#[test]
fn clear_moves_a_block_below_floats() {
    let (s, r) = render(
        &format!("{RESET}<div style=\"float:left;width:50px;height:60px\"></div><div id=c style=\"clear:both\">x</div>"),
        300.0,
    );
    assert_eq!(boxed(&r, &s, "c").dims.content.y, 60.0);
}

#[test]
fn overflow_hidden_contains_floats_and_sits_beside_them() {
    let (s, r) = render(
        &format!("{RESET}<div id=w style=\"overflow:hidden\"><div style=\"float:left;width:50px;height:60px\"></div></div>"),
        300.0,
    );
    // A block formatting context grows to contain its floats.
    assert_eq!(boxed(&r, &s, "w").dims.content.height, 60.0);
    let (s, r) = render(
        &format!("{RESET}<div style=\"float:left;width:50px;height:60px\"></div><div id=o style=\"overflow:hidden\">x</div>"),
        300.0,
    );
    let o = boxed(&r, &s, "o");
    assert_eq!(o.dims.content.x, 50.0);
    assert_eq!(o.dims.content.width, 250.0);
}

#[test]
fn img_align_left_floats() {
    let (s, r) = render(
        &format!("{RESET}<p><img id=i align=left width=40 height=40>text</p>"),
        300.0,
    );
    let st = r.styles.get(id(&s, "i")).unwrap();
    assert_eq!(st.float, cognet_engine::style::Float::Left);
}

#[test]
fn relative_offset_moves_the_box_but_not_the_flow() {
    let (s, r) = render(
        &format!("{RESET}<p id=a style=\"position:relative;left:20px;top:5px\">a</p><p id=b>b</p>"),
        300.0,
    );
    let a = boxed(&r, &s, "a");
    assert_eq!(a.dims.content.x, 20.0);
    assert_eq!(a.dims.content.y, 5.0);
    // b follows where a would have been.
    assert!((boxed(&r, &s, "b").dims.content.y - 19.2).abs() < 0.01);
    assert!(matches!(a.layer, Layer::Positioned { z: 0 }));
}

#[test]
fn absolute_box_is_placed_against_its_positioned_ancestor() {
    let (s, r) = render(
        &format!("{RESET}<div id=c style=\"position:relative;margin-left:30px;width:200px;height:100px\"><span id=a style=\"position:absolute;top:10px;right:5px\">ab</span></div><p id=next>n</p>"),
        400.0,
    );
    let a = boxed(&r, &s, "a");
    // Shrink-to-fit width 16px, right edge 5px inside the 200px box at x=30.
    assert_eq!(a.dims.content.width, 16.0);
    assert_eq!(a.dims.content.x, 30.0 + 200.0 - 5.0 - 16.0);
    assert_eq!(a.dims.content.y, 10.0);
    // Out of flow: the next paragraph follows the container directly.
    assert_eq!(boxed(&r, &s, "next").dims.content.y, 100.0);
}

#[test]
fn absolute_with_left_and_right_fills_the_space() {
    let (s, r) = render(
        &format!("{RESET}<div style=\"position:relative;width:300px;height:50px\"><div id=a style=\"position:absolute;left:10px;right:20px;top:0\">x</div></div>"),
        400.0,
    );
    assert_eq!(boxed(&r, &s, "a").dims.content.width, 270.0);
}

#[test]
fn positioned_boxes_paint_after_normal_content_in_z_order() {
    let (s, r) = render(
        &format!("{RESET}<div style=\"position:relative\"><div id=hi style=\"position:absolute;z-index:2;background:red\">h</div><div id=lo style=\"position:absolute;z-index:1;background:blue\">l</div></div><p id=p style=\"background:green\">p</p>"),
        300.0,
    );
    let items = &r.display.items;
    let pos = |n: NodeId| items.iter().position(|i| i.node == Some(n)).unwrap();
    assert!(pos(id(&s, "p")) < pos(id(&s, "lo")));
    assert!(pos(id(&s, "lo")) < pos(id(&s, "hi")));
}

#[test]
fn overflow_hidden_clips_its_content() {
    let (s, r) = render(
        &format!(
            "{RESET}<div id=c style=\"overflow:hidden;height:20px\"><p id=t>a<br>b<br>c</p></div>"
        ),
        300.0,
    );
    let t = id(&s, "t");
    let item = r
        .display
        .items
        .iter()
        .find(|i| i.node == Some(t) && matches!(i.paint, Paint::Text { .. }))
        .unwrap();
    let clip = item.clip.expect("clipped");
    assert_eq!(clip.height, 20.0);
    let _ = boxed(&r, &s, "c");
}

#[test]
fn border_radius_paints_rounded() {
    let (s, r) = render(
        &format!("{RESET}<div id=d style=\"background:#eee;border:2px solid black;border-radius:8px\">x</div>"),
        300.0,
    );
    let d = id(&s, "d");
    let kinds: Vec<&Paint> = r
        .display
        .items
        .iter()
        .filter(|i| i.node == Some(d))
        .map(|i| &i.paint)
        .collect();
    assert!(matches!(kinds[0], Paint::RoundedRect { radii, .. } if radii[0] == 8.0));
    assert!(matches!(kinds[1], Paint::RoundedBorder { widths, .. } if widths[0] == 2.0));
}

#[test]
fn background_shorthand_sets_image_repeat_and_position() {
    let (s, r) = render(
        &format!(
            "{RESET}<div id=d style=\"background: #fff url('a.png') no-repeat right top\">x</div>"
        ),
        300.0,
    );
    let st = r.styles.get(id(&s, "d")).unwrap();
    assert_eq!(st.background_image.as_ref().unwrap().url, "a.png");
    assert_eq!(
        st.background_repeat,
        cognet_engine::style::BgRepeat::NoRepeat
    );
    assert_eq!(
        st.background_position,
        (
            cognet_engine::style::BgPos::Percent(100.0),
            cognet_engine::style::BgPos::Percent(0.0)
        )
    );
}

#[test]
fn background_image_tiles_over_the_box() {
    let s = StyledDocument::from_html(&format!(
        "{RESET}<div id=d style=\"background-image:url(t.png);width:40px;height:20px\"></div>"
    ));
    let d = id(&s, "d");
    let img = Arc::new(RgbaImage {
        width: 10,
        height: 10,
        pixels: vec![255; 400],
        format: ImageFormat::Png,
        encoded_bytes: 100,
        has_alpha: false,
        density: 1,
        frames: Vec::new(),
        live: None,
    });
    let mut set = ImageSet::default();
    set.backgrounds.insert(
        d,
        ImageEntry {
            src: "t.png".into(),
            url: Some("file:///t.png".into()),
            status: ImageStatus::Loaded(img),
        },
    );
    let r = s.render_with_images(300.0, &FixedMeasurer, &set);
    let tiles = r
        .display
        .items
        .iter()
        .filter(|i| i.node == Some(d) && matches!(i.paint, Paint::Image { .. }))
        .count();
    assert_eq!(tiles, 8);
}

/// `margin: auto` between two given sides puts the box in the middle.
#[test]
fn auto_margins_centre_an_absolute_box() {
    let (s, r) = render(
        &format!(
            "{RESET}<style>.c{{position:relative;width:300px;height:60px}} \
             .c div{{position:absolute;width:40px;height:20px}}</style>\
             <div class=c><div id=a style='top:0;bottom:0;margin:auto 0'></div>\
             <div id=b style='inset:0;margin:auto'></div>\
             <div id=d style='inset:0;margin:auto 0 5px auto'></div>\
             <div id=e style='inset:0;margin:auto;width:400px;height:80px'></div></div>"
        ),
        400.0,
    );
    let at = |i: &str| {
        let b = boxed(&r, &s, i).dims.border_box();
        (b.x, b.y)
    };
    assert_eq!(at("a"), (0.0, 20.0));
    assert_eq!(at("b"), (130.0, 20.0));
    assert_eq!(at("d"), (260.0, 35.0));
    // Too large: it starts at the left, but is centred up and down.
    assert_eq!(at("e"), (0.0, -10.0));
}

/// A form field with both sides given fills the space; a picture keeps its
/// own size.
#[test]
fn absolute_form_fields_fill_the_space() {
    let (s, r) = render(
        &format!(
            "{RESET}<div style='position:relative;width:300px;height:60px'>\
             <input id=a type=checkbox style='position:absolute;top:0;bottom:0;margin:auto 0;\
             width:40px;height:auto;border:0;padding:0;appearance:none'>\
             <input id=b style='position:absolute;inset:0;margin:0'></div>"
        ),
        400.0,
    );
    let size = |i: &str| {
        let b = boxed(&r, &s, i).dims.border_box();
        (b.width.round(), b.height.round())
    };
    assert_eq!(size("a"), (40.0, 60.0));
    assert_eq!(size("b"), (300.0, 60.0));
}

/// Without sides, an absolute box goes where it would have been: after the
/// text before it, on the line it would have been on.
#[test]
fn absolute_boxes_stay_at_their_place_in_the_line() {
    let abs = "position:absolute;width:10px;height:10px";
    let (s, r) = render(
        &format!(
            "{RESET}<div>abcde<i id=a style='{abs}'></i></div>\
             <div>abc<br>de<i id=b style='{abs}'></i></div>\
             <div style='text-align:center'><i id=c style='{abs}'></i></div>\
             <div>abc<div id=d style='{abs}'></div></div><p id=p>x</p>"
        ),
        400.0,
    );
    let at = |i: &str| {
        let b = boxed(&r, &s, i).dims.border_box();
        (b.x, b.y)
    };
    let line = boxed(&r, &s, "p").lines[0].rect.height;
    let char_w = boxed(&r, &s, "p").lines[0].fragments[0].rect.width;
    assert_eq!(at("a"), (5.0 * char_w, 0.0));
    assert_eq!(at("b"), (2.0 * char_w, 2.0 * line));
    assert_eq!(at("c"), (200.0, 3.0 * line));
    // A block goes below the line, and the marks take no room.
    assert_eq!(at("d"), (0.0, 4.0 * line));
    assert_eq!(boxed(&r, &s, "p").dims.border_box().y, 4.0 * line);
}

#[test]
fn boxes_as_large_as_their_content_between_given_sides() {
    let (s, r) = render(
        &format!(
            "{RESET}<div id=a style=\"position:relative;width:400px;height:200px\">
            <div id=b style=\"position:absolute;inset:0;margin:auto;width:fit-content;height:fit-content\">abcde</div>
            <div id=c style=\"position:absolute;inset:0\">abcde</div></div>"
        ),
        400.0,
    );
    let b = boxed(&r, &s, "b").dims.border_box();
    assert_eq!((b.width, b.height), (40.0, 19.2));
    assert_eq!((b.x, b.y), (180.0, 90.4));
    let c = boxed(&r, &s, "c").dims.border_box();
    assert_eq!((c.width, c.height), (400.0, 200.0));
}

#[test]
fn dialogs_and_popovers_open_over_everything() {
    let (mut s, r) = render(
        "<!DOCTYPE html><dialog id=d>dialog</dialog><div id=p popover><b id=in style=\"position:fixed;top:0;left:0\">x</b></div>
        <div id=z style=\"position:fixed;inset:0;z-index:99999\"></div>",
        400.0,
    );
    let shown = |s: &StyledDocument, r: &Rendering, i: &str| r.layout.find(id(s, i)).is_some();
    assert!(!shown(&s, &r, "d") && !shown(&s, &r, "p"));
    let (d, p) = (id(&s, "d"), id(&s, "p"));
    assert_eq!(s.doc.show_dialog(d, true).len(), 1);
    s.doc.show_popover(p, None);
    s.restyle();
    let r = s.render(400.0, &FixedMeasurer);
    let hit = |r: &Rendering, x, y| cognet_engine::hit::hit_test(&r.layout, x, y).unwrap();
    // What is fixed inside comes with it.
    assert_eq!(hit(&r, 3.0, 5.0), id(&s, "in"));
    let at = boxed(&r, &s, "d").dims.border_box();
    assert_eq!(hit(&r, at.x + 5.0, at.y + 5.0), d);
    // The page is darker behind the dialog, and not to be reached.
    let dark = |i: &cognet_engine::DisplayItem| matches!(i.paint, Paint::Rect { color, .. } if color.a == 26);
    assert_eq!(r.display.fixed.iter().filter(|i| dark(i)).count(), 1);
    assert_eq!(s.doc.reachable(id(&s, "z")), d);
    assert_eq!(s.doc.close_dialog(d).len(), 1);
    assert_eq!(s.doc.reachable(id(&s, "z")), id(&s, "z"));
}
