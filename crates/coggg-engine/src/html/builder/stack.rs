//! The elements that are open at a place in the page, from `<html>` to the
//! innermost one.

use super::super::names::Tag;
use crate::dom::{NodeId, Ns};

#[derive(Clone, Copy, Debug)]
pub struct Open {
    pub id: NodeId,
    pub tag: Tag,
    pub ns: Ns,
}

impl Open {
    pub fn is(self, tag: Tag) -> bool {
        self.tag == tag && self.ns == Ns::Html
    }

    /// See [`Tag::is_special`].
    pub fn is_special(self) -> bool {
        match self.ns {
            Ns::Html => self.tag.is_special(),
            _ => self.ends_scope(Scope::Default),
        }
    }

    /// Whether an end tag further in has no effect on what is outside of
    /// this one.
    fn ends_scope(self, scope: Scope) -> bool {
        use Tag::*;
        match self.ns {
            Ns::Svg => scope != Scope::Table && matches!(self.tag, Foreignobject | Desc | Title),
            Ns::MathMl => {
                scope != Scope::Table
                    && matches!(self.tag, Mi | Mo | Mn | Ms | Mtext | AnnotationXml)
            }
            Ns::Html => match (self.tag, scope) {
                (Html | Table | Template, _) => true,
                (_, Scope::Table) => false,
                (Applet | Caption | Td | Th | Marquee | Object | Select, _) => true,
                (Ol | Ul, Scope::List) => true,
                (Button, Scope::Button) => true,
                _ => false,
            },
        }
    }
}

/// How far to look for an open element.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Default,
    List,
    Button,
    Table,
}

pub struct Stack {
    all: Vec<Open>,
    /// How many of each name are open. Most of the time the answer to "is
    /// there an open `<p>`" is no, and then nothing needs to be looked
    /// through.
    count: [u32; Tag::COUNT],
}

impl Default for Stack {
    fn default() -> Stack {
        Stack {
            all: Vec::new(),
            count: [0; Tag::COUNT],
        }
    }
}

impl std::ops::Index<usize> for Stack {
    type Output = Open;
    fn index(&self, i: usize) -> &Open {
        &self.all[i]
    }
}

impl Stack {
    pub fn len(&self) -> usize {
        self.all.len()
    }

    pub fn last(&self) -> Option<Open> {
        self.all.last().copied()
    }

    /// Whether the innermost element is one of HTML that `fits`.
    pub fn last_fits(&self, fits: impl Fn(Tag) -> bool) -> bool {
        self.last().is_some_and(|o| o.ns == Ns::Html && fits(o.tag))
    }

    fn entry(id: NodeId, tag: Tag, ns: Ns) -> Open {
        Open { id, tag, ns }
    }

    fn counted(&mut self, o: Open, by: u32) {
        if o.ns == Ns::Html {
            let n = &mut self.count[o.tag as usize];
            *n = n.wrapping_add(by);
        }
    }

    pub fn push(&mut self, id: NodeId, tag: Tag, ns: Ns) {
        self.insert(self.all.len(), id, tag, ns);
    }

    pub fn insert(&mut self, at: usize, id: NodeId, tag: Tag, ns: Ns) {
        let o = Self::entry(id, tag, ns);
        self.all.insert(at, o);
        self.counted(o, 1);
    }

    pub fn pop(&mut self) -> Option<Open> {
        let o = self.all.pop()?;
        self.counted(o, u32::MAX);
        Some(o)
    }

    pub fn remove(&mut self, at: usize) {
        let o = self.all.remove(at);
        self.counted(o, u32::MAX);
    }

    /// Close all from `len` on.
    pub fn truncate(&mut self, len: usize) {
        while self.all.len() > len {
            self.pop();
        }
    }

    /// Put a copy in the place of an element.
    pub fn replace(&mut self, at: usize, id: NodeId) {
        self.all[at].id = id;
    }

    pub fn has(&self, tag: Tag) -> bool {
        self.count[tag as usize] > 0
    }

    pub fn place_of(&self, id: NodeId) -> Option<usize> {
        self.all.iter().rposition(|o| o.id == id)
    }

    /// The innermost one of this name.
    pub fn last_of(&self, tag: Tag) -> Option<usize> {
        if !self.has(tag) {
            return None;
        }
        self.all.iter().rposition(|o| o.is(tag))
    }

    /// The innermost one of this name, unless there is an end of `scope`
    /// before it.
    pub fn find(&self, tag: Tag, scope: Scope) -> Option<usize> {
        if !self.has(tag) {
            return None;
        }
        self.find_any(|t| t == tag, scope)
    }

    pub fn find_any(&self, fits: impl Fn(Tag) -> bool, scope: Scope) -> Option<usize> {
        for (i, o) in self.all.iter().enumerate().rev() {
            if o.ns == Ns::Html && fits(o.tag) {
                return Some(i);
            }
            if o.ends_scope(scope) {
                return None;
            }
        }
        None
    }

    /// Whether this very element is in scope.
    pub fn in_scope(&self, at: usize) -> bool {
        !self.all[at + 1..]
            .iter()
            .any(|o| o.ends_scope(Scope::Default))
    }

    /// Close all up to one that `stop` fits, but never `<html>`.
    pub fn close_to(&mut self, stop: impl Fn(Tag) -> bool) {
        while self.len() > 1 && !self.last_fits(&stop) {
            self.pop();
        }
    }
}
