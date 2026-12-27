//! Files the user chose to upload (3.8). The window keeps where each one is
//! under a number; pages, rooms included, know only the number, the name, the
//! size and the type, and read a file through the window, which checks that
//! the file was chosen for that site.
//!
//! A form's body with files is put together in a file of its own, which is
//! then sent as it is read from the disk (on macOS and Linux: mapped into
//! memory), so a large file isn't held in memory.

use coggg_engine::forms::PickedFile;
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

/// One chosen file: where it is, and the site of the page it was chosen in.
#[derive(Clone, Debug)]
struct Pick {
    path: PathBuf,
    site: String,
}

#[derive(Debug, Default)]
pub struct Picks {
    files: Mutex<HashMap<u64, Pick>>,
    next: AtomicU64,
}

/// Types of files by their ending, for `File.type` and `accept`.
pub const TYPES: &[(&str, &str)] = &[
    ("txt", "text/plain"),
    ("html", "text/html"),
    ("htm", "text/html"),
    ("css", "text/css"),
    ("csv", "text/csv"),
    ("js", "text/javascript"),
    ("json", "application/json"),
    ("xml", "application/xml"),
    ("pdf", "application/pdf"),
    ("zip", "application/zip"),
    ("png", "image/png"),
    ("jpg", "image/jpeg"),
    ("jpeg", "image/jpeg"),
    ("gif", "image/gif"),
    ("webp", "image/webp"),
    ("avif", "image/avif"),
    ("svg", "image/svg+xml"),
    ("avif", "image/avif"),
    ("bmp", "image/bmp"),
    ("ico", "image/x-icon"),
    ("mp3", "audio/mpeg"),
    ("wav", "audio/wav"),
    ("ogg", "audio/ogg"),
    ("flac", "audio/flac"),
    ("m4a", "audio/mp4"),
    ("mp4", "video/mp4"),
    ("webm", "video/webm"),
    ("mov", "video/quicktime"),
    ("doc", "application/msword"),
    (
        "docx",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
    ),
    ("xls", "application/vnd.ms-excel"),
    (
        "xlsx",
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
    ),
    (
        "pptx",
        "application/vnd.openxmlformats-officedocument.presentationml.presentation",
    ),
    ("md", "text/markdown"),
    ("wasm", "application/wasm"),
];

/// The type of a file by its name, or "".
pub fn type_of(name: &str) -> &'static str {
    let Some((_, end)) = name.rsplit_once('.') else {
        return "";
    };
    let end = end.to_ascii_lowercase();
    TYPES.iter().find(|(e, _)| *e == end).map_or("", |(_, t)| t)
}

/// The endings `accept` (`image/*,.pdf`) allows, for the system's dialog;
/// empty when it allows anything or names nothing CoGgg knows.
pub fn endings(accept: &str) -> Vec<String> {
    let mut out = Vec::new();
    for a in accept.split(',').map(|a| a.trim().to_ascii_lowercase()) {
        if let Some(e) = a.strip_prefix('.') {
            if !e.is_empty() {
                out.push(e.to_string());
            }
        } else if let Some(kind) = a.strip_suffix("/*") {
            out.extend(
                TYPES
                    .iter()
                    .filter(|(_, t)| t.split('/').next() == Some(kind))
                    .map(|(e, _)| e.to_string()),
            );
        } else if a.contains('/') {
            let before = out.len();
            out.extend(
                TYPES
                    .iter()
                    .filter(|(_, t)| *t == a)
                    .map(|(e, _)| e.to_string()),
            );
            if out.len() == before {
                // A type CoGgg doesn't know: allow anything.
                return Vec::new();
            }
        }
    }
    out.dedup();
    out
}

impl Picks {
    /// Keep files chosen in a page of `site`; `files` are paths and, for a
    /// chosen folder, the path from there.
    pub fn add(&self, files: Vec<(PathBuf, String)>, site: &str) -> Vec<PickedFile> {
        let mut kept = self.files.lock().unwrap_or_else(|e| e.into_inner());
        let mut out = Vec::new();
        for (path, relative) in files {
            let Ok(meta) = std::fs::metadata(&path) else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            // Small enough for a script's numbers.
            let token = (self.next.fetch_add(1, Ordering::Relaxed) + 1)
                | (std::process::id() as u64 & 0xf_ffff) << 32;
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let modified = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_millis() as i64);
            out.push(PickedFile {
                token,
                mime: type_of(&name).to_string(),
                name,
                size: meta.len(),
                modified,
                relative,
            });
            kept.insert(
                token,
                Pick {
                    path,
                    site: site.to_string(),
                },
            );
        }
        out
    }

    fn pick(&self, token: u64) -> Option<Pick> {
        let kept = self.files.lock().unwrap_or_else(|e| e.into_inner());
        kept.get(&token).cloned()
    }

    /// Whether the file `token` was chosen in a page of `site`.
    pub fn belongs(&self, token: u64, site: &str) -> bool {
        self.pick(token).is_some_and(|p| p.site == site)
    }

    /// `len` bytes of the file from `start`, at most 64 MB at a time.
    pub fn read(&self, token: u64, start: u64, len: u64) -> Option<Vec<u8>> {
        let p = self.pick(token)?;
        let mut f = std::fs::File::open(&p.path).ok()?;
        f.seek(SeekFrom::Start(start)).ok()?;
        let mut out = Vec::new();
        f.take(len.min(64 << 20)).read_to_end(&mut out).ok()?;
        Some(out)
    }

    /// A form's body with its files in it (see [`crate::PostData::uploads`]):
    /// only those chosen in a page of a site that `sent_by` says sends it.
    pub fn body<'a>(
        &self,
        body: &'a [u8],
        uploads: &[(u64, u64)],
        sent_by: impl Fn(&str) -> bool,
    ) -> Body<'a> {
        let uploads: Vec<(u64, u64)> = uploads
            .iter()
            .copied()
            .filter(|&(_, t)| self.pick(t).is_some_and(|p| sent_by(&p.site)))
            .collect();
        let uploads = &uploads[..];
        if uploads.is_empty() {
            return Body::Plain(body);
        }
        match self.spool(body, uploads) {
            Some(b) => b,
            None => Body::Plain(body),
        }
    }

    fn spool(&self, body: &[u8], uploads: &[(u64, u64)]) -> Option<Body<'static>> {
        let mut spool = spool_file()?;
        let file = &mut spool.file;
        let mut at = 0usize;
        for &(to, token) in uploads {
            let to = (to as usize).min(body.len()).max(at);
            std::io::Write::write_all(file, &body[at..to]).ok()?;
            at = to;
            if let Some(mut f) = self
                .pick(token)
                .and_then(|p| std::fs::File::open(p.path).ok())
            {
                std::io::copy(&mut f, file).ok()?;
            }
        }
        std::io::Write::write_all(file, &body[at..]).ok()?;
        Body::of(spool)
    }
}

/// A new file for a body, already gone from its folder so that nothing is
/// left behind.
fn spool_file() -> Option<Spool> {
    let name = format!(
        "coggg-upload-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    );
    let path = std::env::temp_dir().join(name);
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&path)
        .ok()?;
    #[cfg(unix)]
    let _ = std::fs::remove_file(&path);
    Some(Spool { file, path })
}

/// The file a body is put together in.
struct Spool {
    file: std::fs::File,
    #[cfg_attr(unix, allow(dead_code))]
    path: PathBuf,
}

/// The bytes to send.
pub enum Body<'a> {
    Plain(&'a [u8]),
    /// Read from a file: mapped into memory where the system can.
    #[cfg(unix)]
    Mapped(*const u8, usize),
    #[cfg(not(unix))]
    Made(Vec<u8>),
}

// SAFETY: the mapping is read only and belongs to this value alone.
#[cfg(unix)]
unsafe impl Send for Body<'_> {}

impl Body<'static> {
    #[cfg(unix)]
    fn of(spool: Spool) -> Option<Body<'static>> {
        use std::os::fd::AsRawFd;
        let file = spool.file;
        let len = file.metadata().ok()?.len() as usize;
        if len == 0 {
            return Some(Body::Plain(&[]));
        }
        // SAFETY: a private, read-only mapping of a file this process made
        // and nobody else can open; it stays valid after the file is closed.
        let p = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ,
                libc::MAP_PRIVATE,
                file.as_raw_fd(),
                0,
            )
        };
        if p == libc::MAP_FAILED {
            return None;
        }
        Some(Body::Mapped(p as *const u8, len))
    }

    #[cfg(not(unix))]
    fn of(mut file: Spool) -> Option<Body<'static>> {
        let mut all = Vec::new();
        file.file.seek(SeekFrom::Start(0)).ok()?;
        file.file.read_to_end(&mut all).ok()?;
        drop(file.file);
        let _ = std::fs::remove_file(&file.path);
        Some(Body::Made(all))
    }
}

impl std::ops::Deref for Body<'_> {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        match self {
            Body::Plain(b) => b,
            // SAFETY: mapped in `of` for `len` bytes until dropped.
            #[cfg(unix)]
            Body::Mapped(p, len) => unsafe { std::slice::from_raw_parts(*p, *len) },
            #[cfg(not(unix))]
            Body::Made(v) => v,
        }
    }
}

impl Drop for Body<'_> {
    fn drop(&mut self) {
        #[cfg(unix)]
        if let Body::Mapped(p, len) = self {
            // SAFETY: mapped in `of` with this length.
            unsafe { libc::munmap(*p as *mut libc::c_void, *len) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_body_gets_its_files() {
        let dir = std::env::temp_dir().join(format!("coggg-picks-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.txt");
        std::fs::write(&a, b"hello").unwrap();
        let picks = Picks::default();
        let got = picks.add(vec![(a, String::new())], "http://x.test");
        assert_eq!(got.len(), 1);
        assert_eq!((got[0].name.as_str(), got[0].size), ("a.txt", 5));
        assert_eq!(got[0].mime, "text/plain");
        let t = got[0].token;
        assert!(picks.belongs(t, "http://x.test"));
        assert!(!picks.belongs(t, "http://y.test"));
        assert_eq!(picks.read(t, 1, 3).unwrap(), b"ell");
        let b = picks.body(b"[]", &[(1, t)], |s| s == "http://x.test");
        assert_eq!(&*b, b"[hello]");
        let b = picks.body(b"[]", &[(1, t)], |s| s == "http://y.test");
        assert_eq!(&*b, b"[]");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn accept_names_endings() {
        assert!(endings("image/*").contains(&"png".to_string()));
        assert_eq!(endings(".pdf, .TXT"), vec!["pdf", "txt"]);
        assert!(endings("application/x-unknown").is_empty());
        assert!(endings("").is_empty());
    }
}
