//! Fonts and imported style sheets of a page (2.3): which files to ask for,
//! and unpacking WOFF and WOFF2.

use crate::net::{FetchOptions, Fetcher, NavError};
use crate::Page;
use coggg_engine::css::{self, Stylesheet};
use coggg_engine::webfont::{FontData, FontWanted};
use std::sync::Arc;
use std::time::{Duration, Instant};
use url::Url;

/// Largest font file, packed and unpacked.
pub const MAX_FONT_BYTES: u64 = 10 * 1024 * 1024;
const MAX_UNPACKED: usize = 48 * 1024 * 1024;

/// A font file to fetch for a page.
#[derive(Clone, Debug)]
pub struct FontRequest {
    pub wanted: FontWanted,
    pub url: Url,
}

impl Page {
    /// The font files the page's text needs that haven't been asked for.
    pub fn font_requests(&mut self) -> Vec<FontRequest> {
        let mut out = Vec::new();
        // An address that can't be used makes way for the rule's next one.
        for _ in 0..8 {
            let wanted = self.styled.fonts_wanted();
            if wanted.is_empty() {
                break;
            }
            for w in wanted {
                let base = match &w.sheet {
                    Some(s) => Url::parse(s).ok(),
                    None => Some(self.base_url()),
                };
                let url = base.and_then(|b| b.join(&w.src).ok()).filter(|u| {
                    matches!(
                        u.scheme(),
                        "http"
                            | "https"
                            | "file"
                            | "coggg"
                            | "data"
                            | "blob"
                            | crate::extensions::SCHEME
                    )
                });
                match url {
                    Some(url) => out.push(FontRequest { wanted: w, url }),
                    None => self.styled.font_arrived(&w, None),
                }
            }
        }
        out
    }

    /// Put a font file to use, or note why it can't be.
    pub fn set_font(&mut self, request: &FontRequest, font: Result<Arc<FontData>, String>) {
        let address = match request.url.scheme() {
            "data" => "in the style sheet".to_string(),
            _ => crate::redact(&request.url),
        };
        self.sheet_log.push(match &font {
            Ok(_) => format!("Loaded font {address}"),
            Err(e) => format!("Could not use font {address}: {e}"),
        });
        self.styled.font_arrived(&request.wanted, font.ok());
    }
}

/// Fetch and unpack one font file.
pub fn load_font(
    fetcher: &Fetcher,
    page: &Url,
    url: &Url,
    reload: bool,
) -> Result<Arc<FontData>, String> {
    let opts = FetchOptions {
        first_party: Some(page.clone()),
        reload,
        destination: "font",
        ..Default::default()
    };
    let f = fetcher
        .fetch_bytes_with(url, MAX_FONT_BYTES, &opts)
        .map_err(|e| e.to_string())?;
    if f.status >= 400 {
        return Err(NavError::Http(f.status).to_string());
    }
    // Font files are intricate, and these come from anywhere.
    crate::crash::guard("reading a font", None, || {
        unpack(f.bytes).and_then(FontData::parse)
    })
    .unwrap_or_else(|_| Err("the font is damaged".into()))
    .map(Arc::new)
}

/// The TrueType or OpenType file inside a WOFF or WOFF2 file, or the file
/// itself.
pub fn unpack(bytes: Vec<u8>) -> Result<Vec<u8>, String> {
    let damaged = |_| "the font is damaged".to_string();
    let out = match bytes.get(..4) {
        Some(b"wOF2") => wuff::decompress_woff2(&bytes).map_err(damaged)?,
        Some(b"wOFF") => {
            if woff_size(&bytes).is_none_or(|n| n > MAX_UNPACKED) {
                return Err("the font is damaged or too large".into());
            }
            wuff::decompress_woff1(&bytes).map_err(damaged)?
        }
        Some([0, 1, 0, 0] | b"OTTO" | b"true") => bytes,
        _ => return Err("not a font CoGgg can read".into()),
    };
    if out.len() > MAX_UNPACKED {
        return Err("the font is too large".into());
    }
    Ok(out)
}

/// How large the tables of a WOFF file say they are.
fn woff_size(b: &[u8]) -> Option<usize> {
    let tables = u16::from_be_bytes(b.get(12..14)?.try_into().ok()?) as usize;
    (0..tables).try_fold(0usize, |sum, i| {
        let at = 44 + i * 20 + 12;
        let n = u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?);
        sum.checked_add(n as usize)
    })
}

/// Fetch the fonts of `page` now.
pub fn load_fonts_sync(fetcher: &Fetcher, page: &mut Page) {
    loop {
        let requests = page.font_requests();
        if requests.is_empty() {
            return;
        }
        for r in requests {
            let font = load_font(fetcher, &page.url, &r.url, false);
            page.set_font(&r, font);
        }
    }
}

/// Most `@import`ed sheets loaded for a page, and how deep they can go.
const MAX_IMPORTS: usize = 40;
const MAX_IMPORT_DEPTH: usize = 5;

/// Fetch the sheets that `sheets` import, and the ones those import, until
/// `deadline`.
pub(crate) fn load_imports(
    fetcher: &Fetcher,
    sheets: &mut [Stylesheet],
    base: &Url,
    opts: &FetchOptions,
    deadline: Instant,
    log: &mut Vec<String>,
) {
    let mut left = MAX_IMPORTS;
    let mut open: Vec<&mut Stylesheet> = sheets.iter_mut().collect();
    for _ in 0..MAX_IMPORT_DEPTH {
        let mut jobs = Vec::new();
        for s in &open {
            let from = s.url.as_deref().and_then(|u| Url::parse(u).ok());
            let from = from.unwrap_or_else(|| base.clone());
            for i in &s.imports {
                let url = from.join(&i.url).ok().filter(|u| *u != from);
                if url.is_some() && left > 0 {
                    left -= 1;
                    jobs.push(url);
                } else {
                    jobs.push(None);
                }
            }
        }
        if jobs.iter().all(Option::is_none) {
            return;
        }
        let wait = deadline.saturating_duration_since(Instant::now());
        let subs = jobs
            .iter()
            .flatten()
            .cloned()
            .map(|u| crate::Sub::Sheet(u, None, Default::default()));
        let (mut results, _) = crate::early::fetch(
            fetcher,
            subs.collect(),
            opts,
            wait.max(Duration::from_millis(1)),
        );
        let mut results = results.iter_mut();
        let mut jobs = jobs.into_iter();
        let mut next = Vec::new();
        for s in open {
            for import in std::mem::take(&mut s.imports) {
                let Some(Some(url)) = jobs.next() else {
                    continue;
                };
                match results.next().and_then(Option::take) {
                    Some((Ok(text), _)) => {
                        log.push(format!("Loaded style sheet {url}"));
                        let label = url.path_segments().and_then(|mut p| p.next_back());
                        let label = label.filter(|l| !l.is_empty()).unwrap_or(url.as_str());
                        let origin = css::Origin::Author;
                        let sheet = css::parse_stylesheet(&text, origin, label, Some(url.as_str()));
                        s.add_import(&import, sheet);
                    }
                    Some((Err(e), _)) => log.push(format!("Could not load style sheet {url}: {e}")),
                    None => log.push(format!("Style sheet {url} was still loading")),
                }
            }
            next.extend(s.imported.iter_mut());
        }
        open = next;
    }
}
