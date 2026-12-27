//! Updates that install themselves (5.0), for builds that know the key of
//! whoever publishes them (see [`coggg_browser::updates`]).
//!
//! Once a day the newest release is asked for. If it is newer, the signed
//! list of its files is fetched, and the file for this system; both go to
//! the profile's `updates` folder. At the next start, before any window is
//! open, they are checked again, the new program says its version once, and
//! takes the old one's place. A CoGgg that may not write where it is
//! installed (from a package of the system, say) leaves that to the user.

use coggg_browser::updates::{self, Check, Manifest, Progress, UpdateFile, Version, MANIFEST};
use coggg_browser::Fetcher;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::Duration;
use url::Url;

const DAY: Duration = Duration::from_secs(24 * 3600);
/// The first look, once the window is there and has loaded its page.
const SOON: Duration = Duration::from_secs(40);
const MOST: u64 = 512 << 20;

/// The name of this system in a release.
pub fn system() -> Option<&'static str> {
    if cfg!(target_os = "macos") {
        Some("macos-universal")
    } else if cfg!(all(windows, target_arch = "x86_64")) {
        Some("windows-x64")
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        Some("linux-x86_64")
    } else {
        None
    }
}

/// `coggg --update-key FILE`: make the pair of keys. The private one goes to
/// the file.
pub fn make_key(to: &str) -> Result<(), String> {
    if Path::new(to).exists() {
        return Err(format!("{to} is there already"));
    }
    let (private, public) = updates::new_key().ok_or("there are no random numbers")?;
    coggg_browser::profile::write_private(Path::new(to), &(private + "\n"));
    if !Path::new(to).exists() {
        return Err(format!("{to} can't be written"));
    }
    println!("{public}");
    eprintln!("The private key is in {to}. Keep it secret, and keep a copy: without it no CoGgg out there takes another update.");
    Ok(())
}

/// `coggg --sign-update KEY FILE...`: write the list for a release of this
/// version with these files. The key is a file, or in the variable
/// `COGGG_UPDATE_SIGNING_KEY` for `-`.
pub fn sign(args: &[String]) -> Result<(), String> {
    let [key, files @ ..] = args else {
        return Err("--sign-update needs the key and the files".into());
    };
    let key = match key.as_str() {
        "-" => std::env::var("COGGG_UPDATE_SIGNING_KEY").map_err(|e| e.to_string())?,
        k => std::fs::read_to_string(k).map_err(|e| format!("{k}: {e}"))?,
    };
    let mut m = Manifest {
        version: updates::VERSION.into(),
        files: Vec::new(),
    };
    for f in files {
        let b = std::fs::read(f).map_err(|e| format!("{f}: {e}"))?;
        let name = Path::new(f).file_name().unwrap_or_default();
        let name = name.to_string_lossy().into_owned();
        let known = [
            "linux-x86_64.tar.gz",
            "windows-x64.zip",
            "macos-universal.zip",
        ];
        let end = known.iter().find(|e| name.ends_with(*e));
        let system = end.and_then(|e| e.split('.').next());
        m.files.push(UpdateFile {
            system: system
                .ok_or(format!("{name} is for no system that updates itself"))?
                .into(),
            name,
            size: b.len() as u64,
            sha256: updates::sha256(&b),
        });
    }
    print!("{}", m.sign(&key)?);
    Ok(())
}

/// What an update needs to know.
#[derive(Clone, Debug)]
pub struct Place {
    /// Where updates wait: `updates` in the user's own profile.
    pub dir: PathBuf,
    /// The program that runs.
    pub exe: PathBuf,
    pub current: String,
    /// The public key.
    pub key: String,
    pub system: String,
}

impl Place {
    /// For this program; `None` if it doesn't update itself.
    pub fn here() -> Option<Place> {
        let exe = std::env::current_exe().ok()?;
        Some(Place {
            dir: coggg_browser::profile::default_dir()?.join("updates"),
            exe: std::fs::canonicalize(&exe).unwrap_or(exe),
            current: updates::VERSION.into(),
            key: updates::UPDATE_KEY?.into(),
            system: system()?.into(),
        })
    }

    /// What is replaced: the program, or the whole app on macOS, whose
    /// signature is for all of it.
    fn whole(&self) -> PathBuf {
        let app = self
            .exe
            .ancestors()
            .find(|p| p.extension().is_some_and(|e| e == "app"));
        app.unwrap_or(&self.exe).to_path_buf()
    }

    /// Whether CoGgg may put another program where it is.
    fn may_replace(&self) -> bool {
        let whole = self.whole();
        let Some(dir) = whole.parent() else {
            return false;
        };
        let probe = dir.join(format!(".coggg-{}", std::process::id()));
        let may = File::create_new(&probe).is_ok();
        let _ = std::fs::remove_file(probe);
        may
    }

    /// The update that waits here, if it is newer than what runs.
    fn waiting(&self) -> Option<(Manifest, PathBuf)> {
        let text = std::fs::read_to_string(self.dir.join(MANIFEST)).ok()?;
        let m = Manifest::read(&text, &self.key).ok()?;
        if Version::parse(&m.version)? <= Version::parse(&self.current)? {
            return None;
        }
        let f = m.files.iter().find(|f| f.system == self.system)?;
        let path = self.dir.join(&f.name);
        let b = std::fs::read(&path).ok()?;
        (b.len() as u64 == f.size && updates::sha256(&b) == f.sha256).then_some((m, path))
    }

    /// Look for an update and get it. `api` says which release is the
    /// newest, `files` is where a release's files are, but for its tag.
    pub fn look(&self, api: &Url, files: &str) -> Progress {
        // With nothing of the user's.
        let f = Fetcher::new();
        let tag = match updates::judge(
            &self.current,
            &match updates::newest(&f, api) {
                Ok(t) => t,
                Err(why) => return Progress::Failed(why),
            },
        ) {
            Check::Newer { tag } => tag,
            Check::Failed(why) => return Progress::Failed(why),
            _ => return Progress::Looks,
        };
        let version = tag.trim_start_matches('v').to_string();
        if let Some((m, _)) = self.waiting().filter(|w| w.0.version == version) {
            return Progress::Ready(m.version);
        }
        if !self.may_replace() {
            return Progress::CantReplace(version);
        }
        updates::set_progress(Progress::Getting(version.clone()));
        match self.get(&f, &format!("{files}/{tag}"), &version) {
            Ok(()) => Progress::Ready(version),
            Err(why) => Progress::Failed(why),
        }
    }

    fn get(&self, f: &Fetcher, from: &str, version: &str) -> Result<(), String> {
        let load = |name: &str, most: u64| {
            let url = Url::parse(&format!("{from}/{name}")).map_err(|e| e.to_string())?;
            let r = f.fetch_bytes(&url, most).map_err(|e| e.to_string())?;
            match r.status {
                200 => Ok(r.bytes),
                s => Err(format!("the server answered {s} for {name}")),
            }
        };
        let text = String::from_utf8(load(MANIFEST, 1 << 20)?)
            .map_err(|_| "the list of the update's files can't be read")?;
        let m = Manifest::read(&text, &self.key)?;
        if m.version != version {
            return Err("the update isn't the version it should be".into());
        }
        let file = m.files.iter().find(|f| f.system == self.system);
        let file = file.ok_or("the update has nothing for this system")?;
        if file.size > MOST {
            return Err("the update is too large".into());
        }
        let b = load(&file.name, file.size + 1)?;
        if b.len() as u64 != file.size || updates::sha256(&b) != file.sha256 {
            return Err("the update isn't the file that was signed".into());
        }
        let write = || {
            let _ = std::fs::remove_dir_all(&self.dir);
            coggg_browser::profile::create_private_dir(&self.dir);
            std::fs::write(self.dir.join(&file.name), &b)?;
            // Last: only then is there an update.
            std::fs::write(self.dir.join(MANIFEST), &text)
        };
        write().map_err(|e| format!("the update can't be kept: {e}"))
    }

    /// Put the update that waits in the place of this program. True if a
    /// new program is there now. No other CoGgg may be running.
    pub fn apply(&self) -> Result<bool, String> {
        let Some((m, archive)) = self.waiting() else {
            return Ok(false);
        };
        let done = self.replace(&m, &archive);
        // Tried once: it isn't in the way of the next start if it failed.
        let _ = std::fs::remove_file(self.dir.join(MANIFEST));
        let _ = std::fs::remove_file(archive);
        done.map(|()| true)
    }

    fn replace(&self, m: &Manifest, archive: &Path) -> Result<(), String> {
        let whole = self.whole();
        let beside = |end: &str| {
            let mut n = whole.file_name().unwrap_or_default().to_os_string();
            n.push(end);
            whole.with_file_name(n)
        };
        let (new, old) = (beside(".new"), beside(".old"));
        remove(&new);
        remove(&old);
        let r = self.replace_with(m, archive, &whole, &new, &old);
        if r.is_err() {
            remove(&new);
        }
        r
    }

    fn replace_with(
        &self,
        m: &Manifest,
        archive: &Path,
        whole: &Path,
        new: &Path,
        old: &Path,
    ) -> Result<(), String> {
        let says = |e: std::io::Error| e.to_string();
        let program = if whole == self.exe {
            let b = std::fs::read(archive).map_err(says)?;
            let program = match archive.extension().is_some_and(|e| e == "zip") {
                true => from_zip(&b),
                false => from_tar(&b),
            };
            let program = program.ok_or("there is no program in the update")?;
            std::fs::write(new, program).map_err(says)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = std::fs::metadata(whole).map_or(0o755, |m| m.permissions().mode());
                std::fs::set_permissions(new, std::fs::Permissions::from_mode(mode))
                    .map_err(says)?;
            }
            new.to_path_buf()
        } else {
            // An app of macOS: its own tools keep its signature whole.
            let run = |c: &str, a: &[&std::ffi::OsStr]| {
                let s = std::process::Command::new(c).args(a).status();
                s.is_ok_and(|s| s.success())
            };
            let out = new.with_extension("unpacked");
            remove(&out);
            let x = [
                "-x".as_ref(),
                "-k".as_ref(),
                archive.as_os_str(),
                out.as_os_str(),
            ];
            let app = out.join(whole.file_name().unwrap_or_default());
            let fine = run("/usr/bin/ditto", &x)
                && run(
                    "/usr/bin/codesign",
                    &["--verify".as_ref(), "--strict".as_ref(), app.as_os_str()],
                )
                && std::fs::rename(&app, new).is_ok();
            remove(&out);
            if !fine {
                return Err("the new app can't be unpacked".into());
            }
            let inside = self.exe.strip_prefix(whole).map_err(|e| e.to_string())?;
            new.join(inside)
        };
        // It has to run here before it takes this one's place.
        let said = std::process::Command::new(&program)
            .arg("--version")
            .output()
            .map_err(says)?;
        let said = String::from_utf8_lossy(&said.stdout);
        if said.trim() != format!("coggg {}", m.version) {
            return Err(format!(
                "the new program doesn't run here (it said {:?})",
                said.trim()
            ));
        }
        std::fs::rename(whole, old).map_err(says)?;
        if let Err(e) = std::fs::rename(new, whole) {
            let _ = std::fs::rename(old, whole);
            return Err(e.to_string());
        }
        // Windows keeps the program that runs: the next update removes it.
        remove(old);
        Ok(())
    }
}

fn remove(p: &Path) {
    if p.is_dir() {
        let _ = std::fs::remove_dir_all(p);
    } else {
        let _ = std::fs::remove_file(p);
    }
}

fn from_zip(b: &[u8]) -> Option<Vec<u8>> {
    let a = coggg_browser::extensions::zip::open(b).ok()?.files;
    let is = |n: &str| n.rsplit('/').next() == Some("coggg.exe");
    a.into_iter().find(|f| is(&f.0)).map(|f| f.1)
}

/// The file `coggg` of a `.tar.gz`.
fn from_tar(b: &[u8]) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut all = Vec::new();
    flate2::read::GzDecoder::new(b)
        .take(MOST)
        .read_to_end(&mut all)
        .ok()?;
    let mut at = 0;
    while let Some(head) = all.get(at..at + 512) {
        let text = |r: std::ops::Range<usize>| {
            let t = &head[r];
            let end = t.iter().position(|c| *c == 0).unwrap_or(t.len());
            String::from_utf8_lossy(&t[..end]).trim().to_string()
        };
        let size = usize::from_str_radix(&text(124..136), 8).ok()?;
        let body = all.get(at + 512..at + 512 + size)?;
        let plain = matches!(head[156], 0 | b'0');
        if plain && text(0..100).rsplit('/').next() == Some("coggg") {
            return Some(body.to_vec());
        }
        at += 512 + size.div_ceil(512) * 512;
    }
    None
}

/// At the start of a window: use the update that waits, if no other CoGgg
/// runs. The new program, if it should be started in place of this one: the
/// system no longer says so by itself, since the old one was moved away.
/// A private window makes no folder for this.
pub fn at_start(private: bool) -> Option<PathBuf> {
    let place = Place::here()?;
    let profile = place.dir.parent()?;
    if private && !profile.exists() {
        return None;
    }
    coggg_browser::profile::create_private_dir(profile);
    // Every window holds this file as long as it is open.
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(profile.join("running.lock"))
        .ok()?;
    let mut new = false;
    if lock.try_lock().is_ok() {
        new = match place.apply() {
            Ok(done) => done,
            Err(why) => {
                updates::set_progress(Progress::Failed(why));
                false
            }
        };
        let _ = lock.unlock();
    }
    let _ = lock.lock_shared();
    std::mem::forget(lock);
    new.then_some(place.exe)
}

/// Look once a day from now on, while the user wants it.
pub fn keep_looking(fetcher: &Fetcher) {
    let Some(place) = Place::here() else {
        return;
    };
    let fetcher = fetcher.clone();
    let work = move || {
        let stamp = place.dir.with_file_name("updates-seen");
        std::thread::sleep(SOON);
        loop {
            let wants = fetcher.settings().updates;
            let age = std::fs::metadata(&stamp).and_then(|m| m.modified());
            let age = age.ok().and_then(|t| t.elapsed().ok()).unwrap_or(DAY);
            if !wants {
                updates::set_progress(Progress::Off);
            } else if age >= DAY {
                let _ = std::fs::write(&stamp, "");
                if let Ok(api) = Url::parse(&updates::api_url()) {
                    updates::set_progress(place.look(&api, &updates::files_url()));
                }
            } else if let Some((m, _)) = place.waiting() {
                updates::set_progress(Progress::Ready(m.version));
            } else if !matches!(updates::progress(), Progress::Failed(_)) {
                updates::set_progress(Progress::Looks);
            }
            std::thread::sleep(Duration::from_secs(3600));
        }
    };
    let _ = std::thread::Builder::new()
        .name("updates".into())
        .spawn(work);
}
