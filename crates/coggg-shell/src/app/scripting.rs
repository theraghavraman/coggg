//! Page scripts in the shell (CoGgg 2.0): running a page's scripts when it
//! is shown, passing clicks, typing and timers to them, and applying what
//! they ask for (a changed tree, a navigation, an alert, a cookie).

use super::*;
use crate::mail::office;
use coggg_browser::extensions::When;
use coggg_browser::referrer::Asker;
use coggg_browser::scriptnet::{ScriptPart, ScriptResponse};
use coggg_browser::Place;
use coggg_engine::dom::Document;
use coggg_engine::image::ImageStatus;
use coggg_script::{
    Env, EventInit, FetchPart, Geometry, Lent, Measure, Outcome, PageScript, ScriptSource,
};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::Ordering;

/// Most navigations scripts may start for one page load (stops redirect
/// loops written in script).
const MAX_SCRIPT_NAVIGATIONS: u32 = 5;

/// How long a frame is shown, in milliseconds.
const FRAME_MS: f64 = 1000.0 / 60.0;

/// Most events told to scripts while they still handle another: two fields
/// that send the focus to each other would go on forever.
const MOST_AT_ONCE: u32 = 12;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScriptJobKind {
    Script,
    /// A `<link>`'s style sheet.
    Sheet,
    /// A JavaScript module.
    Module,
}

/// How far a page comes, in the words of extensions.
const STAGES: [&str; 4] = [
    "onBeforeNavigate",
    "onCommitted",
    "onDOMContentLoaded",
    "onCompleted",
];

fn stop_all(running: &mut Vec<(u64, Arc<AtomicBool>)>) {
    for (_, stop) in running.drain(..) {
        stop.store(true, Ordering::Relaxed);
    }
}

/// The text of a [`ScriptJob`]'s file and the address it was found at.
pub type ScriptFile = Result<(Url, String), String>;

/// A network request from a page script, waiting to run.
#[derive(Clone, Debug)]
pub struct ScriptFetchJob {
    pub generation: u64,
    pub id: u64,
    pub page_url: Url,
    pub request: coggg_browser::scriptnet::ScriptRequest,
    pub behalf: Behalf,
    /// Whose it is: the page's, or an extension's beside it.
    pub(crate) scripts: u64,
    /// Set when the page no longer wants the answer.
    pub stop: Arc<AtomicBool>,
}

/// A script the page inserted with `src`, waiting to be fetched.
#[derive(Clone, Debug)]
pub struct ScriptJob {
    /// The `<script>` or `<link>` element, if one asked for it.
    pub node: Option<NodeId>,
    pub kind: ScriptJobKind,
    pub generation: u64,
    pub url: Url,
    pub page_url: Url,
    /// The page's encoding, for a script that doesn't name its own.
    pub encoding: Option<&'static coggg_browser::charset::Encoding>,
    pub behalf: Behalf,
    /// What the element says of it.
    pub own: coggg_browser::csp::Own,
    /// Whose module it is: the page's, or an extension's beside it.
    pub(crate) scripts: u64,
}

/// The address a page goes by.
fn address_of(p: &Page) -> String {
    p.alias.map_or_else(|| p.url.to_string(), str::to_string)
}

/// A page lent to its scripts, without its document; and the layout they had
/// made, if any.
pub(crate) type Bench = Rc<RefCell<(Page, Option<(f32, coggg_engine::Rendering)>)>>;

/// The page's pictures and fonts, for its canvases.
struct PageLooks {
    bench: Bench,
    fonts: Rc<coggg_engine::FontSet>,
    url: Url,
}

impl coggg_script::Looks for PageLooks {
    fn picture(&self, node: NodeId) -> Option<(ImageStatus, bool)> {
        let bench = self.bench.borrow();
        let e = bench.0.images.get(node)?;
        // Another site's pictures may be shown, but not read.
        let own = e.url.as_deref().and_then(|u| Url::parse(u).ok());
        let clean = own
            .is_some_and(|u| matches!(u.scheme(), "data" | "blob") || u.site() == self.url.site());
        Some((e.status.clone(), clean))
    }

    fn natural(&self, node: NodeId) -> Option<(u32, u32)> {
        let bench = self.bench.borrow();
        match &bench.0.images.get(node)?.status {
            ImageStatus::Loaded(img) => Some(bench.0.images.natural_size(node, img)),
            _ => None,
        }
    }

    fn address(&self, node: NodeId) -> Option<String> {
        self.bench.borrow().0.images.get(node)?.url.clone()
    }

    fn font(&self, name: &str, node: Option<NodeId>) -> Option<(coggg_engine::FontSpec, String)> {
        let page = &self.bench.borrow().0;
        let parent = node.and_then(|n| page.styled.styles.get(n));
        page.styled.canvas_font(name, parent)
    }

    fn fonts(&self) -> Rc<coggg_engine::FontSet> {
        self.fonts.clone()
    }

    fn font_count(&self) -> usize {
        self.bench.borrow().0.styled.fonts_loaded()
    }

    fn decode(&self, bytes: &[u8]) -> Result<coggg_engine::image::RgbaImage, String> {
        coggg_browser::crash::guard("decoding an image", Some(&self.url), || {
            coggg_browser::images::decode(bytes, &coggg_browser::ImageLimits::default())
        })
        .unwrap_or_else(|c| Err(c.detail))
    }
}

impl BrowserApp {
    /// Whether this window runs page scripts (on unless `--no-js` or
    /// `COGGG_NO_JS=1`).
    pub fn set_javascript(&mut self, on: bool) {
        self.javascript = on;
        // With scripts off, pages don't download them either (2.0.1).
        self.fetcher.set_scripts_enabled(on);
    }

    pub fn javascript_enabled(&self) -> bool {
        self.javascript
    }

    /// Console output and errors of the current page's scripts.
    pub fn script_console(&self) -> (Vec<String>, Vec<String>) {
        match &self.script {
            Some(s) => (s.console.clone(), s.errors.clone()),
            None => (Vec::new(), Vec::new()),
        }
    }

    pub(crate) fn script_now_ms(&self) -> f64 {
        self.script_clock.elapsed().as_secs_f64() * 1000.0 + self.script_clock_offset
    }

    /// Move the page's clock forward without waiting (headless runs and
    /// tests), then run the timers that became due.
    pub fn advance_script_clock(&mut self, ms: f64) {
        self.script_clock_offset += ms;
        self.run_page_scripts();
    }

    /// Bring the clock of the page's animations up to date before its
    /// styles are worked out.
    pub(crate) fn sync_clock(&self) {
        if let Some(p) = &self.page {
            p.styled.doc.motion.lock().at_least(self.script_now_ms());
        }
    }

    /// When the page wants its next frame, on its clock: because something
    /// in it moves, or its scripts asked.
    fn frame_due(&mut self, now: f64) -> Option<f64> {
        let p = self.page.as_ref()?;
        // What isn't laid out yet can't begin to move.
        let begins = p.styled.moves() && self.rendering.is_none();
        let (moves, news) = {
            let m = p.styled.doc.motion.lock();
            (m.waits(), m.next_news(false).is_none())
        };
        let away = self.away;
        let wish = self.script.as_mut().map(|s| s.frame_wish(away));
        let wish = wish.unwrap_or_default();
        let moves = moves || wish.motion;
        if begins || self.glide.is_some() || wish.next || (moves && (news || self.rest.is_none())) {
            // The clock begins anew with each page.
            let begun = now < self.last_frame;
            return Some(if begun {
                now
            } else {
                self.last_frame + FRAME_MS
            });
        }
        let (end, round) = self.rest.filter(|_| moves)?;
        Some(if wish.rounds { round } else { end }).filter(|t| t.is_finite())
    }

    /// Animations go on, and scripts that wait for the next frame have
    /// their turn.
    fn run_frame(&mut self) {
        let now = self.script_now_ms();
        if now < self.last_frame + FRAME_MS - 0.5 && now >= self.last_frame {
            return;
        }
        if self.frame_due(now).is_none_or(|t| t > now + 0.5) {
            return;
        }
        self.last_frame = now;
        self.glide_on(now);
        let _ = self.rendering();
        self.frames_see_view();
        self.rest = None;
        let moved = self.tick(now);
        let news = self.page.as_ref();
        let news = news.is_some_and(|p| p.styled.doc.motion.lock().has_news());
        let away = self.away;
        let wish = self.script.as_mut().map(|s| s.frame_wish(away));
        match wish {
            Some(w) if news || w.next || w.motion => {
                if let Some(out) = self.with_scripts(|ps, doc, env| ps.frame(doc, env)) {
                    self.apply_script_outcome(out);
                }
            }
            _ => {
                if let Some(p) = self.page.as_ref().filter(|_| news) {
                    // Nobody listens.
                    p.styled.doc.motion.lock().take_notices();
                }
            }
        }
        self.rest = self.find_rest();
        if moved && self.rest.is_none() {
            self.changed();
        }
    }

    /// Bring the page to where its animations are at `now`. Whether that
    /// changed anything.
    fn tick(&mut self, now: f64) -> bool {
        if let Some(p) = &self.page {
            p.styled.doc.motion.lock().tick(now);
        }
        self.move_page()
    }

    /// Until when no frames are needed, as nobody can see what moves.
    fn find_rest(&self) -> Option<(f64, f64)> {
        let p = self.page.as_ref()?;
        let next = {
            let m = p.styled.doc.motion.lock();
            if !m.runs() {
                return None;
            }
            (m.next_news(false)?, m.next_news(true)?)
        };
        let seen = self.seen_rect();
        if self.away || seen.width <= 0.0 || seen.height <= 0.0 {
            return Some(next);
        }
        let (_, r) = self
            .rendering
            .as_ref()
            .filter(|_| p.restyle_due.is_none())?;
        let (z, page) = (self.zoom, self.view_rect());
        let view = Rect::new(
            seen.x / z - page.x + self.scroll_x,
            seen.y / z - page.y + self.scroll_y,
            seen.width / z,
            seen.height / z,
        );
        p.styled.moves_unseen(r, view).then_some(next)
    }

    /// The page is shown now, or it isn't any more.
    pub fn set_away(&mut self, away: bool) {
        if std::mem::replace(&mut self.away, away) == away {
            return;
        }
        self.changed();
        self.guest_placed();
        for n in self.all_scripts() {
            self.as_script(n, |app| {
                if let Some(out) = app.with_scripts(|ps, doc, env| ps.shown(doc, env)) {
                    app.apply_script_outcome(out);
                }
            });
        }
        // So do the frames in it: behind another tab they get no turn.
        let frames: Vec<NodeId> = self.frames.iter().map(|f| f.node).collect();
        for n in frames {
            self.with_frame(n, |app| app.set_away(away));
        }
    }

    /// Bring what is shown to where animations are now.
    /// Whether that changed anything.
    pub(crate) fn move_page(&mut self) -> bool {
        let (Some((_, r)), Some(p)) = (&mut self.rendering, &mut self.page) else {
            return false;
        };
        if p.restyle_due.is_some() {
            // All is worked out anew anyway.
            return false;
        }
        let url = p.url.clone();
        let fonts = &*self.fonts;
        let moved =
            coggg_browser::crash::guard("animating the page", Some(&url), || p.animate(r, fonts));
        let moved = moved.is_ok_and(|m| m != coggg_engine::style::Moved::Nothing);
        if moved {
            self.text_map = Some(coggg_engine::textmap::TextOf::new(&r.layout));
            self.layout_serial += 1;
        }
        moved
    }

    fn script_env(&mut self) -> Env {
        let view = self.view_rect();
        let laid_out = self.rendering.is_some();
        if let Some((_, r)) = &self.rendering {
            if self.geometry.as_ref().map(|g| g.0) != Some(self.layout_serial) {
                self.geometry = Some((self.layout_serial, Rc::new(Geometry::of(r))));
            }
        }
        let geometry = self.geometry.as_ref().map(|g| g.1.clone());
        let page = self.page.as_ref();
        Env {
            url: page.map(address_of).unwrap_or_default(),
            by_hand: self.by_hand(),
            touched: self.may_sound(),
            // Elements in frames can't fill the screen yet.
            no_full: self.within.is_some(),
            away: self.away,
            mute: !self.javascript,
            origin: page.map(|p| self.origin_of(&p.url)).unwrap_or_default(),
            viewport: (view.width, view.height),
            ratio: (self.scale * self.zoom) as f64,
            scroll_y: self.scroll_y,
            scroll_x: self.scroll_x,
            styles: match &geometry {
                Some(g) if laid_out => Some(g.styles.clone()),
                _ => page.map(|p| p.styled.styles.clone()),
            },
            geometry,
            laid_out,
            new_rules: page.is_some_and(|p| p.restyle_due == Some(true)),
            restyle_due: page.is_some_and(|p| p.restyle_due.is_some()),
            measure: None,
            near: None,
            looks: None,
            letters: Some(coggg_script::Letters(self.fonts.clone())),
            load: None,
            ask: self.hands(),
            db: self.keeper(),
            base: page
                .filter(|p| p.alias.is_some())
                .map(|p| p.base_url().to_string()),
            referrer: page.map(|p| p.referrer.clone()).unwrap_or_default(),
            cookie: page.map_or(String::new(), |p| self.fetcher.script_cookies(&p.url)),
            now_ms: self.script_now_ms(),
            focus: self
                .control_focus
                .as_ref()
                .map(|f| f.node)
                .or(self.script_focus),
            caret: self.field_selection(),
            history_state: self.nav.history.state().map(str::to_string),
            history_length: self.nav.history.entries().len(),
        }
    }

    /// Lend the page to its scripts for `f`.
    pub(crate) fn with_scripts<R>(
        &mut self,
        f: impl FnOnce(&mut PageScript, &mut Document, Env) -> R,
    ) -> Option<R> {
        // A page in a frame has to know how large it is.
        if self.frames_placed.is_none() && self.script.is_some() {
            self.place_frames();
        }
        // What nobody could see has to be in its place for scripts.
        let now = self.script_now_ms();
        if self.rest.is_some() && self.script.is_some() && now >= self.last_frame + FRAME_MS {
            self.last_frame = now;
            self.tick(now);
        }
        let maker = self.maker()?;
        let mut lent = self.lend()?;
        let frames = Rc::new(RefCell::new(std::mem::take(&mut self.frames)));
        let mut env = std::mem::take(&mut lent.env);
        let siblings = Rc::new(RefCell::new(self.siblings(&env)));
        env.near = self.around(maker, &frames, lent.script.agent().clone(), &siblings);
        let tab = match self.host_tab {
            0 => self.tab_id,
            n => n,
        };
        let working = crate::room::watch::begin(tab);
        let r = f(&mut lent.script, &mut lent.doc, env);
        drop(working);
        self.siblings_back(std::mem::take(&mut *siblings.borrow_mut()));
        self.frames = std::mem::take(&mut *frames.borrow_mut());
        self.take_back(lent);
        self.settle();
        Some(r)
    }

    /// Give the page out of hand, with all its scripts want to know of it.
    pub(crate) fn lend(&mut self) -> Option<Lent> {
        self.script.as_ref()?;
        self.page.as_ref()?;
        // For `matches(":hover")` and the styles that go with it.
        self.sync_dynamic_state();
        let mut env = self.script_env();
        let mut page = self.page.take()?;
        let doc = std::mem::take(&mut page.styled.doc);
        let url = page.url.clone();
        let (view, fonts) = (env.viewport, self.fonts.clone());
        // The rest of the page waits here, in case a script measures.
        let bench: Bench = Rc::new(RefCell::new((page, None)));
        let rest = bench.clone();
        env.looks = Some(coggg_script::LooksOf(Rc::new(PageLooks {
            bench: bench.clone(),
            fonts: self.fonts.clone(),
            url: url.clone(),
        })));
        self.measured = None;
        let (clock, offset) = (self.script_clock, self.script_clock_offset);
        env.measure = Some(Measure(Rc::new(move |doc: &mut Document| {
            let now = clock.elapsed().as_secs_f64() * 1000.0 + offset;
            doc.motion.lock().at_least(now);
            let mut bench = rest.borrow_mut();
            let (page, last) = &mut *bench;
            std::mem::swap(&mut page.styled.doc, doc);
            page.styled.viewport_height = view.1;
            let laid = coggg_browser::crash::guard("measuring for a script", Some(&url), || {
                page.styled.begin();
                page.styled.restyle();
                page.render(view.0, &*fonts)
            });
            std::mem::swap(&mut page.styled.doc, doc);
            let laid = laid.ok()?;
            let geometry = Geometry::of(&laid);
            *last = Some((view.0, laid));
            Some(geometry)
        })));
        let script = self.script.take()?;
        self.bench = Some(bench);
        self.lent_env = (!self.worlds.is_empty()).then(|| env.clone());
        Some(Lent { script, doc, env })
    }

    pub(crate) fn take_back(&mut self, lent: Lent) {
        let Lent { script, doc, env } = lent;
        // The scripts' side of it is gone with this.
        drop(env);
        self.lent_env = None;
        self.script = Some(script);
        let bench = self.bench.take().and_then(Rc::into_inner);
        let Some((mut page, last)) = bench.map(RefCell::into_inner) else {
            return;
        };
        page.styled.doc = doc;
        self.page = Some(page);
        self.measured = last;
    }

    /// The page was just shown: run its scripts, then `DOMContentLoaded`
    /// and `load`.
    pub(crate) fn start_page_scripts(&mut self) {
        self.script = None;
        self.marks = Default::default();
        self.worlds.clear();
        self.front = None;
        self.script_navigations = 0;
        self.told_images.clear();
        self.images_news = false;
        self.crew = None;
        self.drop_films();
        let view = self.view_rect();
        self.told = ((self.scroll_x, self.scroll_y), view.width, view.height);
        let Some(page) = self.page.as_ref() else {
            return;
        };
        // Without scripts there may still be films, and their controls.
        let filmed = page.styled.doc.filmed;
        // And there may be something to edit.
        let edited = page.styled.doc.nodes.iter().any(|n| match &n.data {
            coggg_engine::dom::NodeData::Element(e) => e.attr("contenteditable").is_some(),
            _ => false,
        });
        let filmed = filmed || edited;
        if !self.javascript && !filmed {
            return;
        }
        if page.is_error() || page.download.is_some() {
            return;
        }
        let has_inline_handlers = page.styled.doc.nodes.iter().any(|n| match &n.data {
            coggg_engine::dom::NodeData::Element(e) => {
                e.attrs.iter().any(|(k, _)| k.starts_with("on"))
            }
            _ => false,
        });
        let has_inline_handlers = has_inline_handlers && self.javascript;
        let quiet =
            page.scripts.is_empty() && page.modules.is_empty() && !has_inline_handlers && !filmed;
        let contents = self.contents();
        self.add_styles(&contents);
        if !contents.is_empty() {
            // They may ask about the tab at once.
            self.sync_extensions();
        }
        let scripts = contents.iter().any(|c| !c.1.js.is_empty());
        if quiet && !scripts {
            self.tell_navigation(&STAGES);
            return;
        }
        let Some(page) = self.page.as_ref() else {
            return;
        };
        let mute = !self.javascript;
        let own = page.scripts.iter().filter(|_| !mute);
        let sources: Vec<ScriptSource> = own
            .map(|s| ScriptSource {
                node: Some(s.node),
                url: s.url.clone(),
                text: s.text.clone(),
            })
            .collect();
        let modules = coggg_script::PageModules {
            base: page.base_url().to_string(),
            import_map: page.import_map.clone(),
            list: page
                .modules
                .iter()
                .filter(|_| !mute)
                .map(|m| coggg_script::ModuleSource {
                    node: m.node,
                    src: m.src.as_ref().map(|u| u.to_string()),
                    text: m.text.clone(),
                })
                .collect(),
        };
        self.script_clock = Instant::now();
        self.script_clock_offset = 0.0;
        self.rest = None;
        let url = page.url.clone();
        let pictures = page.images.pending() > 0;
        let mut ps = self.new_script(&url);
        ps.hold_load(pictures || scripts || self.frames_pending());
        self.new_crew(url);
        self.script = Some(ps);
        self.begin_extension_page();
        self.tell_navigation(&STAGES[..2]);
        self.run_contents(&contents, When::Start);
        let out = self.with_scripts(|ps, doc, env| ps.run_page(doc, env, &sources, &modules));
        let Some(mut out) = out else { return };
        // A page that goes elsewhere while it loads was only on the way.
        if let Some((_, replace)) = &mut out.navigate {
            *replace = true;
        }
        let serial = self.page_serial;
        self.apply_script_outcome(out);
        self.run_contents(&contents, When::End);
        self.run_contents(&contents, When::Idle);
        if serial != self.page_serial {
            return;
        }
        // It is loaded only once these have run.
        self.images_news |= scripts;
        self.tell_navigation(&STAGES[2..]);
        // The page's own `<link>` elements: their files are here already.
        let Some(page) = self.page.as_ref() else {
            return;
        };
        let rel = |n: NodeId, r: &str| {
            let rel = page.styled.doc.element(n).and_then(|e| e.attr("rel"));
            rel.is_some_and(|v| {
                v.split_ascii_whitespace()
                    .any(|w| w.eq_ignore_ascii_case(r))
            })
        };
        let links: Vec<(NodeId, &str)> = page
            .styled
            .doc
            .find_shown("link")
            .into_iter()
            .filter_map(|n| {
                let loaded = page.styled.has_link_sheet(n) || rel(n, "preload");
                (loaded || rel(n, "stylesheet"))
                    .then_some((n, if loaded { "load" } else { "error" }))
            })
            .take(100)
            .collect();
        for (n, kind) in links {
            self.tell(n, kind);
        }
    }

    /// Whether the page's scripts wait for any of these kinds of events.
    pub(crate) fn script_wants(&mut self, kinds: &str) -> bool {
        self.with_scripts(|ps, doc, env| ps.wants(doc, env, kinds))
            .unwrap_or(false)
    }

    /// Tell them where the mouse is.
    pub(crate) fn script_pointer(&mut self, node: Option<NodeId>, init: EventInit) {
        if self.telling >= MOST_AT_ONCE {
            return;
        }
        self.telling += 1;
        let out = self.with_scripts(|ps, doc, env| ps.pointer(doc, env, node, &init));
        if let Some(out) = out {
            self.apply_script_outcome(out);
        }
        self.telling -= 1;
    }

    /// Whether scripts wait for an event of the window itself.
    fn window_hears(&mut self, kind: &str) -> bool {
        self.with_scripts(|ps, doc, env| ps.window_listens(doc, env, kind))
            .unwrap_or(false)
    }

    /// An event of the window itself.
    pub(crate) fn window_event(&mut self, kind: &str) {
        if !self.window_hears(kind) {
            return;
        }
        let out = self.with_scripts(|ps, doc, env| ps.window_event(doc, env, kind));
        if let Some(out) = out {
            self.apply_script_outcome(out);
        }
    }

    /// Dispatch a DOM event to the page's scripts. Returns true when the
    /// page called `preventDefault()`.
    pub(crate) fn script_event(&mut self, node: NodeId, kind: &str, init: EventInit) -> bool {
        if self.script.is_none() || self.telling >= MOST_AT_ONCE {
            return false;
        }
        let out = self.with_scripts(|ps, doc, env| {
            (node.0 < doc.nodes.len()).then(|| ps.dispatch(doc, env, node, kind, &init))
        });
        let Some(out) = out.flatten() else {
            return false;
        };
        let prevented = out.default_prevented;
        self.telling += 1;
        self.apply_script_outcome(out);
        self.telling -= 1;
        prevented
    }

    /// Somebody copies, cuts or pastes: the page hears of it first. True if it
    /// does that itself.
    pub(crate) fn script_clip(&mut self, kind: &str, pasted: &str) -> bool {
        self.script_clip_with(kind, pasted, "")
    }

    /// Dialogs and popovers opened or closed.
    pub(crate) fn script_opened(&mut self, changes: &[coggg_engine::top::Change]) {
        if self.script.is_none() || self.telling >= MOST_AT_ONCE {
            return;
        }
        let out = self.with_scripts(|ps, doc, env| ps.opened(doc, env, changes));
        let Some(out) = out else { return };
        self.telling += 1;
        self.apply_script_outcome(out);
        self.telling -= 1;
    }

    /// The page moved within itself: `popstate` and `hashchange`.
    pub(crate) fn script_moved(&mut self, from: &str) {
        if self.script.is_none() || self.telling >= MOST_AT_ONCE {
            return;
        }
        let out = self.with_scripts(|ps, doc, env| ps.moved(doc, env, from));
        let Some(out) = out else { return };
        self.telling += 1;
        self.apply_script_outcome(out);
        self.telling -= 1;
    }

    /// What the page's scripts do by themselves: timers that are due, and
    /// `scroll` and `resize` events when the page moved or its view changed
    /// size. The host then has to look for new work, as after input.
    pub fn run_page_scripts(&mut self) {
        self.mind_rooms();
        if std::mem::take(&mut self.print_later) {
            self.print_page(false);
        }
        self.run_script_timers();
        let nodes: Vec<NodeId> = self.frames.iter().map(|f| f.node).collect();
        if !nodes.is_empty() {
            self.place_frames();
        }
        let away = self.away;
        for n in nodes {
            self.with_frame(n, |app| {
                app.set_away(away);
                app.run_page_scripts()
            });
        }
        self.tell_view();
    }

    /// Pages in frames whose size or place changed are told before the
    /// page around them has its frame (HTML: the resize steps of all
    /// documents come before their animation frame callbacks).
    fn frames_see_view(&mut self) {
        if self.frames.is_empty() {
            return;
        }
        self.place_frames();
        let nodes: Vec<NodeId> = self.frames.iter().map(|f| f.node).collect();
        for n in nodes {
            self.with_frame(n, |app| {
                app.frames_see_view();
                app.tell_view();
            });
        }
    }

    /// `scroll` and `resize` events, when the page moved or its view
    /// changed size since it was last told.
    fn tell_view(&mut self) {
        let view = self.view_rect();
        let now = ((self.scroll_x, self.scroll_y), view.width, view.height);
        let was = std::mem::replace(&mut self.told, now);
        self.tell_scrolled();
        if self.script.is_none() || self.page.is_none() || was == now {
            return;
        }
        let kinds = [
            ("resize", (was.1, was.2) != (now.1, now.2)),
            ("scroll", was.0 != now.0),
        ];
        for (kind, _) in kinds.into_iter().filter(|k| k.1) {
            if !self.window_hears(kind) {
                continue;
            }
            // Sizes and places as they are now.
            let _ = self.rendering();
            let out = self.with_scripts(|ps, doc, env| ps.window_event(doc, env, kind));
            let Some(out) = out else { return };
            self.apply_script_outcome(out);
        }
    }

    /// Tell scripts which boxes in the page were scrolled.
    fn tell_scrolled(&mut self) {
        let Some(page) = self.page.as_mut().filter(|_| self.script.is_some()) else {
            return;
        };
        let moved = page.styled.doc.newly_scrolled();
        if moved.is_empty() || !self.script.as_mut().is_some_and(|s| s.has_listeners()) {
            return;
        }
        let out = self.with_scripts(|ps, doc, env| ps.scrolled(doc, env, &moved));
        if let Some(out) = out {
            self.apply_script_outcome(out);
        }
    }

    /// Whether the page shown wants something fetched.
    pub fn has_work(&self) -> bool {
        self.pending_fetch.is_some()
            || self.images_news
            || self.pending_images.is_some()
            || !self.pending_fonts.is_empty()
            || !self.script_jobs.is_empty()
            || !self.script_fetches.is_empty()
            || self.frames.iter().any(|f| f.app.has_work())
    }

    /// Run the page's timers that are due.
    pub fn run_script_timers(&mut self) {
        self.follow_refresh();
        if std::mem::take(&mut self.images_news) {
            self.tell_images();
        }
        for n in self.all_scripts() {
            self.as_script(n, |app| {
                let next = app.script.as_mut().and_then(|s| s.next_timer());
                if next.is_none_or(|t| t > app.script_now_ms()) {
                    return;
                }
                if let Some(out) = app.with_scripts(|ps, doc, env| ps.run_timers(doc, env)) {
                    app.apply_script_outcome(out);
                }
            });
        }
        self.run_frame();
    }

    /// Whether the page's scripts have more to do at once, not at a time.
    pub fn scripts_busy(&mut self) -> bool {
        let worlds = self.worlds.iter_mut().map(|w| &mut w.script);
        let mut all = worlds.chain([&mut self.script]);
        all.any(|s| s.as_mut().is_some_and(|s| s.busy()))
            || self.frames.iter_mut().any(|f| f.app.scripts_busy())
    }

    /// Whether a page in a frame has to be told that its files are here.
    fn frames_have_news(&self) -> bool {
        let news = |a: &BrowserApp| a.images_news && a.script.is_some();
        self.frames
            .iter()
            .any(|f| news(&f.app) || f.app.frames_have_news())
    }

    /// When the page's next timer is due.
    pub fn next_script_timer_in(&mut self) -> Option<Duration> {
        let now = self.script_now_ms();
        let worlds = self.worlds.iter_mut().map(|w| &mut w.script);
        let all = worlds.chain([&mut self.script]).flatten();
        let timer = all.filter_map(|s| s.next_timer()).min_by(f64::total_cmp);
        let frame = self.frame_due(now);
        let timer = timer.into_iter().chain(frame).min_by(f64::total_cmp);
        let timer = timer.map(|t| Duration::from_micros(((t - now).max(0.0) * 1e3) as u64));
        // The page may also be about to go elsewhere by itself.
        let refresh = self.refresh_in().filter(|_| self.loading.is_none());
        if (self.images_news && self.script.is_some()) || self.frames_have_news() {
            return Some(Duration::ZERO);
        }
        let theirs = self.frames.iter_mut();
        let theirs = theirs.filter_map(|f| f.app.next_script_timer_in());
        theirs.chain(timer).chain(refresh).min()
    }

    /// The next script the page inserted with `src`, to fetch.
    pub fn take_script_job(&mut self) -> Option<ScriptJob> {
        let first = |v: &mut Vec<ScriptJob>| (!v.is_empty()).then(|| v.remove(0));
        self.take_from(&mut |app| first(&mut app.script_jobs), &mut |t| {
            first(&mut t.script_jobs)
        })
    }

    /// A script or style sheet the page inserted finished loading.
    pub fn finish_script(&mut self, job: &ScriptJob, file: ScriptFile) {
        if job.generation != self.page_generation {
            self.elsewhere(Whose::Page(job.generation), |app| {
                app.finish_script(job, file)
            });
            return;
        }
        if job.scripts != self.window.0 && self.front.is_none() {
            self.as_script(job.scripts, |app| app.finish_script(job, file));
            return;
        }
        if self.script.is_none() {
            return;
        }
        if job.kind == ScriptJobKind::Module {
            let file = file.map(|(u, t)| (u.to_string(), t));
            let address = job.url.as_str();
            let out = self.with_scripts(|ps, doc, env| ps.module_arrived(doc, env, address, file));
            let Some(out) = out else { return };
            self.apply_script_outcome(out);
            // The pictures may have come before the last module did.
            self.images_news |= self.script.as_ref().is_some_and(|s| s.waits_for_files());
            self.note_empty_page();
            return;
        }
        let sheet = job.kind == ScriptJobKind::Sheet;
        let (url, text) = match file {
            Ok(f) => f,
            Err(e) => {
                if let Some(p) = self.page.as_mut() {
                    let what = if sheet { "style sheet" } else { "script" };
                    p.sheet_log
                        .push(format!("Could not load {what} {}: {e}", job.url));
                }
                if let Some(n) = job.node {
                    self.tell(n, "error");
                }
                return;
            }
        };
        if let (true, Some(node)) = (sheet, job.node) {
            if let Some(p) = self.page.as_mut() {
                let label = job.url.path_segments().and_then(|mut s| s.next_back());
                let label = label.filter(|l| !l.is_empty()).unwrap_or(job.url.as_str());
                p.sheet_log.push(format!("Loaded style sheet {}", job.url));
                p.styled.add_link_sheet(
                    node,
                    coggg_engine::css::parse_stylesheet(
                        &text,
                        coggg_engine::css::Origin::Author,
                        label,
                        Some(url.as_str()),
                    ),
                );
                p.restyle_due = Some(true);
                self.rendering = None;
                self.text_map = None;
            }
            self.tell(node, "load");
            return;
        }
        let source = ScriptSource {
            node: job.node,
            url: Some(job.url.to_string()),
            text,
        };
        let out = self.with_scripts(|ps, doc, env| ps.run_more(doc, env, &[source]));
        let Some(out) = out else { return };
        self.apply_script_outcome(out);
        if let Some(n) = job.node {
            self.tell(n, "load");
        }
    }

    /// Say so when a page shows nothing because its scripts failed.
    pub(crate) fn note_empty_page(&mut self) {
        let (Some(page), None) = (&self.page, &self.loading) else {
            return;
        };
        let failed = match &self.script {
            Some(s) if s.waits_for_modules() => return,
            Some(s) => s.errors.last(),
            None => None,
        };
        if let Some(e) = failed.filter(|_| !page.is_error() && page.is_empty()) {
            let e: String = e.chars().take(160).collect();
            self.status_message = Some(format!("This page is empty: its script failed ({e})"));
        }
    }

    /// Tell the page that `node`'s file arrived (`load`) or didn't
    /// (`error`), if it asked to know.
    pub(crate) fn tell(&mut self, node: NodeId, kind: &str) {
        let listens = self.with_scripts(|ps, doc, env| ps.listens(doc, env, node, kind));
        if listens == Some(true) {
            self.script_event(node, kind, EventInit::default());
        }
    }

    /// Fetch what a [`ScriptJob`] asks for.
    pub fn fetch_script_job(fetcher: &coggg_browser::Fetcher, job: &ScriptJob) -> ScriptFile {
        let fetcher = &fetcher.on_behalf(&job.behalf);
        let opts = coggg_browser::FetchOptions {
            first_party: Some(job.page_url.clone()),
            encoding: job.encoding,
            own: job.own.clone(),
            ..Default::default()
        };
        if job.kind == ScriptJobKind::Sheet {
            let text = fetcher.fetch_stylesheet_with(&job.url, &opts);
            text.map(|t| (job.url.clone(), t))
        } else {
            fetcher.fetch_script_at(&job.url, &opts)
        }
        .map_err(|e| e.to_string())
    }

    /// The next network request a page script made.
    pub fn take_script_fetch(&mut self) -> Option<ScriptFetchJob> {
        let first = |v: &mut Vec<ScriptFetchJob>| (!v.is_empty()).then(|| v.remove(0));
        self.take_from(&mut |app| first(&mut app.script_fetches), &mut |t| {
            first(&mut t.script_fetches)
        })
    }

    /// A page script's network request finished.
    pub fn finish_script_fetch(
        &mut self,
        job: &ScriptFetchJob,
        reply: Result<ScriptResponse, String>,
    ) {
        let parts = match reply {
            Ok(mut r) => {
                let body = std::mem::take(&mut r.body);
                vec![ScriptPart::Head(r), ScriptPart::Body(body), ScriptPart::End]
            }
            Err(e) => vec![ScriptPart::Failed(e)],
        };
        self.script_fetch_parts(job, parts);
    }

    /// Something of the answer to a page script's network request arrived.
    pub fn script_fetch_parts(&mut self, job: &ScriptFetchJob, parts: Vec<ScriptPart>) {
        if job.generation != self.page_generation {
            self.elsewhere(Whose::Page(job.generation), |app| {
                app.script_fetch_parts(job, parts)
            });
            return;
        }
        if job.scripts != self.window.0 && self.front.is_none() {
            self.as_script(job.scripts, |app| app.script_fetch_parts(job, parts));
            return;
        }
        if self.script.is_none() || self.page.is_none() || job.stop.load(Ordering::Relaxed) {
            return;
        }
        let empty = |p: &ScriptPart| matches!(p, ScriptPart::Body(b) if b.is_empty());
        let parts = parts.into_iter().filter(|p| !empty(p));
        let parts: Vec<FetchPart> = parts.map(crate::crew::part_of).collect();
        if matches!(parts.last(), Some(FetchPart::End | FetchPart::Failed(_))) {
            self.script_running.retain(|(id, _)| *id != job.id);
        }
        let out = self.with_scripts(|ps, doc, env| ps.fetch_parts(doc, env, job.id, &parts));
        if let Some(out) = out {
            self.apply_script_outcome(out);
        }
    }

    /// Nobody waits for the page's network requests any more.
    pub(crate) fn drop_script_fetches(&mut self) {
        self.script_fetches.clear();
        stop_all(&mut self.script_running);
    }

    /// Let the page's scripts take only so long (tests).
    pub fn set_script_patience(&mut self, most: Duration) {
        if let Some(s) = self.script.as_mut() {
            s.set_time_limits(most, most);
        }
    }

    /// Evaluate JavaScript on the current page (headless `--eval`).
    pub fn eval_script(&mut self, code: &str) -> String {
        if self.page.is_none() {
            return String::new();
        }
        if self.script.is_none() {
            self.script_clock = Instant::now();
            if let Some(u) = self.page.as_ref().map(|p| p.url.clone()) {
                self.script = Some(self.new_script(&u));
                self.new_crew(u);
            }
        }
        let done = self.with_scripts(|ps, doc, env| ps.eval(doc, env, code));
        let Some((text, out)) = done else {
            return String::new();
        };
        self.apply_script_outcome(out);
        text
    }

    /// Bring styles up to date with what scripts did since the last time,
    /// however many of them it were.
    pub fn catch_up(&mut self) {
        if std::mem::take(&mut self.print_later) {
            self.print_page(false);
        }
        let Some(page) = self.page.as_mut() else {
            return;
        };
        if page.restyle_due.take().is_some() {
            let now = self.script_clock.elapsed().as_secs_f64() * 1000.0;
            let mut motion = page.styled.doc.motion.lock();
            motion.at_least(now + self.script_clock_offset);
            drop(motion);
            page.styled.restyle();
            self.rendering = None;
            self.text_map = None;
            self.plan_page();
        }
    }

    /// Tell the page's scripts of pictures that are here, or won't come; and,
    /// once that is all of them, that the page is loaded.
    pub(crate) fn tell_images(&mut self) {
        if self.script.is_none() {
            return;
        }
        let Some(page) = self.page.as_ref() else {
            return;
        };
        let mut news: Vec<(NodeId, String, bool)> = page
            .images
            .entries
            .iter()
            .filter(|(_, e)| e.status != ImageStatus::Pending && !e.src.is_empty())
            .filter(|(n, e)| self.told_images.get(n) != Some(&e.src))
            .map(|(n, e)| {
                let here = matches!(e.status, ImageStatus::Loaded(_));
                (*n, e.src.clone(), here)
            })
            .collect();
        news.sort_by_key(|n| n.0 .0);
        let page_was = self.page_serial;
        for (n, src, here) in news {
            self.told_images.insert(n, src);
            self.tell(n, if here { "load" } else { "error" });
            if self.page_serial != page_was {
                return;
            }
        }
        let waits = self.script.as_ref().is_some_and(|s| s.waits_for_files());
        let page = self.page.as_ref();
        let here = page.is_some_and(|p| p.images.pending() == 0) && !self.frames_pending();
        if waits && here {
            if let Some(out) = self.with_scripts(|ps, doc, env| ps.files_done(doc, env)) {
                self.apply_script_outcome(out);
            }
        }
    }

    /// Choose the page's pictures again if its window has changed (3.9).
    pub(crate) fn choose_pictures(&mut self) {
        let r = self.view_rect();
        let now = coggg_engine::choice::View {
            width: r.width,
            height: r.height,
            ratio: self.scale * self.zoom,
        };
        let Some(page) = self.page.as_mut().filter(|p| p.view != now) else {
            return;
        };
        let finer = page.view.ratio < now.ratio;
        page.view = now;
        if coggg_browser::images::has_choices(page) {
            self.plan_page();
        } else if finer && !page.images.drawings.is_empty() {
            // Drawings may need more pixels.
            self.rendering = None;
        }
    }

    /// Ask for the pictures and fonts the page has come to need.
    fn plan_page(&mut self) {
        let Some(page) = self.page.as_mut() else {
            return;
        };
        let (mut images, requests) = coggg_browser::images::plan_images(page);
        for e in images.all_mut() {
            if let Some(old) = page
                .images
                .all()
                .find(|o| o.url.is_some() && o.url == e.url && o.status != ImageStatus::Pending)
            {
                e.status = old.status.clone();
            }
        }
        let loaded: std::collections::HashSet<String> =
            page.images.all().filter_map(|o| o.url.clone()).collect();
        page.images = images;
        let new_jobs: Vec<ImageRequest> = requests
            .into_iter()
            .filter(|r| !loaded.contains(r.url.as_str()))
            .collect();
        if !new_jobs.is_empty() {
            let generation = self.page_generation;
            match &mut self.pending_images {
                Some((g, jobs, _)) if *g == generation => jobs.extend(new_jobs),
                _ => self.pending_images = Some((generation, new_jobs, false)),
            }
        }
        self.plan_fonts();
    }

    pub(crate) fn apply_script_outcome(&mut self, mut out: Outcome) {
        let stopped = self.script.as_ref().is_some_and(|s| s.stopped());
        let whose = self.in_front();
        let behalf = self.behalf();
        if stopped || !out.looks_the_same() {
            self.changed();
        }
        let Some(page) = self.page.as_mut() else {
            return;
        };
        let page_url = page.url.clone();
        if stopped {
            self.script_jobs.clear();
            self.script_fetches.clear();
            stop_all(&mut self.script_running);
            self.status_message = Some(
                "This page's scripts took too long or too much memory and were stopped · Reload to try again".into(),
            );
        }
        for c in &out.set_cookies {
            self.fetcher.set_script_cookie(&page_url, c);
        }
        if !out.errors.is_empty() {
            for e in &out.errors {
                page.sheet_log.push(format!("Script error: {e}"));
            }
        }
        if out.mutated {
            // New title, new styles and layout, and any new images.
            if let Some(t) = page.styled.doc.title() {
                page.title = t;
            }
            page.restyle_due = Some(out.new_rules || page.restyle_due == Some(true));
            self.rendering = None;
            self.text_map = None;
        }
        // The script measured the page last thing: that layout stands.
        if let Some(r) = self.measured.take().filter(|_| out.laid_out) {
            page.restyle_due = None;
            let before = page.images.clone();
            self.plan_page();
            let page = self.page.as_mut();
            // New pictures, such as drawings, are not in it yet.
            if page.is_some_and(|p| p.fits(&r.1) && p.images.shows_the_same(&before)) {
                self.text_map = Some(TextOf::new(&r.1.layout));
                self.rendering = Some(r);
                self.layout_serial += 1;
            }
        }
        if out.mutated {
            self.sync_frames();
            self.tell_frames();
        }
        if !out.images.is_empty() {
            for n in &out.images {
                self.told_images.remove(n);
            }
            self.plan_page();
            self.images_news = true;
        }
        if out.stored {
            self.fetcher.storage_changed_in(&page_url, self.tab_id);
        }
        if let Some(on) = out.fullscreen {
            self.page_full_changed(on);
        }
        if let Some(node) = out.pick_files {
            self.choose_files(node);
        }
        if out.print {
            self.print_later = true;
        }
        if let Some(text) = &out.copy {
            if self.by_hand() {
                match &out.copy_html {
                    Some(html) => self.clipboard.set_html(html, text),
                    None => self.clipboard.set_text(text),
                };
            }
        }
        self.take_marks(&mut out);
        if out.moved && !out.mutated {
            self.move_page();
        }
        if out.painted {
            let wants = |p: &Page| p.styled.canvas_wants_fonts();
            if self.page.as_ref().is_some_and(wants) {
                self.plan_fonts();
            }
        }
        for m in &out.moves {
            let Ok(u) = Url::parse(&m.url) else { continue };
            // Never another site's address, whatever the page says.
            if u.site() != page_url.site() || (u.scheme() == "file" && u.path() != page_url.path())
            {
                continue;
            }
            self.remember_scroll();
            if m.push {
                self.nav.history.push_within(u.clone(), m.state.clone());
            } else {
                self.nav.history.replace_within(u.clone(), m.state.clone());
            }
            if m.jump {
                self.pending_fragment = u.fragment().map(str::to_string);
            }
            if !self.address.focused {
                self.address.set_text(u.as_str());
            }
            if let Some(p) = self.page.as_mut() {
                p.styled.doc.address = coggg_browser::before_hash(&u);
                p.url = u;
            }
        }
        self.apply_fragment(true);
        if let Some(y) = out.scroll_to {
            self.scroll_y = y;
            self.clamp_scroll();
        }
        if let Some(x) = out.scroll_to_x {
            self.scroll_x = x;
            self.clamp_scroll();
        }
        let quiet = self.within.as_ref().is_some_and(|w| !w.may.dialogs);
        if let Some(m) = out.alerts.last().filter(|_| !quiet) {
            self.status_message = Some(format!("The page says: {m}"));
        }
        for id in &out.aborted {
            self.script_fetches
                .retain(|f| f.id != *id || f.scripts != whose);
            if let Some(i) = self.script_running.iter().position(|(n, _)| n == id) {
                self.script_running
                    .remove(i)
                    .1
                    .store(true, Ordering::Relaxed);
            }
        }
        for f in &out.fetches {
            let stop = Arc::new(AtomicBool::new(false));
            self.script_running.push((f.id, stop.clone()));
            self.script_fetches.push(ScriptFetchJob {
                stop,
                generation: self.page_generation,
                id: f.id,
                page_url: page_url.clone(),
                request: crate::crew::request_of(f.clone()),
                behalf: behalf.clone(),
                scripts: whose,
            });
        }
        if stopped {
            self.crew = None;
        }
        let encoding = self.page.as_ref().map(|p| p.encoding);
        let links = match self.page.as_mut() {
            Some(p) if out.mutated => p.styled.take_new_links(),
            _ => Vec::new(),
        };
        let base = self.page.as_ref().map(|p| p.base_url());
        let base = base.unwrap_or(page_url.clone());
        use ScriptJobKind as K;
        let scripts = out
            .load_scripts
            .iter()
            .map(|p| (Some(p.0), &p.1, K::Script));
        let sheets = links.iter().map(|p| (Some(p.0), &p.1, K::Sheet));
        let modules = out.load_modules.iter().map(|m| (None, m, K::Module));
        let mut refused = Vec::new();
        for (node, src, kind) in scripts.chain(sheets).chain(modules) {
            let Ok(u) = base.join(src) else {
                refused.extend(node);
                continue;
            };
            // Data in the address itself, and what the page made, reach
            // nowhere.
            if matches!(
                u.scheme(),
                "http"
                    | "https"
                    | "data"
                    | "blob"
                    | "coggg"
                    | coggg_browser::extensions::SCHEME
                    | "file"
            ) && coggg_browser::net::check_reach(&page_url, &u).is_ok()
            {
                let page = self.page.as_ref();
                let own = page.map(|p| match node {
                    Some(n) => coggg_browser::csp::Own::of(&p.styled.doc, n),
                    None => coggg_browser::csp::Own {
                        nonce: p.nonce.clone(),
                        ..Default::default()
                    },
                });
                let own = coggg_browser::csp::Own {
                    trusted: true,
                    ..own.unwrap_or_default()
                };
                self.script_jobs.push(ScriptJob {
                    own,
                    node,
                    kind,
                    generation: self.page_generation,
                    url: u,
                    page_url: page_url.clone(),
                    encoding,
                    behalf: behalf.clone(),
                    // Whatever is put into the page is the page's.
                    scripts: if kind == K::Module {
                        whose
                    } else {
                        self.window.0
                    },
                });
            } else {
                refused.extend(node);
            }
        }
        for n in refused {
            self.tell(n, "error");
        }
        for (n, ok) in out.modules_done {
            self.tell(n, if ok { "load" } else { "error" });
        }
        self.follow_field();
        match out.focus {
            Some(Some(n)) => {
                self.focus_told = true;
                self.focus_from_script(n);
                self.focus_told = false;
            }
            Some(None) => {
                self.focus_told = true;
                self.blur_control();
                self.focus_told = false;
            }
            None => {}
        }
        if let Some((node, a, b)) = out.caret {
            self.select_in_field(node, a, b);
        }
        for n in out.activate {
            self.activate_from_script(n);
        }
        for n in out.sent_by {
            self.send_from_button(n);
        }
        for a in out.asks {
            self.for_window(a);
        }
        // Navigations last: they replace the page.
        if out.reload {
            self.moved_by_page(NavRequest::Reload);
        } else if let Some(h) = out.history {
            self.history_from_page(h);
        } else if let Some((target, replace)) = out.navigate {
            self.script_navigations += 1;
            if self.script_navigations > MAX_SCRIPT_NAVIGATIONS {
                self.status_message =
                    Some("Stopped the page's script from navigating again and again".into());
                return;
            }
            match page_url.join(&target) {
                Ok(u) if coggg_browser::net::check_reach(&page_url, &u).is_err() => {
                    self.status_message = Some(format!(
                        "Blocked: the page tried to open a \"{}:\" address",
                        u.scheme()
                    ))
                }
                Ok(u)
                    if matches!(
                        u.scheme(),
                        "http" | "https" | "coggg" | coggg_browser::extensions::SCHEME | "file"
                    ) =>
                {
                    self.moved_by_page(if replace {
                        NavRequest::Replace(u)
                    } else {
                        NavRequest::Go(u)
                    });
                }
                Ok(u) => {
                    self.status_message = Some(format!(
                        "The page tried to open a \"{}:\" address, which CoGgg doesn't open",
                        u.scheme()
                    ))
                }
                Err(_) => {}
            }
        }
    }

    /// What a script wants of a window: another page, a new tab, its end.
    fn for_window(&mut self, a: coggg_script::Ask) {
        let text = |i: usize| a.values.get(i).map_or("", |v| v.text());
        match a.kind.as_str() {
            "window-go" | "window-open" => {
                let Some(page) = &self.page else { return };
                let from = Asker {
                    url: page.url.clone(),
                    policy: page.referrer_policy(),
                };
                let url = match text(0) {
                    "" | "about:blank" => Url::parse("about:blank"),
                    u => Url::parse(u),
                };
                let Ok(url) = url else { return };
                let known = matches!(
                    url.scheme(),
                    "http"
                        | "https"
                        | "coggg"
                        | coggg_browser::extensions::SCHEME
                        | "file"
                        | "about"
                );
                if !known || coggg_browser::net::check_reach(&from, &url).is_err() {
                    self.status_message = Some(format!("Blocked: the page tried to open {url}"));
                    return;
                }
                let on = |i: usize| a.values.get(i) == Some(&coggg_script::Datum::Flag(true));
                if a.kind == "window-go" {
                    self.script_navigations += 1;
                    if self.script_navigations <= MAX_SCRIPT_NAVIGATIONS * 20 {
                        self.go_window(frames::Going {
                            window: a.id,
                            url,
                            post: None,
                            replace: on(1),
                            from: Some(from),
                        });
                    }
                } else if !self.by_hand() {
                    office().close_window(a.id);
                } else {
                    self.open_for_page(frames::Opening {
                        url,
                        post: None,
                        from: Some(from),
                        front: true,
                        window: Some(a.id),
                        name: text(1).to_string(),
                    });
                    // One tab for each click.
                    self.touched_at = None;
                }
            }
            "passkey" => {
                let json = text(0).to_string();
                self.want_passkey(a.id, &json);
            }
            "microphone" => self.want_microphone(a.id),
            "window-close" => self.close_window(a.id),
            "window-written" => {
                let own = self.window.0;
                if let Some(w) = self.within.as_mut() {
                    w.up.push(frames::Up::Written(own));
                }
            }
            _ => {}
        }
    }

    /// The origin that a page at `url` counts as here.
    fn origin_of(&self, url: &Url) -> String {
        self.fetcher.asking(url).site_text()
    }

    /// `element.click()` / `form.submit()` from script: the default action.
    pub(crate) fn activate_from_script(&mut self, node: NodeId) {
        let Some(page) = self.page.as_ref() else {
            return;
        };
        let doc = &page.styled.doc;
        if doc.tag(node) == Some("form") {
            self.submit_from_script(node);
            return;
        }
        if let Some(Ok(u)) = page.link_target(node) {
            let target = self.link_goes(node);
            self.go_from(node, u, None, &target);
            return;
        }
        if let Some(kind) = coggg_engine::forms::control_type(doc, node) {
            self.activate_control(node, kind);
        } else {
            self.toggle_details(node);
        }
    }
}
