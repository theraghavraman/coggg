//! What goes on beside the window: WebSockets and workers run on threads of
//! their own and leave word here; the window reads it when it has time. Each
//! worker has a box of its own.

use cognet_browser::scriptnet::ScriptPart;
use cognet_script::Datum;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

/// Word for the scripts of a page or a worker.
#[derive(Debug)]
pub struct Letter {
    /// The page, by its generation; 0 in a worker's box.
    pub page: u64,
    /// The number of what it is about.
    pub id: u64,
    pub what: What,
}

#[derive(Debug)]
pub enum What {
    /// For [`cognet_script::PageScript::news`].
    News(&'static str, Vec<Datum>),
    /// Of an answer to a worker's request.
    Fetch(ScriptPart),
    /// Something was drawn on a canvas that the page lent out.
    Painted,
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

    pub fn take_one(&self) -> Option<Letter> {
        self.lock().pop_front()
    }

    pub fn is_empty(&self) -> bool {
        self.lock().is_empty()
    }

    /// Whether something will be left here before long.
    pub fn is_expected(&self) -> bool {
        self.busy.load(Ordering::Acquire) > 0
    }

    /// Wait until there is something, or for so long, or until somebody at
    /// work is done, or [`Mailbox::nudge`]. Whether there is something.
    pub fn wait(&self, most: Duration) -> bool {
        let all = self.lock();
        if !all.is_empty() {
            return true;
        }
        let r = self.came.wait_timeout(all, most);
        !r.unwrap_or_else(|e| e.into_inner()).0.is_empty()
    }

    /// Let whoever waits look again.
    pub fn nudge(&self) {
        // Not between somebody's look and their going to sleep.
        let _look = self.lock();
        self.came.notify_all();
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
        self.0.busy.fetch_sub(1, Ordering::AcqRel);
        self.0.nudge();
    }
}

/// Where word for some scripts goes.
#[derive(Clone)]
pub struct Address {
    pub mail: Arc<Mailbox>,
    pub page: u64,
}

impl Address {
    pub fn tell(&self, id: u64, kind: &'static str, values: Vec<Datum>) {
        self.send(id, What::News(kind, values));
    }

    pub fn send(&self, id: u64, what: What) {
        self.mail.put(Letter {
            page: self.page,
            id,
            what,
        });
    }

    fn is(&self, other: &Address) -> bool {
        self.page == other.page && Arc::ptr_eq(&self.mail, &other.mail)
    }
}

/// Ports that scripts of different threads hold, and the channels of sites.
#[derive(Default)]
pub struct Office {
    ports: Vec<Port>,
    channels: Vec<Channel>,
}

struct Port {
    number: u64,
    /// The other end.
    other: u64,
    /// Who holds it; nobody while it is on its way.
    home: Option<Address>,
    waiting: Vec<Vec<Datum>>,
}

struct Channel {
    site: String,
    name: String,
    home: Address,
    id: u64,
}

/// The only one.
pub fn office() -> MutexGuard<'static, Office> {
    static ONE: Mutex<Office> = Mutex::new(Office {
        ports: Vec::new(),
        channels: Vec::new(),
    });
    ONE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Most ports and channels there are at once, and most words for nobody.
const MOST: usize = 100_000;

impl Office {
    fn port(&mut self, number: u64) -> Option<&mut Port> {
        self.ports.iter_mut().find(|p| p.number == number)
    }

    /// Two ends, the first one held by `home`.
    pub fn pair(&mut self, home: &Address, here: u64, there: u64) {
        if self.ports.len() < MOST {
            for (number, other, home) in [(here, there, Some(home.clone())), (there, here, None)] {
                self.ports.push(Port {
                    number,
                    other,
                    home,
                    waiting: Vec::new(),
                });
            }
        }
    }

    pub fn claim(&mut self, home: &Address, number: u64) {
        if let Some(p) = self.port(number) {
            p.home = Some(home.clone());
            for values in std::mem::take(&mut p.waiting) {
                home.tell(number, "message", values);
            }
        }
    }

    pub fn release(&mut self, number: u64) {
        if let Some(p) = self.port(number) {
            p.home = None;
        }
    }

    /// For whoever holds this port.
    pub fn put(&mut self, number: u64, values: Vec<Datum>) {
        if let Some(p) = self.port(number) {
            match &p.home {
                Some(h) => h.tell(number, "message", values),
                None if p.waiting.len() < MOST => p.waiting.push(values),
                None => {}
            }
        }
    }

    /// Said at this port, so for the other end.
    pub fn post(&mut self, number: u64, values: Vec<Datum>) {
        if let Some(other) = self.port(number).map(|p| p.other) {
            self.put(other, values);
        }
    }

    pub fn close(&mut self, number: u64) {
        self.ports.retain(|p| p.number != number);
    }

    pub fn listen(&mut self, home: &Address, site: &str, name: &str, id: u64) {
        if self.channels.len() < MOST {
            self.channels.push(Channel {
                site: site.into(),
                name: name.into(),
                home: home.clone(),
                id,
            });
        }
    }

    /// Everybody on the channel but the one who says it.
    pub fn broadcast(&self, home: &Address, site: &str, name: &str, id: u64, values: &[Datum]) {
        for c in &self.channels {
            if c.site == site && c.name == name && !(c.id == id && c.home.is(home)) {
                c.home.tell(c.id, "message", values.to_vec());
            }
        }
    }

    pub fn leave(&mut self, home: &Address, id: u64) {
        self.channels.retain(|c| c.id != id || !c.home.is(home));
    }

    /// Whether anything of others can still reach `home`.
    pub fn knows(&self, home: &Address) -> bool {
        self.channels.iter().any(|c| c.home.is(home))
            || self
                .ports
                .iter()
                .any(|p| p.home.as_ref().is_some_and(|h| h.is(home)))
    }

    /// `home` is gone, with all it held.
    pub fn forget(&mut self, home: &Address) {
        self.channels.retain(|c| !c.home.is(home));
        self.ports
            .retain(|p| !p.home.as_ref().is_some_and(|h| h.is(home)));
    }
}
