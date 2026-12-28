//! What has changed in a document since somebody last looked (4.0).
//!
//! The nodes of a [`Document`] can only be changed through its methods, and
//! each of those notes what it did here. Styles, layout and painting read
//! these notes to redo only what a change can have an effect on.

use crate::dom::{Node, NodeId};

/// One change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    /// An attribute, and what it was before.
    Attr {
        node: NodeId,
        name: String,
        old: Option<String>,
    },
    /// What a text node or a comment says.
    Text(NodeId),
    /// A node has come into the first one, or left it.
    Added(NodeId, NodeId),
    Removed(NodeId, NodeId),
    /// The order of the node's children, or something about it that isn't
    /// in the tree.
    Other(NodeId),
    /// Too much to say.
    All,
}

/// More changes than this are as good as a new page.
const MOST: usize = 100_000;

/// The changes of one document, in order.
#[derive(Debug)]
pub struct Log {
    /// Tells one document from another.
    id: u64,
    /// The number of the first entry kept.
    first: u64,
    list: Vec<Change>,
}

/// How far somebody has read a log.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mark {
    id: u64,
    at: u64,
}

fn number() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

impl Default for Log {
    fn default() -> Log {
        Log {
            id: number(),
            first: 0,
            list: Vec::new(),
        }
    }
}

/// A copy is a document of its own: from here on it changes by itself.
impl Clone for Log {
    fn clone(&self) -> Log {
        Log::default()
    }
}

impl Mark {
    /// The earlier one, or none if they are of different documents.
    pub fn min(self, o: Mark) -> Mark {
        match self.id == o.id {
            true => Mark {
                at: self.at.min(o.at),
                ..self
            },
            false => Mark::default(),
        }
    }
}

impl Log {
    pub fn add(&mut self, change: Change) {
        if self.list.len() >= MOST {
            self.first += self.list.len() as u64;
            self.list.clear();
            self.list.push(Change::All);
        }
        self.list.push(change);
    }

    /// Up to here, all is known.
    pub fn mark(&self) -> Mark {
        Mark {
            id: self.id,
            at: self.first + self.list.len() as u64,
        }
    }

    /// The changes since `mark`; `None` if they aren't known.
    pub fn since(&self, mark: Mark) -> Option<&[Change]> {
        let known = mark.id == self.id && mark.at >= self.first;
        let new = known.then(|| &self.list[(mark.at - self.first) as usize..])?;
        (!new.contains(&Change::All)).then_some(new)
    }

    /// Whether so much of a page of `nodes` nodes has changed that starting
    /// anew is quicker than looking for what else is different.
    pub fn too_many(changes: &[Change], nodes: usize) -> bool {
        changes.len() > 2000.max(nodes / 4)
    }

    /// Forget what comes before `mark`: nobody asks for it any more.
    pub fn forget(&mut self, mark: Mark) {
        if mark.id == self.id && mark.at > self.first {
            let n = (mark.at - self.first) as usize;
            self.list.drain(..n.min(self.list.len()));
            // A page that was just read has noted every element.
            if self.list.capacity() > 1000 + 4 * self.list.len() {
                self.list.shrink_to(1000);
            }
            self.first = mark.at;
        }
    }
}

/// The nodes of a document, to be read as a list. Only the document itself
/// can change them.
#[derive(Clone, Debug, Default)]
pub struct Nodes(pub(crate) Vec<Node>);

impl std::ops::Deref for Nodes {
    type Target = [Node];
    fn deref(&self) -> &[Node] {
        &self.0
    }
}

impl<'a> IntoIterator for &'a Nodes {
    type Item = &'a Node;
    type IntoIter = std::slice::Iter<'a, Node>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

impl IntoIterator for Nodes {
    type Item = Node;
    type IntoIter = std::vec::IntoIter<Node>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}
