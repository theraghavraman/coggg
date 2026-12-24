//! Pages of one site that use each other's objects (3.2): the page in a tab
//! and those in its frames. Their scripts share an agent. While those of one
//! page run, the others are lent to them when they ask: see
//! [`cognet_script::Near`].

use super::extensions::Sibling;
use super::frames::{Frame, Maker};
use super::*;
use cognet_engine::Document;
use cognet_script::{Agent, Lent, Near, NearBy, Outcome, PageScript};
use std::cell::RefCell;
use std::rc::Weak;

/// What all pages of a tab have in common.
#[derive(Default)]
pub(crate) struct Family {
    /// The agent of each site.
    agents: RefCell<Vec<(String, Weak<Agent>)>>,
    /// The apps around the frame that is at work, the outermost first. Each
    /// is taken out of its place meanwhile, where a spare one stands in.
    parked: RefCell<Vec<Rc<RefCell<BrowserApp>>>>,
    spare: RefCell<Option<Box<BrowserApp>>>,
    /// How many frames there are, one in the other or not.
    frames: std::cell::Cell<usize>,
}

/// Most frames in all pages of a tab together.
const MOST_IN_TAB: usize = 200;

/// Counts a frame for as long as it is there.
pub(crate) struct Counted(Rc<Family>);

impl Drop for Counted {
    fn drop(&mut self) {
        self.0.frames.set(self.0.frames.get() - 1);
    }
}

impl Family {
    /// Room for one more frame, if there is any.
    pub fn one_more(self: &Rc<Self>) -> Option<Counted> {
        let n = self.frames.get();
        (n < MOST_IN_TAB).then(|| {
            self.frames.set(n + 1);
            Counted(self.clone())
        })
    }

    /// The agent for pages of the site `key`, if there is one already.
    fn agent(&self, key: &str) -> Option<Rc<Agent>> {
        let mut all = self.agents.borrow_mut();
        all.retain(|a| a.1.upgrade().is_some_and(|a| !a.is_dead()));
        all.iter().find(|a| a.0 == key).and_then(|a| a.1.upgrade())
    }

    fn note(&self, key: &str, agent: &Rc<Agent>) {
        let new = (key.to_string(), Rc::downgrade(agent));
        self.agents.borrow_mut().push(new);
    }
}

/// The app of a window among these frames and those in them.
fn app_among(frames: &mut [Frame], window: u64) -> Option<&mut BrowserApp> {
    frames.iter_mut().find_map(|f| {
        if f.app.window.0 == window {
            return Some(&mut *f.app);
        }
        app_among(&mut f.app.frames, window)
    })
}

/// The pages near the one whose scripts run.
struct Around {
    family: Rc<Family>,
    window: u64,
    /// Its own frames, which it does without while its scripts run.
    frames: Rc<RefCell<Vec<Frame>>>,
    maker: Maker,
    key: String,
    agent: Rc<Agent>,
    /// The other scripts of the same page.
    siblings: Rc<RefCell<Vec<Sibling>>>,
}

impl Around {
    fn app<R>(&self, window: u64, f: impl FnOnce(&mut BrowserApp) -> R) -> Option<R> {
        if let Some(app) = app_among(&mut self.frames.try_borrow_mut().ok()?, window) {
            return Some(f(app));
        }
        let parked = self.family.parked.borrow().clone();
        for p in parked.iter().rev() {
            let Ok(mut app) = p.try_borrow_mut() else {
                continue;
            };
            if app.window.0 == window {
                return Some(f(&mut app));
            }
            if let Some(app) = app_among(&mut app.frames, window) {
                return Some(f(app));
            }
        }
        None
    }
}

impl Around {
    /// The same for the app in whose page the scripts of an extension are.
    fn with_world<R>(&self, n: u64, f: impl FnOnce(&mut BrowserApp) -> R) -> Option<R> {
        fn find(frames: &mut [Frame], n: u64) -> Option<&mut BrowserApp> {
            frames.iter_mut().find_map(|f| {
                if f.app.worlds.iter().any(|w| w.number == n) {
                    return Some(&mut *f.app);
                }
                find(&mut f.app.frames, n)
            })
        }
        if let Some(app) = find(&mut self.frames.try_borrow_mut().ok()?, n) {
            return Some(f(app));
        }
        let parked = self.family.parked.borrow().clone();
        for p in parked.iter().rev() {
            let Ok(mut app) = p.try_borrow_mut() else {
                continue;
            };
            if app.worlds.iter().any(|w| w.number == n) {
                return Some(f(&mut app));
            }
            if let Some(app) = find(&mut app.frames, n) {
                return Some(f(app));
            }
        }
        None
    }
}

impl Near for Around {
    fn open(&self, vm: &mut cognet_script::Vm, window: u64, asker: &Document) -> bool {
        if self.app(window, |_| ()).is_none() {
            // A frame that has only just been put into its page.
            let known = crate::mail::office().window(window).cloned();
            let Some((parent, node)) = known.and_then(|w| Some((w.parent?, NodeId(w.node)))) else {
                return false;
            };
            if asker.tag(node) != Some("iframe") {
                return false;
            }
            if parent == self.window {
                let f = self.maker.first_frame(node, asker);
                self.frames.borrow_mut().extend(f);
            } else {
                self.app(parent, |a| {
                    if let Some(m) = a.maker() {
                        a.frames.extend(m.first_frame(node, asker));
                    }
                });
            }
        }
        let join = |a: &mut BrowserApp| a.join(vm, &self.key, &self.agent);
        self.app(window, join) == Some(true)
    }

    fn lend(&self, window: u64) -> Option<Lent> {
        if let Some(s) = self
            .siblings
            .borrow_mut()
            .iter_mut()
            .find(|s| s.number == window)
        {
            return Some(Lent {
                script: s.script.take()?,
                doc: Document::new(),
                env: s.env.clone(),
            });
        }
        if cognet_script::is_world(window) {
            return self.with_world(window, |a| a.lend_world(window)).flatten();
        }
        self.app(window, |a| a.lend()).flatten()
    }

    fn give_back(&self, window: u64, lent: Lent, out: Outcome) {
        if let Some(s) = self
            .siblings
            .borrow_mut()
            .iter_mut()
            .find(|s| s.number == window)
        {
            s.script = Some(lent.script);
            s.out.push(out);
            return;
        }
        if cognet_script::is_world(window) {
            self.with_world(window, |a| a.take_world_back(window, lent, out));
            return;
        }
        self.app(window, |a| {
            a.take_back(lent);
            a.late.push((window, out));
        });
    }
}

impl BrowserApp {
    /// Scripts for a page at `url`: beside those of the same site that are
    /// in the tab already.
    pub(crate) fn new_script(&self, url: &Url) -> PageScript {
        let key = self.fetcher.site_key(url);
        let known = key.as_deref().and_then(|k| self.family.agent(k));
        let ps = known.and_then(|a| PageScript::beside(&a, None));
        let ps = ps.unwrap_or_else(|| {
            let ps = PageScript::new();
            if let Some(k) = &key {
                self.family.note(k, ps.agent());
            }
            ps
        });
        self.settle_in(&ps, key);
        ps
    }

    fn settle_in(&self, ps: &PageScript, key: Option<String>) {
        ps.move_in(self.window.0);
        ps.set_storage(self.fetcher.storage().of(key, self.tab_id));
    }

    /// A page of the site `key` wants to use this one. True if it may, and
    /// there are scripts for it in the agent.
    fn join(&mut self, vm: &mut cognet_script::Vm, key: &str, agent: &Rc<Agent>) -> bool {
        let Some(url) = self.page.as_ref().map(|p| p.url.clone()) else {
            return false;
        };
        let own = self.fetcher.site_key(&url);
        if key.is_empty() || own.as_deref() != Some(key) || !self.javascript {
            return false;
        }
        if let Some(s) = &self.script {
            return Rc::ptr_eq(s.agent(), agent);
        }
        let Some(ps) = PageScript::beside(agent, Some(vm)) else {
            return false;
        };
        self.settle_in(&ps, own);
        self.script_clock = Instant::now();
        self.script_clock_offset = 0.0;
        self.new_crew(url);
        self.script = Some(ps);
        true
    }

    /// Do something with a frame's app while this one, and those around it,
    /// can be lent.
    pub(crate) fn beside_frame<R>(
        &mut self,
        i: usize,
        f: impl FnOnce(&mut BrowserApp) -> R,
    ) -> Option<R> {
        let mut frame = self.frames.remove(i);
        let family = self.family.clone();
        let spare = family.spare.borrow_mut().take();
        let mut other = spare.unwrap_or_else(|| {
            let window = Rc::new(crate::mail::Seat(0));
            Box::new(BrowserApp::bare(self.fetcher.clone(), false, 1.0, window))
        });
        std::mem::swap(self, &mut other);
        let me = Rc::new(RefCell::new(*other));
        family.parked.borrow_mut().push(me.clone());
        let url = frame.app.page.as_ref().map(|p| p.url.clone());
        let r = cognet_browser::crash::guard("running a page in a frame", url.as_ref(), || {
            f(&mut frame.app)
        });
        family.parked.borrow_mut().pop();
        // Nobody else has it by now.
        if let Ok(me) = Rc::try_unwrap(me) {
            let spare = std::mem::replace(self, me.into_inner());
            *family.spare.borrow_mut() = Some(Box::new(spare));
        }
        let r = match r {
            Ok(r) => Some(r),
            Err(c) => {
                frame.app.page_crashed(&c);
                None
            }
        };
        self.frames.insert(i.min(self.frames.len()), frame);
        self.settle();
        r
    }

    /// Apply what scripts of other pages did with this one, and with those
    /// in its frames.
    pub(crate) fn settle(&mut self) {
        for (n, o) in std::mem::take(&mut self.late) {
            self.as_script(n, |app| app.apply_script_outcome(o));
        }
        while let Some(f) = self.frames.iter().find(|f| f.app.has_late()) {
            let node = f.node;
            self.with_frame(node, |app| app.settle());
        }
    }

    fn has_late(&self) -> bool {
        !self.late.is_empty() || self.frames.iter().any(|f| f.app.has_late())
    }

    /// What lends the other pages of the family to this one's scripts, which
    /// are about to run. Its frames are given back by [`Self::with_scripts`].
    pub(crate) fn around(
        &mut self,
        maker: Maker,
        frames: &Rc<RefCell<Vec<Frame>>>,
        agent: Rc<Agent>,
        siblings: &Rc<RefCell<Vec<Sibling>>>,
    ) -> Option<NearBy> {
        // A page without a site has nobody near but its extensions.
        let key = self.fetcher.site_key(&maker.owner);
        if key.is_none() && siblings.borrow().is_empty() {
            return None;
        }
        let key = key.unwrap_or_default();
        Some(NearBy(Rc::new(Around {
            family: self.family.clone(),
            window: self.window.0,
            frames: frames.clone(),
            maker,
            key,
            agent,
            siblings: siblings.clone(),
        })))
    }
}
