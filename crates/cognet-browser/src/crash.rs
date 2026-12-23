//! Crash safety: a bug in the engine on one page must not close the browser.
//!
//! Every stage that runs on page content (parsing, styling, layout, painting,
//! image decoding, input handling) is run under [`guard`] by its caller. A
//! panic there is caught, the panic message is kept, a short report is
//! written to the profile's `crash-reports` folder (never in private mode),
//! and the caller shows [`crash_page`] in place of the page. Other tabs and
//! the rest of the window keep working.
//!
//! Stack overflows and out-of-memory aborts can't be caught this way; the
//! engine keeps its recursion shallow and its inputs bounded instead.

use crate::{page_from_html, NavError, Page};
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use url::Url;

/// Where crash reports go (set once by the window; headless runs and private
/// windows leave it unset and keep nothing on disk).
static REPORT_DIR: OnceLock<PathBuf> = OnceLock::new();
/// The last panic's message and location, filled in by the panic hook.
static LAST_PANIC: Mutex<Option<String>> = Mutex::new(None);
static HOOK: OnceLock<()> = OnceLock::new();

/// Install the panic hook (idempotent). It records each panic's message and
/// location for [`guard`] and still prints the usual message to stderr.
pub fn install_hook() {
    HOOK.get_or_init(|| {
        let previous = panic::take_hook();
        panic::set_hook(Box::new(move |info| {
            let msg = if let Some(s) = info.payload().downcast_ref::<&str>() {
                (*s).to_string()
            } else if let Some(s) = info.payload().downcast_ref::<String>() {
                s.clone()
            } else {
                "unknown panic".to_string()
            };
            let at = info
                .location()
                .map(|l| format!(" at {}:{}", l.file(), l.line()))
                .unwrap_or_default();
            if let Ok(mut last) = LAST_PANIC.lock() {
                *last = Some(format!("{msg}{at}"));
            }
            previous(info);
        }));
    });
}

/// Folder in the profile that holds the reports.
pub const REPORTS_DIR: &str = "crash-reports";

/// Save crash reports under `profile_dir/crash-reports`.
pub fn set_report_dir(profile_dir: &Path) {
    let _ = REPORT_DIR.set(profile_dir.join(REPORTS_DIR));
}

/// What went wrong, for the crash page and the report.
#[derive(Clone, Debug, PartialEq)]
pub struct Crash {
    /// The stage that was running, e.g. "laying out the page".
    pub stage: String,
    /// The panic message and source location.
    pub detail: String,
    /// The report file, when one was written.
    pub report: Option<PathBuf>,
}

/// Run `f`, turning a panic into a [`Crash`].
pub fn guard<T>(stage: &str, url: Option<&Url>, f: impl FnOnce() -> T) -> Result<T, Crash> {
    install_hook();
    match panic::catch_unwind(AssertUnwindSafe(f)) {
        Ok(v) => Ok(v),
        Err(payload) => {
            let detail = LAST_PANIC
                .lock()
                .ok()
                .and_then(|mut l| l.take())
                .or_else(|| payload.downcast_ref::<&str>().map(|s| s.to_string()))
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "unknown panic".into());
            let report = write_report(stage, url, &detail);
            Err(Crash {
                stage: stage.to_string(),
                detail,
                report,
            })
        }
    }
}

fn write_report(stage: &str, url: Option<&Url>, detail: &str) -> Option<PathBuf> {
    let dir = REPORT_DIR.get()?;
    std::fs::create_dir_all(dir).ok()?;
    let now = crate::profile::now();
    let mut path = dir.join(format!("crash-{now}.txt"));
    let mut n = 1;
    while path.exists() {
        path = dir.join(format!("crash-{now}-{n}.txt"));
        n += 1;
    }
    // Only the page's address, never its content, form data or cookies.
    let text = format!(
        "Cognet {version} crash report\nos: {os} {arch}\ntime (unix): {now}\nstage: {stage}\naddress: {addr}\npanic: {detail}\n",
        version = env!("CARGO_PKG_VERSION"),
        os = std::env::consts::OS,
        arch = std::env::consts::ARCH,
        addr = url.map(redact).unwrap_or_else(|| "-".into()),
    );
    std::fs::write(&path, text).ok()?;
    prune(dir, 50);
    Some(path)
}

/// The address without its query and fragment, which can hold search terms
/// or tokens.
fn redact(u: &Url) -> String {
    let mut u = u.clone();
    u.set_query(None);
    u.set_fragment(None);
    let _ = u.set_password(None);
    let _ = u.set_username("");
    u.to_string()
}

/// Keep at most `keep` reports, newest first.
fn prune(dir: &Path, keep: usize) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = rd
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("crash-"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    if files.len() <= keep {
        return;
    }
    files.sort();
    for (_, p) in files.iter().take(files.len() - keep) {
        let _ = std::fs::remove_file(p);
    }
}

/// The page shown in place of one that crashed the engine.
pub fn crash_page(url: &Url, crash: &Crash) -> Page {
    let err = NavError::EngineCrash(match &crash.report {
        Some(p) => format!(
            "Cognet hit a bug while {} and stopped this page so the rest of the browser keeps working. A report (the address and the error, nothing from the page) was saved to {}.",
            crash.stage,
            p.display()
        ),
        None => format!(
            "Cognet hit a bug while {} and stopped this page so the rest of the browser keeps working.",
            crash.stage
        ),
    });
    // The error page is built from fixed, simple HTML; if even that fails,
    // fall back to an empty document rather than crashing again.
    match panic::catch_unwind(AssertUnwindSafe(|| crate::error_page(url, &err))) {
        Ok(mut p) => {
            p.sheet_log.push(format!("Engine error: {}", crash.detail));
            p
        }
        Err(_) => {
            let mut p = page_from_html(url, "<!DOCTYPE html><title>Page stopped</title>", None);
            p.error = Some(err);
            p
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panic_becomes_a_crash_with_its_message() {
        let r: Result<(), Crash> = guard("testing", None, || panic!("boom {}", 7));
        let c = r.unwrap_err();
        assert_eq!(c.stage, "testing");
        assert!(c.detail.contains("boom 7"), "{}", c.detail);
        assert!(c.detail.contains("crash.rs"), "{}", c.detail);
    }

    #[test]
    fn no_panic_passes_the_value_through() {
        assert_eq!(guard("testing", None, || 41 + 1), Ok(42));
    }

    #[test]
    fn crash_page_is_an_error_page_that_explains() {
        let url = Url::parse("https://example.com/a?q=secret#x").unwrap();
        let c = Crash {
            stage: "laying out the page".into(),
            detail: "index out of bounds".into(),
            report: None,
        };
        let p = crash_page(&url, &c);
        assert!(matches!(p.error, Some(NavError::EngineCrash(_))));
        assert!(p.title.contains("stopped"), "{}", p.title);
        assert_eq!(
            redact(&url),
            "https://example.com/a",
            "reports drop query and fragment"
        );
    }
}
