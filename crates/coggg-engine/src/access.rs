//! What a screen reader is told of a page (3.8): a tree of what the page
//! shows, each part with its role, its name, its value and its states, read
//! from the HTML and its ARIA attributes, and where it is on the page.
//!
//! Elements that only group others (a `div`, a `span`) are left out and
//! their parts go to the element around them, unless they have a name,
//! can take the keyboard or speak up (`aria-live`). What isn't shown,
//! `aria-hidden` and what is behind a modal dialog are left out. Text is in
//! parts of its own.
//!
//! The window turns the tree into what the system's screen reader reads
//! (AccessKit); see `coggg-shell`.

use crate::dom::{Document, NodeData, NodeId};
use crate::forms::{self, ControlType};
use crate::layout::{LayoutBox, LayoutTree, Rect};
use crate::style::{Display, Styles};
use std::collections::HashMap;

/// What a part of the page is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Role {
    Document,
    Text,
    Generic,
    Paragraph,
    Heading,
    Link,
    Button,
    CheckBox,
    Radio,
    Switch,
    TextInput,
    MultilineTextInput,
    SearchInput,
    NumberInput,
    ComboBox,
    ListBox,
    Option,
    List,
    ListItem,
    Image,
    Table,
    Row,
    Cell,
    ColumnHeader,
    RowHeader,
    Caption,
    Navigation,
    Main,
    Banner,
    ContentInfo,
    Complementary,
    Region,
    Form,
    Search,
    Dialog,
    AlertDialog,
    Alert,
    Status,
    Log,
    Group,
    Separator,
    Slider,
    ProgressBar,
    Meter,
    Tab,
    TabList,
    TabPanel,
    Menu,
    MenuBar,
    MenuItem,
    Toolbar,
    Tooltip,
    Tree,
    TreeItem,
    Grid,
    Article,
    Figure,
    Frame,
    Video,
    Audio,
    Label,
    Legend,
    Details,
    Summary,
    Code,
    Blockquote,
    Note,
    Timer,
    ColorWell,
    Canvas,
}

impl Role {
    /// Every role, in the order of their numbers.
    pub const ALL: [Role; 70] = [
        Role::Document,
        Role::Text,
        Role::Generic,
        Role::Paragraph,
        Role::Heading,
        Role::Link,
        Role::Button,
        Role::CheckBox,
        Role::Radio,
        Role::Switch,
        Role::TextInput,
        Role::MultilineTextInput,
        Role::SearchInput,
        Role::NumberInput,
        Role::ComboBox,
        Role::ListBox,
        Role::Option,
        Role::List,
        Role::ListItem,
        Role::Image,
        Role::Table,
        Role::Row,
        Role::Cell,
        Role::ColumnHeader,
        Role::RowHeader,
        Role::Caption,
        Role::Navigation,
        Role::Main,
        Role::Banner,
        Role::ContentInfo,
        Role::Complementary,
        Role::Region,
        Role::Form,
        Role::Search,
        Role::Dialog,
        Role::AlertDialog,
        Role::Alert,
        Role::Status,
        Role::Log,
        Role::Group,
        Role::Separator,
        Role::Slider,
        Role::ProgressBar,
        Role::Meter,
        Role::Tab,
        Role::TabList,
        Role::TabPanel,
        Role::Menu,
        Role::MenuBar,
        Role::MenuItem,
        Role::Toolbar,
        Role::Tooltip,
        Role::Tree,
        Role::TreeItem,
        Role::Grid,
        Role::Article,
        Role::Figure,
        Role::Frame,
        Role::Video,
        Role::Audio,
        Role::Label,
        Role::Legend,
        Role::Details,
        Role::Summary,
        Role::Code,
        Role::Blockquote,
        Role::Note,
        Role::Timer,
        Role::ColorWell,
        Role::Canvas,
    ];

    pub fn from_number(n: u8) -> Role {
        Role::ALL.get(n as usize).copied().unwrap_or(Role::Generic)
    }

    /// Whether its name is the text in it, when nothing else names it.
    fn named_by_content(self) -> bool {
        matches!(
            self,
            Role::Button
                | Role::Link
                | Role::Heading
                | Role::CheckBox
                | Role::Radio
                | Role::Switch
                | Role::Option
                | Role::Cell
                | Role::ColumnHeader
                | Role::RowHeader
                | Role::Tab
                | Role::MenuItem
                | Role::TreeItem
                | Role::Tooltip
                | Role::Summary
                | Role::Caption
                | Role::Legend
                | Role::Label
        )
    }
}

/// States, as bits.
pub mod state {
    pub const FOCUSABLE: u32 = 1;
    pub const FOCUSED: u32 = 1 << 1;
    pub const DISABLED: u32 = 1 << 2;
    pub const CHECKED: u32 = 1 << 3;
    pub const MIXED: u32 = 1 << 4;
    pub const UNCHECKED: u32 = 1 << 5;
    pub const EXPANDED: u32 = 1 << 6;
    pub const COLLAPSED: u32 = 1 << 7;
    pub const SELECTED: u32 = 1 << 8;
    pub const PRESSED: u32 = 1 << 9;
    pub const REQUIRED: u32 = 1 << 10;
    pub const INVALID: u32 = 1 << 11;
    pub const READONLY: u32 = 1 << 12;
    /// Something to click: a link, a button, an element with a click
    /// listener the page says is one.
    pub const CLICKABLE: u32 = 1 << 13;
    /// `aria-modal` or an open modal `<dialog>`.
    pub const MODAL: u32 = 1 << 14;
    pub const BUSY: u32 = 1 << 15;
}

/// A part of the page.
#[derive(Clone, Debug, PartialEq)]
pub struct AccessNode {
    /// The node of the document it stands for.
    pub id: u64,
    pub role: Role,
    pub name: String,
    pub value: Option<String>,
    pub description: String,
    /// Left, top, width and height on the page, in CSS px.
    pub bounds: Option<(f32, f32, f32, f32)>,
    pub children: Vec<u64>,
    /// See [`state`].
    pub states: u32,
    /// Of a heading, 1 to 6; of a list item or tree item, its depth.
    pub level: u8,
    /// `aria-live`: 0 off, 1 polite, 2 assertive.
    pub live: u8,
    /// Where a link goes.
    pub url: Option<String>,
    /// Of a slider, a progress bar or a meter: least, most and now.
    pub range: Option<(f64, f64, f64)>,
    /// Of a text field: the hint shown while it is empty.
    pub placeholder: String,
}

/// The parts of a page.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AccessTree {
    pub root: u64,
    pub nodes: HashMap<u64, AccessNode>,
    pub focus: Option<u64>,
}

impl AccessTree {
    /// What is new or changed in `self` since `before`.
    pub fn changed_since(&self, before: &AccessTree) -> Vec<AccessNode> {
        let mut out: Vec<AccessNode> = self
            .nodes
            .values()
            .filter(|n| before.nodes.get(&n.id) != Some(*n))
            .cloned()
            .collect();
        out.sort_by_key(|n| n.id);
        out
    }

    /// Bring in what changed: the nodes that are no longer under the root
    /// go.
    pub fn apply(&mut self, root: u64, focus: Option<u64>, changed: Vec<AccessNode>) {
        self.root = root;
        self.focus = focus;
        for n in changed {
            self.nodes.insert(n.id, n);
        }
        let mut keep = std::collections::HashSet::new();
        let mut todo = vec![root];
        while let Some(id) = todo.pop() {
            if keep.insert(id) {
                if let Some(n) = self.nodes.get(&id) {
                    todo.extend(n.children.iter().copied());
                }
            }
        }
        self.nodes.retain(|id, _| keep.contains(id));
    }

    /// The node with `name`, first found, for tests and tools.
    pub fn find(&self, role: Role, name: &str) -> Option<&AccessNode> {
        let mut all: Vec<&AccessNode> = self.nodes.values().collect();
        all.sort_by_key(|n| n.id);
        all.into_iter().find(|n| n.role == role && n.name == name)
    }

    /// The tree as indented lines (`role "name"`), for tests and tools.
    pub fn outline(&self) -> String {
        let mut out = String::new();
        let mut todo = vec![(self.root, 0usize)];
        while let Some((id, depth)) = todo.pop() {
            let Some(n) = self.nodes.get(&id) else {
                continue;
            };
            out.push_str(&"  ".repeat(depth));
            out.push_str(&format!("{:?}", n.role));
            if !n.name.is_empty() {
                out.push_str(&format!(" \"{}\"", n.name));
            }
            if let Some(v) = &n.value {
                out.push_str(&format!(" = \"{v}\""));
            }
            out.push('\n');
            for c in n.children.iter().rev() {
                todo.push((*c, depth + 1));
            }
        }
        out
    }
}

/// The tree of a page as laid out.
pub fn build(doc: &Document, styles: &Styles, layout: &LayoutTree) -> AccessTree {
    let mut b = Builder {
        doc,
        styles,
        bounds: HashMap::new(),
        nodes: HashMap::new(),
        modal: modal_of(doc),
    };
    if let Some(root) = &layout.root {
        b.measure(root);
    }
    let root = doc.root();
    let mut kids = Vec::new();
    let top = b.modal.unwrap_or(root);
    if b.modal.is_some() {
        b.walk(top, &mut kids, 0);
    } else {
        for c in doc.flat_children(top).iter() {
            b.walk(*c, &mut kids, 0);
        }
    }
    let title = doc.title().unwrap_or_default();
    b.nodes.insert(
        root.0 as u64,
        AccessNode {
            id: root.0 as u64,
            role: Role::Document,
            name: title,
            value: None,
            description: String::new(),
            bounds: Some((
                0.0,
                0.0,
                layout.viewport_width,
                layout.height.max(layout.viewport_height),
            )),
            children: kids,
            states: 0,
            level: 0,
            live: 0,
            url: None,
            range: None,
            placeholder: String::new(),
        },
    );
    let focus = doc
        .state
        .focus
        .map(|f| f.0 as u64)
        .filter(|f| b.nodes.contains_key(f));
    AccessTree {
        root: root.0 as u64,
        nodes: b.nodes,
        focus,
    }
}

/// The open modal dialog on top, if any: what is outside it is not read.
fn modal_of(doc: &Document) -> Option<NodeId> {
    doc.top
        .iter()
        .rev()
        .map(|s| s.node)
        .find(|&n| doc.is_modal(n))
}

struct Builder<'a> {
    doc: &'a Document,
    styles: &'a Styles,
    bounds: HashMap<NodeId, Rect>,
    nodes: HashMap<u64, AccessNode>,
    modal: Option<NodeId>,
}

fn union(a: Option<Rect>, b: Rect) -> Rect {
    match a {
        None => b,
        Some(a) => {
            let x = a.x.min(b.x);
            let y = a.y.min(b.y);
            Rect::new(
                x,
                y,
                a.right().max(b.right()) - x,
                a.bottom().max(b.bottom()) - y,
            )
        }
    }
}

impl Builder<'_> {
    /// Where each element and text is: the boxes of elements, and the
    /// pieces of text on their lines.
    fn measure(&mut self, b: &LayoutBox) {
        if let Some(n) = b.node {
            let r = b.dims.border_box();
            let was = self.bounds.get(&n).copied();
            self.bounds.insert(n, union(was, r));
        }
        for l in &b.lines {
            for f in &l.fragments {
                for n in f.inline_path.iter().copied().chain([f.source]) {
                    let was = self.bounds.get(&n).copied();
                    self.bounds.insert(n, union(was, f.rect));
                }
            }
        }
        for c in &b.children {
            self.measure(c);
        }
    }

    fn attr(&self, n: NodeId, name: &str) -> Option<&str> {
        self.doc.element(n)?.attr(name)
    }

    /// Whether `n` and what is in it are left out.
    fn gone(&self, n: NodeId) -> bool {
        if self
            .attr(n, "aria-hidden")
            .is_some_and(|v| v.trim().eq_ignore_ascii_case("true"))
        {
            return true;
        }
        if self.attr(n, "inert").is_some() {
            return true;
        }
        match self.doc.tag(n) {
            Some(
                "head" | "script" | "style" | "template" | "noscript" | "title" | "meta" | "link",
            ) => return true,
            Some(_) => {}
            None => return false,
        }
        match self.styles.get(n) {
            Some(s) => s.display == Display::None || s.hidden,
            // Not styled: not shown.
            None => true,
        }
    }

    /// Whether `n` is a text that is edited in the page, with its looks.
    fn edited(&self, n: NodeId) -> bool {
        self.attr(n, "contenteditable").is_some() && self.doc.editing_host(n) == Some(n)
    }

    /// What `n` is; `None` for an element that only groups others.
    fn role(&self, n: NodeId) -> Option<Role> {
        if let Some(r) = self.attr(n, "role") {
            for word in r.split_whitespace() {
                if let Some(role) = aria_role(&word.to_ascii_lowercase()) {
                    return role;
                }
            }
        }
        let doc = self.doc;
        let tag = doc.tag(n)?;
        let has = |a: &str| self.attr(n, a).is_some();
        if self.edited(n) {
            return Some(Role::MultilineTextInput);
        }
        Some(match tag {
            "a" | "area" if has("href") => Role::Link,
            "button" => Role::Button,
            "input" | "select" | "textarea" => match forms::control_type(doc, n)? {
                ControlType::Hidden => return None,
                ControlType::Checkbox if has("switch") => Role::Switch,
                ControlType::Checkbox => Role::CheckBox,
                ControlType::Radio => Role::Radio,
                ControlType::TextArea => Role::MultilineTextInput,
                ControlType::Select
                    if forms::is_multiple(doc, n) || forms::select_rows(doc, n) > 1 =>
                {
                    Role::ListBox
                }
                ControlType::Select => Role::ComboBox,
                ControlType::Range => Role::Slider,
                ControlType::Color => Role::ColorWell,
                ControlType::File => Role::Button,
                t if t.is_button() => Role::Button,
                _ => match self
                    .attr(n, "type")
                    .map(|t| t.trim().to_ascii_lowercase())
                    .as_deref()
                {
                    Some("search") => Role::SearchInput,
                    Some("number") => Role::NumberInput,
                    _ => Role::TextInput,
                },
            },
            "option" => Role::Option,
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => Role::Heading,
            "p" => Role::Paragraph,
            "ul" | "ol" | "menu" => Role::List,
            "dl" => Role::List,
            "li" => Role::ListItem,
            "dt" | "dd" => Role::ListItem,
            "img" if self.attr(n, "alt") == Some("") => return None,
            "img" | "svg" => Role::Image,
            "canvas" => Role::Canvas,
            "table" => Role::Table,
            "tr" => Role::Row,
            "td" => Role::Cell,
            "th" => {
                let scope = self.attr(n, "scope").unwrap_or("").to_ascii_lowercase();
                if scope == "row" {
                    Role::RowHeader
                } else {
                    Role::ColumnHeader
                }
            }
            "caption" => Role::Caption,
            "nav" => Role::Navigation,
            "main" => Role::Main,
            "header" if !self.inside_section(n) => Role::Banner,
            "footer" if !self.inside_section(n) => Role::ContentInfo,
            "aside" => Role::Complementary,
            "section" if has("aria-label") || has("aria-labelledby") => Role::Region,
            "form" => Role::Form,
            "search" => Role::Search,
            "dialog" => Role::Dialog,
            "hr" => Role::Separator,
            "progress" => Role::ProgressBar,
            "meter" => Role::Meter,
            "output" => Role::Status,
            "article" => Role::Article,
            "figure" => Role::Figure,
            "figcaption" => Role::Caption,
            "iframe" | "frame" => Role::Frame,
            "video" => Role::Video,
            "audio" => Role::Audio,
            "label" => Role::Label,
            "legend" => Role::Legend,
            "fieldset" | "optgroup" => Role::Group,
            "details" => Role::Details,
            "summary" => Role::Summary,
            "pre" | "code" => Role::Code,
            "blockquote" => Role::Blockquote,
            _ => return None,
        })
    }

    fn inside_section(&self, n: NodeId) -> bool {
        let mut at = self.doc.parent_element(n);
        while let Some(a) = at {
            if matches!(
                self.doc.tag(a),
                Some("article" | "aside" | "main" | "nav" | "section")
            ) {
                return true;
            }
            at = self.doc.parent_element(a);
        }
        false
    }

    /// The text of `n` as it is read, for names taken from content.
    fn text_of(&self, n: NodeId, depth: usize) -> String {
        if depth > 20 || self.gone(n) {
            return String::new();
        }
        match &self.doc.node(n).data {
            NodeData::Text(t) => return t.clone(),
            NodeData::Element(_) => {}
            _ => return String::new(),
        }
        if let Some(l) = self.attr(n, "aria-label").filter(|l| !l.trim().is_empty()) {
            return format!(" {l} ");
        }
        match self.doc.tag(n) {
            Some("img" | "area") => return format!(" {} ", self.attr(n, "alt").unwrap_or("")),
            Some("input") => {
                return match forms::control_type(self.doc, n) {
                    Some(t) if t.is_button() => format!(" {} ", forms::button_label(self.doc, n)),
                    // A box to tick says nothing of itself: its value
                    // ("on") is what the form sends, not what it reads.
                    Some(ControlType::Hidden | ControlType::Checkbox | ControlType::Radio) => {
                        String::new()
                    }
                    _ => format!(" {} ", forms::value(self.doc, n)),
                };
            }
            Some("select") => {
                let chosen = forms::select_options(self.doc, n)
                    .into_iter()
                    .filter(|o| o.selected)
                    .map(|o| o.label)
                    .collect::<Vec<_>>();
                return format!(" {} ", chosen.join(" "));
            }
            Some("br") => return " ".into(),
            _ => {}
        }
        let block = self
            .styles
            .get(n)
            .is_some_and(|s| !matches!(s.display, Display::Inline | Display::Contents));
        let mut s = String::new();
        for c in self.doc.flat_children(n).iter() {
            s.push_str(&self.text_of(*c, depth + 1));
        }
        if block {
            format!(" {s} ")
        } else {
            s
        }
    }

    /// The text of the elements whose ids are in `ids` (`aria-labelledby`).
    fn by_ids(&self, n: NodeId, ids: &str) -> String {
        let parts: Vec<String> = ids
            .split_whitespace()
            .filter_map(|id| self.doc.get_in_tree(n, id))
            .map(|e| {
                self.attr(e, "aria-label")
                    .filter(|l| !l.trim().is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| self.text_of_any(e))
            })
            .collect();
        tidy(&parts.join(" "))
    }

    /// Text even of what is hidden: `aria-labelledby` may point there.
    fn text_of_any(&self, n: NodeId) -> String {
        if self.gone(n) {
            return self.doc.text_content(n);
        }
        self.text_of(n, 0)
    }

    /// The labels of a form control.
    fn labels(&self, n: NodeId) -> String {
        let doc = self.doc;
        let mut parts = Vec::new();
        if let Some(id) = self.attr(n, "id").filter(|i| !i.is_empty()) {
            for l in doc.find_all("label") {
                if self.attr(l, "for") == Some(id) {
                    parts.push(self.label_text(l, n));
                }
            }
        }
        let mut at = doc.parent_element(n);
        while let Some(a) = at {
            if doc.tag(a) == Some("label") && self.attr(a, "for").is_none() {
                parts.push(self.label_text(a, n));
                break;
            }
            at = doc.parent_element(a);
        }
        tidy(&parts.join(" "))
    }

    /// A label's text without the control in it.
    fn label_text(&self, label: NodeId, control: NodeId) -> String {
        let mut s = String::new();
        for c in self.doc.flat_children(label).iter() {
            if *c != control {
                s.push_str(&self.text_of(*c, 1));
            }
        }
        s
    }

    fn name(&self, n: NodeId, role: Role) -> String {
        if let Some(ids) = self.attr(n, "aria-labelledby") {
            let s = self.by_ids(n, ids);
            if !s.is_empty() {
                return s;
            }
        }
        if let Some(l) = self.attr(n, "aria-label") {
            let l = tidy(l);
            if !l.is_empty() {
                return l;
            }
        }
        let doc = self.doc;
        let tag = doc.tag(n).unwrap_or("");
        let native = match tag {
            "input" | "select" | "textarea" | "meter" | "progress" | "output" => {
                let l = self.labels(n);
                if l.is_empty() && forms::control_type(doc, n).is_some_and(|t| t.is_button()) {
                    forms::button_label(doc, n)
                } else if l.is_empty() && forms::control_type(doc, n) == Some(ControlType::File) {
                    forms::file_button(doc, n).to_string()
                } else {
                    l
                }
            }
            "img" | "area" => self.attr(n, "alt").unwrap_or("").to_string(),
            "fieldset" => self.child_text(n, "legend"),
            "table" => self.child_text(n, "caption"),
            "figure" => self.child_text(n, "figcaption"),
            "iframe" | "frame" => String::new(),
            "svg" => self.child_text(n, "title"),
            _ => String::new(),
        };
        let native = tidy(&native);
        if !native.is_empty() {
            return native;
        }
        if role.named_by_content() {
            let s = tidy(&self.text_of(n, 0));
            if !s.is_empty() {
                return s;
            }
        }
        self.attr(n, "title").map(tidy).unwrap_or_default()
    }

    fn child_text(&self, n: NodeId, tag: &str) -> String {
        self.doc
            .flat_children(n)
            .iter()
            .find(|c| self.doc.tag(**c) == Some(tag))
            .map(|c| self.text_of(*c, 1))
            .unwrap_or_default()
    }

    fn states(&self, n: NodeId, role: Role) -> u32 {
        use state::*;
        let doc = self.doc;
        let aria = |a: &str| self.attr(n, a).map(|v| v.trim().to_ascii_lowercase());
        let mut s = 0;
        if forms::is_focusable(doc, n) {
            s |= FOCUSABLE;
        }
        if doc.state.focus == Some(n) {
            s |= FOCUSED;
        }
        let control = forms::control_type(doc, n);
        if (control.is_some() || doc.tag(n) == Some("button")) && forms::is_disabled(doc, n)
            || aria("aria-disabled").as_deref() == Some("true")
        {
            s |= DISABLED;
        }
        match control {
            Some(ControlType::Checkbox | ControlType::Radio) => {
                s |= if doc.indeterminate.contains(&n) {
                    MIXED
                } else if forms::is_checked(doc, n) {
                    CHECKED
                } else {
                    UNCHECKED
                };
            }
            Some(_) if forms::is_readonly(doc, n) => s |= READONLY,
            _ => {}
        }
        if matches!(
            role,
            Role::CheckBox
                | Role::Radio
                | Role::Switch
                | Role::MenuItem
                | Role::TreeItem
                | Role::Option
        ) && control.is_none()
        {
            match aria("aria-checked").as_deref() {
                Some("true") => s |= CHECKED,
                Some("mixed") => s |= MIXED,
                Some("false") => s |= UNCHECKED,
                _ => {}
            }
        }
        match aria("aria-expanded").as_deref() {
            Some("true") => s |= EXPANDED,
            Some("false") => s |= COLLAPSED,
            _ => {}
        }
        if role == Role::Summary {
            let details = doc.parent_element(n);
            s |= if details.is_some_and(|d| self.attr(d, "open").is_some()) {
                EXPANDED
            } else {
                COLLAPSED
            };
        }
        if doc.tag(n) == Some("option") {
            if doc.is_on(n, "selected") || self.option_chosen(n) {
                s |= SELECTED;
            }
        } else if aria("aria-selected").as_deref() == Some("true") {
            s |= SELECTED;
        }
        match aria("aria-pressed").as_deref() {
            Some("true") => s |= PRESSED,
            Some("mixed") => s |= MIXED,
            _ => {}
        }
        if self.attr(n, "required").is_some() || aria("aria-required").as_deref() == Some("true") {
            s |= REQUIRED;
        }
        if aria("aria-invalid").is_some_and(|v| v != "false") {
            s |= INVALID;
        }
        if aria("aria-readonly").as_deref() == Some("true") {
            s |= READONLY;
        }
        if aria("aria-busy").as_deref() == Some("true") {
            s |= BUSY;
        }
        if matches!(
            role,
            Role::Link
                | Role::Button
                | Role::CheckBox
                | Role::Radio
                | Role::Switch
                | Role::Summary
                | Role::Tab
                | Role::MenuItem
                | Role::Option
        ) || self.attr(n, "onclick").is_some()
        {
            s |= CLICKABLE;
        }
        if doc.is_modal(n) || aria("aria-modal").as_deref() == Some("true") {
            s |= MODAL;
        }
        s
    }

    fn option_chosen(&self, option: NodeId) -> bool {
        let Some(select) = self.doc.parent_element(option).and_then(|p| {
            if self.doc.tag(p) == Some("select") {
                Some(p)
            } else {
                self.doc
                    .parent_element(p)
                    .filter(|g| self.doc.tag(*g) == Some("select"))
            }
        }) else {
            return false;
        };
        let label = tidy(&self.doc.text_content(option));
        forms::select_options(self.doc, select)
            .into_iter()
            .any(|o| o.selected && tidy(&o.label) == label)
    }

    fn live(&self, n: NodeId, role: Role) -> u8 {
        match self
            .attr(n, "aria-live")
            .map(|v| v.trim().to_ascii_lowercase())
            .as_deref()
        {
            Some("assertive") => 2,
            Some("polite") => 1,
            Some(_) => 0,
            None => match role {
                Role::Alert => 2,
                Role::Status | Role::Log | Role::Timer => 1,
                _ => 0,
            },
        }
    }

    /// Add the parts of `n` to `out`, the children of the part around it.
    fn walk(&mut self, n: NodeId, out: &mut Vec<u64>, depth: usize) {
        if depth > 400 || self.gone(n) {
            return;
        }
        let doc = self.doc;
        match &doc.node(n).data {
            NodeData::Text(t) => {
                let text = tidy(t);
                let shown = self.bounds.contains_key(&n);
                if !text.is_empty() && shown {
                    self.add(n, Role::Text, text, out, Vec::new());
                }
                return;
            }
            NodeData::Element(_) => {}
            _ => return,
        }
        let invisible = self.styles.get(n).is_some_and(|s| s.invisible);
        let role = self.role(n).or_else(|| {
            // An element that only groups others is kept when it has a
            // name, takes the keyboard or speaks up.
            let named =
                self.attr(n, "aria-label").is_some() || self.attr(n, "aria-labelledby").is_some();
            let kept = named
                || forms::is_focusable(doc, n)
                || self.attr(n, "aria-live").is_some()
                || self.attr(n, "onclick").is_some();
            kept.then_some(Role::Generic)
        });
        let role = match role {
            Some(r) if !invisible => r,
            _ => {
                // Its parts belong to the part around it.
                for c in doc.flat_children(n).iter() {
                    self.walk(*c, out, depth + 1);
                }
                return;
            }
        };
        let mut kids = Vec::new();
        // The text of a control is its value, not parts of its own.
        let leaf = matches!(
            role,
            Role::TextInput
                | Role::MultilineTextInput
                | Role::SearchInput
                | Role::NumberInput
                | Role::Image
                | Role::Slider
                | Role::ProgressBar
                | Role::Meter
                | Role::ColorWell
                | Role::Separator
        ) && !self.edited(n)
            || (role == Role::Button && doc.tag(n) == Some("input"));
        if !leaf {
            if role == Role::ComboBox && doc.tag(n) == Some("select") {
                // A closed list shows only what is chosen: its options are
                // in it all the same.
            }
            for c in doc.flat_children(n).iter() {
                self.walk(*c, &mut kids, depth + 1);
            }
        }
        let name = self.name(n, role);
        self.add(n, role, name, out, kids);
    }

    fn add(&mut self, n: NodeId, role: Role, name: String, out: &mut Vec<u64>, children: Vec<u64>) {
        let doc = self.doc;
        let id = n.0 as u64;
        let control = forms::control_type(doc, n);
        let value = match role {
            // Its text is in the parts it has.
            _ if self.edited(n) => None,
            Role::TextInput | Role::SearchInput | Role::NumberInput | Role::MultilineTextInput => {
                let v = forms::value(doc, n);
                Some(if control == Some(ControlType::Password) {
                    "•".repeat(v.chars().count())
                } else {
                    v
                })
            }
            Role::ComboBox if doc.tag(n) == Some("select") => Some(
                forms::select_options(doc, n)
                    .into_iter()
                    .find(|o| o.selected)
                    .map(|o| tidy(&o.label))
                    .unwrap_or_default(),
            ),
            Role::ColorWell | Role::Slider if control.is_some() => Some(forms::value(doc, n)),
            _ => self.attr(n, "aria-valuetext").map(str::to_string),
        };
        let number = |a: &str| self.attr(n, a).and_then(|v| v.trim().parse::<f64>().ok());
        let range = match role {
            Role::Slider | Role::ProgressBar | Role::Meter => {
                let now = number("aria-valuenow")
                    .or_else(|| number("value"))
                    .or_else(|| forms::value(doc, n).trim().parse().ok());
                let (lo, hi) = match doc.tag(n) {
                    Some("progress") => (0.0, number("max").unwrap_or(1.0)),
                    _ => (
                        number("aria-valuemin")
                            .or_else(|| number("min"))
                            .unwrap_or(0.0),
                        number("aria-valuemax")
                            .or_else(|| number("max"))
                            .unwrap_or(100.0),
                    ),
                };
                now.map(|v| (lo, hi, v))
            }
            _ => None,
        };
        let level = match role {
            Role::Heading => number("aria-level")
                .map(|l| l.clamp(1.0, 9.0) as u8)
                .or_else(|| {
                    doc.tag(n)
                        .and_then(|t| t.strip_prefix('h'))
                        .and_then(|l| l.parse().ok())
                })
                .unwrap_or(2),
            _ => number("aria-level")
                .map(|l| l.clamp(0.0, 99.0) as u8)
                .unwrap_or(0),
        };
        let url = match role {
            Role::Link => self.attr(n, "href").map(str::to_string),
            _ => None,
        };
        let description = match self.attr(n, "aria-describedby") {
            Some(ids) => self.by_ids(n, ids),
            None => match self.attr(n, "title").map(tidy) {
                Some(t) if t != name => t,
                _ => String::new(),
            },
        };
        let placeholder = match role {
            Role::TextInput | Role::SearchInput | Role::NumberInput | Role::MultilineTextInput => {
                self.attr(n, "placeholder")
                    .or_else(|| self.attr(n, "aria-placeholder"))
                    .map(tidy)
                    .unwrap_or_default()
            }
            _ => String::new(),
        };
        let states = if role == Role::Text {
            0
        } else {
            self.states(n, role)
        };
        let live = if role == Role::Text {
            0
        } else {
            self.live(n, role)
        };
        let bounds = self.bounds.get(&n).map(|r| (r.x, r.y, r.width, r.height));
        self.nodes.insert(
            id,
            AccessNode {
                id,
                role,
                name,
                value,
                description,
                bounds,
                children,
                states,
                level,
                live,
                url,
                range,
                placeholder,
            },
        );
        out.push(id);
    }
}

/// Spaces as they are read: one between words.
fn tidy(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The role an ARIA `role` names. `Some(None)`: one that only groups
/// (`presentation`, `none`, `generic`). `None`: one CoGgg doesn't know,
/// for which the next one listed is tried.
fn aria_role(name: &str) -> Option<Option<Role>> {
    Some(Some(match name {
        "presentation" | "none" | "generic" => return Some(None),
        "button" => Role::Button,
        "link" => Role::Link,
        "checkbox" | "menuitemcheckbox" => Role::CheckBox,
        "radio" | "menuitemradio" => Role::Radio,
        "switch" => Role::Switch,
        "textbox" => Role::TextInput,
        "searchbox" => Role::SearchInput,
        "spinbutton" => Role::NumberInput,
        "combobox" => Role::ComboBox,
        "listbox" => Role::ListBox,
        "option" => Role::Option,
        "list" | "directory" => Role::List,
        "listitem" | "term" | "definition" => Role::ListItem,
        "heading" => Role::Heading,
        "paragraph" => Role::Paragraph,
        "img" | "image" | "graphics-document" => Role::Image,
        "table" => Role::Table,
        "grid" | "treegrid" => Role::Grid,
        "row" => Role::Row,
        "cell" | "gridcell" => Role::Cell,
        "columnheader" => Role::ColumnHeader,
        "rowheader" => Role::RowHeader,
        "caption" => Role::Caption,
        "navigation" => Role::Navigation,
        "main" => Role::Main,
        "banner" => Role::Banner,
        "contentinfo" => Role::ContentInfo,
        "complementary" => Role::Complementary,
        "region" => Role::Region,
        "form" => Role::Form,
        "search" => Role::Search,
        "dialog" => Role::Dialog,
        "alertdialog" => Role::AlertDialog,
        "alert" => Role::Alert,
        "status" => Role::Status,
        "log" | "marquee" => Role::Log,
        "timer" => Role::Timer,
        "group" | "rowgroup" | "radiogroup" => Role::Group,
        "separator" => Role::Separator,
        "slider" | "scrollbar" => Role::Slider,
        "progressbar" => Role::ProgressBar,
        "meter" => Role::Meter,
        "tab" => Role::Tab,
        "tablist" => Role::TabList,
        "tabpanel" => Role::TabPanel,
        "menu" => Role::Menu,
        "menubar" => Role::MenuBar,
        "menuitem" => Role::MenuItem,
        "toolbar" => Role::Toolbar,
        "tooltip" => Role::Tooltip,
        "tree" => Role::Tree,
        "treeitem" => Role::TreeItem,
        "article" | "document" | "feed" => Role::Article,
        "figure" => Role::Figure,
        "note" => Role::Note,
        "code" => Role::Code,
        "blockquote" => Role::Blockquote,
        _ => return None,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::FixedMeasurer;
    use crate::StyledDocument;

    fn tree(html: &str) -> AccessTree {
        let s = StyledDocument::from_html(html);
        let r = s.render(800.0, &FixedMeasurer);
        build(&s.doc, &r.styles, &r.layout)
    }

    #[test]
    fn roles_and_names_come_from_the_html() {
        let t = tree(
            "<title>Shop</title><nav aria-label=Main><a href=/a>Home</a></nav>\
             <h2>Basket</h2><label>Count <input id=c value=3></label>\
             <label for=e>Email</label><input id=e type=email placeholder='you@example.com'>\
             <button>Pay <img src=x alt=now></button><img src=y alt=''><img src=z alt=Logo>",
        );
        let o = t.outline();
        assert!(o.starts_with("Document \"Shop\"\n"), "{o}");
        assert!(t.find(Role::Navigation, "Main").is_some(), "{o}");
        assert_eq!(
            t.find(Role::Link, "Home").unwrap().url.as_deref(),
            Some("/a")
        );
        assert_eq!(t.find(Role::Heading, "Basket").unwrap().level, 2);
        assert_eq!(
            t.find(Role::TextInput, "Count").unwrap().value.as_deref(),
            Some("3")
        );
        let email = t.find(Role::TextInput, "Email").unwrap();
        assert_eq!(email.placeholder, "you@example.com");
        assert!(t.find(Role::Button, "Pay now").is_some(), "{o}");
        assert!(t.find(Role::Image, "Logo").is_some(), "{o}");
        // A picture with alt="" is only decoration.
        assert_eq!(
            t.nodes.values().filter(|n| n.role == Role::Image).count(),
            2,
            "{o}"
        );
    }

    #[test]
    fn aria_names_roles_and_states() {
        let t = tree(
            "<div role=button tabindex=0 aria-pressed=true aria-label='Bold'>B</div>\
             <span id=l>Volume</span><div role=slider aria-labelledby=l aria-valuenow=7 aria-valuemax=10></div>\
             <div role=checkbox aria-checked=mixed>All</div>\
             <button aria-expanded=false aria-describedby=h>Menu</button><p id=h>Opens the menu</p>\
             <input type=checkbox checked disabled aria-label=Done><input required aria-invalid=true aria-label=Name>",
        );
        let b = t.find(Role::Button, "Bold").unwrap();
        assert!(b.states & state::PRESSED != 0 && b.states & state::FOCUSABLE != 0);
        let s = t.find(Role::Slider, "Volume").unwrap();
        assert_eq!(s.range, Some((0.0, 10.0, 7.0)));
        assert!(t.find(Role::CheckBox, "All").unwrap().states & state::MIXED != 0);
        let m = t.find(Role::Button, "Menu").unwrap();
        assert!(m.states & state::COLLAPSED != 0);
        assert_eq!(m.description, "Opens the menu");
        let d = t.find(Role::CheckBox, "Done").unwrap();
        assert!(d.states & state::CHECKED != 0 && d.states & state::DISABLED != 0);
        let n = t.find(Role::TextInput, "Name").unwrap();
        assert!(n.states & state::REQUIRED != 0 && n.states & state::INVALID != 0);
    }

    #[test]
    fn hidden_parts_are_left_out_and_groups_are_flattened() {
        let t = tree(
            "<div><div><p>Seen</p></div></div><p hidden>Gone</p><p style='display:none'>Gone</p>\
             <p aria-hidden=true>Gone</p><div style='visibility:hidden'><p style='visibility:visible'>Back</p></div>",
        );
        let o = t.outline();
        assert!(!o.contains("Gone"), "{o}");
        assert!(o.contains("Paragraph\n    Text \"Seen\""), "{o}");
        assert!(o.contains("Text \"Back\""), "{o}");
        // The divs that only group are not there.
        assert!(!o.contains("Generic"), "{o}");
    }

    #[test]
    fn live_regions_and_only_changes_are_told() {
        let a = tree("<div aria-live=polite id=s>Saved</div><p role=alert>Oops</p><p>Rest</p>");
        let live = t_live(&a);
        assert_eq!(live, vec![1, 2]);
        let b = tree("<div aria-live=polite id=s>Saving</div><p role=alert>Oops</p><p>Rest</p>");
        let changed = b.changed_since(&a);
        // Only the text that changed.
        assert_eq!(changed.len(), 1, "{changed:?}");
        assert_eq!(changed[0].name, "Saving");
        let mut c = a.clone();
        c.apply(b.root, b.focus, changed);
        assert_eq!(c, b);
    }

    fn t_live(t: &AccessTree) -> Vec<u8> {
        let mut v: Vec<u8> = t
            .nodes
            .values()
            .map(|n| n.live)
            .filter(|l| *l > 0)
            .collect();
        v.sort();
        v
    }

    #[test]
    fn parts_have_their_place_on_the_page() {
        let t = tree("<body style='margin:0'><button style='position:absolute;left:30px;top:40px;width:100px;height:20px'>Go</button>");
        let b = t.find(Role::Button, "Go").unwrap();
        assert_eq!(b.bounds, Some((30.0, 40.0, 100.0, 20.0)));
    }
}
