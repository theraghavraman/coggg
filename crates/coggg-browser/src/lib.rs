//! # CoGgg browser core
//!
//! Everything a tab needs that isn't drawing: fetching pages and their
//! style sheets ([`net`]), the bundled demo ([`bundled`]), turning a response
//! into a styled [`Page`], and session history ([`History`], [`Navigation`]).
//! The desktop shell drives exactly these types; [`Tab`] wraps them
//! synchronously for tests and headless use.

mod avif;
pub mod broker;
pub mod bundled;
pub mod csp;
pub mod extensions;
pub mod hsts;
pub mod place;
pub use place::Place;
pub mod cache;
pub mod caches;
pub mod calls;
pub mod charset;
pub mod clients;
pub mod cookies;
pub mod crash;
pub mod databases;
pub mod downloads;
pub mod early;
pub mod fonts;
pub mod framed;
pub mod http;
pub mod images;
pub mod import;
mod inline_svg;
pub mod looks;
pub mod net;
pub mod packed;
pub mod passkeys;
pub mod profile;
pub mod referrer;
pub mod safety;
pub mod scriptnet;
pub mod seal;
pub mod settings;
pub mod sitedata;
pub mod sitefiles;
pub mod socket;
pub mod submit;
mod svg_text;
pub mod trackers;
pub mod updates;
pub mod uploads;
pub mod wire;

use coggg_engine::css::Stylesheet;
use coggg_engine::dom::Inline;
use coggg_engine::style::{sheet_sources, style_element_sheet, SheetSource};
use coggg_engine::{css, html, NodeId, StyledDocument};
pub use fonts::{load_font, load_fonts_sync, FontRequest};
pub use images::{load_images_sync, ImageLimits, ImageLoader, ImageRequest};
pub use net::{parse_address, FetchOptions, Fetcher, NavError, PostData};
use url::Url;

/// A loaded page: the final URL after redirects, and the styled document.
#[derive(Clone, Debug)]
pub struct Page {
    /// The document changed since `styled`'s styles were worked out; true if
    /// its style sheets may have too.
    pub restyle_due: Option<bool>,
    /// Final URL (after redirects). For an error page, the URL that failed.
    pub url: Url,
    /// What it goes by when that isn't its own address: `about:srcdoc` and
    /// `about:blank` in a frame, which belong to the page around them.
    pub alias: Option<&'static str>,
    /// What its relative links go by then, unless it has a `<base>`.
    pub base: Option<Url>,
    pub requested: Url,
    pub redirects: Vec<Url>,
    pub status: Option<u16>,
    pub title: String,
    pub styled: StyledDocument,
    /// Set when this is CoGgg's own error page.
    pub error: Option<NavError>,
    /// What happened to each linked style sheet.
    pub sheet_log: Vec<String>,
    /// The page's `<img>` elements: resolved URL and load status. Kept with
    /// the page so a resize reuses the decoded pixels.
    pub images: coggg_engine::image::ImageSet,
    /// The window its pictures were chosen for (3.9).
    pub view: coggg_engine::choice::View,
    /// Images still to fetch and decode (taken by whoever loads them).
    pub image_requests: Vec<ImageRequest>,
    /// What the page is written in; its forms are sent in the same.
    pub encoding: &'static charset::Encoding,
    /// The forms as the page first had them, for reset buttons.
    pub form_defaults: coggg_engine::forms::FormDefaults,
    /// Set when this load saved a file to the downloads folder; the page is
    /// then CoGgg's "Downloaded" page.
    pub download: Option<downloads::DownloadInfo>,
    /// The page's classic scripts in document order (2.0), external ones
    /// already fetched. The shell runs them once the page is shown.
    pub scripts: Vec<PageScriptSource>,
    /// Its JavaScript modules, whose files are fetched as they are needed,
    /// and its import map (2.3).
    pub modules: Vec<PageModule>,
    pub import_map: Option<String>,
    /// Where the time went while loading (2.0.1; `coggg --timing`).
    pub timing: LoadTiming,
    /// Set when the page is shown without style sheets or scripts that
    /// were still loading after [`SUBRESOURCE_WAIT`] (2.0.1).
    pub pending_note: Option<String>,
    /// What the page is to service workers (3.3).
    pub client: Option<std::sync::Arc<clients::Client>>,
    /// What its server lets others know of it (`Referrer-Policy`), and what
    /// that server was told of where the user came from.
    pub policy: referrer::Policy,
    pub referrer: String,
    /// What the page may load and run (3.9), and the word by which its
    /// scripts are known, which the ones they bring have from them.
    pub csp: Option<std::sync::Arc<csp::Csp>>,
    pub nonce: String,
}

/// How long a page waits for its style sheets and scripts before it is
/// shown without the ones still loading (2.0.1). 2.0.0 fetched them one
/// after another and waited up to 30 seconds for each.
pub const SUBRESOURCE_WAIT: std::time::Duration = std::time::Duration::from_secs(8);
/// Style sheets and scripts fetched at the same time for one page.
/// (A server that doesn't speak HTTP/2 gets no more than six at once.)
pub const PARALLEL_FETCHES: usize = 24;

/// Timings of one page load, for `--timing`. Addresses are kept without
/// their query, fragment or user name, and no cookies or headers are kept.
#[derive(Clone, Debug, Default)]
pub struct LoadTiming {
    /// The page request, redirects included.
    pub document: Option<std::time::Duration>,
    pub redirects: usize,
    pub document_bytes: usize,
    /// Each linked style sheet and script, in document order.
    pub resources: Vec<ResourceTiming>,
    /// Time spent waiting for style sheets and scripts (fetched together).
    pub resources_wall: std::time::Duration,
    pub parse: std::time::Duration,
    /// The cascade (style) at the default width.
    pub style: std::time::Duration,
}

#[derive(Clone, Debug)]
pub struct ResourceTiming {
    /// "style sheet" or "script".
    pub kind: &'static str,
    /// Address without query, fragment or credentials.
    pub address: String,
    /// `None` when it was still loading when the page was shown.
    pub time: Option<std::time::Duration>,
    pub outcome: String,
}

impl LoadTiming {
    /// A plain-text report, one stage per line.
    pub fn report(&self) -> String {
        let ms = |d: std::time::Duration| format!("{:.0} ms", d.as_secs_f64() * 1000.0);
        let mut out = String::new();
        if let Some(d) = self.document {
            out.push_str(&format!(
                "page request: {} ({} redirect(s), {} KB)\n",
                ms(d),
                self.redirects,
                self.document_bytes.div_ceil(1024)
            ));
        }
        out.push_str(&format!("parse: {}\n", ms(self.parse)));
        if !self.resources.is_empty() {
            out.push_str(&format!(
                "style sheets and scripts: {} waited for {} file(s), up to {} at a time\n",
                ms(self.resources_wall),
                self.resources.len(),
                PARALLEL_FETCHES
            ));
            for r in &self.resources {
                let t = r.time.map_or("still loading".to_string(), ms);
                out.push_str(&format!(
                    "  {} {}: {} ({})\n",
                    r.kind, r.address, t, r.outcome
                ));
            }
        }
        out.push_str(&format!("style: {}\n", ms(self.style)));
        out
    }
}

/// An address for logs and timings: no query, fragment, user name or
/// password.
pub fn redact(url: &Url) -> String {
    let mut u = url.clone();
    u.set_query(None);
    u.set_fragment(None);
    let _ = u.set_username("");
    let _ = u.set_password(None);
    u.to_string()
}

/// One `<script>` of a page.
#[derive(Clone, Debug, PartialEq)]
pub struct PageScriptSource {
    /// Its `<script>` element.
    pub node: NodeId,
    pub url: Option<String>,
    pub text: String,
}

/// Most scripts, and most script text, CoGgg loads for one page.
pub const MAX_PAGE_SCRIPTS: usize = 256;
pub const MAX_PAGE_SCRIPT_BYTES: usize = 64 * 1024 * 1024;

/// Classic scripts only: no modules, JSON or templates.
pub fn runnable_script_type(t: Option<&str>) -> bool {
    match t.map(|t| t.trim().to_ascii_lowercase()) {
        None => true,
        Some(t) => matches!(
            t.as_str(),
            "" | "text/javascript"
                | "application/javascript"
                | "text/ecmascript"
                | "application/ecmascript"
                | "application/x-javascript"
                | "text/jscript"
        ),
    }
}

/// Where `<meta http-equiv="refresh">` sends the page, and after how long.
/// No address (or an empty one) means the page itself.
pub fn meta_refresh(doc: &coggg_engine::Document) -> Option<(std::time::Duration, Option<String>)> {
    let content = doc.find_shown("meta").into_iter().find_map(|n| {
        let el = doc.element(n)?;
        let refresh = el.tag == "meta"
            && el
                .attr("http-equiv")
                .is_some_and(|v| v.trim().eq_ignore_ascii_case("refresh"));
        refresh.then(|| el.attr("content").map(str::to_string))?
    })?;
    parse_refresh(&content)
}

/// `5`, `0; url=/next`, `0;URL='next.html'`, `0, next.html`.
fn parse_refresh(content: &str) -> Option<(std::time::Duration, Option<String>)> {
    let s = content.trim();
    let digits = s.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 && !s.starts_with('.') {
        return None;
    }
    let seconds: u64 = if digits == 0 {
        0
    } else {
        s[..digits].parse().ok()?
    };
    let rest = s[digits..].trim_start_matches(|c: char| c.is_ascii_digit() || c == '.');
    if !rest.is_empty() && !rest.starts_with(|c: char| c == ';' || c == ',' || c.is_whitespace()) {
        return None;
    }
    let mut rest = rest.trim_start();
    if let Some(r) = rest.strip_prefix([';', ',']) {
        rest = r.trim_start();
    }
    if rest.get(..3).is_some_and(|p| p.eq_ignore_ascii_case("url")) {
        if let Some(r) = rest[3..].trim_start().strip_prefix('=') {
            rest = r.trim_start();
        }
    }
    let url = match rest.chars().next() {
        Some(q @ ('"' | '\'')) => rest[1..].split(q).next().unwrap_or(""),
        _ => rest,
    };
    let url = url.trim();
    Some((
        std::time::Duration::from_secs(seconds.min(86_400)),
        (!url.is_empty()).then(|| url.to_string()),
    ))
}

/// A `<script type="module">` of a page.
#[derive(Clone, Debug)]
pub struct PageModule {
    pub node: NodeId,
    /// Its file, or its text when it has none.
    pub src: Option<Url>,
    pub text: String,
}

/// Why something of the page isn't used, for its log.
fn refusal(what: &str, url: Option<&Url>) -> String {
    let whose = url.map_or("written into the page".to_string(), redact);
    format!("Refused a {what} ({whose}): the site's security policy (CSP) doesn't allow it")
}

/// An address without what follows its `#`.
pub fn before_hash(url: &Url) -> String {
    url[..url::Position::AfterQuery].to_string()
}

/// Do to a page that has just been read what its policies say: its styles
/// in attributes go, and a `<base>` that leads elsewhere.
fn apply_policy(
    doc: &mut coggg_engine::Document,
    csp: &std::sync::Arc<csp::Csp>,
    url: &Url,
    log: &mut Vec<String>,
) {
    doc.guard = Some(csp.clone());
    let mut gone = 0;
    for n in doc.live_nodes() {
        let Some(e) = doc.element(n) else { continue };
        if let Some(style) = e.attr("style") {
            if !csp.allows_inline(csp::Kind::StyleAttribute, "", style) {
                gone += 1;
                doc.remove_attr(n, "style");
            }
        }
        let e = doc.element(n).filter(|e| e.tag == "base");
        let to = e.and_then(|e| url.join(e.attr("href")?.trim()).ok());
        if to.is_some_and(|u| !csp.allows(csp::Kind::BaseUri, &u, false, &Default::default())) {
            log.push(refusal("base address", None));
            doc.remove_attr(n, "href");
        }
    }
    if gone > 0 {
        log.push(format!(
            "{} · {gone} in all",
            refusal("style attribute", None)
        ));
    }
}

/// The page's modules in order, each marked as taken, and its import map.
fn plan_modules(
    doc: &mut coggg_engine::Document,
    base: &Url,
    csp: Option<&csp::Csp>,
    log: &mut Vec<String>,
) -> (Vec<PageModule>, Option<String>) {
    let (mut out, mut map) = (Vec::new(), None);
    for n in doc.find_shown("script") {
        let Some(el) = doc.element(n).filter(|e| e.tag == "script") else {
            continue;
        };
        let kind = el.attr("type").unwrap_or("").trim().to_ascii_lowercase();
        if kind == "importmap" && map.is_none() {
            let text = doc.text_content(n);
            map = Some(text).filter(|t| doc.may_use(Inline::Script, n, t));
        }
        if kind != "module" {
            continue;
        }
        let src = el.attr("src").map(str::trim).filter(|s| !s.is_empty());
        let src = match src.map(|s| base.join(s)) {
            Some(Ok(u)) => Some(u),
            Some(Err(_)) => {
                log.push("Skipped a module with an invalid address".into());
                continue;
            }
            None => None,
        };
        let text = match src {
            Some(_) => String::new(),
            None => doc.text_content(n),
        };
        let own = csp::Own::of(doc, n);
        let may = match &src {
            Some(u) => csp.is_none_or(|c| c.allows(csp::Kind::Script, u, false, &own)),
            None => doc.may_use(Inline::Script, n, &text),
        };
        if !may {
            log.push(refusal("module", src.as_ref()));
            continue;
        }
        out.push(PageModule { node: n, src, text });
    }
    out.truncate(MAX_PAGE_SCRIPTS);
    for m in &out {
        doc.scripts_run.insert(m.node);
    }
    (out, map)
}

/// A page's script before its file is fetched.
struct PlannedScript {
    node: NodeId,
    /// The file to fetch; without one, `text` is the script.
    src: Option<Url>,
    text: String,
    /// `defer`: runs after the others.
    last: bool,
}

/// Collect a document's scripts in order, marking each as taken. Nothing
/// is fetched here. With `fetch` false (scripts turned off) none are
/// collected at all.
fn plan_scripts(
    doc: &mut coggg_engine::Document,
    base: &Url,
    fetch: bool,
    log: &mut Vec<String>,
) -> Vec<PlannedScript> {
    let mut found = Vec::new();
    for n in doc.find_shown("script") {
        let Some(el) = doc.element(n) else { continue };
        // `nomodule` ones are for browsers without modules.
        if el.tag != "script"
            || !runnable_script_type(el.attr("type"))
            || el.attr("nomodule").is_some()
        {
            continue;
        }
        let src = el
            .attr("src")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        found.push((n, src));
    }
    if !fetch {
        if !found.is_empty() {
            log.push(format!(
                "Scripts are turned off: {} script(s) not loaded",
                found.len()
            ));
        }
        return Vec::new();
    }
    let mut out = Vec::new();
    for (n, src) in found {
        doc.scripts_run.insert(n);
        if out.len() >= MAX_PAGE_SCRIPTS {
            log.push("Skipped the rest of the page's scripts (too many)".into());
            break;
        }
        match src {
            None => {
                let text = doc.text_content(n);
                if !doc.may_use(Inline::Script, n, &text) {
                    log.push(refusal("script", None));
                    continue;
                }
                out.push(PlannedScript {
                    node: n,
                    src: None,
                    text,
                    last: false,
                })
            }
            Some(src) => match base.join(&src) {
                Ok(u) => {
                    let has = |a: &str| doc.element(n).is_some_and(|e| e.attr(a).is_some());
                    out.push(PlannedScript {
                        node: n,
                        src: Some(u),
                        text: String::new(),
                        last: has("defer") && !has("async"),
                    })
                }
                Err(_) => log.push(format!("Skipped script with invalid address \"{src}\"")),
            },
        }
    }
    out.sort_by_key(|s| s.last);
    out
}

/// A fetched style sheet or script and how long it took; `None` while it
/// was still loading when the page stopped waiting.
type SubResult = Option<(Result<String, NavError>, std::time::Duration)>;

/// What to fetch for a page: a style sheet or a script.
#[derive(Clone)]
enum Sub {
    Sheet(Url, Option<referrer::Policy>, csp::Own),
    Script(Url, Option<referrer::Policy>, csp::Own),
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

impl Page {
    /// Whether there is nothing to see on the page.
    pub fn is_empty(&self) -> bool {
        let doc = &self.styled.doc;
        let mut stack = vec![doc.root()];
        while let Some(n) = stack.pop() {
            match &doc.node(n).data {
                coggg_engine::dom::NodeData::Text(t) if !t.trim().is_empty() => return false,
                coggg_engine::dom::NodeData::Element(e) => match e.tag.as_str() {
                    "head" | "script" | "style" | "noscript" | "template" => continue,
                    "img" | "svg" | "input" | "button" | "select" | "textarea" | "video"
                    | "audio" => return false,
                    _ => {}
                },
                _ => {}
            }
            stack.extend(&doc.node(n).children);
        }
        true
    }

    /// URL that relative links resolve against: `<base href>` if present
    /// (itself resolved against the final URL), else the final URL.
    pub fn base_url(&self) -> Url {
        base_in(&self.styled.doc, self.base.as_ref().unwrap_or(&self.url))
    }

    /// Resolve an `href` against the base URL.
    pub fn resolve(&self, href: &str) -> Result<Url, String> {
        // The query is in the page's encoding, as its server expects it.
        let base = self.base_url();
        let u = charset::join(&base, href.trim(), self.encoding)
            .map_err(|e| format!("Invalid link \"{href}\": {e}"))?;
        match u.scheme() {
            "http" | "https" | "file" | "coggg" | extensions::SCHEME => {
                match net::check_reach(&self.url, &u) {
                    Ok(()) => Ok(u),
                    Err(e) => Err(e.to_string()),
                }
            }
            "javascript" => Err("CoGgg doesn't open \"javascript:\" links".into()),
            s => Err(format!("Links with the \"{s}:\" scheme are not supported")),
        }
    }

    /// Where clicking `node` would navigate, if it is inside a link.
    pub fn link_target(&self, node: NodeId) -> Option<Result<Url, String>> {
        let (_, href) = coggg_engine::hit::link_at(&self.styled.doc, node)?;
        Some(self.resolve(&href))
    }

    /// What servers may know of the page, by its own word or its server's.
    pub fn referrer_policy(&self) -> referrer::Policy {
        referrer::of_document(&self.styled.doc).unwrap_or(self.policy)
    }

    pub fn is_error(&self) -> bool {
        self.error.is_some()
    }

    /// Style, lay out and paint at a viewport width with the page's images
    /// as currently loaded.
    pub fn render(
        &self,
        viewport_width: f32,
        measurer: &dyn coggg_engine::TextMeasurer,
    ) -> coggg_engine::Rendering {
        self.styled
            .render_with_images(viewport_width, measurer, &self.images)
    }

    /// Draw the inline drawings again that a layout has given another size
    /// than was thought. Returns whether none was: the layout stands.
    pub fn fits(&mut self, r: &coggg_engine::Rendering) -> bool {
        let styled = &self.styled;
        let (doc, styles) = (&styled.doc, &styled.styles);
        let ratio = self.view.ratio;
        if !inline_svg::fit_inline_svgs(doc, styles, ratio, r, &mut self.images) {
            return true;
        }
        let mut set = self.images.clone();
        inline_svg::add_inline_svgs(doc, styles, ratio, &self.images, &mut set);
        self.images = set;
        false
    }

    /// [`Page::render`], and inline drawings are drawn in the size that the
    /// layout gives them.
    pub fn render_to_show(
        &mut self,
        viewport_width: f32,
        measurer: &dyn coggg_engine::TextMeasurer,
    ) -> coggg_engine::Rendering {
        let r = self.render(viewport_width, measurer);
        if self.fits(&r) {
            return r;
        }
        self.render(viewport_width, measurer)
    }

    /// Bring what is animated in `r` to the time of the page's clock.
    pub fn animate(
        &mut self,
        r: &mut coggg_engine::Rendering,
        measurer: &dyn coggg_engine::TextMeasurer,
    ) -> coggg_engine::style::Moved {
        let moved = self.styled.animate(r, measurer, &self.images);
        if moved != coggg_engine::style::Moved::Nothing
            && inline_svg::move_inline_svgs(
                &self.styled.doc,
                &r.styles,
                self.view.ratio,
                &mut self.images,
            )
        {
            self.styled.show_images(r, &self.images);
        }
        moved
    }

    /// Record a finished image load for every `<img>` and background image
    /// that uses `url`.
    pub fn set_image_status(&mut self, url: &Url, status: coggg_engine::image::ImageStatus) {
        for entry in self.images.all_mut() {
            if entry.url.as_deref() == Some(url.as_str()) {
                entry.status = status.clone();
            }
        }
    }
}

/// What the relative links of a document at `url` go by.
pub fn base_in(doc: &coggg_engine::Document, url: &Url) -> Url {
    let base = doc.find_first("base").and_then(|b| doc.element(b));
    let base = base.and_then(|e| url.join(e.attr("href")?.trim()).ok());
    base.unwrap_or_else(|| url.clone())
}

/// Build a page from HTML that has already been fetched. Linked style
/// sheets are fetched with `fetcher` when one is given.
pub fn page_from_html(url: &Url, html_text: &str, fetcher: Option<&Fetcher>) -> Page {
    page_from_html_with(url, html_text, fetcher, false)
}

/// Like [`page_from_html`]; `reload` revalidates cached style sheets.
pub fn page_from_html_with(
    url: &Url,
    html_text: &str,
    fetcher: Option<&Fetcher>,
    reload: bool,
) -> Page {
    page_from_text(
        url,
        None,
        (html_text, false),
        charset::UTF_8,
        fetcher,
        reload,
    )
}

/// A page that another one, at `url`, wrote for one of its frames.
pub fn page_within(url: &Url, base: &Url, html_text: &str, fetcher: &Fetcher) -> Page {
    let base = Some(base.clone());
    page_from_text(
        url,
        base,
        (html_text, false),
        charset::UTF_8,
        Some(fetcher),
        false,
    )
}

fn page_from_text(
    url: &Url,
    base: Option<Url>,
    // And whether it is XHTML.
    (html_text, xhtml): (&str, bool),
    encoding: &'static charset::Encoding,
    fetcher: Option<&Fetcher>,
    reload: bool,
) -> Page {
    let t = std::time::Instant::now();
    let scripting = match fetcher {
        Some(f) => f.scripts_enabled(),
        None => matches!(url.scheme(), "coggg" | extensions::SCHEME),
    };
    let doc = if xhtml {
        html::parse_xhtml(html_text, scripting)
    } else if scripting {
        html::parse_scripted(html_text)
    } else {
        html::parse(html_text)
    };
    let mut doc = doc;
    doc.declare_shadows(None);
    doc.address = before_hash(url);
    let parse_time = t.elapsed();
    let mut base_page = Page {
        restyle_due: None,
        url: url.clone(),
        alias: None,
        base,
        requested: url.clone(),
        redirects: Vec::new(),
        status: None,
        title: String::new(),
        styled: StyledDocument::new(coggg_engine::Document::new(), Vec::new()),
        error: None,
        sheet_log: Vec::new(),
        images: Default::default(),
        image_requests: Vec::new(),
        view: Default::default(),
        encoding,
        form_defaults: Default::default(),
        download: None,
        scripts: Vec::new(),
        modules: Vec::new(),
        import_map: None,
        timing: LoadTiming::default(),
        pending_note: None,
        client: None,
        policy: fetcher.map(|f| f.policy).unwrap_or_default(),
        referrer: String::new(),
        csp: None,
        nonce: String::new(),
    };
    let csp = csp::Csp::with_metas(fetcher.and_then(|f| f.csp.clone()), &doc, url);
    let mut refused = Vec::new();
    if let Some(csp) = &csp {
        apply_policy(&mut doc, csp, url, &mut refused);
    }
    base_page.nonce = doc
        .live_nodes()
        .into_iter()
        .filter(|&n| doc.tag(n) == Some("script"))
        .map(|n| csp::Own::of(&doc, n).nonce)
        .find(|n| !n.is_empty())
        .unwrap_or_default();
    base_page.csp = csp.clone();
    let fetcher = fetcher.map(|f| f.with_csp(csp.clone()));
    let fetcher = fetcher.as_ref();
    // Temporarily hold the doc to resolve <base>.
    base_page.styled.doc = doc;
    let base = base_page.base_url();
    let mut doc = std::mem::take(&mut base_page.styled.doc);

    // Plan: inline sheets and scripts are ready; linked ones are fetched
    // together below.
    enum SheetSlot {
        Ready(Box<Stylesheet>),
        Linked {
            node: NodeId,
            scope: Option<NodeId>,
            url: Url,
            label: String,
            media: Option<String>,
        },
    }
    let mut log = refused;
    let mut slots = Vec::new();
    for src in sheet_sources(&doc) {
        let media = src.media().map(str::to_string);
        let node = src.node();
        let scope = src.scope();
        match src {
            SheetSource::StyleElement { index, text, .. } => {
                let mut sheet = style_element_sheet(index, &text);
                sheet.owner = Some(node);
                sheet.scope = scope;
                if let Some(m) = &media {
                    sheet.restrict_to_media(m);
                }
                slots.push(SheetSlot::Ready(Box::new(sheet)));
            }
            // Scripts haven't run yet.
            SheetSource::Adopted { .. } => {}
            SheetSource::Link { href, .. } => {
                let Ok(sheet_url) = base.join(&href) else {
                    log.push(format!(
                        "Skipped style sheet with invalid address \"{href}\""
                    ));
                    continue;
                };
                let label = sheet_url
                    .path_segments()
                    .and_then(|mut s| s.next_back().map(str::to_string))
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| sheet_url.to_string());
                slots.push(SheetSlot::Linked {
                    node,
                    scope,
                    url: sheet_url,
                    label,
                    media,
                });
            }
        }
    }
    let planned = if fetcher.is_some() || url.scheme() == "coggg" {
        let fetch_scripts = fetcher.is_none_or(Fetcher::scripts_enabled);
        plan_scripts(&mut doc, &base, fetch_scripts, &mut log)
    } else {
        Vec::new()
    };
    let (modules, import_map) = if scripting {
        plan_modules(&mut doc, &base, csp.as_deref(), &mut log)
    } else {
        Default::default()
    };

    let own_policy = |n: NodeId| {
        let named = doc.element(n)?.attr("referrerpolicy")?;
        referrer::Policy::named(named)
    };
    let mut subs = Vec::new();
    for slot in &slots {
        if let SheetSlot::Linked { url, node, .. } = slot {
            let own = csp::Own::of(&doc, *node);
            subs.push(Sub::Sheet(url.clone(), own_policy(*node), own));
        }
    }
    for p in &planned {
        if let Some(u) = &p.src {
            let own = csp::Own::of(&doc, p.node);
            subs.push(Sub::Script(u.clone(), own_policy(p.node), own));
        }
    }
    let opts = FetchOptions {
        first_party: Some(url.clone()),
        reload,
        encoding: Some(encoding),
        ..FetchOptions::default()
    };
    let mut timing = LoadTiming::default();
    let started = std::time::Instant::now();
    let (mut fetched, wall) = match fetcher {
        Some(f) => early::fetch(f, subs.clone(), &opts, SUBRESOURCE_WAIT),
        None => (
            subs.iter().map(|_| None).collect(),
            std::time::Duration::ZERO,
        ),
    };
    timing.resources_wall = wall;
    let mut late_sheets = 0;
    let mut late_scripts = 0;
    for (sub, r) in subs.iter().zip(fetched.iter()) {
        let (kind, u) = match sub {
            Sub::Sheet(u, ..) => ("style sheet", u),
            Sub::Script(u, ..) => ("script", u),
        };
        let outcome = match (r, fetcher) {
            (Some((Ok(_), _)), _) => "loaded".to_string(),
            (Some((Err(e), _)), _) => format!("failed: {}", e.title()),
            (None, Some(_)) => {
                if matches!(sub, Sub::Sheet(..)) {
                    late_sheets += 1;
                } else {
                    late_scripts += 1;
                }
                format!("still loading after {} s", SUBRESOURCE_WAIT.as_secs())
            }
            (None, None) => "not loaded (offline)".to_string(),
        };
        timing.resources.push(ResourceTiming {
            kind,
            address: redact(u),
            time: r.as_ref().map(|(_, t)| *t),
            outcome,
        });
    }
    let mut results = fetched.iter_mut();

    let mut sheets: Vec<Stylesheet> = Vec::new();
    for slot in slots {
        match slot {
            SheetSlot::Ready(sheet) => sheets.push(*sheet),
            SheetSlot::Linked {
                node,
                scope,
                url: sheet_url,
                label,
                media,
            } => match (results.next().and_then(Option::take), fetcher) {
                (Some((Ok(text), _)), _) => {
                    log.push(format!("Loaded style sheet {sheet_url}"));
                    let mut sheet = css::parse_stylesheet(
                        &text,
                        css::Origin::Author,
                        &label,
                        Some(sheet_url.as_str()),
                    );
                    sheet.owner = Some(node);
                    sheet.scope = scope;
                    if let Some(m) = &media {
                        sheet.restrict_to_media(m);
                    }
                    sheets.push(sheet);
                }
                (Some((Err(e), _)), _) => {
                    log.push(format!("Could not load style sheet {sheet_url}: {e}"))
                }
                (None, Some(_)) => log.push(format!(
                    "Style sheet {sheet_url} was still loading after {} seconds; the page is shown without it",
                    SUBRESOURCE_WAIT.as_secs()
                )),
                (None, None) => {
                    log.push(format!("Style sheet {sheet_url} not loaded (offline)"))
                }
            },
        }
    }
    let mut scripts = Vec::new();
    let mut script_bytes = 0usize;
    for p in planned {
        if script_bytes >= MAX_PAGE_SCRIPT_BYTES {
            log.push("Skipped the rest of the page's scripts (too many)".into());
            break;
        }
        let (node, text) = (p.node, p.text);
        match p.src {
            None => {
                script_bytes += text.len();
                let url = None;
                scripts.push(PageScriptSource { node, url, text });
            }
            Some(u) => match (results.next().and_then(Option::take), fetcher) {
                (Some((Ok(text), _)), _) => {
                    log.push(format!("Loaded script {u}"));
                    script_bytes += text.len();
                    scripts.push(PageScriptSource {
                        node,
                        url: Some(u.to_string()),
                        text,
                    });
                }
                (Some((Err(e), _)), _) => log.push(format!("Could not load script {u}: {e}")),
                (None, Some(_)) => log.push(format!(
                    "Script {u} was still loading after {} seconds; the page is shown without it",
                    SUBRESOURCE_WAIT.as_secs()
                )),
                (None, None) => log.push(format!("Script {u} not loaded (offline)")),
            },
        }
    }
    if let Some(f) = fetcher {
        let deadline = started + SUBRESOURCE_WAIT;
        fonts::load_imports(f, &mut sheets, &base, &opts, deadline, &mut log);
        // The whole page is about to be here: no early one is needed.
        if let Some((all, false)) = &f.gathered {
            all.end();
        }
    }
    let pending_note = (late_sheets + late_scripts > 0).then(|| {
        let mut parts = Vec::new();
        if late_sheets > 0 {
            parts.push(format!(
                "{late_sheets} style sheet{}",
                if late_sheets == 1 { "" } else { "s" }
            ));
        }
        if late_scripts > 0 {
            parts.push(format!(
                "{late_scripts} script{}",
                if late_scripts == 1 { "" } else { "s" }
            ));
        }
        format!(
            "Shown without {} still loading after {} s · press Reload to try again",
            parts.join(" and "),
            SUBRESOURCE_WAIT.as_secs()
        )
    });
    timing.parse = parse_time;
    let title = doc.title().unwrap_or_else(|| url.to_string());
    let form_defaults = coggg_engine::forms::FormDefaults::snapshot(&doc);
    let t = std::time::Instant::now();
    let styled = StyledDocument::new(doc, sheets);
    timing.style = t.elapsed();
    let mut page = Page {
        restyle_due: None,
        title,
        form_defaults,
        styled,
        sheet_log: log,
        scripts,
        modules,
        import_map,
        timing,
        pending_note,
        client: None,
        ..base_page
    };
    let (images, requests) = images::plan_images(&page);
    page.images = images;
    page.image_requests = requests;
    page
}

/// CoGgg's own error page, rendered by the same engine.
pub fn error_page(url: &Url, err: &NavError) -> Page {
    let html_text = format!(
        r#"<!DOCTYPE html><html><head><title>Can't open page</title><style>
body {{ margin: 0; background-color: #f8fafc; color: #1e293b; }}
.box {{ max-width: 620px; margin: 64px auto; padding: 24px 32px; background-color: #ffffff; border: 1px solid #e2e8f0; border-top: 4px solid #dc2626; }}
h1 {{ font-size: 24px; margin: 0 0 12px 0; }}
.url {{ font-family: monospace; color: #475569; background-color: #f1f5f9; padding: 6px 8px; }}
.reason {{ color: #334155; }}
.hint {{ color: #64748b; font-size: 14px; }}
</style></head><body><div class="box">
<h1>{title}</h1>
<p class="url">{url}</p>
<p class="reason">{reason}</p>
<p class="hint">{hint}</p>
</div></body></html>"#,
        title = escape(err.title()),
        url = escape(url.as_str()),
        reason = escape(&err.to_string()),
        hint = escape(error_hint(err)),
    );
    let mut p = page_from_html(url, &html_text, None);
    p.title = format!("Error: {}", err.title());
    p.error = Some(err.clone());
    p.sheet_log.clear();
    p
}

/// What the reader can do about an error, and whose problem it is (2.0.1:
/// a slow network and a page CoGgg failed to build read differently).
fn error_hint(err: &NavError) -> &'static str {
    match err {
        NavError::Timeout(_) => "This is a network delay, not a problem with displaying the page. Press Reload to try again; Esc stops a load that is taking too long. Press Back to return to the previous page.",
        NavError::EngineCrash(_) => "The page arrived, but CoGgg failed while building it. This is a problem in CoGgg, not with your connection or the site. Press Reload to try again, or Back to return to the previous page.",
        NavError::Dns(_) | NavError::Connection(_) | NavError::Tls(_) => "Check the address and your connection, then press Reload. Press Back to return to the previous page.",
        _ => "Press Reload to try again, or Back to return to the previous page.",
    }
}

/// Fetch and build a page. Never fails: failures become an error page.
pub fn load_page(fetcher: &Fetcher, url: &Url) -> Page {
    load_page_with(fetcher, url, false)
}

/// Like [`load_page`]; `reload` revalidates the page and its style sheets
/// even when the cache holds fresh copies.
pub fn load_page_with(fetcher: &Fetcher, url: &Url, reload: bool) -> Page {
    load_page_opts(fetcher, url, reload, None)
}

/// Like [`load_page_with`]; `post` sends a form's body as a POST.
pub fn load_page_opts(fetcher: &Fetcher, url: &Url, reload: bool, post: Option<PostData>) -> Page {
    let opts = FetchOptions {
        reload,
        post,
        ..FetchOptions::default()
    };
    load_page_for(fetcher, url, &opts)
}

/// Like [`load_page`], also saying who asked for the page and how.
///
/// A bug in the engine while building the page is caught and shown as
/// [`crash::crash_page`] instead of taking the browser down.
pub fn load_page_for(fetcher: &Fetcher, url: &Url, opts: &FetchOptions) -> Page {
    match crash::guard("loading the page", Some(url), || {
        load_page_unguarded(fetcher, url, opts)
    }) {
        Ok(p) => p,
        Err(c) => crash::crash_page(url, &c),
    }
}

fn load_page_unguarded(fetcher: &Fetcher, url: &Url, opts: &FetchOptions) -> Page {
    let started = std::time::Instant::now();
    let fetcher = &fetcher.framed(opts.framed.clone());
    if let Some(text) = &opts.text {
        let base = opts.base.as_ref().unwrap_or(url);
        let fetcher = fetcher.with_csp(opts.csp.clone());
        let mut page = page_within(url, base, text, &fetcher);
        page.alias = Some("about:srcdoc");
        return page;
    }
    let own_opts;
    let opts = if fetcher.guide().is_some() {
        own_opts = FetchOptions {
            new_client: clients::new_id(),
            destination: if opts.framed.is_some() {
                "iframe"
            } else {
                "document"
            },
            ..opts.clone()
        };
        &own_opts
    } else {
        opts
    };
    // What there is of it is shown while the rest is coming (4.0).
    let early = opts.early.as_ref().filter(|_| opts.framed.is_none());
    let early = early.map(|show| early::Early::start(fetcher, show.0.clone()));
    let own_opts;
    let (opts, own_fetcher) = match &early {
        Some(e) => {
            own_opts = FetchOptions {
                arrivals: Some(early::Listener(e.0.clone())),
                ..opts.clone()
            };
            (&own_opts, fetcher.gathering(&e.0.gathered, false))
        }
        None => (opts, fetcher.clone()),
    };
    let fetcher = &own_fetcher;
    let fetched = match fetcher.fetch_with(url, opts) {
        Ok(f) => f,
        Err(e) => {
            let mut p = error_page(url, &e);
            p.timing.document = Some(started.elapsed());
            return p;
        }
    };
    let document_time = started.elapsed();
    if let Some(e) = &early {
        e.0.has_come();
    }
    if let Some(f) = &opts.framed {
        if !fetched.frame_rules.allow(&fetched.final_url, &f.around) {
            let host = fetched.final_url.host_str().unwrap_or("This site");
            let why = format!("{host} doesn't let other sites show this page inside theirs.");
            return error_page(&fetched.final_url, &NavError::Blocked(why));
        }
    }
    if let Some(d) = fetched.download {
        let mut p = page_from_html(&fetched.final_url, &downloads::finished_page_html(&d), None);
        p.requested = fetched.requested;
        p.redirects = fetched.redirects;
        p.download = Some(d);
        return p;
    }
    let ct = fetched
        .content_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_string();
    let html_text = if ct.is_empty() || ct == "text/html" || ct == "application/xhtml+xml" {
        fetched.body.clone()
    } else if ct.starts_with("image/") {
        // An image opened on its own: show it centred on a dark page, as
        // other browsers do. The image itself comes from the cache.
        let name = fetched
            .final_url
            .path_segments()
            .and_then(|mut s| s.next_back().map(str::to_string))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| fetched.final_url.to_string());
        format!(
            "<!DOCTYPE html><html><head><title>{t}</title><style>body {{ margin: 0; background-color: #0e0e10; }} div {{ text-align: center; padding: 16px; }} img {{ max-width: 100%; }}</style></head><body><div><img src=\"{u}\" alt=\"{t}\"></div></body></html>",
            t = escape(&name),
            u = escape(fetched.final_url.as_str())
        )
    } else if ct.starts_with("text/")
        || ct == "application/json"
        || ct.ends_with("+json")
        || ct == "application/xml"
        || ct.ends_with("+xml")
    {
        format!(
            "<!DOCTYPE html><title>{}</title><pre style=\"white-space: pre-wrap; margin: 8px\">{}</pre>",
            escape(fetched.final_url.as_str()),
            escape(&fetched.body)
        )
    } else {
        let mut p = error_page(
            &fetched.final_url,
            &NavError::UnsupportedContent(ct.clone()),
        );
        p.requested = fetched.requested;
        p.redirects = fetched.redirects;
        return p;
    };
    if fetched.status >= 400 && html_text.trim().is_empty() {
        let mut p = error_page(&fetched.final_url, &NavError::Http(fetched.status));
        p.requested = fetched.requested;
        p.redirects = fetched.redirects;
        return p;
    }
    let behalf = clients::Behalf {
        framed: opts.framed.clone(),
        client: match opts.new_client.as_str() {
            "" => None,
            id => fetcher.new_client(id.to_string(), &fetched.final_url, "window"),
        },
        policy: fetched.frame_rules.policy.unwrap_or_default(),
        // What CoGgg makes of a picture or a text is its own page.
        csp: matches!(ct.as_str(), "" | "text/html" | "application/xhtml+xml")
            .then(|| csp::Csp::new(&fetched.frame_rules.csp, &fetched.final_url))
            .flatten(),
    };
    let mut page = page_from_text(
        &fetched.final_url,
        None,
        (&html_text, ct == "application/xhtml+xml"),
        fetched.encoding,
        Some(&fetcher.on_behalf(&behalf)),
        opts.reload,
    );
    page.client = behalf.client;
    page.referrer = fetched.referer.unwrap_or_default();
    page.timing.document = Some(document_time);
    page.timing.redirects = fetched.redirects.len();
    page.timing.document_bytes = html_text.len();
    page.requested = fetched.requested;
    page.redirects = fetched.redirects;
    page.status = Some(fetched.status);
    page
}

/// Session history: a list of URLs and a current index.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct History {
    entries: Vec<Url>,
    /// For each entry, the page it belongs to (entries a script or a link
    /// to `#…` made belong to the page they were made in) and what the
    /// script keeps with it (`history.state`, as JSON).
    marks: Vec<(u64, Option<String>)>,
    /// How many pages there have been.
    pages: u64,
    index: usize,
}

/// Most entries scripts can fill the history with.
const MAX_ENTRIES: usize = 1000;

impl History {
    pub fn new() -> History {
        History::default()
    }
    pub fn entries(&self) -> &[Url] {
        &self.entries
    }
    pub fn index(&self) -> Option<usize> {
        if self.entries.is_empty() {
            None
        } else {
            Some(self.index)
        }
    }
    pub fn current(&self) -> Option<&Url> {
        self.entries.get(self.index)
    }
    /// Add an entry after the current one, discarding forward entries.
    pub fn push(&mut self, url: Url) {
        self.pages += 1;
        self.add(url, self.pages, None);
    }
    fn add(&mut self, url: Url, page: u64, state: Option<String>) {
        if !self.entries.is_empty() {
            self.entries.truncate(self.index + 1);
            self.marks.truncate(self.index + 1);
        }
        self.entries.push(url);
        self.marks.push((page, state));
        self.index = self.entries.len() - 1;
    }
    /// Another entry of the page shown.
    pub fn push_within(&mut self, url: Url, state: Option<String>) {
        match self.marks.get(self.index) {
            Some((page, _)) if self.entries.len() < MAX_ENTRIES => {
                let page = *page;
                self.add(url, page, state);
            }
            _ => self.replace_within(url, state),
        }
    }
    /// Change the entry shown; the page stays.
    pub fn replace_within(&mut self, url: Url, state: Option<String>) {
        if self.entries.is_empty() {
            return self.push(url);
        }
        self.entries[self.index] = url;
        self.marks[self.index].1 = state;
    }
    /// `history.state` of the entry shown.
    pub fn state(&self) -> Option<&str> {
        self.marks.get(self.index)?.1.as_deref()
    }
    /// Whether the entry `step` from here (-1 is Back) is of the page shown.
    pub fn same_page(&self, step: isize) -> bool {
        let page = |i: Option<usize>| i.and_then(|i| self.marks.get(i)).map(|m| m.0);
        let here = page(Some(self.index));
        here.is_some() && page(self.index.checked_add_signed(step)) == here
    }
    pub fn can_go_back(&self) -> bool {
        !self.entries.is_empty() && self.index > 0
    }
    pub fn can_go_forward(&self) -> bool {
        self.index + 1 < self.entries.len()
    }
    pub fn back_target(&self) -> Option<&Url> {
        if self.can_go_back() {
            self.entries.get(self.index - 1)
        } else {
            None
        }
    }
    pub fn forward_target(&self) -> Option<&Url> {
        if self.can_go_forward() {
            self.entries.get(self.index + 1)
        } else {
            None
        }
    }
    pub fn go_back(&mut self) -> bool {
        if self.can_go_back() {
            self.index -= 1;
            true
        } else {
            false
        }
    }
    pub fn go_forward(&mut self) -> bool {
        if self.can_go_forward() {
            self.index += 1;
            true
        } else {
            false
        }
    }
    pub fn replace_current(&mut self, url: Url) {
        if self.entries.is_empty() {
            self.push(url);
        } else {
            self.entries[self.index] = url;
        }
    }
    /// What a room (3.4) has of a tab's history, its entries from
    /// `start` on: with one entry, only the entry at `start` changes (the
    /// tab may have more after it, in other rooms); with more, the room's
    /// list replaces everything from `start`.
    pub fn adopt(&mut self, start: usize, room: &[Url], index: usize) {
        if room.is_empty() {
            return;
        }
        let start = start.min(self.entries.len());
        if room.len() == 1 && start < self.entries.len() {
            self.entries[start] = room[0].clone();
        } else {
            self.entries.truncate(start);
            self.marks.truncate(start);
            for u in room {
                self.pages += 1;
                self.entries.push(u.clone());
                self.marks.push((self.pages, None));
            }
        }
        self.index = (start + index).min(self.entries.len() - 1);
    }

    /// Point at entry `i` (back or forward to another room's page).
    pub fn go_to(&mut self, i: usize) {
        if i < self.entries.len() {
            self.index = i;
        }
    }

    /// Another page in place of the one shown.
    pub fn replace_page(&mut self, url: Url) {
        self.replace_current(url);
        self.pages += 1;
        self.marks[self.index] = (self.pages, None);
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum NavRequest {
    Go(Url),
    /// Like `Go`, but in place of the page shown: Back skips that one. What
    /// a page that sends you on by itself does.
    Replace(Url),
    Back,
    Forward,
    Reload,
}

/// Decides what to load for a request and how a finished load updates
/// history. History only changes when a load completes, so a slow or
/// abandoned load never leaves the session in a half state.
#[derive(Clone, Debug, Default)]
pub struct Navigation {
    pub history: History,
}

impl Navigation {
    pub fn target(&self, req: &NavRequest) -> Option<Url> {
        match req {
            NavRequest::Go(u) | NavRequest::Replace(u) => Some(u.clone()),
            NavRequest::Back => self.history.back_target().cloned(),
            NavRequest::Forward => self.history.forward_target().cloned(),
            NavRequest::Reload => self.history.current().cloned(),
        }
    }

    pub fn commit(&mut self, req: &NavRequest, page: &Page) {
        let url = page.url.clone();
        match req {
            NavRequest::Go(_) => self.history.push(url),
            NavRequest::Back => {
                self.history.go_back();
                self.history.replace_current(url);
            }
            NavRequest::Forward => {
                self.history.go_forward();
                self.history.replace_current(url);
            }
            NavRequest::Reload => self.history.replace_current(url),
            NavRequest::Replace(_) => self.history.replace_page(url),
        }
    }

    /// Like [`Navigation::commit`], for a move within the page shown.
    pub fn commit_within(&mut self, req: &NavRequest, url: Url) {
        match req {
            NavRequest::Go(_) => self.history.push_within(url, None),
            NavRequest::Replace(_) => self.history.replace_within(url, None),
            NavRequest::Back => {
                self.history.go_back();
            }
            NavRequest::Forward => {
                self.history.go_forward();
            }
            NavRequest::Reload => {}
        }
    }
}

/// A synchronous browsing context: what the shell does, minus the window.
pub struct Tab {
    pub nav: Navigation,
    pub page: Option<Page>,
    pub fetcher: Fetcher,
}

impl Default for Tab {
    fn default() -> Self {
        Self::new()
    }
}

impl Tab {
    pub fn new() -> Tab {
        Tab::with_fetcher(Fetcher::new())
    }

    /// A tab sharing cookies, cache and profile with `fetcher`'s clones.
    pub fn with_fetcher(fetcher: Fetcher) -> Tab {
        Tab {
            nav: Navigation::default(),
            page: None,
            fetcher,
        }
    }

    /// Run a navigation request. Returns false if there was nothing to do
    /// (e.g. Back with no history).
    pub fn run(&mut self, req: NavRequest) -> bool {
        let Some(url) = self.nav.target(&req) else {
            return false;
        };
        let mut page = load_page_with(&self.fetcher, &url, req == NavRequest::Reload);
        load_images_sync(&self.fetcher, &mut page);
        self.nav.commit(&req, &page);
        if !page.is_error() {
            self.fetcher
                .profile()
                .record_visit(page.url.as_str(), &page.title, profile::now());
        }
        self.page = Some(page);
        true
    }

    pub fn navigate(&mut self, url: Url) -> bool {
        self.run(NavRequest::Go(url))
    }
    pub fn navigate_str(&mut self, address: &str) -> Result<bool, NavError> {
        let url = parse_address(address)?;
        Ok(self.navigate(url))
    }
    pub fn back(&mut self) -> bool {
        self.run(NavRequest::Back)
    }
    pub fn forward(&mut self) -> bool {
        self.run(NavRequest::Forward)
    }
    pub fn reload(&mut self) -> bool {
        self.run(NavRequest::Reload)
    }

    /// Follow the link containing `node`, as a click would.
    pub fn follow_link(&mut self, node: NodeId) -> Result<bool, String> {
        let target = match self.page.as_ref().and_then(|p| p.link_target(node)) {
            Some(t) => t?,
            None => return Ok(false),
        };
        Ok(self.navigate(target))
    }

    pub fn current_url(&self) -> Option<&Url> {
        self.page.as_ref().map(|p| &p.url)
    }
}
