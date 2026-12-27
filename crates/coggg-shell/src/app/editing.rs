//! Typing into the page itself (4.1): what is marked in it, its caret, and
//! the keys, input methods and clipboard of what is edited there.
//!
//! What is edited is changed by `edit.js` in `coggg-script`, so that pages
//! hear of all of it and can do it their own way. Here is what the window
//! has to do with it: who gets a key, and what is drawn over the page.

use super::{BrowserApp, Key, Mods, PagePress};
use crate::canvas::{rgba, Canvas};
use crate::clipboard::Clipboard;
use coggg_engine::caret::{Rows, Spot};
use coggg_engine::css::values::Color;
use coggg_engine::dom::NodeId;
use coggg_engine::layout::Rect;
use coggg_engine::style::Overflow;
use coggg_script::{EventInit, Marked, Outcome};

/// What is marked in the page, as its scripts have it.
#[derive(Default)]
pub(crate) struct Marks {
    pub at: Marked,
    /// The user marked it outside of what is edited: it is drawn as text
    /// that is selected there.
    pub by_hand: bool,
    /// Text of an input method that isn't finished.
    pub composing: Marked,
    /// The lines around what is marked, for a layout.
    lines: Option<(u64, (NodeId, NodeId), Rows)>,
    /// What the page would copy, as text and as HTML.
    copied: (Option<String>, Option<String>),
}

/// Where a press marks something, and how the mouse goes on with it.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum How {
    Put,
    Extend,
    Word,
}

impl BrowserApp {
    /// The element that takes what is typed, if the keyboard is with one.
    pub(crate) fn edited(&self) -> Option<NodeId> {
        if self.control_focus.is_some() {
            return None;
        }
        self.script.as_ref()?;
        let doc = &self.page.as_ref()?.styled.doc;
        let body = || doc.body().filter(|_| doc.state.design);
        doc.editing_host(self.script_focus.or_else(body)?)
    }

    /// The element edited together with `n`.
    pub(crate) fn edited_at(&self, n: NodeId) -> Option<NodeId> {
        self.script.as_ref()?;
        self.page.as_ref()?.styled.doc.editing_host(n)
    }

    /// Whether what is typed goes into a text of the page, or of a frame.
    pub fn page_takes_text(&self) -> bool {
        self.focused_field().is_none() && self.focused_app().control_has_text_focus()
    }

    /// `user-select: none`: the mouse marks nothing there.
    pub(crate) fn unmarkable(&self, n: NodeId) -> bool {
        let (Some(p), Some((_, r))) = (&self.page, &self.rendering) else {
            return false;
        };
        let up = std::iter::successors(Some(n), |n| p.styled.doc.parent(*n));
        let mut own = up.filter(|n| p.styled.doc.element(*n).is_some());
        let own = own.find_map(|n| r.styles.get(n));
        own.is_some_and(|s| s.unmarkable)
    }

    fn edits(&mut self, what: &str, data: [&str; 2]) -> bool {
        let out = self.with_scripts(|ps, doc, env| ps.edit(doc, env, what, data));
        let Some(out) = out else { return false };
        let took = out.default_prevented;
        self.apply_script_outcome(out);
        took
    }

    /// What a key does in what is edited. False if it does nothing there.
    pub(crate) fn edit_key(&mut self, key: &Key, mods: Mods) -> bool {
        if self.edited().is_none() {
            return false;
        }
        let mac = cfg!(target_os = "macos");
        let main = mods.primary();
        if let Key::Char(c) = key {
            let typed = !main || (mods.ctrl && mods.alt);
            if typed {
                return self.edits("type", [c, ""]);
            }
        }
        let name = match key {
            Key::Char(c) => c.as_str(),
            Key::Space => return !main && self.edits("type", [" ", ""]),
            Key::Enter => "Enter",
            Key::Backspace => "Backspace",
            Key::Delete => "Delete",
            Key::Left => "ArrowLeft",
            Key::Right => "ArrowRight",
            Key::Up => "ArrowUp",
            Key::Down => "ArrowDown",
            Key::Home => "Home",
            Key::End => "End",
            _ => return false,
        };
        // Either key will do for a command.
        let letter = matches!(key, Key::Char(_));
        let (ctrl, meta) = match letter {
            true => (!mac, mac),
            false => (mods.ctrl, mods.meta),
        };
        let bits = [mods.shift, ctrl, mods.alt, meta];
        let bits: u8 = (0..4).map(|i| (bits[i] as u8) << i).sum();
        let how = format!("{bits} {}", if mac { "mac" } else { "other" });
        self.edits("key", [name, &how])
    }

    /// Text of an input method, for what is edited: finished or not.
    pub(crate) fn compose_text(&mut self, text: &str, done: bool) {
        self.touch();
        self.edits(if done { "commit" } else { "compose" }, [text, ""]);
    }

    /// Mark something at a place of the window, in what is edited around
    /// `host` or, without one, in the page.
    pub(crate) fn mark_at(&mut self, at: (f32, f32), how: How, host: Option<NodeId>) {
        let hears = self.script.is_some();
        if !hears || self.page.is_none() {
            return;
        }
        let init = self.mouse_init(at);
        let place = format!("{} {}", init.client_x, init.client_y);
        let what = match how {
            How::Put => "put",
            How::Extend => "extend",
            How::Word => "word",
        };
        let how = format!("{what} {}", host.map_or(-1, |n| n.0 as i64));
        self.marking = host.is_none();
        self.edits("mark", [&place, &how]);
        self.marking = false;
    }

    /// Mark all of the page, for its scripts.
    pub(crate) fn mark_all(&mut self) {
        self.marking = true;
        self.edits("key", ["a", "8 page"]);
        self.marking = false;
    }

    /// Its scripts are told what the user marks; what they mark themselves
    /// is drawn.
    pub(crate) fn take_marks(&mut self, out: &mut Outcome) {
        if let Some(m) = out.composing.take() {
            self.marks.composing = m;
        }
        if let Some(m) = out.marked.take() {
            if m != self.marks.at {
                if !self.marking {
                    self.page_selection = None;
                }
                self.marks.at = m;
                self.marks.by_hand = self.marking;
            }
        }
        if out.copy_text.is_some() || (out.copy.is_none() && out.copy_html.is_some()) {
            self.marks.copied = (out.copy_text.take(), out.copy_html.take());
        }
    }

    /// Copy, cut or paste without a field: in what is edited, or for the
    /// page's text.
    pub(crate) fn page_clip(&mut self, kind: &str, plain: bool) {
        if kind == "paste" {
            let text = self.clipboard.get_text().unwrap_or_default();
            let html = match plain {
                true => None,
                false => self.clipboard.get_html(),
            };
            self.script_clip_with(kind, &text, &html.unwrap_or_default());
            return;
        }
        self.marks.copied = (None, None);
        if self.script_clip(kind, "") || kind != "copy" {
            return;
        }
        let (text, html) = std::mem::take(&mut self.marks.copied);
        if let Some(t) = self.page_selection_text().or(text) {
            match html {
                Some(h) => self.clipboard.set_html(&h, &t),
                None => self.clipboard.set_text(&t),
            };
        }
    }

    /// The lines from one place to another, in what is edited or in the page.
    fn with_rows<R>(
        &mut self,
        within: Option<NodeId>,
        (a, b): (Spot, Spot),
        f: impl FnOnce(&Self, &Rows) -> R,
    ) -> Option<R> {
        self.rendering()?;
        let serial = self.layout_serial;
        let kept = self.marks.lines.take();
        let kept = kept.filter(|k| k.0 == serial && k.1 == (a.node, b.node));
        let lines = match kept {
            Some(k) => k,
            None => {
                let (_, r) = self.rendering.as_ref()?;
                let doc = &self.page.as_ref()?.styled.doc;
                let (styles, fonts) = (&r.styles, &*self.fonts);
                let part = Rows::part_around(doc, &r.layout, within, a.node, b.node);
                let rows = Rows::of_part(doc, styles, &r.layout, fonts, within, part);
                (serial, (a.node, b.node), rows)
            }
        };
        let r = f(self, &lines.2);
        self.marks.lines = Some(lines);
        Some(r)
    }

    /// Boxes of the layout around `n` as they are seen in the page's part of
    /// the window, and what they are cut off at.
    fn seen_boxes(&self, n: NodeId, all: Vec<Rect>) -> Vec<Rect> {
        let (Some((_, r)), Some(page)) = (&self.rendering, &self.page) else {
            return Vec::new();
        };
        let doc = &page.styled.doc;
        let mut n = Some(n);
        while let Some(at) = n.filter(|n| doc.element(*n).is_none()) {
            n = doc.parent(at);
        }
        let Some(n) = n else { return all };
        let fixed = std::iter::successors(Some(n), |n| doc.parent(*n))
            .filter_map(|n| r.styles.get(n))
            .any(|s| s.position == coggg_engine::style::Position::Fixed);
        let (sx, sy) = match fixed {
            true => (0.0, 0.0),
            false => (self.scroll_x, self.scroll_y),
        };
        let v = self.page_rect();
        let z = self.zoom;
        let place = |b: Rect| {
            Rect::new(
                v.x + (b.x - sx) * z,
                v.y + (b.y - sy) * z,
                b.width * z,
                b.height * z,
            )
        };
        let mut cut = v;
        let mut at = Some(n);
        while let Some(e) = at {
            let clips = (r.styles.get(e)).is_some_and(|s| {
                s.overflow_x != Overflow::Visible || s.overflow_y != Overflow::Visible
            }) && doc.parent(e).is_some();
            if let Some(b) = r.layout.find(e).filter(|_| clips) {
                let b = place(r.layout.seen(doc, e, b.dims.padding_box()));
                cut = cut
                    .intersection(&b)
                    .unwrap_or(Rect::new(b.x, b.y, 0.0, 0.0));
            }
            at = doc.parent(e);
        }
        let all = all.into_iter().map(|b| place(r.layout.seen(doc, n, b)));
        all.filter_map(|b| {
            // A caret is as good as nothing wide.
            let wide = Rect::new(b.x, b.y, b.width.max(1.0), b.height);
            let c = wide.intersection(&cut)?;
            (c.height > 0.0).then(|| Rect::new(c.x, c.y, b.width.min(c.width), c.height))
        })
        .collect()
    }

    fn common(&self, a: Spot, b: Spot) -> Option<NodeId> {
        let doc = &self.page.as_ref()?.styled.doc;
        let there = |s: Spot| s.node.0 < doc.nodes.len();
        if !there(a) || !there(b) {
            return None;
        }
        let host = doc.editing_host(a.node)?;
        doc.contains(host, b.node).then_some(host)
    }

    /// Where the caret is, in the window.
    pub(crate) fn caret_box(&mut self) -> Option<Rect> {
        let host = self.edited()?;
        let (_, at) = self.marks.at?;
        if self.common(at, at) != Some(host) {
            return None;
        }
        let r = self.with_rows(Some(host), (at, at), |app, rows| {
            rows.rect(&app.page.as_ref()?.styled.doc, at)
        })??;
        self.seen_boxes(at.node, vec![r]).first().copied()
    }

    /// The boxes of what is marked between two places, in the window.
    fn marked_boxes(&mut self, (a, b): (Spot, Spot)) -> Vec<Rect> {
        let within = self.common(a, b);
        let boxes = self.with_rows(within, (a, b), |app, rows| match app.page.as_ref() {
            Some(p) => rows.rects(&p.styled.doc, a, b),
            None => Vec::new(),
        });
        self.seen_boxes(a.node, boxes.unwrap_or_default())
    }

    /// The boxes of what a script or an edit has marked, and the caret.
    pub fn page_marks(&mut self) -> (Vec<Rect>, Option<Rect>) {
        let Some((a, b)) = self.marks.at.filter(|_| !self.marks.by_hand) else {
            return (Vec::new(), None);
        };
        let field = self.control_focus.as_ref();
        if field.is_some_and(|f| f.kind.is_text_entry()) || self.page.is_none() {
            return (Vec::new(), None);
        }
        if (a.node, a.at) != (b.node, b.at) {
            return (self.marked_boxes((a, b)), None);
        }
        (Vec::new(), self.caret_box())
    }

    pub(crate) fn draw_marks(&mut self, canvas: &mut Canvas) {
        if self.script.is_none() || (self.marks.at.is_none() && self.marks.composing.is_none()) {
            return;
        }
        let window = self.page_rect();
        let (marked, caret) = self.page_marks();
        for r in marked {
            canvas.fill_rect(r, rgba(0x3b82f6, 80), window);
        }
        if let Some(m) = self.marks.composing {
            for r in self.marked_boxes(m) {
                let line = Rect::new(r.x, r.bottom() - 1.5, r.width, 1.5);
                canvas.fill_rect(line, self.caret_color(m.1.node), window);
            }
        }
        if let (Some(r), Some((_, at))) = (caret, self.marks.at) {
            let line = Rect::new(r.x, r.y, 1.5, r.height);
            canvas.fill_rect(line, self.caret_color(at.node), window);
        }
    }

    /// As its text.
    fn caret_color(&self, n: NodeId) -> Color {
        let doc = self.page.as_ref().map(|p| &p.styled.doc);
        let styles = self.rendering.as_ref().map(|r| &r.1.styles);
        let mut at = Some(n);
        while let (Some(n), Some(doc), Some(s)) = (at, doc, styles) {
            if let Some(s) = s.get(n) {
                return s.color;
            }
            at = doc.parent(n);
        }
        Color::BLACK
    }

    /// A press in what is edited around `host`. The mouse goes on marking
    /// from there.
    pub(crate) fn press_edited(
        &mut self,
        at: (f32, f32),
        node: NodeId,
        host: NodeId,
        double: bool,
    ) {
        self.page_selection = None;
        self.page_caret = None;
        let how = match (double, self.shift_held) {
            (true, _) => How::Word,
            (_, true) => How::Extend,
            _ => How::Put,
        };
        self.mark_at(at, how, Some(host));
        self.page_press = Some(PagePress {
            start: at,
            anchor: None,
            link: None,
            dragged: false,
            new_tab: false,
            node: Some(node),
            double,
            edited: Some(host),
        });
    }

    /// The page's scripts hear of an event that has text and HTML with it.
    pub(crate) fn script_clip_with(&mut self, kind: &str, text: &str, html: &str) -> bool {
        let focus = self.control_focus.as_ref().map(|f| f.node);
        let body = || self.page.as_ref().and_then(|p| p.styled.doc.body());
        let Some(node) = focus.or(self.script_focus).or_else(body) else {
            return false;
        };
        let init = EventInit {
            key: text.to_string(),
            code: html.to_string(),
            ..Default::default()
        };
        self.script_event(node, kind, init)
    }
}
