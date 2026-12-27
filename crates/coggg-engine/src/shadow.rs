//! Shadow trees: what a component keeps for itself, shown in place of what
//! the page put into its element, and slots, where that shows after all.
//!
//! The *flat* tree is what is styled and laid out: the content of the shadow
//! tree under its host, and under each slot what is assigned to it.

use crate::dom::{Document, ElementData, NodeData, NodeId, Ns, FRAGMENT_TAG};
use std::collections::HashMap;
use std::collections::HashSet;
use std::sync::{Arc, Mutex};

/// The shadow tree of an element.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shadow {
    pub root: Option<NodeId>,
    /// Scripts outside can get at it.
    pub open: bool,
    pub delegates_focus: bool,
    /// Scripts say what goes into which slot.
    pub manual: bool,
    pub clonable: bool,
    pub serializable: bool,
    /// It came with the page's HTML and waits for its script.
    pub declared: bool,
}

/// All shadow trees of a document.
#[derive(Debug, Default)]
pub struct Shadows {
    pub of: HashMap<NodeId, Shadow>,
    /// The host of each root.
    pub hosts: HashMap<NodeId, NodeId>,
    /// For slots that are filled by hand: what a script gave them.
    pub given: HashMap<NodeId, Vec<NodeId>>,
    /// Style sheets a script gave a root (or the document), by their text.
    pub adopted: HashMap<NodeId, Vec<Arc<str>>>,
    /// Worked out when it is asked for, and forgotten with each change.
    flat: Mutex<HashMap<NodeId, Arc<Flat>>>,
    /// The states that components say they are in, for `:state()`.
    pub states: HashMap<NodeId, std::collections::HashSet<String>>,
    /// Elements that a script made as components of another name (`is`).
    pub named: std::collections::HashSet<NodeId>,
    /// Scripts are told when what is in a slot changes.
    pub watched: bool,
    /// The slots whose content has changed since they were told.
    signals: Vec<NodeId>,
}

impl Clone for Shadows {
    fn clone(&self) -> Shadows {
        Shadows {
            of: self.of.clone(),
            hosts: self.hosts.clone(),
            given: self.given.clone(),
            adopted: self.adopted.clone(),
            states: self.states.clone(),
            named: self.named.clone(),
            ..Shadows::default()
        }
    }
}

/// How one host and its shadow tree are put together.
#[derive(Debug, Default, PartialEq)]
struct Flat {
    /// What is shown in the host.
    children: Vec<NodeId>,
    /// What is in each slot that isn't empty.
    slots: HashMap<NodeId, Vec<NodeId>>,
    /// The slot of each node that is in one.
    slot: HashMap<NodeId, NodeId>,
    /// The first slot of each name.
    names: HashMap<String, NodeId>,
}

/// How a host was put together before something changed.
pub(crate) struct Before(NodeId, Arc<Flat>);

/// Elements that can have a shadow tree, besides those of components.
const HOSTS: [&str; 18] = [
    "article",
    "aside",
    "blockquote",
    "body",
    "div",
    "footer",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "main",
    "nav",
    "p",
    "section",
    "span",
];

pub fn can_be_host(tag: &str) -> bool {
    HOSTS.contains(&tag) || tag.contains('-')
}

impl Document {
    /// Whether there are shadow trees at all: most pages have none.
    pub fn has_shadows(&self) -> bool {
        !self.shadows.of.is_empty()
    }

    /// The host of the shadow tree that a node is in.
    fn around(&self, id: NodeId) -> Option<NodeId> {
        self.host_of(self.tree_root(id))
    }

    /// What is in `parent` has changed.
    pub(crate) fn unflatten(&mut self, parent: NodeId) {
        if self.has_shadows() {
            let host = self.around(parent);
            let flat = self.shadows.flat.get_mut();
            let flat = flat.unwrap_or_else(|e| e.into_inner());
            flat.remove(&parent);
            if let Some(h) = host {
                flat.remove(&h);
            }
        }
    }

    /// The slots whose content has changed since the last time.
    pub fn slot_changes(&mut self) -> Vec<NodeId> {
        std::mem::take(&mut self.shadows.signals)
    }

    fn signal(&mut self, slot: NodeId) {
        if !self.shadows.signals.contains(&slot) {
            self.shadows.signals.push(slot);
        }
    }

    /// `child` is about to come into `parent` or to leave it: the slots this
    /// is about are told. Returns what is to be compared afterwards.
    pub(crate) fn before_slots(&mut self, parent: NodeId, child: NodeId) -> Option<Before> {
        if !self.shadows.watched {
            return None;
        }
        if let Some(f) = self.flat(parent) {
            let slot = match &self.node(child).data {
                NodeData::Element(e) => f.names.get(e.attr("slot").unwrap_or("")).copied(),
                NodeData::Text(_) => f.names.get("").copied(),
                _ => None,
            };
            let manual = self.shadows.of.get(&parent).is_some_and(|s| s.manual);
            let slot = if manual {
                f.slot.get(&child).copied()
            } else {
                slot
            };
            if let Some(s) = slot {
                self.signal(s);
            }
        }
        let host = self.around(parent)?;
        if self.tag(parent) == Some("slot") && self.assigned(parent).is_empty() {
            self.signal(parent);
        }
        let slots = |d: &Document| {
            let all = d.descendants(child).into_iter();
            let mut all = all.filter(|n| d.tag(*n) == Some("slot"));
            all.next().is_some()
        };
        if slots(self) {
            Some(Before(host, self.flat(host)?))
        } else {
            None
        }
    }

    /// Slots have come or gone, or have other names.
    pub(crate) fn after_slots(&mut self, before: Option<Before>) {
        let Some(Before(host, was)) = before else {
            return;
        };
        let Some(now) = self.flat(host) else { return };
        let mut changed: Vec<NodeId> = (now.slots.iter())
            .filter(|(s, all)| was.slots.get(s) != Some(all))
            .map(|(s, _)| *s)
            .collect();
        changed.extend(was.slots.keys().filter(|s| !now.slots.contains_key(s)));
        let root = self.shadow_root(host);
        let order = root.map(|r| self.descendants(r)).unwrap_or_default();
        changed.sort_by_key(|s| order.iter().position(|n| n == s));
        for s in changed {
            self.signal(s);
        }
    }

    /// The attribute `slot` or `name` of an element is about to change.
    pub(crate) fn before_naming(&mut self, id: NodeId, attr: &str) -> Option<Before> {
        if !self.shadows.watched || !self.has_shadows() {
            return None;
        }
        let host = match attr {
            "slot" => self.parent(id).filter(|p| self.shadow_root(*p).is_some())?,
            "name" if self.tag(id) == Some("slot") => self.around(id)?,
            _ => return None,
        };
        Some(Before(host, self.flat(host)?))
    }

    /// Give `host` a shadow tree; returns its root.
    pub fn attach_shadow(&mut self, host: NodeId, shadow: Shadow) -> NodeId {
        let root = self.create(NodeData::Element(ElementData {
            tag: FRAGMENT_TAG.into(),
            attrs: Vec::new(),
            ns: Ns::Html,
        }));
        let shadow = Shadow {
            root: Some(root),
            ..shadow
        };
        self.shadows.of.insert(host, shadow);
        self.shadows.hosts.insert(root, host);
        self.note(host);
        self.unflatten(host);
        root
    }

    pub fn shadow_root(&self, host: NodeId) -> Option<NodeId> {
        self.shadows.of.get(&host)?.root
    }

    /// The element whose shadow tree `root` is.
    pub fn host_of(&self, root: NodeId) -> Option<NodeId> {
        self.shadows.hosts.get(&root).copied()
    }

    /// The top of the tree a node is in.
    pub fn tree_root(&self, id: NodeId) -> NodeId {
        let mut at = id;
        while let Some(p) = self.nodes[at.0].parent {
            at = p;
        }
        at
    }

    /// The shadow tree a node is in, if it is in one.
    pub fn scope_of(&self, id: NodeId) -> Option<NodeId> {
        if !self.has_shadows() {
            return None;
        }
        Some(self.tree_root(id)).filter(|r| self.shadows.hosts.contains_key(r))
    }

    /// How many shadow trees a tree is in: 0 for the page's own.
    pub fn scope_depth(&self, scope: Option<NodeId>) -> u32 {
        let mut n = 0;
        let mut at = scope;
        while let Some(r) = at {
            n += 1;
            at = self.host_of(r).and_then(|h| self.scope_of(h));
        }
        n
    }

    fn flat(&self, host: NodeId) -> Option<Arc<Flat>> {
        let shadow = self.shadows.of.get(&host)?;
        let mut known = self.shadows.flat.lock().unwrap_or_else(|e| e.into_inner());
        let made = known.entry(host);
        Some(
            made.or_insert_with(|| Arc::new(self.flatten(host, shadow)))
                .clone(),
        )
    }

    fn flatten(&self, host: NodeId, shadow: &Shadow) -> Flat {
        let mut f = Flat::default();
        let Some(root) = shadow.root else { return f };
        let light = &self.node(host).children;
        let content = &self.node(root).children;
        // What the style generates stays around the shadow's content.
        f.children = self.around_made(host, content);
        let slots = self.descendants(root).into_iter();
        let slots: Vec<NodeId> = slots.filter(|n| self.tag(*n) == Some("slot")).collect();
        if shadow.manual {
            for s in &slots {
                for n in self.shadows.given.get(s).into_iter().flatten() {
                    if self.parent(*n) == Some(host) && !f.slot.contains_key(n) {
                        f.slot.insert(*n, *s);
                        f.slots.entry(*s).or_default().push(*n);
                    }
                }
            }
        } else {
            for s in &slots {
                let name = self.element(*s).and_then(|e| e.attr("name")).unwrap_or("");
                if !f.names.contains_key(name) {
                    f.names.insert(name.to_string(), *s);
                }
            }
            for c in light.iter().filter(|c| self.generated(**c).is_none()) {
                let name = match &self.node(*c).data {
                    NodeData::Element(e) => e.attr("slot").unwrap_or(""),
                    NodeData::Text(_) => "",
                    _ => continue,
                };
                if let Some(s) = f.names.get(name) {
                    f.slot.insert(*c, *s);
                    f.slots.entry(*s).or_default().push(*c);
                }
            }
        }
        f
    }

    /// `content` with what the style generates in `parent` around it.
    fn around_made(&self, parent: NodeId, content: &[NodeId]) -> Vec<NodeId> {
        let own = &self.node(parent).children;
        let first = |c: &&NodeId| self.generated_pseudo(**c) == Some("before");
        let mut all: Vec<NodeId> = own.iter().filter(first).copied().collect();
        all.extend(content);
        let last = |c: &&NodeId| self.generated(**c).is_some() && !first(c);
        all.extend(own.iter().filter(last));
        all
    }

    /// What is shown in a node, in order.
    pub fn flat_children(&self, id: NodeId) -> std::borrow::Cow<'_, [NodeId]> {
        if self.has_shadows() {
            if let Some(f) = self.flat(id) {
                return f.children.clone().into();
            }
            if self.tag(id) == Some("slot") {
                let assigned = self.assigned(id);
                if !assigned.is_empty() {
                    return self.around_made(id, &assigned).into();
                }
            }
        }
        (&self.node(id).children[..]).into()
    }

    /// The element a node is shown in; `None` at the top, and for what isn't
    /// shown.
    pub fn flat_parent(&self, id: NodeId) -> Option<NodeId> {
        if !self.has_shadows() {
            return self.parent_element(id);
        }
        let parent = self.parent(id)?;
        if let Some(host) = self.host_of(parent) {
            return Some(host);
        }
        if self.generated(id).is_none() {
            if self.shadows.of.contains_key(&parent) {
                return self.slot_of(id);
            }
            if self.tag(parent) == Some("slot") && !self.assigned(parent).is_empty() {
                return None;
            }
        }
        self.parent_element(id)
    }

    /// Whether a node is left out of what is shown: it is in a component's
    /// element but in none of its slots, or in a slot that has other content.
    pub fn is_left_out(&self, id: NodeId) -> bool {
        self.has_shadows() && self.flat_parent(id).is_none() && self.parent_element(id).is_some()
    }

    /// The slot a node is in, for what is in a component's element.
    pub fn slot_of(&self, id: NodeId) -> Option<NodeId> {
        if !self.has_shadows() {
            return None;
        }
        self.flat(self.parent(id)?)?.slot.get(&id).copied()
    }

    /// What is assigned to a slot.
    pub fn assigned(&self, slot: NodeId) -> Vec<NodeId> {
        if !self.has_shadows() {
            return Vec::new();
        }
        let flat = self.around(slot).and_then(|h| self.flat(h));
        flat.and_then(|f| f.slots.get(&slot).cloned())
            .unwrap_or_default()
    }

    /// Say what is in a slot, where scripts do that.
    pub fn assign(&mut self, slot: NodeId, nodes: Vec<NodeId>) {
        let before = (self.around(slot)).and_then(|h| Some(Before(h, self.flat(h)?)));
        // Each is in one slot only.
        for all in self.shadows.given.values_mut() {
            all.retain(|n| !nodes.contains(n));
        }
        let hosts: Vec<NodeId> = nodes.iter().filter_map(|n| self.parent(*n)).collect();
        self.shadows.given.insert(slot, nodes);
        self.note(slot);
        self.unflatten(slot);
        for h in hosts {
            self.unflatten(h);
        }
        if self.shadows.watched {
            self.after_slots(before);
        }
    }

    /// Everything that is shown at or under `from`, in order.
    pub fn flat_descendants(&self, from: NodeId) -> Vec<NodeId> {
        if !self.has_shadows() {
            return self.descendants(from);
        }
        let mut out = Vec::new();
        let mut stack = vec![from];
        while let Some(n) = stack.pop() {
            out.push(n);
            stack.extend(self.flat_children(n).iter().rev());
        }
        out
    }

    /// Every node at or under one of `from`, each once, however they are in
    /// one another.
    pub(crate) fn flat_under(&self, from: impl IntoIterator<Item = NodeId>) -> HashSet<NodeId> {
        let mut out = HashSet::new();
        let mut stack = Vec::new();
        for n in from {
            stack.push(n);
            while let Some(n) = stack.pop() {
                if !out.insert(n) {
                    continue;
                }
                if self.has_shadows() {
                    stack.extend(self.flat_children(n).iter());
                } else {
                    stack.extend(self.nodes[n.0].children.iter());
                }
            }
        }
        out
    }

    /// Every node at or under one of `from`, each once, with what is in
    /// shadow trees.
    pub(crate) fn whole_of(&self, from: impl IntoIterator<Item = NodeId>) -> HashSet<NodeId> {
        let mut out = HashSet::new();
        let mut stack = Vec::new();
        for n in from {
            stack.push(n);
            while let Some(n) = stack.pop() {
                if !out.insert(n) {
                    continue;
                }
                stack.extend(self.nodes[n.0].children.iter());
                if let Some(r) = self.shadow_root(n) {
                    stack.extend(self.nodes[r.0].children.iter());
                }
            }
        }
        out
    }

    /// Every node at or under `from`, with what is in shadow trees: that of
    /// an element comes before what is in the element.
    pub fn whole(&self, from: NodeId) -> Vec<NodeId> {
        if !self.has_shadows() {
            return self.descendants(from);
        }
        let mut out = Vec::new();
        let mut stack = vec![from];
        while let Some(n) = stack.pop() {
            out.push(n);
            stack.extend(self.nodes[n.0].children.iter().rev());
            if let Some(r) = self.shadow_root(n) {
                stack.extend(self.nodes[r.0].children.iter().rev());
            }
        }
        out
    }

    /// `<template shadowrootmode>`: shadow trees written in the page, or in
    /// what is under `from`.
    pub fn declare_shadows(&mut self, from: Option<NodeId>) {
        let mode = |doc: &Document, n: NodeId| {
            let e = doc.element(n).filter(|e| e.tag == "template")?;
            let m = e.attr("shadowrootmode")?;
            let is = |w| m.eq_ignore_ascii_case(w);
            (is("open") || is("closed")).then(|| is("open"))
        };
        let all: Vec<NodeId> = match from {
            None => (0..self.nodes.len()).map(NodeId).collect(),
            Some(top) => {
                let mut out = Vec::new();
                let mut stack = vec![top];
                while let Some(n) = stack.pop() {
                    out.push(n);
                    stack.extend(self.nodes[n.0].children.iter().rev());
                    stack.extend(self.contents.get(&n));
                }
                out
            }
        };
        for t in all {
            let Some(open) = mode(self, t) else { continue };
            let Some(host) = self.parent_element(t) else {
                continue;
            };
            let fits = self.tag(host).is_some_and(can_be_host);
            if !fits || self.shadow_root(host).is_some() {
                continue;
            }
            let Some(e) = self.element(t) else { continue };
            let has = |n: &str| e.attr(n).is_some();
            let shadow = Shadow {
                open,
                delegates_focus: has("shadowrootdelegatesfocus"),
                manual: (e.attr("shadowrootslotassignment"))
                    .is_some_and(|m| m.eq_ignore_ascii_case("manual")),
                clonable: has("shadowrootclonable"),
                serializable: has("shadowrootserializable"),
                declared: true,
                ..Shadow::default()
            };
            let root = self.attach_shadow(host, shadow);
            let inside = self.contents.get(&t).copied().unwrap_or(t);
            self.move_children(inside, root);
            self.detach(t);
        }
    }

    /// Give `to`, a copy of `from`, a copy of its shadow tree if it may be
    /// copied. Returns the two roots.
    pub(crate) fn copy_shadow(
        &mut self,
        src: Option<&Document>,
        from: NodeId,
        to: NodeId,
        any: bool,
    ) -> Option<(NodeId, NodeId)> {
        let shadow = src.unwrap_or(self).shadows.of.get(&from)?;
        let shadow = Some(shadow).filter(|s| s.clonable || any)?.clone();
        let old = shadow.root?;
        let new = self.attach_shadow(
            to,
            Shadow {
                declared: any && shadow.declared,
                ..shadow
            },
        );
        Some((old, new))
    }
}
