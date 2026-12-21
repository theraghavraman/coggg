//! Update check (Cognet 2.0): `cognet://update`.
//!
//! Cognet never checks by itself. Opening `cognet://update` shows the
//! version you have; the "Check now" link (`cognet://update?check=1`) asks
//! the project's GitHub Releases for the newest release, once, and says
//! whether it is newer. Cognet doesn't download or install anything: the
//! page links to the release so you can get it yourself.

use std::cmp::Ordering;
use std::io::Read;

/// The GitHub repository whose releases are checked, `owner/name`. Builds
/// can set it with the `COGNET_UPDATE_REPO` environment variable.
pub const UPDATE_REPO: &str = match option_env!("COGNET_UPDATE_REPO") {
    Some(r) => r,
    None => "theraghavraman/cognet",
};

/// The version of this build.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Largest reply read from the releases service.
const MAX_REPLY: u64 = 1024 * 1024;

/// Where the newest release is asked for. `COGNET_UPDATE_URL` replaces it
/// (for tests and mirrors).
pub fn api_url() -> String {
    std::env::var("COGNET_UPDATE_URL")
        .unwrap_or_else(|_| format!("https://api.github.com/repos/{UPDATE_REPO}/releases/latest"))
}

/// A version like `2.0.0`, `v2.0.1` or `2.1.0-rc.1`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    pub numbers: [u64; 3],
    /// The part after `-`; a version with one comes before the same version
    /// without.
    pub pre: Option<String>,
}

impl Version {
    pub fn parse(s: &str) -> Option<Version> {
        let s = s.trim();
        let s = s.strip_prefix(['v', 'V']).unwrap_or(s);
        let s = s.split('+').next()?;
        let (core, pre) = match s.split_once('-') {
            Some((c, p)) if !p.is_empty() => (c, Some(p.to_string())),
            Some(_) => return None,
            None => (s, None),
        };
        let mut numbers = [0u64; 3];
        let parts: Vec<&str> = core.split('.').collect();
        if parts.is_empty() || parts.len() > 3 {
            return None;
        }
        for (i, p) in parts.iter().enumerate() {
            numbers[i] = p.parse().ok()?;
        }
        Some(Version { numbers, pre })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        self.numbers
            .cmp(&other.numbers)
            .then_with(|| match (&self.pre, &other.pre) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
                (Some(a), Some(b)) => compare_pre(a, b),
            })
    }
}

/// Pre-release parts compared dot by dot, numbers as numbers.
fn compare_pre(a: &str, b: &str) -> Ordering {
    let mut ai = a.split('.');
    let mut bi = b.split('.');
    loop {
        match (ai.next(), bi.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) => {
                let o = match (x.parse::<u64>(), y.parse::<u64>()) {
                    (Ok(m), Ok(n)) => m.cmp(&n),
                    (Ok(_), Err(_)) => Ordering::Less,
                    (Err(_), Ok(_)) => Ordering::Greater,
                    (Err(_), Err(_)) => x.cmp(y),
                };
                if o != Ordering::Equal {
                    return o;
                }
            }
        }
    }
}

/// The `tag_name` of a GitHub release reply, if it is a plain tag.
pub fn tag_from_reply(json: &str) -> Option<String> {
    let at = json.find("\"tag_name\"")? + "\"tag_name\"".len();
    let rest = json[at..].trim_start().strip_prefix(':')?.trim_start();
    let rest = rest.strip_prefix('"')?;
    let end = rest.find('"')?;
    let tag = &rest[..end];
    let plain = !tag.is_empty()
        && tag.len() <= 64
        && tag
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+'));
    plain.then(|| tag.to_string())
}

/// What a check found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Check {
    /// Not checked: the page as first opened.
    NotChecked,
    UpToDate {
        latest: String,
    },
    Newer {
        tag: String,
    },
    Failed(String),
}

/// Compare the newest release's tag with this build.
pub fn judge(current: &str, tag: &str) -> Check {
    match (Version::parse(current), Version::parse(tag)) {
        (Some(c), Some(l)) if l > c => Check::Newer {
            tag: tag.to_string(),
        },
        (Some(_), Some(_)) => Check::UpToDate {
            latest: tag.to_string(),
        },
        _ => Check::Failed(format!(
            "The newest release has a tag Cognet can't read ({tag})."
        )),
    }
}

/// Ask the releases service once. Blocking; runs with the page load.
pub fn check(agent: &ureq::Agent) -> Check {
    let url = api_url();
    let reply = agent
        .get(&url)
        .set("Accept", "application/vnd.github+json")
        .timeout(std::time::Duration::from_secs(15))
        .call();
    let reply = match reply {
        Ok(r) => r,
        Err(ureq::Error::Status(404, _)) => {
            return Check::Failed("No release has been published yet.".into())
        }
        Err(ureq::Error::Status(code, _)) => {
            return Check::Failed(format!("The releases service answered with error {code}."))
        }
        Err(ureq::Error::Transport(t)) => {
            return Check::Failed(format!(
                "Couldn't reach the releases service ({}).",
                t.kind()
            ))
        }
    };
    let mut body = String::new();
    if reply
        .into_reader()
        .take(MAX_REPLY)
        .read_to_string(&mut body)
        .is_err()
    {
        return Check::Failed("The releases service sent a reply Cognet can't read.".into());
    }
    match tag_from_reply(&body) {
        Some(tag) => judge(VERSION, &tag),
        None => Check::Failed("The releases service sent a reply without a version.".into()),
    }
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The `cognet://update` page.
pub fn page_html(check: &Check) -> String {
    let releases = format!("https://github.com/{UPDATE_REPO}/releases");
    let (title, body, color) = match check {
        Check::NotChecked => (
            "Updates".to_string(),
            format!(
                "<p>Cognet checks only when you ask. Checking sends one request to \
                 GitHub for the newest release of <span class=\"mono\">{repo}</span>.</p>\
                 <p><a class=\"btn\" href=\"cognet://update?check=1\">Check now</a></p>",
                repo = escape(UPDATE_REPO)
            ),
            "#2563eb",
        ),
        Check::UpToDate { latest } => (
            "You have the newest version".to_string(),
            format!(
                "<p>The newest release is {}.</p><p><a href=\"cognet://update?check=1\">Check again</a></p>",
                escape(latest)
            ),
            "#16a34a",
        ),
        Check::Newer { tag } => (
            format!("Cognet {} is available", escape(tag.trim_start_matches('v'))),
            format!(
                "<p><a class=\"btn\" href=\"{releases}/tag/{t}\">Open the release page</a></p>\
                 <p class=\"hint\">Download the file for your computer there and replace this \
                 copy of Cognet. Cognet doesn't download or install updates by itself. Your \
                 profile (history, bookmarks, cookies) stays as it is.</p>",
                t = escape(tag)
            ),
            "#d97706",
        ),
        Check::Failed(why) => (
            "Couldn't check for updates".to_string(),
            format!(
                "<p>{}</p><p><a href=\"cognet://update?check=1\">Try again</a> or see \
                 <a href=\"{releases}\">the releases page</a>.</p>",
                escape(why)
            ),
            "#dc2626",
        ),
    };
    format!(
        r#"<!DOCTYPE html><html><head><title>Cognet updates</title><style>
body {{ margin: 0; background-color: #f8fafc; color: #1e293b; font-family: sans-serif; }}
.box {{ max-width: 620px; margin: 64px auto; padding: 24px 32px; background-color: #ffffff; border: 1px solid #e2e8f0; border-top: 4px solid {color}; }}
h1 {{ font-size: 24px; margin: 0 0 12px 0; }}
.mono {{ font-family: monospace; color: #475569; background-color: #f1f5f9; padding: 2px 6px; }}
.hint {{ color: #64748b; font-size: 14px; }}
.btn {{ display: inline-block; padding: 8px 16px; border-radius: 6px; background-color: #2563eb; color: #ffffff; text-decoration: none; }}
</style></head><body><div class="box">
<h1>{title}</h1>
<p>You have Cognet <span class="mono">{version}</span>.</p>
{body}
</div></body></html>"#,
        version = VERSION,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_like_releases() {
        let v = |s| Version::parse(s).unwrap();
        assert!(v("2.0.0") > v("2.0.0-rc.1"));
        assert!(v("2.0.0-rc.2") > v("2.0.0-rc.1"));
        assert!(v("2.0.0-rc.10") > v("2.0.0-rc.9"));
        assert!(v("2.0.0-rc.1") > v("2.0.0-beta.1"));
        assert!(v("v2.0.1") > v("2.0.0"));
        assert!(v("2.1") > v("2.0.9"));
        assert_eq!(v("v2.0.0"), v("2.0.0"));
        assert!(Version::parse("latest").is_none());
        assert!(Version::parse("2.0.0-").is_none());
    }

    #[test]
    fn tags_are_read_from_the_reply() {
        let json = r#"{"url":"x","html_url":"https://github.com/a/b/releases/tag/v2.0.1","tag_name" : "v2.0.1","name":"Cognet"}"#;
        assert_eq!(tag_from_reply(json).as_deref(), Some("v2.0.1"));
        assert_eq!(tag_from_reply(r#"{"tag_name":"v1\"><script>"}"#), None);
        assert_eq!(tag_from_reply(r#"{"tag_name":"<b>"}"#), None);
        assert_eq!(tag_from_reply("{}"), None);
    }

    #[test]
    fn the_page_says_what_to_do() {
        assert_eq!(
            judge("2.0.0", "v2.0.1"),
            Check::Newer {
                tag: "v2.0.1".into()
            }
        );
        assert!(matches!(judge("2.0.0", "v2.0.0"), Check::UpToDate { .. }));
        assert!(matches!(
            judge("2.0.0", "v2.0.0-rc.1"),
            Check::UpToDate { .. }
        ));
        let p = page_html(&Check::Newer {
            tag: "v2.0.1".into(),
        });
        assert!(p.contains("Cognet 2.0.1 is available"));
        assert!(p.contains(&format!(
            "https://github.com/{UPDATE_REPO}/releases/tag/v2.0.1"
        )));
        assert!(page_html(&Check::NotChecked).contains("cognet://update?check=1"));
    }
}
