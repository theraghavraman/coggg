//! GIF, WebP and SVG decoding, animation frames and data: URLs (Cognet 0.8).

use cognet_browser::images::decode;
use cognet_browser::{bundled, ImageLimits, Tab};
use cognet_engine::image::{ImageFormat, ImageStatus};
use url::Url;

#[test]
fn animated_gif_has_frames_and_transparency() {
    let img = decode(
        include_bytes!("../../../demo/img/spinner.gif"),
        &ImageLimits::default(),
    )
    .unwrap();
    assert_eq!(img.format, ImageFormat::Gif);
    assert_eq!((img.width, img.height), (64, 64));
    assert_eq!(img.frames.len(), 8);
    assert!(img.frames.iter().all(|f| f.delay_ms == 100));
    assert!(img.has_alpha);
    assert_eq!(img.loop_ms(), 800);
    // Frame selection follows the clock and loops.
    let (f0, next) = img.frame_at(0);
    assert_eq!(f0, &img.frames[0].pixels[..]);
    assert_eq!(next, Some(100));
    assert_eq!(img.frame_at(250).0, &img.frames[2].pixels[..]);
    assert_eq!(img.frame_at(850).0, &img.frames[0].pixels[..]);
    // Frames differ (the spinner turns).
    assert_ne!(img.frames[0].pixels, img.frames[1].pixels);
}

#[test]
fn webp_still_and_animated() {
    let still = decode(
        include_bytes!("../../../demo/img/landscape.webp"),
        &ImageLimits::default(),
    )
    .unwrap();
    assert_eq!(still.format, ImageFormat::WebP);
    assert_eq!((still.width, still.height), (240, 120));
    assert!(!still.is_animated());
    assert!(!still.has_alpha);
    let anim = decode(
        include_bytes!("../../../demo/img/slider.webp"),
        &ImageLimits::default(),
    )
    .unwrap();
    assert_eq!((anim.width, anim.height), (80, 40));
    assert_eq!(anim.frames.len(), 6);
    assert!(anim.has_alpha);
}

#[test]
fn svg_is_rasterized_at_2x() {
    let img = decode(
        include_bytes!("../../../demo/img/logo.svg"),
        &ImageLimits::default(),
    )
    .unwrap();
    assert_eq!(img.format, ImageFormat::Svg);
    assert_eq!(img.density, 2);
    assert_eq!((img.width, img.height), (320, 160));
    assert_eq!(img.css_size(), (160, 80));
    // The middle of the circle's ring is white; the corner is transparent.
    let px = |x: u32, y: u32| {
        let i = ((y * img.width + x) * 4) as usize;
        [
            img.pixels[i],
            img.pixels[i + 1],
            img.pixels[i + 2],
            img.pixels[i + 3],
        ]
    };
    assert_eq!(px(0, 0)[3], 0);
    assert_eq!(px(80 - 44, 80), [255, 255, 255, 255]);
    // Garbage that looks like SVG fails with a reason, not a panic.
    let e = decode(b"<svg><g></svg", &ImageLimits::default()).unwrap_err();
    assert!(e.contains("SVG"), "{e}");
}

#[test]
fn bundled_media_demo_loads_every_image() {
    let mut tab = Tab::new();
    tab.navigate(Url::parse(bundled::MEDIA_DEMO_URL).unwrap());
    let page = tab.page.as_ref().unwrap();
    let doc = &page.styled.doc;
    for id in [
        "gif",
        "webp",
        "webp-anim",
        "svg",
        "svg-big",
        "data-svg",
        "data-gif",
    ] {
        let n = doc.get_element_by_id(id).unwrap();
        let entry = page.images.get(n).unwrap();
        assert!(
            matches!(entry.status, ImageStatus::Loaded(_)),
            "{id}: {:?}",
            entry.status
        );
    }
    assert!(page
        .images
        .backgrounds
        .values()
        .all(|b| matches!(b.status, ImageStatus::Loaded(_))));
    // The larger SVG keeps its 2:1 shape at 320px.
    let fonts = cognet_engine::FontSet::new();
    let r = page.render(1000.0, &fonts);
    let big = doc.get_element_by_id("svg-big").unwrap();
    let info = r.layout.images.get(&big).unwrap();
    assert_eq!((info.width, info.height), (320.0, 160.0));
}
