//! A single-line editable text model, used by the address bar and the
//! find-in-page field. Positions are byte indexes on char boundaries. A
//! selection runs between `anchor` and `cursor` (either order).

#[derive(Clone, Debug, Default)]
pub struct TextField {
    pub text: String,
    /// Byte index of the caret (always on a char boundary).
    pub cursor: usize,
    /// The other end of the selection, when text is selected.
    pub anchor: Option<usize>,
    pub focused: bool,
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

impl TextField {
    pub fn set_text(&mut self, s: &str) {
        self.text = s.to_string();
        self.cursor = self.text.len();
        self.anchor = None;
    }

    pub fn focus_select_all(&mut self) {
        self.focused = true;
        self.select_all();
    }

    pub fn blur(&mut self) {
        self.focused = false;
        self.anchor = None;
    }

    pub fn select_all(&mut self) {
        self.cursor = self.text.len();
        self.anchor = if self.text.is_empty() { None } else { Some(0) };
    }

    /// The selected byte range, if any text is selected.
    pub fn selection(&self) -> Option<(usize, usize)> {
        let a = self.anchor?;
        let (s, e) = (a.min(self.cursor), a.max(self.cursor));
        (s < e).then_some((s, e))
    }

    pub fn has_selection(&self) -> bool {
        self.selection().is_some()
    }

    /// True when the whole (non-empty) text is selected.
    pub fn all_selected(&self) -> bool {
        self.selection() == Some((0, self.text.len()))
    }

    pub fn selected_text(&self) -> Option<&str> {
        self.selection().map(|(s, e)| &self.text[s..e])
    }

    /// Remove the selected text; returns whether there was any.
    fn delete_selection(&mut self) -> bool {
        match self.selection() {
            Some((s, e)) => {
                self.text.replace_range(s..e, "");
                self.cursor = s;
                self.anchor = None;
                true
            }
            None => {
                self.anchor = None;
                false
            }
        }
    }

    /// Type text at the caret, replacing any selection. Control characters
    /// (newlines, tabs) are dropped.
    pub fn insert(&mut self, s: &str) {
        self.delete_selection();
        let clean: String = s.chars().filter(|c| !c.is_control()).collect();
        self.text.insert_str(self.cursor, &clean);
        self.cursor += clean.len();
    }

    /// Type text keeping line breaks (a text area); other control
    /// characters are dropped.
    pub fn insert_multiline(&mut self, s: &str) {
        self.delete_selection();
        let clean: String = s
            .replace("\r\n", "\n")
            .chars()
            .filter(|c| *c == '\n' || !c.is_control())
            .collect();
        self.text.insert_str(self.cursor, &clean);
        self.cursor += clean.len();
    }

    /// Paste text: surrounding whitespace is trimmed and line breaks inside
    /// (a URL wrapped across lines in a mail, say) are removed, then the
    /// result is inserted like typed text.
    pub fn paste(&mut self, s: &str) {
        let joined: String = s.lines().map(str::trim).collect::<Vec<_>>().join("");
        let trimmed = joined.trim().replace('\t', " ");
        if trimmed.is_empty() {
            return;
        }
        self.insert(&trimmed);
    }

    /// The selected text, removed (for Cut).
    pub fn cut(&mut self) -> Option<String> {
        let s = self.selected_text()?.to_string();
        self.delete_selection();
        Some(s)
    }

    fn prev_boundary(&self, from: usize) -> usize {
        self.text[..from]
            .char_indices()
            .next_back()
            .map(|(i, _)| i)
            .unwrap_or(0)
    }

    fn next_boundary(&self, from: usize) -> usize {
        self.text[from..]
            .chars()
            .next()
            .map(|c| from + c.len_utf8())
            .unwrap_or(from)
    }

    /// Start of the word before `from` (skipping separators first).
    fn word_start(&self, from: usize) -> usize {
        let mut i = from;
        while i > 0 {
            let p = self.prev_boundary(i);
            if is_word_char(self.text[p..i].chars().next().unwrap()) {
                break;
            }
            i = p;
        }
        while i > 0 {
            let p = self.prev_boundary(i);
            if !is_word_char(self.text[p..i].chars().next().unwrap()) {
                break;
            }
            i = p;
        }
        i
    }

    /// End of the word after `from` (skipping separators first).
    fn word_end(&self, from: usize) -> usize {
        let len = self.text.len();
        let mut i = from;
        while i < len {
            let c = self.text[i..].chars().next().unwrap();
            if is_word_char(c) {
                break;
            }
            i += c.len_utf8();
        }
        while i < len {
            let c = self.text[i..].chars().next().unwrap();
            if !is_word_char(c) {
                break;
            }
            i += c.len_utf8();
        }
        i
    }

    /// Move the caret to `to`. With `extend`, the selection grows from its
    /// anchor (or from the old caret); without, any selection is dropped.
    fn move_to(&mut self, to: usize, extend: bool) {
        if extend {
            if self.anchor.is_none() {
                self.anchor = Some(self.cursor);
            }
        } else {
            self.anchor = None;
        }
        self.cursor = to;
        if self.anchor == Some(self.cursor) {
            self.anchor = None;
        }
    }

    pub fn left(&mut self, extend: bool) {
        if !extend {
            if let Some((s, _)) = self.selection() {
                return self.move_to(s, false);
            }
        }
        let to = self.prev_boundary(self.cursor);
        self.move_to(to, extend);
    }

    pub fn right(&mut self, extend: bool) {
        if !extend {
            if let Some((_, e)) = self.selection() {
                return self.move_to(e, false);
            }
        }
        let to = self.next_boundary(self.cursor);
        self.move_to(to, extend);
    }

    pub fn word_left(&mut self, extend: bool) {
        let from = match (extend, self.selection()) {
            (false, Some((s, _))) => s,
            _ => self.cursor,
        };
        let to = self.word_start(from);
        self.move_to(to, extend);
    }

    pub fn word_right(&mut self, extend: bool) {
        let from = match (extend, self.selection()) {
            (false, Some((_, e))) => e,
            _ => self.cursor,
        };
        let to = self.word_end(from);
        self.move_to(to, extend);
    }

    pub fn home(&mut self, extend: bool) {
        self.move_to(0, extend);
    }

    pub fn end(&mut self, extend: bool) {
        let len = self.text.len();
        self.move_to(len, extend);
    }

    pub fn backspace(&mut self) {
        if self.delete_selection() || self.cursor == 0 {
            return;
        }
        let p = self.prev_boundary(self.cursor);
        self.text.replace_range(p..self.cursor, "");
        self.cursor = p;
    }

    pub fn delete(&mut self) {
        if self.delete_selection() || self.cursor >= self.text.len() {
            return;
        }
        let n = self.next_boundary(self.cursor);
        self.text.replace_range(self.cursor..n, "");
    }

    /// Delete the word before the caret (Option+Backspace / Ctrl+Backspace).
    pub fn delete_word_back(&mut self) {
        if self.delete_selection() {
            return;
        }
        let s = self.word_start(self.cursor);
        self.text.replace_range(s..self.cursor, "");
        self.cursor = s;
    }

    /// Delete from the start of the field to the caret (Cmd+Backspace).
    pub fn delete_to_start(&mut self) {
        if self.delete_selection() {
            return;
        }
        self.text.replace_range(0..self.cursor, "");
        self.cursor = 0;
    }

    /// Place the caret at a byte index (clamped to a char boundary), as a
    /// click does; with `extend` (Shift+click or a drag) select up to it.
    pub fn set_cursor(&mut self, byte: usize, extend: bool) {
        let mut b = byte.min(self.text.len());
        while !self.text.is_char_boundary(b) {
            b -= 1;
        }
        self.move_to(b, extend);
    }

    /// Select the word around a byte index (double-click).
    pub fn select_word_at(&mut self, byte: usize) {
        self.set_cursor(byte, false);
        let c = self.text[self.cursor..].chars().next();
        if !c.is_some_and(is_word_char) {
            return;
        }
        let mut s = self.cursor;
        while s > 0 {
            let p = self.prev_boundary(s);
            if !is_word_char(self.text[p..s].chars().next().unwrap()) {
                break;
            }
            s = p;
        }
        let e = self.word_end(self.cursor);
        self.anchor = Some(s);
        self.cursor = e;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(text: &str) -> TextField {
        let mut f = TextField::default();
        f.set_text(text);
        f.focused = true;
        f
    }

    #[test]
    fn editing() {
        let mut f = TextField::default();
        f.set_text("cognet://demo/");
        f.focus_select_all();
        f.insert("exämple.com");
        assert_eq!(f.text, "exämple.com");
        f.home(false);
        f.right(false);
        f.right(false);
        f.right(false);
        f.backspace();
        assert_eq!(f.text, "exmple.com");
        f.end(false);
        f.backspace();
        f.insert("org");
        assert_eq!(f.text, "exmple.coorg");
        f.set_cursor(3, false);
        f.delete();
        assert_eq!(f.text, "exmle.coorg");
    }

    #[test]
    fn shift_arrows_select_and_typing_replaces() {
        let mut f = field("https://example.com/docs");
        f.end(false);
        for _ in 0..4 {
            f.left(true);
        }
        assert_eq!(f.selected_text(), Some("docs"));
        f.insert("api");
        assert_eq!(f.text, "https://example.com/api");
        // Shift+Home selects to the start; plain Left collapses to its start.
        f.home(true);
        assert!(f.all_selected());
        f.left(false);
        assert_eq!((f.cursor, f.selection()), (0, None));
        // Shrinking a selection back to nothing clears it.
        f.right(true);
        f.left(true);
        assert_eq!(f.selection(), None);
    }

    #[test]
    fn word_movement_and_deletion() {
        let mut f = field("https://docs.rs/serde/latest");
        f.end(false);
        f.word_left(false);
        assert_eq!(&f.text[f.cursor..], "latest");
        f.word_left(true);
        assert_eq!(f.selected_text(), Some("serde/"));
        // Like macOS: with a selection, a word move starts from its end.
        f.word_right(false);
        assert_eq!(f.cursor, f.text.len());
        assert!(!f.has_selection());
        f.home(false);
        f.word_right(false);
        assert_eq!(&f.text[..f.cursor], "https");
        f.end(false);
        f.delete_word_back();
        assert_eq!(f.text, "https://docs.rs/serde/");
        f.delete_word_back();
        assert_eq!(f.text, "https://docs.rs/");
        f.set_cursor(8, false);
        f.delete_to_start();
        assert_eq!(f.text, "docs.rs/");
        f.select_word_at(1);
        assert_eq!(f.selected_text(), Some("docs"));
    }

    #[test]
    fn paste_trims_whitespace_and_line_breaks() {
        let mut f = field("");
        f.paste("  \n https://example.com/a-very-long-\n   path?q=1 \t\n");
        assert_eq!(f.text, "https://example.com/a-very-long-path?q=1");
        // Pasting over a selection replaces it.
        f.select_all();
        f.paste("\texample.org  ");
        assert_eq!(f.text, "example.org");
        // Whitespace-only paste changes nothing.
        f.paste("   \n ");
        assert_eq!(f.text, "example.org");
    }

    #[test]
    fn cut_and_copy_text() {
        let mut f = field("cognet://demo/index.html");
        assert_eq!(f.selected_text(), None);
        assert_eq!(f.cut(), None);
        f.select_all();
        assert_eq!(f.selected_text(), Some("cognet://demo/index.html"));
        assert_eq!(f.cut().as_deref(), Some("cognet://demo/index.html"));
        assert_eq!(f.text, "");
        assert!(!f.has_selection());
    }
}
