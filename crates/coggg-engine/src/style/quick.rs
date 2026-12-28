//! Styling again only what a change can have an effect on (4.0).
//!
//! The changes a document has noted say which elements may match other rules
//! ([`super::reach`]). Those are styled again, parents first; where that
//! gives an element another style, what is in it follows, as far as styles
//! go on changing. The result is the same as that of [`super::cascade`],
//! which `COGGG_CHECK_QUICK=1` makes sure of each time.

use super::reach::{Far, Reach};
use super::*;
use crate::changes::Change;
use crate::dom::DynamicState;
use std::collections::{BTreeMap, HashMap, HashSet};

/// What styles depend on besides the tree and the style sheets.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Around {
    state: DynamicState,
    /// The elements under the pointer, pressed and with the focus, each with
    /// all it is in: those can be moved elsewhere.
    chains: [Vec<NodeId>; 3],
    top: Vec<crate::top::Shown>,
    full: Option<NodeId>,
    indeterminate: HashSet<NodeId>,
    errors: HashMap<NodeId, String>,
    defined: usize,
    picked: usize,
    /// Style sheets a script turned off.
    pub off: HashSet<NodeId>,
}

impl Around {
    pub fn of(doc: &Document) -> Around {
        let chain = |n: Option<NodeId>| {
            let mut out = Vec::new();
            let mut at = n;
            while let Some(n) = at {
                out.push(n);
                at = doc.flat_parent(n);
            }
            out
        };
        let s = &doc.state;
        Around {
            chains: [chain(s.hover), chain(s.active), chain(s.focus)],
            state: s.clone(),
            top: doc.top.clone(),
            full: doc.full,
            indeterminate: doc.indeterminate.clone(),
            errors: doc.custom_errors.clone(),
            defined: doc.custom_elements.len(),
            picked: doc.picked.values().map(Vec::len).sum(),
            off: doc.sheets_off.clone(),
        }
    }
}

/// Attributes that give an element one of the states `Reach::state` is about.
const STATES: &[&str] = &[
    "href",
    "type",
    "checked",
    "selected",
    "disabled",
    "required",
    "placeholder",
    "value",
    "readonly",
    "contenteditable",
    "open",
];

/// Those with a say in whether a form is filled in right.
const FORMS: &[&str] = &[
    "type",
    "value",
    "checked",
    "selected",
    "disabled",
    "required",
    "readonly",
    "min",
    "max",
    "step",
    "pattern",
    "minlength",
    "maxlength",
    "multiple",
    "form",
    "name",
    "id",
];

fn in_forms(tag: &str) -> bool {
    matches!(
        tag,
        "form"
            | "fieldset"
            | "input"
            | "select"
            | "textarea"
            | "button"
            | "option"
            | "optgroup"
            | "datalist"
            | "output"
            | "object"
            | "progress"
    )
}

/// The elements to be styled again.
struct Due<'a> {
    doc: &'a Document,
    reach: &'a Reach,
    /// By themselves.
    own: HashSet<NodeId>,
    /// With all that is in them.
    below: HashSet<NodeId>,
    /// Taken out of the page.
    gone: Vec<NodeId>,
    /// Components whose content is put together anew.
    hosts: HashSet<NodeId>,
    /// They have come to where they are: others hand down to them.
    came: HashSet<NodeId>,
    /// Whose children are others now: looked at.
    parents: HashSet<NodeId>,
}

impl Due<'_> {
    /// The element whose content `n` is in, as things are shown.
    fn holder(&self, n: NodeId) -> Option<NodeId> {
        let p = self.doc.parent(n)?;
        Some(self.doc.host_of(p).unwrap_or(p))
    }

    /// Something about `n` has changed that rules reach this far from.
    fn far(&mut self, n: NodeId, far: Far) {
        if far.none() {
            return;
        }
        let root = self.doc.root();
        if far.has(Far::PAGE) {
            self.below.insert(root);
            return;
        }
        if far.has(Far::OWN) {
            self.own.insert(n);
        }
        if far.has(Far::BELOW) {
            self.below.insert(n);
        }
        if far.has(Far::BESIDE) {
            let p = self.holder(n).unwrap_or(root);
            self.below.insert(p);
        }
        if far.has(Far::ABOVE) {
            let mut at = Some(n);
            while let Some(a) = at {
                self.own.insert(a);
                at = self.holder(a);
            }
        }
    }

    /// `dir=auto` goes by the text that is in an element.
    fn text_ways(&mut self, n: NodeId) {
        let mut at = Some(n);
        while let Some(a) = at {
            if let Some(e) = self.doc.element(a) {
                let auto = e
                    .attr("dir")
                    .is_some_and(|d| d.trim().eq_ignore_ascii_case("auto"));
                if auto || (e.tag == "bdi" && e.attr("dir").is_none()) {
                    self.below.insert(a);
                }
            }
            at = self.holder(a);
        }
    }

    /// What is in slots around `n` may be shown elsewhere now, or not at all.
    fn component(&mut self, n: NodeId) {
        let mut at = Some(n);
        while let Some(a) = at {
            if self.doc.shadow_root(a).is_some() {
                self.below.insert(a);
                self.hosts.insert(a);
            }
            at = self.holder(a);
        }
    }

    fn forms(&mut self) {
        let far = self.reach.form;
        if !far.none() {
            for (i, n) in self.doc.nodes.iter().enumerate() {
                if matches!(&n.data, NodeData::Element(e) if in_forms(&e.tag)) {
                    self.far(NodeId(i), far);
                }
            }
        }
    }

    fn attr(&mut self, n: NodeId, name: &str, old: Option<&str>) -> bool {
        let Some(e) = self.doc.element(n) else {
            return false;
        };
        let new = e.attr(name);
        // A box that is ticked says so nowhere in its attributes.
        let switched = matches!(name, "checked" | "selected") && self.doc.switched.contains_key(&n);
        if new == old && !switched {
            return false;
        }
        self.own.insert(n);
        let r = self.reach;
        let mut far = r.attr(name);
        match name {
            "class" => {
                let list = |t: Option<&str>| -> HashSet<String> {
                    let t = t.unwrap_or("").split_ascii_whitespace();
                    t.map(str::to_string).collect()
                };
                let (a, b) = (list(old), list(new));
                for c in a.symmetric_difference(&b) {
                    far |= r.class(c);
                }
            }
            "id" => {
                far |= r.id(old.unwrap_or("")) | r.id(new.unwrap_or(""));
                far |= r.target;
            }
            "slot" | "name" | "exportparts" if self.doc.has_shadows() => {
                let p = self.holder(n).unwrap_or(n);
                self.component(p);
            }
            // Cells go by what their table says.
            "cellpadding" | "border" | "bordercolor" if e.tag == "table" => far |= Far::BELOW,
            "disabled" if e.tag == "fieldset" => far |= Far::BELOW,
            "contenteditable" => far |= Far::BELOW,
            "dir" | "value" => self.text_ways(n),
            _ => {}
        }
        if STATES.contains(&name) {
            far |= r.state;
            if name == "disabled" && !r.has.none() {
                far |= r.state;
            }
        }
        self.far(n, far);
        FORMS.contains(&name) && in_forms(self.doc.tag(n).unwrap_or(""))
    }

    /// Something came into `parent` or left it.
    fn moved(&mut self, parent: NodeId) {
        if !self.parents.insert(parent) {
            return;
        }
        let r = self.reach;
        self.far(parent, r.empty);
        self.far(parent, r.has);
        if r.siblings || r.place.has(Far::BELOW) || r.place.has(Far::BESIDE) {
            self.below
                .insert(self.doc.host_of(parent).unwrap_or(parent));
        } else if r.place.has(Far::OWN) {
            self.own.extend(self.doc.node(parent).children.iter());
        }
        if r.place.has(Far::ABOVE) || r.place.has(Far::PAGE) {
            self.far(parent, r.place);
        }
        self.text_ways(parent);
        if self.doc.has_shadows() {
            self.component(parent);
        }
    }

    fn states(&mut self, old: &Around, new: &Around) {
        let r = self.reach;
        let fars = [r.hover, r.active, r.within];
        for ((x, y), far) in old.chains.iter().zip(&new.chains).zip(fars) {
            if x != y && !far.none() {
                let only = |a: &[NodeId], b: &[NodeId]| -> Vec<NodeId> {
                    a.iter().filter(|n| !b.contains(n)).copied().collect()
                };
                for n in only(x, y).into_iter().chain(only(y, x)) {
                    self.far(n, far);
                }
            }
        }
        let (a, b) = (&old.state, &new.state);
        if (a.focus, a.focus_visible) != (b.focus, b.focus_visible) {
            for n in [a.focus, b.focus].into_iter().flatten() {
                let mut at = Some(n);
                while let Some(n) = at {
                    self.far(n, r.focus);
                    at = self.doc.scope_of(n).and_then(|t| self.doc.host_of(t));
                }
            }
        }
        if a.target != b.target && !r.target.none() {
            for t in [&a.target, &b.target].into_iter().flatten() {
                for i in 0..self.doc.nodes.len() {
                    let n = NodeId(i);
                    if self.doc.element(n).is_some_and(|e| e.id() == Some(t)) {
                        self.far(n, r.target);
                    }
                }
            }
        }
        if old.top != new.top || old.full != new.full {
            let all = old.top.iter().chain(&new.top).map(|s| s.node);
            for n in all.chain(old.full).chain(new.full).collect::<Vec<_>>() {
                self.far(n, r.top | Far::OWN | Far::BELOW);
            }
        }
        if old.defined != new.defined {
            self.below.insert(self.doc.root());
        }
        let form = |a: &Around| (a.indeterminate.clone(), a.errors.clone(), a.picked);
        if form(old) != form(new) {
            self.forms();
        }
    }
}

/// Where what it hands down is from. Which declaration doesn't matter, only
/// that it is one of the element's own.
fn inherited_from(s: &NodeStyle) -> impl Iterator<Item = (Property, Option<Source>)> + '_ {
    let handed = s.sources.iter().filter(|(p, _)| p.inherited());
    handed.map(|(p, s)| match s {
        Source::Declared(_) => (p, None),
        s => (p, Some(s)),
    })
}

/// Whether what an element hands down is the same.
fn same_for_children(a: &NodeStyle, b: &NodeStyle) -> bool {
    a.computed == b.computed
        && (Arc::ptr_eq(&a.custom, &b.custom) || a.custom == b.custom)
        && inherited_from(a).eq(inherited_from(b))
}

fn same_sheets(a: &OwnSheets, b: &OwnSheets) -> bool {
    Arc::ptr_eq(a, b)
        || a.len() == b.len()
            && a.iter()
                .zip(b.iter())
                .all(|(a, b)| a.label == b.label && a.rules == b.rules)
}

/// The styles after `changes`, and the elements whose style is another one;
/// `None` if all of them have to be worked out.
pub(crate) fn again(
    doc: &mut Document,
    before: &Styles,
    ready: &Arc<Ready>,
    boxes: Boxes,
    changes: Vec<Change>,
    (was, is): (&Around, &Around),
    font: &dyn Fn(&mut Arc<ComputedStyle>),
) -> Option<(Styles, Vec<NodeId>)> {
    if !before.ready.as_ref().is_some_and(|r| Arc::ptr_eq(r, ready)) {
        return None;
    }
    let root = doc.root();
    let mut due = Due {
        doc,
        reach: &ready.reach,
        own: HashSet::new(),
        below: HashSet::new(),
        gone: Vec::new(),
        hosts: HashSet::new(),
        came: HashSet::new(),
        parents: HashSet::new(),
    };
    let mut forms = false;
    for c in &changes {
        match c {
            Change::Attr { node, name, old } => forms |= due.attr(*node, name, old.as_deref()),
            Change::Text(n) => {
                if let Some(p) = due.doc.parent(*n) {
                    due.far(p, due.reach.empty);
                    due.text_ways(p);
                    if due.doc.tag(p) == Some("textarea") {
                        due.far(p, due.reach.state);
                        forms = true;
                    }
                }
            }
            Change::Added(p, n) => {
                due.moved(*p);
                due.below.insert(*n);
                due.came.insert(*n);
                forms = true;
            }
            Change::Removed(p, n) => {
                due.moved(*p);
                due.gone.push(*n);
                forms = true;
            }
            Change::Other(n) => {
                due.below.insert(*n);
                due.far(*n, due.reach.state | due.reach.form);
                due.component(*n);
            }
            Change::All => return None,
        }
    }
    if forms {
        due.forms();
    }
    if was != is {
        due.states(was, is);
    }
    if due.below.contains(&root) && changes.len() > 1000 {
        return None;
    }
    let looked = std::mem::take(&mut due.doc.motion.lock().looked);
    due.own.extend(looked.keys());
    let moved: HashSet<NodeId> = {
        let motion = due.doc.motion.lock();
        motion.anims.values().filter_map(|a| a.node).collect()
    };
    due.own.extend(moved.iter());
    // Those that were moved last time and aren't any more.
    due.own.extend(before.moving.iter());
    if !Arc::ptr_eq(&boxes, &before.boxes) {
        for (n, s) in boxes.iter() {
            if before.boxes.get(n) != Some(s) {
                due.below.insert(*n);
            }
        }
        due.below
            .extend(before.boxes.keys().filter(|n| !boxes.contains_key(n)));
    }
    let Due {
        own,
        below,
        gone,
        hosts,
        came,
        ..
    } = due;
    let mut all: Vec<NodeId> = own.iter().copied().collect();
    all.extend(doc.flat_under(below.iter().copied()));
    all.sort_unstable();
    all.dedup();
    ready.pseudos.generate(doc, all);

    let mut nodes = before.nodes.clone();
    nodes.resize(doc.nodes.len(), None);
    let mut changed = Vec::new();
    // What isn't on the page any more has no style.
    let gone = gone.into_iter().filter(|g| !shown(doc, *g));
    for n in doc.whole_of(gone) {
        if nodes[n.0].take().is_some() {
            changed.push(n);
        }
    }

    for n in doc.whole_of(hosts.iter().copied()) {
        if nodes[n.0].is_some() && !shown(doc, n) {
            nodes[n.0] = None;
            changed.push(n);
        }
    }

    // By how deep they are: parents come first.
    let mut queue: BTreeMap<usize, HashMap<NodeId, bool>> = BTreeMap::new();
    let put = |queue: &mut BTreeMap<usize, HashMap<NodeId, bool>>, n: NodeId, all: bool| {
        if let Some(d) = depth(doc, n) {
            *queue.entry(d).or_default().entry(n).or_default() |= all;
        }
    };
    for n in own {
        put(&mut queue, n, false);
        for c in ["before", "after", "backdrop"] {
            if let Some(g) = doc.pseudo(n, c) {
                put(&mut queue, g, false);
            }
        }
    }
    for n in below {
        put(&mut queue, n, true);
    }

    let mut cascade = Cascade::new(ready.clone(), before.viewport);
    cascade.boxes = boxes.clone();
    cascade.live = before.live;
    cascade.asks_boxes = before.asks_boxes;
    cascade.asks_view = before.asks_view;
    let page = doc.document_element();
    let size = page
        .and_then(|r| nodes[r.0].as_ref())
        .map(|r| r.computed.font_size);
    cascade.root_font_size = size.unwrap_or(16.0);
    let mut moving = before.moving.clone();
    let mut fresh: HashSet<NodeId> = HashSet::new();
    let mut other_rem = false;
    // Animations in what is shown again begin anew.
    let mut woken: HashSet<NodeId> = HashSet::new();
    let reslotted = !hosts.is_empty();
    while let Some((d, list)) = queue.pop_first() {
        let mut next: Vec<(NodeId, bool)> = Vec::new();
        for (id, all) in list {
            let mut follow = all;
            if doc.is_left_out(id) {
                continue;
            }
            if doc.element(id).is_some() {
                let old = nodes[id.0].clone();
                let rem = cascade.root_font_size;
                let up = |n: NodeId| nodes.get(n.0).and_then(|s| s.as_deref());
                let around = doc.flat_parent(id);
                let found = cascade.find(doc, id, &up)?;
                // The same rules in the same surroundings give the same.
                let same = old.as_ref().is_some_and(|o| {
                    !other_rem
                        && !reslotted
                        && !came.contains(&id)
                        && !cascade.asks_boxes
                        && !moved.contains(&id)
                        && !woken.contains(&id)
                        && around.is_none_or(|p| !fresh.contains(&p))
                        && *o.matched == *found.0
                        && *o.inactive == *found.1
                        && same_sheets(&o.own, &found.2)
                        && !moving.contains(&id)
                        && !looked.contains_key(&id)
                        && !doc.is_generated(id)
                        && was.top == is.top
                        && Arc::ptr_eq(&boxes, &before.boxes)
                });
                if !same {
                    let from = looked.get(&id).map(|l| &*l.1).or(old.as_deref());
                    let mut new = cascade.work_out(doc, id, found, &up, from);
                    font(&mut new.computed);
                    if let Some(b) = &mut new.base {
                        font(b);
                    }
                    match new.base.is_some() {
                        true => moving.insert(id),
                        false => moving.remove(&id),
                    };
                    let kept = old.as_ref().is_some_and(|o| same_for_children(o, &new));
                    let holds = |s: &NodeStyle| {
                        s.computed
                            .visual
                            .as_ref()
                            .is_some_and(|v| v.container.is_some())
                    };
                    let nothing = |s: &NodeStyle| s.computed.display == Display::None;
                    if before.live && old.as_deref().is_some_and(nothing) && !nothing(&new) {
                        for n in doc.flat_descendants(id) {
                            let s = nodes[n.0].as_deref();
                            if n != id && s.is_some_and(|s| motion::asks(&s.computed)) {
                                woken.insert(n);
                                put(&mut queue, n, false);
                            }
                        }
                    }
                    if !kept {
                        follow |= holds(&new) || old.as_ref().is_some_and(|o| holds(o));
                        // A container rule can ask for any custom property.
                        follow |= ready.reach.containers;
                        fresh.insert(id);
                        if old.is_none_or(|o| o.computed != new.computed) {
                            changed.push(id);
                        }
                        next.extend(doc.flat_children(id).iter().map(|c| (*c, false)));
                    }
                    nodes[id.0] = Some(Arc::new(new));
                    if page == Some(id) && cascade.root_font_size != rem {
                        follow = true;
                        other_rem = true;
                    }
                }
            }
            if follow {
                next.extend(doc.flat_children(id).iter().map(|c| (*c, true)));
            }
        }
        if !next.is_empty() {
            let q = queue.entry(d + 1).or_default();
            for (n, all) in next {
                *q.entry(n).or_default() |= all;
            }
        }
    }
    if before.live {
        leave_gone(doc, &nodes);
    }
    let styles = Styles {
        sheets: ready.sheets.clone(),
        ready: Some(ready.clone()),
        viewport_width: before.viewport_width,
        viewport: before.viewport,
        nodes,
        moving,
        boxes,
        asks_boxes: cascade.asks_boxes,
        asks_view: cascade.asks_view,
        live: before.live,
    };
    Some((styles, changed))
}

/// Whether a node is somewhere in what is styled.
fn shown(doc: &Document, n: NodeId) -> bool {
    depth(doc, n).is_some()
}

/// How deep a node is in what is styled; `None` if it isn't in there.
fn depth(doc: &Document, n: NodeId) -> Option<usize> {
    let (mut at, mut d) = (n, 0);
    loop {
        if doc.is_left_out(at) {
            return None;
        }
        match doc.flat_parent(at) {
            Some(p) => (at, d) = (p, d + 1),
            None if at == doc.root() => return Some(d),
            None => return (doc.parent(at) == Some(doc.root())).then_some(d + 1),
        }
    }
}
