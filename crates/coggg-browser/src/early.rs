//! Showing a page while it is still arriving (4.0).
//!
//! A page used to be shown once all of it, and every style sheet and script
//! it starts with, had come. On a slow connection that is a long look at an
//! empty window, while most of the text is already here.
//!
//! [`Early`] is told of the page's bytes as they come. When loading takes
//! longer than [`FIRST`], a thread of its own builds a page of what there is
//! so far and shows it, and does so again now and then as more arrives.
//! Such a page:
//!
//! * has all the style sheets that its text so far names: nobody sees it
//!   without its styles;
//! * runs no scripts and loads no pictures: that is for the whole page,
//!   which takes its place;
//! * is only shown when there is something to see.
//!
//! What it had to fetch is kept in [`Gathered`], where the whole page finds
//! it, so nothing is asked for twice, and style sheets and scripts are on
//! their way before the page has ended.

use crate::framed::FrameRules;
use crate::{clients, csp, Fetcher, NavError, Page, Sub, SubResult};
use crate::{FetchOptions, PARALLEL_FETCHES, SUBRESOURCE_WAIT};
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use url::Url;

/// How long a page may take before what there is of it is shown.
pub const FIRST: Duration = Duration::from_millis(250);

/// Takes a page to show until the whole one has come.
pub type Show = Arc<dyn Fn(Page) + Send + Sync>;

/// Hears of a page's bytes as they come (see [`FetchOptions::arrivals`]).
pub trait Arrivals: Send + Sync {
    /// The server began to answer, with a page.
    fn begins(&self, url: &Url, content_type: &str, rules: &FrameRules);
    fn more(&self, bytes: &[u8]);
}

/// Something that hears of a page's bytes.
#[derive(Clone)]
pub struct Listener(pub Arc<dyn Arrivals>);

impl std::fmt::Debug for Listener {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("Listener")
    }
}

/// Whether an answer is a page that can be shown bit by bit.
pub(crate) fn suits(status: u16, content_type: &str) -> bool {
    let kind = content_type.split(';').next().unwrap_or("").trim();
    (200..300).contains(&status) && kind.eq_ignore_ascii_case("text/html")
}

// ------------------------------------------------------------ what was fetched

/// A style sheet or script, and all that decides how it is asked for.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) struct Key(String);

/// The style sheets and scripts of a page that is loading.
#[derive(Default)]
pub(crate) struct Gathered {
    now: Mutex<Gathering>,
    news: Condvar,
}

#[derive(Default)]
struct Gathering {
    /// `None` while it is on its way.
    all: HashMap<Key, SubResult>,
    waiting: VecDeque<(Key, Sub, Fetcher, FetchOptions)>,
    working: usize,
    /// The whole page has been read and waits for them.
    waited: bool,
    over: bool,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Gathered {
    /// Ask for `subs`, except those asked for already.
    pub(crate) fn want(
        self: &Arc<Self>,
        fetcher: &Fetcher,
        subs: Vec<Sub>,
        opts: &FetchOptions,
    ) -> Vec<Key> {
        let mut now = lock(&self.now);
        let mut keys = Vec::new();
        for sub in subs {
            let (Sub::Sheet(url, policy, own) | Sub::Script(url, policy, own)) = &sub;
            let kind = matches!(sub, Sub::Script(..));
            let by = policy.unwrap_or(fetcher.policy);
            let key = Key(format!(
                "{kind} {url} {by:?} {own:?} {:?} {:?} {:?}",
                opts.encoding.map(|e| e.name()),
                opts.first_party.as_ref().map(Url::as_str),
                fetcher.csp()
            ));
            if !now.all.contains_key(&key) {
                now.all.insert(key.clone(), None);
                let job = (key.clone(), sub, fetcher.clone(), opts.clone());
                now.waiting.push_back(job);
                if now.working < PARALLEL_FETCHES {
                    now.working += 1;
                    let all = self.clone();
                    std::thread::spawn(move || all.work());
                }
            }
            keys.push(key);
        }
        keys
    }

    fn work(&self) {
        loop {
            let job = {
                let mut now = lock(&self.now);
                match now.waiting.pop_front().filter(|_| !now.over) {
                    Some(job) => job,
                    None => {
                        now.working -= 1;
                        return;
                    }
                }
            };
            let (key, sub, fetcher, opts) = job;
            let t = Instant::now();
            let (Sub::Sheet(_, policy, own) | Sub::Script(_, policy, own)) = &sub;
            let opts = FetchOptions {
                policy: *policy,
                own: own.clone(),
                ..opts
            };
            // Whatever goes wrong, those who wait hear of it.
            let got = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match &sub {
                Sub::Sheet(u, ..) => fetcher.fetch_stylesheet_with(u, &opts),
                Sub::Script(u, ..) => fetcher.fetch_script_with(u, &opts),
            }));
            let got = got.unwrap_or_else(|_| Err(NavError::Other("it could not be read".into())));
            lock(&self.now).all.insert(key, Some((got, t.elapsed())));
            self.news.notify_all();
        }
    }

    /// What came of `keys` once all are here, or `deadline` has passed.
    pub(crate) fn wait(&self, keys: &[Key], deadline: Instant) -> Vec<SubResult> {
        let mut now = lock(&self.now);
        loop {
            let here = |k: &Key| now.all.get(k).is_some_and(Option::is_some);
            let left = deadline.saturating_duration_since(Instant::now());
            if keys.iter().all(here) || left.is_zero() {
                return keys
                    .iter()
                    .map(|k| now.all.get(k).cloned().flatten())
                    .collect();
            }
            let waited = self.news.wait_timeout(now, left);
            now = waited.unwrap_or_else(|e| e.into_inner()).0;
        }
    }

    /// What an early page of the whole text is good for: `None` while the
    /// whole page may still do without waiting, `false` when it has all it
    /// waited for and is almost here.
    fn helps(&self) -> Option<bool> {
        let now = lock(&self.now);
        match (now.waited, now.over) {
            (_, true) => Some(false),
            (true, _) => Some(true),
            _ => None,
        }
    }

    /// Nothing more needs to be asked for. What is on its way still goes
    /// into the cache.
    pub(crate) fn end(&self) {
        let mut now = lock(&self.now);
        now.over = true;
        now.waiting.clear();
    }
}

// ---------------------------------------------------------- what has come so far

#[derive(Default)]
struct Coming {
    /// The page's address, its kind and what its server says of it.
    head: Option<(Url, String, FrameRules)>,
    bytes: Vec<u8>,
    /// All of it is here.
    whole: bool,
    /// The whole page is shown, or there is none.
    over: bool,
}

/// Shows a page bit by bit while it is loading.
pub(crate) struct Early {
    coming: Mutex<Coming>,
    news: Condvar,
    pub(crate) gathered: Arc<Gathered>,
}

impl Arrivals for Early {
    fn begins(&self, url: &Url, content_type: &str, rules: &FrameRules) {
        let mut c = lock(&self.coming);
        c.head = Some((url.clone(), content_type.to_string(), rules.clone()));
        c.bytes.clear();
        drop(c);
        self.news.notify_all();
    }

    fn more(&self, bytes: &[u8]) {
        let mut c = lock(&self.coming);
        let first = c.bytes.is_empty();
        c.bytes.extend_from_slice(bytes);
        drop(c);
        // Later ones are looked at when it is time to.
        if first {
            self.news.notify_all();
        }
    }
}

/// Ends the showing of early pages when loading ends, however it ends.
pub(crate) struct Ends(pub(crate) Arc<Early>);

impl Drop for Ends {
    fn drop(&mut self) {
        lock(&self.0.coming).over = true;
        self.0.news.notify_all();
        self.0.gathered.end();
    }
}

impl Early {
    /// Start to look out for a page that `fetcher` is about to load.
    pub(crate) fn start(fetcher: &Fetcher, show: Show) -> Ends {
        let early = Arc::new(Early {
            coming: Mutex::default(),
            news: Condvar::new(),
            gathered: Arc::default(),
        });
        let (own, fetcher) = (early.clone(), fetcher.clone());
        let _ = std::thread::Builder::new()
            .name("early page".into())
            // As deep as the thread that builds the whole page.
            .stack_size(STACK)
            .spawn(move || own.watch(&fetcher, &show));
        Ends(early)
    }

    /// All of the page's text is here.
    pub(crate) fn has_come(&self) {
        lock(&self.coming).whole = true;
        self.news.notify_all();
    }

    fn watch(&self, fetcher: &Fetcher, show: &Show) {
        let mut next = Instant::now() + FIRST;
        let mut pause = FIRST;
        let mut seen = (0, false);
        loop {
            let (url, kind, rules, bytes, whole) = {
                let mut c = lock(&self.coming);
                loop {
                    let helps = self.gathered.helps();
                    if c.over || seen.1 || helps == Some(false) {
                        return;
                    }
                    let left = next.saturating_duration_since(Instant::now());
                    let news = (c.bytes.len(), c.whole) != seen;
                    let news = news && (!c.whole || helps.is_some());
                    match &c.head {
                        Some((url, kind, rules)) if news && left.is_zero() => {
                            let (url, kind, rules) = (url.clone(), kind.clone(), rules.clone());
                            break (url, kind, rules, c.bytes.clone(), c.whole);
                        }
                        _ => {}
                    }
                    // `more` tells only of the first bytes.
                    let left = left.max(Duration::from_millis(50));
                    let waited = self.news.wait_timeout(c, left);
                    c = waited.unwrap_or_else(|e| e.into_inner()).0;
                }
            };
            seen = (bytes.len(), whole);
            let started = Instant::now();
            let bytes = if whole { &bytes[..] } else { sound(&bytes) };
            let built = crate::crash::guard("showing the page early", Some(&url), || {
                self.page(fetcher, &url, &kind, &rules, bytes)
            });
            // The whole page says what is wrong, if it is still wrong.
            let Ok(page) = built else { return };
            if !page.is_empty() {
                let c = lock(&self.coming);
                if c.over || self.gathered.helps() == Some(false) {
                    return;
                }
                // Told before the whole page can be: it has to wait here.
                show(page);
            }
            // A long page isn't built over and over while it arrives.
            pause = (pause * 3 / 2).max(started.elapsed() * 4);
            next = Instant::now() + pause;
        }
    }

    fn page(
        &self,
        fetcher: &Fetcher,
        url: &Url,
        kind: &str,
        rules: &FrameRules,
        bytes: &[u8],
    ) -> Page {
        let (text, encoding) = crate::charset::decode_page(bytes, kind);
        let behalf = clients::Behalf {
            framed: None,
            client: None,
            policy: rules.policy.unwrap_or_default(),
            csp: csp::Csp::new(&rules.csp, url),
        };
        let fetcher = fetcher.on_behalf(&behalf).gathering(&self.gathered, true);
        let mut page =
            crate::page_from_text(url, None, (&text, false), encoding, Some(&fetcher), false);
        page.scripts.clear();
        page.modules.clear();
        page.import_map = None;
        page.image_requests.clear();
        page.pending_note = None;
        page.status = Some(200);
        page
    }
}

/// Room for deeply nested pages, as the threads that load pages have.
const STACK: usize = 64 * 1024 * 1024;

/// `bytes` up to the last place where a page can be cut: not within a tag,
/// a character or the name of one, nor within a word.
fn sound(bytes: &[u8]) -> &[u8] {
    let end = match std::str::from_utf8(bytes) {
        // In the middle of a character.
        Err(e) if e.error_len().is_none() => e.valid_up_to(),
        _ => bytes.len(),
    };
    let bytes = &bytes[..end];
    let tag = bytes.iter().rposition(|&b| b == b'>').map_or(0, |i| i + 1);
    let word = bytes.iter().rposition(u8::is_ascii_whitespace).unwrap_or(0);
    // A tag that has begun and not ended.
    let open = bytes[tag..].iter().position(|&b| b == b'<');
    &bytes[..open.map_or(tag.max(word), |i| tag + i)]
}

/// Fetch a page's style sheets and scripts, up to [`PARALLEL_FETCHES`] at a
/// time, and wait at most `wait` for all of them. Results come back in the
/// order asked; `None` means still loading when the wait ended. Files that
/// finish later still go into the HTTP cache, so Reload gets them.
pub(crate) fn fetch(
    fetcher: &Fetcher,
    subs: Vec<Sub>,
    opts: &FetchOptions,
    wait: Duration,
) -> (Vec<SubResult>, Duration) {
    let started = Instant::now();
    if subs.is_empty() {
        return (Vec::new(), started.elapsed());
    }
    let (all, early) = match &fetcher.gathered {
        Some((all, early)) => (all.clone(), *early),
        None => (Arc::default(), false),
    };
    let sheets: Vec<bool> = subs.iter().map(|s| matches!(s, Sub::Sheet(..))).collect();
    let keys = all.want(fetcher, subs, opts);
    if !early {
        lock(&all.now).waited = true;
        let got = all.wait(&keys, started + wait);
        if fetcher.gathered.is_none() {
            all.end();
        }
        return (got, started.elapsed());
    }
    // An early page has no scripts, but doesn't do without its styles.
    let of_sheets: Vec<Key> = keys
        .into_iter()
        .zip(&sheets)
        .filter_map(|(k, sheet)| sheet.then_some(k))
        .collect();
    let mut got = all.wait(&of_sheets, started + SUBRESOURCE_WAIT).into_iter();
    let got = sheets
        .iter()
        .map(|&s| if s { got.next().flatten() } else { None });
    (got.collect(), started.elapsed())
}

#[cfg(test)]
mod tests {
    use super::sound;

    #[test]
    fn a_page_is_cut_where_nothing_is_broken() {
        let cut = |s: &str| String::from_utf8(sound(s.as_bytes()).to_vec()).unwrap();
        assert_eq!(cut("<p>one two thr"), "<p>one two");
        assert_eq!(cut("<p>one</p><a href=\"x y"), "<p>one</p>");
        assert_eq!(cut("<p>one</p>"), "<p>one</p>");
        assert_eq!(cut("<p>a &am"), "<p>a");
        assert_eq!(cut("<p>"), "<p>");
        assert_eq!(cut("<ht"), "");
        // Half of an é.
        assert_eq!(sound(b"<p>a b \xc3"), b"<p>a b");
        // Another encoding: not cut short at its first letter.
        assert_eq!(sound(b"<p>caf\xe9 au lait"), b"<p>caf\xe9 au");
    }
}
