//! Warnings about dangerous sites (5.0), worked out on this computer: no
//! address that the user opens is told to anybody.
//!
//! There are two reasons for one. The site is on a list of dangerous sites,
//! if the user has chosen one in `coggg://settings`: CoGgg fetches the whole
//! list once a day and looks in it here. Or the site's name only looks like
//! that of another: `paypa1.com`, or letters of another alphabet that look
//! the same.
//!
//! A page like that shows `coggg://warning` first; the user may go on.
//! Pictures, scripts and frames from listed sites aren't loaded at all.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;
use url::{Host, Url};

const LIST_FILE: &str = "dangerous.txt";
const MAX_LIST: u64 = 64 << 20;
const FRESH: Duration = Duration::from_secs(24 * 3600);
/// How often fetching it is tried when that fails.
const TRY_AGAIN: Duration = Duration::from_secs(1800);

/// Sites that others most often pretend to be. The user's bookmarks and the
/// sites they go to often count too.
const KNOWN: &[&str] = &[
    "google.com",
    "youtube.com",
    "facebook.com",
    "instagram.com",
    "whatsapp.com",
    "x.com",
    "twitter.com",
    "linkedin.com",
    "microsoft.com",
    "live.com",
    "office.com",
    "outlook.com",
    "apple.com",
    "icloud.com",
    "amazon.com",
    "amazon.in",
    "amazon.co.uk",
    "amazon.de",
    "netflix.com",
    "paypal.com",
    "ebay.com",
    "walmart.com",
    "yahoo.com",
    "github.com",
    "gitlab.com",
    "dropbox.com",
    "adobe.com",
    "telegram.org",
    "discord.com",
    "reddit.com",
    "wikipedia.org",
    "steampowered.com",
    "steamcommunity.com",
    "roblox.com",
    "spotify.com",
    "coinbase.com",
    "binance.com",
    "kraken.com",
    "metamask.io",
    "blockchain.com",
    "stripe.com",
    "chase.com",
    "wellsfargo.com",
    "bankofamerica.com",
    "citi.com",
    "americanexpress.com",
    "hsbc.com",
    "barclays.co.uk",
    "sbi.co.in",
    "onlinesbi.sbi",
    "hdfcbank.com",
    "icicibank.com",
    "axisbank.com",
    "kotak.com",
    "paytm.com",
    "phonepe.com",
    "flipkart.com",
    "irctc.co.in",
    "uidai.gov.in",
    "incometax.gov.in",
    "dhl.com",
    "fedex.com",
    "ups.com",
    "usps.com",
    "booking.com",
    "airbnb.com",
    "anthropic.com",
    "claude.ai",
    "openai.com",
    "chatgpt.com",
];

/// Letters that look like one of a to z, or like a digit that does.
const ALIKE: &[(char, &str)] = &[
    ('a', "аɑαạàáâãäåāăąǎ"),
    ('b', "ЬƄḅ"),
    ('c', "сϲçćĉċč"),
    ('d', "ԁɗđḍď"),
    ('e', "еҽẹèéêëēĕėęěё"),
    ('g', "ɡցĝğġģ"),
    ('h', "һհḥĥħ"),
    ('i', "іıɩιịìíîïĩīĭįї"),
    ('j', "јʝĵ"),
    ('k', "κкķḳ"),
    ('l', "ӏ1ⅼłĺļľḷ"),
    ('m', "мṃ"),
    ('n', "ոпṇñńņň"),
    ('o', "оοօ0ọòóôõöøōŏőσ"),
    ('p', "рρṗ"),
    ('q', "ԛգ"),
    ('r', "гṛŕŗř"),
    ('s', "ѕʂṣśŝşš"),
    ('t', "тτṭţťŧ"),
    ('u', "υսụùúûüũūŭůűųц"),
    ('v', "ѵνṿ"),
    ('w', "ԝωẉŵш"),
    ('x', "хχẋ"),
    ('y', "уүγỵýÿŷ"),
    ('z', "ᴢẓźżž"),
];

/// How a name looks at a glance.
fn glance(name: &str) -> String {
    let one = |c: char| {
        let like = ALIKE.iter().find(|(_, l)| l.contains(c));
        like.map_or(c, |(a, _)| *a)
    };
    let s: String = name.chars().map(one).collect();
    s.replace("rn", "m").replace("vv", "w")
}

/// The part of a host's name that somebody owns, as it is shown.
fn owned(host: &str) -> Option<String> {
    let own = psl::domain_str(host.trim_end_matches('.'))?;
    Some(idna::domain_to_unicode(own).0)
}

/// The site that `host` pretends to be, of `KNOWN` and the hosts `more`
/// gives (asked only when it may matter).
pub fn looks_like(host: &str, more: impl FnOnce() -> Vec<String>) -> Option<String> {
    let name = owned(host)?;
    let looks = glance(&name);
    if looks == name || KNOWN.contains(&name.as_str()) {
        // Nothing in it looks like something else.
        return None;
    }
    let known = KNOWN.iter().map(|k| k.to_string());
    let more = more().into_iter().filter_map(|h| owned(&h));
    // The user's own sites may be the ones with odd letters.
    let mut found = None;
    for k in known.chain(more) {
        if k == name {
            return None;
        }
        if found.is_none() && glance(&k) == looks {
            found = Some(k);
        }
    }
    found
}

/// A list of sites, or of single addresses there: the first eight bytes of
/// each one's SHA-256, in order.
#[derive(Debug, Default)]
struct List(Vec<u64>);

fn mark(s: &str) -> u64 {
    let d = ring::digest::digest(&ring::digest::SHA256, s.as_bytes());
    d.as_ref()[..8].iter().fold(0, |n, b| n << 8 | *b as u64)
}

/// An address without what comes after `?` or `#`.
fn plain(url: &Url) -> String {
    let host = url.host_str().unwrap_or("").trim_end_matches('.');
    let port = url.port().map_or(String::new(), |p| format!(":{p}"));
    format!("{host}{port}{}", url.path())
}

impl List {
    /// Lines with a name (`bad.example`), one from a hosts file (`0.0.0.0
    /// bad.example`), one for a blocker (`||bad.example^`) or an address
    /// (`https://bad.example/page`).
    fn read(text: &str) -> List {
        let mut l = Vec::new();
        for line in text.lines() {
            let line = line.split(" #").next().unwrap_or("").trim();
            if line.is_empty() || line.starts_with(['#', '!', '[', ';']) {
                continue;
            }
            if line.contains("://") {
                let Ok(u) = Url::parse(line) else { continue };
                match u.path() {
                    "/" => l.extend(u.host_str().map(mark)),
                    _ => l.push(mark(&plain(&u))),
                }
                continue;
            }
            let mut words = line.split_whitespace();
            let (first, second) = (words.next().unwrap_or(""), words.next());
            let name = match second {
                Some(n) if first.parse::<std::net::IpAddr>().is_ok() => n,
                Some(_) => continue,
                None => first,
            };
            let name = name.trim_start_matches("||").trim_start_matches("*.");
            let name = name.trim_end_matches('^').trim_end_matches('.');
            // Never a whole ending, such as "com", or this computer.
            let whole = |h: &str| psl::suffix_str(h) == Some(h) || !h.contains('.');
            if let Ok(Host::Domain(h)) = Host::parse(name) {
                if !whole(&h) {
                    l.push(mark(&h));
                }
            } else if let Ok(h @ (Host::Ipv4(_) | Host::Ipv6(_))) = Host::parse(name) {
                if name != "0.0.0.0" && !name.starts_with("127.") {
                    l.push(mark(&h.to_string()));
                }
            }
        }
        l.sort_unstable();
        l.dedup();
        l.shrink_to_fit();
        List(l)
    }

    fn has(&self, url: &Url) -> bool {
        if self.0.is_empty() {
            return false;
        }
        let there = |s: &str| self.0.binary_search(&mark(s)).is_ok();
        let Some(host) = url.host_str().map(|h| h.trim_end_matches('.')) else {
            return false;
        };
        if there(&plain(url)) || there(host) {
            return true;
        }
        // The sites it is part of.
        matches!(url.host(), Some(Host::Domain(_)))
            && host.match_indices('.').any(|(i, _)| there(&host[i + 1..]))
    }
}

/// What is known of dangerous sites here.
#[derive(Debug, Default)]
pub struct Safety {
    dir: Option<PathBuf>,
    list: Arc<RwLock<List>>,
    /// The list's address that is being used, when it was last tried, and
    /// what came of it.
    state: Arc<Mutex<State>>,
    busy: Arc<AtomicBool>,
    /// What the user opened in spite of the warning.
    trusted: Mutex<Vec<String>>,
}

#[derive(Debug, Default)]
struct State {
    from: Option<String>,
    tried: Option<std::time::Instant>,
    said: String,
}

impl Safety {
    pub fn in_dir(dir: &Path) -> Safety {
        Safety {
            dir: Some(dir.to_path_buf()),
            ..Safety::default()
        }
    }

    /// The user wants to go to `url` all the same, until CoGgg is closed.
    pub fn trust(&self, url: &Url) {
        let host = url.host_str().unwrap_or("").to_string();
        let mut t = self.trusted.lock().unwrap_or_else(|e| e.into_inner());
        if !t.contains(&host) {
            t.push(host);
        }
    }

    pub fn trusts(&self, url: &Url) -> bool {
        let t = self.trusted.lock().unwrap_or_else(|e| e.into_inner());
        url.host_str().is_some_and(|h| t.iter().any(|t| t == h))
    }

    /// Whether the list has it. `from` is the list's address in the
    /// settings, or empty.
    pub fn listed(&self, url: &Url, from: &str) -> bool {
        self.keep_fresh(from);
        !from.is_empty() && self.list.read().unwrap_or_else(|e| e.into_inner()).has(url)
    }

    /// How the list stands, for the settings.
    pub fn status(&self, from: &str) -> String {
        self.keep_fresh(from);
        let s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        s.said.clone()
    }

    /// Read the list, and fetch it when it is a day old, in the background.
    fn keep_fresh(&self, from: &str) {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let same = s.from.as_deref() == Some(from);
        if same && (from.is_empty() || s.tried.is_some_and(|t| t.elapsed() < TRY_AGAIN)) {
            return;
        }
        if self.busy.swap(true, Ordering::AcqRel) {
            return;
        }
        let file = self.dir.as_ref().map(|d| d.join(LIST_FILE));
        s.tried = Some(std::time::Instant::now());
        let first = s.from.is_none();
        if !same {
            s.from = Some(from.to_string());
            s.said = String::new();
            *self.list.write().unwrap_or_else(|e| e.into_inner()) = List::default();
        }
        if from.is_empty() {
            if let Some(f) = file.filter(|_| !first) {
                let _ = std::fs::remove_file(f);
            }
            self.busy.store(false, Ordering::Release);
            return;
        }
        if s.said.is_empty() {
            s.said = "Getting the list.".into();
        }
        drop(s);
        let (list, state, busy) = (self.list.clone(), self.state.clone(), self.busy.clone());
        let from = from.to_string();
        let work = move || {
            let said = fetch(&from, file.as_deref(), &list);
            state.lock().unwrap_or_else(|e| e.into_inner()).said = said;
            busy.store(false, Ordering::Release);
        };
        let made = std::thread::Builder::new()
            .name("coggg-list".into())
            .spawn(work);
        if made.is_err() {
            self.busy.store(false, Ordering::Release);
        }
    }
}

/// The file's first line says where it is from.
fn fetch(from: &str, file: Option<&Path>, list: &RwLock<List>) -> String {
    let put = |text: &str| {
        let l = List::read(text);
        let n = l.0.len();
        *list.write().unwrap_or_else(|e| e.into_inner()) = l;
        n
    };
    let head = format!("# from {from}\n");
    let mut had = None;
    if let Some(f) = file {
        if let Some(text) = std::fs::read_to_string(f)
            .ok()
            .filter(|t| t.starts_with(&head))
        {
            let n = put(&text);
            let age = std::fs::metadata(f).and_then(|m| m.modified());
            let age = age.ok().and_then(|t| t.elapsed().ok()).unwrap_or(FRESH);
            if age < FRESH {
                return format!("{n} sites and addresses are on it.");
            }
            had = Some(n);
        }
    }
    let old = |why: String| match had {
        Some(n) => format!("{n} sites and addresses are on it. There was no newer one: {why}"),
        None => format!("There is no list yet: {why}"),
    };
    // With nothing of the user's: no cookies, no cache, no page.
    let got = Url::parse(from).map_err(|e| e.to_string()).and_then(|u| {
        crate::Fetcher::new()
            .fetch_bytes(&u, MAX_LIST)
            .map_err(|e| e.to_string())
    });
    let b = match got {
        Ok(b) if b.status == 200 && b.final_url.scheme() == "https" => b.bytes,
        Ok(b) if b.status == 200 && crate::scriptnet::is_private_host(&b.final_url) => b.bytes,
        Ok(b) => return old(format!("the server said {}.", b.status)),
        Err(e) => return old(e),
    };
    let text = String::from_utf8_lossy(&b);
    if List::read(&text).0.is_empty() {
        return old("there are no sites in what came.".into());
    }
    let n = put(&text);
    if let Some(f) = file {
        crate::profile::write_private(f, &(head + &text));
    }
    format!("{n} sites and addresses are on it.")
}

/// `coggg://warning?to=…`: where a dangerous page would be.
pub fn warning(to: &Url, like: Option<&str>) -> Url {
    let mut u = Url::parse("coggg://warning/").expect("an address");
    u.query_pairs_mut().append_pair("to", to.as_str());
    if let Some(l) = like {
        u.query_pairs_mut().append_pair("like", l);
    }
    u
}

pub fn warning_html(to: &Url, like: Option<&str>) -> String {
    use crate::profile::{esc, page};
    let host = to.host_str().unwrap_or("");
    let (title, why) = match like {
        Some(l) => (
            format!("This is not {}", esc(l)),
            format!(
                "The address <b>{}</b> looks like <b>{}</b> at a glance, but it is another site. Pages like that often ask for your password.",
                esc(host),
                esc(l)
            ),
        ),
        None => (
            "This site is on the list of dangerous sites".to_string(),
            format!(
                "The list you chose in the settings names <b>{}</b>. Sites on it often steal passwords or install harmful programs.",
                esc(host)
            ),
        ),
    };
    let real = like.map_or(String::new(), |l| {
        format!(
            "<p><a href=\"https://{0}/\" id=\"real\">Go to {0}</a></p>",
            esc(l)
        )
    });
    page(
        "Warning",
        &format!(
            "<section class=\"card\"><h2>{title}</h2><p>{why}</p>{real}<p><a href=\"coggg://newtab\" id=\"leave\">Leave</a></p><form method=\"post\" action=\"coggg://warning\"><button name=\"open\" value=\"{}\" class=\"small\" id=\"open\">Open it anyway</button></form></section>",
            esc(to.as_str())
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    #[test]
    fn names_that_look_like_others() {
        let mine = || vec!["myb4nk.example".to_string(), "blog.modern.dev".into()];
        let like = |url: &str| looks_like(u(url).host_str().unwrap(), mine);
        for (fake, real) in [
            ("https://paypa1.com/", "paypal.com"),
            ("https://login.g00gle.com/", "google.com"),
            // Cyrillic letters.
            ("https://www.аррӏе.com/", "apple.com"),
            ("https://micrоsоft.com/", "microsoft.com"),
            ("https://rnicrosoft.com/", "microsoft.com"),
            ("https://hdfcḅank.com/", "hdfcbank.com"),
            ("https://xn--80ak6aa92e.com/", "apple.com"),
        ] {
            assert_eq!(like(fake).as_deref(), Some(real), "{fake}");
        }
        for good in [
            "https://paypal.com/",
            "https://www.google.com/",
            "https://1password.com/",
            "https://пример.рф/",
            "https://bücher.example/",
            "https://modern.dev/",
            "https://0x0.st/",
            "https://k0tak.example.com/",
            "http://192.168.0.1/",
            "http://localhost/",
            "https://learn.org/",
        ] {
            assert_eq!(like(good), None, "{good}");
        }
    }

    #[test]
    fn a_list_in_any_of_its_forms() {
        let l = List::read(
            "# a comment\n0.0.0.0 bad.example.com\n127.0.0.1\tlocalhost\n0.0.0.0 0.0.0.0\nworse.example.org # why\n||ads.example.net^\n*.wild.example.net\nhttp://shared.example.com/evil/page?x=1\nhttps://whole.example.com/\ncom\nco.in\ntwo words\n10.1.2.3\n",
        );
        for bad in [
            "https://bad.example.com/x",
            "https://a.b.bad.example.com/",
            "http://worse.example.org:8080/",
            "https://ads.example.net/",
            "https://x.wild.example.net/",
            "http://shared.example.com/evil/page?y=2#z",
            "http://whole.example.com/any",
            "http://10.1.2.3/",
            "https://bad.example.com./",
        ] {
            assert!(l.has(&u(bad)), "{bad}");
        }
        for good in [
            "https://example.com/",
            "https://notbad.example.com/",
            "https://shared.example.com/",
            "http://shared.example.com/evil/other",
            "http://localhost/",
            "https://a.co.in/",
        ] {
            assert!(!l.has(&u(good)), "{good}");
        }
    }
}
