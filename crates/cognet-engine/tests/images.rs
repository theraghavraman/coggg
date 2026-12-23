//! `<img>` sizing, placement, painting, hit testing and inspection. Images
//! are built in memory, so these tests need no decoder or network.
//! `FixedMeasurer` makes every character 0.5 × font-size wide (8px at 16px).

use cognet_engine::image::{ImageEntry, ImageFormat, ImageSet, ImageStatus, RgbaImage};
use cognet_engine::layout::ImageLayoutInfo;
use cognet_engine::{hit, FixedMeasurer, NodeId, Paint, Rendering, StyledDocument};
use std::sync::Arc;

const RESET: &str = "body { margin: 0 } p { margin: 0 } div { margin: 0 }";

fn rgba(w: u32, h: u32) -> Arc<RgbaImage> {
    Arc::new(RgbaImage {
        width: w,
        height: h,
        pixels: vec![200; (w * h * 4) as usize],
        format: ImageFormat::Png,
        encoded_bytes: 100,
        has_alpha: false,
        density: 1,
        frames: Vec::new(),
        live: None,
    })
}

fn id(s: &StyledDocument, i: &str) -> NodeId {
    s.doc.get_element_by_id(i).unwrap()
}

/// Give every `<img>` the same status.
fn images_for(s: &StyledDocument, status: ImageStatus) -> ImageSet {
    let mut set = ImageSet::default();
    for n in s.doc.find_all("img") {
        let src = s
            .doc
            .element(n)
            .and_then(|e| e.attr("src"))
            .unwrap_or("")
            .to_string();
        set.insert(
            n,
            ImageEntry {
                url: Some(format!("cognet://test/{src}")),
                src,
                status: status.clone(),
            },
        );
    }
    set
}

fn render_with(
    css: &str,
    body: &str,
    width: f32,
    status: ImageStatus,
) -> (StyledDocument, Rendering) {
    let s = StyledDocument::from_html(&format!("<style>{RESET} {css}</style>{body}"));
    let set = images_for(&s, status);
    let r = s.render_with_images(width, &FixedMeasurer, &set);
    (s, r)
}

fn loaded(w: u32, h: u32) -> ImageStatus {
    ImageStatus::Loaded(rgba(w, h))
}

fn info<'a>(r: &'a Rendering, s: &StyledDocument, i: &str) -> &'a ImageLayoutInfo {
    r.layout.images.get(&id(s, i)).expect("image info")
}

fn size(r: &Rendering, s: &StyledDocument, i: &str) -> (f32, f32) {
    let inf = info(r, s, i);
    (inf.width, inf.height)
}

#[test]
fn intrinsic_size_when_nothing_is_set() {
    let (s, r) = render_with("", "<img id=i src=a.png alt=A>", 800.0, loaded(120, 80));
    assert_eq!(size(&r, &s, "i"), (120.0, 80.0));
    let inf = info(&r, &s, "i");
    assert!(inf.width_source.contains("intrinsic width"));
    assert_eq!(inf.intrinsic, Some((120, 80)));
    assert!(inf.status.starts_with("loaded PNG, 120×80 px"));
}

#[test]
fn width_attribute_alone_keeps_the_aspect_ratio() {
    let (s, r) = render_with(
        "",
        "<img id=i src=a.png alt=A width=60>",
        800.0,
        loaded(120, 80),
    );
    assert_eq!(size(&r, &s, "i"), (60.0, 40.0));
    let inf = info(&r, &s, "i");
    assert!(inf.width_source.contains("HTML width attribute"));
    assert!(inf.height_source.contains("intrinsic aspect ratio 120:80"));
}

#[test]
fn css_height_alone_derives_the_width() {
    let (s, r) = render_with(
        "#i { height: 20px }",
        "<img id=i src=a.png alt=A>",
        800.0,
        loaded(120, 80),
    );
    assert_eq!(size(&r, &s, "i"), (30.0, 20.0));
    assert!(info(&r, &s, "i")
        .width_source
        .starts_with("auto: height 20px"));
}

#[test]
fn css_sizes_beat_the_html_attributes() {
    let (s, r) = render_with(
        "#i { width: 90px }",
        "<img id=i src=a.png alt=A width=300>",
        800.0,
        loaded(120, 80),
    );
    assert_eq!(size(&r, &s, "i"), (90.0, 60.0));
    let inf = info(&r, &s, "i");
    assert!(inf.width_source.contains("CSS width (90px)"));
    assert!(inf
        .steps
        .iter()
        .any(|l| l.contains("overrides the HTML width attribute")));

    // An author `height: auto` also beats height="…", so the ratio wins.
    let (s, r) = render_with(
        "#i { height: auto }",
        "<img id=i src=a.png alt=A width=60 height=200>",
        800.0,
        loaded(120, 80),
    );
    assert_eq!(size(&r, &s, "i"), (60.0, 40.0));
    assert!(info(&r, &s, "i")
        .steps
        .iter()
        .any(|l| l.contains("The CSS height (auto) overrides")));
}

#[test]
fn both_dimensions_stretch_the_image() {
    let (s, r) = render_with(
        "",
        "<img id=i src=a.png alt=A width=100 height=100>",
        800.0,
        loaded(120, 80),
    );
    assert_eq!(size(&r, &s, "i"), (100.0, 100.0));
    assert!(info(&r, &s, "i")
        .steps
        .iter()
        .any(|l| l.contains("without keeping its aspect ratio")));
}

#[test]
fn max_width_clamps_and_the_height_follows() {
    // Percent of the containing block.
    let css = "#box { width: 200px } #i { max-width: 100% }";
    let (s, r) = render_with(
        css,
        "<div id=box><img id=i src=a.png alt=A></div>",
        800.0,
        loaded(400, 100),
    );
    assert_eq!(size(&r, &s, "i"), (200.0, 50.0));
    let inf = info(&r, &s, "i");
    assert!(inf.width_source.contains("max-width 100% (200px)"));
    assert!(inf.width_source.contains("clamped from 400px"));
    assert!(inf.height_source.contains("clamped width 200px"));

    // A fixed max-width, and an image smaller than the limit is untouched.
    let (s, r) = render_with(
        "#i { max-width: 150px } #j { max-width: 150px }",
        "<img id=i src=a.png alt=A width=300><img id=j src=a.png alt=A width=100>",
        800.0,
        loaded(400, 100),
    );
    assert_eq!(size(&r, &s, "i"), (150.0, 37.5));
    assert_eq!(size(&r, &s, "j"), (100.0, 25.0));

    // A fixed height stays fixed when the width is clamped.
    let (s, r) = render_with(
        "#i { max-width: 100px; height: 40px }",
        "<img id=i src=a.png alt=A>",
        800.0,
        loaded(400, 100),
    );
    assert_eq!(size(&r, &s, "i"), (100.0, 40.0));
}

#[test]
fn block_image_box_matches_its_sizing_and_paints_once() {
    let (s, r) = render_with(
        "#i { display: block; width: 80px }",
        "<img id=i src=a.png alt=A>",
        800.0,
        loaded(160, 40),
    );
    let b = r.layout.find(id(&s, "i")).unwrap();
    assert_eq!((b.dims.content.width, b.dims.content.height), (80.0, 20.0));
    let paints: Vec<_> = r
        .display
        .items
        .iter()
        .filter_map(|it| match &it.paint {
            Paint::Image { rect, image } => Some((*rect, image.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(paints.len(), 1);
    assert_eq!(paints[0].0, b.dims.content);
    assert_eq!((paints[0].1.width, paints[0].1.height), (160, 40));
}

#[test]
fn inline_image_sits_on_the_baseline_and_grows_the_line() {
    let (s, r) = render_with(
        "",
        "<p id=p>ab <img id=i src=a.png alt=A width=40> cd</p>",
        800.0,
        loaded(10, 10),
    );
    let p = r.layout.find(id(&s, "p")).unwrap();
    assert_eq!(p.lines.len(), 1);
    let img = id(&s, "i");
    let frag = p.lines[0]
        .fragments
        .iter()
        .find(|f| f.owner == img && f.image_content.is_some())
        .expect("image fragment");
    assert_eq!((frag.rect.width, frag.rect.height), (40.0, 40.0));
    // "ab " is 3 chars at 8px.
    assert_eq!(frag.rect.x, 24.0);
    // The line is at least as tall as the image.
    assert!(p.dims.content.height >= 40.0);
    // Inline rects for the inspector are the image's box.
    assert_eq!(r.layout.inline_rects(img), vec![frag.rect]);
    assert!(r
        .display
        .items
        .iter()
        .any(|it| matches!(&it.paint, Paint::Image { rect, .. } if *rect == frag.rect)));
}

#[test]
fn inline_image_wraps_to_the_next_line() {
    // 100px wide: "aaaaaaaaaa" fills 80px, the 50px image goes below.
    let (s, r) = render_with(
        "",
        "<p id=p>aaaaaaaaaa <img id=i src=a.png alt=A width=50></p>",
        100.0,
        loaded(10, 10),
    );
    let p = r.layout.find(id(&s, "p")).unwrap();
    assert_eq!(p.lines.len(), 2);
    let img = id(&s, "i");
    assert!(p.lines[1]
        .fragments
        .iter()
        .any(|f| f.owner == img && f.image_content.is_some()));
}

#[test]
fn image_in_a_flex_card_is_clamped_to_the_card() {
    let css = "#row { display: flex; gap: 0 } .c { flex-grow: 1; flex-basis: 0px } .ph { display: block; max-width: 100%; height: auto }";
    let body = "<div id=row><div class=c id=a><img id=i class=ph src=p.jpg alt=P width=480 height=240></div><div class=c id=b>x</div></div>";
    let (s, r) = render_with(css, body, 400.0, loaded(480, 240));
    // Each card gets 200px; the photo is clamped to that and keeps 2:1.
    assert_eq!(size(&r, &s, "i"), (200.0, 100.0));
    let card = r.layout.find(id(&s, "a")).unwrap();
    assert_eq!(card.dims.content.width, 200.0);
    assert!(card.dims.content.height >= 100.0);
}

#[test]
fn failed_image_shows_alt_text_in_a_box() {
    let failed = ImageStatus::Failed("the server answered HTTP 404".into());
    let (s, r) = render_with(
        "",
        "<p><img id=i src=gone.png alt=Chart></p>",
        800.0,
        failed.clone(),
    );
    let inf = info(&r, &s, "i");
    assert!(!inf.loaded);
    assert_eq!(inf.fallback_text.as_deref(), Some("Chart"));
    assert_eq!(inf.failure.as_deref(), Some("the server answered HTTP 404"));
    // 5 chars × 8px + 8px padding.
    assert_eq!(inf.width, 48.0);
    assert!(r.display.items.iter().any(|it| matches!(
        &it.paint,
        Paint::ClippedText { text, .. } if text == "Chart"
    )));
    assert!(!r
        .display
        .items
        .iter()
        .any(|it| matches!(it.paint, Paint::Image { .. })));

    // The attributes still reserve the box.
    let (s, r) = render_with(
        "",
        "<img id=i src=gone.png alt=Chart width=120 height=30>",
        800.0,
        failed.clone(),
    );
    assert_eq!(size(&r, &s, "i"), (120.0, 30.0));

    // alt="" is decorative: nothing is shown.
    let (s, r) = render_with("", "<img id=i src=gone.png alt=\"\">", 800.0, failed);
    assert_eq!(size(&r, &s, "i"), (0.0, 0.0));
    assert!(info(&r, &s, "i").fallback_text.is_none());
}

#[test]
fn image_without_data_explains_why() {
    let s = StyledDocument::from_html("<img id=i src=a.png alt=A>");
    let r = s.render(800.0, &FixedMeasurer);
    let inf = info(&r, &s, "i");
    assert!(inf.status.starts_with("not loaded"));
    let pending = images_for(&s, ImageStatus::Pending);
    let r = s.render_with_images(800.0, &FixedMeasurer, &pending);
    assert_eq!(info(&r, &s, "i").status, "loading");
}

#[test]
fn hit_testing_finds_images_and_their_links() {
    let body = "<p>text <a id=l href=next.html><img id=i src=a.png alt=A width=40></a> more</p><img id=b style=\"display:block\" src=a.png alt=B width=100>";
    let (s, r) = render_with("", body, 800.0, loaded(10, 10));
    let img = id(&s, "i");
    let rect = r.layout.inline_rects(img)[0];
    let hit = hit::hit_test(&r.layout, rect.x + 20.0, rect.y + 20.0).unwrap();
    assert_eq!(hit, img);
    let (link, href) = hit::link_at(&s.doc, hit).unwrap();
    assert_eq!(link, id(&s, "l"));
    assert_eq!(href, "next.html");

    let block = id(&s, "b");
    let bb = r.layout.find(block).unwrap().dims.content;
    assert_eq!(
        hit::hit_test(&r.layout, bb.x + 50.0, bb.y + 50.0),
        Some(block)
    );
    // Just right of the block image is its parent, not the image.
    assert_ne!(
        hit::hit_test(&r.layout, bb.right() + 5.0, bb.y + 5.0),
        Some(block)
    );
}

#[test]
fn inspector_explains_image_sizing() {
    let css = "#box { width: 200px } #i { max-width: 100% }";
    let (s, r) = render_with(
        css,
        "<div id=box><img id=i src=a.png alt=A width=300></div>",
        800.0,
        loaded(400, 100),
    );
    let e = s.explain(&r, id(&s, "i")).unwrap();
    let img = e.image.as_ref().expect("image section");
    assert_eq!((img.width, img.height), (200.0, 50.0));
    let text = e.to_text();
    for want in [
        "image: Resolved source: cognet://test/a.png",
        "image: Status: loaded PNG, 400×100 px",
        "image: Intrinsic size: 400×100 px",
        "image: HTML attributes: width \"300\", height none",
        "image: Rendered content size: 200px × 50px",
        "image: Width from: max-width 100% (200px), clamped from 300px",
    ] {
        assert!(text.contains(want), "missing {want:?} in\n{text}");
    }
}

#[test]
fn resize_reuses_the_same_pixels() {
    let s = StyledDocument::from_html(&format!(
        "<style>{RESET} #i {{ max-width: 100% }}</style><img id=i src=a.png alt=A>"
    ));
    let set = images_for(&s, loaded(500, 100));
    let narrow = s.render_with_images(300.0, &FixedMeasurer, &set);
    let wide = s.render_with_images(800.0, &FixedMeasurer, &set);
    let px = |r: &Rendering| {
        r.display
            .items
            .iter()
            .find_map(|it| match &it.paint {
                Paint::Image { rect, image } => Some((*rect, image.clone())),
                _ => None,
            })
            .unwrap()
    };
    let (rn, an) = px(&narrow);
    let (rw, aw) = px(&wide);
    assert_eq!(rn.width, 300.0);
    assert_eq!(rw.width, 500.0);
    assert!(
        Arc::ptr_eq(&an, &aw),
        "decoded pixels are shared, not re-decoded"
    );
}

#[test]
fn min_and_max_sizes_keep_the_ratio() {
    // A 400 x 200 picture.
    for (css, want) in [
        ("max-height:100px", (200.0, 100.0)),
        ("max-height:100px;max-width:100px", (100.0, 50.0)),
        ("min-width:600px", (600.0, 300.0)),
        ("min-height:300px", (600.0, 300.0)),
        ("width:300px;max-height:100px", (300.0, 100.0)),
        ("height:300px;max-height:100px", (200.0, 100.0)),
        ("width:100px;min-height:80px", (100.0, 80.0)),
        ("max-height:50%", (400.0, 200.0)),
    ] {
        let (s, r) = render_with(
            &format!("img {{ {css} }}"),
            "<img id=i src=a.png>",
            1000.0,
            loaded(400, 200),
        );
        let (w, h) = size(&r, &s, "i");
        assert!(
            (w - want.0).abs() < 0.5 && (h - want.1).abs() < 0.5,
            "{css}: {w} x {h}"
        );
    }
}
