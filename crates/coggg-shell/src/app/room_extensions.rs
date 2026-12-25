//! Extensions and pages in rooms (3.4), on the window's side: the scripts
//! extensions put beside a room's pages run in the room, and what they ask
//! comes here, where the extensions' background scripts and what they keep
//! are. Their answers go back the same way.

use super::*;
use crate::extensions::{Kind, Side, Wish};
use crate::mail::Address;
use crate::room::{FromRoom, ToRoom};
use coggg_browser::extensions::Json;

/// What the window keeps about extensions in rooms.
#[derive(Default)]
pub(crate) struct RoomExtensions {
    /// The scripts of an extension beside a room's page: by room, page,
    /// extension and frame.
    sides: HashMap<(u64, u64, String, u64), Arc<Side>>,
    /// Wishes a room was asked to do: by number, with the room.
    wishes: HashMap<u64, (u64, Wish)>,
    /// When the rooms were last told about the extensions, and the
    /// extensions' serial then.
    told: Option<(Instant, u64)>,
}

/// How often the rooms hear of what the extensions keep for pages.
const TELL_EVERY: Duration = Duration::from_millis(300);

impl BrowserApp {
    /// Tell the rooms which extensions there are, now and then.
    pub(crate) fn tell_rooms_extensions(&mut self) {
        self.tell_rooms_extensions_if(false)
    }

    /// `now`: whether or not it is time (a room is about to load a page).
    pub(crate) fn tell_rooms_extensions_if(&mut self, now: bool) {
        let Some(rooms) = self.rooms.clone() else {
            return;
        };
        let serial = self.fetcher.extensions().serial();
        let due = match self.room_extensions.told {
            Some((at, s)) => now || s != serial || at.elapsed() >= TELL_EVERY,
            None => true,
        };
        if !due {
            return;
        }
        self.room_extensions.told = Some((Instant::now(), serial));
        let active = self.fetcher.extensions().active();
        let list = active
            .iter()
            .map(|e| {
                let (scripts, more) = e.far_state();
                (e.id.clone(), scripts, more)
            })
            .collect();
        let menus = self.manager().map(|m| m.menu_items()).unwrap_or_default();
        let menus = menus
            .into_iter()
            .map(|m| (m.ext, m.id.to_string(), m.says.to_string()))
            .collect();
        rooms.tell_extensions(ToRoom::Extensions { list, menus });
    }

    /// What a room said about extensions. True if it was such a message.
    pub(crate) fn room_extension_news(&mut self, room: u64, m: &mut Option<FromRoom>) -> bool {
        let Some(rooms) = self.rooms.clone() else {
            return false;
        };
        match m.take() {
            Some(FromRoom::ExtAsk {
                ext,
                tab,
                frame,
                url,
                page,
                what,
                id,
                kind,
                values,
            }) => {
                let Some(relay) = rooms.relay(room) else {
                    return true;
                };
                let home = Address { mail: relay, page };
                let refuse = |why: &str| home.tell(id, "refused", vec![why.into()]);
                let (Some(manager), Some(e)) =
                    (self.manager(), self.fetcher.extensions().get(&ext))
                else {
                    refuse("Could not establish connection. Receiving end does not exist.");
                    return true;
                };
                // A room speaks only for its own tabs and its own site.
                let here = self.room_is_in(&rooms, room, tab);
                let site = rooms.with_room(room, |r| (r.site.clone(), here));
                let honest = match (site, Url::parse(&url)) {
                    (Some((site, true)), Ok(u)) => {
                        coggg_browser::broker::site_owns(&site, &u)
                            && (!e.content_for(&u, frame != 0).is_empty()
                                || manager.may_use_tab(&e, tab, &u))
                    }
                    _ => false,
                };
                if !honest {
                    refuse("The page may not speak for this extension");
                    return true;
                }
                let key = (room, page, ext.clone(), frame);
                let side = self
                    .room_extensions
                    .sides
                    .entry(key)
                    .or_insert_with(|| {
                        Arc::new(Side {
                            all: manager.clone(),
                            ext: e.clone(),
                            kind: Kind::Content,
                            shown: "TAB",
                            tab: Some(tab),
                            frame,
                            url: url.clone(),
                        })
                    })
                    .clone();
                let ask = coggg_script::Ask {
                    id,
                    kind,
                    values: values.into_iter().map(|v| v.0).collect(),
                };
                manager.heard(&side, &home, &what, ask);
            }
            Some(FromRoom::ExtGone { page }) => {
                if let (Some(relay), Some(manager)) = (rooms.relay(room), self.manager()) {
                    manager.moved_out(&Address { mail: relay, page });
                }
                self.room_extensions
                    .sides
                    .retain(|k, _| !(k.0 == room && k.1 == page));
            }
            Some(FromRoom::MenuClick { ext, tab, info }) => {
                let owns = Some(self.room_is_in(&rooms, room, tab));
                let e = self.fetcher.extensions().get(&ext);
                if let (Some(true), Some(e), Some(m)) = (owns, e, self.manager()) {
                    self.sync_extensions();
                    m.grant(&e, tab);
                    let info = Json::parse(&info).unwrap_or_default();
                    let args = Json::List(vec![info, m.tab_for(&e, tab)]);
                    m.fire(&e, "contextMenus.onClicked", &args);
                }
            }
            Some(FromRoom::WishDone { id, ok, value }) => {
                let known = self.room_extensions.wishes.remove(&id);
                if let Some((from, w)) = known {
                    if from != room {
                        return true;
                    }
                    let r = if ok {
                        Ok(Json::parse(&value).unwrap_or_default())
                    } else {
                        Err(value)
                    };
                    w.answer(r);
                }
            }
            other => {
                *m = other;
                return false;
            }
        }
        true
    }

    /// A room is gone: so are the extensions' scripts in it.
    pub(crate) fn room_extensions_gone(&mut self, room: u64) {
        let pages: Vec<u64> = self
            .room_extensions
            .sides
            .keys()
            .filter(|k| k.0 == room)
            .map(|k| k.1)
            .collect();
        if let (Some(rooms), Some(manager)) = (self.rooms.clone(), self.manager()) {
            if let Some(relay) = rooms.relay(room) {
                for page in pages {
                    manager.moved_out(&Address {
                        mail: relay.clone(),
                        page,
                    });
                }
            }
        }
        self.room_extensions.sides.retain(|k, _| k.0 != room);
        let gone: Vec<u64> = self
            .room_extensions
            .wishes
            .iter()
            .filter(|(_, (r, _))| *r == room)
            .map(|(id, _)| *id)
            .collect();
        for id in gone {
            if let Some((_, w)) = self.room_extensions.wishes.remove(&id) {
                w.answer(Err("The tab was closed.".into()));
            }
        }
    }

    /// An extension wishes for something in a tab whose page is in a room:
    /// the room does it. True if it was handed over.
    pub(crate) fn wish_for_room(&mut self, w: Wish) -> Result<(), Wish> {
        if !matches!(&*w.what, "css" | "execute") {
            return Err(w);
        }
        let tab = w.arg(0).get("target").get("tabId").number();
        let Some(tab) = tab.map(|t| t as u64) else {
            return Err(w);
        };
        let (Some(room), Some(rooms)) = (self.remote_room_for_tab(tab), self.rooms.clone()) else {
            return Err(w);
        };
        let e = w.side.ext.clone();
        let url = self.remote_url_of(tab);
        let may = url
            .as_ref()
            .is_some_and(|u| w.side.all.may_use_tab(&e, tab, u));
        if !may {
            let u = url.map(|u| u.to_string()).unwrap_or_default();
            w.answer(Err(format!("Cannot access contents of the page \"{u}\". Extension manifest must request permission to access the respective host.")));
            return Ok(());
        }
        let granted = w.side.all.is_granted(&e, tab);
        let id = coggg_script::unique();
        let m = ToRoom::Wish {
            id,
            tab,
            ext: e.id.clone(),
            what: w.what.clone(),
            args: w.args.to_string(),
            granted,
        };
        if !rooms.send(room, &m) {
            w.answer(Err("The tab was closed.".into()));
            return Ok(());
        }
        self.room_extensions.wishes.insert(id, (room, w));
        Ok(())
    }

    /// Whether the room has the page of this tab, or of a frame in it.
    fn room_is_in(&self, rooms: &crate::room::host::Rooms, room: u64, tab: u64) -> bool {
        rooms.with_room(room, |r| r.tabs.contains(&tab)) == Some(true)
            || self
                .hosted
                .iter()
                .any(|h| h.room == room && self.tab_around(h.id) == tab)
    }

    /// The room of the tab numbered `tab`, if its page is in one.
    pub(crate) fn remote_room_for_tab(&self, tab: u64) -> Option<u64> {
        if self.tab_id == tab {
            return self.remote.as_ref().map(|r| r.room);
        }
        let t = self.tabs.iter().flatten().find(|t| t.tab_id == tab)?;
        t.remote.as_ref().map(|r| r.room)
    }

    /// The address of the page a room shows in tab `tab`.
    pub(crate) fn remote_url_of(&self, tab: u64) -> Option<Url> {
        if self.tab_id == tab {
            return self.remote.as_ref()?.url.clone();
        }
        let t = self.tabs.iter().flatten().find(|t| t.tab_id == tab)?;
        t.remote.as_ref()?.url.clone()
    }
}
