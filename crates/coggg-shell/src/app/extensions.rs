//! Extensions in the window (3.3): their scripts beside a page's own, their
//! buttons and what these open, and what they ask of the browser. See
//! [`crate::extensions`].

use super::frames::POPUP;
use super::*;
use crate::extensions::{map, Kind, Manager, Side, Tab, Wish};
use coggg_browser::extensions::{Content, Extension, Json, When, SCHEME};
use coggg_browser::Place;
use coggg_engine::css::{parse_stylesheet, Origin};
use coggg_engine::dom::Document;
use coggg_script::{Lent, Outcome, PageScript, ScriptSource};

/// The scripts of an extension beside a page.
pub(crate) struct World {
    /// What the page's scripts know it by.
    pub number: u64,
    side: Arc<Side>,
    /// While these are in front ([`BrowserApp::as_script`]) here are those
    /// of the page.
    pub script: Option<PageScript>,
    pub crew: background::Hold,
    running: Vec<(u64, Arc<AtomicBool>)>,
}

/// Scripts of the page whose others run: they are lent to these.
pub(crate) struct Sibling {
    pub number: u64,
    pub script: Option<PageScript>,
    pub env: coggg_script::Env,
    pub out: Vec<Outcome>,
}

/// Most buttons that are shown.
const MOST_BUTTONS: usize = 6;
/// The largest that the page of a button may be.
const POPUP_MOST: (f32, f32) = (800.0, 600.0);

/// Style sheets that are the same get the same number.
fn sum(t: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    t.hash(&mut h);
    h.finish()
}

impl BrowserApp {
    /// What runs the extensions, if there is a window for them.
    pub(crate) fn manager(&self) -> Option<Arc<Manager>> {
        Manager::of(&self.fetcher)
    }

    /// The frame this page is in, for extensions: 0 is the tab itself.
    fn frame_number(&self) -> u64 {
        match &self.within {
            Some(w) if !w.framed.around.is_empty() => self.window.0,
            _ => 0,
        }
    }

    fn is_popup(&self) -> bool {
        let w = self.within.as_ref();
        w.is_some_and(|w| w.framed.around.is_empty())
    }

    // ---------------------------------------------------- scripts of pages

    /// The number of the scripts that are in front.
    pub(crate) fn in_front(&self) -> u64 {
        let own = self.window.0;
        self.front.map_or(own, |i| self.worlds[i].number)
    }

    fn swap_world(&mut self, i: usize) {
        if let Some(w) = self.worlds.get_mut(i) {
            std::mem::swap(&mut self.script, &mut w.script);
            std::mem::swap(&mut self.crew, &mut w.crew);
            std::mem::swap(&mut self.script_running, &mut w.running);
        }
    }

    /// Let the page's own scripts be in front again.
    pub(crate) fn own_scripts(&mut self) {
        if let Some(i) = self.front.take() {
            self.swap_world(i);
        }
    }

    /// Do something while the scripts `number` are in front: an extension's
    /// or, by the number of the window, the page's own.
    pub(crate) fn as_script<R>(
        &mut self,
        number: u64,
        f: impl FnOnce(&mut BrowserApp) -> R,
    ) -> Option<R> {
        if number == self.in_front() {
            return Some(f(self));
        }
        let was = self.front;
        let serial = self.page_serial;
        self.own_scripts();
        let r = if number == self.window.0 {
            Some(f(self))
        } else {
            let i = self.worlds.iter().position(|w| w.number == number);
            i.map(|i| {
                self.swap_world(i);
                self.front = Some(i);
                let r = f(self);
                // The page may be another one by now.
                self.own_scripts();
                r
            })
        };
        if let Some(i) = was.filter(|_| serial == self.page_serial) {
            if i < self.worlds.len() {
                self.swap_world(i);
                self.front = Some(i);
            }
        }
        r
    }

    /// The scripts of the page besides those in front, for these.
    pub(crate) fn siblings(&mut self, env: &coggg_script::Env) -> Vec<Sibling> {
        let own = self.window.0;
        let front = self.front;
        let all = self.worlds.iter_mut().enumerate();
        all.map(|(i, w)| Sibling {
            number: if front == Some(i) { own } else { w.number },
            script: w.script.take(),
            env: background::env_for(env, &w.crew),
            out: Vec::new(),
        })
        .collect()
    }

    pub(crate) fn siblings_back(&mut self, all: Vec<Sibling>) {
        for (w, s) in self.worlds.iter_mut().zip(all) {
            w.script = s.script;
            self.late.extend(s.out.into_iter().map(|o| (s.number, o)));
        }
    }

    /// Lend an extension's scripts to those of another page that uses this
    /// one, which has lent itself.
    pub(crate) fn lend_world(&mut self, number: u64) -> Option<Lent> {
        let env = self.lent_env.clone()?;
        let w = self.worlds.iter_mut().find(|w| w.number == number)?;
        Some(Lent {
            env: background::env_for(&env, &w.crew),
            script: w.script.take()?,
            doc: Document::new(),
        })
    }

    pub(crate) fn take_world_back(&mut self, number: u64, lent: Lent, out: Outcome) {
        if let Some(w) = self.worlds.iter_mut().find(|w| w.number == number) {
            w.script = Some(lent.script);
            self.late.push((number, out));
        }
    }

    /// Each of the page's scripts, the extensions' after its own.
    pub(crate) fn all_scripts(&self) -> Vec<u64> {
        let own = std::iter::once(self.window.0);
        own.chain(self.worlds.iter().map(|w| w.number)).collect()
    }

    // --------------------------------------------- the extensions' scripts

    /// What extensions have for the page that was just shown.
    pub(crate) fn contents(&self) -> Vec<(Arc<Extension>, Content)> {
        let (Some(p), Some(_)) = (&self.page, self.manager()) else {
            return Vec::new();
        };
        if p.alias.is_some() || p.is_error() || matches!(p.url.scheme(), "coggg" | SCHEME) {
            return Vec::new();
        }
        let frame = self.frame_number() != 0;
        let of = |e: Arc<Extension>| {
            let all = e.content_for(&p.url, frame);
            all.into_iter().map(move |c| (e.clone(), c))
        };
        let active = self.fetcher.extensions().active();
        active.into_iter().flat_map(of).collect()
    }

    /// Put the style sheets of extensions into the page.
    pub(crate) fn add_styles(&mut self, contents: &[(Arc<Extension>, Content)]) {
        for (e, c) in contents {
            for path in &c.css {
                if let Some(t) = e.text(path) {
                    self.add_style(&t, e.url(path));
                }
            }
        }
    }

    fn add_style(&mut self, text: &str, at: Option<Url>) {
        let Some(p) = self.page.as_mut() else { return };
        let at = at.as_ref().map(Url::as_str);
        let sheet = parse_stylesheet(text, Origin::Author, "an extension", at);
        p.styled.add_sheet(sum(text), sheet);
        p.restyle_due = Some(true);
        self.rendering = None;
        self.text_map = None;
    }

    /// The scripts an extension has beside this page: new ones, if it has
    /// none yet.
    fn world_of(&mut self, e: &Arc<Extension>) -> Option<u64> {
        let known = self.worlds.iter().find(|w| w.side.ext.id == e.id);
        if let Some(w) = known {
            return Some(w.number);
        }
        self.own_scripts();
        let url = self.page.as_ref()?.url.clone();
        let all = self.manager()?;
        if self.script.is_none() {
            self.script_clock = Instant::now();
            self.script_clock_offset = 0.0;
            self.script = Some(self.new_script(&url));
            self.new_crew(url.clone());
        }
        let first = self.worlds.is_empty();
        let (number, script) = self.script.as_ref()?.world(self.window.0)?;
        script.set_storage(
            self.fetcher
                .storage()
                .of(self.fetcher.site_key(&url), self.tab_id),
        );
        let side = Arc::new(Side {
            all,
            ext: e.clone(),
            kind: Kind::Content,
            shown: "TAB",
            tab: Some(self.tab_id),
            frame: self.frame_number(),
            url: url.to_string(),
        });
        let crew = self.crew_beside(url, side.clone());
        self.worlds.push(World {
            number,
            side: side.clone(),
            script: Some(script),
            crew,
            running: Vec::new(),
        });
        if first {
            let out = self.with_scripts(|ps, doc, env| ps.crossing(doc, env, false));
            out.into_iter().for_each(|o| self.apply_script_outcome(o));
        }
        let info = side.all.info(&side);
        self.as_script(number, |app| {
            let out = app.with_scripts(|ps, doc, env| ps.crossing(doc, env, true));
            out.into_iter().for_each(|o| app.apply_script_outcome(o));
            let out = app.with_scripts(|ps, doc, env| ps.extension(doc, env, &info));
            out.into_iter().for_each(|o| app.apply_script_outcome(o));
        });
        Some(number)
    }

    /// Run the extensions' scripts whose time has come.
    pub(crate) fn run_contents(&mut self, contents: &[(Arc<Extension>, Content)], when: When) {
        let serial = self.page_serial;
        for (e, c) in contents.iter().filter(|c| c.1.when == when) {
            let one = |path: &String| {
                Some(ScriptSource {
                    node: None,
                    url: e.url(path).map(|u| u.to_string()),
                    text: e.text(path)?,
                })
            };
            let all: Vec<ScriptSource> = c.js.iter().filter_map(one).collect();
            if all.is_empty() {
                continue;
            }
            let number = if c.in_page {
                Some(self.window.0)
            } else {
                self.world_of(e)
            };
            let Some(number) = number else { continue };
            self.as_script(number, |app| {
                let out = app.with_scripts(|ps, doc, env| ps.run_more(doc, env, &all));
                out.into_iter().for_each(|o| app.apply_script_outcome(o));
            });
            if self.page_serial != serial {
                return;
            }
        }
    }

    /// The page shown is an extension's own: give its scripts what they
    /// have.
    pub(crate) fn begin_extension_page(&mut self) {
        let Some(url) = self.page.as_ref().map(|p| p.url.clone()) else {
            return;
        };
        if url.scheme() != SCHEME {
            return;
        }
        let e = url
            .host_str()
            .and_then(|h| self.fetcher.extensions().get(h));
        let (Some(ext), Some(all)) = (e, self.manager()) else {
            return;
        };
        let side = Arc::new(Side {
            all,
            ext,
            kind: Kind::Page,
            shown: self.shown_as,
            tab: (!self.is_popup()).then_some(self.tab_id),
            frame: self.frame_number(),
            url: url.to_string(),
        });
        if let Some(c) = &self.crew {
            c.borrow_mut().side = Some(side.clone());
        }
        let info = side.all.info(&side);
        let out = self.with_scripts(|ps, doc, env| ps.extension(doc, env, &info));
        out.into_iter().for_each(|o| self.apply_script_outcome(o));
    }

    /// Tell extensions how far a page has come.
    pub(crate) fn tell_navigation(&self, stages: &[&str]) {
        let (Some(p), Some(m)) = (&self.page, self.manager()) else {
            return;
        };
        if self.is_popup() || p.alias.is_some() {
            return;
        }
        for s in stages {
            m.navigated(s, self.tab_id, self.frame_number(), p.url.as_str());
        }
    }

    // --------------------------------------------------- tabs and wishes

    /// Tell the extensions what has changed: which there are, the tabs, and
    /// what they keep has to be written down.
    pub fn sync_extensions(&mut self) {
        if self.within.is_some() {
            return;
        }
        if self.asking.is_some() && !self.menu.as_ref().is_some_and(menu::PopupMenu::is_question) {
            return self.answer_extension(false);
        }
        let Some(m) = self.manager() else { return };
        let serial = self.fetcher.extensions().serial();
        if self.extensions_seen != serial {
            self.extensions_seen = serial;
            m.look();
            self.drop_beside();
        }
        if serial == 0 {
            return;
        }
        let size = (self.width, self.height);
        let mut all = Vec::new();
        for (i, slot) in self.tabs.iter().enumerate() {
            let (id, window, page, loading, remote) = match slot {
                Some(t) => (t.tab_id, t.window.0, &t.page, &t.loading, &t.remote),
                None => (
                    self.tab_id,
                    self.window.0,
                    &self.page,
                    &self.loading,
                    &self.remote,
                ),
            };
            let there = page.as_ref().map(|p| (p.url.to_string(), p.title.clone()));
            let coming = loading.as_ref().map(|l| l.url.to_string());
            let (mut url, mut title) =
                there.unwrap_or_else(|| (coming.unwrap_or_default(), String::new()));
            let mut loading = loading.is_some();
            // A page in a room: as the room last said.
            if let Some(r) = remote {
                url = r.url.as_ref().map(Url::to_string).unwrap_or_default();
                title = r.title.clone();
                loading = r.loading;
            }
            all.push(Tab {
                id,
                window,
                url,
                title,
                active: i == self.active,
                loading,
                size,
            });
        }
        m.tabs_are(all);
        self.tell_rooms_extensions();
        self.hidden_here();
        if !self.signing.is_empty() {
            self.signed_in();
        }
        self.fetcher.extensions().save();
    }

    pub(crate) fn tab_index(&self, id: u64) -> Option<usize> {
        let of = |(i, t): (usize, &Option<TabState>)| match t {
            Some(t) => (t.tab_id == id).then_some(i),
            None => (self.tab_id == id).then_some(i),
        };
        self.tabs.iter().enumerate().find_map(of)
    }

    fn in_tab<R>(&mut self, id: u64, f: impl FnOnce(&mut BrowserApp) -> R) -> Result<R, String> {
        let i = self.tab_index(id);
        let i = i.ok_or(format!("No tab with id: {id}."))?;
        if i == self.active {
            return Ok(f(self));
        }
        Ok(self.with_tab(i, f))
    }

    /// Do what an extension wishes of the browser.
    pub(crate) fn do_wish(&mut self, w: Wish) {
        self.sync_extensions();
        if w.what == "may-ask" {
            return self.ask_user(w);
        }
        if w.what == "auth-flow" {
            return self.sign_in(w);
        }
        if w.what == "hidden-open" {
            return self.wish_hidden(w);
        }
        let w = match self.wish_for_room(w) {
            Ok(()) => return,
            Err(w) => w,
        };
        if let Some(r) = self.wish_beside(&w, &w.side.ext.clone()) {
            self.sync_extensions();
            return w.answer(r);
        }
        let r = self.wished(&w);
        self.sync_extensions();
        // New tabs are only known now.
        let r = r.map(|v| match (v, &*w.what) {
            (Json::Number(id), "tabs-create" | "tabs-update" | "tabs-duplicate") => {
                w.side.all.tab_for(&w.side.ext, id as u64)
            }
            (v, _) => v,
        });
        if let Some(r) = r.transpose_later() {
            w.answer(r);
        }
    }

    /// An extension asks to be allowed more: the user is asked, below its
    /// button.
    fn ask_user(&mut self, w: Wish) {
        let e = w.side.ext.clone();
        let o = w.arg(0);
        let all = [o.get("permissions").texts(), o.get("origins").texts()].concat();
        if let Some(p) = all.iter().find(|p| !e.has(p) && !e.may_ask(p)) {
            let why = format!("the extension's manifest doesn't say that it may ask for \"{p}\"");
            return w.answer(Err(why));
        }
        let wants = coggg_browser::extensions::asked(&e, &all);
        if wants.is_empty() || self.asking.is_some() || self.within.is_some() {
            return w.answer(Ok(wants.is_empty().into()));
        }
        self.show_question(&format!("{} asks to be allowed to:", e.name), &wants);
        self.asking = Some((w, all));
    }

    /// What the user says to it. Turning away from the question is a no.
    pub(crate) fn answer_extension(&mut self, yes: bool) {
        let Some((w, all)) = self.asking.take() else {
            return;
        };
        let e = w.side.ext.clone();
        if yes {
            all.iter().for_each(|p| e.allow(p, true));
            if let Some(m) = self.manager() {
                m.fire(
                    &e,
                    "permissions.onAdded",
                    &Json::List(vec![w.arg(0).clone()]),
                );
            }
        }
        w.answer(Ok(yes.into()));
        self.sync_extensions();
    }

    fn address_for(e: &Extension, t: &str) -> Result<Url, String> {
        let u = Url::parse(t).or_else(|_| {
            let base = Url::parse(&e.base()).map_err(|e| e.to_string())?;
            base.join(t)
                .map_err(|_| format!("\"{t}\" is not an address"))
        })?;
        if u.scheme() == "blob" {
            let site = Url::parse(&e.base()).map(|b| b.site_text());
            let data = coggg_engine::objects::as_data(u.as_str(), &site.unwrap_or_default());
            let data = data.and_then(|d| Url::parse(&d).ok());
            return data.ok_or_else(|| format!("there is nothing at \"{t}\""));
        }
        if matches!(
            u.scheme(),
            "http" | "https" | "file" | "about" | SCHEME | "data"
        ) {
            Ok(u)
        } else {
            Err(format!(
                "extensions can't open \"{}:\" addresses",
                u.scheme()
            ))
        }
    }

    fn wished(&mut self, w: &Wish) -> Wished {
        let e = w.side.ext.clone();
        let done = Ok(Json::Null);
        let id = |n: u64| Ok(Json::Number(n as f64));
        let r = match &*w.what {
            "tabs-create" | "window-create" => (|| {
                let o = w.arg(0);
                let url = match o.get("url") {
                    Json::List(l) => l.first().and_then(Json::text),
                    u => u.text(),
                };
                let url = match url {
                    Some(t) => Self::address_for(&e, t)?,
                    None => Url::parse("coggg://newtab").map_err(|e| e.to_string())?,
                };
                if o.get("active").flag() == Some(false) {
                    self.open_in_background(url);
                    let last = self.tabs.last().and_then(|t| t.as_ref()).map(|t| t.tab_id);
                    id(last.unwrap_or(self.tab_id))
                } else {
                    self.open_tab(url);
                    id(self.tab_id)
                }
            })(),
            "tabs-update" => (|| {
                let tab = w.tab(0)?;
                if let Some(u) = w.arg(1).get("url").text() {
                    let u = Self::address_for(&e, u)?;
                    self.in_tab(tab, |app| app.request(NavRequest::Go(u)))?;
                }
                let on = |k: &str| w.arg(1).get(k).flag() == Some(true);
                if on("active") || on("highlighted") {
                    let i = self.tab_index(tab).ok_or("the tab is gone")?;
                    self.select_tab(i);
                }
                id(tab)
            })(),
            "tabs-remove" => {
                for t in w.arg(0).list().iter().filter_map(Json::number) {
                    if let Some(i) = self.tab_index(t as u64) {
                        self.close_tab(i);
                    }
                }
                done
            }
            "tabs-reload" => {
                let r = w
                    .tab(0)
                    .and_then(|t| self.in_tab(t, |app| app.request(NavRequest::Reload)));
                r.and(done)
            }
            "tabs-back" => {
                let back = w.arg(1).number() == Some(-1.0);
                let go = if back {
                    NavRequest::Back
                } else {
                    NavRequest::Forward
                };
                let r = w.tab(0).and_then(|t| self.in_tab(t, |app| app.request(go)));
                r.and(done)
            }
            "tabs-duplicate" => (|| {
                let u = self.in_tab(w.tab(0)?, |app| app.current_url())?;
                self.open_tab(u.ok_or("the tab has no page")?);
                id(self.tab_id)
            })(),
            "tabs-zoom" => {
                let r = w
                    .tab(0)
                    .and_then(|t| self.in_tab(t, |app| app.zoom_percent()));
                r.map(|z| Json::Number(z as f64 / 100.0))
            }
            "tabs-set-zoom" => {
                let z = w.arg(1).number().filter(|z| *z > 0.0).unwrap_or(1.0);
                let set = |app: &mut BrowserApp| app.set_zoom_percent((z * 100.0) as u16);
                w.tab(0).and_then(|t| self.in_tab(t, set)).and(done)
            }
            "tabs-picture" => (|| {
                let u = self.current_url().ok_or("there is no page")?;
                if !w.side.all.may_use_tab(&e, self.tab_id, &u) {
                    return Err("The extension may not use this page".to_string());
                }
                Ok(Json::from(&*self.picture_of_page()?))
            })(),
            "options" => match e.options() {
                Some(u) => {
                    self.open_tab(u);
                    done
                }
                None => Err("it has no page for options".into()),
            },
            "reload" => self.fetcher.extensions().reload(&e.id).and(done),
            "action-open" => {
                if self.open_popup(&e) {
                    done
                } else {
                    Err("it has no page for its button".into())
                }
            }
            "note" => {
                let says = |k: &str| w.arg(1).get(k).text().unwrap_or_default().to_string();
                self.status_message =
                    Some(format!("{}: {} {}", e.name, says("title"), says("message")));
                Ok(w.arg(0).clone())
            }
            "download" => (|| {
                let u = w.arg(0).get("url").text().ok_or("it needs an address")?;
                self.open_in_background(Self::address_for(&e, u)?);
                id(1)
            })(),
            "css" => (|| {
                let (o, add) = (w.arg(0), w.arg(1).flag() == Some(true));
                let texts: Vec<String> = match o.get("css").text() {
                    Some(t) => vec![t.to_string()],
                    None => o
                        .get("files")
                        .texts()
                        .iter()
                        .filter_map(|f| e.text(f))
                        .collect(),
                };
                self.in_frames_of(w, &mut |app, _| {
                    for t in &texts {
                        if add {
                            app.add_style(t, None);
                        } else if let Some(p) = app.page.as_mut() {
                            p.styled.remove_sheet(sum(t));
                            p.restyle_due = Some(true);
                            app.rendering = None;
                            app.text_map = None;
                        }
                    }
                })?;
                done
            })(),
            "execute" => (|| {
                let o = w.arg(0);
                let in_page = o.get("world").text() == Some("MAIN");
                let mut code = Vec::new();
                for f in o.get("files").texts() {
                    let t = e.text(&f).ok_or(format!("Could not load file: '{f}'."))?;
                    code.push((e.url(&f).map(|u| u.to_string()), t));
                }
                if let Some(c) = o.get("code").text() {
                    code.push((None, c.to_string()));
                }
                let mut all = Vec::new();
                self.in_frames_of(w, &mut |app, frame| {
                    let r = app.inject(&e, &code, in_page);
                    all.push((frame, r));
                })?;
                let one = |(frame, r): (u64, Result<Json, String>)| {
                    let mut m = vec![
                        ("frameId".to_string(), Json::Number(frame as f64)),
                        ("documentId".into(), Json::from(&*frame.to_string())),
                    ];
                    match r {
                        Ok(v) => m.push(("result".into(), v)),
                        Err(e) => m.push(("error".into(), map([("message", Json::from(&*e))]))),
                    }
                    Json::Map(m)
                };
                Ok(Json::List(all.into_iter().map(one).collect()))
            })(),
            _ => Err(format!("CoGgg doesn't know how to do this: {}", w.what)),
        };
        Wished(r)
    }

    /// For the page in a tab, and those in its frames if they are meant.
    fn in_frames_of(
        &mut self,
        w: &Wish,
        f: &mut dyn FnMut(&mut BrowserApp, u64),
    ) -> Result<(), String> {
        let target = w.arg(0).get("target");
        let tab = target.get("tabId").number().unwrap_or(-1.0) as u64;
        let frames: Vec<u64> = target
            .get("frameIds")
            .list()
            .iter()
            .filter_map(|n| n.number().map(|n| n as u64))
            .collect();
        let every = target.get("allFrames").flag() == Some(true);
        let (all, e) = (w.side.all.clone(), w.side.ext.clone());
        fn go(
            app: &mut BrowserApp,
            f: &mut dyn FnMut(&mut BrowserApp, u64),
            meant: &dyn Fn(&BrowserApp, u64) -> bool,
        ) {
            let n = app.frame_number();
            if app.page.is_some() && meant(app, n) {
                f(app, n);
            }
            let inside: Vec<NodeId> = app
                .frames
                .iter()
                .map(|f| f.node)
                .filter(|n| !super::frames::is_special(*n))
                .collect();
            for n in inside {
                app.with_frame(n, |app| go(app, f, meant));
            }
        }
        let mut refused = None;
        let mut any = false;
        self.in_tab(tab, |app| {
            let refused = &mut refused;
            let cell = std::cell::RefCell::new((refused, &mut any));
            let meant = |app: &BrowserApp, n: u64| {
                let wanted = if frames.is_empty() { every || n == 0 } else { frames.contains(&n) };
                let Some(u) = app.current_url().filter(|_| wanted) else {
                    return false;
                };
                let may = all.may_use_tab(&e, tab, &u);
                let mut c = cell.borrow_mut();
                if may {
                    *c.1 = true;
                } else if n == 0 {
                    *c.0 = Some(format!("Cannot access contents of the page \"{u}\". Extension manifest must request permission to access the respective host."));
                }
                may
            };
            go(app, f, &meant);
        })?;
        match refused.filter(|_| !any) {
            Some(why) => Err(why),
            None => Ok(()),
        }
    }

    /// Run code of an extension in the page and give what comes of it.
    fn inject(
        &mut self,
        e: &Arc<Extension>,
        code: &[(Option<String>, String)],
        in_page: bool,
    ) -> Result<Json, String> {
        let number = self.world_of(e).ok_or("the page has no scripts")?;
        let number = if in_page { self.window.0 } else { number };
        let r = self.as_script(number, |app| {
            let mut last = Ok(Json::Null);
            for (_, text) in code {
                let done = app.with_scripts(|ps, doc, env| ps.inject(doc, env, text));
                let Some((r, out)) = done else {
                    return Err("the page's scripts were stopped".to_string());
                };
                app.apply_script_outcome(out);
                last = r.map(|t| Json::parse(&t).unwrap_or_default());
            }
            last
        });
        self.catch_up();
        r.unwrap_or_else(|| Err("the page is gone".into()))
    }

    /// What the tab shows, as an address with the picture in it.
    fn picture_of_page(&mut self) -> Result<String, String> {
        let s = self.scale;
        let (w, h) = ((self.width * s) as u32, (self.height * s) as u32);
        let mut c = Canvas::new(w, h, s);
        self.draw(&mut c);
        let r = self.page_rect();
        let px = |v: f32| (v * s).round().max(0.0) as u32;
        let (x, y) = (px(r.x), px(r.y));
        let (rw, rh) = (px(r.width).min(w - x), px(r.height).min(h - y));
        let mut data = Vec::with_capacity((rw * rh * 4) as usize);
        for row in y..y + rh {
            let from = ((row * w + x) * 4) as usize;
            data.extend_from_slice(&c.pixmap.data()[from..from + (rw * 4) as usize]);
        }
        let png = coggg_script::png(rw, rh, &data).ok_or("the picture can't be made")?;
        Ok(format!(
            "data:image/png;base64,{}",
            coggg_browser::socket::base64(&png)
        ))
    }

    // ----------------------------------------------------------- buttons

    /// The buttons extensions have beside the address, and where these are.
    pub(crate) fn extension_buttons(&self) -> Vec<(Arc<Extension>, Rect)> {
        if self.within.is_some() || self.manager().is_none() {
            return Vec::new();
        }
        let room = ((self.width - 620.0) / 36.0).clamp(0.0, MOST_BUTTONS as f32) as usize;
        let all = self.fetcher.extensions().active();
        let with = all
            .into_iter()
            .filter(|e| !e.manifest.get("action").is_null());
        let first = self.button_rect(Button::NewTab).x;
        let at = |(i, e): (usize, Arc<Extension>)| {
            (e, Rect::new(first - 36.0 * (i + 1) as f32, 8.0, 32.0, 32.0))
        };
        with.take(room).enumerate().map(at).collect()
    }

    /// The button of an extension was pressed.
    pub(crate) fn press_extension(&mut self, i: usize) {
        let Some((e, _)) = self.extension_buttons().into_iter().nth(i) else {
            return;
        };
        let Some(m) = self.manager() else { return };
        self.sync_extensions();
        if m.action(&e, Some(self.tab_id), "Off").flag() == Some(true) {
            return;
        }
        m.grant(&e, self.tab_id);
        if self.popup_of.as_deref() == Some(&*e.id) {
            return self.close_popup();
        }
        let side = m.action(&e, None, "SideOpens").flag() == Some(true);
        if side && self.side_of.as_deref() == Some(&*e.id) {
            return self.close_side();
        }
        if side && self.open_side(&e).is_ok() {
            return;
        }
        if !self.open_popup(&e) {
            let tab = m.tab_for(&e, self.tab_id);
            m.fire(&e, "action.onClicked", &Json::List(vec![tab]));
        }
    }

    /// Show the page an extension has for its button. False if there is
    /// none.
    fn open_popup(&mut self, e: &Arc<Extension>) -> bool {
        self.close_popup();
        let Some(m) = self.manager() else {
            return false;
        };
        let page = m.action(e, Some(self.tab_id), "Popup");
        let url = page.text().filter(|t| !t.is_empty()).and_then(|t| e.url(t));
        let Some(url) = url else { return false };
        if !self.add_special(POPUP, url) {
            return false;
        }
        self.popup_of = Some(e.id.clone());
        true
    }

    pub(crate) fn close_popup(&mut self) {
        if self.popup_of.take().is_some() {
            self.drop_special(POPUP);
        }
    }

    /// Where the page of a button goes: below the button, as large as what
    /// is in it.
    pub(crate) fn popup_place(&mut self) -> Option<Rect> {
        let id = self.popup_of.clone()?;
        let buttons = self.extension_buttons();
        let at = buttons.iter().find(|b| b.0.id == id).map(|b| b.1);
        let at = at.unwrap_or(self.button_rect(Button::Menu));
        let room = (self.width - 16.0, self.height - TOOLBAR_H - 16.0);
        let f = self.frames.iter_mut().find(|f| f.node == POPUP)?;
        let (w, h) = f
            .app
            .size_of_popup((POPUP_MOST.0.min(room.0), POPUP_MOST.1.min(room.1)));
        let x = (at.right() - w).clamp(8.0, (self.width - w - 8.0).max(8.0));
        Some(Rect::new(x, self.chrome_height() + 3.0, w, h))
    }

    pub(crate) fn draw_popup(&mut self, canvas: &mut Canvas) {
        let Some(r) = self.popup_rect() else { return };
        let around = Rect::new(r.x - 1.0, r.y - 1.0, r.width + 2.0, r.height + 2.0);
        canvas.fill_rect(around, rgb(0x94a3b8), around);
        canvas.fill_rect(r, rgb(0xffffff), r);
        self.draw_frame(POPUP, canvas, None);
    }

    /// How large the page of a button wants to be.
    fn size_of_popup(&mut self, most: (f32, f32)) -> (f32, f32) {
        let serial = (self.page_serial, self.layout_serial);
        self.catch_up();
        // What was measured before stands as long as nothing changes.
        let fresh = self.rendering.is_some();
        if let Some((_, size)) = self.popup_size.filter(|p| fresh && p.0 == serial) {
            return size;
        }
        let fonts = self.fonts.clone();
        let Some(p) = self.page.as_mut().filter(|_| self.loading.is_none()) else {
            return (0.0, 0.0);
        };
        p.styled.viewport_height = most.1;
        // At its widest; then as wide as what is in it reaches.
        let wide = p.render(most.0, &*fonts);
        let body = p.styled.doc.find_all("body").first().copied();
        let places = coggg_script::Geometry::of(&wide);
        let own = body.and_then(|b| places.rects.get(&b));
        let own = own.map(|r| Rect::new(r[0], r[1], r[2], r[3]));
        let mut w = 0f32;
        for i in &wide.display.items {
            let right = match &i.paint {
                Paint::Text { x, text, font, .. } => x + fonts.width(text, font),
                Paint::Image { rect, .. } | Paint::Frame { rect } | Paint::Controls { rect } => {
                    rect.right()
                }
                Paint::Rect { rect, .. }
                | Paint::RoundedRect { rect, .. }
                | Paint::RoundedBorder { rect, .. } => {
                    // One that fills the page says nothing.
                    let fills = rect.right() >= own.map_or(most.0, |r| r.right()) - 24.0;
                    if fills {
                        0.0
                    } else {
                        rect.right()
                    }
                }
                _ => 0.0,
            };
            w = w.max(right);
        }
        let margin = own.map_or(8.0, |r| r.x);
        let w = match own {
            // A width of its own.
            Some(r) if r.width + 2.0 * r.x < most.0 - 1.0 => r.right() + r.x,
            _ => (w + margin.max(0.0)).ceil(),
        };
        let w = w.clamp(60.0, most.0);
        let r = p.render(w, &*fonts);
        let h = r.layout.height.clamp(20.0, most.1).ceil();
        let more = if r.layout.height > most.1 {
            SCROLLBAR_W
        } else {
            0.0
        };
        let size = ((w + more).min(most.0), h);
        self.popup_size = Some((serial, size));
        size
    }

    /// The picture of an extension's button.
    fn button_picture(
        &self,
        e: &Extension,
        path: &str,
    ) -> Option<Rc<coggg_engine::image::RgbaImage>> {
        let key = format!("{}/{path}", e.id);
        if let Some(p) = self.pictures.borrow().get(&key) {
            return p.clone();
        }
        let decode = || {
            let b = e.file(path)?;
            let limits = coggg_browser::ImageLimits::default();
            coggg_browser::images::decode(&b, &limits).ok().map(Rc::new)
        };
        let p = decode();
        self.pictures.borrow_mut().insert(key, p.clone());
        p
    }

    pub(crate) fn draw_extension_buttons(&self, canvas: &mut Canvas, bar: Rect) {
        let Some(m) = self.manager() else { return };
        for (i, (e, r)) in self.extension_buttons().into_iter().enumerate() {
            let open = self.popup_of.as_deref() == Some(&*e.id);
            if open || self.hover_button == Some(Button::Extension(i as u8)) {
                canvas.rounded_rect(r, 16.0, theme::c(theme::SURFACE_HOVER), None);
            }
            let tab = Some(self.tab_id);
            let icon = match m.action(&e, tab, "Icon") {
                Json::Text(t) => Some(t),
                Json::Map(m) => m.iter().rev().find_map(|v| v.1.text().map(str::to_string)),
                _ => e.picture(32.0),
            };
            let at = Rect::new(r.x + 6.0, r.y + 6.0, 20.0, 20.0);
            match icon.and_then(|i| self.button_picture(&e, &i)) {
                Some(p) => canvas.draw_image(&p, at, bar),
                None => {
                    theme::glow(canvas, at, 6.0, bar);
                    let f = FontSpec {
                        size: 13.0,
                        bold: true,
                        ..FontSpec::PLAIN
                    };
                    let t: String = e.name.chars().take(1).collect();
                    let w = self.fonts.width(&t, &f);
                    canvas.draw_text(
                        &self.fonts,
                        &t,
                        at.x + (20.0 - w) / 2.0,
                        at.y + 15.0,
                        f,
                        rgb(0xffffff),
                        bar,
                    );
                }
            }
            let badge = m.action(&e, tab, "BadgeText");
            let Some(t) = badge.text().filter(|t| !t.is_empty()) else {
                continue;
            };
            let t: String = t.chars().take(4).collect();
            let color = |j: Json, other: u32| match &j {
                Json::Text(t) => coggg_engine::css::values::parse_color(t).unwrap_or(rgb(other)),
                Json::List(l) if l.len() >= 3 => {
                    let n = |i: usize| l[i].number().unwrap_or(0.0).clamp(0.0, 255.0) as u8;
                    coggg_engine::css::values::Color {
                        r: n(0),
                        g: n(1),
                        b: n(2),
                        a: 255,
                    }
                }
                _ => rgb(other),
            };
            let f = FontSpec {
                size: 9.5,
                bold: true,
                ..FontSpec::PLAIN
            };
            let w = self.fonts.width(&t, &f);
            let b = Rect::new(
                (r.right() - w - 5.0).min(r.x + 16.0),
                r.y + 18.0,
                w + 6.0,
                13.0,
            );
            canvas.rounded_rect(
                b,
                3.0,
                color(m.action(&e, tab, "BadgeBackgroundColor"), 0x4b5563),
                None,
            );
            let ink = color(m.action(&e, tab, "BadgeTextColor"), 0xffffff);
            canvas.draw_text(&self.fonts, &t, b.x + 3.0, b.y + 10.0, f, ink, bar);
        }
    }

    /// The items extensions have for the menu of a right click.
    pub(crate) fn extension_menu(&self, node: Option<NodeId>) -> Vec<menu::MenuItem> {
        let (Some(m), Some(p)) = (self.manager(), &self.page) else {
            return Vec::new();
        };
        let mut kinds = Vec::new();
        let selected = self.page_selection_text().filter(|t| !t.trim().is_empty());
        let link = node.and_then(|n| p.link_target(n)).and_then(Result::ok);
        let picture = node.and_then(|n| {
            p.styled.doc.element(n).filter(|e| e.tag == "img")?;
            url::Url::parse(p.images.get(n)?.url.as_deref()?).ok()
        });
        if selected.is_some() {
            kinds.push("selection");
        }
        if link.is_some() {
            kinds.push("link");
        }
        if picture.is_some() {
            kinds.push("image");
        }
        if kinds.is_empty() {
            kinds.push("page");
        }
        let mut info = vec![
            ("pageUrl".to_string(), Json::from(p.url.as_str())),
            ("editable".into(), false.into()),
            ("frameId".into(), Json::Number(self.frame_number() as f64)),
        ];
        let mut say = |k: &str, v: Option<&str>| {
            info.extend(v.map(|v| (k.to_string(), Json::from(v))));
        };
        say("selectionText", selected.as_deref());
        say("linkUrl", link.as_ref().map(Url::as_str));
        say("srcUrl", picture.as_ref().map(Url::as_str));
        say("mediaType", picture.as_ref().map(|_| "image"));
        let one = |(e, i): (Arc<Extension>, crate::extensions::MenuItem)| {
            let title = i.says.get("title").text().unwrap_or(&e.name).to_string();
            let t: String = selected
                .as_deref()
                .unwrap_or_default()
                .chars()
                .take(40)
                .collect();
            let mut info = info.clone();
            info.push(("menuItemId".into(), i.id.clone()));
            menu::MenuItem {
                label: title.replace("%s", &t).replace('&', ""),
                keys: String::new(),
                enabled: i.says.get("enabled").flag() != Some(false),
                command: Some(menu::Command::Extension(
                    e.id.clone(),
                    Json::Map(info).to_string(),
                )),
            }
        };
        m.menus(&kinds, &p.url).into_iter().map(one).collect()
    }

    /// An extension's item in a menu was chosen.
    pub(crate) fn extension_item(&mut self, id: &str, info: &str) {
        let e = self.fetcher.extensions().get(id);
        let (Some(e), Some(m)) = (e, self.manager()) else {
            return;
        };
        if crate::extensions::is_far() {
            return crate::extensions::far(crate::extensions::FarCall::MenuClick {
                ext: e.id.clone(),
                tab: self.tab_id,
                info: info.to_string(),
            });
        }
        self.sync_extensions();
        m.grant(&e, self.tab_id);
        let info = Json::parse(info).unwrap_or_default();
        let args = Json::List(vec![info, m.tab_for(&e, self.tab_id)]);
        m.fire(&e, "contextMenus.onClicked", &args);
    }

    /// The name shown for a button under the mouse.
    pub(crate) fn extension_title(&self, i: usize) -> Option<String> {
        let (e, _) = self.extension_buttons().into_iter().nth(i)?;
        let t = self.manager()?.action(&e, Some(self.tab_id), "Title");
        t.text().map(str::to_string)
    }
}

/// What came of a wish.
struct Wished(Result<Json, String>);

impl Wished {
    fn map(self, f: impl FnOnce(Json) -> Json) -> Wished {
        Wished(self.0.map(f))
    }

    fn transpose_later(self) -> Option<Result<Json, String>> {
        Some(self.0)
    }
}
