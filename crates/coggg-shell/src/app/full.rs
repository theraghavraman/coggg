//! An element that fills the screen (`requestFullscreen`, 3.6): the window
//! fills the screen too and leaves out its toolbar, until Escape, F11 or
//! the page itself ends it.

use super::room_mode::RoomOut;
use super::*;

impl BrowserApp {
    /// Whether an element of this page fills the screen.
    pub(crate) fn page_is_full(&self) -> bool {
        let Some(doc) = self.page.as_ref().map(|p| &p.styled.doc) else {
            return false;
        };
        doc.full.is_some_and(|n| doc.is_attached(n))
    }

    /// The page said that an element fills the screen, or that none does.
    pub(crate) fn page_full_changed(&mut self, on: bool) {
        if self.within.is_some() || self.page_full == on {
            return;
        }
        self.page_full = on;
        if self.room.is_some() {
            self.room_out(RoomOut::Order {
                what: crate::room::order::FULLSCREEN,
                arg: if on { "1" } else { "0" }.into(),
            });
        } else {
            self.host_commands.push(HostCommand::PageFullscreen(on));
        }
        self.clamp_scroll();
    }

    /// Escape, F11, another tab: the element no longer fills the screen.
    pub fn leave_page_full(&mut self) {
        if self.remote.is_some() {
            self.remote_command(crate::room::command::LEAVE_FULL, "");
            self.page_full_changed(false);
            return;
        }
        let out = self.with_scripts(|ps, doc, env| ps.leave_fullscreen(doc, env));
        match out {
            Some(out) => self.apply_script_outcome(out),
            None => {
                if let Some(p) = self.page.as_mut() {
                    p.styled.doc.set_full(None);
                }
            }
        }
        self.page_full_changed(false);
    }

    /// F11 and the menu's entry.
    pub(crate) fn toggle_fullscreen(&mut self) {
        if self.page_full {
            self.leave_page_full();
        } else {
            self.host_commands.push(HostCommand::ToggleFullscreen);
        }
    }

    /// A page that is gone, or changed without saying so, can't keep the
    /// screen.
    pub(crate) fn check_page_full(&mut self) {
        if self.page_full && self.remote.is_none() && !self.page_is_full() {
            if let Some(p) = self.page.as_mut() {
                p.styled.doc.set_full(None);
            }
            self.page_full_changed(false);
        }
    }
}
