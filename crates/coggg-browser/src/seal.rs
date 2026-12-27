//! What is private is written to disk encrypted (5.0): cookies and passkeys.
//!
//! Each profile has a random key. The system keeps it for the user's own
//! profile: the keychain on macOS, data protection (DPAPI) on Windows, the
//! desktop's secret service on Linux. Whoever gets at the files alone, from
//! a backup or a stolen disk, can't read them. A program that runs as the
//! same user can still ask the system for the key, as with other browsers.
//!
//! A profile in a folder that somebody named (`--profile`), or on a Linux
//! desktop without a secret service, has the key in a file beside it, which
//! only the user may read. `coggg://settings` says which it is.
//!
//! If the key can't be had, nothing is written over what it would open.

use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM};
use ring::rand::{SecureRandom, SystemRandom};
use std::io::Write;
use std::path::Path;

const MARK: &[u8; 4] = b"CGS1";
const KEY_FILE: &str = "key";
#[cfg_attr(not(any(target_os = "macos", target_os = "linux")), allow(dead_code))]
const NAME: &str = "CoGgg";

/// Who keeps the key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keeper {
    /// Nobody: a private window writes nothing.
    None,
    /// A file in the profile.
    File,
    /// The system.
    System,
}

pub struct Seal {
    key: Option<LessSafeKey>,
    pub keeper: Keeper,
    /// What went wrong, for the user.
    pub trouble: Option<String>,
}

impl std::fmt::Debug for Seal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Seal({:?})", self.keeper)
    }
}

fn random<const N: usize>() -> Option<[u8; N]> {
    let mut b = [0; N];
    SystemRandom::new().fill(&mut b).ok()?;
    Some(b)
}

impl Seal {
    /// For a window that keeps nothing.
    pub fn none() -> Seal {
        Seal {
            key: None,
            keeper: Keeper::None,
            trouble: None,
        }
    }

    /// The key of the profile in `dir`, made if there is none yet. `own` is
    /// for the user's own profile, whose key the system keeps.
    pub fn of(dir: &Path, own: bool) -> Seal {
        let mut trouble = None;
        let file = dir.join(KEY_FILE);
        if own && !file_key_there(&file) {
            match system::key(dir) {
                Ok(Some(k)) => return Seal::with(&k, Keeper::System, None),
                // This system keeps no keys.
                Ok(None) => {}
                Err(why) => trouble = Some(why),
            }
            if trouble.is_some() {
                return Seal {
                    key: None,
                    keeper: Keeper::System,
                    trouble,
                };
            }
        }
        match file_key(&file) {
            Ok(k) => Seal::with(&k, Keeper::File, None),
            Err(e) => Seal {
                key: None,
                keeper: Keeper::File,
                trouble: Some(format!("the profile's key can't be kept: {e}")),
            },
        }
    }

    fn with(key: &[u8], keeper: Keeper, trouble: Option<String>) -> Seal {
        let key = UnboundKey::new(&AES_256_GCM, key).ok();
        Seal {
            key: key.map(LessSafeKey::new),
            keeper,
            trouble,
        }
    }

    /// Whether something can be sealed at all.
    pub fn works(&self) -> bool {
        self.key.is_some()
    }

    /// `text` so that only this profile can read it, and only as `what`.
    pub fn close(&self, what: &str, text: &[u8]) -> Option<Vec<u8>> {
        let key = self.key.as_ref()?;
        let nonce = random::<12>()?;
        let mut out = text.to_vec();
        let n = Nonce::assume_unique_for_key(nonce);
        key.seal_in_place_append_tag(n, Aad::from(what.as_bytes()), &mut out)
            .ok()?;
        Some([MARK, &nonce[..], &out].concat())
    }

    pub fn open(&self, what: &str, sealed: &[u8]) -> Option<Vec<u8>> {
        let key = self.key.as_ref()?;
        let rest = sealed.strip_prefix(MARK)?;
        let (nonce, rest) = rest.split_first_chunk::<12>()?;
        let mut b = rest.to_vec();
        let n = Nonce::assume_unique_for_key(*nonce);
        let len = key
            .open_in_place(n, Aad::from(what.as_bytes()), &mut b)
            .ok()?
            .len();
        b.truncate(len);
        Some(b)
    }

    /// Read `name` of the profile. `plain` is where older versions kept the
    /// same without encryption: it is taken in, and removed once the new file
    /// is there. `Err` if there is something that can't be read now.
    pub fn read(&self, dir: &Path, name: &str, plain: Option<&str>) -> Result<Vec<u8>, String> {
        let path = dir.join(name);
        if let Ok(b) = std::fs::read(&path) {
            return self.open(name, &b).ok_or_else(|| {
                let why = self.trouble.clone();
                why.unwrap_or_else(|| "it was written with another key".into())
            });
        }
        let Some(old) = plain.map(|p| dir.join(p)) else {
            return Ok(Vec::new());
        };
        let Ok(text) = std::fs::read(&old) else {
            return Ok(Vec::new());
        };
        if self.write(dir, name, &text) {
            forget(&old, text.len());
        }
        Ok(text)
    }

    /// Whether it was written.
    pub fn write(&self, dir: &Path, name: &str, text: &[u8]) -> bool {
        let Some(b) = self.close(name, text) else {
            return false;
        };
        let (path, tmp) = (dir.join(name), dir.join(format!("{name}.new")));
        let done = create(&tmp, true)
            .and_then(|mut f| f.write_all(&b).and_then(|()| f.sync_all()))
            .and_then(|()| std::fs::rename(&tmp, &path));
        if done.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        done.is_ok()
    }
}

/// Write zeros over a file, then remove it. (A disk may keep a copy still.)
fn forget(path: &Path, len: usize) {
    if let Ok(mut f) = std::fs::OpenOptions::new().write(true).open(path) {
        let _ = f.write_all(&vec![0; len]).and_then(|()| f.sync_all());
    }
    let _ = std::fs::remove_file(path);
}

/// A file only the user may read.
fn create(path: &Path, over: bool) -> std::io::Result<std::fs::File> {
    let mut o = std::fs::OpenOptions::new();
    o.write(true);
    if over {
        o.create(true).truncate(true);
    } else {
        o.create_new(true);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    o.open(path)
}

fn file_key_there(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.len() == 32)
}

/// The key in the file, made if it isn't there.
fn file_key(path: &Path) -> std::io::Result<Vec<u8>> {
    let read = || std::fs::read(path).ok().filter(|k| k.len() == 32);
    if let Some(k) = read() {
        return Ok(k);
    }
    let none = || std::io::Error::other("no random numbers");
    let k = random::<32>().ok_or_else(none)?;
    match create(path, false) {
        Ok(mut f) => f.write_all(&k).and_then(|()| f.sync_all())?,
        // Another window was quicker.
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            std::thread::sleep(std::time::Duration::from_millis(100));
            return read().ok_or(e);
        }
        Err(e) => return Err(e),
    }
    Ok(k.to_vec())
}

#[cfg(target_os = "macos")]
mod system {
    use security_framework::passwords::{get_generic_password, set_generic_password};
    use std::path::Path;

    const WHO: &str = "profile key";
    const NOT_FOUND: i32 = -25300;

    pub fn key(_: &Path) -> Result<Option<Vec<u8>>, String> {
        let says = |e: security_framework::base::Error| format!("the keychain says: {e}");
        match get_generic_password(super::NAME, WHO) {
            Ok(k) if k.len() == 32 => return Ok(Some(k)),
            Ok(_) => return Err("the key in the keychain is damaged".into()),
            Err(e) if e.code() == NOT_FOUND => {}
            Err(e) => return Err(says(e)),
        }
        let k = super::random::<32>().ok_or("no random numbers")?;
        set_generic_password(super::NAME, WHO, &k).map_err(says)?;
        Ok(Some(k.to_vec()))
    }
}

#[cfg(windows)]
mod system {
    use std::path::Path;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    /// The key as Windows protects it for this user.
    const FILE: &str = "key.dpapi";

    fn turn(b: &[u8], protect: bool) -> Result<Vec<u8>, String> {
        let from = CRYPT_INTEGER_BLOB {
            cbData: b.len() as u32,
            pbData: b.as_ptr() as *mut u8,
        };
        let mut to = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: std::ptr::null_mut(),
        };
        let (n, z) = (std::ptr::null(), std::ptr::null());
        // SAFETY: `from` points to `b`; `to` is filled by the call and freed
        // below.
        unsafe {
            let ok = if protect {
                CryptProtectData(
                    &from,
                    n,
                    z,
                    std::ptr::null(),
                    std::ptr::null(),
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &mut to,
                )
            } else {
                CryptUnprotectData(
                    &from,
                    std::ptr::null_mut(),
                    z,
                    std::ptr::null(),
                    std::ptr::null(),
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &mut to,
                )
            };
            if ok == 0 || to.pbData.is_null() {
                return Err(format!("Windows says: {}", std::io::Error::last_os_error()));
            }
            let out = std::slice::from_raw_parts(to.pbData, to.cbData as usize).to_vec();
            LocalFree(to.pbData as _);
            Ok(out)
        }
    }

    pub fn key(dir: &Path) -> Result<Option<Vec<u8>>, String> {
        let path = dir.join(FILE);
        if let Ok(b) = std::fs::read(&path) {
            let k = turn(&b, false)?;
            return match k.len() {
                32 => Ok(Some(k)),
                _ => Err("the profile's key is damaged".into()),
            };
        }
        let k = super::random::<32>().ok_or("no random numbers")?;
        let b = turn(&k, true)?;
        std::fs::write(&path, b).map_err(|e| e.to_string())?;
        Ok(Some(k.to_vec()))
    }
}

#[cfg(target_os = "linux")]
mod system {
    //! The secret service, by D-Bus: GNOME's keyring, KDE's wallet, KeePassXC.
    use std::collections::HashMap;
    use std::path::Path;
    use std::time::Duration;
    use zbus::blocking::{Connection, Proxy};
    use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};

    const TO: &str = "org.freedesktop.secrets";
    const AT: &str = "/org/freedesktop/secrets";
    /// How long the user may take to unlock it.
    const PATIENCE: Duration = Duration::from_secs(120);

    type Secret = (OwnedObjectPath, Vec<u8>, Vec<u8>, String);

    fn about() -> HashMap<&'static str, &'static str> {
        HashMap::from([("application", super::NAME), ("what", "profile key")])
    }

    pub fn key(_: &Path) -> Result<Option<Vec<u8>>, String> {
        // Without a desktop there is no bus, or nobody on it who keeps keys.
        let Ok(bus) = Connection::session() else {
            return Ok(None);
        };
        let face = |what: &str| format!("org.freedesktop.Secret.{what}");
        let Ok(all) = Proxy::new(&bus, TO, AT, face("Service")) else {
            return Ok(None);
        };
        let opened: Result<(OwnedValue, OwnedObjectPath), _> =
            all.call("OpenSession", &("plain", Value::from("")));
        let Ok((_, session)) = opened else {
            return Ok(None);
        };
        let says = |e: zbus::Error| format!("the desktop's keyring says: {e}");
        let unlock = |what: &[ObjectPath]| -> Result<(), String> {
            let (_, ask): (Vec<OwnedObjectPath>, OwnedObjectPath) =
                all.call("Unlock", &(what,)).map_err(says)?;
            finish(&bus, &ask, &face("Prompt"))
        };
        let (open, locked): (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) =
            all.call("SearchItems", &(about(),)).map_err(says)?;
        if open.is_empty() && !locked.is_empty() {
            unlock(&[locked[0].as_ref()])?;
        }
        if let Some(item) = open.first().or(locked.first()) {
            let item = Proxy::new(&bus, TO, item.as_ref(), face("Item")).map_err(says)?;
            let (_, _, k, _): Secret = item.call("GetSecret", &(&session,)).map_err(says)?;
            return match k.len() {
                32 => Ok(Some(k)),
                _ => Err("the key in the keyring is damaged".into()),
            };
        }
        let home: OwnedObjectPath = all.call("ReadAlias", &("default",)).map_err(says)?;
        if home.as_str() == "/" {
            // A keyring that was never set up.
            return Ok(None);
        }
        let home = Proxy::new(&bus, TO, home.as_ref(), face("Collection")).map_err(says)?;
        if home.get_property::<bool>("Locked").unwrap_or(false) {
            unlock(&[home.path().as_ref()])?;
        }
        let k = super::random::<32>().ok_or("no random numbers")?;
        let props: HashMap<String, Value> = HashMap::from([
            (face("Item.Label"), Value::from("CoGgg: key of the profile")),
            (face("Item.Attributes"), Value::from(about())),
        ]);
        let secret = (
            &session,
            Vec::<u8>::new(),
            k.to_vec(),
            "application/octet-stream",
        );
        let (_, ask): (OwnedObjectPath, OwnedObjectPath) = home
            .call("CreateItem", &(props, secret, true))
            .map_err(says)?;
        finish(&bus, &ask, &face("Prompt"))?;
        Ok(Some(k.to_vec()))
    }

    /// Let the desktop ask the user, if it wants to.
    fn finish(bus: &Connection, ask: &OwnedObjectPath, face: &str) -> Result<(), String> {
        if ask.as_str() == "/" {
            return Ok(());
        }
        let says = |e: zbus::Error| format!("the desktop's keyring says: {e}");
        let p = Proxy::new(bus, TO, ask.as_ref(), face.to_string()).map_err(says)?;
        let mut done = p.receive_signal("Completed").map_err(says)?;
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let no = done
                .next()
                .and_then(|m| m.body().deserialize::<(bool, OwnedValue)>().ok());
            let _ = tx.send(no.is_some_and(|(no, _)| !no));
        });
        p.call::<_, _, ()>("Prompt", &("",)).map_err(says)?;
        match rx.recv_timeout(PATIENCE) {
            Ok(true) => Ok(()),
            _ => Err("the desktop's keyring stayed locked".into()),
        }
    }
}

#[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
mod system {
    pub fn key(_: &std::path::Path) -> Result<Option<Vec<u8>>, String> {
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("coggg-seal-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn only_the_same_profile_reads_it() {
        let (a, b) = (dir("a"), dir("b"));
        let s = Seal::of(&a, false);
        assert_eq!(s.keeper, Keeper::File);
        assert!(s.write(&a, "x", b"secret"));
        let raw = std::fs::read(a.join("x")).unwrap();
        assert!(!raw.windows(6).any(|w| w == b"secret"));
        assert_eq!(Seal::of(&a, false).read(&a, "x", None).unwrap(), b"secret");
        // Another profile, another name, and a changed file.
        assert!(Seal::of(&b, false).open("x", &raw).is_none());
        assert!(s.open("y", &raw).is_none());
        let mut bad = raw.clone();
        *bad.last_mut().unwrap() ^= 1;
        assert!(s.open("x", &bad).is_none());
        assert!(s.open("x", &raw[..10]).is_none());
        for d in [a, b] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    #[test]
    fn what_was_open_before_is_taken_in_once() {
        let d = dir("old");
        std::fs::write(d.join("old.tsv"), "a\tb").unwrap();
        let s = Seal::of(&d, false);
        assert_eq!(s.read(&d, "new", Some("old.tsv")).unwrap(), b"a\tb");
        assert!(!d.join("old.tsv").exists());
        assert_eq!(s.read(&d, "new", Some("old.tsv")).unwrap(), b"a\tb");
        // Without its key it isn't taken for empty.
        std::fs::remove_file(d.join("key")).unwrap();
        assert!(Seal::of(&d, false).read(&d, "new", None).is_err());
        let _ = std::fs::remove_dir_all(d);
    }

    #[cfg(unix)]
    #[test]
    fn nobody_else_may_read_the_files() {
        use std::os::unix::fs::PermissionsExt;
        let d = dir("mode");
        let s = Seal::of(&d, false);
        s.write(&d, "x", b"1");
        for f in ["key", "x"] {
            let m = std::fs::metadata(d.join(f)).unwrap().permissions().mode();
            assert_eq!(m & 0o777, 0o600, "{f}");
        }
        let _ = std::fs::remove_dir_all(d);
    }
}
