//! Passkeys (5.0, WebAuthn): signing in with a key in place of a password.
//!
//! A site gets a public key when the user makes a passkey, and a signature
//! over a number it chose when they sign in. The private key stays in the
//! profile, encrypted (see [`crate::seal`]), and is used only here, in the
//! window's process: a page's process never sees it. What is signed names
//! the site as the window knows it, so a page that only looks like another
//! can't use that one's passkeys.
//!
//! Each use needs the user's click in the window, and their passkey PIN when
//! the site wants to know that it is really them. Keys on USB sticks, in
//! phones and in the system's own store aren't used.

use crate::cookies::{escape_field, unescape_field};
use crate::extensions::json::Json;
use crate::seal::Seal;
use ring::digest::{digest, SHA256};
use ring::rand::{SecureRandom, SystemRandom};
use ring::signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_ASN1_SIGNING as P256};
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use url::{Host, Url};

const FILE: &str = "passkeys.sealed";
/// ES256, the one kind of key that every site takes.
const ES256: f64 = -7.0;
const PIN_ROUNDS: NonZeroU32 = NonZeroU32::new(200_000).unwrap();
/// Wrong PINs before passkeys stay shut until they are started afresh.
pub const PIN_TRIES: u32 = 8;
pub const PIN_LEAST: usize = 4;
/// More than that no site needs.
const MAX_BYTES: usize = 64 << 10;
const MAX_LIST: usize = 1000;

/// An error for the page: its name and words.
pub type Refused = (&'static str, String);

fn no<T>(name: &'static str, why: &str) -> Result<T, Refused> {
    Err((name, why.to_string()))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Passkey {
    /// The site ("example.com").
    pub rp: String,
    pub id: Vec<u8>,
    /// The site's number for the user.
    pub user: Vec<u8>,
    pub name: String,
    pub display: String,
    /// The private key, as PKCS #8.
    key: Vec<u8>,
    /// Unix seconds.
    pub made: u64,
    pub used: u64,
}

/// What a page asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wish {
    /// A new passkey, or signing in with one.
    pub make: bool,
    pub rp: String,
    pub user: Vec<u8>,
    pub name: String,
    pub display: String,
    challenge: Vec<u8>,
    /// Not to be made again, or the only ones that will do.
    ids: Vec<Vec<u8>>,
    /// The site wants to know that it is the user: ask for the PIN.
    pub verify: bool,
    origin: String,
}

impl Wish {
    /// What `text`, JSON from a page at `url`, asks for, if it may.
    pub fn read(url: &Url, text: &str) -> Result<Wish, Refused> {
        let j = Json::parse(text).map_err(|e| ("TypeError", e))?;
        let bytes = |v: &Json| v.text().and_then(unbase64url);
        let make = matches!(j.get("make"), Json::Bool(true));
        let host = match url.host() {
            Some(Host::Domain(d)) => d.trim_end_matches('.').to_ascii_lowercase(),
            _ => return no("SecurityError", "Passkeys need a site with a name"),
        };
        let local = host == "localhost" || host.ends_with(".localhost");
        if url.scheme() != "https" && !local {
            return no("SecurityError", "Passkeys need a secure page");
        }
        let rp = j
            .get("rp")
            .text()
            .map_or(host.clone(), str::to_ascii_lowercase);
        // The page's own site, or the one it is part of, as far up as one
        // that somebody owns.
        let part = host.strip_suffix(&rp).is_some_and(|h| h.ends_with('.'));
        let owned = psl::domain_str(&rp).is_some() && psl::suffix_str(&rp) != Some(&rp);
        if rp != host && !(part && owned) {
            return no("SecurityError", "The passkey's site isn't this page's");
        }
        let Some(challenge) = bytes(j.get("challenge")).filter(|c| c.len() <= MAX_BYTES) else {
            return no("TypeError", "The challenge is missing");
        };
        let word = |k: &str| {
            let t = j.get(k).text().unwrap_or("").trim();
            t.chars()
                .filter(|c| !c.is_control())
                .take(100)
                .collect::<String>()
        };
        let user = bytes(j.get("user")).unwrap_or_default();
        if make {
            if user.is_empty() || user.len() > 64 {
                return no("TypeError", "The user's id must be 1 to 64 bytes long");
            }
            let kinds = j.get("kinds").list();
            if !kinds.is_empty() && !kinds.iter().any(|k| k.number() == Some(ES256)) {
                return no("NotSupportedError", "CoGgg makes only ES256 passkeys");
            }
        }
        let ids = j.get("ids").list().iter().take(MAX_LIST).filter_map(bytes);
        Ok(Wish {
            make,
            rp,
            user,
            name: word("name"),
            display: word("display"),
            challenge,
            ids: ids.collect(),
            verify: j.get("verify").text() != Some("discouraged"),
            origin: url.origin().ascii_serialization(),
        })
    }

    /// What the site checks: which page asked for what.
    fn client_data(&self) -> String {
        format!(
            "{{\"type\":\"webauthn.{}\",\"challenge\":\"{}\",\"origin\":{},\"crossOrigin\":false}}",
            if self.make { "create" } else { "get" },
            base64url(&self.challenge),
            Json::Text(self.origin.clone())
        )
    }
}

/// The user's passkeys, and the PIN before them.
#[derive(Debug, Default)]
pub struct Passkeys {
    all: Vec<Passkey>,
    /// Salt and hash.
    pin: Option<(Vec<u8>, Vec<u8>)>,
    tries: u32,
    /// Where they are kept; none for a private window.
    dir: Option<PathBuf>,
    /// They can't be read now, so nothing is written over them.
    shut: Option<String>,
}

fn random(n: usize) -> Result<Vec<u8>, Refused> {
    let mut b = vec![0; n];
    match SystemRandom::new().fill(&mut b) {
        Ok(()) => Ok(b),
        Err(_) => no("UnknownError", "There are no random numbers"),
    }
}

impl Passkeys {
    pub fn load(dir: &Path, seal: &Seal) -> Passkeys {
        let mut p = Passkeys {
            dir: Some(dir.to_path_buf()),
            tries: PIN_TRIES,
            ..Passkeys::default()
        };
        let text = match seal.read(dir, FILE, None) {
            Ok(b) => String::from_utf8(b).unwrap_or_default(),
            Err(why) => {
                p.shut = Some(why);
                return p;
            }
        };
        if !seal.works() {
            p.shut = Some(seal.trouble.clone().unwrap_or_default());
        }
        for line in text.lines() {
            let f: Vec<String> = line.split('\t').map(unescape_field).collect();
            let f: Vec<&str> = f.iter().map(String::as_str).collect();
            match f[..] {
                ["pin", salt, hash, tries] => {
                    p.pin = unhex(salt).zip(unhex(hash));
                    p.tries = tries.parse().unwrap_or(0);
                }
                ["key", rp, id, user, name, display, key, made, used] => {
                    let (Some(id), Some(user), Some(key)) = (unhex(id), unhex(user), unhex(key))
                    else {
                        continue;
                    };
                    p.all.push(Passkey {
                        rp: rp.into(),
                        id,
                        user,
                        name: name.into(),
                        display: display.into(),
                        key,
                        made: made.parse().unwrap_or(0),
                        used: used.parse().unwrap_or(0),
                    });
                }
                _ => {}
            }
        }
        p
    }

    fn save(&self, seal: &Seal) -> Result<(), Refused> {
        let mut text = String::new();
        if let Some((salt, hash)) = &self.pin {
            text += &format!("pin\t{}\t{}\t{}\n", hex(salt), hex(hash), self.tries);
        }
        for k in &self.all {
            text += &format!(
                "key\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
                escape_field(&k.rp),
                hex(&k.id),
                hex(&k.user),
                escape_field(&k.name),
                escape_field(&k.display),
                hex(&k.key),
                k.made,
                k.used
            );
        }
        let dir = self.dir.as_ref().filter(|_| self.shut.is_none());
        if dir.is_some_and(|d| seal.write(d, FILE, text.as_bytes())) {
            return Ok(());
        }
        no("NotAllowedError", "Passkeys can't be kept here")
    }

    /// Why there can be no passkeys in this window, if so.
    pub fn trouble(&self) -> Option<&str> {
        if self.dir.is_none() {
            return Some("A private window has no passkeys");
        }
        self.shut.as_deref()
    }

    pub fn all(&self) -> &[Passkey] {
        &self.all
    }

    pub fn has_pin(&self) -> bool {
        self.pin.is_some()
    }

    /// How many times a wrong PIN may be typed yet.
    pub fn tries(&self) -> u32 {
        self.tries
    }

    pub fn set_pin(&mut self, pin: &str, seal: &Seal) -> Result<(), Refused> {
        if pin.chars().count() < PIN_LEAST {
            return no("NotAllowedError", "The PIN is too short");
        }
        let salt = random(16)?;
        self.pin = Some((salt.clone(), stretch(pin, &salt)));
        self.tries = PIN_TRIES;
        self.save(seal)
    }

    /// Whether `pin` is the right one. The try is counted before it is
    /// known, so that ending CoGgg doesn't give another.
    pub fn check_pin(&mut self, pin: &str, seal: &Seal) -> bool {
        let Some((salt, hash)) = self.pin.clone().filter(|_| self.tries > 0) else {
            return false;
        };
        self.tries -= 1;
        if self.save(seal).is_err() {
            return false;
        }
        let how = ring::pbkdf2::PBKDF2_HMAC_SHA256;
        let right = ring::pbkdf2::verify(how, PIN_ROUNDS, &salt, pin.as_bytes(), &hash).is_ok();
        if right {
            self.tries = PIN_TRIES;
            let _ = self.save(seal);
        }
        right
    }

    /// Remove one, by its id in hexadecimal digits.
    pub fn remove(&mut self, id: &str, seal: &Seal) {
        self.all.retain(|k| hex(&k.id) != id);
        let _ = self.save(seal);
    }

    /// Remove all, and the PIN.
    pub fn clear(&mut self, seal: &Seal) {
        self.all.clear();
        self.pin = None;
        self.tries = PIN_TRIES;
        let _ = self.save(seal);
    }

    /// The passkeys that will do for `w`, the last used first.
    pub fn fitting(&self, w: &Wish) -> Vec<&Passkey> {
        let mut l: Vec<&Passkey> = self
            .all
            .iter()
            .filter(|k| k.rp == w.rp && (w.ids.is_empty() || w.ids.contains(&k.id)))
            .collect();
        l.sort_by_key(|k| std::cmp::Reverse(k.used.max(k.made)));
        l
    }

    /// Whether the site says that the user has one here already.
    pub fn had(&self, w: &Wish) -> bool {
        !w.ids.is_empty() && !self.fitting(w).is_empty()
    }

    /// Make one, after the user said yes; `verified` if by their PIN. JSON
    /// for the page.
    pub fn make(
        &mut self,
        w: &Wish,
        verified: bool,
        now: u64,
        seal: &Seal,
    ) -> Result<String, Refused> {
        let broken = |_| ("UnknownError", "The key can't be made".to_string());
        let rng = SystemRandom::new();
        let key = EcdsaKeyPair::generate_pkcs8(&P256, &rng)
            .map_err(|_| ("UnknownError", String::new()))?;
        let pair = EcdsaKeyPair::from_pkcs8(&P256, key.as_ref(), &rng).map_err(broken)?;
        let public = pair.public_key().as_ref();
        let id = random(32)?;
        // {1: 2, 3: -7, -1: 1, -2: x, -3: y}, as COSE has it.
        let mut cose = vec![0xa5, 0x01, 0x02, 0x03, 0x26, 0x20, 0x01, 0x21, 0x58, 0x20];
        cose.extend(&public[1..33]);
        cose.extend([0x22, 0x58, 0x20]);
        cose.extend(&public[33..65]);
        let mut data = auth_data(&w.rp, verified, true);
        // No make of key: sixteen zeros.
        data.extend([0; 16]);
        data.extend((id.len() as u16).to_be_bytes());
        data.extend(&id);
        data.extend(&cose);
        // {"fmt": "none", "attStmt": {}, "authData": …}
        let mut object = vec![0xa3];
        cbor_text(&mut object, "fmt");
        cbor_text(&mut object, "none");
        cbor_text(&mut object, "attStmt");
        object.push(0xa0);
        cbor_text(&mut object, "authData");
        object.extend([0x59, (data.len() >> 8) as u8, data.len() as u8]);
        object.extend(&data);
        // The same key as other programs like it.
        let mut spki =
            unhex("3059301306072a8648ce3d020106082a8648ce3d030107034200").unwrap_or_default();
        spki.extend(public);
        // One for each user of a site: the new one takes the old one's place.
        let before = self.all.clone();
        self.all.retain(|k| k.rp != w.rp || k.user != w.user);
        self.all.push(Passkey {
            rp: w.rp.clone(),
            id: id.clone(),
            user: w.user.clone(),
            name: w.name.clone(),
            display: w.display.clone(),
            key: key.as_ref().to_vec(),
            made: now,
            used: 0,
        });
        if let Err(e) = self.save(seal) {
            self.all = before;
            return Err(e);
        }
        Ok(answer(&[
            ("id", &id),
            ("client", w.client_data().as_bytes()),
            ("data", &data),
            ("object", &object),
            ("key", &spki),
        ]))
    }

    /// Sign in with the passkey `id`, after the user chose it.
    pub fn sign(
        &mut self,
        w: &Wish,
        id: &[u8],
        verified: bool,
        now: u64,
        seal: &Seal,
    ) -> Result<String, Refused> {
        if !self.fitting(w).iter().any(|k| k.id == id) {
            return no("NotAllowedError", "There is no such passkey");
        }
        let Some(k) = self.all.iter_mut().find(|k| k.id == id) else {
            return no("NotAllowedError", "There is no such passkey");
        };
        let data = auth_data(&w.rp, verified, false);
        let client = w.client_data();
        let hash = digest(&SHA256, client.as_bytes());
        let rng = SystemRandom::new();
        let signature = EcdsaKeyPair::from_pkcs8(&P256, &k.key, &rng)
            .ok()
            .and_then(|p| p.sign(&rng, &[&data[..], hash.as_ref()].concat()).ok());
        let Some(signature) = signature else {
            return no("UnknownError", "The passkey is damaged");
        };
        k.used = now;
        let said = answer(&[
            ("id", &k.id),
            ("client", client.as_bytes()),
            ("data", &data),
            ("signature", signature.as_ref()),
            ("user", &k.user),
        ]);
        let _ = self.save(seal);
        Ok(said)
    }
}

/// Which site, that the user was there, and whether it was really them.
/// These passkeys are only on this computer, and count nothing.
fn auth_data(rp: &str, verified: bool, new: bool) -> Vec<u8> {
    let mut d = digest(&SHA256, rp.as_bytes()).as_ref().to_vec();
    d.push(1 | (verified as u8) << 2 | (new as u8) << 6);
    d.extend([0; 4]);
    d
}

fn answer(parts: &[(&str, &[u8])]) -> String {
    let parts = parts
        .iter()
        .map(|(k, v)| (k.to_string(), Json::Text(base64url(v))));
    Json::Map(parts.collect()).to_string()
}

fn cbor_text(out: &mut Vec<u8>, t: &str) {
    out.push(0x60 | t.len() as u8);
    out.extend(t.as_bytes());
}

fn stretch(pin: &str, salt: &[u8]) -> Vec<u8> {
    let mut out = vec![0; 32];
    let how = ring::pbkdf2::PBKDF2_HMAC_SHA256;
    ring::pbkdf2::derive(how, PIN_ROUNDS, salt, pin.as_bytes(), &mut out);
    out
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    let one = |c: &[u8]| {
        Some((c[0] as char).to_digit(16)? as u8 * 16 + (*c.get(1)? as char).to_digit(16)? as u8)
    };
    s.as_bytes().chunks(2).map(one).collect()
}

fn base64url(b: &[u8]) -> String {
    let t = crate::socket::base64(b);
    t.trim_end_matches('=').replace('+', "-").replace('/', "_")
}

fn unbase64url(s: &str) -> Option<Vec<u8>> {
    let (mut out, mut bits, mut n) = (Vec::with_capacity(s.len() * 3 / 4), 0u32, 0);
    for c in s.trim_end_matches('=').bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            _ => return None,
        };
        bits = bits << 6 | v as u32;
        n += 6;
        if n >= 8 {
            n -= 8;
            out.push((bits >> n) as u8);
        }
    }
    (n < 6).then_some(out)
}

/// `coggg://passkeys`
pub fn page_html(p: &Passkeys) -> String {
    use crate::profile::{esc, page};
    let mut body = String::new();
    if let Some(why) = p.trouble() {
        body += &format!(
            "<p class=\"note bad\">Passkeys can't be used now: {}.</p>",
            esc(why)
        );
    }
    if p.all.is_empty() {
        body +=
            "<p class=\"empty\">No passkeys yet. A site that offers them asks you to make one.</p>";
    } else {
        body += "<table class=\"list\">";
        for k in &p.all {
            let name = if k.name.is_empty() {
                &k.display
            } else {
                &k.name
            };
            body += &format!(
                "<tr><td>{} <span class=\"url\">{}</span></td><td class=\"act\"><form method=\"post\" action=\"coggg://passkeys\"><button name=\"remove\" value=\"{}\" class=\"small\">Remove</button></form></td></tr>",
                esc(&k.rp),
                esc(name),
                hex(&k.id)
            );
        }
        body += "</table>";
    }
    if p.has_pin() {
        if p.tries == 0 {
            body += "<p class=\"note bad\">The PIN was wrong too many times. Start afresh to use passkeys again.</p>";
        }
        body += "<section class=\"card\"><h2>Start afresh</h2><p>This removes every passkey here and the PIN. Sites where a passkey is your only way in will not let you in any more.</p><form method=\"post\" action=\"coggg://passkeys\"><button name=\"clear\" value=\"all\" id=\"clear\">Remove all passkeys and the PIN</button></form></section>";
    }
    body += "<p class=\"hint\">Passkeys are kept encrypted on this computer only. They are not copied to your other devices, so keep another way to sign in.</p>";
    page("Passkeys", &body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::{UnparsedPublicKey, ECDSA_P256_SHA256_ASN1};

    fn url(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    fn part(said: &str, k: &str) -> Vec<u8> {
        unbase64url(Json::parse(said).unwrap().get(k).text().unwrap()).unwrap()
    }

    #[test]
    fn a_passkey_is_made_and_signs_in() {
        let d = std::env::temp_dir().join(format!("coggg-passkey-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let seal = Seal::of(&d, false);
        let mut p = Passkeys::load(&d, &seal);
        let at = url("https://login.example.com/x");
        let w = r#"{"make":true,"rp":"example.com","challenge":"AAEC","user":"dQ","name":"asha","kinds":[-257,-7]}"#;
        let w = Wish::read(&at, w).unwrap();
        assert!(w.verify && !p.had(&w));
        let made = p.make(&w, true, 5, &seal).unwrap();
        let client = String::from_utf8(part(&made, "client")).unwrap();
        assert_eq!(
            client,
            r#"{"type":"webauthn.create","challenge":"AAEC","origin":"https://login.example.com","crossOrigin":false}"#
        );
        let data = part(&made, "data");
        assert_eq!(&data[..32], digest(&SHA256, b"example.com").as_ref());
        assert_eq!(data[32], 0b100_0101);
        assert_eq!(&data[55..87], &part(&made, "id")[..]);
        assert!(part(&made, "object").ends_with(&data));
        let point = part(&made, "key")[26..].to_vec();
        // As kept, and read again.
        let raw = std::fs::read(d.join(FILE)).unwrap();
        assert!(!raw.windows(7).any(|w| w == b"example"));
        let mut p = Passkeys::load(&d, &seal);
        let get = |ids: &str| {
            let t = format!(r#"{{"rp":"example.com","challenge":"_-8","ids":[{ids}]}}"#);
            Wish::read(&at, &t).unwrap()
        };
        let w = get("");
        let id = p.fitting(&w)[0].id.clone();
        let said = p.sign(&w, &id, false, 9, &seal).unwrap();
        let (data, client) = (part(&said, "data"), part(&said, "client"));
        assert_eq!((data.len(), data[32]), (37, 1));
        let hash = digest(&SHA256, &client);
        UnparsedPublicKey::new(&ECDSA_P256_SHA256_ASN1, &point)
            .verify(
                &[&data[..], hash.as_ref()].concat(),
                &part(&said, "signature"),
            )
            .unwrap();
        assert_eq!(part(&said, "user"), b"u");
        assert_eq!(p.fitting(&get("\"AAAA\"")).len(), 0);
        assert!(p.had(&get(&format!("\"{}\"", base64url(&id)))));
        // Another site has none, whatever it says.
        let other = url("https://example.org/");
        let e = Wish::read(&other, r#"{"rp":"example.com","challenge":"AA"}"#);
        assert_eq!(e.unwrap_err().0, "SecurityError");
        let w = Wish::read(&other, r#"{"challenge":"AA"}"#).unwrap();
        assert!(p.fitting(&w).is_empty() && p.sign(&w, &id, true, 9, &seal).is_err());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn which_sites_may_ask() {
        let ask = |at: &str, rp: &str| {
            Wish::read(&url(at), &format!(r#"{{"rp":"{rp}","challenge":"AA"}}"#)).is_ok()
        };
        assert!(ask("https://a.example.co.in/", "example.co.in"));
        assert!(ask("https://a.example.co.in/", "a.example.co.in"));
        assert!(ask("http://localhost:8080/", "localhost"));
        assert!(!ask("http://example.com/", "example.com"));
        assert!(!ask("https://example.co.in/", "co.in"));
        assert!(!ask("https://example.com/", "com"));
        assert!(!ask("https://example.com/", "a.example.com"));
        assert!(!ask("https://badexample.com/", "example.com"));
        assert!(!ask("https://user.github.io/", "github.io"));
        assert!(!ask("https://127.0.0.1/", "127.0.0.1"));
        assert!(!ask("https://example.com/", ""));
    }

    #[test]
    fn the_pin_can_be_guessed_only_a_few_times() {
        let d = std::env::temp_dir().join(format!("coggg-pin-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let seal = Seal::of(&d, false);
        let mut p = Passkeys::load(&d, &seal);
        assert!(p.set_pin("123", &seal).is_err() && !p.check_pin("", &seal));
        p.set_pin("१२३४", &seal).unwrap();
        assert!(!p.check_pin("1234", &seal) && p.check_pin("१२३४", &seal));
        for left in (0..PIN_TRIES).rev() {
            // Starting again doesn't help.
            p = Passkeys::load(&d, &seal);
            assert!(!p.check_pin("0000", &seal));
            assert_eq!(p.tries(), left);
        }
        assert!(!p.check_pin("१२३४", &seal));
        p.clear(&seal);
        assert!(!Passkeys::load(&d, &seal).has_pin());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn base64_goes_both_ways() {
        for n in 0..40 {
            let b: Vec<u8> = (0..n).map(|i| (i * 37 + 250) as u8).collect();
            assert_eq!(unbase64url(&base64url(&b)).unwrap(), b);
        }
        assert!(unbase64url("a").is_none() && unbase64url("a b").is_none());
    }
}
