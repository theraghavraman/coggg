//! The bundled demo, served from `coggg://demo/`. Everything needed to check
//! rendering, link navigation, redirects and the inspector works offline.

use crate::net::{NavError, PostData, Step};
use url::Url;

pub const DEMO_URL: &str = "coggg://demo/index.html";
pub const RESPONSIVE_DEMO_URL: &str = "coggg://demo/responsive.html";
pub const IMAGES_DEMO_URL: &str = "coggg://demo/images.html";
pub const READING_DEMO_URL: &str = "coggg://demo/reading.html";
pub const FIND_DEMO_URL: &str = "coggg://demo/find.html";
pub const SELECT_DEMO_URL: &str = "coggg://demo/select.html";
pub const TABLES_DEMO_URL: &str = "coggg://demo/tables.html";
pub const LAYOUT_DEMO_URL: &str = "coggg://demo/layout.html";
pub const FLEXBOX_DEMO_URL: &str = "coggg://demo/flexbox.html";
pub const MEDIA_DEMO_URL: &str = "coggg://demo/media.html";
pub const FORMS_DEMO_URL: &str = "coggg://demo/forms.html";
pub const MODERN_DEMO_URL: &str = "coggg://demo/modern.html";
pub const EFFECTS_DEMO_URL: &str = "coggg://demo/effects.html";
pub const ICONS_DEMO_URL: &str = "coggg://demo/icons.html";
pub const SCRIPT_DEMO_URL: &str = "coggg://demo/script.html";

const FILES: &[(&str, &str, &str)] = &[
    (
        "/index.html",
        "text/html",
        include_str!("../../../demo/index.html"),
    ),
    (
        "/icons.html",
        "text/html",
        include_str!("../../../demo/icons.html"),
    ),
    (
        "/modern.html",
        "text/html",
        include_str!("../../../demo/modern.html"),
    ),
    (
        "/data.json",
        "application/json",
        include_str!("../../../demo/data.json"),
    ),
    (
        "/script.html",
        "text/html",
        include_str!("../../../demo/script.html"),
    ),
    (
        "/effects.html",
        "text/html",
        include_str!("../../../demo/effects.html"),
    ),
    (
        "/forms.html",
        "text/html",
        include_str!("../../../demo/forms.html"),
    ),
    (
        "/style.css",
        "text/css",
        include_str!("../../../demo/style.css"),
    ),
    (
        "/responsive.html",
        "text/html",
        include_str!("../../../demo/responsive.html"),
    ),
    (
        "/images.html",
        "text/html",
        include_str!("../../../demo/images.html"),
    ),
    (
        "/reading.html",
        "text/html",
        include_str!("../../../demo/reading.html"),
    ),
    (
        "/select.html",
        "text/html",
        include_str!("../../../demo/select.html"),
    ),
    (
        "/layout.html",
        "text/html",
        include_str!("../../../demo/layout.html"),
    ),
    (
        "/flexbox.html",
        "text/html",
        include_str!("../../../demo/flexbox.html"),
    ),
    (
        "/media.html",
        "text/html",
        include_str!("../../../demo/media.html"),
    ),
    (
        "/call.html",
        "text/html",
        include_str!("../../../demo/call.html"),
    ),
    (
        "/tables.html",
        "text/html",
        include_str!("../../../demo/tables.html"),
    ),
    (
        "/find.html",
        "text/html",
        include_str!("../../../demo/find.html"),
    ),
    (
        "/malformed.html",
        "text/html",
        include_str!("../../../demo/malformed.html"),
    ),
    (
        "/guide/about.html",
        "text/html",
        include_str!("../../../demo/guide/about.html"),
    ),
    (
        "/guide/next.html",
        "text/html",
        include_str!("../../../demo/guide/next.html"),
    ),
];

/// Bundled binary files (the image demo's pictures).
const BINARY: &[(&str, &str, &[u8])] = &[
    (
        "/img/coggg-icon.png",
        "image/png",
        include_bytes!("../../../demo/img/coggg-icon.png"),
    ),
    (
        "/img/card-photo.jpg",
        "image/jpeg",
        include_bytes!("../../../demo/img/card-photo.jpg"),
    ),
    (
        "/img/guide-badge.png",
        "image/png",
        include_bytes!("../../../demo/img/guide-badge.png"),
    ),
    (
        "/img/overlay.png",
        "image/png",
        include_bytes!("../../../demo/img/overlay.png"),
    ),
    (
        "/img/corrupt.png",
        "image/png",
        include_bytes!("../../../demo/img/corrupt.png"),
    ),
    (
        "/img/logo.svg",
        "image/svg+xml",
        include_bytes!("../../../demo/img/logo.svg"),
    ),
    (
        "/img/spinner.gif",
        "image/gif",
        include_bytes!("../../../demo/img/spinner.gif"),
    ),
    (
        "/img/landscape.webp",
        "image/webp",
        include_bytes!("../../../demo/img/landscape.webp"),
    ),
    (
        "/img/slider.webp",
        "image/webp",
        include_bytes!("../../../demo/img/slider.webp"),
    ),
    (
        "/img/huge.png",
        "image/png",
        include_bytes!("../../../demo/img/huge.png"),
    ),
];

/// Bundled redirects: path → relative Location, like a server's 301.
const REDIRECTS: &[(&str, &str)] = &[
    ("/old-guide", "guide/about.html"),
    ("/", "index.html"),
    ("/img/badge-latest.png", "guide-badge.png"),
];

pub(crate) fn get(url: &Url, post: Option<&PostData>) -> Result<Step, NavError> {
    if url.host_str() != Some("demo") {
        return Err(NavError::NotFound(url.to_string()));
    }
    let path = if url.path().is_empty() {
        "/"
    } else {
        url.path()
    };
    if path == "/echo" {
        return Ok(Step::ok("text/html", echo_page(url, post).as_bytes()));
    }
    if let Some((_, loc)) = REDIRECTS.iter().find(|(p, _)| *p == path) {
        return Ok(Step::Redirect(loc.to_string(), 301, None));
    }
    match FILES.iter().find(|(p, _, _)| *p == path) {
        Some((_, ct, body)) => Ok(Step::ok(ct, body.as_bytes())),
        None => match BINARY.iter().find(|(p, _, _)| *p == path) {
            Some((_, ct, body)) => Ok(Step::ok(ct, body)),
            None => Err(NavError::NotFound(url.to_string())),
        },
    }
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// `coggg://demo/echo`: shows what a form sent, so the forms demo works
/// offline.
fn echo_page(url: &Url, post: Option<&PostData>) -> String {
    let (method, pairs): (&str, Vec<(String, String)>) = match post {
        Some(p) => (
            "POST",
            url::form_urlencoded::parse(&p.body)
                .map(|(k, v)| (k.into_owned(), v.into_owned()))
                .collect(),
        ),
        None => (
            "GET",
            url.query_pairs()
                .map(|(k, v)| (k.into_owned(), v.into_owned()))
                .collect(),
        ),
    };
    let rows: String = pairs
        .iter()
        .map(|(k, v)| format!("<tr><th>{}</th><td>{}</td></tr>", esc(k), esc(v)))
        .collect();
    let body = if pairs.is_empty() {
        "<p>The form sent no fields.</p>".to_string()
    } else {
        format!("<table id=\"sent\">{rows}</table>")
    };
    let raw = match post {
        Some(p) => format!(
            "<p>Body ({}): <code>{}</code></p>",
            esc(&p.content_type),
            esc(&String::from_utf8_lossy(&p.body))
        ),
        None => format!(
            "<p>Query: <code>{}</code></p>",
            esc(url.query().unwrap_or(""))
        ),
    };
    format!(
        r#"<!DOCTYPE html><html><head><title>Form received ({method})</title><link rel="stylesheet" href="style.css">
<style>table {{ border-collapse: collapse; }} th, td {{ border: 1px solid #cbd5e1; padding: 6px 10px; text-align: left; }} th {{ background-color: #f1f5f9; }}</style></head>
<body><header class="masthead"><h1>Form received</h1><p class="tagline">CoGgg sent this form with <b id="method">{method}</b>.</p>
<nav class="links"><a href="forms.html">Back to the forms demo</a></nav></header>
<main class="page"><section class="card">{body}{raw}</section></main></body></html>"#
    )
}

/// Paths of all bundled files, for tests.
pub fn files() -> impl Iterator<Item = &'static str> {
    FILES.iter().map(|(p, _, _)| *p)
}

/// Paths of bundled binary files, for tests.
pub fn binary_files() -> impl Iterator<Item = &'static str> {
    BINARY.iter().map(|(p, _, _)| *p)
}
