//! Updates that install themselves (5.0): only what is signed is taken, and
//! the program is replaced by one that runs.
#![cfg(unix)]

use coggg_browser::updates::{self, Manifest, Progress, UpdateFile, MANIFEST};
use coggg_shell::update::Place;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use url::Url;

type Files = Arc<Mutex<HashMap<String, Vec<u8>>>>;

/// A server with these files.
fn server(files: Files) -> String {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let at = format!("http://{}", l.local_addr().unwrap());
    std::thread::spawn(move || {
        for s in l.incoming() {
            let mut s = s.unwrap();
            let mut b = [0; 4096];
            let n = s.read(&mut b).unwrap_or(0);
            let path = String::from_utf8_lossy(&b[..n]);
            let path = path.split(' ').nth(1).unwrap_or("").to_string();
            let (code, body) = match files.lock().unwrap().get(&path) {
                Some(b) => ("200 OK", b.clone()),
                None => ("404 Not Found", Vec::new()),
            };
            let n = body.len();
            let _ = write!(
                s,
                "HTTP/1.1 {code}\r\ncontent-length: {n}\r\nconnection: close\r\n\r\n"
            );
            let _ = s.write_all(&body);
        }
    });
    at
}

fn folder(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("coggg-update-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A program that says it is this version.
fn program(at: &Path, says: &str) {
    std::fs::write(at, format!("#!/bin/sh\necho 'coggg {says}'\n")).unwrap();
    std::fs::set_permissions(at, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn says(at: &Path) -> String {
    let o = std::process::Command::new(at).output().unwrap();
    String::from_utf8(o.stdout).unwrap().trim().to_string()
}

struct Try {
    dir: PathBuf,
    place: Place,
    files: Files,
    api: Url,
    from: String,
    private: String,
}

impl Try {
    fn new(name: &str) -> Try {
        let dir = folder(name);
        std::fs::create_dir(dir.join("bin")).unwrap();
        let exe = dir.join("bin/coggg");
        program(&exe, "5.0.0");
        let (private, public) = updates::new_key().unwrap();
        let files = Files::default();
        let at = server(files.clone());
        Try {
            place: Place {
                dir: dir.join("updates"),
                exe,
                current: "5.0.0".into(),
                key: public,
                system: "linux-x86_64".into(),
            },
            api: Url::parse(&format!("{at}/latest")).unwrap(),
            from: format!("{at}/files"),
            files,
            private,
            dir,
        }
    }

    /// Publish a version whose program says `says`.
    fn publish(&self, version: &str, says: &str, key: &str) {
        let d = self.dir.join(format!("coggg-{version}-linux-x86_64"));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("README.md"), "x".repeat(700)).unwrap();
        program(&d.join("coggg"), says);
        let name = format!("coggg-{version}-linux-x86_64.tar.gz");
        let tar = std::process::Command::new("tar")
            .arg("-C")
            .arg(&self.dir)
            .arg("-czf")
            .arg(self.dir.join(&name))
            .arg(d.file_name().unwrap())
            .status();
        assert!(tar.unwrap().success());
        let b = std::fs::read(self.dir.join(&name)).unwrap();
        let m = Manifest {
            version: version.into(),
            files: vec![UpdateFile {
                system: "linux-x86_64".into(),
                name: name.clone(),
                size: b.len() as u64,
                sha256: updates::sha256(&b),
            }],
        };
        let mut f = self.files.lock().unwrap();
        let tag = format!("{{\"tag_name\": \"v{version}\"}}");
        f.insert("/latest".into(), tag.into_bytes());
        f.insert(format!("/files/v{version}/{name}"), b);
        let list = m.sign(key).unwrap().into_bytes();
        f.insert(format!("/files/v{version}/{MANIFEST}"), list);
    }

    fn look(&self) -> Progress {
        self.place.look(&self.api, &self.from)
    }
}

impl Drop for Try {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn a_signed_update_takes_the_programs_place() {
    let t = Try::new("signed");
    t.publish("5.0.0", "5.0.0", &t.private);
    assert_eq!(t.look(), Progress::Looks);
    assert!(!t.place.apply().unwrap());

    t.publish("5.1.0", "5.1.0", &t.private);
    assert_eq!(t.look(), Progress::Ready("5.1.0".into()));
    // Got once; it isn't fetched again.
    t.files.lock().unwrap().retain(|k, _| k == "/latest");
    assert_eq!(t.look(), Progress::Ready("5.1.0".into()));
    // The program that runs is as it was until the next start.
    assert_eq!(says(&t.place.exe), "coggg 5.0.0");
    assert!(t.place.apply().unwrap());
    assert_eq!(says(&t.place.exe), "coggg 5.1.0");
    // Nothing is left beside it, and it isn't done twice.
    assert_eq!(std::fs::read_dir(t.dir.join("bin")).unwrap().count(), 1);
    assert!(!t.place.apply().unwrap());
}

#[test]
fn what_others_signed_or_changed_is_left() {
    let t = Try::new("others");
    let (other, _) = updates::new_key().unwrap();
    t.publish("5.1.0", "5.1.0", &other);
    assert!(matches!(t.look(), Progress::Failed(w) if w.contains("signed")));

    // The right list, another file.
    t.publish("5.1.0", "5.1.0", &t.private);
    let file = "/files/v5.1.0/coggg-5.1.0-linux-x86_64.tar.gz";
    t.files.lock().unwrap().get_mut(file).unwrap()[40] ^= 1;
    assert!(matches!(t.look(), Progress::Failed(w) if w.contains("signed")));

    // An old release under the name of a new one.
    t.publish("4.0.0", "4.0.0", &t.private);
    {
        let mut f = t.files.lock().unwrap();
        let list = f[&format!("/files/v4.0.0/{MANIFEST}")].clone();
        f.insert(format!("/files/v5.2.0/{MANIFEST}"), list);
        f.insert("/latest".into(), b"{\"tag_name\": \"v5.2.0\"}".to_vec());
    }
    assert!(matches!(t.look(), Progress::Failed(w) if w.contains("version")));
    assert!(!t.place.apply().unwrap());

    // Changed after it came.
    t.publish("5.1.0", "5.1.0", &t.private);
    assert_eq!(t.look(), Progress::Ready("5.1.0".into()));
    let kept = t.place.dir.join("coggg-5.1.0-linux-x86_64.tar.gz");
    std::fs::write(&kept, "something else").unwrap();
    assert!(!t.place.apply().unwrap());
    assert_eq!(says(&t.place.exe), "coggg 5.0.0");
}

#[test]
fn a_program_that_doesnt_run_is_not_used() {
    let t = Try::new("broken");
    t.publish("5.1.0", "nothing of use", &t.private);
    assert_eq!(t.look(), Progress::Ready("5.1.0".into()));
    let why = t.place.apply().unwrap_err();
    assert!(why.contains("doesn't run here"), "{why}");
    assert_eq!(says(&t.place.exe), "coggg 5.0.0");
    assert_eq!(std::fs::read_dir(t.dir.join("bin")).unwrap().count(), 1);
    // It isn't tried at every start.
    assert!(!t.place.apply().unwrap());
}
