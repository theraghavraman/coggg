//! The bundled demo, served from `cognet://demo/`. Everything needed to check
//! rendering, link navigation, redirects and the inspector works offline.

use crate::net::{NavError, Step};
use url::Url;

pub const DEMO_URL: &str = "cognet://demo/index.html";
pub const RESPONSIVE_DEMO_URL: &str = "cognet://demo/responsive.html";
pub const IMAGES_DEMO_URL: &str = "cognet://demo/images.html";
pub const READING_DEMO_URL: &str = "cognet://demo/reading.html";
pub const FIND_DEMO_URL: &str = "cognet://demo/find.html";
pub const SELECT_DEMO_URL: &str = "cognet://demo/select.html";
pub const TABLES_DEMO_URL: &str = "cognet://demo/tables.html";
pub const LAYOUT_DEMO_URL: &str = "cognet://demo/layout.html";
pub const FLEXBOX_DEMO_URL: &str = "cognet://demo/flexbox.html";
pub const MEDIA_DEMO_URL: &str = "cognet://demo/media.html";

const FILES: &[(&str, &str, &str)] = &[
    (
        "/index.html",
        "text/html",
        include_str!("../../../demo/index.html"),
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
        "/img/cognet-icon.png",
        "image/png",
        include_bytes!("../../../demo/img/cognet-icon.png"),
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

pub(crate) fn get(url: &Url) -> Result<Step, NavError> {
    if url.host_str() != Some("demo") {
        return Err(NavError::NotFound(url.to_string()));
    }
    let path = if url.path().is_empty() {
        "/"
    } else {
        url.path()
    };
    if let Some((_, loc)) = REDIRECTS.iter().find(|(p, _)| *p == path) {
        return Ok(Step::Redirect(loc.to_string()));
    }
    match FILES.iter().find(|(p, _, _)| *p == path) {
        Some((_, ct, body)) => Ok(Step::ok(ct, body.as_bytes())),
        None => match BINARY.iter().find(|(p, _, _)| *p == path) {
            Some((_, ct, body)) => Ok(Step::ok(ct, body)),
            None => Err(NavError::NotFound(url.to_string())),
        },
    }
}

/// Paths of all bundled files, for tests.
pub fn files() -> impl Iterator<Item = &'static str> {
    FILES.iter().map(|(p, _, _)| *p)
}

/// Paths of bundled binary files, for tests.
pub fn binary_files() -> impl Iterator<Item = &'static str> {
    BINARY.iter().map(|(p, _, _)| *p)
}
