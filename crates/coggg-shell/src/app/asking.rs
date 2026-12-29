//! What the window asks the user on behalf of a site (5.0): a sheet under the
//! toolbar, drawn by the window and not by the page. It is for passkeys (see
//! [`coggg_browser::passkeys`]) and the microphone (5.1), and about pages that
//! don't answer (5.2).
//!
//! It begins on the toolbar, where no page can draw. Presses and keys in its
//! first moments don't count: a page can't make somebody who is clicking or
//! typing say yes.

use super::room_mode::RoomOut;
use super::*;
use crate::room::ToRoom;
use coggg_browser::passkeys::{Passkey, Refused, Wish, PIN_LEAST};
use std::collections::HashSet;

/// How long a sheet is there before it takes an answer.
const PAUSE: Duration = Duration::from_millis(500);
/// Accounts shown at once.
const MOST_CHOICES: usize = 6;
const LINE: f32 = 20.0;
const ROW: f32 = 34.0;

/// A page wants a passkey made, or to sign in with one.
#[derive(Clone, Debug)]
pub struct PasskeyAsk {
    /// The room it is in.
    room: Option<u64>,
    /// The page's number for it.
    id: u64,
    wish: Wish,
    /// The new PIN, typed once.
    first: Option<String>,
}

/// What a sheet is about.
#[derive(Clone, Debug)]
enum What {
    Passkey(PasskeyAsk),
    /// The page `id` of a room wants to hear the microphone, for its origin.
    Microphone {
        room: Option<u64>,
        id: u64,
        origin: String,
    },
    /// The room does nothing of what the user wants.
    Busy(u64),
}

/// Who may hear the microphone (5.1). It is forgotten when CoGgg is closed.
#[derive(Default)]
pub struct Hearing {
    /// Origins the user said yes to.
    allowed: HashSet<String>,
    /// Those the user said no to: they may ask again only after a click.
    refused: HashSet<String>,
    /// Rooms that hear it now.
    pub rooms: HashSet<u64>,
}

/// The sheet.
#[derive(Clone, Debug)]
pub struct Asking {
    pub title: String,
    pub text: String,
    /// What went wrong, in red.
    pub bad: Option<String>,
    /// To choose from: name, and what it stands for.
    pub choices: Vec<(String, Vec<u8>)>,
    pub chosen: usize,
    /// A secret to type.
    pub pin: Option<TextField>,
    pub yes: &'static str,
    pub no: &'static str,
    /// Which button has the keyboard: 0 yes, 1 no.
    pub button: Option<usize>,
    since: Instant,
    what: What,
}

/// The sheet's parts.
pub struct AskingParts {
    pub sheet: Rect,
    pub choices: Vec<Rect>,
    pub pin: Rect,
    pub yes: Rect,
    pub no: Rect,
}

fn plain(size: f32, bold: bool) -> FontSpec {
    FontSpec {
        size,
        bold,
        ..FontSpec::PLAIN
    }
}

impl BrowserApp {
    /// A page's script asks for a passkey: `json` as
    /// [`Wish::read`] takes it. In a room it goes to the window.
    pub(crate) fn want_passkey(&mut self, id: u64, json: &str) {
        let Some(url) = self.page.as_ref().map(|p| p.url.clone()) else {
            return;
        };
        if self.within.is_some() || self.is_guest {
            let why = "Passkeys can't be used in a frame";
            return self.passkey_came(id, "NotAllowedError", why);
        }
        if self.room.is_some() {
            self.room_out(RoomOut::Order {
                what: crate::room::order::PASSKEY,
                arg: format!("{id}\t{url}\t{json}"),
            });
        } else {
            self.passkey_asked(None, id, &url, json);
        }
    }

    /// In the window: a room asks. Only the one in front may, for a page of
    /// its site.
    pub(crate) fn room_wants_passkey(&mut self, room: u64, arg: &str) {
        let mut p = arg.splitn(3, '\t');
        let (id, url, json) = (p.next(), p.next(), p.next());
        let id = id.and_then(|i| i.parse().ok());
        let url = url.and_then(|u| Url::parse(u).ok());
        let (Some(id), Some(url), Some(json)) = (id, url, json) else {
            return;
        };
        let site = self
            .rooms
            .as_ref()
            .and_then(|r| r.with_room(room, |r| r.site.clone()));
        let own = site.is_some_and(|s| coggg_browser::broker::site_owns(&s, &url));
        if !own || self.remote.as_ref().map(|r| r.room) != Some(room) {
            let why = "Only the page in front can use passkeys";
            return self.passkey_answer(Some(room), id, Err(("NotAllowedError", why.into())));
        }
        self.passkey_asked(Some(room), id, &url, json);
    }

    fn passkey_asked(&mut self, room: Option<u64>, id: u64, url: &Url, json: &str) {
        match self.passkey_sheet(room, id, url, json) {
            Ok(sheet) => {
                self.status_message = None;
                self.menu = None;
                self.suggestions = None;
                self.blur_address();
                self.sheet = Some(Box::new(sheet));
            }
            Err(why) => self.passkey_answer(room, id, Err(why)),
        }
    }

    fn passkey_sheet(
        &mut self,
        room: Option<u64>,
        id: u64,
        url: &Url,
        json: &str,
    ) -> Result<Asking, Refused> {
        let wish = Wish::read(url, json)?;
        let no = |why: &str| Err(("NotAllowedError", why.to_string()));
        if self.sheet.is_some() {
            return no("Another question is open");
        }
        // Somebody clicked or pressed a key there, once for each question.
        let hand = match room {
            Some(_) => self
                .room_input_at
                .take()
                .is_some_and(|t| t.elapsed() < Duration::from_secs(20)),
            None => self.by_hand(),
        };
        if !hand {
            return no("Passkeys can be used only after a click or a key");
        }
        let fetcher = self.fetcher.clone();
        let keys = fetcher.passkeys();
        if let Some(why) = keys.trouble() {
            return no(why);
        }
        if keys.has_pin() && keys.tries() == 0 {
            self.status_message =
                Some("The passkey PIN was wrong too many times: see coggg://passkeys".into());
            return no("The passkeys are shut");
        }
        let site = wish.rp.clone();
        let name = |k: &Passkey| match (k.name.as_str(), k.display.as_str()) {
            ("", "") => "Passkey".to_string(),
            ("", d) => d.to_string(),
            (n, _) => n.to_string(),
        };
        let mut choices: Vec<(String, Vec<u8>)> = Vec::new();
        let (title, text, yes);
        if wish.make {
            if keys.had(&wish) {
                return Err((
                    "InvalidStateError",
                    "There is a passkey here already".into(),
                ));
            }
            title = format!("Make a passkey for {site}?");
            let who = if wish.name.is_empty() {
                &wish.display
            } else {
                &wish.name
            };
            text = if who.is_empty() {
                "You can then sign in there without a password.".into()
            } else {
                format!("You can then sign in there as {who} without a password.")
            };
            yes = "Make passkey";
        } else {
            choices.extend(
                keys.fitting(&wish)
                    .into_iter()
                    .map(|k| (name(k), k.id.clone())),
            );
            choices.truncate(MOST_CHOICES);
            if choices.is_empty() {
                self.status_message = Some(format!("You have no passkey for {site} in CoGgg"));
                return no("There is no passkey for this site");
            }
            title = format!("Sign in to {site}?");
            text = "With your passkey.".into();
            yes = "Sign in";
        }
        // A new passkey always has a PIN before it.
        let pin = wish.verify || (wish.make && !keys.has_pin());
        let mut sheet = Asking {
            title,
            text,
            bad: None,
            choices,
            chosen: 0,
            pin: pin.then(|| TextField {
                focused: true,
                ..Default::default()
            }),
            yes,
            no: "Cancel",
            button: None,
            since: Instant::now(),
            what: What::Passkey(PasskeyAsk {
                room,
                id,
                wish,
                first: None,
            }),
        };
        if pin && !keys.has_pin() {
            sheet.text += " First choose a PIN for your passkeys, at least 4 characters long.";
        } else if pin {
            sheet.text += " Type your passkey PIN.";
        }
        Ok(sheet)
    }

    /// The user said yes, or no.
    pub fn answer_asking(&mut self, yes: bool) {
        let Some(mut a) = self.sheet.take() else {
            return;
        };
        let about = match &mut a.what {
            What::Microphone { room, id, origin } => {
                let (room, id, origin) = (*room, *id, std::mem::take(origin));
                return self.microphone_answered(room, id, origin, yes);
            }
            What::Busy(room) => {
                if let Some(rooms) = &self.rooms {
                    match yes {
                        true => rooms.halt(*room),
                        false => rooms.wait_more(*room),
                    }
                }
                return;
            }
            What::Passkey(p) => p,
        };
        let (room, id) = (about.room, about.id);
        if !yes {
            let why = ("NotAllowedError", "The user said no".to_string());
            return self.passkey_answer(room, id, Err(why));
        }
        let fetcher = self.fetcher.clone();
        let (seal, mut keys) = (fetcher.seal(), fetcher.passkeys());
        let mut verified = false;
        if let Some(f) = a.pin.as_mut() {
            let pin = f.text.clone();
            f.set_text("");
            f.focused = true;
            if keys.has_pin() {
                if pin.is_empty() || !keys.check_pin(&pin, seal) {
                    let left = keys.tries();
                    if left == 0 {
                        drop(keys);
                        self.status_message = Some(
                            "The passkey PIN was wrong too many times: see coggg://passkeys".into(),
                        );
                        let why = ("NotAllowedError", "The passkeys are shut".to_string());
                        return self.passkey_answer(room, id, Err(why));
                    }
                    a.bad = Some(match pin.is_empty() {
                        true => "Type your passkey PIN.".into(),
                        false => format!("That is not the PIN. Tries left: {left}."),
                    });
                    self.sheet = Some(a);
                    return;
                }
            } else {
                match about.first.take() {
                    None if pin.chars().count() < PIN_LEAST => {
                        a.bad = Some("At least 4 characters, please.".into());
                        self.sheet = Some(a);
                        return;
                    }
                    None => {
                        a.text = "Type the new PIN once more.".into();
                        (a.bad, about.first) = (None, Some(pin));
                        self.sheet = Some(a);
                        return;
                    }
                    Some(first) if first != pin => {
                        a.text =
                            "Choose a PIN for your passkeys, at least 4 characters long.".into();
                        a.bad = Some("The two were not the same.".into());
                        self.sheet = Some(a);
                        return;
                    }
                    Some(_) => {
                        if let Err(why) = keys.set_pin(&pin, seal) {
                            drop(keys);
                            return self.passkey_answer(room, id, Err(why));
                        }
                    }
                }
            }
            verified = true;
        }
        let now = coggg_browser::profile::now();
        let said = if about.wish.make {
            keys.make(&about.wish, verified, now, seal)
        } else {
            let id = a.choices.get(a.chosen).map_or(&[][..], |c| &c.1);
            keys.sign(&about.wish, id, verified, now, seal)
        };
        drop(keys);
        self.passkey_answer(room, id, said);
    }

    /// Another page or tab is in front: the question is gone.
    pub(crate) fn stop_asking(&mut self) {
        if self.sheet.is_some() {
            self.answer_asking(false);
        }
    }

    /// Tell the page.
    fn passkey_answer(&mut self, room: Option<u64>, id: u64, said: Result<String, Refused>) {
        let (name, text) = match said {
            Ok(json) => ("", json),
            Err((name, why)) => (name, why),
        };
        match room {
            None => self.passkey_came(id, name, &text),
            Some(r) => {
                if let Some(rooms) = &self.rooms {
                    rooms.send(
                        r,
                        &ToRoom::Command {
                            what: crate::room::command::PASSKEY,
                            arg: format!("{id}\t{name}\t{text}"),
                        },
                    );
                }
            }
        }
    }

    /// In the page's process: what came of it.
    pub(crate) fn passkey_came(&mut self, id: u64, name: &str, text: &str) {
        let values = [name, text].map(|t| coggg_script::Datum::Text(t.into()));
        self.page_news(id, "passkey", &values);
    }

    // ------------------------------------------- a page that doesn't answer

    /// In the window: the rooms whose pages the user sees, and these pages.
    fn rooms_seen(&self) -> Vec<(u64, u64)> {
        let own = self.remote.as_ref().map(|r| (r.room, self.tab_id));
        let hosted = self.hosted.iter().map(|h| (h.room, h.id));
        let hosted = hosted.filter(|h| self.tab_around(h.1) == self.tab_id);
        own.into_iter().chain(hosted).collect()
    }

    /// Tell the rooms what the user sees of them, and ask the user about one
    /// that has kept them waiting.
    pub(crate) fn mind_rooms(&mut self) {
        let Some(rooms) = self.rooms.clone() else {
            return;
        };
        let seen = self.rooms_seen();
        rooms.tell_front(&seen);
        rooms.end_deaf();
        let now = Instant::now();
        let late = |r: u64| rooms.ask_at(r).is_some_and(|t| t <= now);
        match self.sheet.as_deref().map(|a| &a.what) {
            // It has come back.
            Some(What::Busy(r)) if !late(*r) => self.sheet = None,
            Some(_) => {}
            None => {
                if let Some((room, _)) = seen.into_iter().find(|s| late(s.0)) {
                    self.ask_about_busy(&rooms, room);
                }
            }
        }
    }

    /// When [`BrowserApp::mind_rooms`] has something to do.
    pub(crate) fn mind_rooms_in(&self) -> Option<Duration> {
        let rooms = self.rooms.as_ref()?;
        let ask = self.sheet.is_none().then(|| self.rooms_seen());
        let ask = ask.into_iter().flatten();
        let ask = ask.filter_map(|s| rooms.ask_at(s.0));
        let next = ask.chain(rooms.next_end()).min()?;
        Some(next.saturating_duration_since(Instant::now()))
    }

    fn ask_about_busy(&mut self, rooms: &crate::room::host::Rooms, room: u64) {
        let site = rooms.with_room(room, |r| r.site.clone());
        let host = site.and_then(|s| Url::parse(&s).ok()?.host_str().map(str::to_string));
        let whose = match host {
            Some(h) => format!("Scripts of {h} have"),
            None => "Its scripts have".into(),
        };
        self.menu = None;
        self.suggestions = None;
        self.sheet = Some(Box::new(Asking {
            title: "This page isn't responding".into(),
            text: format!("{whose} been busy for a while. You can wait, or stop them."),
            bad: None,
            choices: Vec::new(),
            chosen: 0,
            pin: None,
            yes: "Stop",
            no: "Wait",
            button: None,
            since: Instant::now(),
            what: What::Busy(room),
        }));
    }

    // ------------------------------------------------------ the microphone

    /// A page's script wants to hear the microphone. In a room the question
    /// goes to the window.
    pub(crate) fn want_microphone(&mut self, id: u64) {
        let Some(url) = self.page.as_ref().map(|p| p.url.clone()) else {
            return;
        };
        if self.within.is_some() || self.is_guest {
            let why = "The microphone can't be used in a frame";
            return self.microphone_came(id, "NotAllowedError", why);
        }
        if self.room.is_some() {
            self.room_out(RoomOut::Order {
                what: crate::room::order::MICROPHONE,
                arg: format!("{id}\t{url}"),
            });
        } else {
            self.microphone_asked(None, id, &url);
        }
    }

    /// In the window: a room asks. Only the one in front may, for a page of
    /// its site.
    pub(crate) fn room_wants_microphone(&mut self, room: u64, arg: &str) {
        let Some((id, url)) = arg.split_once('\t') else {
            return;
        };
        let (Ok(id), Ok(url)) = (id.parse(), Url::parse(url)) else {
            return;
        };
        let site = self
            .rooms
            .as_ref()
            .and_then(|r| r.with_room(room, |r| r.site.clone()));
        let own = site.is_some_and(|s| coggg_browser::broker::site_owns(&s, &url));
        if !own || self.remote.as_ref().map(|r| r.room) != Some(room) {
            let why = "Only the page in front can ask for the microphone";
            return self.microphone_answer(Some(room), id, Some(why));
        }
        self.microphone_asked(Some(room), id, &url);
    }

    fn microphone_asked(&mut self, room: Option<u64>, id: u64, url: &Url) {
        let origin = url.origin().ascii_serialization();
        if self.hearing.allowed.contains(&origin) {
            return self.microphone_answered(room, id, origin, true);
        }
        // A site that was refused doesn't ask again and again.
        let hand = match room {
            Some(_) => self
                .room_input_at
                .take()
                .is_some_and(|t| t.elapsed() < Duration::from_secs(20)),
            None => self.by_hand(),
        };
        if self.sheet.is_some() || (self.hearing.refused.contains(&origin) && !hand) {
            let why = "The user said no";
            return self.microphone_answer(room, id, Some(why));
        }
        let name = match url.host_str() {
            Some(h) => h.to_string(),
            None => "this page".into(),
        };
        self.status_message = None;
        self.menu = None;
        self.suggestions = None;
        self.blur_address();
        self.sheet = Some(Box::new(Asking {
            title: format!("Let {name} use the microphone?"),
            text: "It can then hear you. While it does, the toolbar says so, and a click there \
                   stops it."
                .into(),
            bad: None,
            choices: Vec::new(),
            chosen: 0,
            pin: None,
            yes: "Allow",
            no: "Cancel",
            button: None,
            since: Instant::now(),
            what: What::Microphone { room, id, origin },
        }));
    }

    fn microphone_answered(&mut self, room: Option<u64>, id: u64, origin: String, yes: bool) {
        if !yes {
            self.hearing.refused.insert(origin);
            return self.microphone_answer(room, id, Some("The user said no"));
        }
        self.hearing.refused.remove(&origin);
        self.hearing.allowed.insert(origin);
        if let (Some(r), Some(rooms)) = (room, &self.rooms) {
            rooms.let_hear(r);
        }
        self.microphone_answer(room, id, None);
    }

    fn microphone_answer(&mut self, room: Option<u64>, id: u64, why: Option<&str>) {
        let name = why.map_or("", |_| "NotAllowedError");
        let text = why.unwrap_or("");
        match (room, &self.rooms) {
            (Some(r), Some(rooms)) => {
                let what = crate::room::command::MICROPHONE;
                let arg = format!("{id}\t{name}\t{text}");
                rooms.send(r, &ToRoom::Command { what, arg });
            }
            _ => self.microphone_came(id, name, text),
        }
    }

    /// In the page's process: whether it may.
    pub(crate) fn microphone_came(&mut self, id: u64, name: &str, text: &str) {
        let values = [name, text].map(|t| coggg_script::Datum::Text(t.into()));
        self.page_news(id, "microphone", &values);
    }

    /// Whether any page hears the microphone now.
    pub fn is_heard(&self) -> bool {
        !self.hearing.rooms.is_empty()
            || (self.rooms.is_none() && crate::calls::voices::has_microphone())
    }

    /// The user doesn't want to be heard any more: not by anybody, until
    /// they say yes again.
    pub(crate) fn stop_hearing(&mut self) {
        self.hearing.allowed.clear();
        if let Some(rooms) = &self.rooms {
            rooms.deafen();
        } else {
            crate::calls::line::microphone(false);
        }
        self.hearing.rooms.clear();
        self.status_message = Some("The microphone is off".into());
    }

    /// Where the sheet and its parts are.
    pub fn asking_parts(&self) -> Option<AskingParts> {
        let a = self.sheet.as_deref()?;
        let w = 440.0f32.min(self.width - 16.0);
        let x = ((self.width - w) / 2.0).round();
        // Its upper edge is on the toolbar.
        let y = TOOLBAR_H - 10.0;
        let lines = self.asking_lines(a, w - 40.0).len() as f32;
        let mut at = y + 46.0 + lines * LINE + 6.0;
        let inner = |at: f32, h: f32| Rect::new(x + 20.0, at, w - 40.0, h);
        let choices = (0..a.choices.len())
            .map(|_| {
                let r = inner(at, ROW - 4.0);
                at += ROW;
                r
            })
            .collect();
        let pin = inner(at, if a.pin.is_some() { 34.0 } else { 0.0 });
        at += if a.pin.is_some() { 44.0 } else { 0.0 };
        if a.bad.is_some() {
            at += LINE;
        }
        at += 6.0;
        let yes_w = self.fonts.width(a.yes, &plain(14.0, true)) + 32.0;
        let yes = Rect::new(x + w - 20.0 - yes_w, at, yes_w, 32.0);
        let no = Rect::new(yes.x - 92.0, at, 84.0, 32.0);
        Some(AskingParts {
            sheet: Rect::new(x, y, w, at + 48.0 - y),
            choices,
            pin,
            yes,
            no,
        })
    }

    fn asking_lines(&self, a: &Asking, width: f32) -> Vec<String> {
        let font = plain(14.0, false);
        let mut out = vec![String::new()];
        for word in a.text.split(' ') {
            let last = out.last_mut().unwrap();
            let longer = format!("{last}{}{word}", if last.is_empty() { "" } else { " " });
            if last.is_empty() || self.fonts.width(&longer, &font) <= width {
                *last = longer;
            } else {
                out.push(word.to_string());
            }
        }
        out
    }

    /// A press while a sheet is open. True if it was on it.
    pub(crate) fn asking_press(&mut self, x: f32, y: f32) -> bool {
        let Some(p) = self.asking_parts() else {
            return false;
        };
        if !p.sheet.contains(x, y) {
            return false;
        }
        let Some(a) = self.sheet.as_mut() else {
            return false;
        };
        if a.since.elapsed() < PAUSE {
            return true;
        }
        if let Some(i) = p.choices.iter().position(|r| r.contains(x, y)) {
            a.chosen = i;
        } else if p.yes.contains(x, y) {
            self.answer_asking(true);
        } else if p.no.contains(x, y) {
            self.answer_asking(false);
        } else if p.pin.contains(x, y) {
            a.button = None;
        }
        true
    }

    /// A key while a sheet is open: all of them are for it, but those for
    /// the window (closing a tab, another tab), which close it.
    pub(crate) fn asking_key(&mut self, key: &Key, mods: Mods) -> bool {
        if self.focused_field() == Some(Field::Address) {
            return false;
        }
        let Some(a) = self.sheet.as_mut() else {
            return false;
        };
        if a.since.elapsed() < PAUSE {
            return true;
        }
        let n = a.choices.len();
        match key {
            Key::Escape => self.answer_asking(false),
            Key::Enter | Key::Space if a.button.is_some() => {
                let yes = a.button == Some(0);
                self.answer_asking(yes);
            }
            Key::Enter if a.pin.is_some() => self.answer_asking(true),
            Key::Down if n > 0 => a.chosen = (a.chosen + 1) % n,
            Key::Up if n > 0 => a.chosen = (a.chosen + n - 1) % n,
            Key::Tab => {
                // The field (if there is one), yes, no.
                let first = if a.pin.is_some() { None } else { Some(1) };
                a.button = match (a.button, mods.shift) {
                    (None, false) => Some(0),
                    (None, true) => Some(1),
                    (Some(0), false) => Some(1),
                    (Some(0), true) => first,
                    (_, false) if a.pin.is_some() => None,
                    (_, _) => Some(0),
                };
            }
            Key::Char(c)
                if mods.primary() && !matches!(&*c.to_ascii_lowercase(), "v" | "a" | "x" | "c") =>
            {
                return false
            }
            // A secret isn't copied.
            Key::Char(c) if mods.primary() && matches!(&*c.to_ascii_lowercase(), "x" | "c") => {}
            _ => {
                let clip = &mut self.clipboard;
                if let Some(f) = a.pin.as_mut().filter(|_| a.button.is_none()) {
                    edit_field(f, clip, key, mods);
                    a.bad = None;
                }
            }
        }
        true
    }

    pub(crate) fn draw_asking(&self, canvas: &mut Canvas) {
        let (Some(a), Some(p)) = (self.sheet.as_deref(), self.asking_parts()) else {
            return;
        };
        let r = p.sheet;
        let all = Rect::new(0.0, 0.0, self.width, self.height);
        canvas.fill_rect(
            Rect::new(r.x + 3.0, r.y + 5.0, r.width, r.height),
            rgba(0x000000, 90),
            all,
        );
        canvas.rounded_rect(
            r,
            16.0,
            theme::c(theme::POPUP),
            Some(theme::c(theme::POPUP_EDGE)),
        );
        let x = r.x + 20.0;
        let inner = Rect::new(x, r.y, r.width - 40.0, r.height);
        let write = |canvas: &mut Canvas, t: &str, y: f32, f: FontSpec, c| {
            canvas.draw_text(&self.fonts, t, x, y, f, c, inner);
        };
        write(
            canvas,
            &a.title,
            r.y + 34.0,
            plain(16.0, true),
            theme::c(theme::INK),
        );
        let mut y = r.y + 46.0;
        for l in self.asking_lines(a, inner.width) {
            write(
                canvas,
                &l,
                y + 15.0,
                plain(14.0, false),
                theme::c(theme::INK_SOFT),
            );
            y += LINE;
        }
        for (i, (c, (name, _))) in p.choices.iter().zip(&a.choices).enumerate() {
            let on = i == a.chosen;
            let (fill, edge) = match on {
                true => (theme::c(theme::SURFACE_ON), theme::c(theme::PINK)),
                false => (theme::c(theme::SURFACE), theme::c(theme::EDGE)),
            };
            canvas.rounded_rect(*c, 10.0, fill, Some(edge));
            canvas.draw_text(
                &self.fonts,
                name,
                c.x + 12.0,
                c.y + 20.0,
                plain(14.0, on),
                theme::c(theme::INK),
                *c,
            );
        }
        if let Some(f) = &a.pin {
            let here = a.button.is_none();
            let edge = if here {
                theme::c(theme::PINK)
            } else {
                theme::c(theme::EDGE)
            };
            canvas.rounded_rect(p.pin, 10.0, theme::c(theme::SURFACE), Some(edge));
            // Dots, as many as letters.
            let dots = |b: usize| f.text[..b].chars().count() * "•".len();
            let shown = TextField {
                text: "•".repeat(f.text.chars().count()),
                cursor: dots(f.cursor),
                anchor: f.anchor.map(dots),
                focused: here,
            };
            draw_field(canvas, &self.fonts, &shown, p.pin);
        }
        if let Some(bad) = &a.bad {
            write(
                canvas,
                bad,
                p.yes.y - 12.0,
                plain(13.0, false),
                theme::c(theme::DANGER),
            );
        }
        for (i, (b, t)) in [(p.yes, a.yes), (p.no, a.no)].into_iter().enumerate() {
            let over = b.contains(self.mouse.0, self.mouse.1);
            let ink = theme::c(if i == 0 { 0xffffff } else { theme::INK });
            match (i, over) {
                (0, false) => theme::glow(canvas, b, 16.0, all),
                (0, true) => theme::glow_with(canvas, b, 16.0, 215, all),
                (_, false) => canvas.rounded_rect(
                    b,
                    16.0,
                    theme::c(theme::SURFACE),
                    Some(theme::c(theme::EDGE)),
                ),
                (_, true) => canvas.rounded_rect(
                    b,
                    16.0,
                    theme::c(theme::SURFACE_HOVER),
                    Some(theme::c(theme::EDGE)),
                ),
            }
            if a.button == Some(i) {
                theme::focus_ring(canvas, b, 16.0);
            }
            let f = plain(14.0, i == 0);
            let w = self.fonts.width(t, &f);
            canvas.draw_text(
                &self.fonts,
                t,
                b.x + (b.width - w) / 2.0,
                b.y + 21.0,
                f,
                ink,
                b,
            );
        }
    }
}
