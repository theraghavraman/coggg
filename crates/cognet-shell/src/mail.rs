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
    /// For the window: an extension wants something.
    Wish(Box<crate::extensions::Wish>),
}

impl Letter {
    pub fn news(id: u64, kind: &'static str, values: Vec<Datum>) -> Letter {
        Letter {
            page: 0,
            id,
            what: What::News(kind, values),
        }
    }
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

    /// Have the window look around and draw again.
    pub fn nudge_window(&self) {
        if let Some(f) = self.wake.get() {
            f();
        }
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

    pub fn is(&self, other: &Address) -> bool {
        self.page == other.page && Arc::ptr_eq(&self.mail, &other.mail)
    }
}

/// Ports that scripts of different threads hold, the channels of sites, and
/// the windows there are: tabs, and the frames in their pages.
#[derive(Default)]
pub struct Office {
    ports: Vec<Port>,
    channels: Vec<Channel>,
    windows: Vec<Window>,
}

/// A place for pages: a tab or a frame. It has its number for as long as it
/// is there, whatever page it shows.
#[derive(Clone)]
pub struct Window {
    pub number: u64,
    /// The window it is a frame of, and the element there.
    pub parent: Option<u64>,
    pub node: usize,
    pub name: String,
    /// The one whose script opened this tab.
    pub opener: Option<u64>,
    /// The element was told that its empty first page is there.
    pub told: bool,
    /// The scripts of the page in it, and that page's origin.
    home: Option<Address>,
    pub origin: String,
    /// It stands for a window in another process, by the window's number
    /// for it (see [`take_far_words`]).
    pub far: Option<u64>,
}

/// Word for a window in another process.
#[derive(Debug, Clone, PartialEq)]
pub struct FarWord {
    pub far: u64,
    /// The origin it is meant for (`*` for any).
    pub meant: String,
    /// The window it is from, and that window's origin.
    pub from: u64,
    pub origin: String,
    pub values: Vec<Datum>,
}

static FAR: Mutex<Vec<FarWord>> = Mutex::new(Vec::new());

/// Word that pages left for windows in other processes.
pub fn take_far_words() -> Vec<FarWord> {
    std::mem::take(&mut *FAR.lock().unwrap_or_else(|e| e.into_inner()))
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
        windows: Vec::new(),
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

    pub fn new_window(&mut self, parent: Option<u64>, node: usize, opener: Option<u64>) -> u64 {
        let number = cognet_script::unique();
        self.windows.push(Window {
            number,
            parent,
            node,
            name: String::new(),
            opener,
            told: false,
            home: None,
            origin: "null".into(),
            far: None,
        });
        number
    }

    /// The window here that stands for the far one `far`, last heard of
    /// with `origin`.
    pub fn far_window(&mut self, far: u64, origin: &str) -> u64 {
        let number = match self.windows.iter().find(|w| w.far == Some(far)) {
            Some(w) => w.number,
            None => {
                let n = self.new_window(None, 0, None);
                if let Some(w) = self.window_mut(n) {
                    w.far = Some(far);
                }
                n
            }
        };
        if let Some(w) = self.window_mut(number) {
            w.origin = origin.into();
        }
        number
    }

    pub fn window(&self, number: u64) -> Option<&Window> {
        self.windows.iter().find(|w| w.number == number)
    }

    pub fn window_mut(&mut self, number: u64) -> Option<&mut Window> {
        self.windows.iter_mut().find(|w| w.number == number)
    }

    /// The window of the frame that is the element `node` of the page in
    /// `parent`; a script can ask for it before the page has come to it.
    pub fn frame(&mut self, parent: u64, node: usize) -> u64 {
        let is = |w: &&Window| w.parent == Some(parent) && w.node == node;
        match self.windows.iter().find(is) {
            Some(w) => w.number,
            None => self.new_window(Some(parent), node, None),
        }
    }

    /// The frames of the page in `parent`, in their order.
    pub fn frames(&self, parent: u64) -> impl Iterator<Item = &Window> {
        let of = move |w: &&Window| w.parent == Some(parent);
        self.windows.iter().filter(of)
    }

    /// The frames are in this order in the page.
    pub fn order_frames(&mut self, order: &[u64]) {
        let place = |w: &Window| {
            order
                .iter()
                .position(|n| *n == w.number)
                .unwrap_or(usize::MAX)
        };
        self.windows.sort_by_key(place);
    }

    /// The window all the windows around are in: the tab.
    pub fn top(&self, number: u64) -> u64 {
        let mut n = number;
        while let Some(p) = self.window(n).and_then(|w| w.parent) {
            n = p;
        }
        n
    }

    /// The window a page in `from` means by `name`: one in the same tab, or
    /// else any other that a script opened.
    pub fn named(&self, from: u64, name: &str) -> Option<u64> {
        let tab = self.top(from);
        let all = || self.windows.iter().filter(|w| w.name == name);
        let near = all().find(|w| self.top(w.number) == tab);
        near.or(all().find(|w| w.opener.is_some()))
            .map(|w| w.number)
    }

    /// Another page is in the window.
    pub fn move_in(&mut self, number: u64, home: &Address, origin: &str) {
        if let Some(w) = self.window_mut(number) {
            w.home = Some(home.clone());
            w.origin = origin.into();
        }
    }

    pub fn close_window(&mut self, number: u64) {
        self.windows.retain(|w| w.number != number);
    }

    /// Word from the page in one window for the page in another, if that is
    /// of the origin it is meant for (`*` for any).
    pub fn say(&self, to: u64, meant: &str, from: u64, values: Vec<Datum>) {
        let origin = self.window(from).map_or("null", |w| w.origin.as_str());
        let Some(w) = self.window(to) else { return };
        let meant = if meant == "/" { origin } else { meant };
        if let Some(far) = w.far {
            // The process with that window looks at the origin.
            let mut all = FAR.lock().unwrap_or_else(|e| e.into_inner());
            if all.len() < MOST {
                all.push(FarWord {
                    far,
                    meant: meant.into(),
                    from,
                    origin: origin.into(),
                    values,
                });
            }
            return;
        }
        if meant != "*" && (meant != w.origin || meant == "null") {
            return;
        }
        if let Some(home) = &w.home {
            let mut all = vec![origin.into(), Datum::Number(from as f64)];
            all.extend(values);
            home.tell(0, "message", all);
        }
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
        for w in &mut self.windows {
            w.home.take_if(|h| h.is(home));
        }
        self.channels.retain(|c| !c.home.is(home));
        self.ports
            .retain(|p| !p.home.as_ref().is_some_and(|h| h.is(home)));
    }
}

/// Holds a window's number; when the last one is gone, so is the window.
pub struct Seat(pub u64);

impl Seat {
    pub fn new(parent: Option<u64>, node: usize, opener: Option<u64>) -> Seat {
        Seat(office().new_window(parent, node, opener))
    }
}

impl Drop for Seat {
    fn drop(&mut self) {
        office().close_window(self.0);
    }
}
