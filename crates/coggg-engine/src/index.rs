//! Which elements a page has (4.0).
//!
//! Much of what follows a change asks for the page's `<img>`, `<base>` or
//! `<style>` elements, which most changes have nothing to do with. The
//! answers are kept until an element comes, goes or moves; text and
//! attributes that change leave them as they are.

use crate::changes::{Change, Mark};
use crate::dom::{Document, NodeData, NodeId};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// The elements that are asked for by name.
const ASKED: &[&str] = &[
    "a", "base", "body", "canvas", "details", "form", "iframe", "img", "label", "link", "meta",
    "picture", "script", "style", "svg", "template", "title", "video",
];

fn asked(tag: &str) -> Option<&'static str> {
    let i = ASKED.binary_search(&tag).ok()?;
    Some(ASKED[i])
}

#[derive(Debug, Default)]
pub struct Index {
    /// Every element that is shown or could be, in order: those in shadow
    /// trees too, but not what is in a `<template>`.
    pub live: Vec<NodeId>,
    /// Those that can be style sheets.
    pub sheets: Vec<NodeId>,
    /// The same by name.
    live_named: HashMap<&'static str, Vec<NodeId>>,
    /// All elements of the document's own tree by name.
    own_named: HashMap<&'static str, Vec<NodeId>>,
}

/// The index and how far it knows the document's changes.
#[derive(Debug, Default)]
pub struct Cache(Mutex<Option<(Mark, Arc<Index>)>>);

impl Clone for Cache {
    fn clone(&self) -> Cache {
        Cache::default()
    }
}

impl Document {
    /// Whether an element has come, gone or moved since `mark`.
    pub(crate) fn reshaped(&self, mark: Mark) -> bool {
        let Some(new) = self.log.since(mark) else {
            return true;
        };
        let text = |n: &NodeId| {
            let of = &self.nodes[n.0].data;
            matches!(of, NodeData::Text(_) | NodeData::Comment(_))
        };
        new.iter().any(|c| match c {
            Change::Attr { .. } | Change::Text(_) => false,
            Change::Added(_, n) | Change::Removed(_, n) => !text(n),
            Change::Other(_) | Change::All => true,
        })
    }

    pub fn index(&self) -> Arc<Index> {
        let mut kept = self.index.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((mark, index)) = &mut *kept {
            if !self.reshaped(*mark) {
                *mark = self.log.mark();
                return index.clone();
            }
        }
        let mut new = Index::default();
        for n in self.live_nodes() {
            if let Some(tag) = self.tag(n) {
                new.live.push(n);
                if matches!(tag, "style" | "link") {
                    new.sheets.push(n);
                }
                if let Some(tag) = asked(tag) {
                    new.live_named.entry(tag).or_default().push(n);
                }
            }
        }
        for n in self.descendants(self.root()) {
            if let Some(tag) = self.tag(n).and_then(asked) {
                new.own_named.entry(tag).or_default().push(n);
            }
        }
        let new = Arc::new(new);
        *kept = Some((self.log.mark(), new.clone()));
        new
    }

    /// Take note of what has changed before that is forgotten.
    pub(crate) fn keep_index(&self) {
        let kept = self.index.0.lock().is_ok_and(|k| k.is_some());
        if kept {
            self.index();
        }
    }

    /// The first element of this name in the document.
    pub fn find_first(&self, tag: &str) -> Option<NodeId> {
        if asked(tag).is_some() {
            return self.index().own_named.get(tag)?.first().copied();
        }
        let mut all = self.descendants(self.root()).into_iter();
        all.find(|n| self.tag(*n) == Some(tag))
    }

    pub fn find_all(&self, tag: &str) -> Vec<NodeId> {
        if asked(tag).is_some() {
            let named = &self.index().own_named;
            return named.get(tag).cloned().unwrap_or_default();
        }
        let mut all = self.descendants(self.root());
        all.retain(|n| self.tag(*n) == Some(tag));
        all
    }

    /// Every element of this name that is in the page or in a shadow tree of
    /// it.
    pub fn find_shown(&self, tag: &str) -> Vec<NodeId> {
        let index = self.index();
        if asked(tag).is_some() {
            return index.live_named.get(tag).cloned().unwrap_or_default();
        }
        let mut all = index.live.clone();
        all.retain(|n| self.tag(*n) == Some(tag));
        all
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_in_order() {
        assert!(ASKED.is_sorted());
    }

    #[test]
    fn it_follows_what_comes_and_goes() {
        let mut doc =
            crate::html::parse("<title>One</title><p>a<img id=x><template><img></template>");
        assert_eq!(doc.find_shown("img").len(), 1);
        assert_eq!(doc.find_all("img").len(), 1);
        let before = doc.index();
        let img = doc.find_first("img").unwrap();
        let p = doc.parent(img).unwrap();
        doc.set_attr(img, "src", "a.png");
        doc.set_text_children(doc.find_first("title").unwrap(), "Two");
        assert!(Arc::ptr_eq(&before, &doc.index()));
        assert_eq!(doc.title().as_deref(), Some("Two"));
        doc.detach(img);
        assert!(doc.find_shown("img").is_empty());
        doc.append(p, img);
        assert_eq!(doc.find_first("img"), Some(img));
    }
}
