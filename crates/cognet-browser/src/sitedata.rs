//! What sites keep with `localStorage` and `sessionStorage` (Cognet 2.3).
//! In memory only: it lasts until Cognet closes or the browsing data is
//! cleared, and is never written to disk.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use url::Url;

/// One site's names and values.
pub type StorageArea = Arc<Mutex<BTreeMap<String, String>>>;

/// Most characters (UTF-8 bytes) kept for all sites together; the site used
/// longest ago is forgotten first. A page still open keeps what it has.
const MAX_TOTAL: usize = 50_000_000;

#[derive(Debug, Default)]
pub struct SiteStorage {
    /// By site (and tab), the one used last at the end.
    areas: Vec<(String, StorageArea)>,
}

impl SiteStorage {
    /// The `localStorage` and `sessionStorage` of a page in tab `tab`.
    pub fn of(&mut self, url: &Url, tab: u64) -> [StorageArea; 2] {
        let origin = url.origin();
        let site = match url.scheme() {
            // Every file is a site of its own.
            "file" => format!("file:{}", url.path()),
            _ if origin.is_tuple() => origin.ascii_serialization(),
            _ => return Default::default(),
        };
        let session = format!("{tab} {site}");
        [self.area(site), self.area(session)]
    }

    fn area(&mut self, key: String) -> StorageArea {
        let known = self.areas.iter().position(|a| a.0 == key);
        let entry = match known {
            Some(i) => self.areas.remove(i),
            None => (key, StorageArea::default()),
        };
        let area = entry.1.clone();
        self.areas.push(entry);
        let mut total: usize = self.areas.iter().map(|a| size(&a.1)).sum();
        while total > MAX_TOTAL && self.areas.len() > 2 {
            total -= size(&self.areas.remove(0).1);
        }
        area
    }

    /// Forget everything, also what pages still open have.
    pub fn clear(&mut self) {
        for (_, area) in self.areas.drain(..) {
            area.lock().unwrap_or_else(|e| e.into_inner()).clear();
        }
    }
}

fn size(area: &StorageArea) -> usize {
    let area = area.lock().unwrap_or_else(|e| e.into_inner());
    area.iter().map(|(k, v)| k.len() + v.len()).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(a: &StorageArea, k: &str, v: &str) {
        a.lock().unwrap().insert(k.into(), v.into());
    }
    fn get(a: &StorageArea, k: &str) -> Option<String> {
        a.lock().unwrap().get(k).cloned()
    }

    #[test]
    fn sites_and_tabs_are_apart() {
        let mut s = SiteStorage::default();
        let url = |u: &str| Url::parse(u).unwrap();
        let [local, session] = s.of(&url("https://a.example/x?y"), 1);
        put(&local, "k", "1");
        put(&session, "k", "2");
        // Another page of the site, in another tab.
        let [l2, s2] = s.of(&url("https://a.example/other"), 2);
        assert_eq!(get(&l2, "k").as_deref(), Some("1"));
        assert_eq!(get(&s2, "k"), None);
        // Other sites, another port, another scheme.
        for other in [
            "https://b.example/",
            "https://a.example:444/",
            "http://a.example/",
        ] {
            assert_eq!(get(&s.of(&url(other), 1)[0], "k"), None, "{other}");
        }
        // Files don't share, and addresses without a site keep nothing.
        put(&s.of(&url("file:///one.html"), 1)[0], "k", "f");
        assert_eq!(get(&s.of(&url("file:///two.html"), 1)[0], "k"), None);
        assert_eq!(
            get(&s.of(&url("file:///one.html"), 1)[0], "k").as_deref(),
            Some("f")
        );
        put(&s.of(&url("data:text/html,x"), 1)[0], "k", "d");
        assert_eq!(get(&s.of(&url("data:text/html,x"), 1)[0], "k"), None);
        // Clearing reaches the pages still open.
        s.clear();
        assert_eq!(get(&local, "k"), None);
        assert_eq!(get(&s.of(&url("https://a.example/"), 1)[0], "k"), None);
    }

    #[test]
    fn the_total_is_limited() {
        let mut s = SiteStorage::default();
        let big = "x".repeat(MAX_TOTAL / 3);
        for i in 0..6 {
            let u = Url::parse(&format!("https://s{i}.example/")).unwrap();
            put(&s.of(&u, 1)[0], "k", &big);
        }
        let first = Url::parse("https://s0.example/").unwrap();
        let last = Url::parse("https://s5.example/").unwrap();
        assert_eq!(
            get(&s.of(&last, 1)[0], "k").map(|v| v.len()),
            Some(big.len())
        );
        assert_eq!(get(&s.of(&first, 1)[0], "k"), None);
    }
}
