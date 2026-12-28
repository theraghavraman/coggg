//! What pages made themselves and gave an address: `URL.createObjectURL`
//! and its `blob:` addresses.
//!
//! The bytes stay here, in the process the page is in, for as long as the
//! page is there or until it takes the address back. Whoever loads one says
//! for which site: an address is only good for pages of the site it was made
//! by.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Most bytes one page may keep at addresses.
pub const MAX_PAGE_BYTES: usize = 512 * 1024 * 1024;
/// What was asked for before its address was taken back still arrives: it is
/// kept this long, if it isn't too much altogether.
const LINGER: Duration = Duration::from_secs(10);
const MAX_LINGERING: usize = 64 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq)]
pub struct Object {
    /// Its type, such as `text/javascript`; may be empty.
    pub kind: String,
    pub bytes: Arc<Vec<u8>>,
}

struct Kept {
    owner: u64,
    object: Object,
    /// When the page took the address back.
    gone: Option<Instant>,
}

#[derive(Default)]
struct All {
    at: HashMap<String, Kept>,
    /// How much each page keeps, so that nobody has to count.
    sizes: HashMap<u64, usize>,
    /// Addresses that were taken back, the first one first, and how much is
    /// at them altogether.
    going: VecDeque<String>,
    lingering: usize,
}

static ALL: Mutex<Option<All>> = Mutex::new(None);

fn all() -> MutexGuard<'static, Option<All>> {
    ALL.lock().unwrap_or_else(|e| e.into_inner())
}

impl All {
    fn remove(&mut self, address: &str) {
        let Some(k) = self.at.remove(address) else {
            return;
        };
        let len = k.object.bytes.len();
        if let Some(n) = self.sizes.get_mut(&k.owner) {
            *n -= len;
        }
        if k.gone.is_some() {
            self.lingering -= len;
        }
    }

    /// Those that nobody can be waiting for any more go.
    fn tidy(&mut self, now: Instant) {
        while let Some(first) = self.going.front() {
            let gone = self.at.get(first).and_then(|k| k.gone);
            let stays = gone.is_some_and(|t| now.duration_since(t) <= LINGER);
            if stays && self.lingering <= MAX_LINGERING {
                return;
            }
            if let Some(a) = self.going.pop_front() {
                self.remove(&a);
            }
        }
    }
}

/// Keep `object` for the page `owner` of the site `origin`. `name` is a new
/// name that can't be guessed. Returns the address; nothing is there if the
/// page keeps too much already.
pub fn keep(owner: u64, origin: &str, name: &str, object: Object) -> String {
    let address = format!("blob:{origin}/{name}");
    let mut all = all();
    let all = all.get_or_insert_default();
    let has = all.sizes.entry(owner).or_default();
    let len = object.bytes.len();
    if has.saturating_add(len) <= MAX_PAGE_BYTES {
        *has += len;
        let kept = Kept {
            owner,
            object,
            gone: None,
        };
        all.at.insert(address.clone(), kept);
    }
    address
}

fn bare(address: &str) -> &str {
    address.split('#').next().unwrap_or(address)
}

fn of_site(address: &str, origin: &str) -> bool {
    let rest = address.strip_prefix("blob:");
    let rest = rest.and_then(|r| r.strip_prefix(origin));
    rest.is_some_and(|r| r.starts_with('/'))
}

/// What a page of the site `origin` finds at `address`.
pub fn find(address: &str, origin: &str) -> Option<Object> {
    let kept = all();
    let kept = kept.as_ref()?.at.get(bare(address))?;
    of_site(address, origin).then(|| kept.object.clone())
}

/// Whether there is something for that site, and its address still counts.
pub fn is_there(address: &str, origin: &str) -> bool {
    let kept = all();
    let kept = kept.as_ref().and_then(|a| a.at.get(bare(address)));
    of_site(address, origin) && kept.is_some_and(|k| k.gone.is_none())
}

/// The site's page takes an address back.
pub fn take_back(address: &str, origin: &str) {
    let mut all = all();
    let Some(all) = all.as_mut().filter(|_| of_site(address, origin)) else {
        return;
    };
    let now = Instant::now();
    if let Some(k) = all.at.get_mut(address).filter(|k| k.gone.is_none()) {
        k.gone = Some(now);
        all.lingering += k.object.bytes.len();
        all.going.push_back(address.to_string());
    }
    all.tidy(now);
}

/// A page is gone, and what it kept with it.
pub fn forget(owner: u64) {
    let mut all = all();
    // Only what is there has a size.
    let Some(all) = all.as_mut().filter(|a| a.sizes.contains_key(&owner)) else {
        return;
    };
    let own = all.at.iter().filter(|(_, k)| k.owner == owner);
    let own: Vec<String> = own.map(|(a, _)| a.clone()).collect();
    for a in own {
        all.remove(&a);
    }
    all.sizes.remove(&owner);
    let All { at, going, .. } = all;
    going.retain(|a| at.contains_key(a));
}

/// The same as a `data:` address, which holds all of it: for places that no
/// `blob:` address goes to.
pub fn as_data(address: &str, origin: &str) -> Option<String> {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let o = find(address, origin)?;
    let kind = match o.kind.as_str() {
        "" => "application/octet-stream",
        k => k,
    };
    let mut out = format!("data:{kind};base64,");
    out.reserve(o.bytes.len().div_ceil(3) * 4);
    for c in o.bytes.chunks(3) {
        let n = c.iter().fold(0, |n, b| n << 8 | u32::from(*b)) << (8 * (3 - c.len()));
        for i in 0..4 {
            out.push(match i <= c.len() {
                true => DIGITS[(n >> (18 - 6 * i)) as usize & 63] as char,
                false => '=',
            });
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn object(kind: &str, b: &[u8]) -> Object {
        Object {
            kind: kind.into(),
            bytes: Arc::new(b.to_vec()),
        }
    }

    #[test]
    fn addresses_are_for_their_own_site_while_the_page_is_there() {
        let site = "https://a.test";
        let a = keep(1 << 50, site, "one", object("text/plain", b"hello"));
        assert_eq!(a, "blob:https://a.test/one");
        assert_eq!(find(&a, site).unwrap().bytes.as_slice(), b"hello");
        assert!(find(&format!("{a}#part"), site).is_some());
        for other in [
            "https://b.test",
            "https://a.tes",
            "http://a.test",
            "null",
            "",
        ] {
            assert!(find(&a, other).is_none(), "{other}");
            assert!(!is_there(&a, other), "{other}");
        }
        take_back(&a, "https://b.test");
        assert!(is_there(&a, site));
        // What was asked for just before still arrives.
        take_back(&a, site);
        assert!(!is_there(&a, site));
        assert!(find(&a, site).is_some());
        forget(1 << 50);
        assert!(find(&a, site).is_none());
    }

    #[test]
    fn a_page_keeps_only_so_much() {
        let (site, me) = ("https://much.test", 2 << 50);
        let half = Arc::new(vec![0; MAX_PAGE_BYTES / 2]);
        let put = |name: &str| {
            let bytes = half.clone();
            let kind = String::new();
            keep(me, site, name, Object { kind, bytes })
        };
        let all = [put("one"), put("two"), put("three")];
        assert!(is_there(&all[1], site) && !is_there(&all[2], site));
        // Taking back what is large makes room at once.
        take_back(&all[0], site);
        assert!(find(&all[0], site).is_none());
        assert!(is_there(&put("four"), site));
        forget(me);
    }

    #[test]
    fn many_small_ones_cost_little() {
        let (site, me) = ("https://many.test", 4 << 50);
        let begun = Instant::now();
        let name = |i: usize| i.to_string();
        let put = |i| keep(me, site, &name(i), object("", b"x"));
        let all: Vec<String> = (0..50_000).map(put).collect();
        for a in &all {
            take_back(a, site);
        }
        assert!(!is_there(&all[7], site) && find(&all[7], site).is_some());
        forget(me);
        assert!(find(&all[7], site).is_none());
        assert!(begun.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn as_data_addresses() {
        let (site, me) = ("https://data.test", 3 << 50);
        for (kind, b, want) in [
            ("text/html", &b"abc"[..], "data:text/html;base64,YWJj"),
            ("", b"ab", "data:application/octet-stream;base64,YWI="),
            ("a/b", b"a", "data:a/b;base64,YQ=="),
            ("a/b", b"", "data:a/b;base64,"),
            ("a/b", b"\xff\xfe\xfd\xfc", "data:a/b;base64,//79/A=="),
        ] {
            let a = keep(me, site, "x", object(kind, b));
            assert_eq!(as_data(&a, site).unwrap(), want);
        }
        forget(me);
    }
}
