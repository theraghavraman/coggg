//! What extensions show and do beside the page (3.3): a panel at the right
//! side of the window, pages nobody sees, keyboard shortcuts, their word in
//! the address bar and signing in.

use super::frames::{BESIDE, HIDDEN};
use super::*;
use crate::extensions::Wish;
use coggg_browser::extensions::{Extension, Json};
use std::sync::Arc;

const SIDE_W: f32 = 360.0;
/// The bar over the panel, with its name.
const HEAD_H: f32 = 34.0;
/// Most pages nobody sees.
const MOST_HIDDEN: usize = 8;

/// A page that is signed in at, for an extension.
pub(crate) struct Signing {
    pub wish: Wish,
    pub tab: u64,
    pub until: String,
}

fn opt<'a>(e: &'a Extension, j: &'a Json) -> Option<&'a str> {
    let named = j.get("path").text();
    named.or_else(|| e.manifest.at(&["side_panel", "default_path"]).text())
}

impl BrowserApp {
    // ---------------------------------------------------------- the panel

    pub(crate) fn side_width(&self) -> f32 {
        if self.side_of.is_some() && self.within.is_none() && !self.page_full {
            SIDE_W.min(self.width * 0.5)
        } else {
            0.0
        }
    }

    /// Where the panel is, without the bar over it.
    pub(crate) fn side_place(&self) -> Option<Rect> {
        self.side_of.as_ref().filter(|_| !self.inspect)?;
        let r = self.panel_rect();
        Some(Rect::new(
            r.x + 1.0,
            r.y + HEAD_H,
            r.width - 1.0,
            r.height - HEAD_H,
        ))
    }

    fn side_close(&self) -> Rect {
        let r = self.panel_rect();
        Rect::new(r.right() - 32.0, r.y + 3.0, 28.0, 28.0)
    }

    /// The panel an extension has, for this tab or for all.
    fn side_page(&self, e: &Extension) -> Option<Url> {
        let m = self.manager()?;
        let o = m.action(e, Some(self.tab_id), "Side");
        if o.get("enabled").flag() == Some(false) {
            return None;
        }
        opt(e, &o).and_then(|p| e.url(p))
    }

    pub(crate) fn open_side(&mut self, e: &Arc<Extension>) -> Result<Json, String> {
        let url = self.side_page(e).ok_or("it has no page for the panel")?;
        if self.side_of.as_deref() != Some(&*e.id) {
            self.close_side();
            if !self.add_special(BESIDE, url) {
                return Err("there is no page to open it beside".into());
            }
            self.side_of = Some(e.id.clone());
            self.rendering = None;
        }
        Ok(Json::Null)
    }

    pub(crate) fn close_side(&mut self) {
        if self.side_of.take().is_some() {
            self.drop_special(BESIDE);
            self.rendering = None;
        }
    }

    /// A press on the panel's bar. False if it wasn't there.
    pub(crate) fn side_press(&mut self, x: f32, y: f32) -> bool {
        if self.side_place().is_none() || !self.panel_rect().contains(x, y) {
            return false;
        }
        if self.side_close().contains(x, y) {
            self.close_side();
            return true;
        }
        y < self.panel_rect().y + HEAD_H
    }

    pub(crate) fn draw_side(&mut self, canvas: &mut Canvas) {
        if self.side_place().is_none() {
            return;
        }
        let r = self.panel_rect();
        canvas.fill_rect(r, rgb(0xffffff), r);
        let head = Rect::new(r.x, r.y, r.width, HEAD_H);
        theme::frame(canvas, head, false);
        canvas.fill_rect(
            Rect::new(r.x, r.y, 1.0, r.height),
            theme::c(theme::pal::line()),
            r,
        );
        let id = self.side_of.clone().unwrap_or_default();
        let name = self.fetcher.extensions().get(&id);
        let name = name.map_or(String::new(), |e| e.name.clone());
        let f = FontSpec {
            size: 13.0,
            bold: true,
            ..FontSpec::PLAIN
        };
        let clip = Rect::new(r.x + 12.0, r.y, r.width - 50.0, HEAD_H);
        let ink = theme::c(theme::pal::ink());
        canvas.draw_text(&self.fonts, &name, r.x + 12.0, r.y + 22.0, f, ink, clip);
        let c = self.side_close();
        canvas.draw_text(
            &self.fonts,
            "\u{d7}",
            c.x + 9.0,
            c.y + 20.0,
            FontSpec { size: 18.0, ..f },
            ink,
            r,
        );
        self.draw_frame(BESIDE, canvas, None);
    }

    // ------------------------------------------------- pages nobody sees

    /// `offscreen.createDocument()`: a page for what background scripts
    /// can't do themselves.
    pub(crate) fn wish_hidden(&mut self, w: Wish) {
        let path = w.arg(0).get("url").text().unwrap_or_default();
        match self.open_hidden(&w.side.ext, path) {
            // It is told when the page is there.
            Ok(n) => self.opening.push((w, n)),
            Err(e) => w.answer(Err(e)),
        }
    }

    /// Tell those who wait for a page nobody sees that it is there.
    pub(crate) fn hidden_here(&mut self) {
        let mut i = 0;
        while i < self.opening.len() {
            let node = self.opening[i].1;
            let f = self.frames.iter().find(|f| f.node == node);
            if f.is_none_or(|f| f.is_here()) {
                self.opening.remove(i).0.answer(Ok(Json::Null));
            } else {
                i += 1;
            }
        }
    }

    fn open_hidden(&mut self, e: &Arc<Extension>, path: &str) -> Result<NodeId, String> {
        if self.hidden_of.iter().any(|h| h.0 == e.id) {
            return Err("Only a single offscreen document may be created.".into());
        }
        let url = e.url(path).ok_or("it needs the address of a page")?;
        let free = (0..MOST_HIDDEN).map(|i| NodeId(HIDDEN.0 - i));
        let mut free = free.filter(|n| self.hidden_of.iter().all(|h| h.1 != *n));
        let node = free.next().ok_or("there are too many such pages")?;
        if !self.add_special(node, url) {
            return Err("there is no page to open it beside".into());
        }
        self.hidden_of.push((e.id.clone(), node));
        Ok(node)
    }

    pub(crate) fn close_hidden(&mut self, id: &str) -> bool {
        let Some(i) = self.hidden_of.iter().position(|h| h.0 == id) else {
            return false;
        };
        let (_, node) = self.hidden_of.remove(i);
        self.drop_special(node);
        true
    }

    /// Those of extensions that are gone.
    pub(crate) fn drop_beside(&mut self) {
        let on: Vec<String> = (self.fetcher.extensions().active().iter())
            .map(|e| e.id.clone())
            .collect();
        let gone = |id: &String| !on.contains(id);
        if self.side_of.as_ref().is_some_and(gone) {
            self.close_side();
        }
        let ids: Vec<String> = self.hidden_of.iter().map(|h| h.0.clone()).collect();
        for id in ids.iter().filter(|i| gone(i)) {
            self.close_hidden(id);
        }
    }

    // ------------------------------------------------------------- wishes

    pub(crate) fn wish_beside(
        &mut self,
        w: &Wish,
        e: &Arc<Extension>,
    ) -> Option<Result<Json, String>> {
        Some(match &*w.what {
            "side-open" => self.open_side(e),
            "side-close" => {
                self.close_side();
                Ok(Json::Null)
            }
            "hidden-close" => match self.close_hidden(&e.id) {
                true => Ok(Json::Null),
                false => Err("No current offscreen document.".into()),
            },
            "hidden-is" => Ok(self.hidden_of.iter().any(|h| h.0 == e.id).into()),
            _ => return None,
        })
    }

    /// `identity.launchWebAuthFlow()`: a tab to sign in, until the site
    /// sends it back to the extension's own address.
    pub(crate) fn sign_in(&mut self, w: Wish) {
        let url = w.arg(0).get("url").text().map(Url::parse);
        let Some(Ok(url)) = url.filter(|u| {
            let web = |u: &Url| matches!(u.scheme(), "http" | "https");
            u.as_ref().is_ok_and(web)
        }) else {
            return w.answer(Err("it needs the address of a page".into()));
        };
        if w.arg(0).get("interactive").flag() != Some(true) {
            return w.answer(Err("User interaction required.".into()));
        }
        let until = format!("https://{}.chromiumapp.org/", w.side.ext.id);
        self.open_tab(url);
        self.signing.push(Signing {
            wish: w,
            tab: self.tab_id,
            until,
        });
    }

    /// Whether a tab is on its way back from signing in.
    pub(crate) fn signed_in(&mut self) {
        let mut i = 0;
        while i < self.signing.len() {
            let (tab, until) = (self.signing[i].tab, &self.signing[i].until);
            let Some(at) = self.tab_index(tab) else {
                let s = self.signing.remove(i);
                let why = "The user did not approve access.";
                s.wish.answer(Err(why.into()));
                continue;
            };
            let (loading, page) = match &self.tabs[at] {
                Some(t) => (&t.loading, &t.page),
                None => (&self.loading, &self.page),
            };
            // The page there isn't loaded, or it is one that says so.
            let there = loading.as_ref().map(|l| &l.url);
            let there = there.or(page.as_ref().map(|p| &p.url));
            match there
                .map(|u| u.to_string())
                .filter(|u| u.starts_with(until))
            {
                Some(u) => {
                    let s = self.signing.remove(i);
                    s.wish.answer(Ok(Json::from(&*u)));
                    self.close_tab(at);
                }
                None => i += 1,
            }
        }
    }

    // ------------------------------------------- keyboard and address bar

    /// The shortcut of an extension. False if there is none for these keys.
    pub(crate) fn extension_key(&mut self, key: &Key, mods: Mods) -> bool {
        let Key::Char(c) = key else { return false };
        if !(mods.primary() || mods.alt || mods.ctrl) || self.within.is_some() {
            return false;
        }
        // Those that nothing may take away.
        if mods.primary() && !mods.alt && matches!(&*c.to_lowercase(), "t" | "w" | "n" | "q" | "l")
        {
            return false;
        }
        let Some(m) = self.manager() else {
            return false;
        };
        let system = if cfg!(target_os = "macos") {
            "mac"
        } else if cfg!(windows) {
            "windows"
        } else {
            "linux"
        };
        let fits = |t: &str| {
            let mut wants = Mods::default();
            let mut letter = "";
            for part in t.split('+').map(str::trim) {
                match part {
                    "Ctrl" | "Command" if cfg!(target_os = "macos") => wants.meta = true,
                    "Ctrl" | "MacCtrl" => wants.ctrl = true,
                    "Alt" => wants.alt = true,
                    "Shift" => wants.shift = true,
                    "Comma" => letter = ",",
                    "Period" => letter = ".",
                    "Space" => letter = " ",
                    l => letter = l,
                }
            }
            let same = (wants.ctrl, wants.alt, wants.shift, wants.meta)
                == (mods.ctrl, mods.alt, mods.shift, mods.meta);
            same && letter.eq_ignore_ascii_case(c)
        };
        for e in self.fetcher.extensions().active() {
            for (name, what) in e.manifest.get("commands").map() {
                let keys = what.get("suggested_key");
                let keys = [keys.get(system), keys.get("default"), keys];
                if !keys.iter().find_map(|k| k.text()).is_some_and(fits) {
                    continue;
                }
                if name == "_execute_action" {
                    let mut all = self.extension_buttons().into_iter();
                    if let Some(i) = all.position(|b| b.0.id == e.id) {
                        self.press_extension(i);
                    }
                } else {
                    self.sync_extensions();
                    m.grant(&e, self.tab_id);
                    let args = vec![Json::from(&**name), m.tab_for(&e, self.tab_id)];
                    m.fire(&e, "commands.onCommand", &Json::List(args));
                }
                return true;
            }
        }
        false
    }

    /// `word something` in the address bar, for the extension with that
    /// word. False if there is none.
    pub(crate) fn extension_word(&mut self) -> bool {
        let text = self.address.text.clone();
        let Some((word, rest)) = text.trim_start().split_once(' ') else {
            return false;
        };
        let all = self.fetcher.extensions().active();
        let mut own = all.into_iter().filter(|e| {
            let k = e.manifest.at(&["omnibox", "keyword"]).text();
            k.is_some_and(|k| k.eq_ignore_ascii_case(word))
        });
        let (Some(e), Some(m)) = (own.next(), self.manager()) else {
            return false;
        };
        self.sync_extensions();
        m.grant(&e, self.tab_id);
        let entered = Json::List(vec![Json::from(rest.trim()), "currentTab".into()]);
        m.fire(&e, "omnibox.onInputStarted", &Json::List(Vec::new()));
        m.fire(&e, "omnibox.onInputEntered", &entered);
        let shown = self.page_url().map_or(String::new(), |u| u.to_string());
        self.address.blur();
        self.address.set_text(&shown);
        true
    }
}
