//! Blocking trackers (5.4): requests that a page makes to other sites
//! which are there to follow people from site to site, show them ads or
//! measure them. The list is CoGgg's own, of sites whose business that is,
//! and is judged with the same code as the rules of extensions
//! (`declarativeNetRequest`, see [`crate::extensions::rules`]).
//!
//! Only requests of other sites than the page's are blocked, never the
//! page itself: opening one of these sites works as before.

use crate::extensions::json::Json;
use crate::extensions::rules::{Question, Rule, Rules};
use std::sync::OnceLock;

/// Sites that only track, measure or serve ads. A site here also stands
/// for the sites under it.
pub const SITES: &[&str] = &[
    // Measuring visitors.
    "google-analytics.com",
    "analytics.google.com",
    "googletagmanager.com",
    "googletagservices.com",
    "scorecardresearch.com",
    "quantserve.com",
    "quantcount.com",
    "hotjar.com",
    "hotjar.io",
    "mouseflow.com",
    "fullstory.com",
    "crazyegg.com",
    "mixpanel.com",
    "mxpnl.com",
    "cdn.segment.com",
    "api.segment.io",
    "api.amplitude.com",
    "cdn.amplitude.com",
    "heapanalytics.com",
    "js-agent.newrelic.com",
    "nr-data.net",
    "clarity.ms",
    "chartbeat.com",
    "chartbeat.net",
    "mc.yandex.ru",
    "hm.baidu.com",
    "top-fwz1.mail.ru",
    "omtrdc.net",
    "2o7.net",
    "demdex.net",
    "everesttech.net",
    "krxd.net",
    "bluekai.com",
    "exelator.com",
    "rlcdn.com",
    "agkn.com",
    "tapad.com",
    "ml314.com",
    // The trackers of social networks.
    "bat.bing.com",
    "px.ads.linkedin.com",
    "snap.licdn.com",
    "analytics.tiktok.com",
    "analytics.twitter.com",
    "static.ads-twitter.com",
    "ads-twitter.com",
    "tr.snapchat.com",
    "ct.pinterest.com",
    // Ads.
    "doubleclick.net",
    "googlesyndication.com",
    "googleadservices.com",
    "adservice.google.com",
    "amazon-adsystem.com",
    "adnxs.com",
    "rubiconproject.com",
    "pubmatic.com",
    "openx.net",
    "casalemedia.com",
    "indexww.com",
    "adsrvr.org",
    "criteo.com",
    "criteo.net",
    "taboola.com",
    "outbrain.com",
    "moatads.com",
    "adsafeprotected.com",
    "doubleverify.com",
    "serving-sys.com",
    "mathtag.com",
    "bidswitch.net",
    "smartadserver.com",
    "3lift.com",
    "sharethrough.com",
    "teads.tv",
    "adroll.com",
    "zemanta.com",
    "contextweb.com",
    "sonobi.com",
    "lijit.com",
    "gumgum.com",
    "yieldmo.com",
    "media.net",
    "advertising.com",
    "adform.net",
    "yandex.ru/ads",
];

/// What a page asks for of the Facebook pixel: the script and the
/// pictures it sends, but not the rest of the site's script, which
/// buttons to sign in with Facebook need.
const ADDRESSES: &[&str] = &["||connect.facebook.net^*/fbevents.js", "||facebook.com/tr?"];

fn rules() -> &'static Rules {
    static RULES: OnceLock<Rules> = OnceLock::new();
    RULES.get_or_init(|| {
        let all_but_pages = || Json::List(vec![Json::from("main_frame")]);
        let rule = |id: f64, condition: Vec<(&str, Json)>| {
            let mut c: Vec<(String, Json)> = condition
                .into_iter()
                .map(|(k, v)| (k.to_string(), v))
                .collect();
            c.push(("domainType".into(), Json::from("thirdParty")));
            c.push(("excludedResourceTypes".into(), all_but_pages()));
            let j = Json::Map(vec![
                ("id".into(), Json::Number(id)),
                (
                    "action".into(),
                    Json::Map(vec![("type".into(), Json::from("block"))]),
                ),
                ("condition".into(), Json::Map(c)),
            ]);
            Rule::parse(&j).expect("a tracker rule")
        };
        let sites = SITES.iter().filter(|s| !s.contains('/'));
        let mut all = vec![rule(
            1.0,
            vec![(
                "requestDomains",
                Json::List(sites.map(|s| Json::from(*s)).collect()),
            )],
        )];
        let paths = SITES
            .iter()
            .filter_map(|s| s.split_once('/'))
            .map(|(site, path)| format!("||{site}/{path}"));
        let filters: Vec<String> = ADDRESSES
            .iter()
            .map(|a| a.to_string())
            .chain(paths)
            .collect();
        for (i, f) in filters.into_iter().enumerate() {
            all.push(rule(2.0 + i as f64, vec![("urlFilter", Json::Text(f))]));
        }
        Rules::new(all)
    })
}

/// Whether CoGgg's own list blocks this request.
pub fn blocks(q: &Question) -> bool {
    if !matches!(q.url.scheme(), "http" | "https" | "ws" | "wss") {
        return false;
    }
    // Only what web pages ask for, not CoGgg's own pages or extensions.
    if !q.by.is_some_and(|b| matches!(b.scheme(), "http" | "https")) {
        return false;
    }
    rules().judge(q, "").block
}

#[cfg(test)]
mod tests {
    use super::*;
    use url::Url;

    fn asked(url: &str, kind: &str, by: &str) -> bool {
        let (u, b) = (Url::parse(url).unwrap(), Url::parse(by).unwrap());
        blocks(&Question {
            url: &u,
            kind,
            method: "GET",
            by: Some(&b),
        })
    }

    #[test]
    fn trackers_of_other_sites_are_blocked() {
        let page = "https://news.example/story";
        assert!(asked(
            "https://www.google-analytics.com/analytics.js",
            "script",
            page
        ));
        assert!(asked(
            "https://securepubads.g.doubleclick.net/x",
            "script",
            page
        ));
        assert!(asked(
            "https://connect.facebook.net/en_US/fbevents.js",
            "script",
            page
        ));
        assert!(asked(
            "https://www.facebook.com/tr?id=1&ev=PageView",
            "image",
            page
        ));
        assert!(asked("https://mc.yandex.ru/watch/1", "image", page));
    }

    #[test]
    fn a_local_page_calling_out() {
        let page = "http://127.0.0.1:8765/tr.html";
        assert!(asked(
            "https://www.google-analytics.com/collect?v=1",
            "xmlhttprequest",
            page
        ));
    }

    #[test]
    fn frames_of_ads_are_blocked() {
        let page = "https://news.example/story";
        assert!(asked(
            "https://tpc.googlesyndication.com/ad.html",
            "sub_frame",
            page
        ));
    }

    #[test]
    fn what_is_not_a_tracker_is_left_alone() {
        let page = "https://news.example/story";
        assert!(!asked("https://cdn.example/app.js", "script", page));
        assert!(!asked(
            "https://connect.facebook.net/en_US/sdk.js",
            "script",
            page
        ));
        assert!(!asked(
            "https://www.google.com/search?q=x",
            "xmlhttprequest",
            page
        ));
        assert!(!asked("https://yandex.ru/search", "xmlhttprequest", page));
        // Notdoubleclick.net is another site.
        assert!(!asked("https://notdoubleclick.net/x.js", "script", page));
    }

    #[test]
    fn a_tracker_site_itself_opens() {
        let by = "https://news.example/";
        assert!(!asked("https://www.hotjar.com/", "main_frame", by));
        // Its own pages use its own scripts.
        let own = "https://www.hotjar.com/";
        assert!(!asked("https://static.hotjar.com/c/x.js", "script", own));
    }
}
