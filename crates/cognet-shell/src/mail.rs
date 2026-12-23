//! What goes on beside the window: WebSockets and workers run on threads of
//! their own and leave word here; the window reads it when it has time.

use cognet_script::Datum;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

/// Word for a page's scripts.
#[derive(Debug)]
pub struct Letter {
    /// The page, by its generation.
    pub page: u64,
    /// The number and what [`cognet_script::PageScript::news`] is told.
    pub id: u64,
    pub kind: &'static str,
    pub values: Vec<Datum>,
}

type Wake = Box<dyn Fn() + Send + Sync>;

#[derive(Default)]
pub struct Mailbox {
    letters: Mutex<VecDeque<Letter>>,
    came: Condvar,
    /// Tells the window that there is something, if there is a window.
    wake: OnceLock<Wake>,
    /// How many threads are at work that will leave word soon.
    busy: AtomicUsize,
}

impl Mailbox {
    fn lock(&self) -> MutexGuard<'_, VecDeque<Letter>> {
        self.letters.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn set_wake(&self, f: Wake) {
        let _ = self.wake.set(f);
    }

    pub fn put(&self, l: Letter) {
        let first = {
            let mut all = self.lock();
            all.push_back(l);
            all.len() == 1
        };
        self.came.notify_all();
        if let Some(f) = self.wake.get().filter(|_| first) {
            f();
        }
    }

    pub fn take(&self) -> VecDeque<Letter> {
        std::mem::take(&mut *self.lock())
    }

    pub fn is_empty(&self) -> bool {
        self.lock().is_empty()
    }

    /// Whether something will be left here before long.
    pub fn is_expected(&self) -> bool {
        self.busy.load(Ordering::Acquire) > 0
    }

    /// Wait until there is something, or for so long, or until somebody at
    /// work is done. Whether there is something.
    pub fn wait(&self, most: Duration) -> bool {
        let all = self.lock();
        if !all.is_empty() {
            return true;
        }
        let r = self.came.wait_timeout(all, most);
        !r.unwrap_or_else(|e| e.into_inner()).0.is_empty()
    }

    /// Something is at work until the answer is dropped.
    pub fn work(self: &Arc<Self>) -> Work {
        self.busy.fetch_add(1, Ordering::AcqRel);
        Work(self.clone())
    }
}

pub struct Work(Arc<Mailbox>);

impl Drop for Work {
    fn drop(&mut self) {
        // Not between somebody's look and their going to sleep.
        let _look = self.0.lock();
        self.0.busy.fetch_sub(1, Ordering::AcqRel);
        self.0.came.notify_all();
    }
}
