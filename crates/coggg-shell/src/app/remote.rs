//! Tabs whose pages are in rooms (3.4), as the window sees them: where they
//! go, what they show, and what is sent to them.

use super::*;
use crate::room::host::{apply_shown, apply_strips, FarTarget, News, Remote, Rooms};
use crate::room::{command, load, mouse, FromRoom, ToRoom, WireKey};
use coggg_browser::broker::Answer;
use coggg_browser::referrer::Asker;

impl BrowserApp {
    /// Whether this app is a window whose pages run in rooms.
    fn windows_rooms(&self) -> Option<std::rc::Rc<crate::room::host::Rooms>> {
        if self.room.is_some() || self.within.is_some() {
            return None;
        }
        self.rooms.clone()
    }

    /// The size a room draws at: the window below the toolbar, without an
    /// extension's side panel. And the screen's scale.
    pub(crate) fn room_size(&self) -> (f32, f32, f32) {
        let top = self.chrome_height();
        (
            (self.width - self.side_width()).max(100.0),
            (self.height - top).max(100.0),
            self.scale,
        )
    }

    /// The window's part of a navigation when pages run in rooms. True if
    /// it is taken care of here.
    pub(crate) fn remote_navigation(
        &mut self,
        req: &NavRequest,
        target: Option<&Url>,
        post: &Option<PostData>,
        initiator: &Option<Asker>,
    ) -> bool {
        let Some(rooms) = self.windows_rooms() else {
            return false;
        };
        let here = self.nav.history.index().unwrap_or(0);
        match req {
            NavRequest::Reload => {
                if self.remote.is_some() {
                    self.room_send(ToRoom::Command {
                        what: command::RELOAD,
                        arg: String::new(),
                    });
                    return true;
                }
                false
            }
            NavRequest::Back | NavRequest::Forward => {
                let Some(url) = target else {
                    return false;
                };
                let step: isize = if *req == NavRequest::Back { -1 } else { 1 };
                let to = here as isize + step;
                if to < 0 {
                    return false;
                }
                let to = to as usize;
                // Within what the room has: its own Back and Forward, which
                // keep what scripts did with the history.
                if let Some(r) = &self.remote {
                    if to >= r.start && to < r.start + r.len {
                        let what = if step < 0 {
                            command::BACK
                        } else {
                            command::FORWARD
                        };
                        self.room_send(ToRoom::Command {
                            what,
                            arg: String::new(),
                        });
                        return true;
                    }
                }
                let url = url.clone();
                match rooms.key_for(&url) {
                    // One of the window's own pages: loaded here.
                    None => {
                        self.leave_remote();
                        false
                    }
                    Some(site) => {
                        self.nav.history.go_to(to);
                        self.go_remote(&site, url, load::HISTORY, None, None, to);
                        true
                    }
                }
            }
            NavRequest::Go(_) | NavRequest::Replace(_) => {
                let Some(url) = target else {
                    return false;
                };
                let Some(site) = rooms.key_for(url) else {
                    self.leave_remote();
                    return false;
                };
                let url = url.clone();
                let replace = matches!(req, NavRequest::Replace(_));
                let same = self
                    .remote
                    .as_ref()
                    .and_then(|r| rooms.with_room(r.room, |room| room.site == site))
                    .unwrap_or(false);
                if same {
                    // The room adds it to its history and tells us.
                    self.tell_rooms_extensions_if(true);
                    let r = self.remote.as_ref().map(|r| r.room).unwrap_or(0);
                    rooms.send(
                        r,
                        &ToRoom::Load {
                            tab: self.tab_id,
                            url,
                            kind: if replace { load::REPLACE } else { load::GO },
                            post: post.clone().map(PostData::wire),
                            initiator: initiator.clone(),
                            opener: 0,
                        },
                    );
                    rooms.knock(r);
                    return true;
                }
                let at = if replace || self.nav.history.entries().is_empty() {
                    if replace {
                        self.nav.history.replace_page(url.clone());
                    } else {
                        self.nav.history.push(url.clone());
                    }
                    self.nav.history.index().unwrap_or(0)
                } else {
                    self.nav.history.push(url.clone());
                    self.nav.history.index().unwrap_or(0)
                };
                let kind = if replace { load::REPLACE } else { load::GO };
                self.go_remote(&site, url, kind, post.clone(), initiator.clone(), at);
                true
            }
        }
    }

    /// Show the page at `url` from the room for `site`, at entry `at` of the
    /// tab's history.
    fn go_remote(
        &mut self,
        site: &str,
        url: Url,
        kind: u8,
        post: Option<PostData>,
        initiator: Option<Asker>,
        at: usize,
    ) {
        let Some(rooms) = self.windows_rooms() else {
            return;
        };
        let size = self.room_size();
        // The room knows the extensions' scripts before the page comes.
        self.tell_rooms_extensions_if(true);
        let room = match rooms.room_for(site, size, self.zoom) {
            Ok(r) => {
                self.note_processes();
                r
            }
            Err(e) => {
                self.status_message = Some(e);
                return;
            }
        };
        if self.remote.as_ref().is_some_and(|r| r.room != room) {
            self.leave_remote();
        }
        if self.remote.is_none() {
            self.forget_local_page();
            self.remote = Some(Remote {
                room,
                told: size,
                ..Default::default()
            });
            rooms.add_tab(room, self.tab_id);
        }
        if let Some(r) = self.remote.as_mut() {
            r.start = at;
            r.len = 1;
            r.url = Some(url.clone());
            r.loading = true;
        }
        if !self.address.focused {
            self.address.set_text(url.as_str());
        }
        let tab = self.tab_id;
        rooms.send(
            room,
            &ToRoom::Load {
                tab,
                url,
                kind: if kind == load::REPLACE {
                    load::GO
                } else {
                    kind
                },
                post: post.map(PostData::wire),
                initiator,
                opener: match self.pending_opener.take() {
                    Some(far) => {
                        self.opened_tab = Some(tab);
                        far
                    }
                    None => 0,
                },
            },
        );
        rooms.show(room, tab);
        rooms.knock(room);
    }

    /// The tab's page leaves its room.
    pub(crate) fn leave_remote(&mut self) {
        if let Some(r) = self.remote.take() {
            if let Some(rooms) = self.rooms.clone() {
                self.end_hosted_of(&rooms, r.room, self.tab_id);
                rooms.remove_tab(r.room, self.tab_id);
            }
        }
    }

    /// The page shown here goes; the tab keeps its history.
    fn forget_local_page(&mut self) {
        let nav = std::mem::take(&mut self.nav);
        let id = self.tab_id;
        let window = self.window.clone();
        let zoom = self.zoom;
        let address = self.address.clone();
        let _old = self.stash();
        let mut fresh = TabState::fresh(zoom, Seat::new(None, 0, None));
        fresh.tab_id = id;
        fresh.window = window;
        fresh.nav = nav;
        self.unstash(fresh);
        self.address = address;
    }

    /// The remote page of the tab numbered `tab`, wherever the tab is.
    fn remote_of(&mut self, tab: u64) -> Option<&mut Remote> {
        if self.tab_id == tab {
            return self.remote.as_mut();
        }
        self.tabs
            .iter_mut()
            .flatten()
            .find(|t| t.tab_id == tab)
            .and_then(|t| t.remote.as_mut())
    }

    pub(crate) fn index_of_tab(&self, tab: u64) -> Option<usize> {
        if self.tab_id == tab {
            return Some(self.active);
        }
        self.tabs
            .iter()
            .position(|t| t.as_ref().is_some_and(|t| t.tab_id == tab))
    }

    /// Take in what the rooms said. True if the window should be drawn
    /// again.
    pub fn room_news(&mut self) -> bool {
        let Some(rooms) = self.rooms.clone() else {
            return false;
        };
        self.tell_rooms_extensions();
        let news = rooms.take_news();
        let mut seen = false;
        for n in news {
            match n {
                News::From(room, m) => {
                    // What only goes on to another room changes nothing here.
                    seen |= !matches!(
                        *m,
                        FromRoom::GuestIs { .. }
                            | FromRoom::Word { .. }
                            | FromRoom::PortWord { .. }
                            | FromRoom::Frame { .. }
                            | FromRoom::Here { .. }
                    );
                    self.room_said(room, *m);
                }
                News::Gone(room, why) => {
                    seen = true;
                    self.room_gone(room, &why);
                }
            }
        }
        if seen {
            self.note_processes();
        }
        let asked = self.sheet.is_some();
        self.mind_rooms();
        seen || asked != self.sheet.is_some()
    }

    /// What `coggg://processes` shows.
    pub fn note_processes(&self) {
        let Some(rooms) = &self.rooms else { return };
        let rows = rooms
            .list()
            .into_iter()
            .map(
                |(_, site, pid, sandbox, tabs)| coggg_browser::settings::ProcessRow {
                    site,
                    pid,
                    sandbox,
                    tabs,
                },
            );
        // And the processes that play their films (`coggg --media`).
        let row = |kind: &'static str| {
            move |(site, pid, sandbox): (String, u32, String)| coggg_browser::settings::ProcessRow {
                site: format!("{kind}:{site}"),
                pid,
                sandbox,
                tabs: 0,
            }
        };
        let films = rooms.films().into_iter().map(row("films"));
        // And those that draw 3D canvases (`coggg --graphics`).
        let pictures = rooms.pictures().into_iter().map(row("graphics"));
        let ears = rooms.ears().into_iter().map(row("microphone"));
        let more = films.chain(pictures).chain(ears);
        self.fetcher.set_processes(Some(rows.chain(more).collect()));
    }

    fn room_said(&mut self, room: u64, m: FromRoom) {
        let Some(rooms) = self.rooms.clone() else {
            return;
        };
        let mut m = Some(m);
        if self.room_extension_news(room, &mut m) || self.hosted_said(&rooms, room, &mut m) {
            return;
        }
        let Some(m) = m else { return };
        match m {
            FromRoom::Here { turn } => rooms.answered(room, turn),
            FromRoom::Ready { pid, sandbox } => {
                rooms.with_room(room, |r| {
                    r.pid = pid;
                    r.sandbox = sandbox;
                });
            }
            FromRoom::Strips {
                tab,
                width,
                height,
                strips,
            } => {
                if let Some(r) = self.remote_of(tab).filter(|r| r.room == room) {
                    apply_strips(r, width, height, &strips);
                }
            }
            FromRoom::Shown {
                tab,
                width,
                height,
                turn,
                strips,
            } => {
                let memory = rooms.with_room(room, |r| r.memory.clone()).flatten();
                let r = self.remote_of(tab).filter(|r| r.room == room);
                if let (Some(r), Some(m)) = (r, memory) {
                    apply_shown(r, width, height, &strips, &m);
                }
                rooms.send(room, &ToRoom::Seen { turn });
            }
            FromRoom::State {
                tab,
                url,
                title,
                loading,
                entries,
                index,
                cursor,
                error,
                back,
                forward,
                typing,
            } => {
                let Some(i) = self.index_of_tab(tab) else {
                    return;
                };
                let ok = self.with_tab(i, |app| {
                    let Some(r) = app.remote.as_mut().filter(|r| r.room == room) else {
                        return false;
                    };
                    r.url = url.clone();
                    r.title = title;
                    if r.loading && !loading {
                        crate::tidy::soon();
                    }
                    r.loading = loading;
                    r.cursor = cursor;
                    r.error = error;
                    (r.back, r.forward) = (back, forward);
                    r.typing = typing;
                    if !entries.is_empty() {
                        r.len = entries.len();
                        let start = r.start;
                        app.nav.history.adopt(start, &entries, index as usize);
                    }
                    true
                });
                if ok && i == self.active && !self.address.focused {
                    if let Some(u) = url {
                        self.address.set_text(u.as_str());
                    }
                }
                if ok {
                    self.note_visit(i);
                }
            }
            FromRoom::Navigate {
                tab,
                url,
                replace,
                post,
                initiator,
            } => {
                let Some(i) = self.index_of_tab(tab) else {
                    return;
                };
                let mut post = post.map(PostData::unwire);
                if let (Some(p), Some(site)) =
                    (post.as_mut(), rooms.with_room(room, |r| r.site.clone()))
                {
                    self.fetcher.keep_own_uploads(p, &site);
                }
                let req = if replace {
                    NavRequest::Replace(url)
                } else {
                    NavRequest::Go(url)
                };
                // The one page of CoGgg's own that a web page may lead to.
                let warned = matches!(&req, NavRequest::Go(u) | NavRequest::Replace(u)
                    if u.scheme() == "coggg" && u.host_str() == Some("warning"));
                let initiator = initiator.filter(|_| !warned);
                self.with_tab(i, |app| app.request_with(req, post, initiator));
            }
            FromRoom::HistoryStep { tab, step } => {
                let Some(i) = self.index_of_tab(tab) else {
                    return;
                };
                let req = if step < 0 {
                    NavRequest::Back
                } else {
                    NavRequest::Forward
                };
                self.with_tab(i, |app| app.request_with(req, None, None));
            }
            FromRoom::OpenTab {
                tab: _,
                url,
                background,
                initiator,
                opened,
                opener,
            } => {
                // The new tab's page gets a window for its opener, and the
                // opener's page one for the new tab, both through here.
                let opener_far =
                    (opener != 0).then(|| rooms.far_id(None, self.as_known(room, opener)));
                self.pending_opener = opener_far;
                self.opened_tab = None;
                if background {
                    self.open_behind(url, None, initiator);
                } else {
                    self.open_tab(url);
                }
                self.pending_opener = None;
                if let (Some(far), Some(tab)) = (opener_far, self.opened_tab) {
                    rooms.give_far(far, tab);
                }
                if let Some(tab) = self.opened_tab.take().filter(|_| opened != 0) {
                    let far = rooms.far_id(Some(room), FarTarget::Tab(tab));
                    rooms.send(
                        room,
                        &ToRoom::Far {
                            window: opened,
                            far,
                        },
                    );
                }
            }
            FromRoom::Word {
                far,
                from,
                origin,
                meant,
                values,
            } => self.room_word(&rooms, room, far, from, origin, meant, values),
            // The room's reader has passed these on already.
            FromRoom::Film { .. } | FromRoom::Pictures { .. } | FromRoom::Call { .. } => {}
            FromRoom::Microphone { on: true } if rooms.hears(room) => {
                self.hearing.rooms.insert(room);
            }
            FromRoom::Microphone { .. } => {
                self.hearing.rooms.remove(&room);
            }
            FromRoom::Menu {
                tab,
                menu,
                x,
                y,
                items,
                link: _,
                selection: _,
            } => {
                let items = items
                    .into_iter()
                    .enumerate()
                    .map(|(i, (label, keys, enabled))| menu::MenuItem {
                        command: (!label.is_empty()).then_some(match label == "Paste" {
                            true => menu::Command::RoomPaste(room, menu, i as u32),
                            false => menu::Command::Room(room, menu, i as u32),
                        }),
                        label,
                        keys,
                        enabled,
                    })
                    .collect();
                let top = self.chrome_height();
                // Of a page in a frame, it is the frame's corner that the
                // place is from.
                let (dx, dy) = self.hosted_offset(tab);
                self.show_room_menu(items, (x + dx, y + dy + top));
            }
            FromRoom::Printed { pdf } => self.room_printed(room, pdf.0),
            FromRoom::Access { tab, news } => {
                if tab == self.tab_id && self.remote.as_ref().is_some_and(|r| r.room == room) {
                    self.access_came(news);
                }
            }
            FromRoom::Order { what, arg } => match what {
                crate::room::order::OPEN_INTERNAL => self.open_internal(&arg),
                crate::room::order::STATUS => self.status_message = Some(arg),
                crate::room::order::FULLSCREEN => match arg.as_str() {
                    // Only the page in front may fill the screen.
                    "1" | "0" if self.remote.as_ref().map(|r| r.room) == Some(room) => {
                        self.page_full_changed(arg == "1")
                    }
                    "1" | "0" => {}
                    _ => self.host_commands.push(HostCommand::ToggleFullscreen),
                },
                crate::room::order::PICK_FILES => self.room_wants_files(room, &arg),
                crate::room::order::PASSKEY => self.room_wants_passkey(room, &arg),
                crate::room::order::MICROPHONE => self.room_wants_microphone(room, &arg),
                _ => {}
            },
            FromRoom::Ask { id, ask } => {
                let answer = match ask {
                    ask @ (coggg_browser::broker::Ask::ClipboardText {}
                    | coggg_browser::broker::Ask::ClipboardHtml {}) => {
                        if rooms.may_paste(room) {
                            let html = ask == coggg_browser::broker::Ask::ClipboardHtml {};
                            let text = match html {
                                true => self.clipboard.get_html(),
                                false => self.clipboard.get_text(),
                            };
                            Answer::Text {
                                text: text.unwrap_or_default(),
                            }
                        } else {
                            Answer::Refused {
                                why: "the user didn't paste".into(),
                            }
                        }
                    }
                    coggg_browser::broker::Ask::SetClipboardText { text, html } => {
                        // Only from what the user copies (the room's own
                        // check), and only text and HTML.
                        match html {
                            Some(html) => self.clipboard.set_html(&html, &text),
                            None => self.clipboard.set_text(&text),
                        };
                        Answer::Ok {}
                    }
                    _ => Answer::Refused {
                        why: "not here".into(),
                    },
                };
                rooms.answer(room, id, answer);
            }
            FromRoom::Evaluated { tab: _, value } => {
                self.last_eval = Some(value);
            }
            FromRoom::SocketOrder { .. } => {}
            // Taken in by `room_extension_news`.
            FromRoom::ExtAsk { .. }
            | FromRoom::ExtGone { .. }
            | FromRoom::MenuClick { .. }
            | FromRoom::WishDone { .. } => {}
            FromRoom::Frame { tab, frame, act } => self.frame_act(&rooms, room, tab, frame, act),
            FromRoom::GoFar {
                tab,
                far,
                url,
                replace,
                post,
                initiator,
            } => self.go_far(&rooms, room, tab, far, url, replace, post, initiator),
            FromRoom::PortWord { port, values } => rooms.port_word(room, port, values),
            FromRoom::GuestIs { .. } => {}
        }
    }

    /// A page of room `room` posts a message to the far window `far`.
    #[allow(clippy::too_many_arguments)]
    fn room_word(
        &mut self,
        rooms: &Rooms,
        room: u64,
        far: u64,
        from: u64,
        origin: String,
        meant: String,
        values: Vec<crate::room::WireDatum>,
    ) {
        // A room says only what its own pages say, and only to windows the
        // window told it about.
        let Some(site) = rooms.with_room(room, |r| r.site.clone()) else {
            return;
        };
        let honest = match Url::parse(&origin) {
            Ok(u) => coggg_browser::broker::site_owns(&site, &u),
            Err(_) => origin == "null",
        };
        let Some(target) = rooms.far_target(room, far).filter(|_| honest) else {
            return;
        };
        let (to_room, tab, window) = match target {
            FarTarget::Window { room, window } => (room, 0, window),
            FarTarget::Tab(tab) => {
                let Some(r) = self.hosted_room(tab).or(self.remote_room_of(tab)) else {
                    return;
                };
                (r, tab, 0)
            }
        };
        let from = rooms.far_id(Some(to_room), self.as_known(room, from));
        let mut values = values;
        rooms.move_ports(room, to_room, &mut values);
        rooms.send(
            to_room,
            &ToRoom::Word {
                tab,
                window,
                from,
                origin,
                meant,
                values,
            },
        );
    }

    /// The room that tab `tab` (by its number) shows a page of.
    pub(crate) fn remote_room_of(&self, tab: u64) -> Option<u64> {
        if self.tab_id == tab {
            return self.remote.as_ref().map(|r| r.room);
        }
        self.tabs
            .iter()
            .flatten()
            .find(|t| t.tab_id == tab)
            .and_then(|t| t.remote.as_ref().map(|r| r.room))
    }

    /// A room's process ended: its tabs show what happened, the rest go on.
    fn room_gone(&mut self, room: u64, why: &str) {
        self.hearing.rooms.remove(&room);
        self.room_extensions_gone(room);
        let tabs: Vec<usize> = (0..self.tabs.len())
            .filter(|&i| {
                if i == self.active {
                    self.remote.as_ref().is_some_and(|r| r.room == room)
                } else {
                    self.tabs[i]
                        .as_ref()
                        .and_then(|t| t.remote.as_ref())
                        .is_some_and(|r| r.room == room)
                }
            })
            .collect();
        for i in tabs {
            self.with_tab(i, |app| {
                let url = app.remote.take().and_then(|r| r.url);
                if let Some(u) = url {
                    app.nav.history.replace_current(u);
                }
                app.page_crashed(&coggg_browser::crash::Crash {
                    stage: "running the page in its own process".into(),
                    detail: format!("The page's process stopped: {why}."),
                    report: None,
                });
                app.status_message =
                    Some("This page's process stopped. Reload starts it again.".into());
            });
        }
        if let Some(rooms) = self.rooms.clone() {
            self.hosted_gone(&rooms, room, why);
            rooms.forget(room);
        }
    }

    /// Note a page shown from a room in the history list (the window's
    /// profile), once it has a title.
    /// Start every room again, with the pages its tabs show: after what sites
    /// keep was cleared, no room holds on to a copy.
    pub(crate) fn restart_rooms(&mut self) {
        let Some(rooms) = self.rooms.clone() else {
            return;
        };
        let all = rooms.list();
        if all.is_empty() {
            return;
        }
        for (id, ..) in &all {
            self.room_extensions_gone(*id);
        }
        let mut again = Vec::new();
        for i in 0..self.tabs.len() {
            let url = self.with_tab(i, |app| app.remote.take().and_then(|r| r.url));
            again.extend(url.map(|u| (i, u)));
        }
        rooms.end_all();
        self.hosted.clear();
        for (i, url) in again {
            self.with_tab(i, |app| {
                app.request_with(NavRequest::Replace(url), None, None)
            });
        }
    }

    /// A page a room has shown goes into the history (the room keeps none).
    fn note_visit(&mut self, i: usize) {
        let visit = self.with_tab(i, |app| {
            let r = app.remote.as_mut()?;
            let url = r.url.clone().filter(|_| !r.loading && !r.error)?;
            if r.visited.as_ref() == Some(&url) {
                return None;
            }
            r.visited = Some(url.clone());
            Some((url, r.title.clone()))
        });
        if let Some((url, title)) = visit {
            self.fetcher.profile().record_visit(
                url.as_str(),
                &title,
                coggg_browser::profile::now(),
            );
        }
    }

    /// Draw the tab's page as its room last drew it.
    pub(crate) fn draw_remote(&mut self, canvas: &mut Canvas) {
        let top = self.chrome_height();
        let size = self.room_size();
        let (Some(rooms), Some(r)) = (self.rooms.clone(), self.remote.as_mut()) else {
            return;
        };
        if r.told != size {
            r.told = size;
            rooms.send(
                r.room,
                &ToRoom::Size {
                    width: size.0,
                    height: size.1,
                    scale: size.2,
                },
            );
        }
        let s = canvas.scale;
        let y0 = (top * s).round() as usize;
        let pw = canvas.pixmap.width() as usize;
        let ph = canvas.pixmap.height() as usize;
        let row = r.width as usize * 4;
        let copy = row.min(pw * 4);
        let data = canvas.pixmap.data_mut();
        if r.width == 0 {
            let page = Rect::new(0.0, top, size.0, size.1);
            canvas.fill_rect(page, rgb(0xffffff), page);
            return;
        }
        for y in 0..r.height as usize {
            let dy = y0 + y;
            if dy >= ph {
                break;
            }
            let to = &mut data[dy * pw * 4..dy * pw * 4 + copy];
            if self.gpu_page {
                // The card puts the page there.
                to.fill(0);
            } else {
                to.copy_from_slice(&r.pixels[y * row..y * row + copy]);
            }
        }
    }

    /// The picture of the page in a room, for the graphics card, with the
    /// rows that changed since it was last asked for.
    pub fn page_layer(&mut self) -> Option<crate::gpu::Layer<'_>> {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let y = (self.chrome_height() * self.scale).round().max(0.0) as u32;
        let r = self.remote.as_mut()?;
        if r.width == 0 || r.height == 0 {
            return None;
        }
        if r.id == 0 {
            r.id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            r.changed = None;
        }
        let changed = r.changed.take().or(Some((0, 0)));
        let r = self.remote.as_ref()?;
        Some(crate::gpu::Layer {
            id: r.id,
            x: 0,
            y,
            width: r.width,
            height: r.height,
            pixels: &r.pixels,
            changed: if r.pictures == 0 { None } else { changed },
        })
    }

    /// Whether the point is over the room's part of the window.
    pub(crate) fn over_room(&self, x: f32, y: f32) -> bool {
        if self.remote.is_none() {
            return false;
        }
        let top = self.chrome_height();
        let (w, h, _) = self.room_size();
        x >= 0.0 && x < w && y >= top && y < top + h
    }

    fn room_send(&self, m: ToRoom) {
        if let (Some(rooms), Some(r)) = (&self.rooms, &self.remote) {
            rooms.send(r.room, &m);
            // Whatever the user does, but for moving the mouse.
            let moved = matches!(
                m,
                ToRoom::Mouse {
                    what: mouse::MOVE | mouse::LEAVE,
                    ..
                } | ToRoom::Key { up: true, .. }
            );
            if !moved {
                rooms.knock(r.room);
            }
        }
    }

    /// Mouse input over the room's part goes to the room. True if it did.
    pub(crate) fn remote_mouse(&mut self, what: u8, x: f32, y: f32) -> bool {
        let Some(r) = self.remote.as_mut() else {
            return false;
        };
        let pressed = r.pressed;
        let over = {
            let top = self.chrome_height();
            let (w, h, _) = self.room_size();
            x >= 0.0 && x < w && y >= top && y < top + h
        };
        let top = self.chrome_height();
        match what {
            mouse::DOWN | mouse::MIDDLE | mouse::RIGHT if !over => return false,
            mouse::MOVE if !over && !pressed => {
                if self.remote.as_ref().is_some_and(|r| r.cursor != 0) {
                    if let Some(r) = self.remote.as_mut() {
                        r.cursor = 0;
                    }
                    self.room_send(ToRoom::Mouse {
                        what: mouse::LEAVE,
                        x: -1.0,
                        y: -1.0,
                        mods: self.mods_now().into(),
                    });
                }
                return false;
            }
            mouse::UP if !pressed => return false,
            _ => {}
        }
        if let Some(r) = self.remote.as_mut() {
            match what {
                mouse::DOWN => r.pressed = true,
                mouse::UP => r.pressed = false,
                _ => {}
            }
        }
        self.address.blur();
        if what == mouse::DOWN {
            self.room_input_at = Some(std::time::Instant::now());
        }
        self.room_send(ToRoom::Mouse {
            what,
            x,
            y: y - top,
            mods: self.mods_now().into(),
        });
        true
    }

    /// The wheel over the room's part goes to the room.
    pub(crate) fn remote_wheel(&mut self, dx: f32, dy: f32) -> bool {
        let (x, y) = self.mouse;
        if !self.over_room(x, y) {
            return false;
        }
        self.room_send(ToRoom::Wheel { dx, dy });
        true
    }

    /// A key for the page goes to the room. True if it did.
    pub(crate) fn remote_key(&mut self, key: &Key, mods: Mods, up: bool) -> bool {
        if self.remote.is_none() || self.focused_field() == Some(Field::Address) {
            return false;
        }
        if !up && mods.primary() {
            if let Key::Char(c) = key {
                if c.eq_ignore_ascii_case("v") {
                    if let (Some(rooms), Some(r)) = (&self.rooms, &self.remote) {
                        rooms.paste_allowed(r.room);
                    }
                }
            }
        }
        if !up {
            self.room_input_at = Some(std::time::Instant::now());
        }
        self.room_send(ToRoom::Key {
            key: WireKey(key.clone()),
            mods: mods.into(),
            place: self.key_place.0.clone(),
            held: self.key_place.1,
            up,
        });
        true
    }

    /// A command that acts on the page goes to the room. True if it did.
    pub(crate) fn remote_command(&mut self, what: u8, arg: &str) -> bool {
        if self.remote.is_none() {
            return false;
        }
        if what == command::PASTE {
            if let (Some(rooms), Some(r)) = (&self.rooms, &self.remote) {
                rooms.paste_allowed(r.room);
            }
        }
        self.room_send(ToRoom::Command {
            what,
            arg: arg.to_string(),
        });
        true
    }

    /// The room's tab is shown now (another tab was selected).
    pub(crate) fn remote_shown(&mut self) {
        if let (Some(r), Some(rooms)) = (&self.remote, &self.rooms) {
            rooms.show(r.room, self.tab_id);
        }
        self.hide_others();
    }

    /// Pages in tabs behind this one aren't drawn.
    pub(crate) fn hide_others(&self) {
        if let Some(rooms) = &self.rooms {
            rooms.show_only(self.remote.as_ref().map(|r| r.room));
        }
    }

    /// Run `js` in the page shown in its room, and wait for the answer
    /// (tests and the headless tools).
    pub fn eval_remote(&mut self, js: &str) -> bool {
        self.last_eval = None;
        self.remote_command(command::EVAL, js)
    }

    /// The page shown is in a room: its address, title and whether it is
    /// loading.
    pub fn remote_page(&self) -> Option<(Option<Url>, String, bool)> {
        self.remote
            .as_ref()
            .map(|r| (r.url.clone(), r.title.clone(), r.loading))
    }

    /// The remote picture, for tests: (width, height, pixels).
    pub fn remote_picture(&self) -> Option<(u32, u32, &[u8])> {
        self.remote
            .as_ref()
            .map(|r| (r.width, r.height, r.pixels.as_slice()))
    }

    /// How many pictures of the page shown came from its room, with how
    /// many bytes of pixels.
    pub fn remote_counts(&self) -> Option<(u64, u64)> {
        self.remote.as_ref().map(|r| (r.pictures, r.bytes))
    }

    /// The room of the tab shown, if its page is in one.
    pub fn remote_room(&self) -> Option<u64> {
        self.remote.as_ref().map(|r| r.room)
    }

    pub(crate) fn room_send_commit(&self, text: &str) {
        self.room_send(ToRoom::Commit { text: text.into() });
    }

    pub(crate) fn room_send_preedit(&self, text: Option<String>) {
        self.room_send(ToRoom::Preedit { text });
    }

    pub(crate) fn mods_now(&self) -> Mods {
        Mods {
            shift: self.shift_held,
            ctrl: self.primary_held,
            ..Mods::default()
        }
    }
}
