//! What goes on beside the window: WebSockets and workers run on threads of
//! their own and leave word here; the window reads it when it has time. Each
//! worker has a box of its own.

use coggg_browser::scriptnet::ScriptPart;
use coggg_script::Datum;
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
    /// For [`coggg_script::PageScript::news`].
    News(&'static str, Vec<Datum>),
    /// Of an answer to a worker's request.
    Fetch(Waiting),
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

/// Most bytes of answers that may wait for the scripts of a process. Packed
/// small, a server can send more than scripts that are busy take.
const MOST_WAITING: usize = 2 * coggg_browser::scriptnet::MAX_SCRIPT_RESPONSE_BYTES as usize;

static WAITING: AtomicUsize = AtomicUsize::new(0);

/// Of an answer to a script's request, until the script takes it.
#[derive(Debug)]
pub struct Waiting {
    part: ScriptPart,
    size: usize,
}

impl Waiting {
    /// `false` if this is the last: the request fails when too much waits.
    pub fn new(part: ScriptPart) -> (Waiting, bool) {
        let size = match &part {
            ScriptPart::Body(b) => b.len(),
            _ => 0,
        };
        let fits = size + WAITING.fetch_add(size, Ordering::Relaxed) <= MOST_WAITING;
        let mut w = Waiting { part, size };
        if size > 0 && !fits {
            w.part = ScriptPart::Failed("too much arrived at once".into());
        }
        (w, size == 0 || fits)
    }

    pub fn take(mut self) -> ScriptPart {
        std::mem::replace(&mut self.part, ScriptPart::End)
    }
}

impl Drop for Waiting {
    fn drop(&mut self) {
        WAITING.fetch_sub(self.size, Ordering::Relaxed);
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
    /// How many films are playing: they keep to the clock.
    ticking: AtomicUsize,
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

    /// What was said at a port and nobody has read yet.
    fn take_back(&self, page: u64, port: u64) -> Vec<Vec<Datum>> {
        let mut all = self.lock();
        let mut back = Vec::new();
        for l in std::mem::take(&mut *all) {
            match l.what {
                What::News("message", v) if l.id == port && l.page == page => back.push(v),
                _ => all.push_back(l),
            }
        }
        back
    }

    pub fn len(&self) -> usize {
        self.lock().len()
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

    pub fn tick(self: &Arc<Self>) -> Tick {
        self.ticking.fetch_add(1, Ordering::AcqRel);
        Tick(self.clone())
    }

    /// Whether something goes by the clock, whatever a headless run says of
    /// the time.
    pub fn is_ticking(&self) -> bool {
        self.ticking.load(Ordering::Acquire) > 0
    }
}

pub struct Work(Arc<Mailbox>);

/// Something goes by the clock until this is dropped.
pub struct Tick(Arc<Mailbox>);

impl Drop for Tick {
    fn drop(&mut self) {
        self.0.ticking.fetch_sub(1, Ordering::AcqRel);
    }
}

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

/// Word for the other end of a port, which is in another process: by the
/// number the port has here. Nothing in it: the port was closed.
pub type PortWord = (u64, Vec<Datum>);

static FAR_PORTS: Mutex<Vec<PortWord>> = Mutex::new(Vec::new());

pub fn take_port_words() -> Vec<PortWord> {
    std::mem::take(&mut *FAR_PORTS.lock().unwrap_or_else(|e| e.into_inner()))
}

fn say_far(port: u64, values: Vec<Datum>) {
    let mut all = FAR_PORTS.lock().unwrap_or_else(|e| e.into_inner());
    if all.len() < MOST {
        all.push((port, values));
    }
    // A worker may say it while the page has nothing to do.
    if let Some(f) = FAR_WAKE.get().filter(|_| all.len() == 1) {
        f();
    }
}

static FAR_WAKE: OnceLock<Wake> = OnceLock::new();

/// What to do when there is a first word for a port in another process.
pub fn set_far_wake(f: Wake) {
    let _ = FAR_WAKE.set(f);
}

/// Look at each port that goes with a message, and give it the number `f`
/// says. In the text of the message a port is `["P",number]`; nothing a page
/// can write looks like that outside of a string.
pub fn each_port(values: &mut [Datum], mut f: impl FnMut(u64) -> u64) {
    let Some(Datum::Text(t)) = values.first_mut() else {
        return;
    };
    const MARK: &str = "[\"P\",";
    if !t.contains(MARK) {
        return;
    }
    let mut out = String::with_capacity(t.len());
    let mut from = 0;
    let (mut inside, mut at) = (false, 0);
    let b = t.as_bytes();
    while at < b.len() {
        if !inside && b[at..].starts_with(MARK.as_bytes()) {
            let start = at + MARK.len();
            let digits = b[start..].iter().take_while(|c| c.is_ascii_digit()).count();
            if let (Ok(n), Some(b']')) = (t[start..start + digits].parse(), b.get(start + digits)) {
                out.push_str(&t[from..start]);
                out.push_str(&f(n).to_string());
                from = start + digits;
                at = from;
                continue;
            }
        }
        match b[at] {
            b'\\' if inside => at += 1,
            b'"' => inside = !inside,
            _ => {}
        }
        at += 1;
    }
    out.push_str(&t[from..]);
    *t = out;
}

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
    /// Somebody in another process holds it, or the other end.
    away: bool,
    other_away: bool,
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
                    away: false,
                    other_away: false,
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
            if let Some(h) = p.home.take() {
                // Whoever gets it next reads them.
                p.waiting = h.mail.take_back(h.page, number);
            }
        }
    }

    /// For whoever holds this port.
    pub fn put(&mut self, number: u64, values: Vec<Datum>) {
        if let Some(p) = self.port(number) {
            if p.away {
                return self.say_to_port(number, values);
            }
            match &p.home {
                Some(h) => h.tell(number, "message", values),
                None if p.waiting.len() < MOST => p.waiting.push(values),
                None => {}
            }
        }
    }

    /// Said at this port, so for the other end.
    pub fn post(&mut self, number: u64, values: Vec<Datum>) {
        match self.port(number).map(|p| (p.other, p.other_away)) {
            Some((_, true)) => self.say_to_port(number, values),
            Some((other, _)) => self.put(other, values),
            None => {}
        }
    }

    fn say_to_port(&mut self, number: u64, mut values: Vec<Datum>) {
        self.send_ports(&mut values);
        say_far(number, values);
    }

    /// The ports that go with a message to another process are there from now
    /// on.
    pub fn send_ports(&mut self, values: &mut [Datum]) {
        each_port(values, |n| {
            let mut early = Vec::new();
            if let Some(p) = self.port(n) {
                early = std::mem::take(&mut p.waiting);
                p.home = None;
                p.away = true;
                if p.other_away {
                    // Neither end is here any more.
                    self.ports.retain(|p| p.number != n);
                }
            }
            for mut v in early {
                self.send_ports(&mut v);
                say_far(n, v);
            }
            n
        });
    }

    /// The ports that came with a message from another process.
    pub fn take_ports(&mut self, values: &mut [Datum]) {
        each_port(values, |n| {
            if self.port(n).is_none() && self.ports.len() < MOST {
                self.ports.push(Port {
                    number: n,
                    other: 0,
                    home: None,
                    waiting: Vec::new(),
                    away: false,
                    other_away: true,
                });
            }
            n
        });
    }

    /// Word from another process for the port that is known there by this
    /// number of ours.
    pub fn port_heard(&mut self, number: u64, mut values: Vec<Datum>) {
        let Some((other, away)) = self.port(number).map(|p| (p.other, p.away)) else {
            return;
        };
        self.take_ports(&mut values);
        self.put(if away { other } else { number }, values);
    }

    pub fn close(&mut self, number: u64) {
        if let Some(p) = self.port(number) {
            if p.other_away {
                say_far(number, Vec::new());
            }
        }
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
        let number = coggg_script::unique();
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

    /// The page that was in the window is gone, and none is there now.
    pub fn leave_window(&mut self, number: u64) {
        if let Some(w) = self.window_mut(number) {
            w.home = None;
            w.origin = "null".into();
        }
    }

    pub fn close_window(&mut self, number: u64) {
        self.windows.retain(|w| w.number != number);
    }

    /// Word from the page in one window for the page in another, if that is
    /// of the origin it is meant for (`*` for any).
    pub fn say(&mut self, to: u64, meant: &str, from: u64, mut values: Vec<Datum>) {
        let origin = self
            .window(from)
            .map_or("null".into(), |w| w.origin.clone());
        let origin = origin.as_str();
        let Some(w) = self.window(to) else { return };
        let meant = if meant == "/" { origin } else { meant };
        if let Some(far) = w.far {
            self.send_ports(&mut values);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_so_much_waits_for_busy_scripts() {
        let part = || ScriptPart::Body(vec![0; MOST_WAITING / 5]);
        let mut all: Vec<Waiting> = Vec::new();
        for _ in 0..4 {
            let (w, more) = Waiting::new(part());
            assert!(more);
            all.push(w);
        }
        let (w, more) = Waiting::new(ScriptPart::Body(vec![0; MOST_WAITING / 4]));
        assert!(!more && matches!(w.take(), ScriptPart::Failed(_)));
        // What takes no room may always come, and what is taken makes some.
        assert!(Waiting::new(ScriptPart::End).1);
        assert!(matches!(all.remove(0).take(), ScriptPart::Body(_)));
        assert!(Waiting::new(part()).1);
    }

    #[test]
    fn ports_are_found_in_messages() {
        let text = r#"[[0],[["O_","a","[\"P\",7]","p",[1]],["P",41]],[[1]]]"#;
        let mut v = vec![Datum::Text(text.into())];
        let mut seen = Vec::new();
        each_port(&mut v, |n| {
            seen.push(n);
            n * 100
        });
        assert_eq!(seen, [41]);
        let want = r#"[[0],[["O_","a","[\"P\",7]","p",[1]],["P",4100]],[[1]]]"#;
        assert_eq!(v, [Datum::Text(want.into())]);
    }
}
