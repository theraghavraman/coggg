//! What a server is told of the page a request comes from (Referrer Policy).
//!
//! Without a word from the page, other sites hear only which site it is, not
//! which page, and nothing at all when the way there is less safe.

use crate::place::Place;
use crate::wire::{Reader, Wire, WireResult, Writer};
use url::Url;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Policy {
    NoReferrer,
    NoReferrerWhenDowngrade,
    Origin,
    OriginWhenCrossOrigin,
    SameOrigin,
    StrictOrigin,
    #[default]
    StrictOriginWhenCrossOrigin,
    UnsafeUrl,
}

const NAMES: [(Policy, &str); 8] = [
    (Policy::NoReferrer, "no-referrer"),
    (
        Policy::NoReferrerWhenDowngrade,
        "no-referrer-when-downgrade",
    ),
    (Policy::Origin, "origin"),
    (Policy::OriginWhenCrossOrigin, "origin-when-cross-origin"),
    (Policy::SameOrigin, "same-origin"),
    (Policy::StrictOrigin, "strict-origin"),
    (
        Policy::StrictOriginWhenCrossOrigin,
        "strict-origin-when-cross-origin",
    ),
    (Policy::UnsafeUrl, "unsafe-url"),
];

/// The longest `Referer`. Of a longer address only the site is told.
const LONGEST: usize = 4096;

impl Policy {
    pub fn named(name: &str) -> Option<Policy> {
        let name = name.trim();
        let found = NAMES.iter().find(|(_, n)| n.eq_ignore_ascii_case(name));
        found.map(|(p, _)| *p)
    }

    pub fn name(self) -> &'static str {
        NAMES.iter().find(|(p, _)| *p == self).map_or("", |n| n.1)
    }

    /// `Referrer-Policy`: the last one in the list that is known.
    pub fn from_headers<'a>(values: impl IntoIterator<Item = &'a str>) -> Option<Policy> {
        let all = values.into_iter().flat_map(|v| v.split(','));
        all.filter_map(Policy::named).last()
    }

    /// `<meta name="referrer" content="…">`, with the words of old.
    pub fn from_meta(content: &str) -> Option<Policy> {
        match content.trim().to_ascii_lowercase().as_str() {
            "never" => Some(Policy::NoReferrer),
            "default" => Some(Policy::default()),
            "always" => Some(Policy::UnsafeUrl),
            "origin-when-crossorigin" => Some(Policy::OriginWhenCrossOrigin),
            c => Policy::named(c),
        }
    }

    /// What a request from `from` to `to` says in `Referer`.
    pub fn header(self, from: &Url, to: &Url) -> Option<String> {
        if !matches!(from.scheme(), "http" | "https") || !matches!(to.scheme(), "http" | "https") {
            return None;
        }
        let same = from.site() == to.site();
        let safe = |u: &Url| u.scheme() == "https" || crate::clients::trustworthy(u);
        let down = safe(from) && !safe(to);
        let site = || Some(format!("{}/", from.site_text()));
        let whole = || {
            let mut u = from.clone();
            u.set_fragment(None);
            let _ = u.set_username("");
            let _ = u.set_password(None);
            if u.as_str().len() > LONGEST {
                site()
            } else {
                Some(u.to_string())
            }
        };
        match self {
            Policy::NoReferrer => None,
            Policy::NoReferrerWhenDowngrade => (!down).then(whole)?,
            Policy::Origin => site(),
            Policy::OriginWhenCrossOrigin if same => whole(),
            Policy::OriginWhenCrossOrigin => site(),
            Policy::SameOrigin => same.then(whole)?,
            Policy::StrictOrigin => (!down).then(site)?,
            Policy::StrictOriginWhenCrossOrigin if same => whole(),
            Policy::StrictOriginWhenCrossOrigin => (!down).then(site)?,
            Policy::UnsafeUrl => whole(),
        }
    }
}

impl Wire for Policy {
    fn put(&self, w: &mut Writer) {
        w.put(&self.name().to_string());
    }
    fn get(r: &mut Reader) -> WireResult<Policy> {
        Ok(Policy::named(&r.get::<String>()?).unwrap_or_default())
    }
}

/// The page whose link, form or script sends the user somewhere, and what it
/// wants the server there to know of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asker {
    pub url: Url,
    pub policy: Policy,
}

impl From<Url> for Asker {
    fn from(url: Url) -> Asker {
        Asker {
            url,
            policy: Policy::default(),
        }
    }
}

impl std::ops::Deref for Asker {
    type Target = Url;
    fn deref(&self) -> &Url {
        &self.url
    }
}

impl Wire for Asker {
    fn put(&self, w: &mut Writer) {
        w.put(&self.url).put(&self.policy);
    }
    fn get(r: &mut Reader) -> WireResult<Asker> {
        Ok(Asker {
            url: r.get()?,
            policy: r.get()?,
        })
    }
}

/// The policy a page's own `<meta>` elements ask for: the last one's.
pub fn of_document(doc: &coggg_engine::Document) -> Option<Policy> {
    let metas = doc.find_shown("meta").into_iter().filter_map(|n| {
        let e = doc.element(n).filter(|e| e.tag == "meta")?;
        let name = e.attr("name")?;
        name.trim()
            .eq_ignore_ascii_case("referrer")
            .then(|| Policy::from_meta(e.attr("content")?))?
    });
    metas.last()
}

/// The policy of an element that leads somewhere or loads something:
/// `rel="noreferrer"`, `referrerpolicy`, or else the page's.
pub fn of_element(e: &coggg_engine::dom::ElementData, page: Policy) -> Policy {
    let rel = e.attr("rel").unwrap_or("");
    let none = rel
        .split_ascii_whitespace()
        .any(|r| r.eq_ignore_ascii_case("noreferrer"));
    if none && matches!(e.tag.as_str(), "a" | "area" | "form") {
        return Policy::NoReferrer;
    }
    e.attr("referrerpolicy")
        .and_then(Policy::named)
        .unwrap_or(page)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_policy_says_what_the_standard_wants() {
        let u = |s: &str| Url::parse(s).unwrap();
        let from = u("https://me:pw@a.example/dir/page?q=1#part");
        let whole = Some("https://a.example/dir/page?q=1");
        let site = Some("https://a.example/");
        let same = u("https://a.example/x");
        let other = u("https://b.example/x");
        let down = u("http://b.example/x");
        for (p, want) in [
            (Policy::NoReferrer, [None, None, None]),
            (Policy::NoReferrerWhenDowngrade, [whole, whole, None]),
            (Policy::Origin, [site, site, site]),
            (Policy::OriginWhenCrossOrigin, [whole, site, site]),
            (Policy::SameOrigin, [whole, None, None]),
            (Policy::StrictOrigin, [site, site, None]),
            (Policy::StrictOriginWhenCrossOrigin, [whole, site, None]),
            (Policy::UnsafeUrl, [whole, whole, whole]),
        ] {
            for (to, want) in [&same, &other, &down].into_iter().zip(want) {
                assert_eq!(p.header(&from, to).as_deref(), want, "{} {to}", p.name());
            }
            assert_eq!(Policy::named(p.name()), Some(p));
        }
        let long = u(&format!("https://a.example/{}", "x".repeat(5000)));
        assert_eq!(Policy::UnsafeUrl.header(&long, &same).as_deref(), site);
        assert_eq!(Policy::UnsafeUrl.header(&u("file:///a/b"), &same), None);
    }

    #[test]
    fn the_last_known_word_counts() {
        let h = |v: &[&'static str]| Policy::from_headers(v.iter().copied());
        assert_eq!(h(&["origin, nonsense"]), Some(Policy::Origin));
        assert_eq!(h(&["origin", "unsafe-url"]), Some(Policy::UnsafeUrl));
        assert_eq!(h(&["", "nonsense"]), None);
        assert_eq!(Policy::from_meta("never"), Some(Policy::NoReferrer));
    }
}
