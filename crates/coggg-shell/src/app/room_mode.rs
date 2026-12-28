//! The app in a room (3.4): it shows only what is below the toolbar, and
//! what belongs to the window (going to another site, new tabs, menus) is
//! handed to it as [`RoomOut`] instead of being done here.

use super::*;
use coggg_browser::broker::site_owns;
use coggg_browser::referrer::Asker;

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
        initiator: Option<Asker>,
    },
    /// Back or forward past the first or last page the room has.
    HistoryStep { tab: u64, step: i32 },
    OpenTab {
        tab: u64,
        url: Url,
        background: bool,
        initiator: Option<Asker>,
        /// The window the opening page holds for it, and that page's own
        /// window (0 if none).
        opened: u64,
        opener: u64,
    },
    Menu {
        tab: u64,
        menu: u64,
        x: f32,
        y: f32,
        items: Vec<(String, String, bool)>,
        link: Option<Url>,
        selection: String,
    },
    /// See [`crate::room::order`].
    Order { what: u8, arg: String },
    /// The page shown, printed (3.8).
    Printed { pdf: Vec<u8> },
    /// About a frame whose page is of another site.
    Frame {
        tab: u64,
        frame: u64,
        act: crate::room::FrameAct,
    },
    /// Anything that needs nothing done to it.
    Say(crate::room::FromRoom),
}

/// What a room's app keeps for itself.
#[derive(Debug, Default)]
pub struct RoomMode {
    pub(crate) link: Rc<guests::Link>,
    pub(crate) menu: Option<(u64, Vec<menu::MenuItem>)>,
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
        let link = Rc::new(guests::Link {
            site: site.to_string(),
            ..Default::default()
        });
        self.link = Some(link.clone());
        self.room = Some(Box::new(RoomMode {
            link,
            ..Default::default()
        }));
    }

    pub fn in_room(&self) -> bool {
        self.room.is_some()
    }

    pub fn take_room_out(&mut self) -> Vec<RoomOut> {
        match &self.link {
            Some(l) => std::mem::take(&mut l.out.borrow_mut()),
            None => Vec::new(),
        }
    }

    pub(crate) fn room_out(&self, o: RoomOut) {
        if let Some(l) = &self.link {
            l.out.borrow_mut().push(o);
        }
    }

    /// The window's number for the tab shown, or for the frame this is.
    fn own_number(&self) -> u64 {
        if self.is_guest {
            self.host_tab
        } else {
            self.tab_id
        }
    }

    /// In a room, whether a page at `url` may be loaded here at the top of a
    /// tab.
    pub(crate) fn room_owns(&self, url: &Url) -> bool {
        match &self.room {
            None => true,
            Some(r) => {
                site_owns(&r.link.site, url)
                    || (r.link.site.starts_with("opaque:")
                        && matches!(url.scheme(), "data" | "about"))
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
        initiator: &Option<Asker>,
    ) -> bool {
        if self.room.is_none() {
            return false;
        }
        let Some(url) = url else {
            // Back or forward past what this room has: the window has more.
            let step = match req {
                NavRequest::Back => -1,
                NavRequest::Forward => 1,
                _ => return false,
            };
            let tab = self.own_number();
            self.room_out(RoomOut::HistoryStep { tab, step });
            return true;
        };
        if self.room_owns(url) {
            return false;
        }
        let tab = self.own_number();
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
        if self.link.is_none() {
            return false;
        }
        let Some(coggg_browser::NavError::OtherSite(next)) = &page.error else {
            return false;
        };
        let Ok(url) = Url::parse(next) else {
            return false;
        };
        let Some(was) = self.loading.take() else {
            return false;
        };
        let replace = matches!(was.request, NavRequest::Replace(_));
        if self.room.is_none() {
            // A frame of a page here: another room has the page for it now.
            let req = match replace {
                true => NavRequest::Replace(url),
                false => NavRequest::Go(url),
            };
            self.request_with(req, None, was.from);
            return true;
        }
        let tab = self.own_number();
        self.room_out(RoomOut::Navigate {
            tab,
            url,
            replace,
            post: None,
            initiator: was.from,
        });
        true
    }

    /// In a room, a new tab is the window's to open. True if it was handed
    /// over.
    pub(crate) fn room_open_tab(
        &mut self,
        url: &Url,
        background: bool,
        initiator: Option<Asker>,
        opened: Option<u64>,
    ) -> bool {
        if self.room.is_none() {
            return false;
        }
        let tab = self.own_number();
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

    /// In a room, CoGgg's own pages open in the window.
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
        let tab = self.own_number();
        let Some(r) = self.room.as_mut() else {
            return false;
        };
        let id = coggg_script::unique();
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
        r.link.out.borrow_mut().push(RoomOut::Menu {
            tab,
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
        let Some((_, items)) = r.menu.take_if(|m| m.0 == menu) else {
            return;
        };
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
    pub fn load_as(&mut self, req: NavRequest, post: Option<PostData>, initiator: Option<Asker>) {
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
        // The window says later which of them is shown.
        let away = self.away;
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
        self.away = away;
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
