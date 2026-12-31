//! Form controls in the shell: focus, typing, ticking, choosing options,
//! the drop-down list, Tab order and submitting.
//!
//! The control's live state is written into the page's document (see
//! `coggg_engine::forms`), then the page is laid out again, so what is
//! drawn always comes from the engine.

use super::{edit_field, BrowserApp, Edit, Key, Mods};
use crate::canvas::{rgb, rgba, Canvas};
use crate::clipboard::Clipboard;
use crate::textfield::TextField;
use coggg_engine::dom::NodeId;
use coggg_engine::forms::{self, ControlType, Method, SelectOption};
use coggg_engine::validity;
use coggg_engine::{Rect, Rendering};

/// The control with keyboard focus.
pub(crate) struct ControlFocus {
    pub node: NodeId,
    pub kind: ControlType,
    /// The value being edited, for text fields and text areas.
    pub field: TextField,
    /// The value scripts last heard of (`change`).
    pub known: String,
}

/// An open drop-down list of a `<select>`.
pub(crate) struct Dropdown {
    pub select: NodeId,
    pub options: Vec<SelectOption>,
    /// The select's border box, in document coordinates.
    pub anchor: Rect,
    pub hover: Option<usize>,
}

const ROW_H: f32 = 22.0;
const MAX_ROWS: usize = 12;

/// A press on a control or its label, until the button is let go.
pub(crate) struct ControlPress {
    node: NodeId,
    target: NodeId,
    via_label: bool,
    /// Where on the page, if on the control itself.
    at: Option<(f32, f32)>,
}

/// Whether a control does its work when it is clicked, not when it is
/// pressed.
fn clicks(kind: ControlType) -> bool {
    kind.is_button()
        || matches!(
            kind,
            ControlType::Checkbox | ControlType::Radio | ControlType::File | ControlType::Color
        )
}

impl BrowserApp {
    fn doc_ok(&self) -> bool {
        self.page.as_ref().is_some_and(|p| !p.is_error())
    }

    /// A control's border box and content box, in document coordinates.
    pub(crate) fn control_boxes(&mut self, node: NodeId) -> Option<(Rect, Rect)> {
        let r = self.rendering()?;
        let bb = match r.layout.find(node) {
            Some(b) => b.dims.border_box(),
            None => *r.layout.inline_rects(node).first()?,
        };
        let st = r.styles.get(node)?;
        let bw = st.used_border();
        let pad: [f32; 4] =
            std::array::from_fn(|i| st.padding[i].resolve_size(bb.width).unwrap_or(0.0));
        let content = Rect::new(
            bb.x + bw[3] + pad[3],
            bb.y + bw[0] + pad[0],
            (bb.width - bw[1] - bw[3] - pad[1] - pad[3]).max(0.0),
            (bb.height - bw[0] - bw[2] - pad[0] - pad[2]).max(0.0),
        );
        Some((bb, content))
    }

    /// The document changed: lay the page out again; `restyle` runs the
    /// cascade too (for selectors such as `:checked`).
    pub(crate) fn page_changed(&mut self, restyle: bool) {
        if restyle {
            if let Some(p) = self.page.as_mut() {
                p.restyle_due = p.restyle_due.or(Some(false));
            }
        }
        self.rendering = None;
        self.text_map = None;
    }

    /// Dialogs and popovers opened or closed: show it, and tell scripts.
    pub(crate) fn opened(&mut self, changes: &[coggg_engine::top::Change]) {
        if changes.is_empty() {
            return;
        }
        self.page_changed(true);
        self.script_opened(changes);
    }

    /// Escape closes the popover or modal dialog opened last.
    pub(crate) fn close_topmost(&mut self) -> bool {
        let Some(page) = self.page.as_mut() else {
            return false;
        };
        let doc = &mut page.styled.doc;
        let Some(shown) = doc.topmost() else {
            return false;
        };
        if !shown.modal {
            let changes = doc.hide_popover(shown.node);
            self.opened(&changes);
        } else if !self.script_event(shown.node, "cancel", coggg_script::EventInit::default()) {
            if let Some(page) = self.page.as_mut() {
                let changes = page.styled.doc.close_dialog(shown.node);
                self.opened(&changes);
            }
        }
        true
    }

    pub fn focused_control(&self) -> Option<NodeId> {
        self.control_focus.as_ref().map(|f| f.node)
    }

    /// A text field or text area has the keyboard.
    pub(crate) fn control_has_text_focus(&self) -> bool {
        if let Some(g) = &self.guest {
            return g.typing;
        }
        if let Some(r) = &self.remote {
            return r.typing.is_some();
        }
        if self.edited().is_some() {
            return true;
        }
        self.control_focus
            .as_ref()
            .is_some_and(|f| f.kind.is_text_entry())
    }

    /// Give `node` the keyboard (a click, Tab or a label).
    pub fn focus_control(&mut self, node: NodeId) {
        let Some(page) = &self.page else { return };
        let doc = &page.styled.doc;
        let Some(kind) = forms::control_type(doc, node) else {
            return;
        };
        if forms::is_disabled(doc, node) || kind == ControlType::Hidden {
            return;
        }
        let moved = self.focused_control() != Some(node);
        let known = match self.control_focus.as_mut() {
            Some(f) if !moved => std::mem::take(&mut f.known),
            _ => forms::value(doc, node),
        };
        if moved {
            self.blur_control();
        }
        let Some(page) = &self.page else { return };
        let mut field = TextField::default();
        if kind.is_text_entry() {
            field.set_text(&forms::value(&page.styled.doc, node));
            field.focused = true;
            field.end(false);
        }
        self.address.blur();
        if let Some(b) = self.find.as_mut() {
            b.field.blur();
        }
        self.dropdown = None;
        self.control_focus = Some(ControlFocus {
            node,
            kind,
            field,
            known,
        });
        self.scroll_control_into_view(node);
        if moved {
            self.focus_event(node, "focus", "focusin");
        }
    }

    /// Take the keyboard from the control (or other element) that has it.
    pub fn blur_control(&mut self) {
        self.dropdown = None;
        self.tell_change();
        let control = self.control_focus.take().map(|f| f.node);
        let other = self.script_focus.take();
        if let Some(node) = control.or(other) {
            self.focus_event(node, "blur", "focusout");
        }
    }

    fn focus_event(&mut self, node: NodeId, own: &str, bubbling: &str) {
        if self.focus_told {
            return;
        }
        self.script_event(node, own, Default::default());
        self.script_event(node, bubbling, Default::default());
    }

    /// `change`, once the user is done with a text: on Enter, or on leaving
    /// the field.
    fn tell_change(&mut self) {
        let Some(f) = self.control_focus.as_mut() else {
            return;
        };
        if f.kind.is_text_entry() && f.known != f.field.text {
            f.known = f.field.text.clone();
            let node = f.node;
            self.script_event(node, "change", Default::default());
        }
    }

    /// Give the keyboard to an element of any kind.
    pub(crate) fn focus_any(&mut self, node: NodeId) {
        let Some(page) = &self.page else { return };
        if forms::control_type(&page.styled.doc, node).is_some() {
            self.focus_control(node);
        } else if self.script_focus != Some(node) {
            self.blur_control();
            self.script_focus = Some(node);
            self.focus_event(node, "focus", "focusin");
            if self.by_keys {
                self.scroll_control_into_view(node);
            }
        }
    }

    /// A click without the mouse.
    pub(crate) fn click_node(&mut self, node: NodeId) {
        if !self.script_event(node, "click", Default::default()) && self.doc_ok() {
            self.activate_from_script(node);
        }
    }

    /// What was pressed gets the keyboard, or what it is in.
    pub(crate) fn focus_pressed(&mut self, node: Option<NodeId>) {
        let Some(page) = &self.page else { return };
        let doc = &page.styled.doc;
        let mut at = node;
        while let Some(n) = at {
            if forms::is_focusable(doc, n) {
                return self.focus_any(n);
            }
            at = doc.flat_parent(n);
        }
        self.blur_control();
    }

    /// `element.focus()`. The address bar and the find field keep the
    /// keyboard while the user types there.
    pub(crate) fn focus_from_script(&mut self, node: NodeId) {
        if self.focused_field().is_some() || self.focused_control() == Some(node) {
            return;
        }
        self.focus_any(node);
    }

    /// What is selected in the field with the keyboard, in UTF-16 units.
    pub(crate) fn field_selection(&self) -> (usize, usize) {
        let Some(f) = self.control_focus.as_ref() else {
            return (0, 0);
        };
        let units = |byte: usize| f.field.text[..byte].encode_utf16().count();
        let (a, b) = f
            .field
            .selection()
            .unwrap_or((f.field.cursor, f.field.cursor));
        (units(a), units(b))
    }

    /// `setSelectionRange`, for the field with the keyboard.
    pub(crate) fn select_in_field(&mut self, node: NodeId, start: usize, end: usize) {
        let Some(f) = self.control_focus.as_mut().filter(|f| f.node == node) else {
            return;
        };
        let byte = |units: usize| {
            let mut left = units;
            let mut at = f.field.text.char_indices();
            let found = at.find(|(_, c)| {
                let done = left == 0;
                left = left.saturating_sub(c.len_utf16());
                done
            });
            found.map_or(f.field.text.len(), |(i, _)| i)
        };
        let (a, b) = (byte(start), byte(end));
        f.field.set_cursor(a, false);
        if a != b {
            f.field.set_cursor(b, true);
        }
    }

    /// A script changed the page: the field being edited may be gone, or
    /// have another value.
    pub(crate) fn follow_field(&mut self) {
        let Some(page) = &self.page else { return };
        let doc = &page.styled.doc;
        let there = |n: NodeId| doc.contains(doc.root(), n);
        self.script_focus = self.script_focus.filter(|n| there(*n));
        let Some(f) = self.control_focus.as_mut() else {
            return;
        };
        if !there(f.node) {
            self.control_focus = None;
            self.dropdown = None;
        } else if f.kind.is_text_entry() {
            let value = forms::value(doc, f.node);
            if value != f.field.text {
                f.field.set_text(&value);
                f.field.end(false);
                f.field.focused = true;
                f.known = value;
            }
        }
    }

    pub(crate) fn scroll_control_into_view(&mut self, node: NodeId) {
        let known = self.control_boxes(node).map(|b| b.0);
        let bb = known.or_else(|| {
            let r = self.rendering()?;
            let laid = r.layout.find(node).map(|b| b.dims.border_box());
            laid.or_else(|| r.layout.inline_rects(node).first().copied())
        });
        let Some(bb) = bb else {
            return;
        };
        let h = self.view_rect().height;
        if bb.y < self.scroll_y {
            self.scroll_y = (bb.y - 20.0).max(0.0);
        } else if bb.bottom() > self.scroll_y + h {
            self.scroll_y = bb.bottom() + 20.0 - h;
        }
        let w = self.view_rect().width;
        if bb.x < self.scroll_x {
            self.scroll_x = (bb.x - 20.0).max(0.0);
        } else if bb.right() > self.scroll_x + w && bb.width < w {
            self.scroll_x = bb.right() + 20.0 - w;
        }
        self.clamp_scroll();
    }

    /// Write the edited text back into the document.
    fn commit_text(&mut self) {
        let Some(f) = &self.control_focus else { return };
        let (node, text) = (f.node, f.field.text.clone());
        let Some(page) = self.page.as_mut() else {
            return;
        };
        let doc = &mut page.styled.doc;
        let was_empty = forms::value(doc, node).is_empty();
        forms::set_value(doc, node, &text);
        // Only `:placeholder-shown` can change, and only at empty/non-empty.
        self.page_changed(was_empty != text.is_empty());
        self.script_event(node, "input", coggg_script::EventInit::default());
    }

    /// A press on the page landed on `node`. Returns true if a control or a
    /// label took it.
    pub(crate) fn click_on_control(&mut self, node: NodeId, doc_x: f32, doc_y: f32) -> bool {
        if !self.doc_ok() {
            return false;
        }
        let (target, via_label) = {
            let doc = &self.page.as_ref().unwrap().styled.doc;
            // The control itself, or a label around the press.
            let mut cur = Some(node);
            let mut found = None;
            while let Some(n) = cur {
                if forms::control_type(doc, n).is_some() {
                    found = Some((n, false));
                    break;
                }
                if doc.tag(n) == Some("label") {
                    found = forms::label_target(doc, n).map(|t| (t, true));
                    break;
                }
                if doc.tag(n) == Some("a") {
                    break;
                }
                cur = doc.parent(n);
            }
            match found {
                Some(f) => f,
                None => {
                    self.focus_pressed(Some(node));
                    return false;
                }
            }
        };
        let (kind, disabled) = {
            let doc = &self.page.as_ref().unwrap().styled.doc;
            (
                forms::control_type(doc, target).unwrap(),
                forms::is_disabled(doc, target),
            )
        };
        if disabled {
            return true;
        }
        // A button leaves alone what is marked.
        if !kind.is_button() {
            self.clear_page_selection();
        }
        let at = (!via_label).then_some((doc_x, doc_y));
        self.control_press = Some(ControlPress {
            node,
            target,
            via_label,
            at,
        });
        if !via_label {
            self.focus_control(target);
            // Fields, lists and sliders answer the press, all else the
            // click that it may become.
            if !clicks(kind) && forms::control_type(self.doc(), target) == Some(kind) {
                self.activate(target, kind, at);
            }
        }
        true
    }

    fn doc(&self) -> &coggg_engine::dom::Document {
        &self.page.as_ref().unwrap().styled.doc
    }

    /// The button was let go after a press on a control or its label.
    pub(crate) fn release_control(&mut self, press: ControlPress) {
        let init = self.mouse_init(self.mouse);
        let up = self.pointed_at();
        if let Some(up) = up {
            self.script_event(up, "mouseup", init.clone());
        }
        let ControlPress {
            node,
            target,
            via_label,
            at,
        } = press;
        if !self.doc_ok() {
            return;
        }
        // Let go somewhere else: no click.
        let doc = self.doc();
        let label = |n: NodeId| {
            let mut at = Some(n);
            while let Some(a) = at.filter(|a| doc.tag(*a) != Some("label")) {
                at = doc.parent(a);
            }
            at
        };
        let within = if via_label { label(node) } else { Some(target) };
        let inside = within.zip(up).is_some_and(|(w, up)| doc.contains(w, up));
        let kind = forms::control_type(doc, target);
        let (Some(kind), true) = (kind, inside && !forms::is_disabled(doc, target)) else {
            return;
        };
        if via_label {
            // The label first; the control's own click comes from it.
            if self.script_event(node, "click", init.clone()) || !self.doc_ok() {
                return;
            }
            self.focus_control(target);
        }
        if via_label || clicks(kind) {
            self.click_control(target, kind, at, init);
        } else {
            self.script_event(target, "click", init);
        }
    }

    /// A click on a control, or the key that does the same: scripts hear of
    /// it, and unless they cancel it the control does its work.
    fn click_control(
        &mut self,
        target: NodeId,
        kind: ControlType,
        at: Option<(f32, f32)>,
        init: coggg_script::EventInit,
    ) {
        let Some(page) = &self.page else { return };
        // The scripts told so far may have changed the page.
        let doc = &page.styled.doc;
        if forms::control_type(doc, target) != Some(kind) || forms::is_disabled(doc, target) {
            return;
        }
        if matches!(kind, ControlType::Checkbox | ControlType::Radio) {
            // A box changes first and changes back if a script cancels the
            // click, as in other browsers.
            let before = forms::is_checked(&self.page.as_ref().unwrap().styled.doc, target);
            self.activate(target, kind, at);
            if self.script_event(target, "click", init.clone()) {
                if let Some(p) = self.page.as_mut() {
                    forms::set_checked(&mut p.styled.doc, target, before);
                }
                self.page_changed(true);
            } else if self.page.is_some() {
                self.script_event(target, "input", init.clone());
                self.script_event(target, "change", init);
            }
        } else {
            if self.script_event(target, "click", init) || self.page.is_none() {
                return;
            }
            self.activate(target, kind, at);
        }
    }

    /// What a click (or Space) does to a control. `at` is the click point
    /// in document coordinates, when the click landed on the control.
    fn activate(&mut self, node: NodeId, kind: ControlType, at: Option<(f32, f32)>) {
        if kind.is_button() {
            let doc = &mut self.page.as_mut().unwrap().styled.doc;
            if kind == ControlType::Button || forms::form_owner(doc, node).is_none() {
                if let Some(changes) = doc.press_button(node) {
                    self.opened(&changes);
                    return;
                }
            }
        }
        match kind {
            ControlType::Checkbox => {
                let doc = &mut self.page.as_mut().unwrap().styled.doc;
                let on = !forms::is_checked(doc, node);
                forms::set_checked(doc, node, on);
                self.page_changed(true);
            }
            ControlType::Radio => {
                let doc = &mut self.page.as_mut().unwrap().styled.doc;
                forms::set_checked(doc, node, true);
                self.page_changed(true);
            }
            ControlType::Submit | ControlType::ImageButton => self.submit_from(node, Some(node)),
            ControlType::Reset => {
                let page = self.page.as_mut().unwrap();
                if let Some(form) = forms::form_owner(&page.styled.doc, node) {
                    page.form_defaults.reset(&mut page.styled.doc, form);
                    self.page_changed(true);
                }
            }
            ControlType::Select => {
                let rows = forms::select_rows(&self.page.as_ref().unwrap().styled.doc, node);
                if rows > 1 {
                    if let (Some((x, y)), Some((_, content))) = (at, self.control_boxes(node)) {
                        let lh = self
                            .rendering()
                            .and_then(|r| r.layout.images.get(&node))
                            .and_then(|i| i.control.as_ref().map(|c| c.line_height))
                            .unwrap_or(ROW_H);
                        if content.contains(x, y) {
                            let i = ((y - content.y) / lh) as usize;
                            self.choose(node, i);
                        }
                    }
                } else {
                    self.open_dropdown(node);
                }
            }
            ControlType::Range => {
                if let (Some((x, _)), Some((_, content))) = (at, self.control_boxes(node)) {
                    let frac =
                        ((x - content.x - 8.0) / (content.width - 16.0).max(1.0)).clamp(0.0, 1.0);
                    self.set_range(node, Some(frac), 0);
                }
            }
            ControlType::Text | ControlType::Password | ControlType::TextArea => {
                if let (Some((x, y)), Some((_, content))) = (at, self.control_boxes(node)) {
                    let idx = self.text_index_at(node, content, x, y);
                    if let Some(f) = self.control_focus.as_mut() {
                        f.field.set_cursor(idx, self.shift_held);
                    }
                }
            }
            ControlType::File => self.choose_files(node),
            ControlType::Color => {
                self.status_message = Some("CoGgg has no colour picker yet".into());
            }
            ControlType::Button | ControlType::Hidden => {}
        }
    }

    /// Byte index in the edited text nearest to a click.
    fn text_index_at(&mut self, node: NodeId, content: Rect, x: f32, y: f32) -> usize {
        let Some(f) = &self.control_focus else {
            return 0;
        };
        let text = f.field.text.clone();
        let kind = f.kind;
        let paint = self
            .rendering()
            .and_then(|r| r.layout.images.get(&node))
            .and_then(|i| i.control.clone());
        let Some(c) = paint else { return text.len() };
        let line = ((y - content.y) / c.line_height).max(0.0) as usize;
        let at = c.byte_at(&*self.fonts, content.width, line, x - content.x);
        if kind == ControlType::Password {
            let hidden = at / "•".len();
            return text.char_indices().nth(hidden).map_or(text.len(), |c| c.0);
        }
        at.min(text.len())
    }

    fn choose(&mut self, select: NodeId, index: usize) {
        let doc = &mut self.page.as_mut().unwrap().styled.doc;
        forms::choose_option(doc, select, index);
        self.page_changed(true);
        self.script_event(select, "input", coggg_script::EventInit::default());
        self.script_event(select, "change", coggg_script::EventInit::default());
    }

    fn set_range(&mut self, node: NodeId, frac: Option<f32>, steps: i32) {
        let doc = &mut self.page.as_mut().unwrap().styled.doc;
        let el = doc.element(node).unwrap();
        let num = |n: &str, d: f64| {
            el.attr(n)
                .and_then(|v| v.trim().parse::<f64>().ok())
                .unwrap_or(d)
        };
        let (min, max) = (num("min", 0.0), num("max", 100.0));
        let step = el
            .attr("step")
            .and_then(|v| v.trim().parse::<f64>().ok())
            .filter(|s| *s > 0.0)
            .unwrap_or(1.0);
        let cur: f64 = forms::value(doc, node).parse().unwrap_or(min);
        let raw = match frac {
            Some(f) => min + f as f64 * (max - min),
            None => cur + steps as f64 * step,
        };
        let snapped = (min + ((raw - min) / step).round() * step).clamp(min, max.max(min));
        let text = if snapped.fract() == 0.0 {
            format!("{}", snapped as i64)
        } else {
            format!("{snapped}")
        };
        doc.set_attr(node, "value", &text);
        self.page_changed(false);
    }

    fn open_dropdown(&mut self, select: NodeId) {
        let Some((bb, _)) = self.control_boxes(select) else {
            return;
        };
        let options = forms::select_options(&self.page.as_ref().unwrap().styled.doc, select);
        if options.is_empty() {
            return;
        }
        let hover = options.iter().position(|o| o.selected);
        self.dropdown = Some(Dropdown {
            select,
            options,
            anchor: bb,
            hover,
        });
    }

    /// The open drop-down's list rectangle in the page's own pixels (as
    /// `view_rect`), and the first option it shows.
    pub(crate) fn dropdown_rect(&self) -> Option<(Rect, usize)> {
        let d = self.dropdown.as_ref()?;
        let pr = self.view_rect();
        let rows = d.options.len().min(MAX_ROWS);
        let h = rows as f32 * ROW_H + 2.0;
        let x = pr.x + d.anchor.x - self.scroll_x;
        let below = pr.y + d.anchor.bottom() - self.scroll_y;
        let y = if below + h > pr.bottom() && below - d.anchor.height - h > pr.y {
            below - d.anchor.height - h
        } else {
            below
        };
        let w = d.anchor.width.max(120.0);
        let first = d
            .hover
            .unwrap_or(0)
            .saturating_sub(MAX_ROWS - 1)
            .min(d.options.len().saturating_sub(rows));
        Some((Rect::new(x, y, w, h), first))
    }

    /// A press while a drop-down is open. Returns true if it was used.
    pub(crate) fn dropdown_press(&mut self, x: f32, y: f32) -> bool {
        let Some((r, first)) = self.dropdown_rect() else {
            return false;
        };
        let d = self.dropdown.take().unwrap();
        if r.contains(x, y) {
            let i = first + ((y - r.y - 1.0) / ROW_H) as usize;
            if d.options.get(i).is_some_and(|o| !o.disabled) {
                self.choose(d.select, i);
            } else {
                self.dropdown = Some(d);
            }
            return true;
        }
        // A press elsewhere on the page only closes the list.
        self.view_rect().contains(x, y)
    }

    pub(crate) fn dropdown_hover(&mut self, x: f32, y: f32) {
        let Some((r, first)) = self.dropdown_rect() else {
            return;
        };
        if r.contains(x, y) {
            let i = first + ((y - r.y - 1.0) / ROW_H) as usize;
            if let Some(d) = self.dropdown.as_mut() {
                if i < d.options.len() {
                    d.hover = Some(i);
                }
            }
        }
    }

    /// A right click on a text field gives it the keyboard; says whether it
    /// is a password. `None` when `node` isn't a text field.
    pub(crate) fn focus_text_control_at(&mut self, node: NodeId) -> Option<bool> {
        let kind = forms::control_type(&self.page.as_ref()?.styled.doc, node)?;
        if !kind.is_text_entry() {
            return None;
        }
        if self.focused_control() != Some(node) {
            self.focus_control(node);
        }
        Some(kind == ControlType::Password)
    }

    /// Move focus to the next (or previous) control, as Tab does.
    pub(crate) fn tab_focus(&mut self, backward: bool) {
        let Some(page) = &self.page else { return };
        let doc = &page.styled.doc;
        let seen = |n: &NodeId| {
            let mut at = Some(*n);
            let mut top = true;
            while let Some(e) = at {
                let Some(s) = page.styled.styles.get(e) else {
                    return false;
                };
                if s.display == coggg_engine::style::Display::None || (top && s.invisible) {
                    return false;
                }
                top = false;
                at = doc.flat_parent(e);
            }
            true
        };
        let mut list = forms::tab_stops(doc);
        list.retain(seen);
        if list.is_empty() {
            return;
        }
        let pos = self
            .focused_control()
            .or(self.script_focus)
            .and_then(|f| list.iter().position(|&n| n == f));
        let next = match (pos, backward) {
            (None, false) => 0,
            (None, true) => list.len() - 1,
            (Some(i), false) => (i + 1) % list.len(),
            (Some(i), true) => (i + list.len() - 1) % list.len(),
        };
        self.focus_any(list[next]);
        if let Some(f) = self.control_focus.as_mut() {
            if f.kind.is_text_entry() {
                f.field.select_all();
            }
        }
    }

    /// A key while a control has focus (or Tab with nothing focused).
    /// Returns true if the key was used.
    pub(crate) fn control_key(&mut self, key: &Key, mods: Mods) -> bool {
        if *key == Key::Tab && !mods.ctrl && !mods.meta {
            self.tab_focus(mods.shift);
            return true;
        }
        // An open drop-down takes the arrows, Enter and Escape.
        if self.dropdown.is_some() {
            let d = self.dropdown.as_mut().unwrap();
            let n = d.options.len();
            match key {
                Key::Up => {
                    d.hover = Some(d.hover.map_or(0, |h| h.saturating_sub(1)));
                    return true;
                }
                Key::Down => {
                    d.hover = Some(d.hover.map_or(0, |h| (h + 1).min(n - 1)));
                    return true;
                }
                Key::Enter | Key::Space => {
                    let (s, h) = (d.select, d.hover);
                    self.dropdown = None;
                    if let Some(h) = h {
                        self.choose(s, h);
                    }
                    return true;
                }
                Key::Escape => {
                    self.dropdown = None;
                    return true;
                }
                _ => {}
            }
        }
        let Some(f) = &self.control_focus else {
            let Some(node) = self.script_focus else {
                return false;
            };
            // Enter goes where a link leads, and opens what a summary has.
            let doc = self.page.as_ref().map(|p| &p.styled.doc);
            let tag = doc.and_then(|d| d.tag(node)).unwrap_or("");
            let works = match key {
                Key::Enter => matches!(tag, "a" | "area" | "summary"),
                Key::Space => tag == "summary",
                _ => false,
            };
            if works && !mods.primary() {
                self.click_node(node);
            }
            return works;
        };
        let (node, kind) = (f.node, f.kind);
        if kind.is_text_entry() {
            let shortcut = match key {
                Key::Char(c) if mods.primary() => c.to_ascii_lowercase(),
                _ => String::new(),
            };
            let does = match shortcut.as_str() {
                "c" => "copy",
                "x" => "cut",
                "v" => "paste",
                _ => "",
            };
            if kind == ControlType::Password && matches!(does, "copy" | "cut") {
                // Never copy a password out of its field.
                return true;
            }
            if !does.is_empty() {
                let text = match does {
                    "paste" => self.clipboard.get_text().unwrap_or_default(),
                    _ => String::new(),
                };
                let html = (does == "paste").then(|| self.clipboard.get_html());
                let html = html.flatten().unwrap_or_default();
                if self.script_clip_with(does, &text, &html) {
                    return true;
                }
                // Its script may have taken the keyboard elsewhere.
                let Some(f) = self.control_focus.as_mut().filter(|f| f.node == node) else {
                    return true;
                };
                if does == "paste" {
                    if kind == ControlType::TextArea {
                        f.field.insert_multiline(&text);
                    } else {
                        f.field.paste(&text);
                    }
                    self.commit_text();
                    return true;
                }
            }
            let clip = &mut self.clipboard;
            let f = self.control_focus.as_mut().unwrap();
            if kind == ControlType::TextArea && *key == Key::Enter {
                f.field.insert_multiline("\n");
                self.commit_text();
                return true;
            }
            if *key == Key::Tab {
                return false;
            }
            match edit_field(&mut f.field, clip, key, mods) {
                Edit::Changed => self.commit_text(),
                Edit::Enter => {
                    self.tell_change();
                    self.implicit_submit(node)
                }
                Edit::Escape => self.blur_control(),
                Edit::Moved => {}
                Edit::Ignored => return false,
            }
            return true;
        }
        if mods.primary() {
            return false;
        }
        match (kind, key) {
            (ControlType::Checkbox | ControlType::Radio, Key::Space) => {
                self.click_control(node, kind, None, Default::default())
            }
            (ControlType::Radio, Key::Up | Key::Left | Key::Down | Key::Right) => {
                let group = forms::radio_group(&self.page.as_ref().unwrap().styled.doc, node);
                if let Some(i) = group.iter().position(|&n| n == node) {
                    let next = if matches!(key, Key::Up | Key::Left) {
                        (i + group.len() - 1) % group.len()
                    } else {
                        (i + 1) % group.len()
                    };
                    self.focus_control(group[next]);
                    self.click_control(group[next], kind, None, Default::default());
                }
            }
            (
                ControlType::Submit
                | ControlType::Reset
                | ControlType::ImageButton
                | ControlType::Button,
                Key::Space | Key::Enter,
            ) => self.click_control(node, kind, None, Default::default()),
            (ControlType::Select, Key::Space | Key::Enter) => self.open_dropdown(node),
            (ControlType::Select, Key::Up | Key::Down) => {
                let opts = forms::select_options(&self.page.as_ref().unwrap().styled.doc, node);
                let cur = opts.iter().position(|o| o.selected).unwrap_or(0);
                let mut i = cur;
                loop {
                    let next = if *key == Key::Up {
                        i.checked_sub(1)
                    } else {
                        (i + 1 < opts.len()).then_some(i + 1)
                    };
                    match next {
                        Some(n) if opts[n].disabled => i = n,
                        Some(n) => {
                            self.choose(node, n);
                            break;
                        }
                        None => break,
                    }
                }
            }
            (ControlType::Range, Key::Left | Key::Down) => self.set_range(node, None, -1),
            (ControlType::Range, Key::Right | Key::Up) => self.set_range(node, None, 1),
            (_, Key::Enter) => self.implicit_submit(node),
            (_, Key::Escape) => self.blur_control(),
            _ => return false,
        }
        true
    }

    /// Enter in a field submits its form (HTML "implicit submission"): with
    /// the form's first submit button, or without one when the form has a
    /// single text field.
    fn implicit_submit(&mut self, node: NodeId) {
        let Some(page) = &self.page else { return };
        let doc = &page.styled.doc;
        let Some(form) = forms::form_owner(doc, node) else {
            return;
        };
        let controls = forms::form_controls(doc, form);
        let default_button = controls.iter().copied().find(|&c| {
            matches!(
                forms::control_type(doc, c),
                Some(ControlType::Submit | ControlType::ImageButton)
            )
        });
        match default_button {
            Some(b) if forms::is_disabled(doc, b) => {}
            Some(b) => self.submit_from(node, Some(b)),
            None => {
                let fields = controls
                    .iter()
                    .filter(|&&c| {
                        forms::control_type(doc, c) == Some(ControlType::Text)
                            || forms::control_type(doc, c) == Some(ControlType::Password)
                    })
                    .count();
                if fields <= 1 {
                    self.submit_from(node, None);
                }
            }
        }
    }

    /// Submit the form that `from` belongs to.
    /// `form.submit()` from a script: no `submit` event, no validation.
    pub(crate) fn submit_from_script(&mut self, form: NodeId) {
        self.send_form(form, None);
    }

    /// The form of a submit button that a script clicked, once the page has
    /// had its `submit` event: sent with the button's name and value.
    pub(crate) fn send_from_button(&mut self, button: NodeId) {
        let Some(page) = &self.page else { return };
        let Some(form) = forms::form_owner(&page.styled.doc, button) else {
            return;
        };
        self.send_form(form, Some(button));
    }

    /// What clicking `node` does, as `element.click()` from a script.
    pub(crate) fn activate_control(&mut self, node: NodeId, kind: ControlType) {
        self.activate(node, kind, None);
    }

    fn submit_from(&mut self, from: NodeId, submitter: Option<NodeId>) {
        let form = {
            let Some(page) = &self.page else { return };
            let doc = &page.styled.doc;
            if doc.tag(from) == Some("form") {
                from
            } else {
                let Some(form) = forms::form_owner(doc, from) else {
                    return;
                };
                form
            }
        };
        if self.has_wrong_fields(form, submitter) {
            return;
        }
        // The page's scripts may handle the submission themselves.
        let init = coggg_script::EventInit {
            key: submitter.map_or(String::new(), |s| s.0.to_string()),
            ..Default::default()
        };
        if self.script_event(form, "submit", init) {
            return;
        }
        self.send_form(form, submitter);
    }

    /// Fields must have values their attributes allow, unless the form or
    /// the button says not to check. Scripts hear of each that hasn't; the
    /// first one gets the keyboard and says what is wrong.
    fn has_wrong_fields(&mut self, form: NodeId, submitter: Option<NodeId>) -> bool {
        let Some(page) = &self.page else { return true };
        let doc = &page.styled.doc;
        let has = |n: NodeId, a: &str| doc.element(n).is_some_and(|e| e.attr(a).is_some());
        if has(form, "novalidate") || submitter.is_some_and(|s| has(s, "formnovalidate")) {
            return false;
        }
        let wrong: Vec<(NodeId, String)> = forms::form_controls(doc, form)
            .into_iter()
            .filter(|&c| validity::applies(doc, c))
            .map(|c| (c, validity::check(doc, c)))
            .filter(|(_, v)| !v.ok())
            .map(|(c, v)| (c, validity::message(doc, c, v)))
            .collect();
        let any = !wrong.is_empty();
        let mut told = false;
        for (c, message) in wrong {
            let kept = self.script_event(c, "invalid", coggg_script::EventInit::default());
            if !kept && !told && self.page.is_some() {
                told = true;
                self.focus_control(c);
                self.status_message = Some(message);
            }
        }
        any
    }

    fn send_form(&mut self, form: NodeId, submitter: Option<NodeId>) {
        if self.within.as_ref().is_some_and(|w| !w.may.forms) {
            self.status_message = Some("The frame isn't allowed to send forms".into());
            return;
        }
        let Some(page) = &self.page else { return };
        let doc = &page.styled.doc;
        let sub = forms::submission(doc, form, submitter);
        let base = page.base_url();
        let action = if sub.action.trim().is_empty() {
            Ok(page.url.clone())
        } else {
            base.join(sub.action.trim())
        };
        let mut url = match action {
            Ok(u) => u,
            Err(_) => {
                self.status_message = Some(format!(
                    "The form's address \"{}\" is not valid",
                    sub.action
                ));
                return;
            }
        };
        url.set_fragment(None);
        if url.scheme() == "javascript" {
            self.status_message =
                Some("This form's address is a script, which CoGgg doesn't run".into());
            return;
        }
        if let Err(e) = coggg_browser::net::check_reach(&page.url, &url) {
            self.status_message = Some(e.to_string());
            return;
        }
        let policy = coggg_browser::csp::Kind::FormAction;
        let csp = page.csp.as_ref();
        if csp.is_some_and(|c| !c.allows(policy, &url, false, &Default::default())) {
            self.status_message =
                Some("The site's security policy doesn't let this form be sent there".into());
            return;
        }
        let encoding = page.encoding;
        match sub.method {
            Method::Get => {
                let query = coggg_browser::submit::query(&sub, encoding);
                url.set_query(Some(&query).filter(|q| !q.is_empty()).map(String::as_str));
                self.go_from(form, url, None, &sub.target);
            }
            Method::Post => {
                let post = coggg_browser::submit::body(&sub, encoding);
                self.go_from(form, url, Some(post), &sub.target);
            }
        }
    }

    /// Focus ring, caret and selection of the focused control, and the open
    /// drop-down. Drawn over the page (`ox`, `oy`: document → window).
    pub(crate) fn draw_form_overlay(
        &self,
        canvas: &mut Canvas,
        r: &Rendering,
        ox: f32,
        oy: f32,
        pr: Rect,
    ) {
        if let Some(f) = &self.control_focus {
            let bb = match r.layout.find(f.node) {
                Some(b) => Some(b.dims.border_box()),
                None => r.layout.inline_rects(f.node).first().copied(),
            };
            if let Some(bb) = bb {
                let ring = Rect::new(
                    bb.x + ox - 2.0,
                    bb.y + oy - 2.0,
                    bb.width + 4.0,
                    bb.height + 4.0,
                );
                canvas.fill_rounded_ring(ring, [4.0; 4], [2.0; 4], rgba(0x2563eb, 200), &[], pr);
                if f.kind.is_text_entry() {
                    self.draw_caret(canvas, r, f, bb, ox, oy, pr);
                }
            }
        }
        if let (Some(d), Some((rect, first))) = (&self.dropdown, self.dropdown_rect()) {
            canvas.fill_rect(
                Rect::new(rect.x + 2.0, rect.y + 3.0, rect.width, rect.height),
                rgba(0x0f172a, 40),
                canvas_all(),
            );
            canvas.fill_rect(rect, rgb(0xffffff), canvas_all());
            canvas.stroke_rect(rect, rgb(0x94a3b8), 1.0, canvas_all());
            let font = r
                .layout
                .images
                .get(&d.select)
                .and_then(|i| i.control.as_ref().map(|c| c.font))
                .unwrap_or(coggg_engine::FontSpec {
                    size: 13.333,
                    bold: false,
                    mono: false,
                    italic: false,
                    serif: false,
                    ..coggg_engine::FontSpec::PLAIN
                });
            let rows = d.options.len().min(MAX_ROWS);
            for (k, o) in d.options.iter().enumerate().skip(first).take(rows) {
                let row = Rect::new(
                    rect.x + 1.0,
                    rect.y + 1.0 + (k - first) as f32 * ROW_H,
                    rect.width - 2.0,
                    ROW_H,
                );
                let hovered = d.hover == Some(k);
                if hovered {
                    canvas.fill_rect(row, rgb(0x2563eb), rect);
                }
                let color = if o.disabled {
                    rgb(0xa0a0a0)
                } else if hovered {
                    rgb(0xffffff)
                } else {
                    rgb(0x111827)
                };
                let indent = if o.group.is_some() { 18.0 } else { 8.0 };
                let label = if o.selected {
                    format!("✓ {}", o.label)
                } else {
                    o.label.clone()
                };
                let x = if o.selected {
                    row.x + indent - 2.0
                } else {
                    row.x + indent + 12.0
                };
                canvas.draw_text(&self.fonts, &label, x, row.y + 15.0, font, color, row);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_caret(
        &self,
        canvas: &mut Canvas,
        r: &Rendering,
        f: &ControlFocus,
        bb: Rect,
        ox: f32,
        oy: f32,
        pr: Rect,
    ) {
        let Some(c) = r
            .layout
            .images
            .get(&f.node)
            .and_then(|i| i.control.as_ref())
        else {
            return;
        };
        let Some(st) = r.styles.get(f.node) else {
            return;
        };
        let bw = st.used_border();
        let pad: [f32; 4] =
            std::array::from_fn(|i| st.padding[i].resolve_size(bb.width).unwrap_or(0.0));
        let content = Rect::new(
            bb.x + bw[3] + pad[3] + ox,
            bb.y + bw[0] + pad[0] + oy,
            (bb.width - bw[1] - bw[3] - pad[1] - pad[3]).max(0.0),
            (bb.height - bw[0] - bw[2] - pad[0] - pad[2]).max(0.0),
        );
        let clip = match content.intersection(&pr) {
            Some(c) => Rect::new(c.x - 1.0, c.y, c.width + 2.0, c.height),
            None => return,
        };
        let text = &f.field.text;
        // A byte of the text as it is shown.
        let shown = |byte: usize| match f.kind {
            ControlType::Password => text[..byte].chars().count() * "•".len(),
            _ => byte,
        };
        let top = |line: usize| match f.kind {
            ControlType::TextArea => content.y + line as f32 * c.line_height,
            _ => content.y + ((content.height - c.line_height) / 2.0).max(0.0),
        };
        if let Some((a, b)) = f.field.selection() {
            for (line, from, to) in c.marks(&*self.fonts, content.width, shown(a), shown(b)) {
                let mark = Rect::new(content.x + from, top(line), to - from, c.line_height);
                canvas.fill_rect(mark, rgba(0x2563eb, 70), clip);
            }
        }
        let cursor = shown(f.field.cursor.min(text.len()));
        let (x, line) = c.caret(&*self.fonts, content.width, cursor);
        let (x, top) = (content.x + x, top(line));
        canvas.fill_rect(
            Rect::new(x, top + 1.0, 1.5, c.line_height - 2.0),
            rgb(0x111827),
            clip,
        );
    }
}

fn canvas_all() -> Rect {
    Rect::new(0.0, 0.0, 1.0e6, 1.0e6)
}
