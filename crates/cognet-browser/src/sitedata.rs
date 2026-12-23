//! What sites keep with `localStorage` and `sessionStorage` (Cognet 2.3).
//!
//! With a profile folder, `localStorage` is there again the next time (3.2),
//! until the browsing data is cleared; without one (private windows, the
//! headless tools) nothing is written. `sessionStorage` goes with its tab.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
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
    dir: Option<PathBuf>,
    /// Sites whose `localStorage` is not on the disk as it is.
    changed: BTreeSet<String>,
}

/// The names and values in a file: each a length and as many bytes.
fn read(path: &Path) -> BTreeMap<String, String> {
    let bytes = std::fs::read(path).unwrap_or_default();
    let mut rest = bytes.as_slice();
    let mut next = || {
        let (n, more) = rest.split_first_chunk::<4>()?;
        let n = u32::from_le_bytes(*n) as usize;
        let text = more.get(..n)?.to_vec();
        rest = &more[n..];
        String::from_utf8(text).ok()
    };
    let mut out = BTreeMap::new();
    while let (Some(k), Some(v)) = (next(), next()) {
        out.insert(k, v);
    }
    out
}

fn write(path: &Path, area: &StorageArea) -> std::io::Result<()> {
    let mut out = Vec::new();
    {
        let area = area.lock().unwrap_or_else(|e| e.into_inner());
        for t in area.iter().flat_map(|(k, v)| [k, v]) {
            out.extend((t.len() as u32).to_le_bytes());
            out.extend(t.as_bytes());
        }
    }
    if out.is_empty() {
        return std::fs::remove_file(path);
    }
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let beside = path.with_extension("new");
    std::fs::write(&beside, out)?;
    std::fs::rename(beside, path)
}

fn site_of(url: &Url) -> Option<String> {
    let origin = url.origin();
    match url.scheme() {
        // Every file is a site of its own.
        "file" => Some(format!("file:{}", url.path())),
        _ if origin.is_tuple() => Some(origin.ascii_serialization()),
        _ => None,
    }
}

impl SiteStorage {
    /// Kept in a folder.
    pub fn in_dir(dir: PathBuf) -> SiteStorage {
        SiteStorage {
            dir: Some(dir),
            ..Default::default()
        }
    }

    fn file(&self, site: &str) -> Option<PathBuf> {
        let name = crate::databases::file_name(site);
        Some(self.dir.as_ref()?.join(name))
    }

    /// The page at `url` changed its `localStorage`. True if somebody has to
    /// see to it that [`SiteStorage::save`] is called soon.
    pub fn note_change(&mut self, url: &Url) -> bool {
        let first = self.changed.is_empty();
        let site = site_of(url).filter(|_| self.dir.is_some());
        site.is_some_and(|s| self.changed.insert(s)) && first
    }

    /// Write what has changed.
    pub fn save(&mut self) {
        for site in std::mem::take(&mut self.changed) {
            let area = self.areas.iter().find(|a| a.0 == site);
            if let (Some((_, area)), Some(path)) = (area, self.file(&site)) {
                let _ = write(&path, area);
            }
        }
    }

    /// The `localStorage` and `sessionStorage` of a page in tab `tab`.
    pub fn of(&mut self, url: &Url, tab: u64) -> [StorageArea; 2] {
        let Some(site) = site_of(url) else {
            return Default::default();
        };
        let session = format!("{tab} {site}");
        [self.area(site, true), self.area(session, false)]
    }

    fn area(&mut self, key: String, lasts: bool) -> StorageArea {
        let known = self.areas.iter().position(|a| a.0 == key);
        let entry = match known {
            Some(i) => self.areas.remove(i),
            None => {
                let kept = self.file(&key).filter(|_| lasts).map(|p| read(&p));
                (key, Arc::new(Mutex::new(kept.unwrap_or_default())))
            }
        };
        let area = entry.1.clone();
        self.areas.push(entry);
        let mut total: usize = self.areas.iter().map(|a| size(&a.1)).sum();
        if total > MAX_TOTAL {
            self.save();
        }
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
        self.changed.clear();
        if let Some(d) = &self.dir {
            let _ = std::fs::remove_dir_all(d);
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
    fn it_is_there_the_next_time() {
        let dir = std::env::temp_dir().join(format!("cognet-kept-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let url = Url::parse("https://a.example/x").unwrap();
        let mut s = SiteStorage::in_dir(dir.clone());
        let [local, session] = s.of(&url, 1);
        put(&local, "k", "wört\n");
        put(&local, "", "");
        put(&session, "k", "tab");
        assert!(s.note_change(&url));
        assert!(!s.note_change(&url), "one is enough");
        s.save();
        let mut s = SiteStorage::in_dir(dir.clone());
        let [local, session] = s.of(&url, 1);
        assert_eq!(get(&local, "k").as_deref(), Some("wört\n"));
        assert_eq!(get(&local, "").as_deref(), Some(""));
        assert_eq!(get(&session, "k"), None);
        s.clear();
        assert!(!dir.exists());
        assert_eq!(get(&SiteStorage::in_dir(dir).of(&url, 1)[0], "k"), None);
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
