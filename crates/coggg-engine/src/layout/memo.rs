//! What is kept of a layout for the next one (4.0).
//!
//! Every box is a function of what is in it and of little else: the width
//! and height around it, and whether floats are beside it ([`Key`]). As long
//! as nothing in it has changed, a box asked for with the same key is the
//! same box, perhaps in another place. What a change can have an effect on
//! is what is in the changed elements and around them; all of that is
//! forgotten before a layout begins.

use super::{AbsPending, BuildBlock, Fit, ImageLayoutInfo, Kids, LayoutBox, LineBox};
use crate::changes::{Change, Mark};
use crate::dom::{Document, NodeId};
use crate::image::{ImageEntry, ImageSet, ImageStatus};
use crate::style::{Display, NodeStyle, Overflow, Position, Styles};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// What a box depends on besides what is in it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Key {
    pub width: f32,
    pub forced: Option<(f32, String)>,
    pub given: Option<f32>,
    pub in_flow: bool,
    /// The height that percentages are of.
    pub height: Option<f32>,
    pub depth: usize,
    pub regrids: u32,
}

/// What laying out a box tells besides the box: sizes of pictures and
/// controls, and the tracks of grids.
#[derive(Debug, Default)]
pub(crate) struct Told {
    pub images: Vec<(NodeId, Arc<ImageLayoutInfo>)>,
    pub tracks: Vec<(NodeId, (String, String))>,
    pub inner: Vec<Arc<Told>>,
}

impl Told {
    pub fn is_empty(&self) -> bool {
        self.images.is_empty() && self.tracks.is_empty() && self.inner.is_empty()
    }

    /// In the order it was told: what comes last counts.
    pub fn read(
        &self,
        images: &mut HashMap<NodeId, Arc<ImageLayoutInfo>>,
        tracks: &mut HashMap<NodeId, (String, String)>,
    ) {
        for t in &self.inner {
            t.read(images, tracks);
        }
        images.extend(self.images.iter().cloned());
        tracks.extend(self.tracks.iter().cloned());
    }
}

#[derive(Debug)]
pub(crate) struct Entry {
    pub key: Key,
    pub made: Arc<LayoutBox>,
    /// The place it was made for.
    pub at: (f32, f32),
    pub told: Arc<Told>,
    /// Positioned boxes in it that wait for a box further out.
    pub waits: Vec<AbsPending>,
}

/// A box that was given another height ([`super::fit_height`]).
#[derive(Debug)]
pub(crate) struct Fitted {
    /// Which box, and its new height.
    pub of: u64,
    pub height: f32,
    pub depth: usize,
    pub regrids: u32,
    pub soft: bool,
    pub at: (f32, f32),
    pub children: Kids,
    pub lines: Vec<LineBox>,
    pub fit: Fit,
    /// The notes about its flex or grid layout.
    pub notes: Vec<String>,
    pub told: Arc<Told>,
}

/// So many layouts of one box are kept: flex containers and tables lay out
/// what is in them more than once.
const MOST: usize = 4;

#[derive(Debug, Default)]
pub(crate) struct OfNode {
    pub build: Option<Arc<BuildBlock>>,
    pub entries: Vec<Arc<Entry>>,
    pub fitted: Vec<Arc<Fitted>>,
    /// Its narrowest and widest width.
    pub widths: [Option<f32>; 2],
}

impl OfNode {
    pub fn keep(&mut self, e: Arc<Entry>) {
        if self.entries.len() >= MOST {
            self.entries.remove(0);
        }
        self.entries.push(e);
    }

    pub fn keep_fitted(&mut self, f: Arc<Fitted>) {
        if self.fitted.len() >= MOST {
            self.fitted.remove(0);
        }
        self.fitted.push(f);
    }
}

/// What the picture of an element looks like, as far as layout goes.
type Shown = (Option<ImageEntry>, Option<f32>);

#[derive(Debug, Default)]
pub struct Memo {
    pub(crate) of: Vec<Option<Box<OfNode>>>,
    /// The document as of the last layout.
    seen: Mark,
    /// Styles, window and letters of the last layout.
    styles: Option<Arc<Styles>>,
    viewport: (f32, f32),
    measurer: usize,
    quirks: bool,
    images: HashMap<NodeId, Shown>,
    /// Elements that need a look after layout: they scroll, cut off, stick
    /// or are turned. And all that they are in.
    pub(crate) special: HashSet<NodeId>,
    pub(crate) around: HashSet<NodeId>,
    /// Each element's place in the document.
    pub(crate) order: Arc<Vec<u32>>,
    pub(crate) intangible: Arc<HashSet<NodeId>>,
    /// Boxes made so far.
    pub(crate) count: u64,
}

fn is_special(s: &NodeStyle) -> bool {
    let c = &s.computed;
    c.overflow_x != Overflow::Visible
        || c.overflow_y != Overflow::Visible
        || c.position == Position::Sticky
        || c.stacks
        || c.makes_layer()
        || c.visual.is_some()
        || c.opacity < 1.0
}

fn shown(images: &ImageSet, n: NodeId) -> Shown {
    (
        images.entries.get(&n).cloned(),
        images.density.get(&n).copied(),
    )
}

fn same_picture(a: &Shown, b: &Shown) -> bool {
    a.1 == b.1
        && match (&a.0, &b.0) {
            (None, None) => true,
            (Some(a), Some(b)) => {
                a.src == b.src
                    && a.url == b.url
                    && match (&a.status, &b.status) {
                        (ImageStatus::Loaded(a), ImageStatus::Loaded(b)) => Arc::ptr_eq(a, b),
                        (a, b) => a == b,
                    }
            }
            _ => false,
        }
}

impl Memo {
    /// How far the document's changes are known here.
    pub(crate) fn mark(&self) -> Mark {
        self.seen
    }

    pub(crate) fn node(&mut self, n: NodeId) -> &mut OfNode {
        self.of[n.0].get_or_insert_with(Default::default)
    }

    /// Forget what doesn't hold any more.
    pub(crate) fn prepare(
        &mut self,
        doc: &Document,
        styles: &Arc<Styles>,
        viewport: (f32, f32),
        measurer: usize,
        images: &ImageSet,
    ) {
        let quirks = doc.quirks_mode();
        let changes = doc.log.since(self.seen);
        let changes = changes.filter(|c| !crate::changes::Log::too_many(c, doc.nodes.len()));
        let same = (self.viewport, self.measurer, self.quirks) == (viewport, measurer, quirks);
        let old = self.styles.take();
        let (Some(changes), Some(old), true) = (changes, old, same) else {
            *self = Memo {
                viewport,
                measurer,
                quirks,
                count: self.count,
                ..Memo::default()
            };
            self.of.resize_with(doc.nodes.len(), || None);
            self.look_at_all(doc, styles);
            for n in images.entries.keys() {
                self.images.insert(*n, shown(images, *n));
            }
            self.seen = doc.log.mark();
            self.styles = Some(styles.clone());
            return;
        };
        self.of.resize_with(doc.nodes.len(), || None);

        let mut due: HashSet<NodeId> = HashSet::new();
        // Whose list items may have another number.
        let mut counted: HashSet<NodeId> = HashSet::new();
        let mut hosts: HashSet<NodeId> = HashSet::new();
        // Lines under text come from all that it is in.
        let mut below: Vec<NodeId> = Vec::new();
        let mut moved = false;
        let shadows = doc.has_shadows();
        for c in changes {
            match c {
                Change::Attr { node, name, .. } => {
                    // What these do goes by way of the styles.
                    let quiet = matches!(name.as_str(), "class" | "style" | "id" | "title")
                        || name.starts_with("data-")
                        || name.starts_with("aria-");
                    // The notes about a table call its cells by name.
                    let cell = matches!(name.as_str(), "class" | "id") && {
                        let s = styles.get(*node);
                        s.is_some_and(|s| s.display == Display::TableCell)
                    };
                    if cell {
                        due.insert(*node);
                    }
                    // Another slot is another place.
                    if shadows && matches!(name.as_str(), "slot" | "name") {
                        moved = true;
                        hosts.extend(doc.parent(*node));
                        hosts.extend(doc.host_of(doc.tree_root(*node)));
                    }
                    if !quiet {
                        due.insert(*node);
                        counted.insert(*node);
                    }
                }
                Change::Text(n) => {
                    due.extend(doc.parent(*n));
                    if shadows {
                        due.extend(doc.flat_parent(*n));
                    }
                }
                Change::Added(p, n) | Change::Removed(p, n) => {
                    if matches!(c, Change::Added(..)) {
                        below.push(*n);
                    }
                    // A text has no place of its own in the order.
                    moved |= doc.tag(*n).is_some();
                    due.extend([*p, *n]);
                    hosts.insert(*p);
                    counted.insert(*p);
                }
                Change::Other(n) => {
                    moved = true;
                    due.insert(*n);
                }
                Change::All => {}
            }
        }
        // What was in a slot may be in another now, or in none.
        for h in &hosts {
            let Some(root) = doc.shadow_root(*h) else {
                continue;
            };
            below.push(*h);
            let slot = |n: &NodeId| doc.tag(*n) == Some("slot");
            due.extend(doc.descendants(root).into_iter().filter(slot));
        }
        let mut hazy: Option<HashSet<NodeId>> = None;
        let mut turned = moved;
        for (n, a, b) in styles.others(&old) {
            let (x, y) = (a.map(|s| &s.computed), b.map(|s| &s.computed));
            if let (Some(x), Some(y)) = (x, y) {
                if Arc::ptr_eq(x, y) || x == y {
                    continue;
                }
            }
            due.insert(n);
            let lines = x.map(|s| s.text_decoration);
            if lines.is_some() && lines != y.map(|s| s.text_decoration) {
                below.push(n);
            }
            let display = |s: Option<&Arc<crate::style::ComputedStyle>>| s.map(|s| s.display);
            if display(x) != display(y) || x.is_some_and(|s| s.display == Display::ListItem) {
                counted.extend(doc.parent(n));
            }
            let special = a.is_some_and(is_special);
            if special != self.special.contains(&n) {
                turned = true;
                match special {
                    true => self.special.insert(n),
                    false => self.special.remove(&n),
                };
            }
            let thin = x.is_some_and(|s| s.untouchable || s.invisible);
            if thin != self.intangible.contains(&n) {
                let set = hazy.get_or_insert_with(|| (*self.intangible).clone());
                match thin {
                    true => set.insert(n),
                    false => set.remove(&n),
                };
            }
        }
        for p in counted {
            lists(doc, styles, p, &mut due);
        }
        if let Some(h) = hazy {
            self.intangible = Arc::new(h);
        }
        // `<body>` is laid out by what `<html>` says.
        if let Some(h) = doc.document_element() {
            if due.contains(&h) {
                due.extend(doc.body());
            }
        }
        if moved {
            self.count_order(doc);
        }
        if turned {
            self.look_around(doc);
        }
        for n in images.entries.keys().chain(self.images.keys()) {
            let now = shown(images, *n);
            if self
                .images
                .get(n)
                .is_none_or(|was| !same_picture(was, &now))
            {
                due.insert(*n);
            }
        }
        if due
            .iter()
            .any(|n| images.entries.contains_key(n) || self.images.contains_key(n))
        {
            self.images = (images.entries.keys())
                .map(|n| (*n, shown(images, *n)))
                .collect();
        }
        for n in doc.flat_under(below) {
            self.of[n.0] = None;
        }
        // These say by themselves how large they are.
        due.extend(doc.canvases.keys().chain(doc.films.keys()));
        due.extend(doc.picked.keys());
        due.extend(images.laid.keys());

        let mut done: HashSet<NodeId> = HashSet::new();
        for n in due {
            let mut at = Some(n);
            while let Some(n) = at.filter(|n| done.insert(*n)) {
                self.of[n.0] = None;
                at = match shadows {
                    true => doc.flat_parent(n).or_else(|| doc.parent(n)),
                    false => doc.parent(n),
                };
            }
        }
        self.seen = doc.log.mark();
        self.styles = Some(styles.clone());
    }

    fn count_order(&mut self, doc: &Document) {
        let mut order = vec![0; doc.nodes.len()];
        let all = doc.flat_descendants(doc.root()).into_iter();
        for (i, n) in all.filter(|n| doc.tag(*n).is_some()).enumerate() {
            order[n.0] = i as u32;
        }
        self.order = Arc::new(order);
    }

    fn look_at_all(&mut self, doc: &Document, styles: &Styles) {
        let all = || (0..doc.nodes.len()).map(NodeId);
        let node = |n: NodeId| styles.node(n);
        self.special = all().filter(|n| node(*n).is_some_and(is_special)).collect();
        let thin = |n: &NodeId| {
            let s = styles.get(*n);
            s.is_some_and(|s| s.untouchable || s.invisible)
        };
        self.intangible = Arc::new(all().filter(thin).collect());
        self.count_order(doc);
        self.look_around(doc);
    }

    fn look_around(&mut self, doc: &Document) {
        self.around.clear();
        for n in &self.special {
            let mut at = Some(*n);
            while let Some(n) = at.filter(|n| self.around.insert(*n)) {
                at = doc.flat_parent(n);
            }
        }
    }
}

/// The items of a list are numbered: one that comes or goes changes those
/// after it.
fn lists(doc: &Document, styles: &Styles, parent: NodeId, due: &mut HashSet<NodeId>) {
    let item = |n: &NodeId| {
        let s = styles.get(*n);
        s.is_some_and(|s| s.display == Display::ListItem)
    };
    due.extend(doc.node(parent).children.iter().filter(|n| item(n)));
}
