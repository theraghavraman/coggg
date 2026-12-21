//! # Cognet browser core
//!
//! Everything a tab needs that isn't drawing: fetching pages and their
//! style sheets ([`net`]), the bundled demo ([`bundled`]), turning a response
//! into a styled [`Page`], and session history ([`History`], [`Navigation`]).
//! The desktop shell drives exactly these types; [`Tab`] wraps them
//! synchronously for tests and headless use.

pub mod bundled;
pub mod cache;
pub mod cookies;
pub mod crash;
pub mod downloads;
pub mod images;
pub mod net;
pub mod profile;
pub mod scriptnet;
pub mod updates;

use cognet_engine::css::Stylesheet;
use cognet_engine::style::{sheet_sources, style_element_sheet, SheetSource};
use cognet_engine::{css, html, NodeId, StyledDocument};
pub use images::{load_images_sync, ImageLimits, ImageLoader, ImageRequest};
pub use net::{parse_address, FetchOptions, Fetcher, NavError, PostData};
use url::Url;

/// A loaded page: the final URL after redirects, and the styled document.
#[derive(Clone, Debug)]
pub struct Page {
    /// Final URL (after redirects). For an error page, the URL that failed.
    pub url: Url,
    pub requested: Url,
    pub redirects: Vec<Url>,
    pub status: Option<u16>,
    pub title: String,
    pub styled: StyledDocument,
    /// Set when this is Cognet's own error page.
    pub error: Option<NavError>,
    /// What happened to each linked style sheet.
    pub sheet_log: Vec<String>,
    /// The page's `<img>` elements: resolved URL and load status. Kept with
    /// the page so a resize reuses the decoded pixels.
    pub images: cognet_engine::image::ImageSet,
    /// Images still to fetch and decode (taken by whoever loads them).
    pub image_requests: Vec<ImageRequest>,
    /// The forms as the page first had them, for reset buttons.
    pub form_defaults: cognet_engine::forms::FormDefaults,
    /// Set when this load saved a file to the downloads folder; the page is
    /// then Cognet's "Downloaded" page.
    pub download: Option<downloads::DownloadInfo>,
    /// The page's classic scripts in document order (2.0), external ones
    /// already fetched. The shell runs them once the page is shown.
    pub scripts: Vec<PageScriptSource>,
}

/// One `<script>` of a page.
#[derive(Clone, Debug, PartialEq)]
pub struct PageScriptSource {
    pub url: Option<String>,
    pub text: String,
}

/// Most scripts, and most script text, Cognet loads for one page.
pub const MAX_PAGE_SCRIPTS: usize = 64;
pub const MAX_PAGE_SCRIPT_BYTES: usize = 12 * 1024 * 1024;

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

/// Collect a document's scripts (marking each as taken) and fetch the
/// external ones. Failures are logged and skipped, as browsers do.
fn gather_scripts(
    doc: &mut cognet_engine::Document,
    base: &Url,
    page_url: &Url,
    fetcher: Option<&Fetcher>,
    reload: bool,
    log: &mut Vec<String>,
) -> Vec<PageScriptSource> {
    let mut found = Vec::new();
    for n in doc.descendants(doc.root()) {
        let Some(el) = doc.element(n) else { continue };
        if el.tag != "script" || !runnable_script_type(el.attr("type")) {
            continue;
        }
        let src = el
            .attr("src")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        found.push((n, src));
    }
    let mut out = Vec::new();
    let mut bytes = 0usize;
    for (n, src) in found {
        doc.set_attr(n, "data-cognet-ran", "");
        if out.len() >= MAX_PAGE_SCRIPTS || bytes >= MAX_PAGE_SCRIPT_BYTES {
            log.push("Skipped the rest of the page's scripts (too many)".into());
            break;
        }
        match src {
            None => {
                let text = doc.text_content(n);
                bytes += text.len();
                out.push(PageScriptSource { url: None, text });
            }
            Some(src) => {
                let Ok(u) = base.join(&src) else {
                    log.push(format!("Skipped script with invalid address \"{src}\""));
                    continue;
                };
                let opts = FetchOptions {
                    first_party: Some(page_url.clone()),
                    reload,
                    post: None,
                };
                match fetcher.map(|f| f.fetch_script_with(&u, &opts)) {
                    Some(Ok(text)) => {
                        log.push(format!("Loaded script {u}"));
                        bytes += text.len();
                        out.push(PageScriptSource {
                            url: Some(u.to_string()),
                            text,
                        });
                    }
                    Some(Err(e)) => log.push(format!("Could not load script {u}: {e}")),
                    None => log.push(format!("Script {u} not loaded (offline)")),
                }
            }
        }
    }
    out
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

impl Page {
    /// URL that relative links resolve against: `<base href>` if present
    /// (itself resolved against the final URL), else the final URL.
    pub fn base_url(&self) -> Url {
        let doc = &self.styled.doc;
        if let Some(base) = doc.find_first("base") {
            if let Some(href) = doc.element(base).and_then(|e| e.attr("href")) {
                if let Ok(u) = self.url.join(href.trim()) {
                    return u;
                }
            }
        }
        self.url.clone()
    }

    /// Resolve an `href` against the base URL.
    pub fn resolve(&self, href: &str) -> Result<Url, String> {
        let u = self
            .base_url()
            .join(href.trim())
            .map_err(|e| format!("Invalid link \"{href}\": {e}"))?;
        match u.scheme() {
            "http" | "https" | "file" | "cognet" => Ok(u),
            "javascript" => Err("JavaScript links are not supported in Cognet v0.1".into()),
            s => Err(format!("Links with the \"{s}:\" scheme are not supported")),
        }
    }

    /// Where clicking `node` would navigate, if it is inside a link.
    pub fn link_target(&self, node: NodeId) -> Option<Result<Url, String>> {
        let (_, href) = cognet_engine::hit::link_at(&self.styled.doc, node)?;
        Some(self.resolve(&href))
    }

    pub fn is_error(&self) -> bool {
        self.error.is_some()
    }

    /// Style, lay out and paint at a viewport width with the page's images
    /// as currently loaded.
    pub fn render(
        &self,
        viewport_width: f32,
        measurer: &dyn cognet_engine::TextMeasurer,
    ) -> cognet_engine::Rendering {
        self.styled
            .render_with_images(viewport_width, measurer, &self.images)
    }

    /// Record a finished image load for every `<img>` and background image
    /// that uses `url`.
    pub fn set_image_status(&mut self, url: &Url, status: cognet_engine::image::ImageStatus) {
        for entry in self.images.all_mut() {
            if entry.url.as_deref() == Some(url.as_str()) {
                entry.status = status.clone();
            }
        }
    }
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
    let doc = html::parse(html_text);
    let mut base_page = Page {
        url: url.clone(),
        requested: url.clone(),
        redirects: Vec::new(),
        status: None,
        title: String::new(),
        styled: StyledDocument::new(cognet_engine::Document::new(), Vec::new()),
        error: None,
        sheet_log: Vec::new(),
        images: Default::default(),
        image_requests: Vec::new(),
        form_defaults: Default::default(),
        download: None,
        scripts: Vec::new(),
    };
    // Temporarily hold the doc to resolve <base>.
    base_page.styled.doc = doc;
    let base = base_page.base_url();
    let mut doc = std::mem::take(&mut base_page.styled.doc);

    let mut sheets: Vec<Stylesheet> = Vec::new();
    let mut log = Vec::new();
    for src in sheet_sources(&doc) {
        match src {
            SheetSource::StyleElement { index, text } => {
                sheets.push(style_element_sheet(index, &text))
            }
            SheetSource::Link { href } => {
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
                let opts = FetchOptions {
                    first_party: Some(url.clone()),
                    reload,
                    post: None,
                };
                match fetcher.map(|f| f.fetch_stylesheet_with(&sheet_url, &opts)) {
                    Some(Ok(text)) => {
                        log.push(format!("Loaded style sheet {sheet_url}"));
                        sheets.push(css::parse_stylesheet(
                            &text,
                            css::Origin::Author,
                            &label,
                            Some(sheet_url.as_str()),
                        ));
                    }
                    Some(Err(e)) => {
                        log.push(format!("Could not load style sheet {sheet_url}: {e}"))
                    }
                    None => log.push(format!("Style sheet {sheet_url} not loaded (offline)")),
                }
            }
        }
    }
    let scripts = if fetcher.is_some() || url.scheme() == "cognet" {
        gather_scripts(&mut doc, &base, url, fetcher, reload, &mut log)
    } else {
        Vec::new()
    };
    let title = doc.title().unwrap_or_else(|| url.to_string());
    let form_defaults = cognet_engine::forms::FormDefaults::snapshot(&doc);
    let mut page = Page {
        title,
        form_defaults,
        styled: StyledDocument::new(doc, sheets),
        sheet_log: log,
        scripts,
        ..base_page
    };
    let (images, requests) = images::plan_images(&page);
    page.images = images;
    page.image_requests = requests;
    page
}

/// Cognet's own error page, rendered by the same engine.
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
<p class="hint">Check the address and your connection, then press Reload. Press Back to return to the previous page.</p>
</div></body></html>"#,
        title = escape(err.title()),
        url = escape(url.as_str()),
        reason = escape(&err.to_string()),
    );
    let mut p = page_from_html(url, &html_text, None);
    p.title = format!("Error: {}", err.title());
    p.error = Some(err.clone());
    p.sheet_log.clear();
    p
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
///
/// A bug in the engine while building the page is caught and shown as
/// [`crash::crash_page`] instead of taking the browser down.
pub fn load_page_opts(fetcher: &Fetcher, url: &Url, reload: bool, post: Option<PostData>) -> Page {
    match crash::guard("loading the page", Some(url), || {
        load_page_unguarded(fetcher, url, reload, post)
    }) {
        Ok(p) => p,
        Err(c) => crash::crash_page(url, &c),
    }
}

fn load_page_unguarded(fetcher: &Fetcher, url: &Url, reload: bool, post: Option<PostData>) -> Page {
    let opts = FetchOptions {
        first_party: None,
        reload,
        post,
    };
    let fetched = match fetcher.fetch_with(url, &opts) {
        Ok(f) => f,
        Err(e) => return error_page(url, &e),
    };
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
        let mut p = error_page(&fetched.final_url, &NavError::UnsupportedContent(ct));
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
    let mut page = page_from_html_with(&fetched.final_url, &html_text, Some(fetcher), reload);
    page.requested = fetched.requested;
    page.redirects = fetched.redirects;
    page.status = Some(fetched.status);
    page
}

/// Session history: a list of URLs and a current index.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct History {
    entries: Vec<Url>,
    index: usize,
}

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
        if !self.entries.is_empty() {
            self.entries.truncate(self.index + 1);
        }
        self.entries.push(url);
        self.index = self.entries.len() - 1;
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
}

#[derive(Clone, Debug, PartialEq)]
pub enum NavRequest {
    Go(Url),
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
            NavRequest::Go(u) => Some(u.clone()),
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
