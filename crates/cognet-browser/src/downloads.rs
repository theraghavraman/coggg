//! Downloads (Cognet 2.0 beta).
//!
//! A page load whose response isn't something Cognet displays (a zip, a PDF,
//! an installer) or that the server marks `Content-Disposition: attachment`
//! is streamed straight to the downloads folder instead of being read into
//! memory. The file is written as `NAME.part` and renamed when complete, so
//! a broken download never leaves a file that looks finished. Names come
//! from the server or the address, are stripped of folders and characters
//! the file system can't take, and never overwrite an existing file
//! (`report (1).pdf`). Cognet never opens or runs a downloaded file.

use crate::net::NavError;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use url::Url;

/// Largest download accepted (4 GiB).
pub const MAX_DOWNLOAD_BYTES: u64 = 4 * 1024 * 1024 * 1024;
/// File in the profile folder listing finished downloads.
pub const DOWNLOADS_FILE: &str = "downloads.txt";

/// A download that is still arriving (2.2).
#[derive(Clone, Debug)]
pub struct Active {
    pub id: u64,
    pub file_name: String,
    /// The size the server announced.
    pub total: Option<u64>,
    done: Arc<AtomicU64>,
    cancel: Arc<AtomicBool>,
}

impl Active {
    pub fn new(id: u64, file_name: &str, total: Option<u64>) -> Active {
        Active {
            id,
            file_name: file_name.to_string(),
            total,
            done: Arc::default(),
            cancel: Arc::default(),
        }
    }

    pub fn bytes(&self) -> u64 {
        self.done.load(Ordering::Relaxed)
    }

    /// Stop it; the unfinished file is removed.
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    /// "report.pdf: 3.1 MB of 12.0 MB".
    pub fn label(&self) -> String {
        let got = format_size(self.bytes());
        match self.total.filter(|t| *t >= self.bytes()) {
            Some(t) => format!("{}: {got} of {}", self.file_name, format_size(t)),
            None => format!("{}: {got}", self.file_name),
        }
    }
}

/// A finished download.
#[derive(Clone, Debug, PartialEq)]
pub struct DownloadInfo {
    pub url: String,
    pub path: PathBuf,
    pub file_name: String,
    pub bytes: u64,
    pub content_type: String,
    pub time: u64,
}

impl DownloadInfo {
    fn to_line(&self) -> String {
        format!(
            "{}\t{}\t{}\t{}\t{}\n",
            self.time,
            self.bytes,
            clean_field(&self.content_type),
            clean_field(&self.url),
            clean_field(&self.path.to_string_lossy())
        )
    }

    fn from_line(line: &str) -> Option<DownloadInfo> {
        let mut p = line.splitn(5, '\t');
        let time = p.next()?.parse().ok()?;
        let bytes = p.next()?.parse().ok()?;
        let content_type = p.next()?.to_string();
        let url = p.next()?.to_string();
        let path = PathBuf::from(p.next()?.trim_end());
        let file_name = path.file_name()?.to_string_lossy().into_owned();
        Some(DownloadInfo {
            url,
            path,
            file_name,
            bytes,
            content_type,
            time,
        })
    }
}

fn clean_field(s: &str) -> String {
    s.replace(['\t', '\n', '\r'], " ")
}

/// Read the downloads list from a profile folder (newest last).
pub fn load_list(profile_dir: &Path) -> Vec<DownloadInfo> {
    std::fs::read_to_string(profile_dir.join(DOWNLOADS_FILE))
        .map(|t| t.lines().filter_map(DownloadInfo::from_line).collect())
        .unwrap_or_default()
}

/// Append one entry to the profile's downloads list.
pub fn append_to_list(profile_dir: &Path, d: &DownloadInfo) {
    if let Ok(mut f) = crate::profile::append_private(&profile_dir.join(DOWNLOADS_FILE)) {
        let _ = f.write_all(d.to_line().as_bytes());
    }
}

/// The user's downloads folder: `COGNET_DOWNLOAD_DIR`, else `Downloads` in
/// the home folder (`%USERPROFILE%\Downloads` on Windows).
pub fn default_dir() -> Option<PathBuf> {
    let env = |k: &str| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    if let Some(d) = env("COGNET_DOWNLOAD_DIR") {
        return Some(d);
    }
    let home = if cfg!(windows) {
        env("USERPROFILE")
    } else {
        env("HOME")
    };
    home.map(|h| h.join("Downloads"))
}

/// Whether a navigation response should be saved instead of shown.
pub fn is_download(content_type: &str, disposition: Option<&str>) -> bool {
    if disposition.is_some_and(|d| {
        d.trim_start()
            .split(';')
            .next()
            .is_some_and(|t| t.trim().eq_ignore_ascii_case("attachment"))
    }) {
        return true;
    }
    let ct = content_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    !(ct.is_empty()
        || ct == "text/html"
        || ct == "application/xhtml+xml"
        || ct.starts_with("text/")
        || ct.starts_with("image/")
        || ct == "application/json"
        || ct == "application/xml")
}

/// The file name a response should be saved under.
pub fn file_name_for(url: &Url, disposition: Option<&str>, content_type: &str) -> String {
    let from_header = disposition.and_then(disposition_file_name);
    let from_url = url
        .path_segments()
        .and_then(|mut s| s.next_back().map(str::to_string))
        .map(|s| percent_decode_str(&s))
        .filter(|s| !s.trim().is_empty());
    let raw = from_header
        .or(from_url)
        .unwrap_or_else(|| "download".into());
    let mut name = sanitize(&raw);
    if !name.contains('.') {
        if let Some(ext) = extension_for(content_type) {
            name.push('.');
            name.push_str(ext);
        }
    }
    name
}

/// `filename*=UTF-8''…` (RFC 6266/5987) wins over `filename=`.
fn disposition_file_name(d: &str) -> Option<String> {
    let mut plain = None;
    let mut extended = None;
    for part in d.split(';').skip(1) {
        let Some((k, v)) = part.split_once('=') else {
            continue;
        };
        let k = k.trim().to_ascii_lowercase();
        let v = v.trim();
        if k == "filename*" {
            // charset'lang'percent-encoded
            let mut it = v.splitn(3, '\'');
            let charset = it.next().unwrap_or("");
            let _lang = it.next();
            if let Some(enc) = it.next() {
                if charset.eq_ignore_ascii_case("utf-8") {
                    extended = Some(percent_decode_str(enc));
                }
            }
        } else if k == "filename" {
            plain = Some(v.trim_matches('"').to_string());
        }
    }
    extended.or(plain).filter(|s| !s.trim().is_empty())
}

fn percent_decode_str(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Some(v) = std::str::from_utf8(&b[i + 1..i + 3])
                .ok()
                .and_then(|h| u8::from_str_radix(h, 16).ok())
            {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A safe file name: no folders, no characters Windows, macOS or Linux
/// reject, no leading dots (hidden files), no reserved Windows names, at
/// most 120 characters.
pub fn sanitize(raw: &str) -> String {
    // Only the last path component counts, whichever separator was used.
    let last = raw.rsplit(['/', '\\']).next().unwrap_or(raw);
    let mut s: String = last
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    s = s
        .trim()
        .trim_start_matches('.')
        .trim_end_matches(['.', ' '])
        .to_string();
    if s.is_empty() {
        s = "download".into();
    }
    let stem = s.split('.').next().unwrap_or("").to_ascii_uppercase();
    const RESERVED: [&str; 22] = [
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
        "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    if RESERVED.contains(&stem.as_str()) {
        s = format!("_{s}");
    }
    if s.chars().count() > 120 {
        let (stem, ext) = match s.rfind('.') {
            Some(i) if s.len() - i <= 10 => (s[..i].to_string(), s[i..].to_string()),
            _ => (s.clone(), String::new()),
        };
        let keep = 120 - ext.chars().count();
        s = stem.chars().take(keep).collect::<String>() + &ext;
    }
    s
}

fn extension_for(content_type: &str) -> Option<&'static str> {
    let ct = content_type.split(';').next()?.trim().to_ascii_lowercase();
    Some(match ct.as_str() {
        "application/pdf" => "pdf",
        "application/zip" => "zip",
        "application/gzip" | "application/x-gzip" => "gz",
        "application/x-tar" => "tar",
        "application/epub+zip" => "epub",
        "application/msword" => "doc",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document" => "docx",
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" => "xlsx",
        "application/vnd.openxmlformats-officedocument.presentationml.presentation" => "pptx",
        "audio/mpeg" => "mp3",
        "video/mp4" => "mp4",
        "application/x-apple-diskimage" => "dmg",
        _ => return None,
    })
}

/// A path in `dir` for `name` that doesn't exist yet: `name`, then
/// `stem (1).ext`, `stem (2).ext`, …
pub fn unique_path(dir: &Path, name: &str) -> PathBuf {
    let first = dir.join(name);
    if !first.exists() && !part_path(&first).exists() {
        return first;
    }
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    for n in 1.. {
        let p = dir.join(format!("{stem} ({n}){ext}"));
        if !p.exists() && !part_path(&p).exists() {
            return p;
        }
    }
    unreachable!()
}

fn part_path(p: &Path) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(".part");
    PathBuf::from(s)
}

/// Stream `body` into the downloads folder.
pub fn save(
    body: &mut dyn Read,
    dir: &Path,
    url: &Url,
    name: &str,
    content_type: &str,
    time: u64,
) -> Result<DownloadInfo, NavError> {
    let quiet = Active::new(0, name, None);
    save_with(body, dir, url, name, content_type, time, &quiet)
}

/// Like [`save`], reporting to `active` and stopping when it is cancelled.
pub fn save_with(
    body: &mut dyn Read,
    dir: &Path,
    url: &Url,
    name: &str,
    content_type: &str,
    time: u64,
    active: &Active,
) -> Result<DownloadInfo, NavError> {
    std::fs::create_dir_all(dir).map_err(|e| {
        NavError::Other(format!(
            "Could not create the downloads folder {}: {e}",
            dir.display()
        ))
    })?;
    let path = unique_path(dir, name);
    let part = part_path(&path);
    let mut file = std::fs::File::create(&part)
        .map_err(|e| NavError::Other(format!("Could not save to {}: {e}", dir.display())))?;
    let mut buf = vec![0u8; 64 * 1024];
    let mut total: u64 = 0;
    let result = loop {
        if active.cancel.load(Ordering::Relaxed) {
            break Err(NavError::Other("The download was stopped.".into()));
        }
        match body.read(&mut buf) {
            Ok(0) => break Ok(()),
            Ok(n) => {
                total += n as u64;
                active.done.store(total, Ordering::Relaxed);
                if total > MAX_DOWNLOAD_BYTES {
                    break Err(NavError::Other(
                        "The file is larger than 4 GB, Cognet's download limit.".into(),
                    ));
                }
                if let Err(e) = file.write_all(&buf[..n]) {
                    break Err(NavError::Other(format!("Could not write the file: {e}")));
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => {
                break Err(NavError::Connection(format!(
                    "The connection broke during the download: {e}"
                )))
            }
        }
    };
    drop(file);
    if let Err(e) = result {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    std::fs::rename(&part, &path)
        .map_err(|e| NavError::Other(format!("Could not finish the file: {e}")))?;
    mark_from_the_web(&path, url, time);
    Ok(DownloadInfo {
        url: url.to_string(),
        file_name: path
            .file_name()
            .map(|f| f.to_string_lossy().into_owned())
            .unwrap_or_default(),
        path,
        bytes: total,
        content_type: content_type.to_string(),
        time,
    })
}

/// Tell the system the file came from the internet, as other browsers do, so
/// Gatekeeper (macOS) and SmartScreen (Windows) check it before it is
/// opened (2.2). Failing to is not an error: some disks can't store it.
#[allow(unused_variables)]
fn mark_from_the_web(path: &Path, url: &Url, time: u64) {
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("/usr/bin/xattr")
            .args(["-w", "com.apple.quarantine"])
            .arg(format!("0081;{time:x};Cognet;"))
            .arg(path)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
    }
    #[cfg(windows)]
    {
        let mut stream = path.as_os_str().to_owned();
        stream.push(":Zone.Identifier");
        let _ = std::fs::write(
            stream,
            format!(
                "[ZoneTransfer]\r\nZoneId=3\r\nHostUrl={}\r\n",
                crate::redact(url)
            ),
        );
    }
}

/// Show a folder in the system's file manager.
pub fn open_folder(dir: &Path) -> bool {
    let program = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(windows) {
        "explorer"
    } else {
        "xdg-open"
    };
    dir.is_dir()
        && std::process::Command::new(program)
            .arg(dir)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .is_ok()
}

/// Human-readable size.
pub fn format_size(bytes: u64) -> String {
    const K: f64 = 1024.0;
    let b = bytes as f64;
    if b < K {
        format!("{bytes} bytes")
    } else if b < K * K {
        format!("{:.1} KB", b / K)
    } else if b < K * K * K {
        format!("{:.1} MB", b / K / K)
    } else {
        format!("{:.2} GB", b / K / K / K)
    }
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The page shown after a download started from an address typed into an
/// empty tab (a link on a page keeps the page and reports in the status bar).
pub fn finished_page_html(d: &DownloadInfo) -> String {
    let folder = d
        .path
        .parent()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    format!(
        r#"<!DOCTYPE html><html><head><title>Downloaded {name}</title><style>
body {{ margin: 0; background-color: #f8fafc; color: #1e293b; }}
.box {{ max-width: 620px; margin: 64px auto; padding: 24px 32px; background-color: #ffffff; border: 1px solid #e2e8f0; border-top: 4px solid #16a34a; }}
h1 {{ font-size: 24px; margin: 0 0 12px 0; }}
.mono {{ font-family: monospace; color: #475569; background-color: #f1f5f9; padding: 6px 8px; }}
.hint {{ color: #64748b; font-size: 14px; }}
</style></head><body><div class="box">
<h1>Downloaded {name}</h1>
<p>{size} saved to</p>
<p class="mono">{folder}</p>
<p class="hint">Cognet never opens or runs downloaded files. Open it from that folder if you trust where it came from. All downloads: <a href="cognet://downloads">cognet://downloads</a></p>
</div></body></html>"#,
        name = escape(&d.file_name),
        size = format_size(d.bytes),
        folder = escape(&folder),
    )
}

/// `cognet://downloads`: downloads under way, then finished ones, newest
/// first.
pub fn list_page_html(list: &[DownloadInfo], active: &[Active]) -> String {
    let mut body = String::new();
    if !active.is_empty() {
        body.push_str("<section class=\"card\"><h2>Arriving now</h2>");
        for a in active {
            body.push_str(&format!("<p>{}</p>", escape(&a.label())));
        }
        body.push_str("<p class=\"hint\">Reload to update.</p></section>");
    }
    if list.is_empty() {
        if active.is_empty() {
            body.push_str("<p class=\"empty\">Nothing downloaded yet.</p>");
        }
    } else {
        body.push_str("<form method=\"post\" action=\"cognet://downloads\" class=\"tools\"><button name=\"action\" value=\"folder\" id=\"folder\">Open the downloads folder</button> <button name=\"action\" value=\"clear\" id=\"clear\">Clear this list</button></form>");
        body.push_str("<table class=\"list\"><tr><th>File</th><th>Size</th><th>From</th></tr>");
        for d in list.iter().rev() {
            let from = Url::parse(&d.url)
                .ok()
                .and_then(|u| u.host_str().map(str::to_string))
                .unwrap_or_default();
            let gone = if d.path.exists() {
                ""
            } else {
                " <span class=\"hint\">(moved or deleted)</span>"
            };
            body.push_str(&format!(
                "<tr><td>{}{gone}</td><td>{}</td><td class=\"url\">{}</td></tr>",
                escape(&d.file_name),
                format_size(d.bytes),
                escape(&from),
            ));
        }
        body.push_str("</table>");
    }
    body.push_str("<p class=\"hint\">Cognet never opens or runs downloaded files. Open one from the folder if you trust where it came from. Clearing the list keeps the files.</p>");
    crate::profile::page("Downloads", &body)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    #[test]
    fn what_counts_as_a_download() {
        assert!(is_download("application/zip", None));
        assert!(is_download("application/pdf", None));
        assert!(is_download("application/octet-stream", None));
        assert!(!is_download("text/html; charset=utf-8", None));
        assert!(!is_download("text/plain", None));
        assert!(!is_download("image/png", None));
        assert!(is_download(
            "text/plain",
            Some("attachment; filename=a.txt")
        ));
        assert!(!is_download("text/html", Some("inline")));
    }

    #[test]
    fn names_come_from_the_header_then_the_address() {
        assert_eq!(
            file_name_for(
                &u("https://x.org/dl?id=4"),
                Some("attachment; filename=\"report 2026.pdf\""),
                "application/pdf"
            ),
            "report 2026.pdf"
        );
        assert_eq!(
            file_name_for(
                &u("https://x.org/dl"),
                Some(
                    "attachment; filename=\"fallback.txt\"; filename*=UTF-8''r%C3%A9sum%C3%A9.pdf"
                ),
                ""
            ),
            "résumé.pdf"
        );
        assert_eq!(
            file_name_for(
                &u("https://x.org/files/My%20App.zip"),
                None,
                "application/zip"
            ),
            "My App.zip"
        );
        assert_eq!(
            file_name_for(&u("https://x.org/get"), None, "application/pdf"),
            "get.pdf"
        );
        assert_eq!(file_name_for(&u("https://x.org/"), None, ""), "download");
    }

    #[test]
    fn names_cannot_escape_the_folder_or_hide() {
        assert_eq!(sanitize("../../etc/passwd"), "passwd");
        assert_eq!(sanitize("..\\..\\Windows\\evil.exe"), "evil.exe");
        assert_eq!(sanitize(".bashrc"), "bashrc");
        assert_eq!(sanitize("a<b>:c?.txt"), "a_b__c_.txt");
        assert_eq!(sanitize("CON.txt"), "_CON.txt");
        assert_eq!(sanitize("   "), "download");
        assert_eq!(sanitize("name.  "), "name");
        let long = "x".repeat(300) + ".pdf";
        let s = sanitize(&long);
        assert_eq!(s.chars().count(), 120);
        assert!(s.ends_with(".pdf"));
    }

    #[test]
    fn saving_never_overwrites_and_lists_round_trip() {
        let dir = std::env::temp_dir().join(format!("cognet-dl-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let url = u("https://x.org/a.bin");
        let a = save(
            &mut &b"hello"[..],
            &dir,
            &url,
            "a.bin",
            "application/octet-stream",
            1,
        )
        .unwrap();
        let b = save(
            &mut &b"world!"[..],
            &dir,
            &url,
            "a.bin",
            "application/octet-stream",
            2,
        )
        .unwrap();
        assert_eq!(a.file_name, "a.bin");
        assert_eq!(b.file_name, "a (1).bin");
        assert_eq!(std::fs::read(&a.path).unwrap(), b"hello");
        assert_eq!(b.bytes, 6);
        assert!(!dir.join("a.bin.part").exists());
        append_to_list(&dir, &a);
        append_to_list(&dir, &b);
        let list = load_list(&dir);
        assert_eq!(list, vec![a, b]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_cancelled_download_stops_and_leaves_no_file() {
        let dir = std::env::temp_dir().join(format!("cognet-dl-cancel-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let a = Active::new(1, "big.zip", Some(2048));
        assert_eq!(a.label(), "big.zip: 0 bytes of 2.0 KB");
        a.cancel();
        let r = save_with(
            &mut std::io::repeat(7),
            &dir,
            &u("https://x.org/big.zip"),
            "big.zip",
            "",
            1,
            &a,
        );
        assert!(r.is_err());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_broken_download_leaves_no_file() {
        struct Broken(u8);
        impl Read for Broken {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                if self.0 == 0 {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::ConnectionReset,
                        "reset",
                    ));
                }
                self.0 -= 1;
                buf[0] = b'x';
                Ok(1)
            }
        }
        let dir = std::env::temp_dir().join(format!("cognet-dl-broken-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let r = save(&mut Broken(3), &dir, &u("https://x.org/f"), "f.zip", "", 1);
        assert!(r.is_err());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
