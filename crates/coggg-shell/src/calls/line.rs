//! The way to the connections and to the microphone. In a room it leads
//! through the window, which starts what is needed and decides what the room
//! may have; without rooms it is here.

use super::MicNews;
use crate::media::line::Projector;
use coggg_browser::calls::{Call, CallNews, CallOrder};
use coggg_browser::wire::{from_bytes, to_bytes};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The ways out of a room.
pub struct Ways {
    /// An order for the call with this number; none ends it.
    pub call: Box<dyn Fn(u64, Vec<u8>) + Send + Sync>,
    pub microphone: Box<dyn Fn(bool) + Send + Sync>,
}

static WAYS: OnceLock<Ways> = OnceLock::new();
type Listener = Arc<dyn Fn(CallNews) + Send + Sync>;
static LISTENERS: Mutex<Option<HashMap<u64, Listener>>> = Mutex::new(None);

pub fn go_through(w: Ways) {
    let _ = WAYS.set(w);
}

/// A connection of a page's.
pub struct Line {
    id: u64,
    here: Option<Call>,
}

impl Line {
    pub fn new(tell: Listener) -> Option<Line> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let mut here = None;
        if WAYS.get().is_some() {
            lock(&LISTENERS)
                .get_or_insert_with(Default::default)
                .insert(id, tell);
        } else {
            here = Some(Call::new(tell)?);
        }
        Some(Line { id, here })
    }

    pub fn order(&self, o: CallOrder) {
        match (&self.here, WAYS.get()) {
            (Some(c), _) => c.order(o),
            (None, Some(w)) => (w.call)(self.id, to_bytes(&o)),
            _ => {}
        }
    }
}

impl Drop for Line {
    fn drop(&mut self) {
        if let (None, Some(w)) = (&self.here, WAYS.get()) {
            if let Some(l) = lock(&LISTENERS).as_mut() {
                l.remove(&self.id);
            }
            (w.call)(self.id, Vec::new());
        }
    }
}

/// In a room: something came for a call.
pub fn heard(id: u64, bytes: &[u8]) {
    let f = lock(&LISTENERS).as_ref().and_then(|l| l.get(&id).cloned());
    if let (Some(f), Ok(n)) = (f, from_bytes(bytes)) {
        f(n);
    }
}

static PROGRAM: OnceLock<PathBuf> = OnceLock::new();

/// Start this program for the microphone, instead of this one itself (tests).
pub fn program(exe: PathBuf) {
    let _ = PROGRAM.set(exe);
}

/// Start to listen, or stop. The user has said yes: in a room the window
/// knows that better, and doesn't start it otherwise.
pub fn microphone(on: bool) {
    static HERE: OnceLock<Projector> = OnceLock::new();
    if let Some(w) = WAYS.get() {
        return (w.microphone)(on);
    }
    let p = HERE.get_or_init(|| {
        let exe = PROGRAM.get().cloned();
        let exe = exe.unwrap_or_else(crate::room::host::Rooms::default_exe);
        Projector::of_microphone(exe, false, Arc::new(|b| microphone_heard(&b)))
    });
    p.order(if on { b"on" } else { b"" });
    if !on {
        super::voices::microphone_news(MicNews::Gone {});
    }
}

/// Something came from `coggg --microphone`.
pub fn microphone_heard(bytes: &[u8]) {
    if let Ok(n) = from_bytes::<MicNews>(bytes) {
        super::voices::microphone_news(n);
    }
}
