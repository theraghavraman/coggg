//! Find in page over the layout tree. `FixedMeasurer` makes every character
//! 0.5 × font-size wide (8px at 16px), so match rectangles are exact.

use cognet_engine::find::find_text;
use cognet_engine::image::{ImageEntry, ImageFormat, ImageSet, ImageStatus, RgbaImage};
use cognet_engine::{FixedMeasurer, Rendering, StyledDocument};
use std::sync::Arc;

const RESET: &str = "body { margin: 0 } p { margin: 0 }";

fn render(body: &str, width: f32) -> (StyledDocument, Rendering) {
    let s = StyledDocument::from_html(&format!("<style>{RESET}</style>{body}"));
    let r = s.render(width, &FixedMeasurer);
    (s, r)
}

#[test]
fn finds_case_insensitive_matches_in_document_order() {
    let (s, r) = render(
        "<p id=a>Lantern and lantern</p><p id=b>no match</p><p id=c>LANTERN</p>",
        800.0,
    );
    let m = find_text(&r.layout, &FixedMeasurer, "lantern");
    assert_eq!(m.len(), 3);
    let a = s.doc.get_element_by_id("a").unwrap();
    let c = s.doc.get_element_by_id("c").unwrap();
    assert_eq!(m[0].node, a);
    assert_eq!(m[1].node, a);
    assert_eq!(m[2].node, c);
    // "Lantern" starts at x 0, the second one after "Lantern and " (12 chars).
    assert_eq!(m[0].rects[0].x, 0.0);
    assert_eq!(m[0].rects[0].width, 56.0);
    assert_eq!(m[1].rects[0].x, 96.0);
    assert!(m[2].rects[0].y > m[0].rects[0].y);
    assert!(find_text(&r.layout, &FixedMeasurer, "").is_empty());
    assert!(find_text(&r.layout, &FixedMeasurer, "   ").is_empty());
    assert!(find_text(&r.layout, &FixedMeasurer, "lanterns").is_empty());
}

#[test]
fn matches_run_across_formatting_and_line_wraps() {
    // "harbour " in <em>, "lantern" in <strong>: one match, two pieces.
    let (_, r) = render(
        "<p>the <em>harbour</em> <strong>lantern</strong> shines</p>",
        800.0,
    );
    let m = find_text(&r.layout, &FixedMeasurer, "harbour lantern");
    assert_eq!(m.len(), 1);
    assert!(m[0].rects.len() >= 2);
    assert_eq!(m[0].bounds().x, 32.0); // after "the "
    assert_eq!(m[0].bounds().width, 15.0 * 8.0);

    // At 80px only 10 chars fit per line, so "old harbour" wraps.
    let (_, r) = render("<p>the old harbour</p>", 80.0);
    let m = find_text(&r.layout, &FixedMeasurer, "old harbour");
    assert_eq!(m.len(), 1);
    assert_eq!(m[0].rects.len(), 2);
    assert!(
        m[0].rects[1].y > m[0].rects[0].y,
        "second piece on the next line"
    );
    // Extra spaces in the query match one space.
    assert_eq!(
        find_text(&r.layout, &FixedMeasurer, "old   harbour").len(),
        1
    );
}

#[test]
fn hidden_text_is_not_found() {
    let (_, r) = render(
        "<p>visible lamp</p><p style=\"display:none\">hidden lamp</p><p style=\"position:absolute;width:1px;height:1px\">screen reader lamp</p>",
        800.0,
    );
    assert_eq!(find_text(&r.layout, &FixedMeasurer, "lamp").len(), 1);
}

#[test]
fn results_follow_a_new_layout() {
    let s = StyledDocument::from_html(&format!(
        "<style>{RESET}</style><p>aaaa bbbb cccc dddd target</p>"
    ));
    let wide = s.render(800.0, &FixedMeasurer);
    let narrow = s.render(80.0, &FixedMeasurer);
    let mw = find_text(&wide.layout, &FixedMeasurer, "target");
    let mn = find_text(&narrow.layout, &FixedMeasurer, "target");
    assert_eq!(mw[0].rects[0].x, 20.0 * 8.0);
    assert_eq!(mn[0].rects[0].x, 0.0);
    assert!(
        mn[0].rects[0].y > mw[0].rects[0].y,
        "wrapped to a later line"
    );

    // An image that loads without a reserved size pushes the text down.
    let s = StyledDocument::from_html(&format!(
        "<style>{RESET}</style><p><img src=p.png alt=P></p><p>target</p>"
    ));
    let img = s.doc.find_first("img").unwrap();
    let mut set = ImageSet::default();
    set.insert(
        img,
        ImageEntry {
            src: "p.png".into(),
            url: Some("cognet://t/p.png".into()),
            status: ImageStatus::Pending,
        },
    );
    let before = s.render_with_images(800.0, &FixedMeasurer, &set);
    set.entries.get_mut(&img).unwrap().status = ImageStatus::Loaded(Arc::new(RgbaImage {
        width: 100,
        height: 300,
        pixels: vec![0; 100 * 300 * 4],
        format: ImageFormat::Png,
        encoded_bytes: 10,
        has_alpha: false,
        density: 1,
        frames: Vec::new(),
        live: None,
    }));
    let after = s.render_with_images(800.0, &FixedMeasurer, &set);
    let y0 = find_text(&before.layout, &FixedMeasurer, "target")[0].rects[0].y;
    let y1 = find_text(&after.layout, &FixedMeasurer, "target")[0].rects[0].y;
    assert!(y1 >= y0 + 250.0, "{y0} → {y1}");
}

#[test]
fn bundled_find_demo_has_the_documented_matches() {
    // The demo page's text, laid out without its images: 8 visible
    // "lantern"s (the hidden note is skipped).
    let html = include_str!("../../../demo/find.html");
    let s = StyledDocument::from_html(html);
    let r = s.render(900.0, &FixedMeasurer);
    let m = find_text(&r.layout, &FixedMeasurer, "lantern");
    assert_eq!(m.len(), 8);
    let hidden = s.doc.get_element_by_id("hidden").unwrap();
    assert!(m.iter().all(|x| x.node != hidden));
}
