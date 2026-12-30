//! Stage 1 output: the document tree.
//!
//! Nodes live in an arena and are addressed by [`NodeId`]. The same `NodeId`
//! is carried through computed styles, layout boxes and display items, which
//! is what lets the inspector connect a painted pixel back to the element and
//! the decisions that produced it.

use crate::changes::{Change, Log, Nodes};
use crate::html::{foreign, is_void, quirks};
use std::fmt::Write as _;

/// Stable identifier of a node in a [`Document`]. Index into the arena.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId(pub usize);

/// The language an element is of.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Ns {
    #[default]
    Html,
    Svg,
    MathMl,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ElementData {
    /// Lower-case tag name, also of those that SVG writes with capitals
    /// (see [`crate::html::foreign`]).
    pub tag: String,
    /// Attributes in source order, names lower-cased, duplicates dropped.
    pub attrs: Vec<(String, String)>,
    pub ns: Ns,
}

impl ElementData {
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }

    pub fn id(&self) -> Option<&str> {
        self.attr("id").filter(|v| !v.is_empty())
    }

    pub fn classes(&self) -> impl Iterator<Item = &str> {
        self.attr("class").unwrap_or("").split_ascii_whitespace()
    }

    pub fn has_class(&self, class: &str) -> bool {
        self.classes().any(|c| c == class)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NodeData {
    Document,
    Doctype(String),
    Element(ElementData),
    Text(String),
    Comment(String),
}

#[derive(Clone, Debug)]
pub struct Node {
    pub parent: Option<NodeId>,
    pub children: Vec<NodeId>,
    pub data: NodeData,
}

/// Interaction state that selectors can see (CoGgg 2.0): `:hover`,
/// `:active`, `:focus`, `:focus-within` and `:target`. The shell sets it;
/// a restyle makes it take effect.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DynamicState {
    /// The element under the pointer (it and its ancestors are `:hover`).
    pub hover: Option<NodeId>,
    /// The element the mouse button is held down on (`:active`).
    pub active: Option<NodeId>,
    /// The focused element (`:focus`; its ancestors are `:focus-within`).
    pub focus: Option<NodeId>,
    /// Whether focus came from the keyboard (`:focus-visible`).
    pub focus_visible: bool,
    /// The URL fragment, for `:target`.
    pub target: Option<String>,
    /// All of the page can be edited (`document.designMode`).
    pub design: bool,
}

/// Tag names of the elements CoGgg generates for `::before` and `::after`
/// (CoGgg 2.0). They can't occur in parsed HTML.
pub const BEFORE_TAG: &str = "::before";
pub const AFTER_TAG: &str = "::after";
/// What is painted behind an open dialog, when the page has rules for it.
pub const BACKDROP_TAG: &str = "::backdrop";

/// What a page may bring in its own text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Inline {
    Script,
    /// `onclick="…"`
    ScriptAttribute,
    Style,
}

/// Decides that, for a page with a content security policy (3.9).
pub trait Guard: Send + Sync + std::fmt::Debug {
    fn inline(&self, what: Inline, nonce: &str, text: &str) -> bool;
    /// Whether scripts may make scripts out of text.
    fn eval(&self) -> bool;
}

/// The document tree produced by the HTML tree builder.
#[derive(Clone, Debug)]
pub struct Document {
    pub nodes: Nodes,
    /// What has changed in them.
    pub log: Log,
    pub(crate) index: crate::index::Cache,
    /// Up to where it is known that no element is deeper than that.
    pub(crate) shallow: Option<(crate::changes::Mark, usize)>,
    /// Pointer, focus and fragment state for dynamic pseudo-classes.
    pub state: DynamicState,
    /// How far each scrolling box (`overflow: auto` or `scroll`) has been
    /// scrolled down, in px. Layout clamps it to the content.
    pub scroll: std::collections::HashMap<NodeId, f32>,
    /// And how far to the right. Below 0 where the text runs from right to
    /// left, as scripts count it.
    pub scroll_x: std::collections::HashMap<NodeId, f32>,
    /// Where they were when scripts last heard of it.
    pub scroll_told: std::collections::HashMap<NodeId, (f32, f32)>,
    /// The page's scripts run, so `<noscript>` isn't shown.
    pub scripting: bool,
    /// It came as XHTML: names count as written, and there are no quirks.
    pub xhtml: bool,
    /// Document types that were so wrong that the page is shown by the old
    /// rules, whatever they say.
    pub(crate) odd_doctypes: std::collections::HashSet<NodeId>,
    /// `<script>` elements that have run, or never will.
    pub scripts_run: std::collections::HashSet<NodeId>,
    /// Names of elements that scripts have defined.
    pub custom_elements: std::collections::HashSet<String>,
    /// What `:scope` means while a script looks for elements.
    pub scope: Option<NodeId>,
    /// What is in each `<template>`: a stock of content for scripts, in a
    /// tree of its own under a [`FRAGMENT_TAG`] element.
    pub contents: std::collections::HashMap<NodeId, NodeId>,
    /// The fragments those are in.
    pub stocks: std::collections::HashSet<NodeId>,
    /// The shadow trees of components.
    pub shadows: crate::shadow::Shadows,
    /// Open popovers and modal dialogs, the one on top last.
    pub top: Vec<crate::top::Shown>,
    /// The element that fills the screen (`requestFullscreen`), over all
    /// that is open.
    pub full: Option<NodeId>,
    /// The files the user chose for each `<input type=file>` (3.8).
    pub picked: std::collections::HashMap<NodeId, Vec<crate::forms::PickedFile>>,
    /// What a script says is wrong with a form field.
    pub custom_errors: std::collections::HashMap<NodeId, String>,
    /// The number fields the page came with, by the value they had then:
    /// steps are counted from there.
    pub first_values: std::collections::HashMap<NodeId, Option<String>>,
    /// `<style>` and `<link>` elements whose style sheet a script turned off.
    pub sheets_off: std::collections::HashSet<NodeId>,
    /// What the page may bring in its own text; all of it without one.
    pub guard: Option<std::sync::Arc<dyn Guard>>,
    /// Tick boxes a script shows as neither on nor off.
    pub indeterminate: std::collections::HashSet<NodeId>,
    /// Boxes and choices that are on or off by now, whatever their `checked`
    /// or `selected` says: that is only how they begin (4.1).
    pub(crate) switched: std::collections::HashMap<NodeId, bool>,
    /// What scripts draw in each `<canvas>`.
    pub canvases: std::collections::HashMap<NodeId, crate::image::Live>,
    /// The films and sounds of `<video>` and `<audio>` elements.
    pub films: std::collections::HashMap<NodeId, crate::film::Film>,
    /// Whether there ever was an `<iframe>`.
    pub framed: bool,
    /// Where the page is from, without what follows a `#`: `…#id` with it is
    /// a place in the page itself.
    pub address: String,
    /// Whether there ever was a `<video>` or an `<audio>`.
    pub filmed: bool,
    /// Everything that moves: animations and transitions.
    pub motion: crate::animate::Motion,
    /// `<img>` elements outside the page whose picture a script asked for.
    pub loose_images: Vec<NodeId>,
}

/// The element that stands for a document fragment. It can't occur in
/// parsed HTML.
pub const FRAGMENT_TAG: &str = "coggg-fragment";

impl Default for Document {
    fn default() -> Self {
        Self::new()
    }
}

impl Document {
    /// Whether the script or sheet that `text` is, in the element `node`,
    /// may be used.
    pub fn may_use(&self, what: Inline, node: NodeId, text: &str) -> bool {
        self.guard.as_ref().is_none_or(|g| {
            let nonce = self.element(node).and_then(|e| e.attr("nonce"));
            g.inline(what, nonce.unwrap_or("").trim(), text)
        })
    }

    pub fn new() -> Self {
        Document {
            nodes: Nodes(vec![Node {
                parent: None,
                children: Vec::new(),
                data: NodeData::Document,
            }]),
            log: Log::default(),
            index: Default::default(),
            shallow: None,
            state: DynamicState::default(),
            odd_doctypes: Default::default(),
            scripts_run: Default::default(),
            custom_elements: Default::default(),
            scope: None,
            contents: Default::default(),
            stocks: Default::default(),
            shadows: Default::default(),
            top: Vec::new(),
            full: None,
            picked: std::collections::HashMap::new(),
            custom_errors: Default::default(),
            sheets_off: Default::default(),
            guard: None,
            first_values: Default::default(),
            indeterminate: Default::default(),
            switched: Default::default(),
            canvases: Default::default(),
            films: Default::default(),
            address: String::new(),
            framed: false,
            filmed: false,
            motion: Default::default(),
            loose_images: Vec::new(),
            scroll: Default::default(),
            scroll_x: Default::default(),
            scroll_told: Default::default(),
            scripting: false,
            xhtml: false,
        }
    }

    /// Whether `id` is an element CoGgg generated for `::before` or
    /// `::after`.
    pub fn is_generated(&self, id: NodeId) -> bool {
        self.generated_pseudo(id).is_some()
    }

    /// `"before"` or `"after"` for a generated element.
    pub fn generated_pseudo(&self, id: NodeId) -> Option<&'static str> {
        match self.tag(id)? {
            BEFORE_TAG => Some("before"),
            AFTER_TAG => Some("after"),
            BACKDROP_TAG => Some("backdrop"),
            _ => None,
        }
    }

    /// The boxes that were scrolled since this was last asked.
    pub fn newly_scrolled(&mut self) -> Vec<NodeId> {
        let mut all: Vec<NodeId> = self
            .scroll
            .keys()
            .chain(self.scroll_x.keys())
            .copied()
            .collect();
        all.sort_unstable();
        all.dedup();
        let of = |m: &std::collections::HashMap<NodeId, f32>, n: NodeId| {
            m.get(&n).copied().unwrap_or(0.0)
        };
        let mut moved = Vec::new();
        for n in all {
            let now = (of(&self.scroll_x, n), of(&self.scroll, n));
            let was = self.scroll_told.insert(n, now).unwrap_or_default();
            if was != now && self.is_attached(n) {
                moved.push(n);
            }
        }
        moved
    }

    /// Whether `id` is in the page, not only made by a script.
    pub fn is_attached(&self, id: NodeId) -> bool {
        let mut top = self.tree_root(id);
        while let Some(h) = self.host_of(top) {
            top = self.tree_root(h);
        }
        top == self.root()
    }

    /// What `id` is if CoGgg generated it: `before`, `after` or `backdrop`.
    pub fn generated(&self, id: NodeId) -> Option<&'static str> {
        match self.tag(id) {
            Some(BACKDROP_TAG) => Some("backdrop"),
            _ => self.generated_pseudo(id),
        }
    }

    /// The element generated for a pseudo-element of `host`, if there is
    /// one.
    pub fn pseudo(&self, host: NodeId, which: &str) -> Option<NodeId> {
        let mut own = self.node(host).children.iter().copied();
        own.find(|c| self.generated(*c) == Some(which))
    }

    /// The generated `::before` (`which = "before"`) or `::after` element of
    /// `host`, creating it (first or last child, holding one text node) if
    /// it doesn't exist.
    pub fn ensure_pseudo(&mut self, host: NodeId, which: &str) -> NodeId {
        let tag = match which {
            "before" => BEFORE_TAG,
            "backdrop" => BACKDROP_TAG,
            _ => AFTER_TAG,
        };
        if let Some(&c) = self.nodes[host.0]
            .children
            .iter()
            .find(|&&c| self.tag(c) == Some(tag))
        {
            return c;
        }
        let el = self.create(NodeData::Element(ElementData {
            tag: tag.to_string(),
            attrs: Vec::new(),
            ns: Ns::Html,
        }));
        let text = self.create(NodeData::Text(String::new()));
        self.append(el, text);
        self.nodes.0[el.0].parent = Some(host);
        if which == "before" {
            self.nodes.0[host.0].children.insert(0, el);
        } else {
            self.nodes.0[host.0].children.push(el);
        }
        self.log.add(Change::Added(host, el));
        self.unflatten(host);
        el
    }

    pub fn root(&self) -> NodeId {
        NodeId(0)
    }

    pub fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id.0]
    }

    pub fn create(&mut self, data: NodeData) -> NodeId {
        if let NodeData::Element(e) = &data {
            self.framed |= e.tag == "iframe";
            self.filmed |= matches!(e.tag.as_str(), "video" | "audio");
        }
        self.nodes.0.push(Node {
            parent: None,
            children: Vec::new(),
            data,
        });
        NodeId(self.nodes.len() - 1)
    }

    pub fn append(&mut self, parent: NodeId, child: NodeId) {
        let slots = self.before_slots(parent, child);
        self.nodes.0[child.0].parent = Some(parent);
        self.nodes.0[parent.0].children.push(child);
        self.log.add(Change::Added(parent, child));
        self.unflatten(parent);
        self.after_slots(slots);
    }

    /// Insert `child` into `parent` just before `before` (or at the end if
    /// `before` is not a child of `parent`).
    pub fn insert_before(&mut self, parent: NodeId, child: NodeId, before: NodeId) {
        let slots = self.before_slots(parent, child);
        self.log.add(Change::Added(parent, child));
        self.nodes.0[child.0].parent = Some(parent);
        let kids = &mut self.nodes.0[parent.0].children;
        // Nearly always it is the first one or one of the last.
        let place = match kids.first() == Some(&before) {
            true => Some(0),
            false => kids.iter().rposition(|&k| k == before),
        };
        match place {
            Some(i) => kids.insert(i, child),
            None => kids.push(child),
        }
        self.unflatten(parent);
        self.after_slots(slots);
    }

    /// Whether the document renders in quirks mode: no doctype, a broken one
    /// or one of the old ones the HTML standard lists. Old table-based sites
    /// rely on its rules.
    pub fn quirks_mode(&self) -> bool {
        if self.xhtml {
            return false;
        }
        let mut top = self.nodes[0].children.iter();
        let doctype = top.find_map(|n| match &self.node(*n).data {
            NodeData::Doctype(d) => Some((n, d)),
            _ => None,
        });
        doctype
            .is_none_or(|(n, d)| self.odd_doctypes.contains(n) || quirks::quirky(&quirks::parts(d)))
    }

    /// Set (or add) an attribute on an element. Used for live form
    /// state: a typed value, a ticked box, a chosen option.
    pub fn set_attr(&mut self, id: NodeId, name: &str, value: &str) {
        let slots = self.before_naming(id, name);
        if let NodeData::Element(el) = &mut self.nodes.0[id.0].data {
            let old = el.attr(name).map(str::to_string);
            let (node, name_) = (id, name.to_string());
            self.log.add(Change::Attr {
                node,
                name: name_,
                old,
            });
            match el.attrs.iter_mut().find(|(n, _)| n == name) {
                Some((_, v)) => *v = value.to_string(),
                None => el.attrs.push((name.to_string(), value.to_string())),
            }
            self.renamed(id, name);
        }
        self.after_slots(slots);
    }

    /// `designMode`: all of the page can be edited, or no longer.
    pub fn set_design(&mut self, on: bool) {
        if self.state.design != on {
            self.state.design = on;
            self.log.add(Change::All);
        }
    }

    /// Whether a box is ticked or a choice is made; `name` is the attribute
    /// that says how it begins (`checked` or `selected`).
    pub fn is_on(&self, id: NodeId, name: &str) -> bool {
        let begins = || self.element(id).is_some_and(|e| e.attr(name).is_some());
        (self.switched.get(&id).copied()).unwrap_or_else(begins)
    }

    /// Tick a box, make a choice, or take that back.
    pub fn switch(&mut self, id: NodeId, name: &str, on: bool) {
        let was = self.is_on(id, name);
        self.switched.insert(id, on);
        if was != on {
            self.log.add(Change::Attr {
                node: id,
                name: name.to_string(),
                old: was.then(String::new),
            });
        }
    }

    /// As it begins.
    pub fn unswitch(&mut self, id: NodeId, name: &str) {
        let begins = self.element(id).is_some_and(|e| e.attr(name).is_some());
        self.switch(id, name, begins);
        self.switched.remove(&id);
    }

    pub fn remove_attr(&mut self, id: NodeId, name: &str) {
        let slots = self.before_naming(id, name);
        if let NodeData::Element(el) = &mut self.nodes.0[id.0].data {
            let old = el.attr(name).map(str::to_string);
            let (node, name_) = (id, name.to_string());
            self.log.add(Change::Attr {
                node,
                name: name_,
                old,
            });
            el.attrs.retain(|(n, _)| n != name);
            self.renamed(id, name);
        }
        self.after_slots(slots);
    }

    /// An attribute has changed: it may be about slots.
    fn renamed(&mut self, id: NodeId, attr: &str) {
        if attr == "name" {
            self.unflatten(id);
        } else if attr == "slot" {
            if let Some(p) = self.parent(id) {
                self.unflatten(p);
            }
        }
    }

    /// Change what a text node or a comment says.
    pub fn set_text(&mut self, id: NodeId, text: &str) {
        if let NodeData::Text(t) | NodeData::Comment(t) = &mut self.nodes.0[id.0].data {
            text.clone_into(t);
            self.log.add(Change::Text(id));
        }
    }

    /// Say that an element is one of SVG, for instance.
    pub fn set_ns(&mut self, id: NodeId, ns: Ns) {
        if let NodeData::Element(el) = &mut self.nodes.0[id.0].data {
            el.ns = ns;
            self.log.add(Change::Other(id));
        }
    }

    /// More text at the end of a text node; false if it isn't one.
    pub(crate) fn add_text(&mut self, id: NodeId, text: &str) -> bool {
        let NodeData::Text(t) = &mut self.nodes.0[id.0].data else {
            return false;
        };
        t.push_str(text);
        self.log.add(Change::Text(id));
        true
    }

    /// Take over all nodes of `other`, after those there are; returns how
    /// much their numbers went up by.
    pub fn absorb(&mut self, other: Document) -> usize {
        let first = self.nodes.len();
        let up = |n: NodeId| NodeId(n.0 + first);
        self.framed |= other.framed;
        for mut n in other.nodes {
            n.parent = n.parent.map(up);
            n.children.iter_mut().for_each(|c| *c = up(*c));
            self.nodes.0.push(n);
        }
        let contents = other.contents.iter().map(|(t, f)| (up(*t), up(*f)));
        self.contents.extend(contents);
        self.odd_doctypes
            .extend(other.odd_doctypes.into_iter().map(up));
        first
    }

    /// Something about the node has changed that isn't in the tree.
    pub fn note(&mut self, id: NodeId) {
        self.log.add(Change::Other(id));
    }

    /// Replace an element's children with one text node (a `<textarea>`'s
    /// value). The old children stay in the arena, detached.
    pub fn set_text_children(&mut self, id: NodeId, text: &str) {
        let old = std::mem::take(&mut self.nodes.0[id.0].children);
        for c in old {
            self.nodes.0[c.0].parent = None;
            self.log.add(Change::Removed(id, c));
        }
        if !text.is_empty() {
            let t = self.create(NodeData::Text(text.to_string()));
            self.append(id, t);
        }
    }

    pub fn element(&self, id: NodeId) -> Option<&ElementData> {
        match &self.nodes.get(id.0)?.data {
            NodeData::Element(e) => Some(e),
            _ => None,
        }
    }

    pub fn tag(&self, id: NodeId) -> Option<&str> {
        self.element(id).map(|e| e.tag.as_str())
    }

    pub fn parent(&self, id: NodeId) -> Option<NodeId> {
        self.nodes.get(id.0)?.parent
    }

    /// Nearest element ancestor (not including `id` itself).
    pub fn parent_element(&self, id: NodeId) -> Option<NodeId> {
        let mut cur = self.parent(id);
        while let Some(p) = cur {
            if let Some(e) = self.element(p) {
                // The top of a tree of its own isn't an element.
                return (e.tag != FRAGMENT_TAG).then_some(p);
            }
            cur = self.parent(p);
        }
        None
    }

    /// `id` itself if it is an element, otherwise its parent element.
    pub fn element_or_parent(&self, id: NodeId) -> Option<NodeId> {
        if self.element(id).is_some() {
            Some(id)
        } else {
            self.parent_element(id)
        }
    }

    /// Element ancestors from the outermost (`html`) down to `id` inclusive.
    pub fn element_path(&self, id: NodeId) -> Vec<NodeId> {
        let mut path = Vec::new();
        let mut cur = self.element_or_parent(id);
        while let Some(n) = cur {
            path.push(n);
            cur = self.parent_element(n);
        }
        path.reverse();
        path
    }

    /// Drop everything nested deeper than `max` levels. The HTML parser
    /// already flattens deep markup; this does the same for trees built by
    /// page scripts, so styling and layout (which recurse) stay bounded.
    /// Returns whether anything was dropped.
    pub fn limit_depth(&mut self, max: usize) -> bool {
        if self
            .shallow
            .is_some_and(|(at, m)| m == max && !self.reshaped(at))
        {
            self.shallow = Some((self.log.mark(), max));
            return false;
        }
        let mut cut = false;
        let mut stack = vec![(self.root(), 0usize)];
        while let Some((n, depth)) = stack.pop() {
            if depth >= max {
                for c in std::mem::take(&mut self.nodes.0[n.0].children) {
                    self.nodes.0[c.0].parent = None;
                    self.log.add(Change::Removed(n, c));
                    cut = true;
                }
                continue;
            }
            for &c in &self.nodes[n.0].children {
                stack.push((c, depth + 1));
            }
        }
        self.shallow = Some((self.log.mark(), max));
        cut
    }

    /// Every node but what is in a `<template>`, which is only a stock of
    /// content for scripts, in document order, and what is in shadow trees.
    pub fn live_nodes(&self) -> Vec<NodeId> {
        let mut out = Vec::new();
        let mut stack = vec![self.root()];
        while let Some(n) = stack.pop() {
            out.push(n);
            if self.tag(n) != Some("template") {
                stack.extend(self.nodes[n.0].children.iter().rev());
                if let Some(r) = self.shadow_root(n) {
                    stack.extend(self.nodes[r.0].children.iter().rev());
                }
            }
        }
        out
    }

    /// All nodes in tree order (pre-order), starting at `from`.
    pub fn descendants(&self, from: NodeId) -> Vec<NodeId> {
        let mut out = Vec::new();
        let mut stack = vec![from];
        while let Some(n) = stack.pop() {
            out.push(n);
            for &c in self.nodes[n.0].children.iter().rev() {
                stack.push(c);
            }
        }
        out
    }

    pub fn get_element_by_id(&self, id: &str) -> Option<NodeId> {
        self.descendants(self.root())
            .into_iter()
            .find(|&n| self.element(n).and_then(|e| e.id()) == Some(id))
    }

    /// The element with this ID in the tree that `near` is in.
    pub fn get_in_tree(&self, near: NodeId, id: &str) -> Option<NodeId> {
        self.descendants(self.tree_root(near))
            .into_iter()
            .find(|&n| self.element(n).and_then(|e| e.id()) == Some(id))
    }

    /// Where links and forms open that don't say it themselves
    /// (`<base target>`).
    pub fn base_target(&self) -> Option<String> {
        let all = self.find_all("base").into_iter();
        let mut targets = all.filter_map(|b| self.element(b)?.attr("target"));
        targets.next().map(str::to_string)
    }

    pub fn document_element(&self) -> Option<NodeId> {
        self.nodes[0]
            .children
            .iter()
            .copied()
            .find(|&c| self.tag(c) == Some("html"))
    }

    /// The `<body>`, or the `<frameset>` in its place.
    pub fn body(&self) -> Option<NodeId> {
        let html = self.document_element()?;
        self.nodes[html.0]
            .children
            .iter()
            .copied()
            .find(|&c| matches!(self.tag(c), Some("body" | "frameset")))
    }

    pub fn text_content(&self, id: NodeId) -> String {
        let mut s = String::new();
        for n in self.descendants(id) {
            if let NodeData::Text(t) = &self.nodes[n.0].data {
                s.push_str(t);
            }
        }
        s
    }

    /// The `<summary>` a `<details>` is opened and closed with.
    pub fn first_summary(&self, details: NodeId) -> Option<NodeId> {
        self.nodes[details.0]
            .children
            .iter()
            .copied()
            .find(|&c| self.tag(c) == Some("summary"))
    }

    pub fn title(&self) -> Option<String> {
        let t = self.find_first("title")?;
        let text = self.text_content(t);
        let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if collapsed.is_empty() {
            None
        } else {
            Some(collapsed)
        }
    }

    /// Short label such as `div#main.card.wide`.
    pub fn label(&self, id: NodeId) -> String {
        match &self.nodes[id.0].data {
            NodeData::Element(e) => {
                let mut s = e.tag.clone();
                if let Some(i) = e.id() {
                    let _ = write!(s, "#{i}");
                }
                for c in e.classes() {
                    let _ = write!(s, ".{c}");
                }
                s
            }
            NodeData::Text(_) => "#text".into(),
            NodeData::Comment(_) => "#comment".into(),
            NodeData::Doctype(_) => "#doctype".into(),
            NodeData::Document => "#document".into(),
        }
    }

    /// The element's start tag as it would appear in markup, e.g.
    /// `<a class="nav" href="about.html">`.
    pub fn start_tag(&self, id: NodeId) -> String {
        match self.element(id) {
            Some(e) => {
                let mut s = format!("<{}", e.tag);
                for (n, v) in &e.attrs {
                    if v.is_empty() {
                        let _ = write!(s, " {n}");
                    } else {
                        let _ = write!(s, " {n}=\"{}\"", v.replace('"', "&quot;"));
                    }
                }
                s.push('>');
                s
            }
            None => self.label(id),
        }
    }

    /// Take `id` out of its parent (it stays in the arena, detached).
    pub fn detach(&mut self, id: NodeId) {
        if let Some(p) = self.nodes[id.0].parent {
            let slots = self.before_slots(p, id);
            self.nodes.0[id.0].parent = None;
            self.nodes.0[p.0].children.retain(|&c| c != id);
            self.log.add(Change::Removed(p, id));
            self.unflatten(p);
            self.after_slots(slots);
            // What isn't on the page any more isn't open over it.
            for i in (0..self.top.len()).rev() {
                let mut cur = Some(self.top[i].node);
                while cur.is_some() && cur != Some(id) {
                    cur = self.parent(cur.unwrap_or(id));
                }
                if cur.is_some() {
                    self.top.remove(i);
                }
            }
        }
    }

    /// Move all that is in `from` to the end of `to`. One by one it would
    /// take very long where there is much.
    pub(crate) fn move_children(&mut self, from: NodeId, to: NodeId) {
        if self.has_shadows() || !self.top.is_empty() {
            for c in self.node(from).children.clone() {
                self.detach(c);
                self.append(to, c);
            }
            return;
        }
        let all = std::mem::take(&mut self.nodes.0[from.0].children);
        for &c in &all {
            self.log.add(Change::Removed(from, c));
            self.nodes.0[c.0].parent = Some(to);
            self.log.add(Change::Added(to, c));
        }
        self.nodes.0[to.0].children.extend(all);
    }

    /// Whether `a` is `b` or one of its ancestors.
    pub fn contains(&self, a: NodeId, b: NodeId) -> bool {
        let mut cur = Some(b);
        while let Some(n) = cur {
            if n == a {
                return true;
            }
            cur = self.parent(n);
        }
        false
    }

    /// A copy of a node, with all it contains if `deep`, not yet in the tree.
    /// The tree of what is in `template`, made if it has none yet.
    pub fn content_of(&mut self, template: NodeId) -> NodeId {
        if let Some(&f) = self.contents.get(&template) {
            return f;
        }
        let f = self.create(NodeData::Element(ElementData {
            tag: FRAGMENT_TAG.into(),
            attrs: Vec::new(),
            ns: Ns::Html,
        }));
        self.contents.insert(template, f);
        self.stocks.insert(f);
        f
    }

    /// Take what a parsed page has in its `<template>`s out of the page.
    pub fn stock_templates(&mut self) {
        for t in 0..self.nodes.len() {
            let t = NodeId(t);
            let is = |e: &ElementData| e.tag == "template" && e.ns == Ns::Html;
            if self.element(t).is_some_and(is) && !self.node(t).children.is_empty() {
                let f = self.content_of(t);
                self.move_children(t, f);
            }
        }
    }

    pub fn duplicate(&mut self, id: NodeId, deep: bool) -> NodeId {
        let copy = |doc: &mut Document, id: NodeId| {
            let data = doc.node(id).data.clone();
            let new = doc.create(data);
            // A copy of a box that is ticked is ticked.
            let on = doc.switched.get(&id).copied();
            if let Some(on) = on.filter(|_| doc.tag(id) == Some("input")) {
                doc.switched.insert(new, on);
            }
            if doc.scripts_run.contains(&id) {
                doc.scripts_run.insert(new);
            }
            new
        };
        let top = copy(self, id);
        let mut todo = if deep { vec![(id, top)] } else { Vec::new() };
        if !deep && self.has_shadows() {
            todo.extend(self.copy_shadow(None, id, top, false));
        }
        while let Some((from, to)) = todo.pop() {
            if let Some(&f) = self.contents.get(&from) {
                let new = self.content_of(to);
                todo.push((f, new));
            }
            if self.has_shadows() {
                todo.extend(self.copy_shadow(None, from, to, false));
            }
            for child in self.node(from).children.clone() {
                // `::before` and `::after` are made anew where needed.
                if self.is_generated(child) {
                    continue;
                }
                let new = copy(self, child);
                self.append(to, new);
                todo.push((child, new));
            }
        }
        top
    }

    /// Copy `node` and its subtree from `src` into this document (detached);
    /// returns the copy's id.
    pub fn import(&mut self, src: &Document, node: NodeId) -> NodeId {
        let root = self.create(src.node(node).data.clone());
        // Not recursive: a script can build a tree of any depth.
        let mut todo = vec![(node, root)];
        while let Some((from, to)) = todo.pop() {
            // A script that is not to run stays so.
            if src.scripts_run.contains(&from) {
                self.scripts_run.insert(to);
            }
            if let Some(&f) = src.contents.get(&from) {
                let new = self.content_of(to);
                todo.push((f, new));
            }
            todo.extend(self.copy_shadow(Some(src), from, to, true));
            for &c in &src.node(from).children {
                if src.is_generated(c) {
                    continue;
                }
                let copy = self.create(src.node(c).data.clone());
                self.append(to, copy);
                todo.push((c, copy));
            }
        }
        root
    }

    /// Serialize the children of `id` as HTML (`innerHTML`).
    pub fn inner_html(&self, id: NodeId) -> String {
        let mut out = String::new();
        let from = self.contents.get(&id).unwrap_or(&id);
        for &c in &self.nodes[from.0].children {
            self.serialize_into(c, &mut out, 0);
        }
        out
    }

    /// Serialize `id` itself as HTML (`outerHTML`).
    pub fn outer_html(&self, id: NodeId) -> String {
        let mut out = String::new();
        self.serialize_into(id, &mut out, 0);
        out
    }

    fn serialize_into(&self, id: NodeId, out: &mut String, depth: usize) {
        if self.is_generated(id) || depth > 1000 {
            return;
        }
        match &self.nodes[id.0].data {
            NodeData::Document => {
                for &c in &self.nodes[id.0].children {
                    self.serialize_into(c, out, depth + 1);
                }
            }
            NodeData::Doctype(d) => {
                let _ = write!(out, "<!DOCTYPE {d}>");
            }
            NodeData::Comment(c) => {
                let _ = write!(out, "<!--{c}-->");
            }
            NodeData::Text(t) => {
                let raw = self
                    .parent(id)
                    .and_then(|p| self.element(p))
                    .is_some_and(|e| {
                        let t = e.tag.as_str();
                        let raw =
                            matches!(t, "script" | "style") || (t == "noscript" && self.scripting);
                        raw && e.ns == Ns::Html
                    });
                if raw {
                    out.push_str(t);
                } else {
                    out.push_str(
                        &t.replace('&', "&amp;")
                            .replace('<', "&lt;")
                            .replace('>', "&gt;")
                            .replace('\u{a0}', "&nbsp;"),
                    );
                }
            }
            NodeData::Element(e) => {
                let tag = foreign::element_name(e.ns, &e.tag);
                out.push('<');
                out.push_str(tag);
                for (n, v) in &e.attrs {
                    let n = foreign::attribute_name(e.ns, n);
                    let _ = write!(
                        out,
                        " {n}=\"{}\"",
                        v.replace('&', "&amp;").replace('"', "&quot;")
                    );
                }
                out.push('>');
                if e.ns == Ns::Html && is_void(tag) {
                    return;
                }
                let from = self.contents.get(&id).unwrap_or(&id);
                for &c in &self.nodes[from.0].children {
                    self.serialize_into(c, out, depth + 1);
                }
                let _ = write!(out, "</{tag}>");
            }
        }
    }

    /// Indented outline of the tree, used by tests and `--dump-tree`.
    pub fn dump(&self) -> String {
        let mut out = String::new();
        self.dump_into(self.root(), 0, &mut out);
        out
    }

    fn dump_into(&self, id: NodeId, depth: usize, out: &mut String) {
        let indent = "  ".repeat(depth);
        match &self.nodes[id.0].data {
            NodeData::Document => {}
            NodeData::Doctype(d) => {
                let _ = writeln!(out, "{indent}<!DOCTYPE {d}>");
            }
            NodeData::Element(_) => {
                let _ = writeln!(out, "{indent}{}", self.start_tag(id));
            }
            NodeData::Text(t) => {
                let _ = writeln!(out, "{indent}\"{}\"", t.escape_debug());
            }
            NodeData::Comment(c) => {
                let _ = writeln!(out, "{indent}<!--{c}-->");
            }
        }
        let child_depth = if id == self.root() { depth } else { depth + 1 };
        for &c in &self.nodes[id.0].children {
            self.dump_into(c, child_depth, out);
        }
    }
}
