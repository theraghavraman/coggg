//! Pages inside a page (3.2). Each `<iframe>` has an app of its own, without
//! a toolbar: it loads, runs, lays out and draws a page as a tab does. The
//! page around it says where it is in the window and passes the mouse and
//! the keyboard on; what only the tab can do, it asks for in return.

use super::*;
use crate::mail::{office, Seat};
use coggg_browser::framed::Framed;
use coggg_browser::net::check_reach;
use coggg_browser::referrer::Asker;
use coggg_browser::Place;
use coggg_browser::{charset, page_within};

/// Most frames a page has, and how deep they go.
const MOST_FRAMES: usize = 100;
const DEEPEST: usize = 8;
/// How long after a click or a key a page may still open tabs.
pub(crate) const BY_HAND: Duration = Duration::from_secs(5);
/// A frame that may wait is loaded once it is this near.
const NEAR: f32 = 1200.0;

/// The place of an extension's page over the others, which no element has.
pub(crate) const POPUP: NodeId = NodeId(usize::MAX);
/// The panel at the side of the window, and pages nobody sees.
pub(crate) const BESIDE: NodeId = NodeId(usize::MAX - 1);
pub(crate) const HIDDEN: NodeId = NodeId(usize::MAX - 2);

/// Whether a frame isn't the page's, but an extension's.
pub(crate) fn is_special(n: NodeId) -> bool {
    n.0 > usize::MAX - 64
}

/// A frame in a page.
pub(crate) struct Frame {
    pub node: NodeId,
    pub app: Box<BrowserApp>,
    asked: Asked,
    /// `loading=lazy`, and nobody has come near it yet.
    waits: bool,
    /// The page around was told that it is here.
    told: bool,
    _counted: super::family::Counted,
}

/// What an `<iframe>` element says.
#[derive(Clone, Debug, Default, PartialEq)]
struct Asked {
    src: String,
    text: Option<String>,
    sandbox: Option<String>,
    name: String,
    lazy: bool,
    bars: bool,
    policy: Option<coggg_browser::referrer::Policy>,
}

/// What a sandboxed page may do all the same.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct May {
    pub scripts: bool,
    pub same_origin: bool,
    pub forms: bool,
    pub popups: bool,
    pub top: bool,
    pub top_by_hand: bool,
    pub dialogs: bool,
}

const ALL: May = May {
    scripts: true,
    same_origin: true,
    forms: true,
    popups: true,
    top: true,
    top_by_hand: true,
    dialogs: true,
};

impl May {
    fn of(sandbox: Option<&str>, around: May) -> May {
        let Some(list) = sandbox else {
            return around;
        };
        let has = |w: &str| {
            let mut words = list.split_ascii_whitespace();
            words.any(|x| x.eq_ignore_ascii_case(w))
        };
        May {
            scripts: around.scripts && has("allow-scripts"),
            same_origin: around.same_origin && has("allow-same-origin"),
            forms: around.forms && has("allow-forms"),
            popups: around.popups && has("allow-popups"),
            top: around.top && has("allow-top-navigation"),
            top_by_hand: around.top_by_hand
                && (has("allow-top-navigation") || has("allow-top-navigation-by-user-activation")),
            dialogs: around.dialogs && has("allow-modals"),
        }
    }
}

/// Of the app of a frame: where it is, and what it wants of the tab.
pub(crate) struct Within {
    /// Its place in the window, and what of that can be seen.
    pub place: Rect,
    pub seen: Rect,
    /// It shows a scroll bar; it may.
    pub bar: bool,
    pub bars: bool,
    pub framed: Arc<Framed>,
    /// Those of the pages around it that are in this process (3.8).
    pub own: Vec<Url>,
    pub may: May,
    pub up: Vec<Up>,
}

/// Something for the page around, or for the tab.
pub(crate) enum Up {
    /// A new tab.
    Open(Opening),
    Press(Button),
    History(i32),
    /// Another page for a window.
    Go(Going),
    Close(u64),
    /// A script wrote another page into this window.
    Written(u64),
    /// A menu, at a place in the window.
    Menu(Vec<menu::MenuItem>, (f32, f32)),
}

pub(crate) struct Opening {
    pub url: Url,
    pub post: Option<PostData>,
    pub from: Option<Asker>,
    pub front: bool,
    /// The window for it, if a script knows it already.
    pub window: Option<u64>,
    pub name: String,
}

#[derive(Clone)]
pub(crate) struct Going {
    pub window: u64,
    pub url: Url,
    pub post: Option<PostData>,
    pub replace: bool,
    pub from: Option<Asker>,
}

/// Whose something is that comes back later.
#[derive(Clone, Copy)]
pub(crate) enum Whose {
    /// The page shown.
    Page(u64),
    /// The one that is loading.
    Load(u64),
    /// Its scripts.
    Scripts(u64),
}

impl Whose {
    /// Whether it is for scripts of an extension among these.
    fn is_beside(self, worlds: &[super::extensions::World]) -> bool {
        let Whose::Scripts(n) = self else {
            return false;
        };
        let own =
            |c: &super::background::Hold| c.as_ref().is_some_and(|c| c.borrow().home.page == n);
        worlds.iter().any(|w| own(&w.crew))
    }

    fn fits(self, page: u64, loading: Option<&Loading>, crew: &super::background::Hold) -> bool {
        match self {
            Whose::Page(g) => page == g,
            Whose::Load(g) => loading.is_some_and(|l| l.generation == g),
            Whose::Scripts(n) => crew.as_ref().is_some_and(|c| c.borrow().home.page == n),
        }
    }
}

impl Frame {
    pub(crate) fn is_here(&self) -> bool {
        self.app.is_here()
    }
}

fn frame_with(frames: &[Frame], w: Whose) -> Option<usize> {
    let has = |f: &Frame| f.app.has(w) || frame_with(&f.app.frames, w).is_some();
    frames.iter().position(has)
}

fn frame_that_is(frames: &[Frame], window: u64) -> Option<usize> {
    let is = |f: &Frame| f.app.window.0 == window || frame_that_is(&f.app.frames, window).is_some();
    frames.iter().position(is)
}

/// The apps of all these frames and of those in them.
pub(crate) fn every_app(frames: &[Frame], f: &mut dyn FnMut(&BrowserApp)) {
    for x in frames {
        f(&x.app);
        every_app(&x.app.frames, f);
    }
}

impl Asked {
    fn is_empty(&self) -> bool {
        matches!(self.src.as_str(), "" | "about:blank") && self.text.is_none()
    }

    fn of(doc: &coggg_engine::Document, node: NodeId) -> Asked {
        let attr = |k: &str| doc.element(node).and_then(|e| e.attr(k));
        let is = |k: &str, v: &str| attr(k).is_some_and(|x| x.trim().eq_ignore_ascii_case(v));
        Asked {
            src: attr("src").unwrap_or("").trim().to_string(),
            text: attr("srcdoc").map(str::to_string),
            sandbox: attr("sandbox").map(str::to_string),
            name: attr("name").unwrap_or("").to_string(),
            lazy: is("loading", "lazy"),
            bars: !(is("scrolling", "no") || is("scrolling", "off") || is("scrolling", "noscroll")),
            policy: doc
                .element(node)
                .and_then(|e| e.attr("referrerpolicy"))
                .and_then(coggg_browser::referrer::Policy::named),
        }
    }
}

/// Makes the frames of a page, also while the page itself is lent to its
/// scripts.
pub(crate) struct Maker {
    /// The address of the page the frames are in.
    pub owner: Url,
    around: Vec<Url>,
    own: Vec<Url>,
    link: Option<Rc<guests::Link>>,
    host_tab: u64,
    may: May,
    fetcher: Fetcher,
    csp: Option<Arc<coggg_browser::csp::Csp>>,
    javascript: bool,
    zoom: f32,
    mail: Arc<crate::mail::Mailbox>,
    fonts: Rc<FontSet>,
    clipboard: SharedClipboard,
    scale: f32,
    keys_released: bool,
    anim_clock: Option<Instant>,
    private: bool,
    tab_id: u64,
    window: u64,
    family: Rc<super::family::Family>,
}

impl Maker {
    fn frame(&self, node: NodeId, asked: Asked) -> Option<Frame> {
        let counted = self.family.one_more()?;
        let may = May::of(asked.sandbox.as_deref(), self.may);
        let mut around = vec![self.owner.clone()];
        around.extend(self.around.clone());
        let framed = Arc::new(Framed {
            around,
            scripts: may.scripts,
            alone: !may.same_origin,
        });
        // What the page around writes into it is under that page's policies.
        let fetcher = self
            .fetcher
            .framed(Some(framed.clone()))
            .with_csp(self.csp.clone());
        let window = office().frame(self.window, node.0);
        let scripts = self.javascript && may.scripts;
        let mut app = BrowserApp::bare(fetcher, scripts, self.zoom, Rc::new(Seat(window)));
        app.mail = self.mail.clone();
        app.fonts = self.fonts.clone();
        app.clipboard = self.clipboard.clone();
        app.family = self.family.clone();
        app.scale = self.scale;
        app.keys_released = self.keys_released;
        app.anim_clock = self.anim_clock;
        app.private = self.private;
        // Its `sessionStorage` is the tab's.
        app.tab_id = self.tab_id;
        app.link = self.link.clone();
        app.host_tab = self.host_tab;
        let mut own = vec![self.owner.clone()];
        own.extend(self.own.clone());
        app.within = Some(Within {
            place: Rect::default(),
            seen: Rect::default(),
            bar: false,
            bars: asked.bars,
            framed,
            own,
            may,
            up: Vec::new(),
        });
        // The script that put it there has heard already.
        let empty = asked.is_empty();
        let told = empty && office().window(window).is_some_and(|w| w.told);
        let waits = asked.lazy;
        Some(Frame {
            node,
            app: Box::new(app),
            asked,
            waits,
            told,
            _counted: counted,
        })
    }

    /// The frame of an element that a script has just put into the page and
    /// already asks about: with the empty page it has at first. What it is
    /// to show comes later, by [`BrowserApp::sync_frames`].
    pub(crate) fn first_frame(&self, node: NodeId, doc: &coggg_engine::Document) -> Option<Frame> {
        let asked = Asked::of(doc, node);
        let mut f = self.frame(node, asked.clone())?;
        let base = coggg_browser::base_in(doc, &self.owner);
        f.app.show_nothing(self.owner.clone(), base);
        f.asked = Asked {
            src: String::new(),
            text: None,
            ..asked
        };
        Some(f)
    }
}

impl BrowserApp {
    /// The address of the page shown, also while it is lent.
    pub(crate) fn page_url(&self) -> Option<Url> {
        let own = self.page.as_ref().map(|p| p.url.clone());
        own.or_else(|| Some(self.bench.as_ref()?.borrow().0.url.clone()))
    }

    pub(crate) fn maker(&self) -> Option<Maker> {
        let within = self.within.as_ref();
        Some(Maker {
            owner: self.page_url()?,
            around: within.map_or(Vec::new(), |w| w.framed.around.clone()),
            own: within.map_or(Vec::new(), |w| w.own.clone()),
            link: self.link.clone(),
            host_tab: match self.host_tab {
                0 => self.tab_id,
                n => n,
            },
            may: within.map_or(ALL, |w| w.may),
            fetcher: self.fetcher.clone(),
            csp: match &self.page {
                Some(p) => p.csp.clone(),
                None => self.bench.as_ref().and_then(|b| b.borrow().0.csp.clone()),
            },
            javascript: self.javascript,
            zoom: self.zoom,
            mail: self.mail.clone(),
            fonts: self.fonts.clone(),
            clipboard: self.clipboard.clone(),
            scale: self.scale,
            keys_released: self.keys_released,
            anim_clock: self.anim_clock,
            private: self.private,
            tab_id: self.tab_id,
            window: self.window.0,
            family: self.family.clone(),
        })
    }

    /// The page is another: its frames go. What the button of an extension
    /// shows stays.
    pub(crate) fn drop_frames(&mut self) {
        let own = |n: Option<NodeId>| n.filter(|n| is_special(*n));
        self.frames.retain(|f| is_special(f.node));
        self.frame_hover = own(self.frame_hover);
        self.frame_press = own(self.frame_press);
        self.frame_focus = own(self.frame_focus);
    }

    /// The frames of the page shown, for tests and tools.
    pub fn frame_count(&self) -> usize {
        self.frames.len()
    }

    /// Do something with the page of a frame.
    pub fn in_frame<R>(&mut self, i: usize, f: impl FnOnce(&mut BrowserApp) -> R) -> Option<R> {
        self.place_frames();
        let node = self.frames.get(i)?.node;
        self.with_frame(node, f)
    }

    pub(crate) fn has(&self, w: Whose) -> bool {
        w.fits(self.page_generation, self.loading.as_ref(), &self.crew) || w.is_beside(&self.worlds)
    }

    /// Run `f` for the page that `w` is about, when it is in a frame or in a
    /// tab at the back. False if there is none.
    pub(crate) fn elsewhere(&mut self, w: Whose, f: impl FnOnce(&mut BrowserApp)) -> bool {
        let there = move |app: &mut BrowserApp| {
            if app.has(w) {
                f(app);
            } else {
                app.elsewhere_too(w, Box::new(f));
            }
        };
        if let Some(i) = frame_with(&self.frames, w) {
            let node = self.frames[i].node;
            return self.with_frame(node, there).is_some();
        }
        let tab = self.tab_where(|t| {
            w.fits(t.page_generation, t.loading.as_ref(), &t.crew)
                || w.is_beside(&t.worlds)
                || frame_with(&t.frames, w).is_some()
        });
        let Some(i) = tab else { return false };
        self.with_tab(i, there);
        true
    }

    fn elsewhere_too(&mut self, w: Whose, f: Box<dyn FnOnce(&mut BrowserApp) + '_>) {
        self.elsewhere(w, f);
    }

    /// Run `f` for the page in the frame that `node` is, then do what it
    /// asks for.
    pub(crate) fn with_frame<R>(
        &mut self,
        node: NodeId,
        f: impl FnOnce(&mut BrowserApp) -> R,
    ) -> Option<R> {
        let i = self.frames.iter().position(|x| x.node == node)?;
        let r = self.beside_frame(i, |app| {
            let r = f(app);
            app.catch_up();
            let said = app.status_message.take();
            let up = app.within.as_mut().map(|w| std::mem::take(&mut w.up));
            (r, said, up.unwrap_or_default())
        });
        let (r, said, up) = r?;
        if said.is_some() {
            self.status_message = said;
        }
        for u in up {
            match u {
                Up::Menu(items, at) => self.menu_of_frame(node, items, at),
                u => self.hear(u),
            }
        }
        self.tell_frames();
        Some(r)
    }

    /// Tell the page of frames whose pages are here, all of them.
    pub(crate) fn tell_frames(&mut self) {
        self.hidden_here();
        loop {
            let new = |f: &&mut Frame| !f.told && !f.waits && f.app.is_here();
            let Some(f) = self.frames.iter_mut().find(new) else {
                return;
            };
            f.told = true;
            let node = f.node;
            let page = self.page_serial;
            self.tell(node, "load");
            if page != self.page_serial {
                return;
            }
            if !self.frames_pending() {
                self.images_news = true;
            }
        }
    }

    /// Whether the page's own `load` has to wait for a frame.
    pub(crate) fn frames_pending(&self) -> bool {
        let own = |f: &&Frame| !is_special(f.node);
        let mut own = self.frames.iter().filter(own);
        own.any(|f| !f.told && !f.waits)
    }

    /// The page in a frame has loaded, with all it needs at first.
    pub(crate) fn is_here(&self) -> bool {
        if let Some(g) = &self.guest {
            return !g.loading;
        }
        let scripts = self.script.as_ref();
        self.loading.is_none()
            && self.pending_fetch.is_none()
            && self.page.is_some()
            && self.images_pending() == 0
            && !scripts.is_some_and(|s| s.waits_for_modules() || s.waits_for_files())
            && !self.frames_pending()
    }

    /// A menu of the page in a frame: shown here, or by the pages around.
    fn menu_of_frame(&mut self, node: NodeId, items: Vec<menu::MenuItem>, at: (f32, f32)) {
        let Some(f) = self.frames.iter().find(|f| f.node == node) else {
            return;
        };
        let window = f.app.window.0;
        let theirs = |mut i: menu::MenuItem| {
            let c = i.command.take();
            i.command = c.map(|c| menu::Command::InFrame(window, Box::new(c)));
            i
        };
        self.show_room_menu(items.into_iter().map(theirs).collect(), at);
    }

    /// Do something with the page in the frame of this window.
    pub(crate) fn in_window(&mut self, window: u64, f: impl FnOnce(&mut BrowserApp)) {
        if self.window.0 == window {
            return f(self);
        }
        if let Some(i) = frame_that_is(&self.frames, window) {
            let node = self.frames[i].node;
            self.with_frame(node, |app| app.in_window_too(window, Box::new(f)));
        }
    }

    fn in_window_too(&mut self, window: u64, f: Box<dyn FnOnce(&mut BrowserApp) + '_>) {
        self.in_window(window, f);
    }

    fn hear(&mut self, u: Up) {
        if self.within.is_none() {
            match u {
                Up::Open(o) => self.open_for_page(o),
                Up::Press(b) => self.press(b),
                Up::History(h) => self.history_from_page(h),
                Up::Go(g) => self.go_window(g),
                Up::Close(w) => self.close_window(w),
                Up::Written(w) => self.written(w),
                Up::Menu(..) => {}
            }
        } else if let Up::Written(w) = u {
            self.written(w);
        } else if let Up::Go(g) = u {
            self.go_window(g);
        } else if let Some(w) = self.within.as_mut() {
            w.up.push(u);
        }
    }

    /// The page in a frame has loaded once more.
    fn written(&mut self, window: u64) {
        for f in self.frames.iter_mut().filter(|f| f.app.window.0 == window) {
            f.told = false;
        }
    }

    /// `history.back()` and `forward()` of a script.
    pub(crate) fn history_from_page(&mut self, by: i32) {
        let can = if by < 0 {
            self.nav.history.can_go_back()
        } else {
            self.nav.history.can_go_forward()
        };
        match self.within.as_mut() {
            Some(w) if !can => w.up.push(Up::History(by)),
            _ => self.request(if by < 0 {
                NavRequest::Back
            } else {
                NavRequest::Forward
            }),
        }
    }

    /// The frame that Back or Forward is for: the one that last went on.
    pub(crate) fn frame_to_go(&self, back: bool) -> Option<NodeId> {
        let can = |a: &BrowserApp| {
            if a.guest
                .as_ref()
                .is_some_and(|g| if back { g.back } else { g.forward })
            {
                return true;
            }
            let h = &a.nav.history;
            let own = if back {
                h.can_go_back()
            } else {
                h.can_go_forward()
            };
            own || a.frame_to_go(back).is_some()
        };
        let mut all: Vec<&Frame> = self.frames.iter().filter(|f| can(&f.app)).collect();
        all.sort_by_key(|f| f.app.shown_at);
        all.last().map(|f| f.node)
    }

    /// Whether Back or Forward is for a frame of the page, also when the page
    /// is in a room.
    pub fn frame_goes(&self, back: bool) -> bool {
        let remote = self.remote.as_ref();
        remote.is_some_and(|r| if back { r.back } else { r.forward })
            || self.frame_to_go(back).is_some()
    }

    /// The user does something in the page.
    pub(crate) fn touch(&mut self) {
        self.touched_at = Some(Instant::now());
        let site = self.page.as_ref().map(|p| p.url.site_text());
        if self.touched_site != site {
            self.touched_site = site;
        }
    }

    /// Whether the user has just done something in the page.
    pub(crate) fn by_hand(&self) -> bool {
        self.touched_at.is_some_and(|t| t.elapsed() < BY_HAND)
    }

    /// Follow a link, or send a form, to where its `target` says.
    pub(crate) fn go(&mut self, url: Url, post: Option<PostData>, target: &str) {
        let from = self.initiator();
        let target = target.trim();
        let own = self.window.0;
        let window = match target.to_ascii_lowercase().as_str() {
            "" | "_self" => return self.navigate_from_page(url, post),
            "_blank" => None,
            "_top" => Some(office().top(own)),
            "_parent" => {
                let office = office();
                Some(office.window(own).and_then(|w| w.parent).unwrap_or(own))
            }
            _ => {
                let office = office();
                Some(office.named(own, target)).flatten()
            }
        };
        match window {
            Some(w) if w == own => self.navigate_from_page(url, post),
            Some(window) => self.go_window(Going {
                window,
                url,
                post,
                replace: false,
                from,
            }),
            None => self.open_for_page(Opening {
                url,
                post,
                from,
                front: true,
                window: None,
                name: Some(target)
                    .filter(|t| !t.starts_with('_'))
                    .unwrap_or("")
                    .into(),
            }),
        }
    }

    /// The page, or one in a frame of it, opens a tab.
    pub(crate) fn open_for_page(&mut self, o: Opening) {
        let by_hand = self.by_hand();
        if let Some(w) = self.within.as_mut() {
            if !w.may.popups {
                self.status_message = Some("The frame isn't allowed to open tabs".into());
            } else if by_hand {
                w.up.push(Up::Open(o));
            } else {
                self.status_message = Some(format!("Blocked: a frame tried to open {}", o.url));
            }
            return;
        }
        if self.room_open_tab(&o.url, !o.front, o.from.clone(), o.window) {
            return;
        }
        let at = self.active + 1;
        let window = o.window.map_or_else(|| Seat::new(None, 0, None), Seat);
        let tab = TabState::fresh(self.default_zoom(), window);
        if let Some(w) = office().window_mut(tab.window.0) {
            w.name = o.name;
        }
        self.tabs.insert(at, Some(tab));
        let go = NavRequest::Go(o.url.clone());
        self.with_tab(at, |app| app.request_with(go, o.post, o.from));
        if o.front {
            self.select_tab(at);
        } else {
            self.status_message = Some(format!("Opened {} in a new tab", o.url));
        }
    }

    /// Another page for a window: this one, a frame of it, one around it or
    /// another tab.
    pub(crate) fn go_window(&mut self, g: Going) {
        if g.window == self.window.0 {
            // The empty page a frame has at first is no place to go back to.
            let empty = |p: &Page| p.url.as_str() == "about:blank";
            let first = self.within.is_some()
                && self.guest.is_none()
                && self.nav.history.entries().len() < 2
                && self.page.as_ref().is_none_or(empty);
            let go = if g.replace || first {
                NavRequest::Replace(g.url)
            } else {
                NavRequest::Go(g.url)
            };
            return self.request_with(go, g.post, g.from);
        }
        if let Some(i) = frame_that_is(&self.frames, g.window) {
            let node = self.frames[i].node;
            self.frames[i].told = false;
            self.with_frame(node, |app| app.go_window(g));
            return;
        }
        let by_hand = self.by_hand();
        let own = self.page.as_ref().map(|p| p.url.site());
        if let Some(w) = self.within.as_mut() {
            // The page around decides about its own frames; a page of
            // another site can't be sent away, unless the user did it.
            let top = w.framed.around.last().map(|u| u.site());
            let may = (w.may.top && (by_hand || own == top)) || (w.may.top_by_hand && by_hand);
            if may {
                w.up.push(Up::Go(g));
            } else {
                self.status_message =
                    Some("Blocked: a frame tried to open another page in its place".into());
            }
            return;
        }
        let tab = self
            .tab_where(|t| t.window.0 == g.window || frame_that_is(&t.frames, g.window).is_some());
        if let Some(i) = tab {
            self.with_tab(i, |app| app.go_window(g));
        } else if let Some(far) = office().window(g.window).and_then(|w| w.far) {
            // A tab whose page is in another room.
            self.go_far_window(far, g);
        }
    }

    /// `window.close()`: only of tabs that a script opened.
    pub(crate) fn close_window(&mut self, window: u64) {
        if let Some(w) = self.within.as_mut() {
            return w.up.push(Up::Close(window));
        }
        let shown = |f: &Frame| f.node == POPUP && f.app.window.0 == window;
        if self.frames.iter().any(shown) {
            return self.close_popup();
        }
        let of_extension = |p: &Page| p.url.scheme() == coggg_browser::extensions::SCHEME;
        let opened = office().window(window).is_some_and(|w| w.opener.is_some())
            || self.window.0 == window && self.page.as_ref().is_some_and(of_extension);
        if !opened || self.tabs.len() < 2 {
            return;
        }
        if self.window.0 == window {
            self.close_tab(self.active);
        } else if let Some(i) = self.tab_where(|t| t.window.0 == window) {
            self.close_tab(i);
        }
    }

    // ------------------------------------------------------------- there or not

    /// See to it that there is a frame for each `<iframe>` in the page, with
    /// the page it asks for.
    pub(crate) fn sync_frames(&mut self) {
        // Pages in frames are loaded for the whole page, not before (4.0).
        if self.loading.as_ref().is_some_and(|l| l.shown.is_some()) {
            return;
        }
        let Some(page) = &self.page else {
            return self.drop_frames();
        };
        let doc = &page.styled.doc;
        if !doc.framed && self.frames.iter().all(|f| is_special(f.node)) {
            return;
        }
        let mut nodes = doc.find_shown("iframe");
        nodes.truncate(MOST_FRAMES);
        let deep = self.within.as_ref().map_or(0, |w| w.framed.around.len());
        if page.is_error() || deep >= DEEPEST {
            nodes.clear();
        }
        let asked: Vec<Asked> = nodes.iter().map(|n| Asked::of(doc, *n)).collect();
        let Some(maker) = self.maker() else { return };
        let (over, own) = std::mem::take(&mut self.frames)
            .into_iter()
            .partition::<Vec<_>, _>(|f| is_special(f.node));
        self.frames = own;
        let before: Vec<NodeId> = self.frames.iter().map(|f| f.node).collect();
        self.frames.retain(|f| nodes.contains(&f.node));
        for (node, asked) in nodes.iter().zip(asked) {
            let known = self.frames.iter().position(|f| f.node == *node);
            let i = match known {
                Some(i) => {
                    let was = std::mem::replace(&mut self.frames[i].asked, asked.clone());
                    if was.name != asked.name {
                        self.name_frame(i);
                    }
                    if was.src == asked.src && was.text == asked.text {
                        continue;
                    }
                    self.frames[i].waits &= asked.lazy;
                    i
                }
                None => {
                    let Some(frame) = maker.frame(*node, asked) else {
                        break;
                    };
                    self.frames.push(frame);
                    let i = self.frames.len() - 1;
                    self.name_frame(i);
                    i
                }
            };
            if !self.frames[i].waits {
                self.aim_frame(i);
            }
        }
        let place = |f: &Frame| nodes.iter().position(|n| *n == f.node);
        self.frames.sort_by_key(place);
        let order: Vec<u64> = self.frames.iter().map(|f| f.app.window.0).collect();
        office().order_frames(&order);
        self.frames.extend(over);
        if before != nodes {
            self.frames_placed = None;
        }
    }

    fn name_frame(&mut self, i: usize) {
        let f = &self.frames[i];
        if let Some(w) = office().window_mut(f.app.window.0) {
            w.name = f.asked.name.clone();
        }
    }

    /// Load the page a frame asks for.
    fn aim_frame(&mut self, i: usize) {
        let Some(page) = &self.page else { return };
        let owner = page.url.clone();
        let base = page.base_url();
        let encoding = page.encoding;
        let its_policy = page.referrer_policy();
        let site = self.fetcher.asking(&owner).site_text();
        let f = &mut self.frames[i];
        f.told &= f.asked.is_empty();
        if let Some(text) = &f.asked.text {
            return f.app.show_text(owner, base, text);
        }
        let src = f.asked.src.as_str();
        let lower = src.to_ascii_lowercase();
        if src.is_empty() || lower.starts_with("about:") || lower.starts_with("javascript:") {
            return f.app.show_nothing(owner, base);
        }
        let url = match charset::join(&base, src, encoding) {
            Ok(u) => u,
            Err(_) => return f.app.show_nothing(owner, base),
        };
        let bare = |u: &Url| {
            let mut u = u.clone();
            u.set_fragment(None);
            u
        };
        let framed = f.app.within.as_ref().map(|w| w.framed.clone());
        // A page in itself, in itself…
        let again = framed.is_some_and(|w| {
            let same = w.around.iter().filter(|a| bare(a) == bare(&url));
            same.count() > 1
        });
        let known = matches!(
            url.scheme(),
            "http"
                | "https"
                | "data"
                | "blob"
                | "file"
                | "coggg"
                | coggg_browser::extensions::SCHEME
        );
        let refused = page.csp.as_ref().is_some_and(|c| {
            use coggg_browser::csp::Kind;
            !c.allows(Kind::Frame, &url, false, &Default::default())
        });
        if again || !known || refused || check_reach(&owner, &url).is_err() {
            return f.app.show_nothing(owner, base);
        }
        // A page the page made itself (`URL.createObjectURL`) is in a frame
        // as one that is all in its address.
        let url = match url.scheme() {
            "blob" => {
                let data = coggg_engine::objects::as_data(url.as_str(), &site);
                match data.and_then(|d| Url::parse(&d).ok()) {
                    Some(u) => u,
                    None => return f.app.show_nothing(owner, base),
                }
            }
            _ => url,
        };
        // The first page is there instead of nothing; Back doesn't undo it.
        let go = if f.app.nav.history.entries().is_empty() {
            NavRequest::Go(url)
        } else {
            NavRequest::Replace(url)
        };
        let from = Asker {
            url: owner,
            policy: f.asked.policy.unwrap_or(its_policy),
        };
        f.app.request_with(go, None, Some(from));
    }

    /// The page the element wrote itself.
    fn show_text(&mut self, owner: Url, base: Url, text: &str) {
        self.request_with(NavRequest::Go(owner), None, None);
        if let Some(job) = &mut self.pending_fetch {
            job.text = Some(text.into());
            job.base = Some(base);
            job.csp = self.fetcher.csp().cloned();
        }
    }

    /// `about:blank`
    fn show_nothing(&mut self, owner: Url, base: Url) {
        let mut page = page_within(&owner, &base, "", &self.fetcher);
        page.alias = Some("about:blank");
        page.title = String::new();
        self.generation = next_generation();
        self.pending_fetch = None;
        self.loading = Some(Loading {
            generation: self.generation,
            request: NavRequest::Go(owner.clone()),
            url: owner,
            from: None,
            shown: None,
        });
        self.finish_load(self.generation, page);
    }

    // --------------------------------------------------------- where they are

    /// What of the page can be seen, in window pixels.
    pub(crate) fn seen_rect(&self) -> Rect {
        let pr = self.page_rect();
        match &self.within {
            Some(w) => (w.seen.intersection(&pr)).unwrap_or(Rect::new(pr.x, pr.y, 0.0, 0.0)),
            None => pr,
        }
    }

    /// Tell the frames where they are now.
    pub(crate) fn place_frames(&mut self) {
        self.place_popup();
        if self.frames.is_empty() || self.rendering().is_none() {
            return;
        }
        let pr = self.page_rect();
        let all = self.seen_rect();
        let (z, scroll) = (self.zoom, (self.scroll_x, self.scroll_y));
        let key = (self.layout_serial, scroll, z, pr, all);
        if self.frames_placed == Some(key) {
            return;
        }
        self.frames_placed = Some(key);
        let Some((_, r)) = &self.rendering else {
            return;
        };
        let mut places: Vec<(NodeId, Rect, Rect)> = Vec::new();
        let items = r.display.items.iter().map(|i| (i, scroll));
        for (item, up) in items.chain(r.display.fixed.iter().map(|i| (i, (0.0, 0.0)))) {
            let (Paint::Frame { rect }, Some(node)) = (&item.paint, item.node) else {
                continue;
            };
            let there = |q: &Rect| {
                let (x, y) = (pr.x + (q.x - up.0) * z, pr.y + (q.y - up.1) * z);
                Rect::new(x, y, q.width * z, q.height * z)
            };
            let place = there(rect);
            let mut seen = place.intersection(&all);
            if let Some(c) = &item.clip {
                seen = seen.and_then(|s| s.intersection(&there(c)));
            }
            places.push((node, place, seen.unwrap_or_default()));
        }
        let (width, height) = (self.width, self.height);
        let mut near = Vec::new();
        let own = |f: &(usize, &mut Frame)| !is_special(f.1.node);
        for (i, f) in self.frames.iter_mut().enumerate().filter(own) {
            let at = places.iter().find(|p| p.0 == f.node);
            let (place, seen) = at.map_or((Rect::default(), Rect::default()), |p| (p.1, p.2));
            let app = &mut *f.app;
            app.width = width;
            app.height = height;
            if app.zoom != z {
                app.zoom = z;
                app.rendering = None;
            }
            if let Some(w) = app.within.as_mut() {
                if (w.place.width, w.place.height) != (place.width, place.height) {
                    // It may not need its scroll bar any more.
                    w.bar = false;
                }
                w.place = place;
                w.seen = seen;
                w.bars = f.asked.bars;
            }
            app.guest_placed();
            if f.waits && at.is_some() && place.y < all.bottom() + NEAR && place.bottom() > -NEAR {
                near.push(i);
            }
        }
        for i in near {
            self.frames[i].waits = false;
            self.aim_frame(i);
        }
        self.tell_frames();
    }

    /// A page of an extension beside the others: what its button shows, a
    /// panel or a page nobody sees.
    pub(crate) fn add_special(&mut self, node: NodeId, url: Url) -> bool {
        if self.page.is_none() {
            return false;
        }
        let Some(maker) = self.maker() else {
            return false;
        };
        let asked = Asked {
            src: url.to_string(),
            bars: true,
            ..Default::default()
        };
        let Some(mut f) = maker.frame(node, asked) else {
            return false;
        };
        // Nothing around it, and all it may.
        let framed = Arc::new(Framed {
            around: Vec::new(),
            scripts: true,
            alone: false,
        });
        f.app.fetcher = self.fetcher.framed(None);
        f.app.javascript = self.javascript;
        f.app.zoom = 1.0;
        f.app.shown_as = match node {
            POPUP => "POPUP",
            BESIDE => "SIDE_PANEL",
            _ => "OFFSCREEN_DOCUMENT",
        };
        if let Some(w) = f.app.within.as_mut() {
            w.framed = framed;
            w.may = ALL;
        }
        f.told = true;
        f.app.request_with(NavRequest::Go(url), None, None);
        self.frames.push(f);
        self.frames_placed = None;
        true
    }

    /// Away with such a page.
    pub(crate) fn drop_special(&mut self, node: NodeId) {
        let not = |n: Option<NodeId>| n.filter(|n| *n != node);
        self.frame_focus = not(self.frame_focus);
        self.frame_hover = not(self.frame_hover);
        self.frame_press = not(self.frame_press);
        self.frames.retain(|f| f.node != node);
    }

    fn place_popup(&mut self) {
        let places = [
            self.popup_place().map(|p| (POPUP, p)),
            self.side_place().map(|p| (BESIDE, p)),
        ];
        for (node, place) in places.into_iter().flatten() {
            self.place_special(node, place);
        }
    }

    fn place_special(&mut self, node: NodeId, place: Rect) {
        let (width, height, scale) = (self.width, self.height, self.scale);
        let Some(f) = self.frames.iter_mut().find(|f| f.node == node) else {
            return;
        };
        (f.app.width, f.app.height, f.app.scale) = (width, height, scale);
        if let Some(w) = f.app.within.as_mut() {
            if (w.place.width, w.place.height) != (place.width, place.height) {
                w.bar = false;
            }
            (w.place, w.seen) = (place, place);
        }
    }

    pub(crate) fn popup_rect(&self) -> Option<Rect> {
        let f = self.frames.iter().find(|f| f.node == POPUP)?;
        let r = f.app.within.as_ref()?.place;
        (r.width > 0.0 && r.height > 0.0).then_some(r)
    }

    /// Show a scroll bar in a frame that needs one. True if it has one now
    /// and had none, so that there is less room for the page.
    pub(crate) fn needs_bar(&mut self, content: f32) -> bool {
        let height = self.view_rect().height;
        let Some(w) = self.within.as_mut() else {
            return false;
        };
        if w.bar || !w.bars || content <= height + 0.5 || w.place.width < SCROLLBAR_W * 2.0 {
            return false;
        }
        w.bar = true;
        true
    }

    /// Draw the page of a frame where it is.
    /// In a group, which is painted on a canvas of its own: with the place of
    /// the frame there, what can be seen of it, and how much larger that
    /// canvas is.
    pub(crate) fn draw_frame(
        &mut self,
        node: NodeId,
        canvas: &mut Canvas,
        group: Option<(Rect, Rect, f32)>,
    ) {
        let Some(f) = self.frames.iter_mut().find(|f| f.node == node) else {
            return;
        };
        let app = &mut *f.app;
        let mut own = self.scale;
        let mut real = None;
        if let (Some((place, seen, k)), Some(w)) = (group, app.within.as_mut()) {
            real = Some((w.place, w.seen));
            w.place = place;
            w.seen = place.intersection(&seen).unwrap_or_default();
            own *= k;
        }
        let real = |app: &mut BrowserApp| {
            if let (Some((place, seen)), Some(w)) = (real, app.within.as_mut()) {
                (w.place, w.seen) = (place, seen);
            }
        };
        let seen = app.seen_rect();
        if f.waits || seen.width <= 0.0 || seen.height <= 0.0 {
            real(app);
            return;
        }
        app.scale = own;
        let scale = canvas.scale;
        if app.guest.is_some() {
            canvas.scale = own;
            app.draw_guest(canvas);
            canvas.scale = scale;
            real(app);
            app.scale = self.scale;
            return;
        }
        app.sync_dynamic_state();
        app.draw_page(canvas);
        canvas.scale = own;
        app.draw_scroll_bar(canvas);
        canvas.scale = scale;
        real(app);
    }

    // ------------------------------------------------------- mouse and keyboard

    /// The frame at a point of the window.
    pub(crate) fn frame_at(&mut self, p: (f32, f32)) -> Option<NodeId> {
        if self.popup_rect().is_some_and(|r| r.contains(p.0, p.1)) {
            return Some(POPUP);
        }
        if self.side_place().is_some_and(|r| r.contains(p.0, p.1)) {
            return Some(BESIDE);
        }
        if self.frames.is_empty() || self.inspect || !self.page_rect().contains(p.0, p.1) {
            return None;
        }
        if self.find.is_some() && self.find_bar_rect().contains(p.0, p.1) {
            return None;
        }
        let node = self.hit(p)?;
        self.place_frames();
        let f = self.frames.iter().find(|f| f.node == node)?;
        let w = f.app.within.as_ref()?;
        w.seen.contains(p.0, p.1).then_some(node)
    }

    /// The mouse is over another frame now, or over none.
    pub(crate) fn hover_frame(&mut self, over: Option<NodeId>) {
        let was = std::mem::replace(&mut self.frame_hover, over);
        if let Some(n) = was.filter(|w| Some(*w) != over) {
            self.with_frame(n, |app| {
                if app.guest_mouse(crate::room::mouse::LEAVE, -1.0, -1.0) {
                    return;
                }
                app.hover_frame(None);
                app.mouse = (-1.0, -1.0);
                app.hover_node = None;
                app.hover_link = None;
                app.tell_move();
            });
        }
    }

    /// Give a frame the keyboard, or take it back.
    pub(crate) fn focus_frame(&mut self, to: Option<NodeId>) {
        let was = self.frame_focus;
        if was == to {
            return;
        }
        if to.is_some() {
            self.blur_control();
        }
        self.frame_focus = to;
        if let Some(n) = was {
            self.with_frame(n, |app| {
                if app.guest_input(crate::room::ToRoom::Focus { on: false }) {
                    return;
                }
                app.focus_frame(None);
                app.blur_control();
                app.window_event("blur");
            });
        }
        match to {
            Some(n) => {
                if was.is_none() {
                    self.window_event("blur");
                }
                self.with_frame(n, |app| {
                    if !app.guest_input(crate::room::ToRoom::Focus { on: true }) {
                        app.window_event("focus");
                    }
                });
            }
            None => self.window_event("focus"),
        }
    }

    /// The app that has the keyboard: that of a frame, or this.
    pub(crate) fn focused_app(&self) -> &BrowserApp {
        let f = self.frame_focus;
        let f = self.frames.iter().find(|x| Some(x.node) == f);
        f.map_or(self, |x| x.app.focused_app())
    }
}
