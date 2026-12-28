//! Memory that was used for a while and is free again goes back to the system.
//!
//! Loading a page takes much more memory than the page has in the end. The
//! system's allocator keeps what was given back to it, for the next time,
//! and with a page at rest there is none.

use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How long nothing must have come before it is worth it.
const QUIET: Duration = Duration::from_secs(2);

/// When something was last loaded, if that hasn't been tidied up after yet.
static LAST: Mutex<Option<Instant>> = Mutex::new(None);

/// Something was loaded: tidy up once no more comes. A thread of its own
/// does it, so nobody has to wake up for it.
pub fn soon() {
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    let waits = last.replace(Instant::now()).is_some();
    drop(last);
    if waits {
        return;
    }
    let wait = || loop {
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        let left = last.map_or(QUIET, |l| QUIET.saturating_sub(l.elapsed()));
        if left.is_zero() {
            *last = None;
            drop(last);
            return give_back();
        }
        drop(last);
        std::thread::sleep(left);
    };
    let thread = std::thread::Builder::new().name("tidy".into());
    let _ = thread.stack_size(128 << 10).spawn(wait);
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn give_back() {
    // SAFETY: takes a number; it may be called at any time.
    unsafe { libc::malloc_trim(0) };
}

#[cfg(target_os = "macos")]
fn give_back() {
    extern "C" {
        fn malloc_zone_pressure_relief(zone: *mut std::ffi::c_void, goal: usize) -> usize;
    }
    // SAFETY: no zone means all of them, and no goal as much as there is.
    unsafe { malloc_zone_pressure_relief(std::ptr::null_mut(), 0) };
}

#[cfg(not(any(all(target_os = "linux", target_env = "gnu"), target_os = "macos")))]
fn give_back() {}

/// How much memory the computer has.
#[cfg(unix)]
pub fn whole_memory() -> Option<usize> {
    // SAFETY: takes a number and gives one back.
    let of = |name| usize::try_from(unsafe { libc::sysconf(name) }).ok();
    of(libc::_SC_PHYS_PAGES)?.checked_mul(of(libc::_SC_PAGESIZE)?)
}

#[cfg(not(unix))]
pub fn whole_memory() -> Option<usize> {
    None
}
