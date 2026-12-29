//! What the address bar offers while you type (2.2): the address or search
//! Enter would open, then matching bookmarks and visited pages. Everything
//! comes from the profile on this computer; nothing typed is sent anywhere
//! before Enter.

use super::*;

const ROW_H: f32 = 34.0;
const MAX_ROWS: usize = 7;

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Search,
    Address,
    Visited,
    Bookmark,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Suggestion {
    pub kind: Kind,
    pub title: String,
    pub detail: String,
    pub url: Url,
}

pub struct Suggestions {
    pub rows: Vec<Suggestion>,
    /// Picked with the arrow keys or the mouse.
    pub picked: Option<usize>,
}

impl BrowserApp {
    pub fn suggestions(&self) -> Option<&Suggestions> {
        self.suggestions.as_ref()
    }

    /// The address bar's text changed.
    pub(crate) fn update_suggestions(&mut self) {
        let typed = self.address.text.trim().to_string();
        if typed.is_empty() || !self.address.focused {
            self.suggestions = None;
            return;
        }
        let settings = self.fetcher.settings();
        let mut rows = Vec::new();
        match settings.typed_address(&typed) {
            Some(url) => rows.push(Suggestion {
                kind: Kind::Address,
                title: display_address(&url),
                detail: "Open".into(),
                url,
            }),
            None => {
                if let Ok(url) = settings.resolve_input(&typed) {
                    rows.push(Suggestion {
                        kind: Kind::Search,
                        title: typed.trim_start_matches('?').trim().to_string(),
                        detail: format!("Search with {}", settings.search_engine().0),
                        url,
                    });
                }
            }
        }
        for (address, title, marked) in self.fetcher.profile().suggest(&typed, MAX_ROWS) {
            let Ok(url) = Url::parse(&address) else {
                continue;
            };
            if rows.iter().any(|r| r.url == url) || rows.len() >= MAX_ROWS {
                continue;
            }
            let shown = display_address(&url);
            rows.push(Suggestion {
                kind: if marked {
                    Kind::Bookmark
                } else {
                    Kind::Visited
                },
                title: if title.trim().is_empty() {
                    shown.clone()
                } else {
                    title
                },
                detail: shown,
                url,
            });
        }
        self.suggestions = (!rows.is_empty()).then_some(Suggestions { rows, picked: None });
    }

    fn suggestions_rect(&self) -> Option<Rect> {
        let s = self.suggestions.as_ref()?;
        let ar = self.address_rect();
        Some(Rect::new(
            ar.x,
            ar.bottom() + 5.0,
            ar.width,
            s.rows.len() as f32 * ROW_H + 8.0,
        ))
    }

    fn suggestion_at(&self, x: f32, y: f32) -> Option<usize> {
        let r = self.suggestions_rect()?;
        let n = self.suggestions.as_ref()?.rows.len();
        r.contains(x, y)
            .then(|| (((y - r.y - 4.0).max(0.0) / ROW_H) as usize).min(n - 1))
    }

    /// Returns true when the mouse is over the list.
    pub(crate) fn suggestions_hover(&mut self, x: f32, y: f32) -> bool {
        match self.suggestion_at(x, y) {
            Some(i) => {
                if let Some(s) = self.suggestions.as_mut() {
                    s.picked = Some(i);
                }
                true
            }
            None => false,
        }
    }

    /// Returns true when the press landed on the list.
    pub(crate) fn suggestions_press(&mut self, x: f32, y: f32) -> bool {
        let Some(i) = self.suggestion_at(x, y) else {
            return false;
        };
        self.open_suggestion(i);
        true
    }

    fn open_suggestion(&mut self, i: usize) {
        let Some(url) = self
            .suggestions
            .take()
            .and_then(|s| s.rows.get(i).map(|r| r.url.clone()))
        else {
            return;
        };
        self.address.blur();
        self.address.set_text(url.as_str());
        self.navigate_to(url);
    }

    /// Up, Down, Enter and Esc while the list is open. Returns true if the
    /// key was used.
    pub(crate) fn suggestions_key(&mut self, key: &Key) -> bool {
        let Some(s) = self.suggestions.as_mut() else {
            return false;
        };
        let n = s.rows.len();
        match key {
            Key::Down => s.picked = Some(s.picked.map_or(0, |i| (i + 1) % n)),
            Key::Up => s.picked = Some(s.picked.map_or(n - 1, |i| (i + n - 1) % n)),
            Key::Enter => match s.picked {
                Some(i) => self.open_suggestion(i),
                None => return false,
            },
            // Esc also leaves the address bar.
            Key::Escape => {
                self.suggestions = None;
                return false;
            }
            _ => return false,
        }
        true
    }

    pub(crate) fn draw_suggestions(&self, canvas: &mut Canvas) {
        let (Some(s), Some(r)) = (&self.suggestions, self.suggestions_rect()) else {
            return;
        };
        let all = Rect::new(0.0, 0.0, self.width, self.height);
        menu::draw_popup(canvas, r, all);
        let title_font = FontSpec {
            size: 14.0,
            ..FIELD_FONT
        };
        let small = FontSpec {
            size: 12.5,
            ..FIELD_FONT
        };
        for (i, row) in s.rows.iter().enumerate() {
            let rr = Rect::new(
                r.x + 4.0,
                r.y + 4.0 + i as f32 * ROW_H,
                r.width - 8.0,
                ROW_H,
            );
            if s.picked == Some(i) {
                canvas.fill_rounded(rr, [10.0; 4], theme::c(theme::pal::soft()), all);
            }
            let disc = Rect::new(rr.x + 6.0, rr.y + (ROW_H - 24.0) / 2.0, 24.0, 24.0);
            canvas.rounded_rect(disc, 12.0, theme::c(theme::pal::soft()), None);
            let mark = match row.kind {
                Kind::Search => "?",
                Kind::Address => "→",
                Kind::Bookmark => "★",
                Kind::Visited => "↻",
            };
            canvas.draw_text(
                &self.fonts,
                mark,
                rr.x + 12.0,
                rr.y + 22.0,
                title_font,
                if row.kind == Kind::Bookmark {
                    theme::c(theme::pal::star())
                } else {
                    theme::c(theme::pal::accent())
                },
                rr,
            );
            let tx = rr.x + 36.0;
            let half = (rr.width - 48.0) * 0.62;
            let title = fit(&self.fonts, &row.title, &title_font, half);
            canvas.draw_text(
                &self.fonts,
                &title,
                tx,
                rr.y + 22.0,
                title_font,
                theme::c(theme::pal::ink()),
                rr,
            );
            let dx = tx + self.fonts.width(&title, &title_font) + 14.0;
            let detail = fit(&self.fonts, &row.detail, &small, rr.right() - 12.0 - dx);
            canvas.draw_text(
                &self.fonts,
                &detail,
                dx,
                rr.y + 22.0,
                small,
                theme::c(theme::pal::ink_faint()),
                rr,
            );
        }
    }
}

/// `text` cut with an ellipsis to fit `room` pixels.
pub(crate) fn fit(fonts: &FontSet, text: &str, font: &FontSpec, room: f32) -> String {
    if fonts.width(text, font) <= room {
        return text.to_string();
    }
    let dots = fonts.width("…", font);
    let ends: Vec<usize> = text.char_indices().map(|(i, _)| i).collect();
    let end = ends.partition_point(|i| fonts.width(&text[..*i], font) + dots <= room);
    let cut: String = text.chars().take(end.saturating_sub(1)).collect();
    if cut.is_empty() {
        String::new()
    } else {
        format!("{}…", cut.trim_end())
    }
}

/// An address as shown in the address bar: without a user name or password,
/// which a page can use to look like another site
/// (`https://bank.example@evil.example/`).
pub(crate) fn display_address(url: &Url) -> String {
    if url.username().is_empty() && url.password().is_none() {
        return url.to_string();
    }
    let mut u = url.clone();
    let _ = u.set_username("");
    let _ = u.set_password(None);
    u.to_string()
}
