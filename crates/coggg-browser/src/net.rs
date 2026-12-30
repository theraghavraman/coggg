//! Fetching: HTTP/2 and HTTP/1.1 ([`crate::http`], with rustls and normal
//! certificate verification against the operating system's trust store), files,
//! and the bundled `coggg://demo/` pages. Redirects are followed here, one hop
//! at a time, so the final URL is always known.

use crate::broker::{Ask, Broker, HopResult, Opts};
use crate::bundled;
use crate::cache::{self, CachedResponse, HttpCache};
use crate::caches::Caches;
use crate::charset;
use crate::clients::{Client, Guide, Wanted};
use crate::cookies::{same_site, CookieJar, SentBy};
use crate::csp::{Csp, Own};
use crate::databases::Databases;
use crate::extensions::rules::{Header, Question, Verdict};
use crate::extensions::{Extensions, SCHEME};
use crate::framed::{FrameRules, Framed};
use crate::hsts::{secured, Hsts};
use crate::http::{Client as Http, HttpError, Kind, Request};
use crate::passkeys::Passkeys;
use crate::place::Place;
use crate::profile::{self, ProfileData};
use crate::referrer::{Asker, Policy};
use crate::safety::Safety;
use crate::scriptnet::How;
use crate::seal::Seal;
use crate::settings::Settings;
use crate::sitedata::SiteStorage;
use std::collections::HashMap;
use std::fmt;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;
use url::Url;

pub use coggg_engine::identity::USER_AGENT;
pub const MAX_REDIRECTS: usize = 10;
/// Put above the welcome on a private window's first page.
const PRIVATE_NOTE: &str = "<section class=\"card\" id=\"private\"><h2>This is a private window</h2><p>History, cookies and everything else about this visit are forgotten when you close it. Files you download stay, and your network and the sites you visit can still see you.</p></section><section class=\"card\" id=\"welcome\">";
/// File in the profile folder with the tabs that were open.
pub const SESSION_FILE: &str = "session.txt";
/// Most of a page, a style sheet or a script that CoGgg reads, however much
/// a server sends; what scripts ask for themselves has a limit of its own
/// ([`crate::scriptnet::MAX_SCRIPT_RESPONSE_BYTES`]).
pub const MAX_PAGE_BYTES: u64 = 32 * 1024 * 1024;
pub const MAX_SHEET_BYTES: u64 = 8 * 1024 * 1024;
/// Largest script CoGgg loads (2.0).
pub const MAX_SCRIPT_BYTES: u64 = 32 * 1024 * 1024;
/// Longest `data:` URL accepted (as text).
pub const MAX_DATA_URL_BYTES: usize = 16 * 1024 * 1024;
/// How long CoGgg waits to open a connection (2.0.1).
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a connection may go without sending anything before CoGgg
/// gives up on it (2.0.1). A slow page that keeps arriving is not cut off:
/// 2.0.0 stopped every request 30 s after it started, even mid-page.
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(30);
/// Longest a page itself may take to arrive while data keeps coming
/// (2.0.1). Checked as the page arrives, so a stalled connection still
/// ends after [`IDLE_TIMEOUT`].
pub const PAGE_DEADLINE: Duration = Duration::from_secs(120);
/// Longest a style sheet, script or image may take (2.0.1).
pub const RESOURCE_DEADLINE: Duration = Duration::from_secs(30);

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
    /// The engine hit a bug on this page; the page was stopped.
    EngineCrash(String),
    /// Refused to protect the user (see [`check_request`]).
    Blocked(String),
    Other(String),
    /// In a room (3.4): a page's load led to another site, whose room has
    /// to load it.
    OtherSite(String),
}

impl NavError {
    /// Short heading for the error page.
    pub fn title(&self) -> &'static str {
        match self {
            NavError::InvalidAddress(_) => "That doesn't look like a web address",
            NavError::UnsupportedScheme(_) => "CoGgg can't open this kind of address",
            NavError::Dns(_) => "The server's address could not be found",
            NavError::Connection(_) => "CoGgg could not connect to the server",
            NavError::Tls(_) => "The secure connection failed",
            NavError::Timeout(_) => "The page took too long to arrive",
            NavError::TooManyRedirects => "Too many redirects",
            NavError::BadRedirect(_) => "The server sent a broken redirect",
            NavError::NotFound(_) => "Page not found",
            NavError::UnsupportedContent(_) => "CoGgg can't display this content",
            NavError::TooLarge => "The page is too large",
            NavError::Http(_) => "The server returned an error",
            NavError::EngineCrash(_) => "CoGgg stopped this page",
            NavError::Blocked(_) => "CoGgg blocked this for your safety",
            NavError::Other(_) => "The page could not be loaded",
            NavError::OtherSite(_) => "The page is on another site",
        }
    }
}

impl fmt::Display for NavError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NavError::InvalidAddress(a) => write!(f, "\"{a}\" is not a valid address."),
            NavError::UnsupportedScheme(s) => write!(
                f,
                "Addresses starting with \"{s}:\" are not supported. Use https://, http://, file:// or coggg://demo/."
            ),
            NavError::Dns(d) => write!(f, "DNS lookup failed: {d}"),
            NavError::Connection(d) => write!(f, "{d}"),
            NavError::Tls(d) => write!(
                f,
                "{d}. CoGgg checks every certificate and will not open a site whose certificate can't be verified."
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
                "The server sent \"{t}\", which CoGgg doesn't display. In the window, files like this are saved to your Downloads folder."
            ),
            NavError::TooLarge => write!(f, "It is larger than CoGgg reads."),
            NavError::Http(c) => write!(f, "HTTP status {c} with an empty response."),
            NavError::EngineCrash(d) => write!(f, "{d}"),
            NavError::Blocked(d) => write!(f, "{d}"),
            NavError::Other(d) => write!(f, "{d}"),
            NavError::OtherSite(d) => write!(f, "It continues at {d}."),
        }
    }
}

/// Set for `--web-tests` only: names that end in `.test`, which no real site
/// can have, are this computer, where the tests' server is.
static TEST_NAMES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn use_test_names() {
    TEST_NAMES.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// Whether a name is one of the tests' server, which is on this computer.
pub(crate) fn is_test_name(host: &str) -> bool {
    TEST_NAMES.load(std::sync::atomic::Ordering::Relaxed)
        && host.ends_with(".test")
        && !host.starts_with("nonexistent.")
}

/// The addresses of `host:port`.
pub(crate) fn resolve(host: &str) -> std::io::Result<Vec<std::net::SocketAddr>> {
    use std::net::ToSocketAddrs;
    let (name, port) = host.rsplit_once(':').unwrap_or((host, "443"));
    if is_test_name(name) {
        let port = port.parse().map_err(std::io::Error::other)?;
        return Ok(vec![([127, 0, 0, 1], port).into()]);
    }
    // Names below `localhost` are this computer's too, whoever answers
    // questions about names (5.0).
    if let Some((name, port)) = host.rsplit_once(':') {
        let below = name.trim_end_matches('.').to_ascii_lowercase();
        if let (true, Ok(port)) = (below.ends_with(".localhost"), port.parse()) {
            let own = [
                std::net::IpAddr::from([127, 0, 0, 1]),
                std::net::Ipv6Addr::LOCALHOST.into(),
            ];
            return Ok(own.map(|ip| (ip, port).into()).to_vec());
        }
    }
    host.to_socket_addrs().map(Iterator::collect)
}

/// Whether the page at `from` may open or load `to` at all (2.2).
///
/// A web page never reaches files on the computer or CoGgg's own pages
/// (settings, history), whether by a link, a script, a form, an image or a
/// server's redirect. A local file may use other files and the web. Only
/// CoGgg's own pages may use everything.
pub fn check_reach(from: &Url, to: &Url) -> Result<(), NavError> {
    let ok = match (from.scheme(), to.scheme()) {
        ("coggg", _) => true,
        ("file", "coggg") => false,
        // What an extension lets pages have is up to it.
        (_, SCHEME) => true,
        (SCHEME, "file" | "coggg") => false,
        ("file", _) => true,
        (_, "file" | "coggg") => false,
        _ => true,
    };
    if ok {
        return Ok(());
    }
    Err(NavError::Blocked(if to.scheme() == "file" {
        "A website tried to open a file on this computer. Websites are not allowed to do that."
            .into()
    } else {
        "A page tried to open one of CoGgg's own pages. Type the address yourself to open it."
            .into()
    }))
}

/// Check a file a page wants (style sheet, script, image) before asking for
/// it, and give the address to use: [`check_reach`], no reaching into the
/// local network from the internet, and `http:` files of an `https:` page
/// are asked for over `https:` so nobody on the way can change them.
fn check_subresource(page: &Url, mut to: Url) -> Result<Url, NavError> {
    check_reach(page, &to)?;
    if matches!(page.scheme(), "http" | "https") && matches!(to.scheme(), "http" | "https") {
        let private = crate::scriptnet::is_private_host(&to);
        if private && !crate::scriptnet::is_private_host(page) {
            return Err(NavError::Blocked(
                "A page on the internet can't load files from your own network.".into(),
            ));
        }
        if page.scheme() == "https" && to.scheme() == "http" && !private {
            let _ = to.set_scheme("https");
        }
    }
    Ok(to)
}

/// Turn what the user typed into a URL.
pub fn parse_address(input: &str) -> Result<Url, NavError> {
    let s = input.trim();
    if s.is_empty() {
        return Err(NavError::InvalidAddress(String::new()));
    }
    if let Ok(u) = Url::parse(s) {
        match u.scheme() {
            "http" | "https" | "file" | "coggg" | SCHEME => return Ok(u),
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
        // Devices on your own network rarely have certificates.
        let local = Url::parse(&format!("http://{s}")).is_ok_and(|u| {
            crate::scriptnet::is_private_host(&u)
                || u.host_str().is_some_and(|h| h.ends_with(".home"))
        });
        let scheme = if local { "http" } else { "https" };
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
    /// What the server or the page said it is written in.
    pub encoding: &'static charset::Encoding,
    /// Set when the response was saved to the downloads folder instead of
    /// being read (`body` is then empty).
    pub download: Option<crate::downloads::DownloadInfo>,
    /// Who may show it in a frame.
    pub frame_rules: FrameRules,
    /// What the server was told of where the request came from.
    pub referer: Option<String>,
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
    /// Set when the response was saved to the downloads folder.
    pub download: Option<crate::downloads::DownloadInfo>,
    /// Who may show it in a frame.
    pub frame_rules: FrameRules,
    /// What the server was told of where the request came from.
    pub referer: Option<String>,
}

/// How one request should treat cookies and the cache.
#[derive(Clone, Debug, Default)]
pub struct FetchOptions {
    /// The page the request is made for. Cookies are only sent and stored
    /// when the request goes to the same site (third-party cookies are
    /// blocked). `None` means a top-level navigation.
    pub first_party: Option<Url>,
    /// The page whose link, form or script started this navigation; `None`
    /// when the user did (address bar, bookmark, Reload). Servers are told
    /// where a form comes from, and `SameSite` cookies stay behind when it
    /// was another site.
    pub initiator: Option<Asker>,
    /// What the server may know of the page, if an element or a script says
    /// something else than its page.
    pub policy: Option<Policy>,
    /// What this very request says in `Referer` (set for each hop).
    pub referer: Option<String>,
    /// The page's encoding, for a style sheet or script that names none.
    pub encoding: Option<&'static charset::Encoding>,
    /// Revalidate cached responses even when they are fresh (Reload).
    pub reload: bool,
    /// Send a POST with this body instead of a GET (a form submission).
    pub post: Option<PostData>,
    /// For [`crate::load_page_for`]: the page is in a frame.
    pub framed: Option<Arc<Framed>>,
    /// Its text is here already (`srcdoc`); the address is that of the page
    /// that wrote it.
    pub text: Option<Arc<str>>,
    /// What its links go by then.
    pub base: Option<Url>,
    /// What it is for, as service workers are told: `document`, `style` …
    pub destination: &'static str,
    /// What the element that brings a script or sheet says of it (3.9).
    pub own: Own,
    /// The policies of the page that wrote `text`.
    pub csp: Option<Arc<Csp>>,
    /// How service workers call the page that is loaded.
    pub new_client: String,
    /// For [`crate::load_page_for`]: shows the page while it is still
    /// arriving (4.0).
    pub early: Option<ShowEarly>,
    /// Hears of a page's bytes as they come.
    pub arrivals: Option<crate::early::Listener>,
}

/// Takes what there is of a page so far (see [`crate::early`]).
#[derive(Clone)]
pub struct ShowEarly(pub crate::early::Show);

impl std::fmt::Debug for ShowEarly {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("ShowEarly")
    }
}

/// The body of a POST request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PostData {
    pub content_type: String,
    pub body: Vec<u8>,
    /// Files chosen by the user that go into the body (3.8): where in it,
    /// and the window's number for each. Their contents aren't in `body`.
    pub uploads: Vec<(u64, u64)>,
}

/// A [`PostData`] as it goes between processes.
pub type WirePost = (String, crate::wire::Bytes, Vec<(u64, u64)>);

impl PostData {
    pub fn wire(self) -> WirePost {
        (
            self.content_type,
            crate::wire::Bytes(self.body),
            self.uploads,
        )
    }

    pub fn unwire((content_type, body, uploads): WirePost) -> PostData {
        PostData {
            content_type,
            body: body.0,
            uploads,
        }
    }
}

/// The sites to be reached only by `https`, in the profile.
const HSTS_FILE: &str = "https-only.txt";

/// Why something isn't loaded.
pub(crate) const AGAINST_POLICY: &str =
    "The site's own security policy (CSP) doesn't let its pages load this.";

/// State shared by every clone of a [`Fetcher`]: the cookie jar, the HTTP
/// cache and the profile (history and bookmarks).
#[derive(Debug)]
pub struct NetState {
    http: Http,
    /// What other sites have allowed scripts to ask, and until when.
    pub(crate) allowed: Mutex<HashMap<String, std::time::Instant>>,
    cookies: Mutex<CookieJar>,
    /// Sites to be reached only by `https`.
    hsts: Mutex<Hsts>,
    cache: Mutex<HttpCache>,
    profile: Mutex<ProfileData>,
    /// What private things are written with.
    seal: Seal,
    /// The profile whose cookies are kept, if they can be.
    cookie_dir: Option<PathBuf>,
    passkeys: Mutex<Passkeys>,
    safety: Safety,
    profile_dir: Option<PathBuf>,
    /// Where page loads that aren't displayable are saved; `None` shows an
    /// error page instead (headless runs, unless asked).
    download_dir: Mutex<Option<PathBuf>>,
    downloads: Mutex<Vec<crate::downloads::DownloadInfo>>,
    /// Downloads still arriving.
    active: Mutex<Vec<crate::downloads::Active>>,
    settings: Mutex<Settings>,
    storage: Mutex<SiteStorage>,
    databases: Databases,
    caches: Caches,
    extensions: Extensions,
    guide: OnceLock<Arc<dyn Guide>>,
    /// Whether page scripts run, so loading a page fetches them (2.0.1:
    /// with scripts off they aren't downloaded at all).
    scripts: std::sync::atomic::AtomicBool,
    /// In a room (3.4): who the network, cookies and site data are asked
    /// of instead.
    link: OnceLock<Linked>,
    /// In a room: its site, and whether the window keeps things on disk.
    room: OnceLock<(String, bool)>,
    /// In the window: its rooms, for `coggg://processes` (none in
    /// one-process mode).
    processes: Mutex<Option<Vec<crate::settings::ProcessRow>>>,
    /// What shows the window: the graphics card or the processor (3.7).
    drawing: Mutex<String>,
    /// Files the user chose to upload (3.8).
    picks: crate::uploads::Picks,
}

/// A [`Broker`] in a [`NetState`].
pub(crate) struct Linked(pub Arc<dyn Broker>);

impl fmt::Debug for Linked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Linked")
    }
}

/// Network access. Cheap to clone; safe to use from a background thread.
/// Clones share cookies, the cache and the profile.
#[derive(Clone)]
pub struct Fetcher {
    /// What the page whose requests these are lets servers know of it.
    pub(crate) policy: Policy,
    state: Arc<NetState>,
    /// How long a connection may stay silent ([`IDLE_TIMEOUT`] unless
    /// changed with [`Fetcher::with_idle_timeout`]).
    idle: Duration,
    /// Set for the pages in frames; see [`crate::framed`].
    pub(crate) framed: Option<Arc<Framed>>,
    /// The page or worker whose requests these are, if a service worker may
    /// have a say in them; see [`crate::clients`].
    pub(crate) client: Option<Arc<Client>>,
    /// What the page whose requests these are may load; see [`crate::csp`].
    pub(crate) csp: Option<Arc<Csp>>,
    /// Where the page being loaded keeps its style sheets and scripts, and
    /// whether this is for a page shown early.
    pub(crate) gathered: Option<(Arc<crate::early::Gathered>, bool)>,
}

/// What a [`Fetcher`] can be made from again, as long as somebody else has
/// one: for those that the profile itself holds on to.
#[derive(Clone)]
pub struct Seed {
    state: std::sync::Weak<NetState>,
    idle: Duration,
}

impl Seed {
    pub fn grow(&self) -> Option<Fetcher> {
        Some(Fetcher::build(self.state.upgrade()?, self.idle))
    }
}

impl Default for Fetcher {
    fn default() -> Self {
        Self::new()
    }
}

impl Fetcher {
    /// A fetcher that keeps cookies, cache and history in memory only.
    pub fn new() -> Fetcher {
        Fetcher::with_state(NetState {
            http: Http::default(),
            allowed: Default::default(),
            cookies: Mutex::new(CookieJar::new()),
            hsts: Default::default(),
            cache: Mutex::new(HttpCache::memory()),
            profile: Mutex::new(ProfileData::ephemeral()),
            seal: Seal::none(),
            cookie_dir: None,
            passkeys: Default::default(),
            safety: Default::default(),
            profile_dir: None,
            download_dir: Mutex::new(None),
            downloads: Mutex::new(Vec::new()),
            active: Mutex::new(Vec::new()),
            settings: Mutex::new(Settings::default()),
            storage: Default::default(),
            databases: Default::default(),
            caches: Default::default(),
            extensions: Default::default(),
            guide: OnceLock::new(),
            scripts: std::sync::atomic::AtomicBool::new(true),
            link: OnceLock::new(),
            processes: Mutex::new(None),
            drawing: Mutex::new(String::new()),
            picks: Default::default(),
            room: OnceLock::new(),
        })
    }

    /// A fetcher that keeps persistent cookies, the HTTP cache, history
    /// and bookmarks in the profile folder `dir`.
    pub fn with_profile(dir: &Path) -> Fetcher {
        let now = profile::now();
        profile::create_private_dir(dir);
        let own = profile::default_dir().is_some_and(|d| d == dir);
        let mut seal = Seal::of(dir, own);
        let jar = seal.read(dir, profile::COOKIES_FILE, Some(profile::OLD_COOKIES_FILE));
        let cookie_dir = match &jar {
            Ok(_) => seal.works().then(|| dir.to_path_buf()),
            Err(why) => {
                // Nothing is written over what can't be read.
                seal.trouble.get_or_insert_with(|| why.clone());
                None
            }
        };
        let jar = String::from_utf8(jar.unwrap_or_default()).unwrap_or_default();
        let jar = CookieJar::from_text(&jar, now);
        let hsts = std::fs::read_to_string(dir.join(HSTS_FILE)).unwrap_or_default();
        Fetcher::with_state(NetState {
            http: Http::default(),
            allowed: Default::default(),
            cookies: Mutex::new(jar),
            hsts: Mutex::new(Hsts::from_text(&hsts, now)),
            cache: Mutex::new(HttpCache::with_dir(&dir.join(profile::CACHE_DIR))),
            profile: Mutex::new(ProfileData::load(dir)),
            safety: Safety::in_dir(dir),
            passkeys: Mutex::new(Passkeys::load(dir, &seal)),
            seal,
            cookie_dir,
            profile_dir: Some(dir.to_path_buf()),
            download_dir: Mutex::new(None),
            downloads: Mutex::new(crate::downloads::load_list(dir)),
            active: Mutex::new(Vec::new()),
            settings: Mutex::new(Settings::load(dir)),
            storage: Mutex::new(SiteStorage::in_dir(dir.join("storage"))),
            databases: Databases::new(Some(dir.join("databases"))),
            caches: Caches::new(Some(dir.join("replies"))),
            extensions: Extensions::open(Some(dir.join("extensions"))),
            guide: OnceLock::new(),
            scripts: std::sync::atomic::AtomicBool::new(true),
            link: OnceLock::new(),
            processes: Mutex::new(None),
            drawing: Mutex::new(String::new()),
            picks: Default::default(),
            room: OnceLock::new(),
        })
    }

    fn with_state(state: NetState) -> Fetcher {
        Fetcher::build(Arc::new(state), IDLE_TIMEOUT)
    }

    fn build(state: Arc<NetState>, idle: Duration) -> Fetcher {
        Fetcher {
            policy: Policy::default(),
            state,
            idle,
            framed: None,
            client: None,
            csp: None,
            gathered: None,
        }
    }

    /// The same for a page with these policies.
    pub fn with_csp(&self, csp: Option<Arc<Csp>>) -> Fetcher {
        Fetcher {
            csp,
            ..self.clone()
        }
    }

    pub(crate) fn gathering(&self, all: &Arc<crate::early::Gathered>, early: bool) -> Fetcher {
        Fetcher {
            gathered: Some((all.clone(), early)),
            ..self.clone()
        }
    }

    pub fn csp(&self) -> Option<&Arc<Csp>> {
        self.csp.as_ref()
    }

    /// A fetcher for a room (3.4): cookies, the cache, site data and the
    /// network are the window's, asked for through `link`. Nothing is kept
    /// on disk.
    pub fn for_room(link: Arc<dyn Broker>, site: &str, keeps: bool) -> Fetcher {
        let files = |store: &'static str| -> Option<crate::databases::FilesOf> {
            let link = link.clone();
            let f: crate::databases::FilesOf = Arc::new(move |key: &str| {
                Arc::new(crate::broker::RoomFiles {
                    link: link.clone(),
                    store,
                    key: key.to_string(),
                }) as Arc<dyn crate::sitefiles::SiteFiles>
            });
            keeps.then_some(f)
        };
        let f = Fetcher::with_state(NetState {
            http: Http::default(),
            allowed: Default::default(),
            cookies: Mutex::new(CookieJar::new()),
            hsts: Default::default(),
            cache: Mutex::new(HttpCache::memory()),
            profile: Mutex::new(ProfileData::ephemeral()),
            seal: Seal::none(),
            cookie_dir: None,
            passkeys: Default::default(),
            safety: Default::default(),
            profile_dir: None,
            download_dir: Mutex::new(None),
            downloads: Mutex::new(Vec::new()),
            active: Mutex::new(Vec::new()),
            settings: Mutex::new(Settings::default()),
            storage: Default::default(),
            databases: Databases::with_files(files("databases")),
            caches: Caches::with_files(files("replies")),
            extensions: Default::default(),
            guide: OnceLock::new(),
            scripts: std::sync::atomic::AtomicBool::new(true),
            link: OnceLock::new(),
            processes: Mutex::new(None),
            drawing: Mutex::new(String::new()),
            picks: Default::default(),
            room: OnceLock::new(),
        });
        let _ = f.state.link.set(Linked(link));
        let _ = f.state.room.set((site.to_string(), keeps));
        f
    }

    /// In a room: what the room's site keeps with the window, in `store`
    /// (`None` if nothing is kept on disk).
    pub fn room_files(&self, store: &'static str) -> Option<Arc<dyn crate::sitefiles::SiteFiles>> {
        let (site, keeps) = self.state.room.get()?;
        if !keeps {
            return None;
        }
        Some(Arc::new(crate::broker::RoomFiles {
            link: self.link()?.clone(),
            store,
            key: site.clone(),
        }))
    }

    /// In a room, the site it is for.
    pub fn room_site(&self) -> Option<&str> {
        self.state.room.get().map(|r| r.0.as_str())
    }

    /// The window that answers for this fetcher, in a room.
    pub fn link(&self) -> Option<&Arc<dyn Broker>> {
        self.state.link.get().map(|l| &l.0)
    }

    pub(crate) fn guide_cell(&self) -> &OnceLock<Arc<dyn Guide>> {
        &self.state.guide
    }

    pub fn seed(&self) -> Seed {
        Seed {
            state: Arc::downgrade(&self.state),
            idle: self.idle,
        }
    }

    /// The profile's folder, if it has one.
    pub fn profile_dir(&self) -> Option<&Path> {
        self.state.profile_dir.as_deref()
    }

    /// The same fetcher (sharing cookies, cache and profile) with another
    /// limit on how long a connection may stay silent. For tests and tools.
    pub fn with_idle_timeout(&self, idle: Duration) -> Fetcher {
        Fetcher::build(self.state.clone(), idle)
    }

    /// Turn fetching of page scripts on or off (the window's and the
    /// headless tools' JavaScript setting). Shared by all clones.
    pub fn set_scripts_enabled(&self, on: bool) {
        self.state
            .scripts
            .store(on, std::sync::atomic::Ordering::Relaxed);
    }

    pub fn scripts_enabled(&self) -> bool {
        let on = &self.state.scripts;
        on.load(std::sync::atomic::Ordering::Relaxed)
            && self.framed.as_ref().is_none_or(|f| f.scripts)
    }

    /// History and bookmarks.
    pub fn profile(&self) -> MutexGuard<'_, ProfileData> {
        self.state.profile.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn cookies(&self) -> MutexGuard<'_, CookieJar> {
        self.state.cookies.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn cache(&self) -> MutexGuard<'_, HttpCache> {
        self.state.cache.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Save non-displayable page loads (zips, PDFs, …) to `dir`.
    pub fn set_download_dir(&self, dir: Option<PathBuf>) {
        *self
            .state
            .download_dir
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = dir;
    }

    pub fn download_dir(&self) -> Option<PathBuf> {
        self.state
            .download_dir
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Finished downloads, oldest first.
    pub fn downloads(&self) -> Vec<crate::downloads::DownloadInfo> {
        self.state
            .downloads
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn start_download(&self, name: &str, total: Option<u64>) -> crate::downloads::Active {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let a = crate::downloads::Active::new(id, name, total);
        self.state
            .active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(a.clone());
        a
    }

    fn record_download(&self, d: &crate::downloads::DownloadInfo) {
        self.state
            .downloads
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(d.clone());
        if let Some(dir) = &self.state.profile_dir {
            crate::downloads::append_to_list(dir, d);
        }
    }

    /// `document.cookie` for a page (no `HttpOnly` cookies).
    pub fn script_cookies(&self, url: &Url) -> String {
        if let Some(link) = self.link() {
            let framed = self.framed.as_deref().map(Into::into);
            return match link.ask(Ask::Cookies {
                url: url.clone(),
                framed,
            }) {
                crate::broker::Answer::Text { text } => text,
                _ => String::new(),
            };
        }
        if !self.cookies_with(url) {
            return String::new();
        }
        self.cookies().script_view(url, profile::now())
    }

    /// A page script set `document.cookie`. Scripts can't create `HttpOnly`
    /// cookies; everything else follows the same rules as `Set-Cookie`.
    pub fn set_script_cookie(&self, url: &Url, value: &str) {
        if let Some(link) = self.link() {
            let framed = self.framed.as_deref().map(Into::into);
            link.ask(Ask::SetCookie {
                url: url.clone(),
                value: value.to_string(),
                framed,
            });
            return;
        }
        if !self.cookies_with(url) {
            return;
        }
        let stored = self
            .cookies()
            .store_from_script(url, value, profile::now())
            .is_ok();
        if stored {
            self.save_cookies();
        }
    }

    /// Fetch a script for a page (`opts.first_party`).
    pub fn fetch_script_with(&self, url: &Url, opts: &FetchOptions) -> Result<String, NavError> {
        self.fetch_script_at(url, opts).map(|f| f.1)
    }

    /// Like [`Fetcher::fetch_script_with`], with the address the script was
    /// found at in the end.
    pub fn fetch_script_at(
        &self,
        url: &Url,
        opts: &FetchOptions,
    ) -> Result<(Url, String), NavError> {
        let f = self.fetch_limited(url, MAX_SCRIPT_BYTES, ("script", "*/*"), opts)?;
        if f.status >= 400 {
            return Err(NavError::Http(f.status));
        }
        let text = charset::decode_part(&f.bytes, &f.content_type, opts.encoding);
        Ok((f.final_url, text))
    }

    /// Whether this fetcher writes to a profile folder.
    pub fn is_persistent(&self) -> bool {
        self.state.profile_dir.is_some()
    }

    /// What sites keep with `localStorage` and `sessionStorage`.
    pub fn storage(&self) -> MutexGuard<'_, SiteStorage> {
        self.state.storage.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The `localStorage` and `sessionStorage` of a page whose
    /// [`Fetcher::site_key`] is `key`, in tab `tab`. In a room (3.4) they
    /// start as the window has them.
    pub fn storage_of(&self, key: Option<String>, tab: u64) -> [crate::sitedata::StorageArea; 2] {
        let (Some(link), Some(k)) = (self.link(), key.as_ref()) else {
            return self.storage().of(key, tab);
        };
        let known = self.storage().holds(k, tab);
        let areas = self.storage().of(key.clone(), tab);
        if !known {
            if let crate::broker::Answer::Pairs { local, session } = link.ask(Ask::Storage {
                key: k.clone(),
                tab,
            }) {
                let fill = |a: &crate::sitedata::StorageArea, all: Vec<(String, String)>| {
                    let mut a = a.lock().unwrap_or_else(|e| e.into_inner());
                    a.extend(all);
                };
                fill(&areas[0], local);
                fill(&areas[1], session);
            }
        }
        areas
    }

    /// A page in tab `tab` changed its storage. In a room the window gets
    /// what it holds now.
    pub fn storage_changed_in(&self, url: &Url, tab: u64) {
        let Some(link) = self.link() else {
            return self.storage_changed(url);
        };
        let Some(key) = self.site_key(url) else {
            return;
        };
        let areas = self.storage().of(Some(key.clone()), tab);
        for (i, area) in areas.iter().enumerate() {
            let all: Vec<(String, String)> = {
                let a = area.lock().unwrap_or_else(|e| e.into_inner());
                a.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
            };
            link.ask(Ask::StoragePut {
                key: key.clone(),
                tab: (i == 1).then_some(tab),
                all,
            });
        }
    }

    /// The page at `url` changed its `localStorage`: it is written a moment
    /// later, with all that changes until then.
    pub fn storage_changed(&self, url: &Url) {
        let site = self.site_key(url);
        if site.is_some_and(|s| self.storage().note_change(s)) {
            let me = self.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(400));
                me.storage().save();
            });
        }
    }

    /// What sites keep with IndexedDB.
    pub fn databases(&self) -> &Databases {
        &self.state.databases
    }

    /// What sites keep with the Cache interface.
    pub fn caches(&self) -> &Caches {
        &self.state.caches
    }

    /// The extensions there are, on or off.
    /// The window's rooms, as `coggg://processes` shows them.
    pub fn set_processes(&self, rows: Option<Vec<crate::settings::ProcessRow>>) {
        *self
            .state
            .processes
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = rows;
    }

    /// Keep files the user chose in a page of `site` (in the window).
    pub fn add_picks(
        &self,
        files: Vec<(std::path::PathBuf, String)>,
        site: &str,
    ) -> Vec<coggg_engine::forms::PickedFile> {
        self.state.picks.add(files, site)
    }

    /// Leave out of a form's body the files that weren't chosen in a page
    /// of `site` (from a room, which says which files it sends).
    pub fn keep_own_uploads(&self, post: &mut PostData, site: &str) {
        post.uploads
            .retain(|&(_, token)| self.state.picks.belongs(token, site));
    }

    /// Files chosen in the window: for [`crate::broker`].
    pub(crate) fn picks(&self) -> &crate::uploads::Picks {
        &self.state.picks
    }

    /// `len` bytes of a chosen file from `start`; in a room the window
    /// reads them.
    pub fn read_pick(&self, token: u64, start: u64, len: u64) -> Option<Vec<u8>> {
        match self.link() {
            Some(link) => match link.ask(Ask::Pick { token, start, len }) {
                crate::broker::Answer::File { bytes } => Some(bytes.0),
                _ => None,
            },
            None => self.state.picks.read(token, start, len),
        }
    }

    /// Say what shows the window, for `coggg://processes`.
    pub fn set_drawing(&self, what: &str) {
        *self.state.drawing.lock().unwrap_or_else(|e| e.into_inner()) = what.to_string();
    }

    pub fn drawing(&self) -> String {
        self.state
            .drawing
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn processes(&self) -> Option<Vec<crate::settings::ProcessRow>> {
        self.state
            .processes
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn extensions(&self) -> &Extensions {
        &self.state.extensions
    }

    /// Forget history, cookies and the cache (bookmarks are kept).
    pub fn clear_browsing_data(&self) {
        self.profile().clear_history();
        self.cookies().clear();
        self.hsts().clear();
        self.cache().clear();
        self.storage().clear();
        self.databases().clear();
        self.caches().clear();
        if let Some(g) = self.guide() {
            g.clear();
        }
        self.save_cookies();
        self.clear_download_list();
        if let Some(dir) = &self.state.profile_dir {
            let _ = std::fs::remove_dir_all(dir.join(crate::crash::REPORTS_DIR));
            let _ = std::fs::remove_file(dir.join(SESSION_FILE));
            let _ = std::fs::remove_file(dir.join(HSTS_FILE));
        }
    }

    /// Forget the list of downloads; the files stay.
    fn clear_download_list(&self) {
        self.state
            .downloads
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        if let Some(dir) = &self.state.profile_dir {
            let _ = std::fs::remove_file(dir.join(crate::downloads::DOWNLOADS_FILE));
        }
    }

    /// Downloads still arriving, oldest first.
    pub fn active_downloads(&self) -> Vec<crate::downloads::Active> {
        self.state
            .active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// The settings now in use.
    pub fn settings(&self) -> Settings {
        self.state
            .settings
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Use and keep other settings.
    pub fn set_settings(&self, s: Settings) {
        if let Some(dir) = &self.state.profile_dir {
            s.save(dir);
        }
        self.set_scripts_enabled(s.javascript);
        crate::looks::set(&s.theme);
        *self
            .state
            .settings
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = s;
    }

    /// The open tabs, kept for the next start: the window's size, then one
    /// address per line with the active one marked.
    pub fn save_session(&self, text: &str) {
        if let Some(dir) = &self.state.profile_dir {
            profile::write_private(&dir.join(SESSION_FILE), text);
        }
    }

    pub fn load_session(&self) -> Option<String> {
        let dir = self.state.profile_dir.as_ref()?;
        std::fs::read_to_string(dir.join(SESSION_FILE)).ok()
    }

    /// One of CoGgg's own pages other than the demo; `post` is what a
    /// button on it sent. Web pages can't get here (see [`check_reach`]).
    fn own_page(&self, host: &str, url: &Url, post: Option<&PostData>) -> Option<Step> {
        let sent: Vec<(String, String)> = post
            .map(|p| {
                url::form_urlencoded::parse(&p.body)
                    .map(|(k, v)| (k.into_owned(), v.into_owned()))
                    .collect()
            })
            .unwrap_or_default();
        let value = |k: &str| sent.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
        let html = match host {
            "newtab" | "history" | "bookmarks" => {
                if host == "history" {
                    if value("action") == Some("clear") {
                        self.profile().clear_history();
                    }
                    if let Some((time, u)) = value("forget").and_then(|v| v.split_once(' ')) {
                        self.profile().remove_visit(time.parse().unwrap_or(0), u);
                    }
                }
                if let Some(u) = value("remove").filter(|_| host == "bookmarks") {
                    self.profile().remove_bookmark(u);
                }
                if let Some(p) = post.filter(|_| host == "bookmarks") {
                    if let Some(said) = self.import_bookmarks(p, value("from")) {
                        let html = self.profile().bookmarks_html(Some(&said));
                        return Some(Step::ok("text/html", html.as_bytes()));
                    }
                }
                let s = self.settings();
                let html = self
                    .profile()
                    .internal_page_with(host, s.search_engine().0)?;
                if host == "newtab" && !self.is_persistent() {
                    html.replacen("<section class=\"card\" id=\"welcome\">", PRIVATE_NOTE, 1)
                } else {
                    html
                }
            }
            "settings" => {
                let note = match (post, value("action")) {
                    (Some(_), Some("clear")) => {
                        self.clear_browsing_data();
                        Some(Ok(
                            "Cleared history, cookies, the cache and the list of downloads.",
                        ))
                    }
                    (Some(_), None) => {
                        let mut s = self.settings();
                        match s.apply_form(&sent) {
                            Ok(()) => {
                                self.set_settings(s);
                                Some(Ok("Saved."))
                            }
                            Err(e) => {
                                return Some(Step::ok(
                                    "text/html",
                                    self.settings()
                                        .page_html(Some(Err(&e)), self.seal(), &self.list_status())
                                        .as_bytes(),
                                ))
                            }
                        }
                    }
                    _ => None,
                };
                self.settings()
                    .page_html(note, self.seal(), &self.list_status())
            }
            "go" => {
                // The new tab page's box.
                let q = url
                    .query_pairs()
                    .find(|(k, _)| k == "q")
                    .map(|(_, v)| v.into_owned())
                    .unwrap_or_default();
                let to = self
                    .settings()
                    .resolve_input(&q)
                    .map_or_else(|_| "coggg://newtab".to_string(), |u| u.to_string());
                return Some(Step::Redirect(to, 302, None));
            }
            "downloads" => {
                match value("action") {
                    Some("folder") => {
                        if let Some(d) = self.download_dir() {
                            crate::downloads::open_folder(&d);
                        }
                    }
                    Some("clear") => self.clear_download_list(),
                    _ => {}
                }
                crate::downloads::list_page_html(&self.downloads(), &self.active_downloads())
            }
            "extensions" => {
                let all = self.extensions();
                let named = |id: &str| {
                    let e = all.list().into_iter().find(|e| e.id == id);
                    e.map_or(String::new(), |e| e.name.clone())
                };
                let note = if let Some(p) = value("path") {
                    Some(all.add(p).map(|e| format!("Added {}.", e.name)))
                } else if let Some(id) = value("remove") {
                    let name = named(id);
                    all.remove(id);
                    Some(Ok(format!("Removed {name}.")))
                } else if let Some(id) = value("on") {
                    all.switch(id, true);
                    None
                } else if let Some(id) = value("off") {
                    all.switch(id, false);
                    None
                } else if let Some(id) = value("reload") {
                    Some(all.reload(id).map(|_| format!("Read {} again.", named(id))))
                } else {
                    if let Some((id, what)) = value("allow").and_then(|v| v.split_once(' ')) {
                        if let Some(e) = all.list().iter().find(|e| e.id == id) {
                            e.allow(what, true);
                        }
                    }
                    None
                };
                crate::extensions::list_html(all, note)
            }
            "warning" => {
                if let Some(to) = value("open").and_then(|t| Url::parse(t).ok()) {
                    self.state.safety.trust(&to);
                    return Some(Step::Redirect(to.into(), 302, None));
                }
                let q = |k: &str| {
                    let mut all = url.query_pairs();
                    all.find(|(n, _)| n == k).map(|(_, v)| v.into_owned())
                };
                let to = q("to").and_then(|t| Url::parse(&t).ok())?;
                crate::safety::warning_html(&to, q("like").as_deref())
            }
            "passkeys" => {
                let mut p = self.passkeys();
                if let Some(id) = value("remove") {
                    p.remove(id, self.seal());
                }
                if value("clear") == Some("all") {
                    p.clear(self.seal());
                }
                crate::passkeys::page_html(&p)
            }
            "help" => crate::settings::help_html(),
            "processes" => crate::settings::processes_html(&self.processes(), &self.drawing()),
            "licenses" => crate::settings::licenses_html(),
            _ => return None,
        };
        Some(Step::ok("text/html", html.as_bytes()))
    }

    fn list_status(&self) -> String {
        self.state.safety.status(&self.settings().dangers)
    }

    /// Whether going to `url` needs a warning: the page with it. An error if
    /// something that a page wants from there isn't to be loaded.
    fn danger(&self, url: &Url, destination: &str) -> Result<Option<Url>, NavError> {
        if !matches!(url.scheme(), "http" | "https") || self.state.safety.trusts(url) {
            return Ok(None);
        }
        let list = self.settings().dangers.clone();
        if self.state.safety.listed(url, &list) {
            if destination == "document" {
                return Ok(Some(crate::safety::warning(url, None)));
            }
            return Err(NavError::Blocked(
                "The site is on your list of dangerous sites.".into(),
            ));
        }
        if destination != "document" {
            return Ok(None);
        }
        let host = url.host_str().unwrap_or("");
        // Sites the user goes to: those bookmarked, and those seen on
        // several days.
        let mine = || {
            let p = self.profile();
            let host = |u: &str| Url::parse(u).ok()?.host_str().map(str::to_string);
            let mut days = std::collections::HashMap::new();
            for v in &p.visits {
                if let Some(h) = host(&v.url) {
                    let d: &mut (u64, u32) = days.entry(h).or_default();
                    if d.0 != v.time / 86400 {
                        *d = (v.time / 86400, d.1 + 1);
                    }
                }
            }
            let often = days.into_iter().filter(|(_, d)| d.1 >= 3).map(|(h, _)| h);
            let marked = p.bookmarks.iter().filter_map(|b| host(&b.url));
            marked.chain(often).collect()
        };
        let like = crate::safety::looks_like(host, mine);
        Ok(like.map(|l| crate::safety::warning(url, Some(&l))))
    }

    /// Take in the bookmarks that a form of `coggg://bookmarks` names: `from`
    /// one of [`crate::import::sources`], or a chosen file. What to say of it.
    fn import_bookmarks(&self, post: &PostData, from: Option<&str>) -> Option<String> {
        let (all, whose) = if let Some(from) = from {
            // By number, and its name so that it is still the same one.
            let (i, name) = from.split_once(' ')?;
            let s = crate::import::sources().into_iter().nth(i.parse().ok()?)?;
            if s.name != name {
                return None;
            }
            (crate::import::from_path(&s.file), s.name)
        } else if post.content_type.starts_with("multipart/") {
            let Some((_, token)) = post.uploads.first() else {
                return Some("Choose a file first.".into());
            };
            // Chosen in this window, in a page of CoGgg's own.
            if !self.state.picks.belongs(*token, "") {
                return None;
            }
            let b = self.state.picks.read(*token, 0, u64::MAX)?;
            (crate::import::from_bytes(&b), "the file".into())
        } else {
            return None;
        };
        Some(match all {
            Err(why) => format!("Nothing came from {whose}. {why}"),
            Ok(all) => {
                let (n, new) = (all.len(), self.profile().import_bookmarks(all));
                let s = if new == 1 { "" } else { "s" };
                match n - new {
                    0 => format!("Brought {new} bookmark{s} over from {whose}."),
                    _ if new == 0 => format!("You had everything from {whose} already."),
                    old => format!(
                        "Brought {new} bookmark{s} over from {whose}. You had {old} already."
                    ),
                }
            }
        })
    }

    /// Write down the cookies, which somebody changed.
    pub fn keep_cookies(&self) {
        self.save_cookies();
    }

    fn hsts(&self) -> MutexGuard<'_, Hsts> {
        self.state.hsts.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Whether `url` has to be reached by `https`.
    pub(crate) fn only_secure(&self, url: &Url) -> bool {
        self.hsts().covers(url, profile::now())
    }

    /// Take in what an answer from `url` says of that. Only of sites the
    /// user goes to: what others say could be used to know them again.
    pub(crate) fn learn_secure(&self, url: &Url, page: Option<&Url>, said: Option<&str>) {
        let Some(said) = said.filter(|_| page.is_none_or(|p| same_site(p, url))) else {
            return;
        };
        let mut all = self.hsts();
        if all.learn(url, said, profile::now()) {
            if let Some(dir) = &self.state.profile_dir {
                profile::write_private(&dir.join(HSTS_FILE), &all.to_text(profile::now()));
            }
        }
    }

    pub(crate) fn save_cookies(&self) {
        if let Some(dir) = &self.state.cookie_dir {
            // Held while writing: two pages finishing at once must not
            // leave the older list on disk.
            let jar = self.cookies();
            let text = jar.to_text(profile::now());
            let (seal, name) = (&self.state.seal, profile::COOKIES_FILE);
            seal.write(dir, name, text.as_bytes());
        }
    }

    /// The user's passkeys as they are on disk now: another CoGgg may have
    /// made one.
    pub fn passkeys(&self) -> MutexGuard<'_, Passkeys> {
        let p = &self.state.passkeys;
        let mut p = p.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(dir) = &self.state.profile_dir {
            *p = Passkeys::load(dir, &self.state.seal);
        }
        p
    }

    /// What private things of the profile are written with.
    pub fn seal(&self) -> &Seal {
        &self.state.seal
    }

    /// A request to `url` as this fetcher sends it: for the site `partition`,
    /// and wanted with `urgency`.
    pub(crate) fn to_send<'a>(
        &self,
        method: &'a str,
        url: &'a Url,
        partition: &Url,
        urgency: u8,
    ) -> Request<'a> {
        let loopback = match url.host() {
            Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
            Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
            Some(url::Host::Domain(d)) => d == "localhost" || is_test_name(d),
            None => false,
        };
        Request {
            method,
            url,
            headers: vec![("User-Agent".into(), USER_AGENT.into())],
            body: None,
            partition: crate::cookies::site_of(partition.host_str().unwrap_or("")),
            urgency,
            connect_timeout: CONNECT_TIMEOUT.min(self.idle.max(Duration::from_millis(100))),
            idle: self.idle,
            proxied: !loopback,
            known: &[],
        }
    }

    pub(crate) fn client_http(&self) -> &Http {
        &self.state.http
    }

    pub(crate) fn state(&self) -> &NetState {
        &self.state
    }

    /// Fetch a document, following redirects.
    pub fn fetch(&self, url: &Url) -> Result<Fetched, NavError> {
        self.fetch_with(url, &FetchOptions::default())
    }

    /// Fetch a document with explicit cookie and cache options.
    pub fn fetch_with(&self, url: &Url, opts: &FetchOptions) -> Result<Fetched, NavError> {
        let f = self.fetch_limited(
            url,
            MAX_PAGE_BYTES,
            ("document", "text/html,text/plain;q=0.9,*/*;q=0.1"),
            opts,
        )?;
        let (body, encoding) = charset::decode_page(&f.bytes, &f.content_type);
        Ok(Fetched {
            requested: f.requested,
            final_url: f.final_url,
            redirects: f.redirects,
            status: f.status,
            content_type: f.content_type,
            body,
            encoding,
            download: f.download,
            frame_rules: f.frame_rules,
            referer: f.referer,
        })
    }

    /// Fetch a style sheet (smaller size limit).
    pub fn fetch_stylesheet(&self, url: &Url) -> Result<String, NavError> {
        self.fetch_stylesheet_with(url, &FetchOptions::default())
    }

    /// Fetch a style sheet for a page (`opts.first_party`).
    pub fn fetch_stylesheet_with(
        &self,
        url: &Url,
        opts: &FetchOptions,
    ) -> Result<String, NavError> {
        let f = self.fetch_limited(url, MAX_SHEET_BYTES, ("style", "text/css,*/*;q=0.1"), opts)?;
        if f.status >= 400 {
            return Err(NavError::Http(f.status));
        }
        Ok(charset::decode_part(
            &f.bytes,
            &f.content_type,
            opts.encoding,
        ))
    }

    /// Fetch an image's bytes with the same redirect and TLS policy as
    /// pages, reading at most `limit` bytes.
    pub fn fetch_bytes(&self, url: &Url, limit: u64) -> Result<FetchedBytes, NavError> {
        self.fetch_bytes_with(url, limit, &FetchOptions::default())
    }

    /// Fetch an image for a page (`opts.first_party`).
    pub fn fetch_bytes_with(
        &self,
        url: &Url,
        limit: u64,
        opts: &FetchOptions,
    ) -> Result<FetchedBytes, NavError> {
        self.fetch_limited(
            url,
            limit,
            (
                "image",
                "image/avif,image/webp,image/png,image/jpeg,image/gif,image/svg+xml,image/*;q=0.8,*/*;q=0.1",
            ),
            opts,
        )
    }

    fn fetch_limited(
        &self,
        url: &Url,
        limit: u64,
        (destination, accept): (&'static str, &str),
        opts: &FetchOptions,
    ) -> Result<FetchedBytes, NavError> {
        let opts = &FetchOptions {
            destination: match opts.destination {
                "" => destination,
                d => d,
            },
            ..opts.clone()
        };
        let requested = url.clone();
        let mut current = url.clone();
        let mut redirects = Vec::new();
        // A POST's body goes with the first request; after a redirect the
        // request becomes a GET (as browsers do for 301, 302 and 303), except
        // for 307 and 308, which repeat the POST.
        let mut post = opts.post.clone();
        // Where the server is told a form comes from: the page it was on,
        // and nowhere in particular once another site has passed it on.
        let mut origin = opts
            .initiator
            .as_ref()
            .map_or_else(|| "null".into(), |p| p.site_text());
        // The page it comes from, and how much of its address is told.
        let asker = match (&opts.initiator, &opts.first_party) {
            (Some(a), _) => Some(a.clone()),
            (None, Some(page)) => Some(Asker {
                url: page.clone(),
                policy: self.policy,
            }),
            _ => None,
        };
        let mut policy = opts
            .policy
            .or(asker.as_ref().map(|a| a.policy))
            .unwrap_or_default();
        loop {
            if let Some(page) = &opts.first_party {
                current = check_subresource(page, current)?;
                let kind = crate::csp::Kind::of_destination(opts.destination);
                if let (Some(csp), Some(kind)) = (&self.csp, kind) {
                    if csp.upgrades()
                        && current.scheme() == "http"
                        && !crate::scriptnet::is_private_host(&current)
                    {
                        current = secured(&current);
                    }
                    if !csp.allows(kind, &current, !redirects.is_empty(), &opts.own) {
                        return Err(NavError::Blocked(AGAINST_POLICY.into()));
                    }
                }
            }
            // A form that changes the settings of a router or a program on
            // this computer; a redirect can lead there too.
            if let (Some(page), Some(_)) = (&opts.initiator, &post) {
                let private = crate::scriptnet::is_private_host;
                if matches!(page.scheme(), "http" | "https") && private(&current) && !private(page)
                {
                    return Err(NavError::Blocked(
                        "A website tried to send a form to a device on your own network. Websites on the internet are not allowed to do that.".into(),
                    ));
                }
            }
            let opts = &FetchOptions {
                post: post.clone(),
                referer: asker.as_ref().and_then(|a| policy.header(&a.url, &current)),
                ..opts.clone()
            };
            let hop = self.one_hop(
                &current,
                limit,
                accept,
                opts,
                &origin,
                redirects.len(),
                redirects.last(),
            )?;
            let step = match hop {
                HopResult::Step(s) => s,
                // An extension sends the request somewhere else.
                HopResult::Go(to) => {
                    if redirects.len() >= MAX_REDIRECTS {
                        return Err(NavError::TooManyRedirects);
                    }
                    // In a room the window goes on with another site.
                    if self.link().is_some()
                        && opts.destination == "document"
                        && crate::broker::room_site(&to) != crate::broker::room_site(url)
                    {
                        return Err(NavError::OtherSite(to.to_string()));
                    }
                    redirects.push(current);
                    current = to;
                    continue;
                }
            };
            match step {
                Step::Redirect(location, status, changed) => {
                    policy = changed.unwrap_or(policy);
                    if !matches!(status, 307 | 308) {
                        post = None;
                    }
                    if redirects.len() >= MAX_REDIRECTS {
                        return Err(NavError::TooManyRedirects);
                    }
                    let next = current.join(&location).map_err(|_| {
                        NavError::BadRedirect(format!("Redirect to an invalid address: {location}"))
                    })?;
                    // A server may only send CoGgg to another web address.
                    if matches!(current.scheme(), "http" | "https")
                        && !matches!(next.scheme(), "http" | "https")
                    {
                        return Err(NavError::Blocked(format!(
                            "The server tried to redirect to a \"{}:\" address.",
                            next.scheme()
                        )));
                    }
                    // A room loads only its own site's pages: the window
                    // moves the tab, or the frame, to the next site's room.
                    let top = matches!(opts.destination, "document" | "iframe");
                    if self.link().is_some()
                        && top
                        && crate::broker::room_site(&next) != crate::broker::room_site(url)
                    {
                        return Err(NavError::OtherSite(next.to_string()));
                    }
                    if next.site() != current.site() && current.site_text() != origin {
                        origin = "null".into();
                    }
                    redirects.push(current);
                    current = next;
                }
                Step::Done {
                    status,
                    content_type,
                    body,
                    frame_rules,
                } => {
                    if status < 400 && !crate::csp::is_whole(&opts.own.integrity, &body) {
                        return Err(NavError::Blocked(
                            "The file isn't the one the page expects (its integrity is wrong)."
                                .into(),
                        ));
                    }
                    return Ok(FetchedBytes {
                        requested,
                        final_url: current,
                        redirects,
                        status,
                        content_type,
                        bytes: body,
                        download: None,
                        frame_rules,
                        referer: opts.referer.clone(),
                    });
                }
                Step::Downloaded(d) => {
                    return Ok(FetchedBytes {
                        requested,
                        final_url: current,
                        redirects,
                        status: 200,
                        content_type: d.content_type.clone(),
                        bytes: Vec::new(),
                        download: Some(d),
                        frame_rules: Default::default(),
                        referer: None,
                    })
                }
            }
        }
    }

    /// One request without following redirects: what extensions say, the
    /// site's service worker, then the network, the cache or a file. In a
    /// room (3.4) the window does all but the service worker.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn one_hop(
        &self,
        current: &Url,
        limit: u64,
        accept: &str,
        opts: &FetchOptions,
        origin: &str,
        hops: usize,
        from: Option<&Url>,
    ) -> Result<HopResult, NavError> {
        let post = opts.post.as_ref();
        if current.scheme() == "blob" {
            return self.own_object(current, limit, opts).map(HopResult::Step);
        }
        if let Some(link) = self.link() {
            if let Some(s) = self.by_service_worker(current, limit, accept, opts, hops) {
                return s.map(HopResult::Step);
            }
            return match current.scheme() {
                "http" | "https" | "file" | SCHEME => {
                    let ask = Ask::Hop {
                        url: current.clone(),
                        limit,
                        accept: accept.to_string(),
                        opts: Opts::of(opts),
                        origin: origin.to_string(),
                        hops: hops as u32,
                        from: from.cloned(),
                    };
                    match &opts.arrivals {
                        Some(l) => crate::broker::hop_by_parts(&**link, ask, current, &*l.0),
                        None => link.ask(ask),
                    }
                    .into_step()
                }
                "data" => fetch_data(current, limit).map(HopResult::Step),
                "about" if current.path() == "blank" => {
                    Ok(HopResult::Step(Step::ok("text/html", b"")))
                }
                s => Err(NavError::UnsupportedScheme(s.to_string())),
            };
        }
        if let Some(warning) = self.danger(current, opts.destination)? {
            return Ok(HopResult::Go(warning));
        }
        // Extensions may keep a request from being sent, or send it
        // somewhere else.
        let verdict = self.judged(current, opts, hops);
        if verdict.block {
            return Err(NavError::Blocked(match verdict.tracker {
                true => "CoGgg blocks this tracker. Settings can let trackers through.".into(),
                false => "An extension keeps this from being loaded.".into(),
            }));
        }
        if let Some(to) = verdict.go.clone() {
            return Ok(HopResult::Go(to));
        }
        let answered = self.by_service_worker(current, limit, accept, opts, hops);
        let step = match answered {
            Some(s) => s,
            None => match current.scheme() {
                "coggg" => match current.host_str() {
                    Some("update") => {
                        let asked = current.query_pairs().any(|(k, v)| k == "check" && v == "1");
                        let result = if asked {
                            match Url::parse(&crate::updates::api_url()) {
                                Ok(api) => crate::updates::check(self, &api),
                                Err(_) => crate::updates::Check::Failed(
                                    "The update address is not valid.".into(),
                                ),
                            }
                        } else {
                            crate::updates::Check::NotChecked
                        };
                        let html = crate::updates::page_html(&result);
                        Ok(Step::ok("text/html", html.as_bytes()))
                    }
                    host => match host.and_then(|h| self.own_page(h, current, post)) {
                        Some(step) => Ok(step),
                        None => bundled::get(current, post),
                    },
                },
                SCHEME => self.extension_file(current, opts, from),
                "file" => fetch_file(current, limit),
                "data" => fetch_data(current, limit),
                "about" if current.path() == "blank" => Ok(Step::ok("text/html", b"")),
                "http" if self.only_secure(current) => {
                    Ok(Step::Redirect(secured(current).to_string(), 307, None))
                }
                "http" | "https" => self.fetch_http(current, limit, accept, opts, origin, &verdict),
                s => Err(NavError::UnsupportedScheme(s.to_string())),
            },
        }?;
        Ok(HopResult::Step(step))
    }

    /// What a page of the same site made itself (`URL.createObjectURL`).
    fn own_object(&self, url: &Url, limit: u64, opts: &FetchOptions) -> Result<Step, NavError> {
        let page = opts.first_party.as_ref().or(opts.initiator.as_deref());
        let found = page.and_then(|p| {
            let site = self.asking(p).site_text();
            coggg_engine::objects::find(url.as_str(), &site)
        });
        let Some(o) = found else {
            return Err(NavError::Other("there is nothing at this address".into()));
        };
        if o.bytes.len() as u64 > limit {
            return Err(NavError::TooLarge);
        }
        Ok(Step::ok(&o.kind, &o.bytes))
    }

    /// What extensions think of a request.
    fn judged(&self, url: &Url, opts: &FetchOptions, hops: usize) -> Verdict {
        if hops > 0 && opts.first_party.is_none() && url.scheme() == SCHEME {
            return Verdict::default();
        }
        let kind = match opts.destination {
            "document" => "main_frame",
            "iframe" => "sub_frame",
            "style" => "stylesheet",
            "script" | "image" | "font" => opts.destination,
            _ => "other",
        };
        let by = opts.first_party.as_ref().or(opts.initiator.as_deref());
        self.judge(&Question {
            url,
            kind,
            method: if opts.post.is_some() { "POST" } else { "GET" },
            by: by.or(self.client.as_ref().map(|c| &c.url)),
        })
    }

    /// What becomes of a request: CoGgg blocks trackers if Settings say
    /// so (5.4), then extensions have their say.
    pub fn judge(&self, q: &Question) -> Verdict {
        let trackers = self
            .state
            .settings
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .block_trackers;
        if trackers && crate::trackers::blocks(q) {
            return Verdict {
                block: true,
                tracker: true,
                ..Verdict::default()
            };
        }
        self.extensions().judge(q)
    }

    /// A file of an extension. `from` is what led here, if anything did.
    fn extension_file(
        &self,
        url: &Url,
        opts: &FetchOptions,
        from: Option<&Url>,
    ) -> Result<Step, NavError> {
        let by = opts.first_party.as_ref().or(opts.initiator.as_deref());
        // Where a rule of the extension itself leads is up to the extension.
        let by = by.filter(|_| from.is_none());
        match self.extensions().file(url, by) {
            Some((kind, b)) => Ok(Step::ok(kind, &b)),
            None => Err(NavError::Blocked(
                "There is no such file, or its extension doesn't give it to pages.".into(),
            )),
        }
    }

    /// Ask the site's service worker, if there is one that has a say.
    fn by_service_worker(
        &self,
        url: &Url,
        limit: u64,
        accept: &str,
        opts: &FetchOptions,
        hops: usize,
    ) -> Option<Result<Step, NavError>> {
        let page = !opts.new_client.is_empty();
        let by = if page {
            self.controller_of(url)
        } else if hops == 0 && matches!(url.scheme(), "http" | "https") {
            self.client.as_ref().and_then(|c| c.controller())
        } else {
            None
        }?;
        let mut headers = vec![("accept".to_string(), accept.to_string())];
        if let Some(p) = &opts.post {
            headers.push(("content-type".into(), p.content_type.clone()));
        }
        let (mode, credentials) = match opts.destination {
            "document" | "iframe" => ("navigate", "include"),
            "font" => ("cors", "same-origin"),
            _ => ("no-cors", "include"),
        };
        let wanted = Wanted {
            url: url.to_string(),
            method: if opts.post.is_some() { "POST" } else { "GET" }.into(),
            headers,
            body: opts.post.as_ref().map(|p| p.body.clone()),
            how: How {
                mode: mode.into(),
                redirect: if page { "manual" } else { "follow" }.into(),
                credentials: credentials.into(),
                cache: if opts.reload { "no-cache" } else { "default" }.into(),
                destination: opts.destination.into(),
                referrer: opts.referer.clone().unwrap_or_default(),
                policy: opts.policy.unwrap_or(self.policy).name().into(),
            },
            client: self.client.as_ref().map_or("", |c| &c.id).to_string(),
            resulting: opts.new_client.clone(),
            reload: opts.reload,
        };
        let r = match self.whole_answer(&*by, wanted, limit)? {
            Ok(r) => r,
            Err(e) => {
                let why = format!("The site's service worker gave no page: {e}");
                return Some(Err(NavError::Other(why)));
            }
        };
        let header = |n: &str| {
            let one = r.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(n));
            one.map(|(_, v)| v.as_str())
        };
        if matches!(r.status, 301 | 302 | 303 | 307 | 308) {
            if let Some(to) = header("location") {
                return Some(Ok(Step::Redirect(to.trim().to_string(), r.status, None)));
            }
        }
        let content_type = match r.content_type.as_str() {
            "" => header("content-type").unwrap_or("text/html"),
            t => t,
        };
        Some(Ok(Step::Done {
            status: r.status,
            content_type: content_type.to_ascii_lowercase(),
            frame_rules: FrameRules::from_headers(
                header("x-frame-options"),
                header("content-security-policy"),
            ),
            body: r.body,
        }))
    }

    fn fetch_http(
        &self,
        url: &Url,
        limit: u64,
        accept: &str,
        opts: &FetchOptions,
        origin: &str,
        verdict: &Verdict,
    ) -> Result<Step, NavError> {
        let now = profile::now();
        // Cache: a fresh entry needs no network; a stale one with a
        // validator becomes a conditional request.
        // A POST is never answered from the cache, and makes any cached
        // copy of the address stale.
        let cached = if opts.post.is_some() {
            self.cache().remove(url.as_str());
            None
        } else {
            self.cache().lookup(url.as_str())
        };
        if let Some(c) = &cached {
            if c.is_fresh(now) && !opts.reload {
                return cached_step(c, limit, &self.state);
            }
        }
        // Third-party cookies are blocked: only a request for the page's own
        // site (or a top-level navigation) sends or stores cookies.
        let cookies_allowed = opts
            .first_party
            .as_ref()
            .is_none_or(|fp| same_site(fp, url))
            && self.cookies_with(url);
        let sent_by = match &opts.initiator {
            Some(page) if !same_site(page, url) => {
                if opts.post.is_some() {
                    SentBy::OtherSitePost
                } else {
                    SentBy::OtherSite
                }
            }
            _ => SentBy::SameSite,
        };
        // A page may keep arriving for longer than a style sheet or script.
        let page_load = accept.starts_with("text/html");
        let deadline = if page_load {
            PAGE_DEADLINE
        } else {
            RESOURCE_DEADLINE
        };
        let started = std::time::Instant::now();
        let method = if opts.post.is_some() { "POST" } else { "GET" };
        let partition = opts
            .framed
            .as_ref()
            .and_then(|f| f.around.last())
            .or(opts.first_party.as_ref())
            .unwrap_or(url);
        let mut req = self.to_send(method, url, partition, urgency(opts, accept));
        let mut set = |n: &str, v: &str| req.headers.push((n.into(), v.into()));
        if let Some(p) = &opts.post {
            set("Content-Type", &p.content_type);
            set("Origin", origin);
        }
        set("Accept", accept);
        set("Accept-Language", "en");
        if let Some(r) = &opts.referer {
            set("Referer", r);
        }
        if cookies_allowed {
            if let Some(h) = self.cookies().header_for_request(url, now, sent_by) {
                set("Cookie", &h);
            }
        }
        if let Some(c) = cached.as_ref().filter(|c| c.has_validator()) {
            if let Some(e) = &c.etag {
                set("If-None-Match", e);
            }
            if let Some(lm) = &c.last_modified {
                set("If-Modified-Since", lm);
            }
        }
        for (name, how) in &verdict.headers[0] {
            // What the connection itself needs is not theirs to change.
            if !matches!(&**name, "host" | "content-length" | "connection") {
                if !matches!(how, Header::Append(_)) {
                    req.headers.retain(|(n, _)| !n.eq_ignore_ascii_case(name));
                }
                if let Header::Set(v) | Header::Append(v) = how {
                    req.headers.push((name.clone(), v.clone()));
                }
            }
        }
        // Chosen files go into the body as it is sent.
        // Chosen in this window (no site), or in a page of the site that
        // sends the form.
        let sender = opts.initiator.as_ref().map(|a| &a.url);
        let sent_by = |site: &str| {
            site.is_empty() || sender.is_some_and(|u| crate::broker::site_owns(site, u))
        };
        let whole = opts
            .post
            .as_ref()
            .map(|p| self.state.picks.body(&p.body, &p.uploads, sent_by));
        req.body = whole.as_deref();
        let sent = self.client_http().send(&req);
        let resp = sent.map_err(|e| explain(&e, url, self.idle))?;
        let status = resp.status;
        self.learn_secure(
            url,
            opts.first_party.as_ref(),
            resp.header("strict-transport-security"),
        );
        let set_cookies: Vec<String> = resp
            .all("set-cookie")
            .iter()
            .map(|s| s.to_string())
            .collect();
        if !set_cookies.is_empty() && cookies_allowed {
            {
                let mut jar = self.cookies();
                for sc in &set_cookies {
                    let _ = jar.store(url, sc, now);
                }
            }
            self.save_cookies();
        }
        let headers = cache::Headers {
            cache_control: resp.header("cache-control").map(str::to_string),
            pragma: resp.header("pragma").map(str::to_string),
            expires: resp.header("expires").map(str::to_string),
            date: resp.header("date").map(str::to_string),
            etag: resp.header("etag").map(str::to_string),
            last_modified: resp.header("last-modified").map(str::to_string),
            vary: resp.header("vary").map(str::to_string),
            set_cookie: !set_cookies.is_empty(),
        };
        if status == 304 {
            if let Some(c) = cached {
                let fresh = cache::policy(200, &headers, now).map_or(0, |p| p.fresh_secs);
                let refreshed = self.cache().refresh(&c.url, now + fresh, now).unwrap_or(c);
                return cached_step(&refreshed, limit, &self.state);
            }
        }
        if (300..400).contains(&status) && status != 304 {
            if let Some(loc) = resp.header("location") {
                let policy = Policy::from_headers(resp.all("referrer-policy"));
                return Ok(Step::Redirect(loc.trim().to_string(), status, policy));
            }
        }
        let content_type = resp
            .header("content-type")
            .unwrap_or("text/html")
            .to_ascii_lowercase();
        let gone = |n: &str| {
            let of = |h: &&(String, Header)| h.0 == n;
            let how = verdict.headers[1].iter().find(of);
            how.is_some_and(|h| h.1 == Header::Remove)
        };
        let some = |n: &str| if gone(n) { Vec::new() } else { resp.all(n) };
        let frame_rules =
            FrameRules::from_headers(some("x-frame-options"), some("content-security-policy"))
                .with_policy(Policy::from_headers(some("referrer-policy")));
        // A page load that isn't something CoGgg shows (or that the server
        // marks as an attachment) is streamed to the downloads folder.
        let disposition = resp.header("content-disposition").map(str::to_string);
        if accept.starts_with("text/html")
            && (200..300).contains(&status)
            && crate::downloads::is_download(&content_type, disposition.as_deref())
        {
            if let Some(dir) = self.download_dir() {
                let name =
                    crate::downloads::file_name_for(url, disposition.as_deref(), &content_type);
                let total = resp.length();
                let active = self.start_download(&name, total);
                let mut reader = resp.body;
                let saved = crate::downloads::save_with(
                    &mut reader,
                    &dir,
                    url,
                    &name,
                    &content_type,
                    now,
                    &active,
                );
                self.state
                    .active
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .retain(|a| a.id != active.id);
                let d = saved?;
                self.record_download(&d);
                return Ok(Step::Downloaded(d));
            }
        }
        let arrivals = opts.arrivals.as_ref().map(|l| &l.0);
        let arrivals = arrivals.filter(|_| crate::early::suits(status, &content_type));
        if let Some(a) = arrivals {
            a.begins(url, &content_type, &frame_rules);
        }
        let mut bytes = Vec::new();
        let mut reader = resp.body.take(limit + 1);
        let mut buf = [0u8; 16 * 1024];
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    bytes.extend_from_slice(&buf[..n]);
                    if let Some(a) = arrivals {
                        a.more(&buf[..n]);
                    }
                    // Silence is the connection's to notice; this is for a
                    // server that goes on for ever.
                    if started.elapsed() > deadline {
                        let e = std::io::Error::new(std::io::ErrorKind::TimedOut, "deadline");
                        return Err(body_error(
                            &e,
                            url,
                            bytes.len(),
                            started,
                            deadline,
                            self.idle,
                        ));
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => {
                    return Err(body_error(
                        &e,
                        url,
                        bytes.len(),
                        started,
                        deadline,
                        self.idle,
                    ))
                }
            }
        }
        if bytes.len() as u64 > limit {
            return Err(NavError::TooLarge);
        }
        match cache::policy(status, &headers, now).filter(|_| opts.post.is_none()) {
            Some(p) => self.cache().store(CachedResponse {
                url: url.to_string(),
                status,
                content_type: content_type.clone(),
                body: bytes.clone(),
                stored: now,
                fresh_until: now + p.fresh_secs,
                etag: p.etag,
                last_modified: p.last_modified,
                frame_rules: frame_rules.clone(),
            }),
            None => {
                if cached.is_some() {
                    self.cache().remove(url.as_str());
                }
            }
        }
        Ok(Step::Done {
            status,
            content_type,
            body: bytes,
            frame_rules,
        })
    }
}

fn cached_step(c: &CachedResponse, limit: u64, state: &NetState) -> Result<Step, NavError> {
    if c.body.len() as u64 > limit {
        return Err(NavError::TooLarge);
    }
    state.cache.lock().unwrap_or_else(|e| e.into_inner()).hits += 1;
    Ok(Step::Done {
        status: c.status,
        content_type: c.content_type.clone(),
        body: c.body.clone(),
        frame_rules: c.frame_rules.clone(),
    })
}

pub(crate) enum Step {
    /// Location and status, and what the servers after it may know of where
    /// the request comes from.
    Redirect(String, u16, Option<Policy>),
    /// Saved to the downloads folder.
    Downloaded(crate::downloads::DownloadInfo),
    Done {
        status: u16,
        content_type: String,
        body: Vec<u8>,
        frame_rules: FrameRules,
    },
}

impl Step {
    pub(crate) fn ok(content_type: &str, body: &[u8]) -> Step {
        Step::Done {
            status: 200,
            content_type: content_type.to_string(),
            body: body.to_vec(),
            frame_rules: Default::default(),
        }
    }
}

/// How soon a request's answer is wanted, for servers that send several at
/// once: 0 at once, 7 whenever there is time.
fn urgency(opts: &FetchOptions, accept: &str) -> u8 {
    match opts.destination {
        "document" | "style" => 0,
        _ if accept.starts_with("text/html") => 0,
        "script" => 1,
        "font" => 2,
        "image" => 5,
        _ => 3,
    }
}

/// An error of the network, in words for the page that says so.
fn explain(e: &HttpError, url: &Url, idle: Duration) -> NavError {
    let host = url.host_str().unwrap_or("").to_string();
    let detail = &e.text;
    match e.kind {
        Kind::Tls => NavError::Tls(format!(
            "Could not verify the identity of {host} ({detail})"
        )),
        Kind::ConnectTimeout => NavError::Timeout(format!(
            "CoGgg could not reach {host} within {} seconds. Your connection may be slow, or the site may be down.",
            CONNECT_TIMEOUT.min(idle).as_secs_f32().round()
        )),
        Kind::Dns => NavError::Dns(format!("no server found for \"{host}\"")),
        Kind::Connect => NavError::Connection(format!("Could not connect to {host}: {detail}")),
        Kind::Proxy => NavError::Connection(format!(
            "The network proxy refused the connection to {host}: {detail}"
        )),
        Kind::Timeout => NavError::Timeout(format!(
            "CoGgg connected to {host}, but it sent no answer for {} seconds.",
            idle.as_secs_f32().round()
        )),
        Kind::Broken => NavError::Other(format!("{host}: {detail}")),
    }
}

/// What went wrong while a response body was arriving. A pause longer than
/// [`IDLE_TIMEOUT`] or a page still arriving at its deadline is a timeout
/// that says how much had arrived; anything else is a broken connection.
fn body_error(
    e: &std::io::Error,
    url: &Url,
    received: usize,
    started: std::time::Instant,
    deadline: Duration,
    idle: Duration,
) -> NavError {
    let host = url.host_str().unwrap_or("the server");
    let kb = received.div_ceil(1024);
    let timed_out = matches!(
        e.kind(),
        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
    ) || e.to_string().to_ascii_lowercase().contains("timed out");
    if !timed_out {
        return NavError::Connection(format!(
            "The connection to {host} broke after {kb} KB had arrived: {e}"
        ));
    }
    if started.elapsed() + Duration::from_millis(500) >= deadline {
        NavError::Timeout(format!(
            "{host} was still sending after {} seconds ({kb} KB had arrived), so CoGgg stopped waiting. The connection is very slow.",
            deadline.as_secs()
        ))
    } else {
        NavError::Timeout(format!(
            "{host} stopped sending after {kb} KB: nothing arrived for {} seconds.",
            idle.as_secs_f32().round()
        ))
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
        "html" | "htm" => "text/html",
        "xhtml" | "xht" => "application/xhtml+xml",
        "css" => "text/css",
        "js" | "mjs" => "text/javascript",
        "txt" | "md" | "rs" | "toml" | "json" => "text/plain",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "svg" => "image/svg+xml",
        "bmp" => "image/bmp",
        "ico" => "image/x-icon",
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "wav" => "audio/wav",
        "ogg" | "oga" => "audio/ogg",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "wasm" => "application/wasm",
        _ => "application/octet-stream",
    };
    Ok(Step::ok(ct, &bytes))
}

/// Decode a `data:[type][;base64],payload` URL (RFC 2397).
fn fetch_data(url: &Url, limit: u64) -> Result<Step, NavError> {
    let text = url.as_str();
    let rest = &text["data:".len()..];
    let (meta, payload) = rest
        .split_once(',')
        .ok_or_else(|| NavError::InvalidAddress("a data: URL without a comma".into()))?;
    let base64 = meta.to_ascii_lowercase().ends_with(";base64");
    let media = meta.split(';').next().unwrap_or("").trim();
    let content_type = if media.is_empty() {
        "text/plain".to_string()
    } else {
        media.to_ascii_lowercase()
    };
    let raw = percent_decode(payload);
    let body = if base64 {
        decode_base64(&raw)
            .ok_or_else(|| NavError::Other("the data: URL's base64 payload is damaged".into()))?
    } else {
        raw
    };
    if body.len() as u64 > limit {
        return Err(NavError::TooLarge);
    }
    Ok(Step::Done {
        status: 200,
        content_type,
        body,
        frame_rules: Default::default(),
    })
}

pub(crate) fn percent_decode(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let hex = std::str::from_utf8(&b[i + 1..i + 3]).ok();
            if let Some(v) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    out
}

pub(crate) fn decode_base64(input: &[u8]) -> Option<Vec<u8>> {
    let val = |c: u8| -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => (c - b'A') as u32,
            b'a'..=b'z' => (c - b'a') as u32 + 26,
            b'0'..=b'9' => (c - b'0') as u32 + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        })
    };
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for &c in input {
        if c.is_ascii_whitespace() || c == b'=' {
            continue;
        }
        acc = (acc << 6) | val(c)?;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

#[cfg(test)]
mod data_tests {
    use super::*;

    #[test]
    fn data_urls() {
        let get = |s: &str| match fetch_data(&Url::parse(s).unwrap(), 1 << 20).unwrap() {
            Step::Done {
                content_type, body, ..
            } => (content_type, body),
            _ => unreachable!(),
        };
        assert_eq!(
            get("data:,Hello%2C%20World"),
            ("text/plain".into(), b"Hello, World".to_vec())
        );
        assert_eq!(
            get("data:text/plain;base64,SGVsbG8="),
            ("text/plain".into(), b"Hello".to_vec())
        );
        assert_eq!(
            get("data:image/svg+xml;utf8,<svg xmlns='http://www.w3.org/2000/svg'/>").1,
            b"<svg xmlns='http://www.w3.org/2000/svg'/>".to_vec()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io;

    fn classify(e: io::Error) -> NavError {
        let url = Url::parse("http://slow.example/").unwrap();
        let e = HttpError::io(&e, "The connection broke");
        explain(&e, &url, Duration::from_secs(30))
    }

    #[test]
    fn a_timeout_is_recognized_by_its_kind_not_its_wording() {
        // What Windows says (error 10060).
        let windows = "A connection attempt failed because the connected party did not properly respond after a period \
                       of time. (os error 10060)";
        let e = classify(io::Error::new(io::ErrorKind::TimedOut, windows));
        assert!(matches!(e, NavError::Timeout(_)), "{e:?}");
        let e = classify(io::Error::new(io::ErrorKind::ConnectionReset, "reset"));
        assert!(!matches!(e, NavError::Timeout(_)), "{e:?}");
    }
}
