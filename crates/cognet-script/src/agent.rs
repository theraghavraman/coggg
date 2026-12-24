//! Pages that can use each other's objects (3.2): a page and those of the
//! same site in its frames. Their scripts share one memory, in which each
//! has a realm of its own. When a script uses another page, that page is
//! borrowed from the browser until the script is done.
//!
//! Extensions have worlds of their own beside a page (3.3): realms whose
//! scripts have the same tree, but none of the page's objects.

use crate::{Env, Host, Outcome, PageScript};
use cognet_engine::dom::Document;
use cognet_js::value::Value;
use cognet_js::vm::Vm;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// What the scripts of such pages share.
pub struct Agent {
    pub(crate) vm: RefCell<Vm>,
    /// They took too much time or memory, all of them together.
    pub(crate) dead: Cell<bool>,
    /// Scripts are running. If they still are when others begin, those before
    /// have ended in a crash.
    pub(crate) busy: Cell<bool>,
    /// The windows its pages are in, and the realms of these.
    windows: RefCell<Vec<(u64, u32)>>,
    /// Worlds beside the pages, for the scripts of extensions: the window,
    /// a number of its own that is no window's, and its realm.
    worlds: RefCell<Vec<(u64, u64, u32)>>,
    /// Goes up when a page goes from one of its worlds to another.
    pub(crate) turn: Cell<u64>,
    /// Realms of pages that are gone.
    gone: RefCell<Vec<u32>>,
    pub(crate) near: RefCell<Option<NearBy>>,
}

/// The pages around the one whose scripts run, for these.
pub trait Near {
    /// See to it that the page in a window has scripts in the same agent, if
    /// the two may use each other. `asker` is the page that asks, which has
    /// the window's frame if the browser doesn't know it yet.
    fn open(&self, vm: &mut Vm, window: u64, asker: &Document) -> bool;
    /// Lend the page in a window.
    fn lend(&self, window: u64) -> Option<Lent>;
    fn give_back(&self, window: u64, lent: Lent, out: Outcome);
}

#[derive(Clone)]
pub struct NearBy(pub Rc<dyn Near>);

impl std::fmt::Debug for NearBy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("NearBy")
    }
}

/// A page on loan.
pub struct Lent {
    pub script: PageScript,
    pub doc: Document,
    pub env: Env,
}

thread_local! {
    /// The pages the running scripts use, by realm; their own comes first.
    static HOSTS: RefCell<Vec<(u32, Host)>> = const { RefCell::new(Vec::new()) };
    static NOW: RefCell<Option<Rc<Agent>>> = const { RefCell::new(None) };
}

impl Agent {
    pub(crate) fn new(vm: Vm) -> Agent {
        Agent {
            vm: RefCell::new(vm),
            dead: Cell::new(false),
            busy: Cell::new(false),
            windows: RefCell::default(),
            worlds: RefCell::default(),
            turn: Cell::new(0),
            gone: RefCell::default(),
            near: RefCell::default(),
        }
    }

    pub(crate) fn realm_of(&self, window: u64) -> Option<u32> {
        let all = self.windows.borrow();
        all.iter().find(|w| w.0 == window).map(|w| w.1)
    }

    /// The number a realm's scripts are lent by.
    fn window_of(&self, realm: u32) -> Option<u64> {
        let all = self.windows.borrow();
        let window = all.iter().find(|w| w.1 == realm).map(|w| w.0);
        window.or_else(|| {
            let all = self.worlds.borrow();
            all.iter().find(|w| w.2 == realm).map(|w| w.1)
        })
    }

    /// The window whose page the scripts of a realm work on.
    pub(crate) fn page_of(&self, realm: u32) -> u64 {
        let all = self.worlds.borrow();
        let world = all.iter().find(|w| w.2 == realm).map(|w| w.0);
        world.or_else(|| self.window_of(realm)).unwrap_or(0)
    }

    pub(crate) fn is_world(&self, realm: u32) -> bool {
        self.worlds.borrow().iter().any(|w| w.2 == realm)
    }

    /// The other realms that work on the same page: those of extensions
    /// first.
    pub(crate) fn others(&self, realm: u32) -> Vec<u32> {
        let page = self.page_of(realm);
        let worlds = self.worlds.borrow();
        let worlds = worlds.iter().filter(|w| w.0 == page).map(|w| w.2);
        let own = self.windows.borrow();
        let own = own.iter().filter(|w| w.0 == page).map(|w| w.1);
        worlds.chain(own).filter(|r| *r != realm).collect()
    }

    pub(crate) fn add_world(&self, window: u64, number: u64, realm: u32) {
        self.worlds.borrow_mut().push((window, number, realm));
    }

    pub(crate) fn move_in(&self, window: u64, realm: u32) {
        let mut all = self.windows.borrow_mut();
        all.retain(|w| w.0 != window && w.1 != realm);
        all.push((window, realm));
    }

    pub(crate) fn move_out(&self, realm: u32) {
        self.windows.borrow_mut().retain(|w| w.1 != realm);
        self.worlds.borrow_mut().retain(|w| w.2 != realm);
        self.gone.borrow_mut().push(realm);
    }

    /// Give back the memory of pages that are gone.
    pub(crate) fn tidy(&self, vm: &mut Vm) {
        for r in self.gone.borrow_mut().drain(..) {
            vm.let_go(r);
        }
    }

    pub fn is_dead(&self) -> bool {
        self.dead.get()
    }
}

/// The page of a realm goes to work with the scripts that run.
pub(crate) fn begin(agent: Option<&Rc<Agent>>, realm: u32, host: Host) {
    HOSTS.with(|h| {
        let mut all = h.borrow_mut();
        if agent.is_some() {
            all.clear();
        }
        all.push((realm, host));
    });
    if let Some(a) = agent {
        NOW.with(|n| *n.borrow_mut() = Some(a.clone()));
    }
}

/// All pages that were used, the first one's own first.
pub(crate) fn end() -> Vec<(u32, Host)> {
    NOW.with(|n| n.borrow_mut().take());
    let mut all = HOSTS.with(|h| std::mem::take(&mut *h.borrow_mut()));
    // Each page goes back to whom it was lent by.
    for i in 0..all.len() {
        if all[i].1.owns {
            come_here(&mut all, i);
            let page = all[i].1.page;
            let mut changed = [false; 3];
            for (_, h) in all.iter_mut().filter(|h| h.1.page == page && !h.1.owns) {
                h.env.laid_out = false;
                let out = &mut h.out;
                for (c, o) in
                    changed
                        .iter_mut()
                        .zip([&mut out.mutated, &mut out.painted, &mut h.new_rules])
                {
                    *c |= std::mem::take(o);
                }
            }
            let h = &mut all[i].1;
            h.out.mutated |= changed[0];
            h.out.painted |= changed[1];
            h.new_rules |= changed[2];
        }
    }
    all
}

/// Let one have the page that another world of it has now.
fn come_here(all: &mut [(u32, Host)], to: usize) {
    if all[to].1.here {
        return;
    }
    let page = all[to].1.page;
    let from = all.iter().position(|h| h.1.page == page && h.1.here);
    let Some(from) = from else { return };
    let (a, b) = all.split_at_mut(from.max(to));
    let (a, b) = (&mut a[from.min(to)].1, &mut b[0].1);
    let (from, to) = if from < to { (a, b) } else { (b, a) };
    std::mem::swap(&mut from.doc, &mut to.doc);
    from.here = false;
    to.here = true;
    to.env.styles = from.env.styles.clone();
    to.env.geometry = from.env.geometry.clone();
    to.env.laid_out = from.env.laid_out;
    to.new_rules |= from.new_rules;
    to.stale = from.stale;
    to.probe = None;
    from.probe = None;
    NOW.with(|n| {
        if let Some(a) = &*n.borrow() {
            a.turn.set(a.turn.get() + 1);
        }
    });
}

/// Do something with the page of the realm that runs.
pub(crate) fn with<R>(realm: u32, f: impl FnOnce(&mut Host) -> R) -> Option<R> {
    HOSTS.with(|h| {
        let mut all = h.try_borrow_mut().ok()?;
        let at = all.iter().position(|h| h.0 == realm)?;
        come_here(&mut all, at);
        Some(f(&mut all[at].1))
    })
}

/// Do something with the page whose scripts run.
pub(crate) fn with_first(f: impl FnOnce(&mut Host)) {
    HOSTS.with(|h| {
        if let Some(first) = h.try_borrow_mut().ok().as_mut().and_then(|h| h.first_mut()) {
            f(&mut first.1);
        }
    });
}

pub(crate) fn running() -> Option<Rc<Agent>> {
    NOW.with(|n| n.borrow().clone())
}

fn now() -> Option<(Rc<Agent>, NearBy)> {
    let agent = NOW.with(|n| n.borrow().clone())?;
    let near = agent.near.borrow().clone()?;
    Some((agent, near))
}

/// Borrow the page of the realm that runs, if it isn't here yet.
pub(crate) fn fetch(realm: u32) -> bool {
    if with(realm, |_| ()).is_some() {
        return true;
    }
    let Some((agent, near)) = now() else {
        return false;
    };
    let Some(window) = agent.window_of(realm) else {
        return false;
    };
    let Some(Lent {
        mut script,
        doc,
        env,
    }) = near.0.lend(window)
    else {
        return false;
    };
    let mut host = script.at_work(doc, env);
    host.owner = Some(Box::new(script));
    host.page = agent.page_of(realm);
    // The page itself may be with another of its worlds.
    let there = HOSTS.with(|h| h.borrow().iter().any(|h| h.1.page == host.page));
    host.here = !there;
    host.owns = !there;
    begin(None, realm, host);
    true
}

/// Give the borrowed pages back.
pub(crate) fn give_back(agent: &Agent, vm: &mut Vm, hosts: Vec<(u32, Host)>) {
    let near = agent.near.borrow().clone();
    for (realm, mut host) in hosts {
        let (Some(near), Some(script)) = (&near, host.owner.take()) else {
            continue;
        };
        let mut script = *script;
        let env = std::mem::take(&mut host.env);
        let (doc, out) = vm.in_realm(realm, |vm| script.done(vm, host, Vec::new()));
        if let Some(w) = agent.window_of(realm) {
            near.0.give_back(w, Lent { script, doc, env }, out);
        }
    }
}

/// The global object of the page in a window, if the running page may use it.
pub(crate) fn window(vm: &mut Vm, window: u64) -> Option<Value> {
    let (agent, near) = now()?;
    // The page's own objects are not for the scripts of extensions.
    if agent.is_world(vm.realm) {
        return None;
    }
    if agent.realm_of(window).is_none() {
        let doc = with(vm.realm, |h| std::mem::take(&mut h.doc))?;
        let open = near.0.open(vm, window, &doc);
        with(vm.realm, |h| h.doc = doc);
        if !open {
            return None;
        }
    }
    let realm = agent.realm_of(window)?;
    Some(Value::Obj(vm.in_realm(realm, |vm| vm.global)))
}
