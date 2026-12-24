//! The app in a room (3.4): it shows only what is below the toolbar, and
//! what belongs to the window (going to another site, new tabs, menus) is
//! handed to it as [`RoomOut`] instead of being done here.

use super::*;
use cognet_browser::broker::site_owns;

/// What the app in a room has for the window.
#[derive(Clone, Debug, PartialEq)]
pub enum RoomOut {
    /// Tab `tab` (the app's own number for it) has to load a page this room
    /// doesn't own.
    Navigate {
        tab: u64,
        url: Url,
        replace: bool,
        post: Option<PostData>,
        initiator: Option<Url>,
    },
    /// Back or forward past the first or last page the room has.
    HistoryStep { tab: u64, step: i32 },
    OpenTab {
        tab: u64,
        url: Url,
        background: bool,
        initiator: Option<Url>,
        /// The window the opening page holds for it, and that page's own
        /// window (0 if none).
        opened: u64,
        opener: u64,
    },
    Menu {
        menu: u64,
        x: f32,
        y: f32,
        items: Vec<(String, String, bool)>,
        link: Option<Url>,
        selection: String,
    },
    /// See [`crate::room::order`].
    Order { what: u8, arg: String },
}

/// What a room's app keeps for itself.
#[derive(Debug, Default)]
pub struct RoomMode {
    pub site: String,
    pub out: Vec<RoomOut>,
    menus: u64,
    menu: Option<(u64, Vec<menu::MenuItem>)>,
}

/// One tab as the window sees it.
#[derive(Clone, Debug, PartialEq)]
pub struct TabSummary {
    pub id: u64,
    pub url: Option<Url>,
    pub title: String,
    pub loading: bool,
    pub entries: Vec<Url>,
    pub index: usize,
    pub error: bool,
}

impl BrowserApp {
    /// Run as a room for `site`: see [`crate::room`].
    pub fn enter_room(&mut self, site: &str) {
        self.room = Some(Box::new(RoomMode {
            site: site.to_string(),
            ..Default::default()
        }));
    }

    pub fn in_room(&self) -> bool {
        self.room.is_some()
    }

    pub fn take_room_out(&mut self) -> Vec<RoomOut> {
        match self.room.as_mut() {
            Some(r) => std::mem::take(&mut r.out),
            None => Vec::new(),
        }
    }

    fn room_out(&mut self, o: RoomOut) {
        if let Some(r) = self.room.as_mut() {
            r.out.push(o);
        }
    }

    /// In a room, whether a page at `url` may be loaded here at the top of a
    /// tab.
    pub(crate) fn room_owns(&self, url: &Url) -> bool {
        match &self.room {
            None => true,
            Some(r) => {
                site_owns(&r.site, url)
                    || (r.site.starts_with("opaque:") && matches!(url.scheme(), "data" | "about"))
            }
        }
    }

    /// In a room, a navigation of the top page: handed to the window when
    /// it leaves the room's site. True if it was.
    pub(crate) fn room_navigation(
        &mut self,
        req: &NavRequest,
        url: Option<&Url>,
        post: &Option<PostData>,
        initiator: &Option<Url>,
    ) -> bool {
        if self.room.is_none() || self.within.is_some() {
            return false;
        }
        let Some(url) = url else {
            // Back or forward past what this room has: the window has more.
            let step = match req {
                NavRequest::Back => -1,
                NavRequest::Forward => 1,
                _ => return false,
            };
            let tab = self.tab_id;
            self.room_out(RoomOut::HistoryStep { tab, step });
            return true;
        };
        if self.room_owns(url) {
            return false;
        }
        let tab = self.tab_id;
        self.room_out(RoomOut::Navigate {
            tab,
            url: url.clone(),
            replace: matches!(req, NavRequest::Replace(_)),
            post: post.clone(),
            initiator: initiator.clone(),
        });
        true
    }

    /// A page of this room was redirected to another site: the window sends
    /// the tab there. True if it did.
    pub(crate) fn room_redirected(&mut self, page: &Page) -> bool {
        if self.room.is_none() || self.within.is_some() {
            return false;
        }
        let Some(cognet_browser::NavError::OtherSite(next)) = &page.error else {
            return false;
        };
        let Ok(url) = Url::parse(next) else {
            return false;
        };
        let replace = self
            .loading
            .as_ref()
            .is_some_and(|l| matches!(l.request, NavRequest::Replace(_)));
        self.loading = None;
        let tab = self.tab_id;
        self.room_out(RoomOut::Navigate {
            tab,
            url,
            replace,
            post: None,
            initiator: Some(page.url.clone()),
        });
        true
    }

    /// In a room, a new tab is the window's to open. True if it was handed
    /// over.
    pub(crate) fn room_open_tab(
        &mut self,
        url: &Url,
        background: bool,
        initiator: Option<Url>,
        opened: Option<u64>,
    ) -> bool {
        if self.room.is_none() {
            return false;
        }
        let tab = self.tab_id;
        let opened = opened.unwrap_or(0);
        let opener = crate::mail::office()
            .window(opened)
            .and_then(|w| w.opener)
            .unwrap_or(0);
        self.room_out(RoomOut::OpenTab {
            tab,
            url: url.clone(),
            background,
            initiator,
            opened,
            opener,
        });
        true
    }

    /// The active tab goes by the window's number for it (so that
    /// `sessionStorage` is the window's tab's).
    pub fn set_tab_id(&mut self, id: u64) {
        self.tab_id = id;
    }

    /// The window (for scripts) of tab `i`.
    pub fn tab_window(&self, i: usize) -> Option<u64> {
        if i == self.active {
            return Some(self.window.0);
        }
        self.tabs.get(i)?.as_ref().map(|t| t.window.0)
    }

    /// The page in the active tab was opened by the far window `far`.
    pub fn set_opener(&mut self, far: u64) {
        let mut office = crate::mail::office();
        let stub = office.far_window(far, "null");
        if let Some(w) = office.window_mut(self.window.0) {
            w.opener = Some(stub);
        }
    }

    /// In a room, Cognet's own pages open in the window.
    pub(crate) fn room_open_internal(&mut self, address: &str) -> bool {
        if self.room.is_none() {
            return false;
        }
        self.room_out(RoomOut::Order {
            what: crate::room::order::OPEN_INTERNAL,
            arg: address.to_string(),
        });
        true
    }

    /// In a room, menus are drawn by the window. True if this one was
    /// handed over.
    pub(crate) fn room_menu(&mut self, items: &[menu::MenuItem], at: (f32, f32)) -> bool {
        let link = self.hover_link.as_ref().and_then(|l| Url::parse(l).ok());
        let selection = self.page_selection_text().unwrap_or_default();
        let Some(r) = self.room.as_mut() else {
            return false;
        };
        r.menus += 1;
        let id = r.menus;
        let list = items
            .iter()
            .map(|i| {
                (
                    i.label.clone(),
                    i.keys.clone(),
                    i.enabled && i.command.is_some(),
                )
            })
            .collect();
        r.menu = Some((id, items.to_vec()));
        r.out.push(RoomOut::Menu {
            menu: id,
            x: at.0,
            y: at.1,
            items: list,
            link,
            selection,
        });
        true
    }

    /// The user picked entry `item` of the menu the room asked for.
    pub fn room_picked(&mut self, menu: u64, item: u32) {
        let Some(r) = self.room.as_mut() else {
            return;
        };
        let Some((id, items)) = r.menu.take() else {
            return;
        };
        if id != menu {
            return;
        }
        let command = items.get(item as usize).and_then(|i| i.command.clone());
        if let Some(c) = command {
            self.run_command(c);
        }
    }

    /// The app's numbers for its tabs, in strip order.
    pub fn tab_ids(&self) -> Vec<u64> {
        (0..self.tabs.len())
            .map(|i| match &self.tabs[i] {
                None => self.tab_id,
                Some(t) => t.tab_id,
            })
            .collect()
    }

    /// Where tab number `id` is in the strip.
    pub fn tab_index_of(&self, id: u64) -> Option<usize> {
        self.tab_ids().iter().position(|t| *t == id)
    }

    /// What the window shows of tab `i`.
    pub fn tab_summary(&self, i: usize) -> Option<TabSummary> {
        let (title, loading) = self.tab_info(i);
        let (id, nav, page) = if i == self.active {
            (self.tab_id, &self.nav, self.page.as_ref())
        } else {
            let t = self.tabs.get(i)?.as_ref()?;
            (t.tab_id, &t.nav, t.page.as_ref())
        };
        Some(TabSummary {
            id,
            url: page.map(|p| p.url.clone()),
            title,
            loading,
            entries: nav.history.entries().to_vec(),
            index: nav.history.index().unwrap_or(0),
            error: page.is_some_and(|p| p.is_error()),
        })
    }

    /// Start a load in the active tab as the window asks.
    pub fn load_as(&mut self, req: NavRequest, post: Option<PostData>, initiator: Option<Url>) {
        self.quick_moves = 0;
        self.request_with(req, post, initiator);
    }

    /// Open a fresh tab (in a room: for the window's tab) and make it the
    /// active one. Its number.
    pub fn fresh_tab(&mut self) -> u64 {
        if self.tabs.len() == 1 && self.page.is_none() && self.loading.is_none() {
            return self.tab_id;
        }
        self.remember_scroll();
        let current = self.stash();
        self.tabs[self.active] = Some(current);
        let at = self.tabs.len();
        self.tabs.push(None);
        self.active = at;
        self.address.blur();
        self.unstash(TabState::fresh(
            self.default_zoom(),
            Seat::new(None, 0, None),
        ));
        self.relayout_panel();
        self.tab_id
    }

    /// Close tab `i`, even the last one (a room may be empty for a while).
    pub fn drop_tab(&mut self, i: usize) {
        if i >= self.tabs.len() {
            return;
        }
        if self.tabs.len() == 1 {
            // A clean tab in place of the last one.
            self.stop();
            let fresh = TabState::fresh(self.default_zoom(), Seat::new(None, 0, None));
            let _ = self.stash();
            self.unstash(fresh);
            return;
        }
        self.close_tab(i);
    }

    /// Run `js` in the page shown and say what came of it (tests).
    pub fn evaluate(&mut self, js: &str) -> String {
        self.eval_script(js)
    }
}
