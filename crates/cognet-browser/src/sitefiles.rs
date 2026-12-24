//! The files a site keeps (3.4): IndexedDB, the Cache interface and service
//! workers each have a folder per site in the profile. In the window they
//! are a [`Folder`]; in a room, whose process may not touch the disk, the
//! window reads and writes them for it ([`crate::broker::Ask::Files`]),
//! only in the folders of the room's own site.

use std::io::Write;
use std::path::PathBuf;

/// What can be kept: a store's name is the name of its folder in the
/// profile.
pub const STORES: &[&str] = &["databases", "replies", "services"];

/// A name a file of a site may have: letters, digits, `.`, `_` and `-`,
/// and no way out of its folder.
pub fn name_ok(n: &str) -> bool {
    !n.is_empty()
        && n.len() <= 100
        && n != "."
        && n != ".."
        && n
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// One site's folder in one store.
pub trait SiteFiles: Send + Sync {
    /// The files there are, with their sizes.
    fn list(&self) -> Vec<(String, u64)>;
    fn read(&self, name: &str) -> Option<Vec<u8>>;
    /// Put `bytes` in place of the file, whole or not at all.
    fn replace(&self, name: &str, bytes: &[u8]) -> std::io::Result<()>;
    /// Cut the file to `at` bytes and add `bytes` after them.
    fn append_at(&self, name: &str, at: u64, bytes: &[u8]) -> std::io::Result<()>;
    fn remove(&self, name: &str);
    /// The folder and all in it.
    fn remove_all(&self);
}

impl std::fmt::Debug for dyn SiteFiles {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SiteFiles")
    }
}

/// A folder on this computer.
#[derive(Debug, Clone)]
pub struct Folder(pub PathBuf);

fn bad_name() -> std::io::Error {
    std::io::Error::other("not a name a site's file may have")
}

impl SiteFiles for Folder {
    fn list(&self) -> Vec<(String, u64)> {
        let Ok(rd) = std::fs::read_dir(&self.0) else {
            return Vec::new();
        };
        let mut out: Vec<(String, u64)> = rd
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
            .filter_map(|e| {
                let name = e.file_name().into_string().ok()?;
                let size = e.metadata().map_or(0, |m| m.len());
                Some((name, size))
            })
            .collect();
        out.sort();
        out
    }

    fn read(&self, name: &str) -> Option<Vec<u8>> {
        if !name_ok(name) {
            return None;
        }
        std::fs::read(self.0.join(name)).ok()
    }

    fn replace(&self, name: &str, bytes: &[u8]) -> std::io::Result<()> {
        if !name_ok(name) {
            return Err(bad_name());
        }
        std::fs::create_dir_all(&self.0)?;
        let path = self.0.join(name);
        let beside = self.0.join(format!("{name}.new"));
        {
            let mut o = std::fs::OpenOptions::new();
            o.create(true).write(true).truncate(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                o.mode(0o600);
            }
            let mut f = o.open(&beside)?;
            f.write_all(bytes)?;
            f.sync_data()?;
        }
        std::fs::rename(&beside, path)
    }

    fn append_at(&self, name: &str, at: u64, bytes: &[u8]) -> std::io::Result<()> {
        if !name_ok(name) {
            return Err(bad_name());
        }
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .open(self.0.join(name))?;
        f.set_len(at)?;
        use std::io::Seek;
        f.seek(std::io::SeekFrom::End(0))?;
        if let Err(e) = f.write_all(bytes) {
            // Half a piece would hide all that follows it.
            let _ = f.set_len(at);
            return Err(e);
        }
        Ok(())
    }

    fn remove(&self, name: &str) {
        if name_ok(name) {
            let _ = std::fs::remove_file(self.0.join(name));
        }
    }

    fn remove_all(&self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_stay_in_their_folder() {
        for bad in ["", ".", "..", "../x", "a/b", "a\\b", "x\0", "é"] {
            assert!(!name_ok(bad), "{bad:?}");
        }
        assert!(name_ok("3f2a.db"));
        let dir = std::env::temp_dir().join(format!("cognet-sitefiles-{}", std::process::id()));
        let f = Folder(dir.clone());
        f.replace("a.db", b"hello").unwrap();
        f.append_at("a.db", 4, b"!").unwrap();
        assert_eq!(f.read("a.db").unwrap(), b"hell!");
        assert_eq!(f.list(), vec![("a.db".to_string(), 5)]);
        assert!(f.replace("../a.db", b"x").is_err());
        assert!(f.read("../a.db").is_none());
        f.remove("a.db");
        assert!(f.list().is_empty());
        f.remove_all();
        assert!(!dir.exists());
    }
}
