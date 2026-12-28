//! Frames whose pages are of another site, and so in another room (3.8).
//!
//! There are three sides to it. In the room of the page around, the frame's
//! app has no page but a [`Guest`]: the last picture of the page, and where
//! the mouse and the keyboard are passed on to. The window stands between the
//! rooms ([`Hosted`]): it finds the room for the page, checks what is said,
//! and passes it on. In the page's own room, the page has an app as a tab
//! has, but one that knows it is in a frame.

use super::frames::{Frame, Going, May, Up, Within};
use super::room_mode::RoomOut;
use super::*;
use crate::canvas::Canvas;
use crate::mail::{office, Seat};
use crate::room::host::{FarTarget, Rooms};
use crate::room::{mouse, FrameAct, FrameNews, FromRoom, Spot, ToRoom};
use coggg_browser::broker::site_owns;
use coggg_browser::framed::Framed;
use coggg_browser::referrer::Asker;
use coggg_browser::wire::{from_bytes, to_bytes, Bytes};
use coggg_browser::Place;
use std::cell::RefCell;
use tiny_skia::{FilterQuality, Pixmap, PixmapPaint, Transform};

/// What a room's apps, those of tabs and of frames, have for the window.
#[derive(Debug, Default)]
pub(crate) struct Link {
    pub site: String,
    pub out: RefCell<Vec<RoomOut>>,
}

/// Instead of a page, in the app of a frame: the page is in another room.
pub(crate) struct Guest {
    link: Rc<Link>,
    /// The number of the tab it is in, and its own.
    tab: u64,
    pub frame: u64,
    /// With where it begins, in its own pixels.
    picture: Option<(u32, Pixmap)>,
    /// The site of the page, as far as is known here.
    site: Option<String>,
    pub typing: bool,
    pub loading: bool,
    pub cursor: u8,
    pub up: bool,
    pub down: bool,
    pub left: bool,
    pub right: bool,
    pub back: bool,
    pub forward: bool,
    told: Spot,
    /// Why there is no page any more.
    gone: Option<String>,
}

impl Guest {
    fn say(&self, act: FrameAct) {
        self.link.out.borrow_mut().push(RoomOut::Frame {
            tab: self.tab,
            frame: self.frame,
            act,
        });
    }
    fn input(&self, m: &ToRoom) {
        self.say(FrameAct::Input {
            what: Bytes(to_bytes(m)),
        });
    }
}

impl Drop for Guest {
    fn drop(&mut self) {
        self.say(FrameAct::Close {});
    }
}

/// A frame's page as the window knows it.
#[derive(Clone, Debug)]
pub(crate) struct Hosted {
    /// The window's number for it, among those of tabs.
    pub id: u64,
    /// The room that has the frame, and the tab, or the page in a frame of
    /// yet another room, that it is in there.
    pub host: u64,
    within: u64,
    frame: u64,
    /// The frame's window in that room.
    window: u64,
    /// The room that has the page, and the page's window there.
    pub room: u64,
    inner: u64,
    /// The pages around it, the nearest first.
    around: Vec<Url>,
    parent: FarTarget,
    top: FarTarget,
    spot: Spot,
    may: u8,
    /// When the user last did something in it.
    touched: Option<Instant>,
}

/// Most pages in frames of other sites at once, in all tabs.
const MOST_HOSTED: usize = 400;

impl May {
    pub(crate) fn bits(self) -> u8 {
        let all = [
            self.scripts,
            self.same_origin,
            self.forms,
            self.popups,
            self.top,
            self.top_by_hand,
            self.dialogs,
        ];
        (all.iter().enumerate()).fold(0, |b, (i, on)| b | (*on as u8) << i)
    }
    pub(crate) fn from_bits(b: u8) -> May {
        let on = |i: u8| b >> i & 1 != 0;
        May {
            scripts: on(0),
            same_origin: on(1),
            forms: on(2),
            popups: on(3),
            top: on(4),
            top_by_hand: on(5),
            dialogs: on(6),
        }
    }
}

fn wired(p: Option<PostData>) -> Option<coggg_browser::net::WirePost> {
    p.map(PostData::wire)
}

fn unwired(p: Option<coggg_browser::net::WirePost>) -> Option<PostData> {
    p.map(PostData::unwire)
}

// ------------------------------------------------- in the room of the page around

impl BrowserApp {
    /// In a frame: whether a navigation leads to a page that belongs in
    /// another room, and has been sent there.
    pub(crate) fn guest_navigation(
        &mut self,
        req: &NavRequest,
        url: Option<&Url>,
        post: &Option<PostData>,
        initiator: &Option<Asker>,
    ) -> bool {
        if self.within.is_none() || self.is_guest {
            return false;
        }
        let Some(link) = self.link.clone() else {
            return false;
        };
        // What the frame has shown in the other room comes first.
        if let Some(g) = self.guest.as_mut() {
            let what = match req {
                NavRequest::Back if g.back => Some(crate::room::command::BACK),
                NavRequest::Forward if g.forward => Some(crate::room::command::FORWARD),
                NavRequest::Reload => Some(crate::room::command::RELOAD),
                _ => None,
            };
            if let Some(what) = what {
                return self.guest_command(what);
            }
        }
        let Some(url) = url else {
            return false;
        };
        let elsewhere =
            matches!(url.scheme(), "http" | "https" | "file") && !site_owns(&link.site, url);
        if !elsewhere {
            self.end_guest();
            return false;
        }
        let Some(w) = self.within.as_ref() else {
            return false;
        };
        let window = self.window.0;
        let (parent, top) = {
            let office = office();
            let parent = office.window(window).and_then(|w| w.parent).unwrap_or(0);
            let top = office.top(window);
            let far = office.window(top).is_some_and(|w| w.far.is_some());
            (parent, if far { 0 } else { top })
        };
        // The room of the page keeps the history of what it shows; here is
        // only where that begins.
        let site = coggg_browser::broker::room_site(url);
        let goes_on = self.guest.as_ref().is_some_and(|g| g.site == site);
        let replace = !matches!(req, NavRequest::Go(_));
        let act = FrameAct::Load {
            url: url.clone(),
            replace,
            post: wired(post.clone()),
            initiator: initiator.clone(),
            around: w.own.clone(),
            may: w.may.bits(),
            bars: w.bars,
            window,
            parent,
            top,
            name: office()
                .window(window)
                .map_or(String::new(), |w| w.name.clone()),
            size: self.spot(),
        };
        if !goes_on {
            let h = &mut self.nav.history;
            match req {
                NavRequest::Back => h.go_to(h.index().unwrap_or(0).saturating_sub(1)),
                NavRequest::Forward => h.go_to(h.index().unwrap_or(0) + 1),
                NavRequest::Go(_) => h.push(url.clone()),
                _ if h.entries().is_empty() => h.push(url.clone()),
                _ => h.replace_page(url.clone()),
            }
        }
        self.loading = None;
        self.pending_fetch = None;
        if self.guest.is_none() {
            // Nothing of the old page stays.
            self.clear_page();
            office().leave_window(window);
            self.guest = Some(Box::new(Guest {
                link,
                tab: self.host_tab,
                frame: coggg_script::unique(),
                picture: None,
                site: None,
                typing: false,
                loading: true,
                cursor: 0,
                up: false,
                down: false,
                left: false,
                right: false,
                back: false,
                forward: false,
                told: self.spot(),
                gone: None,
            }));
        }
        if let Some(g) = self.guest.as_mut() {
            g.loading = true;
            g.gone = None;
            g.site = site;
            g.say(act);
        }
        self.shown_at = Instant::now();
        true
    }

    /// The frame shows a page of this room again.
    fn end_guest(&mut self) {
        if self.guest.take().is_some() {
            if let Some(w) = office().window_mut(self.window.0) {
                w.far = None;
            }
        }
    }

    fn spot(&self) -> Spot {
        let (place, seen) = self
            .within
            .as_ref()
            .map_or((Rect::default(), Rect::default()), |w| (w.place, w.seen));
        Spot {
            x: place.x,
            y: place.y,
            width: place.width,
            height: place.height,
            zoom: self.zoom,
            scale: self.scale,
            seen: match seen.width > 0.0 && seen.height > 0.0 {
                true => (seen.x - place.x, seen.y - place.y, seen.width, seen.height),
                false => Default::default(),
            },
            away: self.away,
        }
    }

    /// The frame may be somewhere else now.
    pub(crate) fn guest_placed(&mut self) {
        let size = self.spot();
        if let Some(g) = self.guest.as_mut().filter(|g| g.told != size) {
            g.told = size;
            g.say(FrameAct::Spot { size });
        }
    }

    /// Draw the page as its room last did.
    pub(crate) fn draw_guest(&mut self, canvas: &mut Canvas) {
        let (Some(g), Some(w)) = (&self.guest, &self.within) else {
            return;
        };
        let (place, seen) = (w.place, w.seen);
        if let Some((top, p)) = &g.picture {
            // How large its pixels are now: a moment ago the frame may have
            // had another size.
            let s = g.told.scale.max(0.01);
            let k = place.width / g.told.width.max(1.0);
            let part = Rect::new(
                place.x,
                place.y + *top as f32 / s * k,
                p.width() as f32 / s * k,
                p.height() as f32 / s * k,
            );
            if let Some(seen) = seen.intersection(&part) {
                canvas.draw_pixmap(p, part, seen);
            }
            return;
        }
        if let Some(why) = &g.gone {
            canvas.fill_rect(place, rgb(0xf1f5f9), seen);
            let font = FontSpec {
                size: 13.0,
                ..FontSpec::PLAIN
            };
            let (x, y) = (place.x + 12.0, place.y + 24.0);
            canvas.draw_text(&self.fonts, why, x, y, font, rgb(0x64748b), seen);
        }
    }

    /// The mouse over the frame, for the page: whether that is elsewhere.
    pub(crate) fn guest_mouse(&mut self, what: u8, x: f32, y: f32) -> bool {
        let (Some(g), Some(w)) = (&self.guest, &self.within) else {
            return false;
        };
        let (x, y) = match what {
            mouse::LEAVE => (-1.0, -1.0),
            _ => (x - w.place.x, y - w.place.y),
        };
        g.input(&ToRoom::Mouse {
            what,
            x,
            y,
            mods: self.mods_now().into(),
        });
        true
    }

    pub(crate) fn guest_key(&mut self, key: &Key, mods: Mods, up: bool) -> bool {
        let Some(g) = &self.guest else {
            return false;
        };
        g.input(&ToRoom::Key {
            key: crate::room::WireKey(key.clone()),
            mods: mods.into(),
            place: self.key_place.0.clone(),
            held: self.key_place.1,
            up,
        });
        true
    }

    pub(crate) fn guest_command(&mut self, what: u8) -> bool {
        self.guest_input(ToRoom::Command {
            what,
            arg: String::new(),
        })
    }

    /// The wheel over the frame: whether the page there took it.
    pub(crate) fn guest_wheel(&mut self, dx: f32, dy: f32) -> Option<bool> {
        let g = self.guest.as_ref()?;
        let can = (dy < 0.0 && g.up)
            || (dy > 0.0 && g.down)
            || (dx < 0.0 && g.left)
            || (dx > 0.0 && g.right);
        if can {
            g.input(&ToRoom::Wheel { dx, dy });
        }
        Some(can)
    }

    /// Anything else that is for the page.
    pub(crate) fn guest_input(&self, m: ToRoom) -> bool {
        match &self.guest {
            Some(g) => {
                g.input(&m);
                true
            }
            None => false,
        }
    }

    /// Word of a guest came.
    pub fn frame_news(&mut self, frame: u64, news: FrameNews) {
        let Some(path) = path_to_guest(&self.frames, frame) else {
            for i in 0..self.tabs.len() {
                let there = |t: &TabState| path_to_guest(&t.frames, frame).is_some();
                if self.tabs[i].as_ref().is_some_and(there) {
                    self.with_tab(i, |app| app.frame_news(frame, news));
                    return;
                }
            }
            return;
        };
        self.guest_said(&path, news);
    }

    fn guest_said(&mut self, path: &[NodeId], news: FrameNews) {
        let Some((node, rest)) = path.split_first() else {
            return self.guest_changed(news);
        };
        let link = self.with_frame(*node, |app| {
            app.guest_said(rest, news);
            app.hover_link.clone()
        });
        if self.frame_hover == Some(*node) {
            self.hover_link = link.flatten();
        }
    }

    fn guest_changed(&mut self, news: FrameNews) {
        let Some(g) = self.guest.as_mut() else { return };
        match news {
            FrameNews::Picture {
                top,
                width,
                height,
                strips,
            } => {
                let fits = |(t, p): &(u32, Pixmap)| {
                    *t == top && p.width() == width && p.height() == height
                };
                if !g.picture.as_ref().is_some_and(fits) {
                    let p = Pixmap::new(width.clamp(1, 16384), height.clamp(1, 16384));
                    g.picture = p.map(|p| (top, p));
                }
                let Some((_, p)) = &mut g.picture else { return };
                let row = p.width() as usize * 4;
                let data = p.data_mut();
                for (y, rows, px) in strips {
                    let from = y as usize * row;
                    let to = from.saturating_add(rows as usize * row);
                    if to <= data.len() && px.0.len() == to - from {
                        data[from..to].copy_from_slice(&px.0);
                        // Colours are never more than how much there is of
                        // them, whatever the room says.
                        for c in data[from..to].chunks_exact_mut(4) {
                            let a = c[3];
                            c[..3].iter_mut().for_each(|v| *v = (*v).min(a));
                        }
                    }
                }
            }
            FrameNews::State {
                loading,
                cursor,
                up,
                down,
                left,
                right,
                back,
                forward,
                typing,
                link,
                origin,
            } => {
                let again = loading && !g.loading;
                g.loading = loading;
                (g.cursor, g.up, g.down) = (cursor, up, down);
                (g.left, g.right) = (left, right);
                (g.back, g.forward, g.typing) = (back, forward, typing);
                self.hover_link = Some(link).filter(|l| !l.is_empty());
                if again {
                    // The element hears `load` once more.
                    let own = self.window.0;
                    if let Some(w) = self.within.as_mut() {
                        w.up.push(Up::Written(own));
                    }
                }
                if let Some(w) = office().window_mut(self.window.0) {
                    w.origin = origin;
                }
            }
            FrameNews::Gone { why } => {
                g.loading = false;
                g.picture = None;
                g.gone = Some(why);
            }
        }
    }
}

/// The frames that lead to the one with this guest.
fn path_to_guest(frames: &[Frame], frame: u64) -> Option<Vec<NodeId>> {
    frames.iter().find_map(|f| {
        if f.app.guest.as_ref().is_some_and(|g| g.frame == frame) {
            return Some(vec![f.node]);
        }
        let mut rest = path_to_guest(&f.app.frames, frame)?;
        rest.insert(0, f.node);
        Some(rest)
    })
}

fn origin_of(url: &Url) -> String {
    url.origin().ascii_serialization()
}

impl Canvas {
    /// A picture of the screen's own pixels, in `place` (which it fills),
    /// where that can be seen.
    fn draw_pixmap(&mut self, p: &Pixmap, place: Rect, seen: Rect) {
        let s = self.scale;
        let Some(clip) = place.intersection(&seen) else {
            return;
        };
        let (w, h) = (p.width() as f32, p.height() as f32);
        let (sx, sy) = (place.width * s / w, place.height * s / h);
        let whole = (sx - 1.0).abs() < 0.001 && (sy - 1.0).abs() < 0.001;
        let mask = (clip != place).then(|| {
            let mut m = tiny_skia::Mask::new(self.pixmap.width(), self.pixmap.height())?;
            let r = tiny_skia::Rect::from_xywh(
                (clip.x * s).round(),
                (clip.y * s).round(),
                (clip.width * s).round().max(1.0),
                (clip.height * s).round().max(1.0),
            )?;
            let path = tiny_skia::PathBuilder::from_rect(r);
            m.fill_path(
                &path,
                tiny_skia::FillRule::Winding,
                false,
                Transform::identity(),
            );
            Some(m)
        });
        let paint = PixmapPaint {
            quality: if whole {
                FilterQuality::Nearest
            } else {
                FilterQuality::Bilinear
            },
            ..Default::default()
        };
        let (x, y) = ((place.x * s).round(), (place.y * s).round());
        let t = if whole {
            Transform::from_translate(x, y)
        } else {
            Transform::from_row(sx, 0.0, 0.0, sy, x, y)
        };
        let mask = mask.flatten();
        self.pixmap
            .draw_pixmap(0, 0, p.as_ref(), &paint, t, mask.as_ref());
    }
}

// ------------------------------------------------------- in the page's own room

/// What a room is told of a page in a frame of another.
pub struct GuestWish {
    pub around: Vec<Url>,
    pub may: u8,
    pub bars: bool,
    pub parent: u64,
    pub top: u64,
    pub name: String,
    pub session: u64,
    pub size: Spot,
}

impl BrowserApp {
    /// An app for a page that is in a frame of another room. `self` is the
    /// room's app for tabs.
    pub fn guest_app(&self, id: u64, wish: GuestWish) -> BrowserApp {
        let may = May::from_bits(wish.may);
        let framed = Arc::new(Framed {
            around: wish.around,
            scripts: may.scripts,
            alone: !may.same_origin,
        });
        let origin = framed.around.first().map_or("null".into(), origin_of);
        let above = framed.around.last().map_or("null".into(), origin_of);
        let window = {
            let mut office = office();
            let parent = office.far_window(wish.parent, &origin);
            if wish.top != wish.parent {
                let top = office.far_window(wish.top, &above);
                if let Some(w) = office.window_mut(parent) {
                    w.parent = Some(top);
                }
            }
            let window = office.new_window(Some(parent), 0, None);
            if let Some(w) = office.window_mut(window) {
                w.name = wish.name;
            }
            window
        };
        let fetcher = self.fetcher.framed(Some(framed.clone()));
        let scripts = self.javascript && may.scripts;
        let mut app = BrowserApp::bare(fetcher, scripts, wish.size.zoom, Rc::new(Seat(window)));
        app.fonts = self.fonts.clone();
        app.clipboard = self.clipboard.clone();
        app.keys_released = self.keys_released;
        app.anim_clock = self.anim_clock;
        app.private = self.private;
        app.tab_id = wish.session;
        app.host_tab = id;
        app.is_guest = true;
        app.link = self.link.clone();
        app.room = self.room.as_ref().map(|r| {
            Box::new(room_mode::RoomMode {
                link: r.link.clone(),
                ..Default::default()
            })
        });
        app.within = Some(Within {
            place: Rect::default(),
            seen: Rect::default(),
            bar: false,
            bars: wish.bars,
            framed,
            own: Vec::new(),
            may,
            up: Vec::new(),
        });
        app.place_guest(wish.size);
        app
    }

    /// Another page for the frame, and the pages around it may have others
    /// addresses now.
    pub fn guest_again(&mut self, wish: GuestWish) {
        let may = May::from_bits(wish.may);
        let framed = Arc::new(Framed {
            around: wish.around,
            scripts: may.scripts,
            alone: !may.same_origin,
        });
        self.fetcher = self.fetcher.framed(Some(framed.clone()));
        if let Some(w) = self.within.as_mut() {
            (w.framed, w.may, w.bars) = (framed, may, wish.bars);
        }
        if let Some(w) = office().window_mut(self.window.0) {
            w.name = wish.name;
        }
        self.place_guest(wish.size);
    }

    pub fn window_number(&self) -> u64 {
        self.window.0
    }

    /// Whether this page of another room is in a frame here.
    pub fn has_guest(&self, frame: u64) -> bool {
        let there = |f: &[Frame]| path_to_guest(f, frame).is_some();
        there(&self.frames) || self.tabs.iter().flatten().any(|t| there(&t.frames))
    }

    /// The frame it is in has this size now.
    pub fn place_guest(&mut self, s: Spot) {
        let place = Rect::new(0.0, 0.0, s.width, s.height);
        (self.width, self.height) = (s.width, s.height);
        self.scale = s.scale;
        if self.zoom != s.zoom {
            self.zoom = s.zoom;
            self.rendering = None;
        }
        if let Some(w) = self.within.as_mut() {
            if (w.place.width, w.place.height) != (place.width, place.height) {
                w.bar = false;
            }
            w.place = place;
            w.seen = s.seen().intersection(&place).unwrap_or_default();
        }
        self.changed();
        self.set_away(s.away);
    }

    /// Draw the part of the frame that begins `top` below its upper edge.
    pub fn draw_as_guest(&mut self, canvas: &mut Canvas, top: f32) {
        canvas.pixmap.fill(tiny_skia::Color::TRANSPARENT);
        let part = Rect::new(
            0.0,
            0.0,
            canvas.pixmap.width() as f32 / canvas.scale,
            canvas.pixmap.height() as f32 / canvas.scale,
        );
        let Some(w) = self.within.as_mut() else {
            return;
        };
        let real = (w.place, w.seen);
        w.place.y = -top;
        w.seen = w.place.intersection(&part).unwrap_or_default();
        self.sync_dynamic_state();
        self.draw_page(canvas);
        self.draw_scroll_bar(canvas);
        if let Some(w) = self.within.as_mut() {
            (w.place, w.seen) = real;
        }
        // Where the frames in it are in truth.
        self.frames_placed = None;
        self.place_frames();
    }

    /// Input for a page in a frame, whose place is the whole picture.
    pub fn guest_event(&mut self, m: ToRoom) {
        self.touch();
        match m {
            ToRoom::Mouse { what, x, y, mods } => {
                self.set_modifiers(mods.into());
                match what {
                    mouse::MOVE => self.page_move(x, y),
                    mouse::DOWN => {
                        self.page_move(x, y);
                        let double = self.is_double((x, y));
                        self.page_down(x, y, double);
                    }
                    mouse::UP => self.mouse_up(),
                    mouse::MIDDLE => self.middle_click(x, y),
                    mouse::RIGHT => self.context_menu(x, y),
                    mouse::LEAVE => {
                        self.hover_frame(None);
                        self.mouse = (-1.0, -1.0);
                        self.hover_node = None;
                        self.hover_link = None;
                        self.tell_move();
                    }
                    _ => {}
                }
            }
            ToRoom::Wheel { dx, dy } => drop(self.wheel_page((dx, dy))),
            ToRoom::Key {
                key,
                mods,
                place,
                held,
                up,
            } => {
                let mods: Mods = mods.into();
                self.key_place = (place, held);
                self.set_modifiers(mods);
                if up {
                    self.key_up(key.0, mods);
                } else {
                    self.key(key.0, mods);
                }
            }
            ToRoom::Preedit { text } => self.set_preedit(text),
            ToRoom::Commit { text } => self.text_input(&text),
            ToRoom::Focus { on } => {
                if !on {
                    self.focus_frame(None);
                    self.blur_control();
                }
                self.window_focus(on);
            }
            ToRoom::Command { what, .. } => match what {
                crate::room::command::BACK => self.request(NavRequest::Back),
                crate::room::command::FORWARD => self.request(NavRequest::Forward),
                crate::room::command::RELOAD => self.request(NavRequest::Reload),
                crate::room::command::STOP => self.stop(),
                _ => {}
            },
            _ => {}
        }
        self.catch_up();
    }

    /// How the page is doing, for the page around it.
    pub fn guest_is(&mut self) -> (u64, FrameNews) {
        let (max, max_x) = (self.max_scroll(), self.max_scroll_x());
        let url = self.page.as_ref().map(|p| p.url.clone());
        let framed = self.framed();
        let origin = match url {
            Some(u) if !framed.is_some_and(|f| f.alone) => origin_of(&u),
            _ => "null".into(),
        };
        let history = &self.nav.history;
        let news = FrameNews::State {
            loading: !self.is_here(),
            cursor: match self.cursor() {
                CursorKind::Default => 0,
                CursorKind::Pointer => 1,
                CursorKind::Text => 2,
            },
            up: self.scroll_y > 0.5,
            down: self.scroll_y < max - 0.5,
            left: self.scroll_x > 0.5,
            right: self.scroll_x < max_x - 0.5,
            back: history.can_go_back() || self.frame_to_go(true).is_some(),
            forward: history.can_go_forward() || self.frame_to_go(false).is_some(),
            typing: self.focused_app().control_has_text_focus(),
            link: self.hover_link.clone().unwrap_or_default(),
            origin,
        };
        (self.window.0, news)
    }

    /// What the page wants of the tab, or of the pages around it: for the
    /// window. The rest is dropped.
    pub fn guest_wants(&mut self, id: u64) -> Vec<FromRoom> {
        let up = self.within.as_mut().map(|w| std::mem::take(&mut w.up));
        let mut out = Vec::new();
        for u in up.into_iter().flatten() {
            match u {
                Up::Open(o) => {
                    let opened = o.window.unwrap_or(0);
                    let opener = office().window(opened).and_then(|w| w.opener).unwrap_or(0);
                    out.push(FromRoom::OpenTab {
                        tab: id,
                        url: o.url,
                        background: !o.front,
                        initiator: o.from,
                        opened,
                        opener,
                    });
                }
                Up::History(by) => out.push(FromRoom::HistoryStep { tab: id, step: by }),
                Up::Go(g) => {
                    let far = office().window(g.window).and_then(|w| w.far);
                    if let Some(far) = far {
                        out.push(FromRoom::GoFar {
                            tab: id,
                            far,
                            url: g.url,
                            replace: g.replace,
                            post: wired(g.post),
                            initiator: g.from,
                        });
                    }
                }
                Up::Press(_) | Up::Close(_) | Up::Written(_) | Up::Menu(..) => {}
            }
        }
        out
    }

    /// Another page for one of the room's windows.
    pub fn go_as_told(
        &mut self,
        window: u64,
        url: Url,
        replace: bool,
        post: Option<coggg_browser::net::WirePost>,
        from: Option<Asker>,
    ) {
        self.go_window(Going {
            window,
            url,
            post: unwired(post),
            replace,
            from,
        });
    }

    /// A script says where a tab shall go that is in another room.
    pub(crate) fn go_far_window(&mut self, far: u64, g: Going) {
        self.room_out(RoomOut::Say(FromRoom::GoFar {
            tab: self.tab_id,
            far,
            url: g.url,
            replace: g.replace,
            post: wired(g.post),
            initiator: g.from,
        }));
    }

    /// Whether the page's window, or one of a frame in it, is this one.
    pub fn has_window(&self, window: u64) -> bool {
        let mut found = self.window.0 == window;
        frames::every_app(&self.frames, &mut |a| found |= a.window.0 == window);
        found
    }

    /// Whether these are the scripts of a page here, or an extension's
    /// beside it.
    pub fn has_scripts(&self, page: u64) -> bool {
        let w = frames::Whose::Scripts(page);
        let mut found = self.has(w);
        frames::every_app(&self.frames, &mut |a| found |= a.has(w));
        found
    }

    /// Whether a page with this generation is shown here, or loading.
    pub fn knows(&self, generation: u64) -> bool {
        let loading = |a: &BrowserApp| {
            a.loading
                .as_ref()
                .is_some_and(|l| l.generation == generation)
        };
        let mut found = loading(self) || self.live_generations().contains(&generation);
        frames::every_app(&self.frames, &mut |a| found |= loading(a));
        found
    }
}

// ----------------------------------------------------------------- in the window

impl BrowserApp {
    /// The tab that a page is in, whether that is of a frame or the tab's
    /// own.
    pub(crate) fn tab_around(&self, id: u64) -> u64 {
        let mut id = id;
        for _ in 0..32 {
            match self.hosted.iter().find(|h| h.id == id) {
                Some(h) => id = h.within,
                None => break,
            }
        }
        id
    }

    /// A room's frame shows a page of another site.
    pub(crate) fn frame_act(
        &mut self,
        rooms: &Rooms,
        room: u64,
        tab: u64,
        frame: u64,
        act: FrameAct,
    ) {
        let known = (self.hosted.iter()).position(|h| h.host == room && h.frame == frame);
        match act {
            FrameAct::Close {} => {
                if let Some(i) = known {
                    self.end_hosted(rooms, i);
                }
            }
            FrameAct::Spot { size } => {
                if let Some(h) = known.map(|i| &mut self.hosted[i]) {
                    h.spot = size;
                    rooms.send(h.room, &ToRoom::GuestSpot { tab: h.id, size });
                }
            }
            FrameAct::Input { what } => {
                let Some(h) = known.map(|i| &self.hosted[i]) else {
                    return;
                };
                // Only what the user does goes on, not whatever a room says.
                let m = from_bytes::<ToRoom>(&what.0);
                let by_hand = match &m {
                    Ok(ToRoom::Key { up, .. }) => !up,
                    Ok(ToRoom::Mouse { what, .. }) => !matches!(*what, mouse::MOVE | mouse::LEAVE),
                    _ => false,
                };
                let fine = match m {
                    Ok(ToRoom::Key { key, mods, .. }) => {
                        let mods: Mods = mods.into();
                        let v = matches!(&key.0, Key::Char(c) if c.eq_ignore_ascii_case("v"));
                        if v && mods.primary() && rooms.may_paste(room) {
                            rooms.paste_allowed(h.room);
                        }
                        true
                    }
                    Ok(m) => matches!(
                        m,
                        ToRoom::Mouse { .. }
                            | ToRoom::Wheel { .. }
                            | ToRoom::Preedit { .. }
                            | ToRoom::Commit { .. }
                            | ToRoom::Focus { .. }
                            | ToRoom::Command { .. }
                    ),
                    Err(_) => false,
                };
                if fine {
                    let (to, tab) = (h.room, h.id);
                    rooms.send(to, &ToRoom::GuestInput { tab, what });
                    if by_hand {
                        rooms.knock(to);
                        if let Some(i) = known {
                            self.hosted[i].touched = Some(Instant::now());
                        }
                    }
                }
            }
            FrameAct::Load {
                url,
                replace,
                post,
                initiator,
                around,
                may,
                bars,
                window,
                parent,
                top,
                name,
                size,
            } => {
                // The room says which of its own pages are around the frame;
                // what is around those, the window knows.
                let Some(site) = rooms.with_room(room, |r| r.site.clone()) else {
                    return;
                };
                let own = |u: &Url| {
                    site_owns(&site, u) || !matches!(u.scheme(), "http" | "https" | "file")
                };
                if around.is_empty() || !around.iter().all(own) {
                    return;
                }
                let outer = self.hosted.iter().find(|h| h.id == tab && h.room == room);
                if outer.is_none() && self.remote_room_of(tab) != Some(room) {
                    return;
                }
                let mut around = around;
                let parent = FarTarget::Window {
                    room,
                    window: parent,
                };
                let top = match outer {
                    Some(h) => {
                        around.extend(h.around.iter().cloned());
                        h.top
                    }
                    None => FarTarget::Window { room, window: top },
                };
                self.host_frame(
                    rooms,
                    known,
                    Hosted {
                        id: 0,
                        host: room,
                        within: tab,
                        frame,
                        window,
                        room: 0,
                        inner: 0,
                        around,
                        parent,
                        top,
                        spot: size,
                        may,
                        touched: None,
                    },
                    Load {
                        url,
                        replace,
                        post,
                        initiator,
                        may,
                        bars,
                        name,
                    },
                );
            }
        }
    }

    /// Have the page for a frame loaded by the room of its site.
    fn host_frame(&mut self, rooms: &Rooms, known: Option<usize>, h: Hosted, l: Load) {
        let refuse = |why: &str| {
            let what = FrameNews::Gone { why: why.into() };
            let frame = h.frame;
            rooms.send(h.host, &ToRoom::FrameNews { frame, what });
        };
        let Some(site) = rooms.key_for(&l.url) else {
            return refuse("This page can't be shown in a frame.");
        };
        if known.is_none() && self.hosted.len() >= MOST_HOSTED {
            return refuse("There are too many frames of other sites.");
        }
        self.tell_rooms_extensions_if(true);
        let room = match rooms.room_for(&site, self.room_size(), h.spot.zoom) {
            Ok(r) => r,
            Err(e) => return refuse(&e),
        };
        // The same room goes on with the frame it has; another begins anew.
        let id = match known.map(|i| (i, &self.hosted[i])) {
            Some((i, old)) if old.room == room => {
                let id = old.id;
                let inner = old.inner;
                self.hosted[i] = Hosted {
                    id,
                    room,
                    inner,
                    ..h.clone()
                };
                id
            }
            old => {
                if let Some((i, _)) = old {
                    self.end_hosted(rooms, i);
                }
                let id = coggg_script::unique();
                self.hosted.push(Hosted {
                    id,
                    room,
                    ..h.clone()
                });
                rooms.add_tab(room, id);
                id
            }
        };
        let far = |t: FarTarget| rooms.far_id(Some(room), t);
        rooms.send(
            room,
            &ToRoom::Guest {
                tab: id,
                url: l.url,
                replace: l.replace,
                post: l.post,
                initiator: l.initiator,
                around: h.around,
                may: l.may,
                bars: l.bars,
                parent: far(h.parent),
                top: far(h.top),
                name: l.name,
                session: self.tab_around(id),
                size: h.spot,
            },
        );
        // The frame's window in the page around stands for the page's.
        let far = rooms.far_id(Some(h.host), FarTarget::Tab(id));
        rooms.send(
            h.host,
            &ToRoom::Far {
                window: h.window,
                far,
            },
        );
        self.note_processes();
    }

    /// A tab's page left room `room`, and with it the frames there.
    pub(crate) fn end_hosted_of(&mut self, rooms: &Rooms, room: u64, tab: u64) {
        let is = |h: &Hosted| h.host == room && h.within == tab;
        while let Some(i) = self.hosted.iter().position(is) {
            self.end_hosted(rooms, i);
        }
    }

    fn end_hosted(&mut self, rooms: &Rooms, i: usize) {
        let h = self.hosted.remove(i);
        // And the frames in it, of yet other sites.
        self.end_hosted_of(rooms, h.room, h.id);
        rooms.remove_tab(h.room, h.id);
    }

    /// What the page of a frame has to say, or its room about it. True if
    /// it was about one.
    pub(crate) fn hosted_said(
        &mut self,
        rooms: &Rooms,
        room: u64,
        m: &mut Option<FromRoom>,
    ) -> bool {
        let id = match m {
            Some(
                FromRoom::Navigate { tab, .. }
                | FromRoom::HistoryStep { tab, .. }
                | FromRoom::GuestIs { tab, .. },
            ) => *tab,
            _ => return false,
        };
        let known = (self.hosted.iter()).position(|h| h.id == id && h.room == room);
        let Some(i) = known else {
            // Of a frame that is gone.
            return matches!(m, Some(FromRoom::GuestIs { .. }));
        };
        match m.take() {
            Some(FromRoom::GuestIs { window, what, .. }) => {
                let h = &mut self.hosted[i];
                h.inner = window;
                let what = match what {
                    FrameNews::State {
                        loading,
                        cursor,
                        up,
                        down,
                        left,
                        right,
                        back,
                        forward,
                        typing,
                        link,
                        origin,
                    } => {
                        // A room can't say that it is somebody else.
                        let site = rooms.with_room(room, |r| r.site.clone());
                        let own = |u: &Url| site.as_ref().is_some_and(|s| site_owns(s, u));
                        FrameNews::State {
                            loading,
                            cursor,
                            up,
                            down,
                            left,
                            right,
                            back,
                            forward,
                            typing,
                            link,
                            origin: match Url::parse(&origin) {
                                Ok(u) if own(&u) => origin,
                                _ => "null".into(),
                            },
                        }
                    }
                    what => what,
                };
                let frame = h.frame;
                rooms.send(h.host, &ToRoom::FrameNews { frame, what });
            }
            Some(FromRoom::Navigate {
                url,
                replace,
                post,
                initiator,
                ..
            }) => {
                // The room that has the frame knows whose page that is.
                let h = &self.hosted[i];
                let go = ToRoom::Go {
                    window: h.window,
                    url,
                    replace,
                    post,
                    initiator,
                };
                rooms.send(h.host, &go);
            }
            Some(FromRoom::HistoryStep { step, .. }) => {
                // Past what the frame has: the page around goes back.
                let tab = self.tab_around(id);
                if let Some(t) = self.index_of_tab(tab) {
                    let req = match step < 0 {
                        true => NavRequest::Back,
                        false => NavRequest::Forward,
                    };
                    self.with_tab(t, |app| app.request_with(req, None, None));
                }
            }
            _ => {}
        }
        true
    }

    /// A page said where another window shall go: the frame's page to the
    /// top one, or a page to a tab it opened.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn go_far(
        &mut self,
        rooms: &Rooms,
        room: u64,
        tab: u64,
        far: u64,
        url: Url,
        replace: bool,
        post: Option<coggg_browser::net::WirePost>,
        initiator: Option<Asker>,
    ) {
        let Some(target) = rooms.far_target(room, far) else {
            return;
        };
        let asking = self.hosted.iter().find(|h| h.id == tab && h.room == room);
        if let Some(h) = asking {
            // Out of a frame only to the top, and only if it may.
            let may = May::from_bits(h.may);
            let by_hand = h.touched.is_some_and(|t| t.elapsed() < frames::BY_HAND);
            let own = h.around.last().map(|u| u.site()) == initiator.as_ref().map(|i| i.url.site());
            let may = (may.top && (by_hand || own)) || (may.top_by_hand && by_hand);
            if target != h.top || !may {
                self.status_message =
                    Some("Blocked: a frame tried to open another page in its place".into());
                return;
            }
        }
        let go = |window| ToRoom::Go {
            window,
            url: url.clone(),
            replace,
            post: post.clone(),
            initiator: initiator.clone(),
        };
        match target {
            FarTarget::Window { room, window } => drop(rooms.send(room, &go(window))),
            FarTarget::Tab(id) => {
                if let Some(h) = self.hosted.iter().find(|h| h.id == id) {
                    // A frame goes where the page around it says.
                    if h.host == room {
                        rooms.send(room, &go(h.window));
                    }
                } else if let Some(t) = self.index_of_tab(id) {
                    let req = match replace {
                        true => NavRequest::Replace(url),
                        false => NavRequest::Go(url),
                    };
                    self.with_tab(t, |app| app.request_with(req, unwired(post), initiator));
                }
            }
        }
    }

    /// The window of a page as the others know it: that of a frame's page
    /// is the frame's.
    pub(crate) fn as_known(&self, room: u64, window: u64) -> FarTarget {
        let is = |h: &&Hosted| h.room == room && h.inner == window;
        match self.hosted.iter().find(is) {
            Some(h) => FarTarget::Tab(h.id),
            None => FarTarget::Window { room, window },
        }
    }

    /// The room that has the page of a frame.
    pub(crate) fn hosted_room(&self, id: u64) -> Option<u64> {
        self.hosted.iter().find(|h| h.id == id).map(|h| h.room)
    }

    /// Where a page in a frame is in the picture of its tab.
    pub(crate) fn hosted_offset(&self, id: u64) -> (f32, f32) {
        let (mut id, mut at) = (id, (0.0, 0.0));
        for _ in 0..32 {
            let Some(h) = self.hosted.iter().find(|h| h.id == id) else {
                break;
            };
            at = (at.0 + h.spot.x, at.1 + h.spot.y);
            id = h.within;
        }
        at
    }

    /// A room is gone, and with it the pages it had in frames and the frames
    /// it had.
    pub(crate) fn hosted_gone(&mut self, rooms: &Rooms, room: u64, why: &str) {
        while let Some(i) = self.hosted.iter().position(|h| h.host == room) {
            self.end_hosted(rooms, i);
        }
        self.hosted.retain(|h| {
            if h.room == room {
                let what = FrameNews::Gone {
                    why: format!("The process of this frame stopped: {why}."),
                };
                let frame = h.frame;
                rooms.send(h.host, &ToRoom::FrameNews { frame, what });
            }
            h.room != room
        });
    }
}

/// What a frame is to load, on its way to the room.
struct Load {
    url: Url,
    replace: bool,
    post: Option<coggg_browser::net::WirePost>,
    initiator: Option<Asker>,
    may: u8,
    bars: bool,
    name: String,
}
