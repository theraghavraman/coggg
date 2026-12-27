//! HTML forms: what kind of control an element is, its current value, the
//! form it belongs to, and what submitting that form sends.
//!
//! Live state is kept in the document itself: a typed value is the
//! `value` attribute of an `<input>` (or the text of a `<textarea>`), a
//! ticked box has `checked`, a chosen option has `selected`. That way
//! selectors such as `:checked` and `:placeholder-shown`, layout and the
//! inspector all see what the user did. The page's original state is kept
//! in [`FormDefaults`] so a reset button can restore it.

use crate::dom::{Document, NodeId};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlType {
    /// Single-line text: text, search, email, url, tel, number and the
    /// date and time types (typed as text).
    Text,
    Password,
    Checkbox,
    Radio,
    /// `<input type=submit>` or `<button>` (whose default type is submit).
    Submit,
    Reset,
    /// A button that does nothing without scripts.
    Button,
    /// `<input type=image>`: a submit button drawn as its `alt` text.
    ImageButton,
    File,
    Hidden,
    Range,
    Color,
    TextArea,
    Select,
}

impl ControlType {
    /// Typed into with the keyboard.
    pub fn is_text_entry(self) -> bool {
        matches!(
            self,
            ControlType::Text | ControlType::Password | ControlType::TextArea
        )
    }

    pub fn is_button(self) -> bool {
        matches!(
            self,
            ControlType::Submit
                | ControlType::Reset
                | ControlType::Button
                | ControlType::ImageButton
        )
    }
}

/// The control type of `node`, if it is a form control.
pub fn control_type(doc: &Document, node: NodeId) -> Option<ControlType> {
    let el = doc.element(node)?;
    let ty = || el.attr("type").unwrap_or("").trim().to_ascii_lowercase();
    Some(match el.tag.as_str() {
        "input" => match ty().as_str() {
            "password" => ControlType::Password,
            "checkbox" => ControlType::Checkbox,
            "radio" => ControlType::Radio,
            "submit" => ControlType::Submit,
            "reset" => ControlType::Reset,
            "button" => ControlType::Button,
            "image" => ControlType::ImageButton,
            "file" => ControlType::File,
            "hidden" => ControlType::Hidden,
            "range" => ControlType::Range,
            "color" => ControlType::Color,
            _ => ControlType::Text,
        },
        "button" => match ty().as_str() {
            "reset" => ControlType::Reset,
            "button" => ControlType::Button,
            _ => ControlType::Submit,
        },
        "textarea" => ControlType::TextArea,
        "select" => ControlType::Select,
        _ => return None,
    })
}

/// Drawn by CoGgg itself rather than from child boxes: everything but a
/// hidden input and `<button>`, whose contents are laid out like any
/// element's.
pub fn is_rendered_control(doc: &Document, node: NodeId) -> bool {
    doc.tag(node) != Some("button")
        && control_type(doc, node).is_some_and(|t| t != ControlType::Hidden)
}

/// Whether the browser draws what is in the box: not in one to tick whose
/// style says that the page does.
pub fn draws_itself(doc: &Document, styles: &crate::style::Styles, node: NodeId) -> bool {
    if !is_rendered_control(doc, node) {
        return false;
    }
    let ticks = matches!(
        control_type(doc, node),
        Some(ControlType::Checkbox | ControlType::Radio)
    );
    !ticks || styles.get(node).is_none_or(|s| s.looks_native())
}

/// Disabled by its own attribute or by a disabled `<fieldset>` around it.
pub fn is_disabled(doc: &Document, node: NodeId) -> bool {
    let Some(el) = doc.element(node) else {
        return false;
    };
    if el.attr("disabled").is_some() {
        return true;
    }
    let mut cur = doc.parent_element(node);
    while let Some(p) = cur {
        if doc.tag(p) == Some("fieldset")
            && doc.element(p).and_then(|e| e.attr("disabled")).is_some()
        {
            return true;
        }
        cur = doc.parent_element(p);
    }
    false
}

pub fn is_readonly(doc: &Document, node: NodeId) -> bool {
    doc.element(node)
        .is_some_and(|e| e.attr("readonly").is_some())
}

/// The `<form>` a control belongs to: the one its `form` attribute names,
/// else the nearest enclosing one.
pub fn form_owner(doc: &Document, node: NodeId) -> Option<NodeId> {
    if let Some(id) = doc.element(node).and_then(|e| e.attr("form")) {
        return doc
            .get_element_by_id(id)
            .filter(|&f| doc.tag(f) == Some("form"));
    }
    let mut cur = doc.parent_element(node);
    while let Some(p) = cur {
        if doc.tag(p) == Some("form") {
            return Some(p);
        }
        cur = doc.parent_element(p);
    }
    None
}

/// Every control in the document, in tree order.
pub fn all_controls(doc: &Document) -> Vec<NodeId> {
    doc.flat_descendants(doc.root())
        .into_iter()
        .filter(|&n| control_type(doc, n).is_some())
        .collect()
}

/// The controls of `form`, in tree order.
pub fn form_controls(doc: &Document, form: NodeId) -> Vec<NodeId> {
    doc.descendants(doc.tree_root(form))
        .into_iter()
        .filter(|&n| control_type(doc, n).is_some())
        .filter(|&c| form_owner(doc, c) == Some(form))
        .collect()
}

/// What `tabindex` says, if it is a number.
pub fn tab_index(doc: &Document, node: NodeId) -> Option<i32> {
    let t = doc.element(node)?.attr("tabindex")?;
    t.trim().parse().ok()
}

/// Whether an element can have the keyboard.
pub fn is_focusable(doc: &Document, node: NodeId) -> bool {
    let Some(e) = doc.element(node) else {
        return false;
    };
    if let Some(kind) = control_type(doc, node) {
        return kind != ControlType::Hidden && !is_disabled(doc, node);
    }
    if tab_index(doc, node).is_some() {
        return true;
    }
    let edits = e.attr("contenteditable");
    match e.tag.as_str() {
        "a" | "area" => e.attr("href").is_some(),
        "summary" => doc
            .parent(node)
            .is_some_and(|p| doc.first_summary(p) == Some(node)),
        "audio" | "video" => e.attr("controls").is_some(),
        _ => {
            let on = |v: &str| {
                v.is_empty()
                    || v.eq_ignore_ascii_case("true")
                    || v.eq_ignore_ascii_case("plaintext-only")
            };
            edits.is_some_and(on)
        }
    }
}

/// Where Tab stops, in order: what has a `tabindex` above 0 comes first,
/// within the page and within each shadow tree and slot.
pub fn tab_stops(doc: &Document) -> Vec<NodeId> {
    /// What is in one tree or slot, without what is in others within it.
    fn collect(doc: &Document, top: &[NodeId], out: &mut Vec<NodeId>) {
        let mut list: Vec<(i32, NodeId)> = Vec::new();
        let mut stack: Vec<NodeId> = top.iter().rev().copied().collect();
        while let Some(n) = stack.pop() {
            let host = doc.shadow_root(n).is_some();
            let slot = doc.tag(n) == Some("slot") && doc.scope_of(n).is_some();
            let index = tab_index(doc, n);
            if (host || slot || is_focusable(doc, n)) && index.is_none_or(|i| i >= 0) {
                list.push((index.unwrap_or(0), n));
            }
            if !host && !slot {
                stack.extend(doc.node(n).children.iter().rev());
            }
        }
        list.sort_by_key(|(i, _)| if *i > 0 { *i } else { i32::MAX });
        for (_, n) in list {
            let shadow = doc.shadows.of.get(&n);
            let inner = shadow.is_some_and(|s| s.delegates_focus);
            if is_focusable(doc, n) && !inner {
                out.push(n);
            }
            if let Some(r) = shadow.and_then(|s| s.root) {
                collect(doc, &doc.node(r).children, out);
            } else if doc.tag(n) == Some("slot") {
                collect(doc, &doc.flat_children(n), out);
            }
        }
    }
    let mut out = Vec::new();
    collect(doc, &[doc.root()], &mut out);
    out
}

/// Controls Tab moves between, in tree order.
pub fn focusable_controls(doc: &Document) -> Vec<NodeId> {
    all_controls(doc)
        .into_iter()
        .filter(|&c| {
            control_type(doc, c) != Some(ControlType::Hidden)
                && !is_disabled(doc, c)
                && doc
                    .element(c)
                    .and_then(|e| e.attr("tabindex"))
                    .and_then(|t| t.trim().parse::<i32>().ok())
                    .is_none_or(|t| t >= 0)
        })
        .collect()
}

/// One `<option>` of a `<select>`.
#[derive(Clone, Debug, PartialEq)]
pub struct SelectOption {
    pub node: NodeId,
    pub label: String,
    pub value: String,
    pub selected: bool,
    pub disabled: bool,
    /// Label of the `<optgroup>` it is in.
    pub group: Option<String>,
}

fn collapse(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The options of a `<select>`, in order. When none has `selected`, the
/// first enabled one counts as selected (for a single-choice list).
pub fn select_options(doc: &Document, select: NodeId) -> Vec<SelectOption> {
    let mut out = Vec::new();
    for n in doc.descendants(select) {
        if doc.tag(n) != Some("option") {
            continue;
        }
        let el = doc.element(n).unwrap();
        let text = collapse(&doc.text_content(n));
        let label = el
            .attr("label")
            .map(str::to_string)
            .filter(|l| !l.is_empty())
            .unwrap_or_else(|| text.clone());
        let value = el.attr("value").map(str::to_string).unwrap_or(text);
        let group_el = doc
            .parent_element(n)
            .filter(|&p| doc.tag(p) == Some("optgroup"));
        let group = group_el.and_then(|g| {
            doc.element(g)
                .and_then(|e| e.attr("label"))
                .map(str::to_string)
        });
        let disabled = el.attr("disabled").is_some()
            || group_el
                .is_some_and(|g| doc.element(g).is_some_and(|e| e.attr("disabled").is_some()));
        out.push(SelectOption {
            node: n,
            label,
            value,
            selected: doc.is_on(n, "selected"),
            disabled,
            group,
        });
    }
    let multiple = is_multiple(doc, select);
    if !multiple {
        // Only the last `selected` counts in a single-choice list.
        if let Some(last) = out.iter().rposition(|o| o.selected) {
            for (i, o) in out.iter_mut().enumerate() {
                o.selected = i == last;
            }
        } else if let Some(first) = out.iter_mut().find(|o| !o.disabled) {
            first.selected = true;
        }
    }
    out
}

pub fn is_multiple(doc: &Document, select: NodeId) -> bool {
    doc.element(select)
        .is_some_and(|e| e.attr("multiple").is_some())
}

/// Rows a `<select>` shows: 1 for a drop-down, `size` (default 4 with
/// `multiple`) for a list box.
pub fn select_rows(doc: &Document, select: NodeId) -> usize {
    let size = doc
        .element(select)
        .and_then(|e| e.attr("size"))
        .and_then(|s| s.trim().parse::<usize>().ok())
        .filter(|&s| s > 0);
    match size {
        Some(s) => s,
        None if is_multiple(doc, select) => 4,
        None => 1,
    }
}

/// Choose option `index` of a `<select>` (single choice: the others are
/// cleared; multiple: toggled).
pub fn choose_option(doc: &mut Document, select: NodeId, index: usize) {
    let opts = select_options(doc, select);
    let Some(o) = opts.get(index) else { return };
    if o.disabled {
        return;
    }
    if is_multiple(doc, select) {
        if o.selected {
            doc.switch(o.node, "selected", false);
        } else {
            doc.switch(o.node, "selected", true);
        }
        return;
    }
    for (i, opt) in opts.iter().enumerate() {
        if i == index {
            doc.switch(opt.node, "selected", true);
        } else {
            doc.switch(opt.node, "selected", false);
        }
    }
}

/// The value a control shows or submits now.
pub fn value(doc: &Document, node: NodeId) -> String {
    match control_type(doc, node) {
        Some(ControlType::TextArea) => {
            let t = doc.text_content(node);
            // The parser drops one newline right after `<textarea>`.
            t.strip_prefix('\n').map(str::to_string).unwrap_or(t)
        }
        Some(ControlType::Select) => select_options(doc, node)
            .into_iter()
            .find(|o| o.selected)
            .map(|o| o.value)
            .unwrap_or_default(),
        Some(ControlType::Checkbox | ControlType::Radio) => doc
            .element(node)
            .and_then(|e| e.attr("value"))
            .unwrap_or("on")
            .to_string(),
        Some(ControlType::Color) => doc
            .element(node)
            .and_then(|e| e.attr("value"))
            .filter(|v| v.len() == 7 && v.starts_with('#'))
            .unwrap_or("#000000")
            .to_ascii_lowercase(),
        Some(ControlType::Range) => {
            let el = doc.element(node).unwrap();
            let num = |n: &str, d: f64| {
                el.attr(n)
                    .and_then(|v| v.trim().parse::<f64>().ok())
                    .unwrap_or(d)
            };
            let (min, max) = (num("min", 0.0), num("max", 100.0));
            let v = num("value", min + (max - min) / 2.0).clamp(min, max.max(min));
            if v.fract() == 0.0 {
                format!("{}", v as i64)
            } else {
                format!("{v}")
            }
        }
        Some(_) => doc
            .element(node)
            .and_then(|e| e.attr("value"))
            .unwrap_or("")
            .to_string(),
        None => String::new(),
    }
}

/// Set a text control's value (typing, or a reset).
pub fn set_value(doc: &mut Document, node: NodeId, value: &str) {
    match control_type(doc, node) {
        Some(ControlType::TextArea) => doc.set_text_children(node, value),
        Some(_) => doc.set_attr(node, "value", value),
        None => {}
    }
}

pub fn is_checked(doc: &Document, node: NodeId) -> bool {
    doc.is_on(node, "checked")
}

/// Tick or untick a checkbox or radio button. Ticking a radio button
/// unticks the others in its group (same name, same form).
pub fn set_checked(doc: &mut Document, node: NodeId, on: bool) {
    if !on {
        doc.switch(node, "checked", false);
        return;
    }
    if control_type(doc, node) == Some(ControlType::Radio) {
        for other in radio_group(doc, node) {
            if other != node {
                doc.switch(other, "checked", false);
            }
        }
    }
    doc.switch(node, "checked", true);
}

/// The radio buttons in `node`'s group, including itself.
pub fn radio_group(doc: &Document, node: NodeId) -> Vec<NodeId> {
    let name = doc
        .element(node)
        .and_then(|e| e.attr("name"))
        .unwrap_or("")
        .to_string();
    if name.is_empty() {
        return vec![node];
    }
    let form = form_owner(doc, node);
    doc.descendants(doc.tree_root(node))
        .into_iter()
        .filter(|&c| {
            control_type(doc, c) == Some(ControlType::Radio)
                && form_owner(doc, c) == form
                && doc.element(c).and_then(|e| e.attr("name")) == Some(name.as_str())
        })
        .collect()
}

/// What a label is for: the control its `for` names, else the first
/// control inside it.
pub fn label_target(doc: &Document, label: NodeId) -> Option<NodeId> {
    if let Some(id) = doc.element(label).and_then(|e| e.attr("for")) {
        return doc
            .get_in_tree(label, id)
            .filter(|&c| control_type(doc, c).is_some());
    }
    doc.descendants(label)
        .into_iter()
        .find(|&c| c != label && control_type(doc, c).is_some_and(|t| t != ControlType::Hidden))
}

/// The label a button shows.
pub fn button_label(doc: &Document, node: NodeId) -> String {
    let el = match doc.element(node) {
        Some(e) => e,
        None => return String::new(),
    };
    if el.tag == "button" {
        return collapse(&doc.text_content(node));
    }
    if let Some(v) = el.attr("value") {
        return v.to_string();
    }
    match control_type(doc, node) {
        Some(ControlType::Submit) => "Submit".into(),
        Some(ControlType::Reset) => "Reset".into(),
        Some(ControlType::ImageButton) => el.attr("alt").unwrap_or("Submit").to_string(),
        _ => String::new(),
    }
}

/// The shown name of a file input with nothing chosen.
pub const NO_FILE: &str = "No file chosen";

/// A file the user chose for a file input (3.8). The page knows it by its
/// number: the window keeps where it is and reads it for the page.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct PickedFile {
    pub token: u64,
    pub name: String,
    pub size: u64,
    /// Its type, from its name (`image/png`), or empty.
    pub mime: String,
    /// When it was last changed, in milliseconds since 1970.
    pub modified: i64,
    /// Of a file in a chosen folder: its path from there (`webkitdirectory`).
    pub relative: String,
}

/// What a file input shows beside its button.
pub fn file_label(doc: &Document, node: NodeId) -> String {
    match doc.picked.get(&node).map(Vec::as_slice) {
        None | Some([]) => NO_FILE.into(),
        Some([one]) => one.name.clone(),
        Some(many) => format!("{} files", many.len()),
    }
}

/// The button's word: one file or several.
pub fn file_button(doc: &Document, node: NodeId) -> &'static str {
    let several = doc
        .element(node)
        .is_some_and(|e| e.attr("multiple").is_some() || e.attr("webkitdirectory").is_some());
    if several {
        "Choose Files"
    } else {
        "Choose File"
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    Get,
    Post,
}

/// What submitting a form sends.
#[derive(Clone, Debug, PartialEq)]
pub struct Submission {
    pub method: Method,
    /// `action` as written (empty: the page's own address).
    pub action: String,
    /// The form data set: (name, value) pairs in tree order.
    pub pairs: Vec<(String, String)>,
    /// Which of the pairs are file fields: their value is the file's name.
    pub files: Vec<usize>,
    /// The chosen files among them: the pair, the window's number for the
    /// file, and its type.
    pub uploads: Vec<(usize, u64, String)>,
    /// `application/x-www-form-urlencoded`, `multipart/form-data` or
    /// `text/plain`.
    pub enctype: String,
    /// `accept-charset` as written.
    pub accept_charset: String,
    /// `target=_blank`: open in a new tab.
    pub target: String,
}

/// Build the submission for `form`, sent by `submitter` (a submit button,
/// or `None` for implicit submission with Enter).
pub fn submission(doc: &Document, form: NodeId, submitter: Option<NodeId>) -> Submission {
    let fel = doc.element(form);
    let sel = submitter.and_then(|s| doc.element(s));
    // A button's formaction / formmethod / formenctype / formtarget win.
    let attr = |form_name: &str, button_name: &str| -> Option<String> {
        sel.and_then(|e| e.attr(button_name))
            .or_else(|| fel.and_then(|e| e.attr(form_name)))
            .map(str::to_string)
    };
    let method = match attr("method", "formmethod")
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "post" => Method::Post,
        _ => Method::Get,
    };
    let enctype = attr("enctype", "formenctype")
        .map(|e| e.trim().to_ascii_lowercase())
        .filter(|e| e == "multipart/form-data" || e == "text/plain")
        .unwrap_or_else(|| "application/x-www-form-urlencoded".into());
    let target = attr("target", "formtarget").or_else(|| doc.base_target());
    let data = form_entries(doc, form, submitter);
    Submission {
        method,
        action: attr("action", "formaction").unwrap_or_default(),
        files: (0..data.len()).filter(|&i| data[i].2).collect(),
        uploads: (0..data.len())
            .filter_map(|i| data[i].3.clone().map(|(t, m)| (i, t, m)))
            .collect(),
        pairs: data.into_iter().map(|(k, v, _, _)| (k, v)).collect(),
        enctype,
        accept_charset: fel
            .and_then(|e| e.attr("accept-charset"))
            .unwrap_or_default()
            .to_string(),
        target: target.unwrap_or_default(),
    }
}

/// The form data set (HTML "constructing the entry list").
pub fn form_data(doc: &Document, form: NodeId, submitter: Option<NodeId>) -> Vec<(String, String)> {
    form_entries(doc, form, submitter)
        .into_iter()
        .map(|(k, v, _, _)| (k, v))
        .collect()
}

/// A file in a form: the window's number for it and its type.
type Upload = Option<(u64, String)>;

/// (name, value, whether it is a file field, the chosen file) for each
/// entry.
fn form_entries(
    doc: &Document,
    form: NodeId,
    submitter: Option<NodeId>,
) -> Vec<(String, String, bool, Upload)> {
    let mut out: Vec<(String, String, bool, Upload)> = Vec::new();
    for c in form_controls(doc, form) {
        if is_disabled(doc, c) {
            continue;
        }
        let Some(ty) = control_type(doc, c) else {
            continue;
        };
        let el = doc.element(c).unwrap();
        let name = el.attr("name").unwrap_or("").to_string();
        if ty == ControlType::ImageButton {
            if Some(c) == submitter {
                let p = if name.is_empty() {
                    String::new()
                } else {
                    format!("{name}.")
                };
                out.push((format!("{p}x"), "0".into(), false, None));
                out.push((format!("{p}y"), "0".into(), false, None));
            }
            continue;
        }
        if name.is_empty() {
            continue;
        }
        match ty {
            ControlType::Submit | ControlType::Reset | ControlType::Button => {
                if ty == ControlType::Submit && Some(c) == submitter {
                    out.push((name, value(doc, c), false, None));
                }
            }
            ControlType::Checkbox | ControlType::Radio => {
                if is_checked(doc, c) {
                    out.push((name, value(doc, c), false, None));
                }
            }
            ControlType::Select => {
                for o in select_options(doc, c) {
                    if o.selected && !o.disabled {
                        out.push((name.clone(), o.value, false, None));
                    }
                }
            }
            ControlType::File => match doc.picked.get(&c).filter(|p| !p.is_empty()) {
                Some(files) => {
                    for f in files {
                        out.push((
                            name.clone(),
                            f.name.clone(),
                            true,
                            Some((f.token, f.mime.clone())),
                        ));
                    }
                }
                None => out.push((name, String::new(), true, None)),
            },
            ControlType::TextArea => {
                // Newlines are normalised to CRLF on submission.
                let v = value(doc, c).replace("\r\n", "\n").replace('\n', "\r\n");
                out.push((name, v, false, None));
            }
            _ => {
                if name == "_charset_" && ty == ControlType::Hidden {
                    out.push((name, "UTF-8".into(), false, None));
                } else {
                    out.push((name, value(doc, c), false, None));
                }
            }
        }
    }
    out
}

/// `application/x-www-form-urlencoded` serialisation.
pub fn urlencode<T: AsRef<[u8]>>(pairs: &[(T, T)]) -> String {
    fn enc(s: &[u8], out: &mut String) {
        for &b in s {
            match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'*' | b'-' | b'.' | b'_' => {
                    out.push(b as char)
                }
                b' ' => out.push('+'),
                _ => out.push_str(&format!("%{b:02X}")),
            }
        }
    }
    let mut out = String::new();
    for (i, (k, v)) in pairs.iter().enumerate() {
        if i > 0 {
            out.push('&');
        }
        enc(k.as_ref(), &mut out);
        out.push('=');
        enc(v.as_ref(), &mut out);
    }
    out
}

/// A control's state as the page first had it.
#[derive(Clone, Debug, PartialEq)]
enum Saved {
    Value(Option<String>),
    Checked(bool),
    Options(Vec<bool>),
}

/// The page's original form state, for reset buttons.
#[derive(Clone, Debug, Default)]
pub struct FormDefaults {
    saved: HashMap<NodeId, Saved>,
}

impl FormDefaults {
    pub fn snapshot(doc: &Document) -> FormDefaults {
        let mut saved = HashMap::new();
        for c in all_controls(doc) {
            let s = match control_type(doc, c) {
                Some(ControlType::Checkbox | ControlType::Radio) => {
                    Saved::Checked(is_checked(doc, c))
                }
                Some(ControlType::Select) => Saved::Options(
                    doc.descendants(c)
                        .into_iter()
                        .filter(|&o| doc.tag(o) == Some("option"))
                        .map(|o| doc.is_on(o, "selected"))
                        .collect(),
                ),
                Some(ControlType::TextArea) => Saved::Value(Some(value(doc, c))),
                Some(_) => Saved::Value(
                    doc.element(c)
                        .and_then(|e| e.attr("value"))
                        .map(str::to_string),
                ),
                None => continue,
            };
            saved.insert(c, s);
        }
        FormDefaults { saved }
    }

    /// `to` is a longer copy of the page `from`, whose first state this is:
    /// put what the user changed in `from` into it.
    pub fn carry(&self, from: &Document, to: &mut Document) {
        let now = FormDefaults::snapshot(from);
        let fresh = FormDefaults::snapshot(to);
        let named = |d: &Document, n: NodeId| {
            let of = |a| d.element(n).and_then(|e| e.attr(a)).map(str::to_string);
            (d.tag(n).map(str::to_string), of("name"), of("id"))
        };
        let mut changed: Vec<NodeId> = now
            .saved
            .iter()
            .filter(|(n, s)| self.saved.get(n).is_some_and(|was| was != *s))
            .map(|(n, _)| *n)
            // The same control, in both.
            .filter(|&n| fresh.saved.contains_key(&n) && named(from, n) == named(to, n))
            .collect();
        changed.sort();
        for n in changed {
            now.put_back(to, n);
        }
    }

    /// Put every control of `form` back as the page had it.
    pub fn reset(&self, doc: &mut Document, form: NodeId) {
        for c in form_controls(doc, form) {
            self.put_back(doc, c);
        }
    }

    fn put_back(&self, doc: &mut Document, c: NodeId) {
        match self.saved.get(&c) {
            Some(Saved::Checked(on)) => {
                if *on {
                    doc.switch(c, "checked", true);
                } else {
                    doc.switch(c, "checked", false);
                }
            }
            Some(Saved::Options(sel)) => {
                let opts: Vec<NodeId> = doc
                    .descendants(c)
                    .into_iter()
                    .filter(|&o| doc.tag(o) == Some("option"))
                    .collect();
                for (o, on) in opts.into_iter().zip(sel) {
                    if *on {
                        doc.switch(o, "selected", true);
                    } else {
                        doc.switch(o, "selected", false);
                    }
                }
            }
            Some(Saved::Value(Some(v))) => set_value(doc, c, v),
            Some(Saved::Value(None)) => {
                if control_type(doc, c) == Some(ControlType::TextArea) {
                    doc.set_text_children(c, "");
                } else {
                    doc.remove_attr(c, "value");
                }
            }
            None => {}
        }
    }
}
