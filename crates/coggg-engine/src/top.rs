//! What a page opens over itself: dialogs (`<dialog>`, `showModal()`) and
//! popovers (`popover`, `popovertarget`). They are painted over all else in
//! the order they were opened, and a modal dialog keeps clicks from the page
//! behind it.

use crate::dom::{Document, NodeId};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shown {
    pub node: NodeId,
    /// A modal dialog; otherwise a popover.
    pub modal: bool,
    /// The button that opened the popover.
    pub by: Option<NodeId>,
}

/// What opened or closed, for the page's scripts to hear of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Change {
    pub node: NodeId,
    pub open: bool,
    pub dialog: bool,
}

impl Document {
    fn attr_of(&self, node: NodeId, name: &str) -> Option<String> {
        let v = self.element(node)?.attr(name)?;
        Some(v.trim().to_ascii_lowercase())
    }

    /// `auto` (closed by a click elsewhere) or `manual`, if it is a popover.
    pub fn popover_kind(&self, node: NodeId) -> Option<&'static str> {
        Some(match self.attr_of(node, "popover")?.as_str() {
            "" | "auto" => "auto",
            "hint" => "hint",
            _ => "manual",
        })
    }

    pub fn is_popover_open(&self, node: NodeId) -> bool {
        self.top.iter().any(|s| s.node == node && !s.modal)
    }

    pub fn is_modal(&self, node: NodeId) -> bool {
        self.top.iter().any(|s| s.node == node && s.modal)
    }

    /// Where `node` is in the layer over the page, counted from the bottom:
    /// what was opened first, and last the element that fills the screen.
    pub fn top_place(&self, node: NodeId) -> Option<usize> {
        if self.full == Some(node) {
            return Some(self.top.len());
        }
        self.top.iter().position(|s| s.node == node)
    }

    /// Let `node` fill the screen, or nothing if `None`. Whether that
    /// changed anything.
    pub fn set_full(&mut self, node: Option<NodeId>) -> bool {
        let node = node.filter(|n| self.element(*n).is_some());
        let changed = self.full != node;
        self.full = node;
        changed
    }

    /// `node` or the nearest ancestor that is an open popover.
    fn popover_around(&self, node: NodeId) -> Option<Shown> {
        let mut cur = Some(node);
        while let Some(n) = cur {
            if let Some(s) = self.top.iter().find(|s| s.node == n && !s.modal) {
                return Some(*s);
            }
            cur = self.parent(n);
        }
        None
    }

    /// Close popovers that close by themselves, but for those `node` is in,
    /// or in one opened from there.
    fn close_others(&mut self, node: Option<NodeId>) -> Vec<Change> {
        let mut keep = Vec::new();
        let mut next = node.and_then(|n| self.popover_around(n));
        while let Some(s) = next.filter(|s| !keep.contains(&s.node)) {
            keep.push(s.node);
            let up = self.parent(s.node).and_then(|p| self.popover_around(p));
            next = up.or_else(|| s.by.and_then(|b| self.popover_around(b)));
        }
        let goes = |s: &Shown| {
            !s.modal && !keep.contains(&s.node) && self.popover_kind(s.node) != Some("manual")
        };
        let gone: Vec<NodeId> = self
            .top
            .iter()
            .filter(|s| goes(s))
            .map(|s| s.node)
            .collect();
        gone.into_iter()
            .rev()
            .flat_map(|n| self.hide_popover(n))
            .collect()
    }

    pub fn show_popover(&mut self, node: NodeId, by: Option<NodeId>) -> Vec<Change> {
        let Some(kind) = self
            .popover_kind(node)
            .filter(|_| !self.is_popover_open(node))
        else {
            return Vec::new();
        };
        let mut changes = Vec::new();
        if kind == "auto" {
            let from = by.or_else(|| self.parent(node));
            changes = self.close_others(from);
        }
        self.top.push(Shown {
            node,
            modal: false,
            by,
        });
        changes.push(Change {
            node,
            open: true,
            dialog: false,
        });
        changes
    }

    pub fn hide_popover(&mut self, node: NodeId) -> Vec<Change> {
        if !self.is_popover_open(node) {
            return Vec::new();
        }
        self.top.retain(|s| s.node != node || s.modal);
        vec![Change {
            node,
            open: false,
            dialog: false,
        }]
    }

    pub fn show_dialog(&mut self, node: NodeId, modal: bool) -> Vec<Change> {
        let was = self.element(node).is_some_and(|e| e.attr("open").is_some());
        if self.tag(node) != Some("dialog") || (was && (modal || self.is_modal(node))) {
            return Vec::new();
        }
        let mut changes = Vec::new();
        self.set_attr(node, "open", "");
        if modal {
            changes = self.close_others(None);
            self.top.retain(|s| s.node != node);
            self.top.push(Shown {
                node,
                modal,
                by: None,
            });
        }
        changes.push(Change {
            node,
            open: true,
            dialog: true,
        });
        changes
    }

    pub fn close_dialog(&mut self, node: NodeId) -> Vec<Change> {
        let was = self.element(node).is_some_and(|e| e.attr("open").is_some());
        self.top.retain(|s| s.node != node);
        if !was || self.tag(node) != Some("dialog") {
            return Vec::new();
        }
        self.remove_attr(node, "open");
        vec![Change {
            node,
            open: false,
            dialog: true,
        }]
    }

    /// What a pressed button opens or closes, by its `popovertarget` or
    /// `command` and `commandfor`. `None` when it has neither.
    pub fn press_button(&mut self, button: NodeId) -> Option<Vec<Change>> {
        let named = |doc: &Document, attr: &str| {
            let id = doc.element(button)?.attr(attr)?;
            doc.get_element_by_id(id)
        };
        let command = self.attr_of(button, "command");
        let (target, what) = if let (Some(t), Some(c)) = (named(self, "commandfor"), command) {
            (t, c)
        } else {
            let t = named(self, "popovertarget")?;
            let how = self.attr_of(button, "popovertargetaction");
            let what = match how.as_deref() {
                Some("show") => "show-popover",
                Some("hide") => "hide-popover",
                _ => "toggle-popover",
            };
            (t, what.to_string())
        };
        let open = self.is_popover_open(target);
        Some(match what.as_str() {
            "toggle-popover" if open => self.hide_popover(target),
            "toggle-popover" | "show-popover" => self.show_popover(target, Some(button)),
            "hide-popover" => self.hide_popover(target),
            "show-modal" => self.show_dialog(target, true),
            "close" | "request-close" => self.close_dialog(target),
            _ => return None,
        })
    }

    /// A click at `node` closes popovers it is not in. The button that
    /// opened one is left to do that itself.
    pub fn click_away(&mut self, node: Option<NodeId>) -> Vec<Change> {
        if self.top.is_empty() {
            return Vec::new();
        }
        let mut cur = node;
        while let Some(n) = cur {
            if let Some(s) = self.top.iter().find(|s| s.by == Some(n)) {
                let at = Some(s.node);
                return self.close_others(at);
            }
            cur = self.parent(n);
        }
        self.close_others(node)
    }

    /// What Escape closes: the popover or modal dialog opened last.
    pub fn topmost(&self) -> Option<Shown> {
        let closes = |s: &&Shown| s.modal || self.popover_kind(s.node) != Some("manual");
        self.top.iter().rev().find(closes).copied()
    }

    /// Where a click at `node` goes: to the modal dialog that is open when
    /// `node` is behind it.
    pub fn reachable(&self, node: NodeId) -> NodeId {
        let Some(at) = self.top.iter().rposition(|s| s.modal) else {
            return node;
        };
        let mut cur = Some(node);
        while let Some(n) = cur {
            if self.top[at..].iter().any(|s| s.node == n) {
                return node;
            }
            cur = self.parent(n);
        }
        self.top[at].node
    }
}
