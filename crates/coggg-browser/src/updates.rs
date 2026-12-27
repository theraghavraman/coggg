//! Update check (CoGgg 2.0): `coggg://update`.
//!
//! Opening `coggg://update` shows the version you have; the "Check now" link
//! (`coggg://update?check=1`) asks the project's GitHub Releases for the
//! newest release, once, and says whether it is newer.
//!
//! A build that knows the key of whoever publishes it (`COGGG_UPDATE_KEY`,
//! 5.0) also looks once a day, unless the user says no in the settings, gets
//! the new version and uses it at the next start. It takes only what is
//! signed with that key: see [`Manifest`], and `update.rs` in coggg-shell
//! for the rest. Builds without a key do none of this.

use std::cmp::Ordering;
use std::io::Read;

/// The GitHub repository whose releases are checked, `owner/name`. Builds
/// can set it with the `COGGG_UPDATE_REPO` environment variable.
pub const UPDATE_REPO: &str = match option_env!("COGGG_UPDATE_REPO") {
    Some(r) => r,
    None => "theraghavraman/coggg",
};

/// The version of this build.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The public key that updates are signed with: 32 bytes of
/// Ed25519, in hex. `coggg --update-key` makes one.
pub const UPDATE_KEY: Option<&str> = match option_env!("COGGG_UPDATE_KEY") {
    Some(k) if !k.is_empty() => Some(k),
    _ => None,
};

/// The list of a release's files, which is one of them.
pub const MANIFEST: &str = "coggg-update.txt";

/// Largest reply read from the releases service.
const MAX_REPLY: u64 = 1024 * 1024;

/// Where the newest release is asked for. `COGGG_UPDATE_URL` replaces it
/// (for tests and mirrors).
pub fn api_url() -> String {
    std::env::var("COGGG_UPDATE_URL")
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
            "The newest release has a tag CoGgg can't read ({tag})."
        )),
    }
}

/// Where a release's files are, but for its tag and their names.
pub fn files_url() -> String {
    std::env::var("COGGG_UPDATE_FILES")
        .unwrap_or_else(|_| format!("https://github.com/{UPDATE_REPO}/releases/download"))
}

/// Ask the releases service once. Blocking; runs with the page load.
pub fn check(fetcher: &crate::Fetcher, url: &url::Url) -> Check {
    match newest(fetcher, url) {
        Ok(tag) => judge(VERSION, &tag),
        Err(why) => Check::Failed(why),
    }
}

/// The tag of the newest release.
pub fn newest(fetcher: &crate::Fetcher, url: &url::Url) -> Result<String, String> {
    let mut ask = fetcher.to_send("GET", url, url, 0);
    ask.idle = std::time::Duration::from_secs(15);
    let accept = ("Accept".into(), "application/vnd.github+json".into());
    ask.headers.push(accept);
    let reply = match fetcher.client_http().send(&ask) {
        Ok(r) => r,
        Err(e) => return Err(format!("Couldn't reach the releases service ({e}).")),
    };
    match reply.status {
        200..=299 => {}
        404 => return Err("No release has been published yet.".into()),
        code => return Err(format!("The releases service answered with error {code}.")),
    }
    let mut body = String::new();
    if reply
        .body
        .take(MAX_REPLY)
        .read_to_string(&mut body)
        .is_err()
    {
        return Err("The releases service sent a reply CoGgg can't read.".into());
    }
    tag_from_reply(&body)
        .ok_or_else(|| "The releases service sent a reply without a version.".into())
}

/// What a release has for updates, signed: the version, and for each system
/// the file, its size and its SHA-256.
///
/// ```text
/// coggg-update 1
/// version 5.0.1
/// file linux-x86_64 coggg-5.0.1-linux-x86_64.tar.gz 12345678 4f5e…
/// signature 9a8b…
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    pub version: String,
    pub files: Vec<UpdateFile>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateFile {
    /// `linux-x86_64`, `windows-x64` or `macos-universal`.
    pub system: String,
    pub name: String,
    pub size: u64,
    pub sha256: String,
}

fn hex(b: &[u8]) -> String {
    crate::passkeys::hex(b)
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    let one = |c: &[u8]| u8::from_str_radix(std::str::from_utf8(c).ok()?, 16).ok();
    s.len()
        .is_multiple_of(2)
        .then(|| s.as_bytes().chunks(2).map(one).collect())?
}

pub fn sha256(b: &[u8]) -> String {
    hex(ring::digest::digest(&ring::digest::SHA256, b).as_ref())
}

impl Manifest {
    fn body(&self) -> String {
        let mut t = format!("coggg-update 1\nversion {}\n", self.version);
        for f in &self.files {
            t += &format!("file {} {} {} {}\n", f.system, f.name, f.size, f.sha256);
        }
        t
    }

    /// Written with the private key, as [`new_key`] gave it.
    pub fn sign(&self, private: &str) -> Result<String, String> {
        let bad = "that is not a key for updates";
        let key = unhex(private.trim()).ok_or(bad)?;
        let key = ring::signature::Ed25519KeyPair::from_pkcs8(&key).map_err(|_| bad)?;
        let body = self.body();
        let s = key.sign(body.as_bytes());
        Ok(format!("{body}signature {}\n", hex(s.as_ref())))
    }

    /// Read it, if `public` signed it.
    pub fn read(text: &str, public: &str) -> Result<Manifest, String> {
        let bad = || "the list of the update's files isn't signed by whoever makes CoGgg";
        let at = text.rfind("signature ").ok_or_else(bad)?;
        let (body, signature) = text.split_at(at);
        let signature = unhex(signature["signature ".len()..].trim()).ok_or_else(bad)?;
        let key = unhex(public.trim()).ok_or_else(bad)?;
        ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, key)
            .verify(body.as_bytes(), &signature)
            .map_err(|_| bad())?;
        let mut m = Manifest {
            version: String::new(),
            files: Vec::new(),
        };
        let plain = |s: &str| {
            let fine = |c: char| c.is_ascii_alphanumeric() || "._-+".contains(c);
            !s.is_empty() && !s.starts_with('.') && s.chars().all(fine)
        };
        for line in body.lines() {
            let w: Vec<&str> = line.split(' ').collect();
            match w[..] {
                ["version", v] if Version::parse(v).is_some() => m.version = v.into(),
                ["file", system, name, size, sum] if plain(name) => m.files.push(UpdateFile {
                    system: system.into(),
                    name: name.into(),
                    size: size.parse().map_err(|_| bad())?,
                    sha256: sum.into(),
                }),
                ["coggg-update", "1"] => {}
                _ => return Err("the list of the update's files can't be read".into()),
            }
        }
        match m.version.is_empty() {
            true => Err("the list of the update's files has no version".into()),
            false => Ok(m),
        }
    }
}

/// A new pair of keys: the private one, to be kept, and the public one.
pub fn new_key() -> Option<(String, String)> {
    use ring::signature::{Ed25519KeyPair, KeyPair};
    let rng = ring::rand::SystemRandom::new();
    let key = Ed25519KeyPair::generate_pkcs8(&rng).ok()?;
    let pair = Ed25519KeyPair::from_pkcs8(key.as_ref()).ok()?;
    Some((hex(key.as_ref()), hex(pair.public_key().as_ref())))
}

/// How far an update is, for the page.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Progress {
    /// This build doesn't get updates by itself.
    #[default]
    ByHand,
    /// It does; nothing newer was seen.
    Looks,
    /// The user doesn't want it.
    Off,
    Getting(String),
    /// It is used at the next start.
    Ready(String),
    /// CoGgg may not write where it is installed.
    CantReplace(String),
    Failed(String),
}

static PROGRESS: std::sync::Mutex<Progress> = std::sync::Mutex::new(Progress::ByHand);

pub fn progress() -> Progress {
    PROGRESS.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

pub fn set_progress(p: Progress) {
    *PROGRESS.lock().unwrap_or_else(|e| e.into_inner()) = p;
}

fn progress_html() -> String {
    let t = match progress() {
        Progress::ByHand => return String::new(),
        Progress::Looks => "CoGgg looks for a new version once a day, and uses it at the next start. You can turn that off in the <a href=\"coggg://settings\">settings</a>.".into(),
        Progress::Off => "CoGgg doesn't look for new versions by itself. You can change that in the <a href=\"coggg://settings\">settings</a>.".into(),
        Progress::Getting(v) => format!("CoGgg {} is being downloaded.", escape(&v)),
        Progress::Ready(v) => format!("<b>CoGgg {} is ready.</b> It is used the next time you start CoGgg, once all its windows are closed.", escape(&v)),
        Progress::CantReplace(v) => format!("CoGgg {} is there, but CoGgg may not replace itself where it is installed. Get it in the way you installed this one.", escape(&v)),
        Progress::Failed(why) => format!("The last automatic update didn't work: {}.", escape(&why)),
    };
    format!("<p id=\"progress\">{t}</p>")
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The `coggg://update` page.
pub fn page_html(check: &Check) -> String {
    let releases = format!("https://github.com/{UPDATE_REPO}/releases");
    let (title, body, color) = match check {
        Check::NotChecked => (
            "Updates".to_string(),
            format!(
                "<p>{when}Checking sends one request to \
                 GitHub for the newest release of <span class=\"mono\">{repo}</span>.</p>\
                 <p><a class=\"btn\" href=\"coggg://update?check=1\">Check now</a></p>",
                repo = escape(UPDATE_REPO),
                when = match progress() {
                    Progress::ByHand => "CoGgg checks only when you ask. ",
                    _ => "",
                },
            ),
            "#2563eb",
        ),
        Check::UpToDate { latest } => (
            "You have the newest version".to_string(),
            format!(
                "<p>The newest release is {}.</p><p><a href=\"coggg://update?check=1\">Check again</a></p>",
                escape(latest)
            ),
            "#16a34a",
        ),
        Check::Newer { tag } => (
            format!("CoGgg {} is available", escape(tag.trim_start_matches('v'))),
            format!(
                "<p><a class=\"btn\" href=\"{releases}/tag/{t}\">Open the release page</a></p>\
                 <p class=\"hint\">Download the file for your computer there and replace this \
                 copy of CoGgg. {alone}Your \
                 profile (history, bookmarks, cookies) stays as it is.</p>",
                t = escape(tag),
                alone = match progress() {
                    Progress::ByHand => "This build doesn't download or install updates by itself. ",
                    _ => "",
                }
            ),
            "#d97706",
        ),
        Check::Failed(why) => (
            "Couldn't check for updates".to_string(),
            format!(
                "<p>{}</p><p><a href=\"coggg://update?check=1\">Try again</a> or see \
                 <a href=\"{releases}\">the releases page</a>.</p>",
                escape(why)
            ),
            "#dc2626",
        ),
    };
    format!(
        r#"<!DOCTYPE html><html><head><title>CoGgg updates</title><style>
body {{ margin: 0; background-color: #f8fafc; color: #1e293b; font-family: sans-serif; }}
.box {{ max-width: 620px; margin: 64px auto; padding: 24px 32px; background-color: #ffffff; border: 1px solid #e2e8f0; border-top: 4px solid {color}; }}
h1 {{ font-size: 24px; margin: 0 0 12px 0; }}
.mono {{ font-family: monospace; color: #475569; background-color: #f1f5f9; padding: 2px 6px; }}
.hint {{ color: #64748b; font-size: 14px; }}
.btn {{ display: inline-block; padding: 8px 16px; border-radius: 6px; background-color: #2563eb; color: #ffffff; text-decoration: none; }}
</style></head><body><div class="box">
<h1>{title}</h1>
<p>You have CoGgg <span class="mono">{version}</span>.</p>
{body}
{progress}
</div></body></html>"#,
        version = VERSION,
        progress = progress_html(),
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
    fn only_what_is_signed_is_taken() {
        let (private, public) = new_key().unwrap();
        let m = Manifest {
            version: "5.0.1".into(),
            files: vec![UpdateFile {
                system: "linux-x86_64".into(),
                name: "coggg-5.0.1-linux-x86_64.tar.gz".into(),
                size: 3,
                sha256: sha256(b"abc"),
            }],
        };
        let text = m.sign(&private).unwrap();
        assert_eq!(Manifest::read(&text, &public).unwrap(), m);
        for bad in [
            text.replace("5.0.1", "5.0.2"),
            text.replace(" 3 ", " 4 "),
            text.replace("signature ", "signature 00"),
            format!("version 9.0.0\n{text}"),
            m.body(),
            String::new(),
        ] {
            assert!(Manifest::read(&bad, &public).is_err(), "{bad}");
        }
        let other = new_key().unwrap();
        assert!(Manifest::read(&text, &other.1).is_err());
        // Even signed, a file is only a name.
        let mut m = m;
        m.files[0].name = "../x".into();
        assert!(Manifest::read(&m.sign(&private).unwrap(), &public).is_err());
    }

    #[test]
    fn tags_are_read_from_the_reply() {
        let json = r#"{"url":"x","html_url":"https://github.com/a/b/releases/tag/v2.0.1","tag_name" : "v2.0.1","name":"CoGgg"}"#;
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
        assert!(p.contains("CoGgg 2.0.1 is available"));
        assert!(p.contains(&format!(
            "https://github.com/{UPDATE_REPO}/releases/tag/v2.0.1"
        )));
        assert!(page_html(&Check::NotChecked).contains("coggg://update?check=1"));
    }
}
