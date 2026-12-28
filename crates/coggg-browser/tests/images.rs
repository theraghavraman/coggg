//! Image loading: URL resolution, fetching through the normal fetch and
//! redirect policy, decoding, limits and fallbacks. A tiny HTTP server on
//! 127.0.0.1 stands in for the network, so nothing here needs the internet.

use coggg_browser::images::{decode, plan_images, resolve_src, ImageLimits, ImageLoader};
use coggg_browser::{bundled, load_images_sync, load_page, page_from_html, Fetcher, Tab};
use coggg_engine::image::{ImageFormat, ImageStatus};
use coggg_engine::{FixedMeasurer, Paint};
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;
use url::Url;

static PIC_HITS: AtomicUsize = AtomicUsize::new(0);

fn png_bytes(w: u32, h: u32, alpha: u8) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut wr = enc.write_header().unwrap();
        let data: Vec<u8> = (0..w * h).flat_map(|_| [10, 120, 230, alpha]).collect();
        wr.write_image_data(&data).unwrap();
    }
    out
}

/// A PNG whose header claims `w`×`h` but has no pixel data.
fn png_header_only(w: u32, h: u32) -> Vec<u8> {
    let mut v = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = b"IHDR".to_vec();
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    v.extend_from_slice(&13u32.to_be_bytes());
    v.extend_from_slice(&ihdr);
    v.extend_from_slice(&crc32(&ihdr).to_be_bytes());
    v
}

fn crc32(data: &[u8]) -> u32 {
    let mut c = 0xFFFF_FFFFu32;
    for &b in data {
        c ^= b as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 {
                0xEDB8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
        }
    }
    !c
}

fn respond(mut stream: TcpStream) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut first = String::new();
    if reader.read_line(&mut first).is_err() {
        return;
    }
    loop {
        let mut l = String::new();
        if reader.read_line(&mut l).is_err() || l.trim().is_empty() {
            break;
        }
    }
    let path = first.split_whitespace().nth(1).unwrap_or("/").to_string();
    let (status, extra, ct, body): (&str, String, &str, Vec<u8>) = match path.as_str() {
        "/gallery/page.html" => (
            "200 OK",
            String::new(),
            "text/html",
            br#"<!DOCTYPE html><title>Gallery</title>
<img id=rel src="pic.png" alt="Relative">
<img id=up src="../img/old.png" alt="Redirected">
<img id=abs src="/missing.png" alt="Missing">
<img id=again src="pic.png" alt="Same file again">
<img id=text src="notes.txt" alt="Not an image">
<img id=big src="big.png" alt="Too many pixels">"#
                .to_vec(),
        ),
        "/gallery/pic.png" => {
            PIC_HITS.fetch_add(1, Ordering::SeqCst);
            ("200 OK", String::new(), "image/png", png_bytes(8, 4, 255))
        }
        "/img/old.png" => (
            "302 Found",
            "Location: /img/new.png\r\n".into(),
            "text/plain",
            Vec::new(),
        ),
        "/img/new.png" => ("200 OK", String::new(), "image/png", png_bytes(6, 3, 128)),
        "/gallery/notes.txt" => ("200 OK", String::new(), "text/plain", b"hello".to_vec()),
        "/gallery/big.png" => (
            "200 OK",
            String::new(),
            "image/png",
            png_header_only(20000, 20000),
        ),
        "/other.png" => ("200 OK", String::new(), "image/png", png_bytes(8, 4, 255)),
        "/blob.png" => ("200 OK", String::new(), "image/png", vec![0u8; 50_000]),
        _ => (
            "404 Not Found",
            String::new(),
            "text/plain",
            b"nope".to_vec(),
        ),
    };
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {ct}\r\nContent-Length: {}\r\n{extra}Connection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    let _ = stream.write_all(&body);
}

fn server() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    thread::spawn(move || {
        for s in listener.incoming().flatten() {
            thread::spawn(move || respond(s));
        }
    });
    format!("http://127.0.0.1:{port}")
}

fn status_of<'a>(page: &'a coggg_browser::Page, id: &str) -> &'a ImageStatus {
    let n = page.styled.doc.get_element_by_id(id).unwrap();
    &page.images.get(n).unwrap().status
}

fn url_of(page: &coggg_browser::Page, id: &str) -> Option<String> {
    let n = page.styled.doc.get_element_by_id(id).unwrap();
    page.images.get(n).unwrap().url.clone()
}

#[test]
fn src_resolves_against_the_page_and_base_href() {
    let u = Url::parse("https://example.test/docs/guide/page.html").unwrap();
    let p = page_from_html(&u, "<img id=a src=pic.png>", None);
    assert_eq!(
        resolve_src(&p, "pic.png").unwrap().as_str(),
        "https://example.test/docs/guide/pic.png"
    );
    assert_eq!(
        resolve_src(&p, "../img/x.jpg").unwrap().as_str(),
        "https://example.test/docs/img/x.jpg"
    );
    assert_eq!(
        resolve_src(&p, "/root.png").unwrap().as_str(),
        "https://example.test/root.png"
    );
    assert_eq!(
        resolve_src(&p, "//cdn.example.test/a.png")
            .unwrap()
            .as_str(),
        "https://cdn.example.test/a.png"
    );
    // data: URLs are images written into the page (CoGgg 0.8).
    assert_eq!(
        resolve_src(&p, "data:image/png;base64,AAAA")
            .unwrap()
            .scheme(),
        "data"
    );
    assert!(resolve_src(&p, "javascript:alert(1)").is_err());

    // <base href> changes resolution, exactly as for links.
    let p = page_from_html(
        &u,
        "<base href=\"https://static.example.test/assets/\"><img id=a src=pic.png><img id=b><img id=c src=\"data:x\">",
        None,
    );
    let (set, requests) = plan_images(&p);
    // The data: URL is loaded too (and fails to decode later).
    assert_eq!(requests.len(), 2);
    assert_eq!(
        requests[0].url.as_str(),
        "https://static.example.test/assets/pic.png"
    );
    let b = p.styled.doc.get_element_by_id("b").unwrap();
    assert!(matches!(&set.get(b).unwrap().status, ImageStatus::Failed(w) if w.contains("no src")));
    let c = p.styled.doc.get_element_by_id("c").unwrap();
    assert_eq!(set.get(c).unwrap().status, ImageStatus::Pending);
    let a = p.styled.doc.get_element_by_id("a").unwrap();
    assert_eq!(set.get(a).unwrap().status, ImageStatus::Pending);
}

#[test]
fn pictures_are_planned_at_the_width_of_the_page() {
    let u = Url::parse("https://example.test/").unwrap();
    let html = "<style>#a{background:url(wide.png)}
        @media (max-width: 900px) { #a{background:url(narrow.png)} }</style><div id=a>x</div>";
    let p = page_from_html(&u, html, None);
    let asked = |p: &coggg_browser::Page| plan_images(p).1[0].url.path().to_string();
    assert_eq!(asked(&p), "/wide.png");
    let shown = p.styled.render(800.0, &FixedMeasurer);
    assert_eq!(asked(&p), "/narrow.png");
    // Nothing has changed, so the styles are still those that are shown.
    assert!(Arc::ptr_eq(&shown.styles, &p.styled.styles_now()));
}

#[test]
fn http_images_load_follow_redirects_and_fail_readably() {
    let base = server();
    let fetcher = Fetcher::new();
    let mut page = load_page(
        &fetcher,
        &Url::parse(&format!("{base}/gallery/page.html")).unwrap(),
    );
    // Planned but not yet loaded: load_page never blocks on images.
    assert_eq!(*status_of(&page, "rel"), ImageStatus::Pending);
    assert_eq!(page.image_requests.len(), 6);
    load_images_sync(&fetcher, &mut page);

    assert_eq!(
        url_of(&page, "rel").unwrap(),
        format!("{base}/gallery/pic.png")
    );
    match status_of(&page, "rel") {
        ImageStatus::Loaded(img) => {
            assert_eq!((img.width, img.height), (8, 4));
            assert_eq!(img.format, ImageFormat::Png);
            assert!(!img.has_alpha);
        }
        other => panic!("{other:?}"),
    }
    // ../img/old.png resolves to /img/old.png, which redirects.
    assert_eq!(url_of(&page, "up").unwrap(), format!("{base}/img/old.png"));
    match status_of(&page, "up") {
        ImageStatus::Loaded(img) => {
            assert_eq!((img.width, img.height), (6, 3));
            assert!(img.has_alpha, "alpha 128 is kept");
            assert_eq!(img.pixels[3], 128);
        }
        other => panic!("{other:?}"),
    }
    assert!(
        matches!(status_of(&page, "abs"), ImageStatus::Failed(w) if w.contains("404")),
        "{:?}",
        status_of(&page, "abs")
    );
    assert!(
        matches!(status_of(&page, "text"), ImageStatus::Failed(w) if w.contains("not an image CoGgg can decode")),
        "{:?}",
        status_of(&page, "text")
    );
    assert!(
        matches!(status_of(&page, "big"), ImageStatus::Failed(w) if w.contains("20000×20000")),
        "{:?}",
        status_of(&page, "big")
    );
    // The same URL used twice is fetched once and shares its pixels.
    assert_eq!(PIC_HITS.load(Ordering::SeqCst), 1);
    match (status_of(&page, "rel"), status_of(&page, "again")) {
        (ImageStatus::Loaded(a), ImageStatus::Loaded(b)) => assert!(Arc::ptr_eq(a, b)),
        other => panic!("{other:?}"),
    }

    // Failures still lay out with their alt text, and the inspector says why.
    let fonts = FixedMeasurer;
    let r = page.render(800.0, &fonts);
    let abs = page.styled.doc.get_element_by_id("abs").unwrap();
    let e = page.styled.explain(&r, abs).unwrap();
    let text = e.to_text();
    assert!(
        text.contains("image: Status: failed: the server answered HTTP 404"),
        "{text}"
    );
    assert!(
        text.contains("Showing the alt text instead: \"Missing\""),
        "{text}"
    );
}

#[test]
fn malformed_and_oversized_images_fall_back() {
    let limits = ImageLimits::default();
    // PNG signature, then garbage.
    let mut corrupt = b"\x89PNG\r\n\x1a\n".to_vec();
    corrupt.extend_from_slice(b"definitely not chunks");
    let e = decode(&corrupt, &limits).unwrap_err();
    assert!(e.contains("damaged"), "{e}");
    // A truncated PNG: valid header, no image data.
    let e = decode(&png_header_only(4, 4), &limits).unwrap_err();
    assert!(e.contains("PNG"), "{e}");
    // A truncated JPEG.
    let e = decode(&[0xFF, 0xD8, 0xFF, 0xE0, 0, 16], &limits).unwrap_err();
    assert!(e.contains("JPEG"), "{e}");
    // Oversized: rejected from the header, before any pixel memory.
    let e = decode(&png_header_only(9000, 10), &limits).unwrap_err();
    assert!(e.contains("up to 8192 px on a side"), "{e}");
    let e = decode(&png_header_only(5000, 5000), &limits).unwrap_err();
    assert!(e.contains("pixels per image"), "{e}");
    // A truncated GIF.
    let e = decode(b"GIF89a....", &limits).unwrap_err();
    assert!(e.contains("GIF"), "{e}");
    // Not an image at all.
    let e = decode(b"hello, world", &limits).unwrap_err();
    assert!(e.contains("not an image CoGgg can decode"), "{e}");

    // The bundled demo's broken images use these same paths.
    let mut tab = Tab::new();
    tab.navigate(Url::parse(bundled::IMAGES_DEMO_URL).unwrap());
    let page = tab.page.as_ref().unwrap();
    for (id, want) in [
        ("missing", "could not be fetched"),
        ("corrupt", "damaged"),
        ("huge", "30000×30000"),
    ] {
        match status_of(page, id) {
            ImageStatus::Failed(w) => assert!(w.contains(want), "{id}: {w}"),
            other => panic!("{id}: {other:?}"),
        }
    }
}

#[test]
fn byte_count_and_page_budgets_are_enforced() {
    let base = server();
    let blob = Url::parse(&format!("{base}/blob.png")).unwrap();
    let pic = Url::parse(&format!("{base}/img/new.png")).unwrap();

    // Per-image byte cap: the 50 KB response is cut off.
    let mut loader = ImageLoader::new(
        Fetcher::new(),
        ImageLimits {
            max_bytes: 10_000,
            ..ImageLimits::default()
        },
    );
    assert!(matches!(loader.load(&blob), ImageStatus::Failed(w) if w.contains("larger than 9 KB")),);

    // Per-page image count.
    let mut loader = ImageLoader::new(
        Fetcher::new(),
        ImageLimits {
            max_images: 1,
            ..ImageLimits::default()
        },
    );
    assert!(matches!(loader.load(&pic), ImageStatus::Loaded(_)));
    assert!(
        matches!(loader.load(&blob), ImageStatus::Failed(w) if w.contains("more than 1 images")),
    );

    // Per-page decoded pixel budget.
    let mut loader = ImageLoader::new(
        Fetcher::new(),
        ImageLimits {
            max_total_pixels: 20,
            ..ImageLimits::default()
        },
    );
    assert!(matches!(loader.load(&pic), ImageStatus::Loaded(_))); // 18 px
    let pic2 = Url::parse(&format!("{base}/other.png")).unwrap();
    assert!(
        matches!(loader.load(&pic2), ImageStatus::Failed(w) if w.contains("decoded-image budget")),
    );
}

#[test]
fn bundled_image_demo_loads_and_is_linked_from_the_start_page() {
    let mut tab = Tab::new();
    tab.navigate(Url::parse(bundled::DEMO_URL).unwrap());
    let page = tab.page.as_ref().unwrap();
    let link = page
        .styled
        .doc
        .find_all("a")
        .into_iter()
        .find(|&a| page.styled.doc.text_content(a) == "Images")
        .expect("start page links the image demo");
    assert_eq!(
        page.link_target(link).unwrap().unwrap().as_str(),
        bundled::IMAGES_DEMO_URL
    );
    tab.follow_link(link).unwrap();
    let page = tab.page.as_ref().unwrap();
    assert_eq!(page.url.as_str(), bundled::IMAGES_DEMO_URL);
    for id in [
        "inline-icon",
        "photo-a",
        "photo-b",
        "photo-c",
        "badge",
        "overlay",
    ] {
        assert!(
            matches!(status_of(page, id), ImageStatus::Loaded(_)),
            "{id}: {:?}",
            status_of(page, id)
        );
    }
    match status_of(page, "photo-a") {
        ImageStatus::Loaded(img) => {
            assert_eq!(img.format, ImageFormat::Jpeg);
            assert_eq!((img.width, img.height), (480, 240));
        }
        _ => unreachable!(),
    }
    // badge-latest.png redirects to guide-badge.png inside the bundle.
    assert_eq!(
        url_of(page, "badge").unwrap(),
        "coggg://demo/img/badge-latest.png"
    );
    match status_of(page, "badge") {
        ImageStatus::Loaded(img) => assert_eq!((img.width, img.height), (320, 96)),
        _ => unreachable!(),
    }
    match status_of(page, "overlay") {
        ImageStatus::Loaded(img) => assert!(img.has_alpha),
        _ => unreachable!(),
    }
}

#[test]
fn demo_photos_follow_the_breakpoint_with_the_same_pixels() {
    let mut tab = Tab::new();
    tab.navigate(Url::parse(bundled::IMAGES_DEMO_URL).unwrap());
    let page = tab.page.as_ref().unwrap();
    let fonts = coggg_engine::FontSet::new();
    let photo = page.styled.doc.get_element_by_id("photo-b").unwrap();
    let card_a = page.styled.doc.get_element_by_id("photo-card-a").unwrap();
    let card_b = page.styled.doc.get_element_by_id("photo-card-b").unwrap();
    let mut seen = Vec::new();
    for w in [600.0, 719.0, 720.0, 900.0] {
        let r = page.render(w, &fonts);
        let info = r.layout.images.get(&photo).unwrap();
        let a = r.layout.find(card_a).unwrap().dims.content;
        let b = r.layout.find(card_b).unwrap().dims.content;
        let row = (a.y - b.y).abs() < 0.5;
        assert_eq!(row, w >= 720.0, "row layout at {w}px");
        // The photo is clamped to its card and keeps 2:1.
        assert!(
            info.width <= b.width + 0.01,
            "{w}: {} > {}",
            info.width,
            b.width
        );
        assert!((info.width / info.height - 2.0).abs() < 0.01);
        if b.width < 480.0 {
            assert!(
                info.width_source.contains("max-width 100%"),
                "{}",
                info.width_source
            );
            assert!((info.width - b.width).abs() < 0.01);
        } else {
            // Wide enough: the 480px attribute applies unclamped.
            assert_eq!(info.width, 480.0);
        }
        let arc = r
            .display
            .items
            .iter()
            .find_map(|it| match &it.paint {
                Paint::Image { image, .. } if it.node == Some(photo) => Some(image.clone()),
                _ => None,
            })
            .expect("photo painted");
        seen.push((info.width, arc));
    }
    // Narrow (stacked) photos are much wider than the row's photos.
    assert!(seen[0].0 > seen[3].0 + 100.0);
    for (_, a) in &seen[1..] {
        assert!(Arc::ptr_eq(&seen[0].1, a), "resize reuses decoded pixels");
    }
}
