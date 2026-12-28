//! 2.1: inline `<svg>` drawings, `data:` backgrounds, and images loading
//! side by side. Everything is local; nothing here needs the internet.

use coggg_browser::images::{plan_images, ImageLimits, ImageLoader};
use coggg_browser::{load_images_sync, page_from_html, Fetcher, Page};
use coggg_engine::image::{ImageStatus, RgbaImage};
use coggg_engine::{FixedMeasurer, NodeId};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use url::Url;

fn page(html: &str) -> Page {
    let u = Url::parse("https://example.test/a/page.html").unwrap();
    let mut p = page_from_html(&u, html, None);
    p.images = plan_images(&p).0;
    p
}

fn node(p: &Page, id: &str) -> NodeId {
    p.styled.doc.get_element_by_id(id).unwrap()
}

fn drawing(p: &Page, id: &str) -> Arc<RgbaImage> {
    match &p.images.get(node(p, id)).expect("planned").status {
        ImageStatus::Loaded(i) => i.clone(),
        s => panic!("#{id}: {s:?}"),
    }
}

/// The colour in the middle of a drawing.
fn middle(i: &RgbaImage) -> [u8; 4] {
    let at = ((i.height / 2 * i.width + i.width / 2) * 4) as usize;
    i.pixels[at..at + 4].try_into().unwrap()
}

const SQUARE: &str = "<path d='M0 0h10v10H0z'/>";

#[test]
fn colours_come_from_the_pages_css() {
    let p = page(&format!(
        "<style>:root {{ --ink: #0000ff }} #a {{ color: #ff0000; fill: currentColor }}
         #b path {{ fill: #00ff00 }}</style>
         <svg id=a viewBox='0 0 10 10' width=10 height=10>{SQUARE}</svg>
         <svg id=b viewBox='0 0 10 10' width=10 height=10>{SQUARE}</svg>
         <svg id=c viewBox='0 0 10 10' width=10 height=10 fill='var(--ink)'>{SQUARE}</svg>
         <svg id=d viewBox='0 0 10 10' width=10 height=10>{SQUARE}</svg>"
    ));
    assert_eq!(middle(&drawing(&p, "a")), [255, 0, 0, 255]);
    assert_eq!(middle(&drawing(&p, "b")), [0, 255, 0, 255]);
    assert_eq!(middle(&drawing(&p, "c")), [0, 0, 255, 255]);
    assert_eq!(middle(&drawing(&p, "d")), [0, 0, 0, 255]);
}

#[test]
fn stroke_width_comes_from_css_too() {
    let line = "<path d='M0 5h10' stroke='#ff0000'/>";
    let p = page(&format!(
        "<style>#a {{ stroke-width: 6 }} #b path {{ stroke-width: 6px }}</style>
         <svg id=a viewBox='0 0 10 10' width=10 height=10>{line}</svg>
         <svg id=b viewBox='0 0 10 10' width=10 height=10>{line}</svg>
         <svg id=c viewBox='0 0 10 10' width=10 height=10>{line}</svg>"
    ));
    // Three units above the middle, inside a line six units thick.
    let near_top = |i: Arc<RgbaImage>| {
        let y = (i.height as f32 * 0.28) as u32;
        i.pixels[((y * i.width + i.width / 2) * 4 + 3) as usize]
    };
    assert_eq!(near_top(drawing(&p, "a")), 255);
    assert_eq!(near_top(drawing(&p, "b")), 255);
    assert_eq!(near_top(drawing(&p, "c")), 0);
}

#[test]
fn a_symbol_from_another_drawing_is_found() {
    let p = page(&format!(
        "<svg style='display:none'><symbol id=star viewBox='0 0 10 10'>{SQUARE}</symbol></svg>
         <svg id=u width=20 height=20 fill='#ff0000'><use href='#star'/></svg>
         <svg id=x width=20 height=20 fill='#ff0000'><use xlink:href='#star'></use></svg>"
    ));
    assert_eq!(middle(&drawing(&p, "u")), [255, 0, 0, 255]);
    assert_eq!(middle(&drawing(&p, "x")), [255, 0, 0, 255]);
}

#[test]
fn css_and_attributes_size_the_box() {
    let p = page(&format!(
        "<style>#b {{ width: 40px }} #c {{ height: 1em; font-size: 24px }}</style>
         <svg id=a width=16 height=12 viewBox='0 0 10 10'>{SQUARE}</svg>
         <svg id=b viewBox='0 0 20 10'>{SQUARE}</svg>
         <svg id=c viewBox='0 0 20 10'>{SQUARE}</svg>"
    ));
    let r = p
        .styled
        .render_with_images(600.0, &FixedMeasurer, &p.images);
    let size = |i: &str| {
        let info = &r.layout.images[&node(&p, i)];
        (info.width, info.height)
    };
    assert_eq!(size("a"), (16.0, 12.0));
    assert_eq!(size("b"), (40.0, 20.0));
    assert_eq!(size("c"), (48.0, 24.0));
}

#[test]
fn same_drawing_is_rasterized_once() {
    let p = page(&format!(
        "<svg id=a width=10 height=10>{SQUARE}</svg><svg id=b width=10 height=10>{SQUARE}</svg>"
    ));
    assert!(Arc::ptr_eq(&drawing(&p, "a"), &drawing(&p, "b")));
}

#[test]
fn drawings_never_open_files_or_run_anything() {
    let dir = std::env::temp_dir().join(format!("coggg-svg-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let red = dir.join("red.svg");
    std::fs::write(
        &red,
        "<svg xmlns='http://www.w3.org/2000/svg' width='10' height='10'><rect width='10' height='10' fill='red'/></svg>",
    )
    .unwrap();
    let path = red.display();
    let body = format!(
        "<image width='10' height='10' href='{path}'/><image width='10' height='10' xlink:href='file://{path}'/>
         <script>alert(1)</script><foreignObject><p>hi</p></foreignObject>"
    );
    // In the page, and as an SVG file of its own.
    let p = page(&format!("<svg id=a width=10 height=10>{body}</svg>"));
    if let Some(e) = p.images.get(node(&p, "a")) {
        if let ImageStatus::Loaded(i) = &e.status {
            assert_eq!(middle(i)[3], 0, "nothing is drawn");
        }
    }
    let file = format!(
        "<svg xmlns='http://www.w3.org/2000/svg' xmlns:xlink='http://www.w3.org/1999/xlink' width='10' height='10'><image width='10' height='10' href='{path}'/></svg>"
    );
    if let Ok(i) = coggg_browser::images::decode(file.as_bytes(), &ImageLimits::default()) {
        assert_eq!(middle(&i)[3], 0, "no local file is opened");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn odd_drawings_are_harmless() {
    let deep = "<g>".repeat(3000);
    let selfref = "<symbol id=l><use href='#l'/></symbol><use href='#l'/>";
    for inner in [
        deep.as_str(),
        selfref,
        "",
        "<path d='M'/>",
        "<a b=\"<&>\"/>",
    ] {
        let p = page(&format!(
            "<svg id=a width=10 height=10>{inner}</svg><p id=p>x"
        ));
        p.styled
            .render_with_images(600.0, &FixedMeasurer, &p.images);
    }
    // A size no screen has.
    page(&format!(
        "<svg id=a width=99999999 height=99999999>{SQUARE}</svg>"
    ));
}

#[test]
fn a_large_drawing_has_the_pixels_that_the_window_shows() {
    let mut p = page(&format!(
        "<svg id=small viewBox='0 0 10 10' width=20 height=20>{SQUARE}</svg>
         <svg id=large viewBox='0 0 10 10' width=400 height=300>{SQUARE}</svg>
         <div style='transform: scale(2)'><svg id=grown viewBox='0 0 10 10' width=400 height=300>{SQUARE}</svg></div>"
    ));
    let wide = |p: &Page| ["small", "large", "grown"].map(|i| drawing(p, i).width);
    p.render_to_show(1000.0, &FixedMeasurer);
    assert_eq!(wide(&p), [40, 400, 800]);
    // On a screen with two pixels for each it is drawn again, once.
    p.view.ratio = 2.0;
    let r = p.render(1000.0, &FixedMeasurer);
    assert!(!p.fits(&r));
    assert!(p.fits(&r));
    assert_eq!(wide(&p), [40, 800, 800]);
}

#[test]
fn backgrounds_are_those_for_the_width_of_the_window() {
    let p = page(
        "<style>#a { background: url(small.png) } @media (min-width: 1300px) { #a { background: url(large.png) } }</style><div id=a>x</div>",
    );
    let planned = |p: &Page| plan_images(p).0.backgrounds[&node(p, "a")].src.clone();
    assert_eq!(planned(&p), "small.png");
    p.render(1400.0, &FixedMeasurer);
    assert_eq!(planned(&p), "large.png");
}

#[test]
fn data_backgrounds_load() {
    let mut p = page(
        "<style>#a { width: 10px; height: 10px; background-color: red;
         mask-image: url(\"data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='10' height='10'%3E%3Crect width='10' height='10'/%3E%3C/svg%3E\") }</style><div id=a></div>",
    );
    load_images_sync(&Fetcher::new(), &mut p);
    let e = &p.images.backgrounds[&node(&p, "a")];
    assert!(matches!(e.status, ImageStatus::Loaded(_)), "{:?}", e.status);
}

/// A server that answers after `delay`, and the most requests it had open
/// at once.
fn slow_server(delay: Duration) -> (String, Arc<AtomicUsize>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    let most = Arc::new(AtomicUsize::new(0));
    let (open, seen) = (Arc::new(AtomicUsize::new(0)), most.clone());
    std::thread::spawn(move || {
        for mut s in l.incoming().flatten() {
            let (open, seen) = (open.clone(), seen.clone());
            std::thread::spawn(move || {
                let mut r = BufReader::new(s.try_clone().unwrap());
                let mut line = String::new();
                while r.read_line(&mut line).is_ok_and(|n| n > 2) {
                    line.clear();
                }
                seen.fetch_max(open.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
                std::thread::sleep(delay);
                open.fetch_sub(1, Ordering::SeqCst);
                let body = "<svg xmlns='http://www.w3.org/2000/svg' width='10' height='10'/>";
                let _ = write!(
                    s,
                    "HTTP/1.1 200 OK\r\nContent-Type: image/svg+xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            });
        }
    });
    (base, most)
}

#[test]
fn images_load_side_by_side_within_the_budget() {
    let (base, most) = slow_server(Duration::from_millis(250));
    let urls: Vec<Url> = (0..12)
        .map(|i| Url::parse(&format!("{base}/{i}.svg")).unwrap())
        .collect();
    let limits = ImageLimits {
        max_images: 10,
        ..Default::default()
    };
    let mut loader = ImageLoader::new(Fetcher::new(), limits);
    let (mut loaded, mut failed) = (0, 0);
    loader.load_all(&urls, &|| true, &mut |_, s| match s {
        ImageStatus::Loaded(_) => loaded += 1,
        _ => failed += 1,
    });
    assert_eq!((loaded, failed), (10, 2), "the page's limit still holds");
    let most = most.load(Ordering::SeqCst);
    assert!((2..=6).contains(&most), "{most} at once");
    // Already loaded: answered without asking the server again.
    let mut again = 0;
    loader.load_all(&urls[..1], &|| false, &mut |_, _| again += 1);
    assert_eq!(again, 1);
}

#[test]
fn leaving_the_page_stops_the_queue() {
    let (base, _) = slow_server(Duration::from_millis(50));
    let urls: Vec<Url> = (0..40)
        .map(|i| Url::parse(&format!("{base}/{i}.svg")).unwrap())
        .collect();
    let mut loader = ImageLoader::new(Fetcher::new(), ImageLimits::default());
    let asked = AtomicUsize::new(0);
    let mut done = 0;
    loader.load_all(
        &urls,
        &|| asked.fetch_add(1, Ordering::SeqCst) < 6,
        &mut |_, _| done += 1,
    );
    assert_eq!(done, 6);
}
