//! Fetching: HTTPS/HTTP through `ureq` (rustls, normal certificate
//! verification against the operating system's trust store), local files,
//! and the bundled `cognet://demo/` pages. Redirects are followed here, one hop
//! at a time, so the final URL is always known.

use crate::bundled;
use std::fmt;
use std::io::Read;
use std::time::Duration;
use url::Url;

pub const USER_AGENT: &str = concat!(
    "Cognet/",
    env!("CARGO_PKG_VERSION"),
    " (independent engine)"
);
pub const MAX_REDIRECTS: usize = 10;
pub const MAX_PAGE_BYTES: u64 = 8 * 1024 * 1024;
pub const MAX_SHEET_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NavError {
    InvalidAddress(String),
    UnsupportedScheme(String),
    Dns(String),
    Connection(String),
    Tls(String),
    Timeout(String),
    TooManyRedirects,
    BadRedirect(String),
    NotFound(String),
    UnsupportedContent(String),
    TooLarge,
    Http(u16),
    Other(String),
}

impl NavError {
    /// Short heading for the error page.
    pub fn title(&self) -> &'static str {
        match self {
            NavError::InvalidAddress(_) => "That doesn't look like a web address",
            NavError::UnsupportedScheme(_) => "Cognet can't open this kind of address",
            NavError::Dns(_) => "The server's address could not be found",
            NavError::Connection(_) => "Cognet could not connect to the server",
            NavError::Tls(_) => "The secure connection failed",
            NavError::Timeout(_) => "The server took too long to respond",
            NavError::TooManyRedirects => "Too many redirects",
            NavError::BadRedirect(_) => "The server sent a broken redirect",
            NavError::NotFound(_) => "Page not found",
            NavError::UnsupportedContent(_) => "Cognet can't display this content",
            NavError::TooLarge => "The page is too large",
            NavError::Http(_) => "The server returned an error",
            NavError::Other(_) => "The page could not be loaded",
        }
    }
}

impl fmt::Display for NavError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NavError::InvalidAddress(a) => write!(f, "\"{a}\" is not a valid address."),
            NavError::UnsupportedScheme(s) => write!(
                f,
                "Addresses starting with \"{s}:\" are not supported. Use https://, http://, file:// or cognet://demo/."
            ),
            NavError::Dns(d) => write!(f, "DNS lookup failed: {d}"),
            NavError::Connection(d) => write!(f, "{d}"),
            NavError::Tls(d) => write!(
                f,
                "{d}. Cognet checks every certificate and will not open a site whose certificate can't be verified."
            ),
            NavError::Timeout(d) => write!(f, "{d}"),
            NavError::TooManyRedirects => write!(
                f,
                "The server redirected more than {MAX_REDIRECTS} times, which usually means a redirect loop."
            ),
            NavError::BadRedirect(d) => write!(f, "{d}"),
            NavError::NotFound(p) => write!(f, "There is no page at {p}."),
            NavError::UnsupportedContent(t) => write!(
                f,
                "The server sent \"{t}\". Cognet v0.1 displays HTML and plain text only."
            ),
            NavError::TooLarge => write!(f, "Cognet stops reading pages larger than 8 MB."),
            NavError::Http(c) => write!(f, "HTTP status {c} with an empty response."),
            NavError::Other(d) => write!(f, "{d}"),
        }
    }
}

/// Turn what the user typed into a URL.
pub fn parse_address(input: &str) -> Result<Url, NavError> {
    let s = input.trim();
    if s.is_empty() {
        return Err(NavError::InvalidAddress(String::new()));
    }
    if let Ok(u) = Url::parse(s) {
        match u.scheme() {
            "http" | "https" | "file" | "cognet" => return Ok(u),
            other
                if s.contains("://")
                    || matches!(
                        other,
                        "javascript" | "mailto" | "data" | "about" | "tel" | "blob"
                    ) =>
            {
                return Err(NavError::UnsupportedScheme(other.to_string()))
            }
            // "localhost:8080" and "example.com:8443/x" parse as a scheme;
            // treat them as host names below.
            _ => {}
        }
    }
    if s.contains(char::is_whitespace) {
        return Err(NavError::InvalidAddress(s.to_string()));
    }
    let looks_like_host = s.contains('.') || s.starts_with("localhost") || s.contains(':');
    if looks_like_host {
        let scheme = if s.starts_with("localhost") || s.starts_with("127.") {
            "http"
        } else {
            "https"
        };
        return Url::parse(&format!("{scheme}://{s}"))
            .map_err(|_| NavError::InvalidAddress(s.into()));
    }
    Err(NavError::InvalidAddress(s.to_string()))
}

#[derive(Clone, Debug)]
pub struct Fetched {
    pub requested: Url,
    pub final_url: Url,
    /// Every hop, excluding the final URL.
    pub redirects: Vec<Url>,
    pub status: u16,
    pub content_type: String,
    pub body: String,
}

/// A response body as raw bytes (images).
#[derive(Clone, Debug)]
pub struct FetchedBytes {
    pub requested: Url,
    pub final_url: Url,
    pub redirects: Vec<Url>,
    pub status: u16,
    pub content_type: String,
    pub bytes: Vec<u8>,
}

/// Network access. Cheap to clone; safe to use from a background thread.
#[derive(Clone)]
pub struct Fetcher {
    proxied: ureq::Agent,
    direct: ureq::Agent,
}

impl Default for Fetcher {
    fn default() -> Self {
        Self::new()
    }
}

impl Fetcher {
    pub fn new() -> Fetcher {
        let build = |proxy: bool| {
            ureq::AgentBuilder::new()
                .redirects(0)
                .timeout_connect(Duration::from_secs(10))
                .timeout(Duration::from_secs(30))
                .user_agent(USER_AGENT)
                .try_proxy_from_env(proxy)
                .build()
        };
        Fetcher {
            proxied: build(true),
            direct: build(false),
        }
    }

    fn agent_for(&self, url: &Url) -> &ureq::Agent {
        let loopback = match url.host() {
            Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
            Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
            Some(url::Host::Domain(d)) => d == "localhost",
            None => false,
        };
        if loopback {
            &self.direct
        } else {
            &self.proxied
        }
    }

    /// Fetch a document, following redirects.
    pub fn fetch(&self, url: &Url) -> Result<Fetched, NavError> {
        let f = self.fetch_limited(url, MAX_PAGE_BYTES, "text/html,text/plain;q=0.9,*/*;q=0.1")?;
        Ok(Fetched {
            requested: f.requested,
            final_url: f.final_url,
            redirects: f.redirects,
            status: f.status,
            content_type: f.content_type,
            body: String::from_utf8_lossy(&f.bytes).into_owned(),
        })
    }

    /// Fetch a style sheet (smaller size limit).
    pub fn fetch_stylesheet(&self, url: &Url) -> Result<String, NavError> {
        let f = self.fetch_limited(url, MAX_SHEET_BYTES, "text/css,*/*;q=0.1")?;
        if f.status >= 400 {
            return Err(NavError::Http(f.status));
        }
        Ok(String::from_utf8_lossy(&f.bytes).into_owned())
    }

    /// Fetch an image's bytes with the same redirect and TLS policy as
    /// pages, reading at most `limit` bytes.
    pub fn fetch_bytes(&self, url: &Url, limit: u64) -> Result<FetchedBytes, NavError> {
        self.fetch_limited(url, limit, "image/png,image/jpeg,image/*;q=0.8,*/*;q=0.1")
    }

    fn fetch_limited(&self, url: &Url, limit: u64, accept: &str) -> Result<FetchedBytes, NavError> {
        let requested = url.clone();
        let mut current = url.clone();
        let mut redirects = Vec::new();
        loop {
            let step = match current.scheme() {
                "cognet" => bundled::get(&current),
                "file" => fetch_file(&current, limit),
                "http" | "https" => self.fetch_http(&current, limit, accept),
                s => Err(NavError::UnsupportedScheme(s.to_string())),
            }?;
            match step {
                Step::Redirect(location) => {
                    if redirects.len() >= MAX_REDIRECTS {
                        return Err(NavError::TooManyRedirects);
                    }
                    let next = current.join(&location).map_err(|_| {
                        NavError::BadRedirect(format!("Redirect to an invalid address: {location}"))
                    })?;
                    redirects.push(current);
                    current = next;
                }
                Step::Done {
                    status,
                    content_type,
                    body,
                } => {
                    return Ok(FetchedBytes {
                        requested,
                        final_url: current,
                        redirects,
                        status,
                        content_type,
                        bytes: body,
                    })
                }
            }
        }
    }

    fn fetch_http(&self, url: &Url, limit: u64, accept: &str) -> Result<Step, NavError> {
        let resp = match self
            .agent_for(url)
            .get(url.as_str())
            .set("Accept", accept)
            .set("Accept-Language", "en")
            .call()
        {
            Ok(r) => r,
            Err(ureq::Error::Status(_, r)) => r,
            Err(ureq::Error::Transport(t)) => return Err(classify_transport(&t, url)),
        };
        let status = resp.status();
        if (300..400).contains(&status) && status != 304 {
            if let Some(loc) = resp.header("location") {
                return Ok(Step::Redirect(loc.trim().to_string()));
            }
        }
        let content_type = resp
            .header("content-type")
            .unwrap_or("text/html")
            .to_ascii_lowercase();
        let mut bytes = Vec::new();
        resp.into_reader()
            .take(limit + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| {
                NavError::Connection(format!("The connection broke while reading the page: {e}"))
            })?;
        if bytes.len() as u64 > limit {
            return Err(NavError::TooLarge);
        }
        Ok(Step::Done {
            status,
            content_type,
            body: bytes,
        })
    }
}

pub(crate) enum Step {
    Redirect(String),
    Done {
        status: u16,
        content_type: String,
        body: Vec<u8>,
    },
}

impl Step {
    pub(crate) fn ok(content_type: &str, body: &[u8]) -> Step {
        Step::Done {
            status: 200,
            content_type: content_type.to_string(),
            body: body.to_vec(),
        }
    }
}

fn classify_transport(t: &ureq::Transport, url: &Url) -> NavError {
    use ureq::ErrorKind as K;
    let host = url.host_str().unwrap_or("").to_string();
    let detail = t.to_string();
    let lower = detail.to_ascii_lowercase();
    if lower.contains("certificate") || lower.contains("tls") || lower.contains("handshake") {
        return NavError::Tls(format!(
            "Could not verify the identity of {host} ({detail})"
        ));
    }
    match t.kind() {
        K::Dns => NavError::Dns(format!("no server found for \"{host}\"")),
        K::ConnectionFailed => {
            NavError::Connection(format!("Could not connect to {host}: {detail}"))
        }
        K::ProxyConnect | K::ProxyUnauthorized => NavError::Connection(format!(
            "The network proxy refused the connection to {host}: {detail}"
        )),
        K::InvalidUrl => NavError::InvalidAddress(url.to_string()),
        K::UnknownScheme => NavError::UnsupportedScheme(url.scheme().to_string()),
        K::Io if lower.contains("timed out") || lower.contains("timeout") => {
            NavError::Timeout(format!("{host} did not answer in time"))
        }
        _ => NavError::Other(format!("{host}: {detail}")),
    }
}

fn fetch_file(url: &Url, limit: u64) -> Result<Step, NavError> {
    let path = url
        .to_file_path()
        .map_err(|_| NavError::InvalidAddress(url.to_string()))?;
    let meta = std::fs::metadata(&path).map_err(|_| NavError::NotFound(url.to_string()))?;
    if meta.is_dir() {
        return Err(NavError::UnsupportedContent("a folder".into()));
    }
    if meta.len() > limit {
        return Err(NavError::TooLarge);
    }
    let bytes = std::fs::read(&path).map_err(|e| NavError::Other(e.to_string()))?;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let ct = match ext.as_str() {
        "html" | "htm" | "xhtml" => "text/html",
        "css" => "text/css",
        "txt" | "md" | "rs" | "toml" | "json" => "text/plain",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        _ => "application/octet-stream",
    };
    Ok(Step::ok(ct, &bytes))
}
