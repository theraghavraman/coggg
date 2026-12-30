//! Zoom, the draggable scroll bar, the saved session and text from input
//! methods (2.2).

use super::*;
use crate::room::ToRoom;
use coggg_browser::settings::ZOOM_STEPS;

/// Something only the window can do, asked for by a key or a menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostCommand {
    NewPrivateWindow,
    ToggleFullscreen,
    /// An element of the page fills the screen, or no longer does: the
    /// window fills the screen too, unless it already did.
    PageFullscreen(bool),
    /// A file input wants the system's dialog for choosing files (3.8):
    /// call [`BrowserApp::files_chosen`] with what was chosen.
    PickFiles(super::uploads::Wanted),
    /// A printed page (3.8): its PDF, a name for it, and whether to save it
    /// (`true`) or give it to the system to print.
    Printed(Vec<u8>, String, bool),
}

/// Most tabs brought back from the last session.
const MAX_RESTORED_TABS: usize = 30;

impl BrowserApp {
    // -------------------------------------------------------------- zoom

    /// The page viewport in the page's own pixels: what [`page_rect`]
    /// covers, divided by the zoom.
    ///
    /// [`page_rect`]: BrowserApp::page_rect
    pub fn view_rect(&self) -> Rect {
        let (r, z) = (self.page_rect(), self.zoom);
        Rect::new(r.x / z, r.y / z, r.width / z, r.height / z)
    }

    pub fn zoom_percent(&self) -> u16 {
        (self.zoom * 100.0).round() as u16
    }

    /// Zoom this tab, keeping about the same place in view.
    pub fn set_zoom_percent(&mut self, percent: u16) {
        let z = percent.clamp(25, 500) as f32 / 100.0;
        if (z - self.zoom).abs() < 0.001 {
            return;
        }
        if self.remote.is_some() {
            self.zoom = z;
            self.remote_command(
                crate::room::command::ZOOM,
                &percent.clamp(25, 500).to_string(),
            );
            self.status_message = Some(format!("Zoom {}%", self.zoom_percent()));
            return;
        }
        let before = self.content_height().max(1.0);
        let place = self.scroll_y / before;
        self.zoom = z;
        self.dropdown = None;
        self.rendering = None;
        self.scroll_y = place * self.content_height();
        self.clamp_scroll();
        self.status_message = Some(format!("Zoom {}%", self.zoom_percent()));
    }

    /// The next larger (`1`) or smaller (`-1`) zoom.
    pub fn zoom_step(&mut self, delta: i32) {
        let now = self.zoom_percent();
        let next = if delta > 0 {
            ZOOM_STEPS.iter().copied().find(|z| *z > now)
        } else {
            ZOOM_STEPS.iter().rev().copied().find(|z| *z < now)
        };
        if let Some(z) = next {
            self.set_zoom_percent(z);
        }
    }

    // -------------------------------------------------------- scroll bar

    /// The scroll bar's track and thumb, when the page is taller than the
    /// window.
    pub fn scroll_bar(&mut self) -> Option<(Rect, Rect)> {
        let content = self.content_height() * self.zoom;
        let pr = self.page_rect();
        // `<iframe scrolling=no>` has none, and one too narrow for it.
        let barred = self.within.as_ref().is_none_or(|w| w.bar);
        if content <= pr.height + 0.5 || !barred {
            return None;
        }
        let track = Rect::new(pr.right(), pr.y, SCROLLBAR_W, pr.height);
        let h = (pr.height / content * pr.height).max(32.0).min(pr.height);
        let y = pr.y + self.scroll_y * self.zoom / (content - pr.height) * (pr.height - h);
        let thumb = Rect::new(pr.right() + 2.0, y, SCROLLBAR_W - 4.0, h);
        Some((track, thumb))
    }

    /// A press on the scroll bar: hold the thumb, or jump to that place and
    /// hold it there. Returns false when the press was elsewhere.
    pub(crate) fn scroll_bar_press(&mut self, x: f32, y: f32) -> bool {
        if self.press_across(x, y) {
            return true;
        }
        let Some((track, thumb)) = self.scroll_bar() else {
            return false;
        };
        if !track.contains(x, y) {
            return false;
        }
        let on_thumb = y >= thumb.y && y < thumb.bottom();
        self.scroll_grab = Some(if on_thumb {
            y - thumb.y
        } else {
            thumb.height / 2.0
        });
        self.scroll_bar_drag(y);
        true
    }

    /// The mouse moved while the thumb is held.
    pub(crate) fn scroll_bar_drag(&mut self, y: f32) {
        let (Some(grab), Some((track, thumb))) = (self.scroll_grab, self.scroll_bar()) else {
            return;
        };
        let room = (track.height - thumb.height).max(1.0);
        let at = ((y - grab - track.y) / room).clamp(0.0, 1.0);
        self.scroll_y = at * self.max_scroll();
    }

    /// The bar along the bottom of a page that is wider than the window. It
    /// lies over the page, so that the page needs no other layout for it.
    pub fn scroll_bar_across(&mut self) -> Option<(Rect, Rect)> {
        let most = self.max_scroll_x() * self.zoom;
        let pr = self.page_rect();
        let barred = self.within.as_ref().is_none_or(|w| w.bars);
        if most <= 0.5 || pr.height < 2.0 * SCROLLBAR_W || self.page_full || !barred {
            return None;
        }
        let track = Rect::new(pr.x, pr.bottom() - SCROLLBAR_W, pr.width, SCROLLBAR_W);
        let w = (pr.width / (pr.width + most) * pr.width)
            .max(32.0)
            .min(pr.width);
        let x = pr.x + self.scroll_x * self.zoom / most * (pr.width - w);
        let thumb = Rect::new(x, track.y + 2.0, w, SCROLLBAR_W - 4.0);
        Some((track, thumb))
    }

    fn press_across(&mut self, x: f32, y: f32) -> bool {
        let Some((track, thumb)) = self.scroll_bar_across() else {
            return false;
        };
        if !track.contains(x, y) {
            return false;
        }
        let on_thumb = x >= thumb.x && x < thumb.right();
        self.scroll_grab_x = Some(if on_thumb {
            x - thumb.x
        } else {
            thumb.width / 2.0
        });
        self.scroll_bars_drag(x, y);
        true
    }

    /// The mouse moved while the thumb of one of them is held.
    pub(crate) fn scroll_bars_drag(&mut self, x: f32, y: f32) {
        self.scroll_bar_drag(y);
        let (Some(grab), Some((track, thumb))) = (self.scroll_grab_x, self.scroll_bar_across())
        else {
            return;
        };
        let room = (track.width - thumb.width).max(1.0);
        let at = ((x - grab - track.x) / room).clamp(0.0, 1.0);
        self.scroll_x = at * self.max_scroll_x();
    }

    fn draw_across(&mut self, canvas: &mut Canvas) {
        let Some((track, thumb)) = self.scroll_bar_across() else {
            return;
        };
        canvas.fill_rect(track, rgba(0xf3f4f6, 230), track);
        let active = self.scroll_grab_x.is_some() || track.contains(self.mouse.0, self.mouse.1);
        let color = if active { rgb(0x8b7fd0) } else { rgb(0xd3cbef) };
        canvas.fill_rounded(thumb, [thumb.height / 2.0; 4], color, track);
    }

    pub(crate) fn draw_scroll_bar(&mut self, canvas: &mut Canvas) {
        if self.page_full || self.page_only {
            return;
        }
        self.draw_across(canvas);
        let Some((track, thumb)) = self.scroll_bar() else {
            return;
        };
        canvas.fill_rect(track, rgb(0xfaf8ff), track);
        let active = self.scroll_grab.is_some() || track.contains(self.mouse.0, self.mouse.1);
        let r = thumb.width / 2.0;
        canvas.fill_rounded(
            thumb,
            [r; 4],
            if active { rgb(0x8b7fd0) } else { rgb(0xd3cbef) },
            track,
        );
    }

    // ----------------------------------------------------------- session

    /// The window's size and open tabs, as kept for the next start. Nothing
    /// for a private window.
    pub fn session_text(&self) -> String {
        let mut out = format!("window\t{}\t{}\n", self.width as i32, self.height as i32);
        for i in 0..self.tabs.len() {
            let url = if i == self.active {
                self.loading
                    .as_ref()
                    .map(|l| l.url.clone())
                    .or_else(|| self.page.as_ref().map(|p| p.url.clone()))
                    .or_else(|| self.remote.as_ref().and_then(|r| r.url.clone()))
            } else {
                self.tabs[i].as_ref().and_then(|t| {
                    t.loading
                        .as_ref()
                        .map(|l| l.url.clone())
                        .or_else(|| t.page.as_ref().map(|p| p.url.clone()))
                        .or_else(|| t.remote.as_ref().and_then(|r| r.url.clone()))
                })
            };
            let Some(url) = url.filter(|u| u.host_str() != Some("error")) else {
                continue;
            };
            let mark = if i == self.active { "active" } else { "tab" };
            out.push_str(&format!("{mark}\t{url}\n"));
        }
        out
    }

    /// Remember the session of the last run, read at start.
    pub fn set_last_session(&mut self, text: Option<String>) {
        self.last_session = text
            .map(|t| {
                t.lines()
                    .filter_map(|l| {
                        let (mark, url) = l.split_once('\t')?;
                        let on = match mark {
                            "active" => true,
                            "tab" => false,
                            _ => return None,
                        };
                        let url = Url::parse(url).ok()?;
                        (url.as_str() != NEW_TAB_URL).then_some((url, on))
                    })
                    .take(MAX_RESTORED_TABS)
                    .collect()
            })
            .unwrap_or_default();
    }

    /// The window size in a saved session.
    pub fn session_size(text: &str) -> Option<(f64, f64)> {
        let l = text.lines().find_map(|l| l.strip_prefix("window\t"))?;
        let (w, h) = l.split_once('\t')?;
        let (w, h): (f64, f64) = (w.parse().ok()?, h.parse().ok()?);
        ((320.0..=10_000.0).contains(&w) && (240.0..=10_000.0).contains(&h)).then_some((w, h))
    }

    pub fn can_restore_session(&self) -> bool {
        !self.last_session.is_empty()
    }

    /// Open the tabs of the last session (once).
    pub fn restore_last_session(&mut self) {
        let tabs = std::mem::take(&mut self.last_session);
        if tabs.is_empty() {
            return;
        }
        // An untouched new tab makes room for them.
        let blank = self.tabs.len() == 1
            && self.nav.history.entries().len() <= 1
            && self
                .page
                .as_ref()
                .is_none_or(|p| p.url.as_str() == NEW_TAB_URL);
        let first = if blank { 0 } else { self.tabs.len() };
        let mut show = first;
        for (n, (url, on)) in tabs.into_iter().enumerate() {
            if n == 0 && blank {
                self.address.blur();
                self.navigate_to(url);
            } else {
                self.select_tab(self.tabs.len() - 1);
                self.open_behind(url, None, None);
            }
            if on {
                show = first + n;
            }
        }
        self.select_tab(show.min(self.tabs.len() - 1));
        self.status_message = None;
    }

    // -------------------------------------------------------- the window

    /// The next thing the window should do.
    pub fn take_host_command(&mut self) -> Option<HostCommand> {
        (!self.host_commands.is_empty()).then(|| self.host_commands.remove(0))
    }

    /// Mark this as a private window (it says so in the toolbar and title).
    pub fn set_private(&mut self, on: bool) {
        self.private = on;
    }

    pub fn is_private(&self) -> bool {
        self.private
    }

    /// Never run scripts, whatever the settings say (`--no-js`).
    pub fn force_no_javascript(&mut self) {
        self.no_js_forced = true;
        self.set_javascript(false);
    }

    /// The settings page was shown: use what it saved.
    pub(crate) fn settings_changed(&mut self) {
        let s = self.fetcher.settings();
        self.set_javascript(s.javascript && !self.no_js_forced);
        if self.fetcher.profile().visits.is_empty() {
            self.closed_tabs.clear();
        }
    }

    // -------------------------------------------------------------- text

    /// Text from an input method (Hindi, Chinese, accents, emoji): typed
    /// into whatever has the keyboard.
    pub fn text_input(&mut self, text: &str) {
        self.preedit = None;
        if self.remote.is_some() && self.focused_field() != Some(Field::Address) {
            self.room_send_commit(text);
            return;
        }
        if self.guest_input(ToRoom::Commit { text: text.into() }) {
            return;
        }
        if self.focused_field().is_none() {
            if let Some(n) = self.frame_focus {
                self.with_frame(n, |app| app.text_input(text));
                return;
            }
        }
        if self.focused_field().is_none() && self.edited().is_some() {
            return self.compose_text(text, true);
        }
        if self.focused_field().is_some() || self.control_has_text_focus() {
            self.key(Key::Char(text.to_string()), Mods::default());
        }
    }

    /// Text an input method is still composing.
    pub fn set_preedit(&mut self, text: Option<String>) {
        if self.remote.is_some() && self.focused_field() != Some(Field::Address) {
            self.room_send_preedit(text);
            return;
        }
        if self.guest.is_some() {
            self.guest_input(ToRoom::Preedit { text });
            return;
        }
        if let Some(n) = self.frame_focus.filter(|_| self.focused_field().is_none()) {
            self.with_frame(n, |app| app.set_preedit(text));
            return;
        }
        if self.focused_field().is_none() && self.edited().is_some() {
            return self.compose_text(&text.unwrap_or_default(), false);
        }
        self.preedit = text.filter(|t| !t.is_empty());
    }

    /// Whether Cut and Copy have something to act on.
    pub(crate) fn has_field_selection(&self) -> bool {
        match self.focused_field() {
            Some(Field::Address) => self.address.has_selection(),
            Some(Field::Find) => self.find.as_ref().is_some_and(|f| f.field.has_selection()),
            None if self.edited().is_some() => {
                (self.marks.at).is_some_and(|(a, b)| (a.node, a.at) != (b.node, b.at))
            }
            None => self
                .control_focus
                .as_ref()
                .is_some_and(|c| c.field.has_selection()),
        }
    }

    /// Where text is being typed, in window pixels (input methods put their
    /// list of candidates next to it).
    pub fn text_area(&mut self) -> Option<Rect> {
        match self.focused_field() {
            Some(Field::Address) => Some(self.address_rect()),
            Some(Field::Find) => Some(self.find_bar_parts().0),
            None if self.remote.is_some() => {
                let (x, y, w, h) = self.remote.as_ref()?.typing?;
                Some(Rect::new(x, y + self.chrome_height(), w, h))
            }
            None if self.frame_focus.is_some() => {
                let n = self.frame_focus?;
                self.with_frame(n, |app| app.text_area()).flatten()
            }
            None if self.edited().is_some() => self.caret_box(),
            None => {
                let node = self
                    .control_focus
                    .as_ref()
                    .filter(|c| c.kind.is_text_entry())?
                    .node;
                let (b, _) = self.control_boxes(node)?;
                let (v, z) = (self.view_rect(), self.zoom);
                Some(Rect::new(
                    (v.x + b.x - self.scroll_x) * z,
                    (v.y + b.y - self.scroll_y) * z,
                    b.width * z,
                    b.height * z,
                ))
            }
        }
    }

    pub(crate) fn draw_preedit(&mut self, canvas: &mut Canvas) {
        let (Some(text), Some(at)) = (self.preedit.clone(), self.text_area()) else {
            return;
        };
        let w = self.fonts.width(&text, &FIELD_FONT) + 20.0;
        let all = Rect::new(0.0, 0.0, self.width, self.height);
        let r = Rect::new(
            at.x.min(self.width - w).max(0.0),
            (at.bottom() + 4.0).min(self.height - 30.0),
            w,
            28.0,
        );
        menu::draw_popup(canvas, r, all);
        canvas.draw_text(
            &self.fonts,
            &text,
            r.x + 10.0,
            r.y + 18.5,
            FIELD_FONT,
            rgb(0x111827),
            r,
        );
        canvas.fill_rect(
            Rect::new(r.x + 10.0, r.y + 22.0, w - 20.0, 1.0),
            rgb(0x1d4ed8),
            all,
        );
    }
}
