//! Selectors (Selectors Level 4, most of it): type, universal, class, ID
//! and attribute selectors; the descendant (` `), child (`>`), next-sibling
//! (`+`) and subsequent-sibling (`~`) combinators; structural pseudo-classes
//! (`:first-child`, `:nth-child()`, `:nth-of-type()`, `:root`, `:empty`, …),
//! `:not()`, `:is()` and `:where()`, and the form pseudo-classes
//! (`:checked`, `:disabled`, `:required`, `:placeholder-shown`, …).
//!
//! From 2.0, `:hover`, `:active`, `:focus`, `:focus-visible`,
//! `:focus-within` and `:target` follow [`crate::dom::DynamicState`], and
//! selectors ending in `::before` or `::after` match the elements CoGgg
//! generates for them. `:visited` never matches (so pages can't learn your
//! history), and other pseudo-elements (`::placeholder`, …) match nothing.

use crate::dom::{Document, NodeData, NodeId};
use std::fmt;

/// States of form fields, dialogs and popovers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Live {
    Valid,
    Invalid,
    InRange,
    OutOfRange,
    Default,
    Indeterminate,
    Modal,
    PopoverOpen,
    Open,
    Fullscreen,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttrOp {
    /// `[a]`
    Exists,
    /// `[a=v]`
    Equals,
    /// `[a~=v]`: one of the space-separated words.
    Includes,
    /// `[a|=v]`: `v` or `v-…`.
    DashMatch,
    /// `[a^=v]`
    Prefix,
    /// `[a$=v]`
    Suffix,
    /// `[a*=v]`
    Substring,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AttrSel {
    pub name: String,
    pub op: AttrOp,
    pub value: String,
    /// `[a=v i]`
    pub case_insensitive: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PseudoClass {
    FirstChild,
    LastChild,
    OnlyChild,
    /// `:nth-child(an+b)`: (a, b)
    /// `:nth-child(2n+1 of .a)`: with what is counted, if not everything.
    NthChild(i32, i32, Vec<Selector>),
    NthLastChild(i32, i32, Vec<Selector>),
    FirstOfType,
    LastOfType,
    OnlyOfType,
    NthOfType(i32, i32),
    NthLastOfType(i32, i32),
    Root,
    Empty,
    Not(Vec<Selector>),
    Is(Vec<Selector>),
    Where(Vec<Selector>),
    /// `:link`, `:any-link`: an `<a>` or `<area>` with `href`.
    Link,
    Checked,
    Disabled,
    Enabled,
    Required,
    Optional,
    PlaceholderShown,
    ReadOnly,
    ReadWrite,
    /// `:hover`: the element under the pointer or one of its ancestors.
    Hover,
    /// `:active`: the element the button is held on, or an ancestor.
    Active,
    Focus,
    FocusVisible,
    FocusWithin,
    /// `:target`: the element whose id is the URL fragment.
    Target,
    /// `:has(> img)`: what is looked for, and how it is related.
    Has(Vec<(Combinator, Selector)>),
    /// `:lang(en, fr)`, in lower case.
    Lang(Vec<String>),
    /// `:dir(rtl)`
    Dir(String),
    /// `:scope`: where a script is looking, else the root.
    Scope,
    /// `:state(x)`: what a component says of itself.
    State(String),
    /// `:host`, `:host(.a)`: the element whose shadow tree the rule is in.
    Host(Option<Box<Selector>>),
    /// `:host-context(.a)`: that, inside of something.
    HostContext(Box<Selector>),
    /// `:defined`: not an element still waiting for its script.
    Defined,
    /// `:invalid`, `:popover-open` and other states of single elements.
    Live(Live),
    /// A state CoGgg doesn't track (`:hover`, `:focus`, `:visited`, …):
    /// never matches.
    Dynamic(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Compound {
    /// It has a `*`.
    pub any: bool,
    pub tag: Option<String>,
    pub id: Option<String>,
    pub classes: Vec<String>,
    pub attrs: Vec<AttrSel>,
    pub pseudos: Vec<PseudoClass>,
    /// `::before`, `::placeholder`, … (the selector then matches nothing).
    pub pseudo_element: Option<String>,
    /// `::slotted(.a)`: what is put into a slot of the shadow tree.
    pub slotted: Option<Box<Selector>>,
    /// `::part(a b)`: what a component lets be styled from outside.
    pub parts: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Combinator {
    Descendant,
    Child,
    /// `+`
    NextSibling,
    /// `~`
    SubsequentSibling,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selector {
    /// Compounds from left to right; `combinators[i]` joins
    /// `compounds[i]` and `compounds[i + 1]`.
    pub compounds: Vec<Compound>,
    pub combinators: Vec<Combinator>,
    /// Normalised source text, for display.
    pub text: String,
}

/// Specificity as (inline, ids, classes, types). Ordering is lexicographic,
/// which is the CSS rule.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Specificity {
    pub inline: u8,
    pub ids: u32,
    pub classes: u32,
    pub types: u32,
}

impl Specificity {
    pub const INLINE: Specificity = Specificity {
        inline: 1,
        ids: 0,
        classes: 0,
        types: 0,
    };
}

impl fmt::Display for Specificity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.inline > 0 {
            write!(f, "inline")
        } else {
            write!(f, "({},{},{})", self.ids, self.classes, self.types)
        }
    }
}

fn add(a: Specificity, b: Specificity) -> Specificity {
    Specificity {
        inline: a.inline.max(b.inline),
        ids: a.ids + b.ids,
        classes: a.classes + b.classes,
        types: a.types + b.types,
    }
}

fn max_of(list: &[Selector]) -> Specificity {
    list.iter()
        .map(|s| s.specificity())
        .max()
        .unwrap_or_default()
}

impl Selector {
    pub fn specificity(&self) -> Specificity {
        let mut s = Specificity::default();
        for c in &self.compounds {
            if c.id.is_some() {
                s.ids += 1;
            }
            s.classes += (c.classes.len() + c.attrs.len()) as u32;
            if c.tag.is_some() {
                s.types += 1;
            }
            if c.pseudo_element.is_some() || !c.parts.is_empty() {
                s.types += 1;
            }
            if let Some(l) = &c.slotted {
                s = add(s, l.specificity());
                s.types += 1;
            }
            for p in &c.pseudos {
                match p {
                    PseudoClass::Not(l) | PseudoClass::Is(l) => s = add(s, max_of(l)),
                    PseudoClass::Has(l) => {
                        let most = l.iter().map(|(_, s)| s.specificity()).max();
                        s = add(s, most.unwrap_or_default());
                    }
                    PseudoClass::Where(_) => {}
                    PseudoClass::NthChild(_, _, l) | PseudoClass::NthLastChild(_, _, l) => {
                        s.classes += 1;
                        s = add(s, max_of(l));
                    }
                    PseudoClass::Host(Some(l)) | PseudoClass::HostContext(l) => {
                        s = add(s, l.specificity());
                        s.classes += 1;
                    }
                    _ => s.classes += 1,
                }
            }
        }
        s
    }

    pub fn matches(&self, doc: &Document, node: NodeId) -> bool {
        self.matches_in(doc, node, None)
    }

    /// [`Selector::matches`] for a rule in the shadow tree under `scope`.
    pub fn matches_in(&self, doc: &Document, node: NodeId, scope: Option<NodeId>) -> bool {
        let Some(end) = self.compounds.last() else {
            return false;
        };
        let last = self.compounds.len() - 1;
        // A generated ::before/::after element is matched by selectors that
        // end in that pseudo-element and otherwise match its host.
        let made = doc.generated_pseudo(node);
        if made != end.pseudo_element.as_deref() {
            return false;
        }
        let Some(node) = (match made {
            Some(_) => doc.parent_element(node),
            None => Some(node),
        }) else {
            return false;
        };
        let host = made.is_some();
        if let Some(what) = &end.slotted {
            // Any slot on the way that is in this tree.
            if !what.matches(doc, node) {
                return false;
            }
            let mut slot = doc.slot_of(node);
            while let Some(s) = slot {
                if doc.scope_of(s) == scope {
                    return self.match_at(doc, s, last, host, None, scope);
                }
                slot = doc.slot_of(s);
            }
            return false;
        }
        if !end.parts.is_empty() {
            let Some(outer) = part_host(doc, node, &end.parts, scope) else {
                return false;
            };
            return self.match_at(doc, outer, last, host, None, scope);
        }
        self.match_at(doc, node, last, host, None, scope)
    }

    /// Whether it is about something outside of its own tree: the host, what
    /// is in slots, or parts of components.
    pub fn reaches_out(&self) -> bool {
        self.compounds.last().is_some_and(|c| {
            c.slotted.is_some() || !c.parts.is_empty() || c.pseudos.iter().any(PseudoClass::is_host)
        })
    }

    /// `"before"`/`"after"` when the selector targets that pseudo-element.
    pub fn pseudo_element(&self) -> Option<&str> {
        self.compounds.last()?.pseudo_element.as_deref()
    }

    /// Whether matching depends on pointer, focus or fragment state.
    pub fn is_dynamic(&self) -> bool {
        fn dyn_list(l: &[Selector]) -> bool {
            l.iter().any(|s| s.is_dynamic())
        }
        self.compounds.iter().any(|c| {
            c.pseudos.iter().any(|p| match p {
                PseudoClass::Hover
                | PseudoClass::Active
                | PseudoClass::Focus
                | PseudoClass::FocusVisible
                | PseudoClass::FocusWithin
                | PseudoClass::Target => true,
                PseudoClass::Not(l)
                | PseudoClass::Is(l)
                | PseudoClass::Where(l)
                | PseudoClass::NthChild(_, _, l)
                | PseudoClass::NthLastChild(_, _, l) => dyn_list(l),
                PseudoClass::Host(Some(s)) | PseudoClass::HostContext(s) => s.is_dynamic(),
                PseudoClass::Has(l) => l.iter().any(|(_, s)| s.is_dynamic()),
                _ => false,
            }) || c.slotted.as_ref().is_some_and(|s| s.is_dynamic())
        })
    }

    /// `anchor`: the element the selector must start from, and how, inside
    /// `:has()`.
    fn match_at(
        &self,
        doc: &Document,
        node: NodeId,
        idx: usize,
        host: bool,
        anchor: Option<(Combinator, NodeId)>,
        scope: Option<NodeId>,
    ) -> bool {
        if !compound_matches_ex(&self.compounds[idx], doc, node, host, scope) {
            return false;
        }
        if idx == 0 {
            return anchor.is_none_or(|(how, from)| related(doc, from, how, node));
        }
        let next = |n: NodeId| self.match_at(doc, n, idx - 1, false, anchor, scope);
        let up = |n: NodeId| above(doc, n, scope);
        match self.combinators[idx - 1] {
            Combinator::Child => match up(node) {
                Some(p) => next(p),
                None => false,
            },
            Combinator::Descendant => {
                let mut cur = up(node);
                while let Some(p) = cur {
                    if next(p) {
                        return true;
                    }
                    cur = up(p);
                }
                false
            }
            Combinator::NextSibling => match prev_element_sibling(doc, node) {
                Some(p) => next(p),
                None => false,
            },
            Combinator::SubsequentSibling => {
                let mut cur = prev_element_sibling(doc, node);
                while let Some(p) = cur {
                    if next(p) {
                        return true;
                    }
                    cur = prev_element_sibling(doc, p);
                }
                false
            }
        }
    }
}

/// The element above `node` as a rule in the shadow tree `scope` sees it: at
/// the top of the tree, its host.
fn above(doc: &Document, node: NodeId, scope: Option<NodeId>) -> Option<NodeId> {
    match scope {
        Some(root) if doc.parent(node) == Some(root) => doc.host_of(root),
        Some(root) if doc.host_of(root) == Some(node) => None,
        _ => doc.parent_element(node),
    }
}

/// The component in the tree `scope` that has `node` as one of these parts,
/// itself or passed on (`exportparts`).
fn part_host(
    doc: &Document,
    node: NodeId,
    parts: &[String],
    scope: Option<NodeId>,
) -> Option<NodeId> {
    let own = doc.element(node)?.attr("part")?;
    let mut names: Vec<String> = own.split_ascii_whitespace().map(str::to_string).collect();
    let mut root = doc.scope_of(node)?;
    for _ in 0..50 {
        let host = doc.host_of(root)?;
        if doc.scope_of(host) == scope {
            return parts.iter().all(|p| names.contains(p)).then_some(host);
        }
        let passed = doc.element(host)?.attr("exportparts")?;
        names = passed
            .split(',')
            .filter_map(|p| {
                let (a, b) = p.split_once(':').unwrap_or((p, p));
                let known = names.iter().any(|n| n == a.trim());
                known.then(|| b.trim().to_string())
            })
            .collect();
        root = doc.scope_of(host)?;
    }
    None
}

impl PseudoClass {
    fn is_host(&self) -> bool {
        match self {
            PseudoClass::Host(_) | PseudoClass::HostContext(_) => true,
            PseudoClass::Is(l) | PseudoClass::Where(l) | PseudoClass::Not(l) => l.iter().any(|s| {
                s.compounds
                    .last()
                    .is_some_and(|c| c.pseudos.iter().any(PseudoClass::is_host))
            }),
            _ => false,
        }
    }
}

/// Whether `node` is where `how` leads to from `from`.
fn related(doc: &Document, from: NodeId, how: Combinator, node: NodeId) -> bool {
    match how {
        Combinator::Child => doc.parent_element(node) == Some(from),
        Combinator::Descendant => node != from && doc.contains(from, node),
        Combinator::NextSibling => prev_element_sibling(doc, node) == Some(from),
        Combinator::SubsequentSibling => {
            let (all, at) = element_siblings(doc, node);
            all[..at].contains(&from)
        }
    }
}

/// `:has()`: whether an element that `s` matches is related to `node` so.
fn has(doc: &Document, node: NodeId, how: Combinator, s: &Selector) -> bool {
    let last = s.compounds.len() - 1;
    let fits = |n: NodeId| {
        doc.element(n).is_some() && s.match_at(doc, n, last, false, Some((how, node)), None)
    };
    let below = |top: NodeId| doc.descendants(top).into_iter().skip(1).any(fits);
    match how {
        Combinator::Child if last == 0 => doc.node(node).children.iter().copied().any(fits),
        Combinator::Child | Combinator::Descendant => below(node),
        Combinator::NextSibling | Combinator::SubsequentSibling => {
            let (all, at) = element_siblings(doc, node);
            let mut after = all[at + 1..].iter().copied();
            after.any(|n| fits(n) || (last > 0 && below(n)))
        }
    }
}

/// Element siblings of `node` (including itself) and its index among them.
fn element_siblings(doc: &Document, node: NodeId) -> (Vec<NodeId>, usize) {
    let Some(parent) = doc.parent(node) else {
        return (vec![node], 0);
    };
    let sibs: Vec<NodeId> = doc
        .node(parent)
        .children
        .iter()
        .copied()
        .filter(|&c| doc.element(c).is_some() && !doc.is_generated(c))
        .collect();
    let i = sibs.iter().position(|&c| c == node).unwrap_or(0);
    (sibs, i)
}

fn prev_element_sibling(doc: &Document, node: NodeId) -> Option<NodeId> {
    let (sibs, i) = element_siblings(doc, node);
    (i > 0).then(|| sibs[i - 1])
}

/// Whether 1-based position `pos` fits `an+b`.
fn nth(a: i32, b: i32, pos: i32) -> bool {
    if a == 0 {
        pos == b
    } else {
        let n = pos - b;
        n % a == 0 && n / a >= 0
    }
}

fn attr_matches(sel: &AttrSel, value: Option<&str>) -> bool {
    let Some(v) = value else { return false };
    if sel.op == AttrOp::Exists {
        return true;
    }
    let (v, want) = if sel.case_insensitive {
        (v.to_ascii_lowercase(), sel.value.to_ascii_lowercase())
    } else {
        (v.to_string(), sel.value.clone())
    };
    match sel.op {
        AttrOp::Exists => true,
        AttrOp::Equals => v == want,
        AttrOp::Includes => !want.is_empty() && v.split_ascii_whitespace().any(|w| w == want),
        AttrOp::DashMatch => v == want || v.starts_with(&format!("{want}-")),
        AttrOp::Prefix => !want.is_empty() && v.starts_with(&want),
        AttrOp::Suffix => !want.is_empty() && v.ends_with(&want),
        AttrOp::Substring => !want.is_empty() && v.contains(&want),
    }
}

fn is_form_control(tag: &str) -> bool {
    matches!(tag, "input" | "textarea" | "select" | "button")
}

/// A form control is disabled by its own attribute or a disabled
/// `<fieldset>` around it.
fn disabled(doc: &Document, node: NodeId) -> bool {
    let Some(el) = doc.element(node) else {
        return false;
    };
    if !(is_form_control(&el.tag) || matches!(el.tag.as_str(), "option" | "optgroup" | "fieldset"))
    {
        return false;
    }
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

fn pseudo_matches(p: &PseudoClass, doc: &Document, node: NodeId, scope: Option<NodeId>) -> bool {
    let el = doc.element(node).expect("element");
    let tag = el.tag.as_str();
    let same_type = |sibs: &[NodeId]| -> Vec<NodeId> {
        sibs.iter()
            .copied()
            .filter(|&s| doc.tag(s) == Some(tag))
            .collect()
    };
    match p {
        PseudoClass::FirstChild => element_siblings(doc, node).1 == 0,
        PseudoClass::LastChild => {
            let (s, i) = element_siblings(doc, node);
            i + 1 == s.len()
        }
        PseudoClass::OnlyChild => element_siblings(doc, node).0.len() == 1,
        PseudoClass::NthChild(a, b, of) | PseudoClass::NthLastChild(a, b, of) => {
            let last = matches!(p, PseudoClass::NthLastChild(..));
            let (mut s, _) = element_siblings(doc, node);
            if !of.is_empty() {
                s.retain(|n| of.iter().any(|x| x.matches_in(doc, *n, scope)));
            }
            s.iter()
                .position(|n| *n == node)
                .is_some_and(|i| nth(*a, *b, if last { s.len() - i } else { i + 1 } as i32))
        }
        PseudoClass::FirstOfType | PseudoClass::LastOfType | PseudoClass::OnlyOfType => {
            let (s, _) = element_siblings(doc, node);
            let t = same_type(&s);
            match p {
                PseudoClass::FirstOfType => t.first() == Some(&node),
                PseudoClass::LastOfType => t.last() == Some(&node),
                _ => t.len() == 1,
            }
        }
        PseudoClass::NthOfType(a, b) | PseudoClass::NthLastOfType(a, b) => {
            let (s, _) = element_siblings(doc, node);
            let t = same_type(&s);
            let i = t.iter().position(|&x| x == node).unwrap_or(0);
            let pos = if matches!(p, PseudoClass::NthOfType(..)) {
                i + 1
            } else {
                t.len() - i
            };
            nth(*a, *b, pos as i32)
        }
        PseudoClass::Root => doc.document_element() == Some(node),
        PseudoClass::Empty => doc
            .node(node)
            .children
            .iter()
            .all(|&c| match &doc.node(c).data {
                NodeData::Comment(_) => true,
                NodeData::Text(t) => t.is_empty(),
                _ => doc.is_generated(c),
            }),
        PseudoClass::Not(list) => !list.iter().any(|s| s.matches_in(doc, node, scope)),
        PseudoClass::Is(list) | PseudoClass::Where(list) => {
            list.iter().any(|s| s.matches_in(doc, node, scope))
        }
        PseudoClass::State(name) => {
            let of = doc.shadows.states.get(&node);
            of.is_some_and(|all| all.contains(name))
        }
        PseudoClass::Host(what) => {
            scope.is_some_and(|r| doc.host_of(r) == Some(node))
                && what.as_ref().is_none_or(|s| s.matches(doc, node))
        }
        PseudoClass::HostContext(what) => {
            let mut cur = Some(node).filter(|n| scope.is_some_and(|r| doc.host_of(r) == Some(*n)));
            while let Some(n) = cur {
                if what.matches(doc, n) {
                    return true;
                }
                cur = doc.flat_parent(n);
            }
            false
        }
        PseudoClass::Link => matches!(tag, "a" | "area") && el.attr("href").is_some(),
        PseudoClass::Checked => match tag {
            "input" => {
                matches!(
                    el.attr("type").map(|t| t.to_ascii_lowercase()).as_deref(),
                    Some("checkbox" | "radio")
                ) && doc.is_on(node, "checked")
            }
            "option" => doc.is_on(node, "selected"),
            _ => false,
        },
        PseudoClass::Disabled => disabled(doc, node),
        PseudoClass::Enabled => {
            (is_form_control(tag) || matches!(tag, "option" | "optgroup" | "fieldset"))
                && !disabled(doc, node)
        }
        PseudoClass::Required => {
            matches!(tag, "input" | "textarea" | "select") && el.attr("required").is_some()
        }
        PseudoClass::Optional => {
            matches!(tag, "input" | "textarea" | "select") && el.attr("required").is_none()
        }
        PseudoClass::PlaceholderShown => {
            matches!(tag, "input" | "textarea")
                && el.attr("placeholder").is_some()
                && match tag {
                    "input" => el.attr("value").is_none_or(str::is_empty),
                    _ => doc.text_content(node).is_empty(),
                }
        }
        PseudoClass::ReadOnly | PseudoClass::ReadWrite => {
            let editable = (matches!(tag, "input" | "textarea")
                && el.attr("readonly").is_none()
                && !disabled(doc, node))
                || !matches!(tag, "input" | "textarea") && doc.is_editable(node);
            (*p == PseudoClass::ReadWrite) == editable
        }
        PseudoClass::Hover => is_self_or_ancestor(doc, node, doc.state.hover),
        PseudoClass::Active => is_self_or_ancestor(doc, node, doc.state.active),
        PseudoClass::Focus => focused(doc, node),
        PseudoClass::FocusVisible => doc.state.focus_visible && focused(doc, node),
        PseudoClass::FocusWithin => is_self_or_ancestor(doc, node, doc.state.focus),
        PseudoClass::Target => doc
            .state
            .target
            .as_deref()
            .is_some_and(|t| !t.is_empty() && el.id() == Some(t)),
        PseudoClass::Has(list) => list.iter().any(|(how, s)| has(doc, node, *how, s)),
        PseudoClass::Lang(wanted) => {
            let mut cur = Some(node);
            let mut found = None;
            while let (Some(n), None) = (cur, &found) {
                found = doc.element(n).and_then(|e| e.attr("lang"));
                cur = doc.parent_element(n);
            }
            let lang = found.unwrap_or("").to_ascii_lowercase();
            wanted.iter().any(|w| {
                let rest = lang.strip_prefix(w.as_str());
                rest.is_some_and(|r| r.is_empty() || r.starts_with('-'))
            })
        }
        PseudoClass::Dir(wanted) => {
            let mut cur = Some(node);
            let mut found = None;
            while let (Some(n), None) = (cur, &found) {
                let dir = doc.element(n).and_then(|e| e.attr("dir"));
                found = dir.filter(|d| ["ltr", "rtl"].iter().any(|w| d.eq_ignore_ascii_case(w)));
                cur = doc.parent_element(n);
            }
            found.unwrap_or("ltr").eq_ignore_ascii_case(wanted)
        }
        PseudoClass::Scope => doc.scope.or_else(|| doc.document_element()) == Some(node),
        PseudoClass::Defined => !tag.contains('-') || doc.custom_elements.contains(tag),
        PseudoClass::Live(state) => live(doc, node, *state),
        PseudoClass::Dynamic(_) => false,
    }
}

fn live(doc: &Document, node: NodeId, state: Live) -> bool {
    use crate::{forms, validity};
    let Some(el) = doc.element(node) else {
        return false;
    };
    let tag = el.tag.as_str();
    match state {
        Live::Valid | Live::Invalid => {
            let wrong = |n: NodeId| validity::applies(doc, n) && !validity::check(doc, n).ok();
            let any = match tag {
                "form" => forms::form_controls(doc, node).into_iter().any(wrong),
                "fieldset" => doc.descendants(node).into_iter().any(wrong),
                _ if validity::applies(doc, node) => wrong(node),
                _ => return false,
            };
            any == (state == Live::Invalid)
        }
        Live::InRange | Live::OutOfRange => {
            if !["min", "max"].iter().any(|a| el.attr(a).is_some()) || !validity::applies(doc, node)
            {
                return false;
            }
            let v = validity::check(doc, node);
            (v.range_underflow || v.range_overflow) == (state == Live::OutOfRange)
        }
        // The form's first submit button, and what is chosen to begin with.
        Live::Default => match forms::control_type(doc, node) {
            Some(forms::ControlType::Submit | forms::ControlType::ImageButton) => {
                forms::form_owner(doc, node).is_some_and(|f| {
                    let submits = |c: &NodeId| {
                        matches!(
                            forms::control_type(doc, *c),
                            Some(forms::ControlType::Submit | forms::ControlType::ImageButton)
                        )
                    };
                    forms::form_controls(doc, f).into_iter().find(submits) == Some(node)
                })
            }
            Some(forms::ControlType::Checkbox | forms::ControlType::Radio) => {
                el.attr("checked").is_some()
            }
            _ => tag == "option" && el.attr("selected").is_some(),
        },
        Live::Indeterminate => match forms::control_type(doc, node) {
            Some(forms::ControlType::Checkbox) => doc.indeterminate.contains(&node),
            Some(forms::ControlType::Radio) => {
                !forms::is_checked(doc, node)
                    && !forms::radio_group(doc, node)
                        .iter()
                        .any(|&r| forms::is_checked(doc, r))
            }
            _ => tag == "progress" && el.attr("value").is_none(),
        },
        Live::Modal => doc.is_modal(node),
        Live::PopoverOpen => doc.is_popover_open(node),
        Live::Open => matches!(tag, "details" | "dialog") && el.attr("open").is_some(),
        Live::Fullscreen => doc.full == Some(node),
    }
}

/// Whether `node` has the focus, or something in its shadow tree has.
fn focused(doc: &Document, node: NodeId) -> bool {
    let mut at = doc.state.focus;
    while let Some(n) = at {
        if n == node {
            return true;
        }
        at = doc.scope_of(n).and_then(|r| doc.host_of(r));
    }
    false
}

/// Whether `node` is `target` or one of its ancestors.
fn is_self_or_ancestor(doc: &Document, node: NodeId, target: Option<NodeId>) -> bool {
    let mut cur = target;
    while let Some(n) = cur {
        if n == node {
            return true;
        }
        cur = doc.flat_parent(n);
    }
    false
}

/// `host`: the compound is being tested against a generated element's host,
/// so its pseudo-element part is already accounted for.
fn compound_matches_ex(
    c: &Compound,
    doc: &Document,
    node: NodeId,
    host: bool,
    scope: Option<NodeId>,
) -> bool {
    let Some(el) = doc.element(node) else {
        return false;
    };
    if c.pseudo_element.is_some() && !host {
        return false;
    }
    if doc.is_generated(node) {
        return false;
    }
    // From inside its shadow tree, an element is nothing but the host.
    if scope.is_some_and(|r| doc.host_of(r) == Some(node)) {
        return c.tag.is_none()
            && c.id.is_none()
            && c.classes.is_empty()
            && c.attrs.is_empty()
            && !c.any
            && c.pseudos.iter().any(PseudoClass::is_host)
            && c.pseudos
                .iter()
                .all(|p| pseudo_matches(p, doc, node, scope));
    }
    if let Some(t) = &c.tag {
        if *t != el.tag {
            return false;
        }
    }
    if let Some(id) = &c.id {
        if el.id() != Some(id.as_str()) {
            return false;
        }
    }
    c.classes.iter().all(|cl| el.has_class(cl))
        && c.attrs.iter().all(|a| attr_matches(a, el.attr(&a.name)))
        && c.pseudos
            .iter()
            .all(|p| pseudo_matches(p, doc, node, scope))
}

fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '-' || c == '_' || !c.is_ascii()
}

struct Parser<'a> {
    c: &'a [char],
    i: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<char> {
        self.c.get(self.i).copied()
    }

    fn skip_ws(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.i += 1;
        }
    }

    fn ident(&mut self) -> Option<String> {
        let start = self.i;
        let mut out = String::new();
        while let Some(c) = self.peek() {
            if is_ident_char(c) {
                out.push(c);
                self.i += 1;
            } else if c == '\\' && self.c.get(self.i + 1).is_some_and(|n| *n != '\n') {
                // An escape (CSS Syntax 3, 4.3.7): up to six hex digits and
                // one white space after them (`.f\2003 g`), or a character
                // kept as it is (`.md\:flex`).
                self.i += 1;
                let hex: String = self.c[self.i..]
                    .iter()
                    .take(6)
                    .take_while(|c| c.is_ascii_hexdigit())
                    .collect();
                if hex.is_empty() {
                    out.push(self.c[self.i]);
                    self.i += 1;
                    continue;
                }
                self.i += hex.len();
                let code = u32::from_str_radix(&hex, 16).unwrap_or(0);
                out.push(match char::from_u32(code) {
                    Some(ch) if code != 0 => ch,
                    _ => '\u{FFFD}',
                });
                if self
                    .peek()
                    .is_some_and(|w| matches!(w, ' ' | '\t' | '\n' | '\r' | '\u{c}'))
                {
                    self.i += 1;
                }
            } else {
                break;
            }
        }
        (self.i != start).then_some(out)
    }

    /// The text up to the matching `)`, for a functional pseudo-class.
    fn paren_arg(&mut self) -> Option<String> {
        let mut depth = 1;
        let start = self.i;
        while let Some(c) = self.peek() {
            match c {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        let s: String = self.c[start..self.i].iter().collect();
                        self.i += 1;
                        return Some(s);
                    }
                }
                _ => {}
            }
            self.i += 1;
        }
        None
    }

    fn attr(&mut self) -> Option<AttrSel> {
        // After '['.
        self.skip_ws();
        let name = self.ident()?.to_ascii_lowercase();
        self.skip_ws();
        let op = match self.peek()? {
            ']' => {
                self.i += 1;
                return Some(AttrSel {
                    name,
                    op: AttrOp::Exists,
                    value: String::new(),
                    case_insensitive: false,
                });
            }
            '=' => {
                self.i += 1;
                AttrOp::Equals
            }
            c @ ('~' | '|' | '^' | '$' | '*') => {
                self.i += 1;
                if self.peek() != Some('=') {
                    return None;
                }
                self.i += 1;
                match c {
                    '~' => AttrOp::Includes,
                    '|' => AttrOp::DashMatch,
                    '^' => AttrOp::Prefix,
                    '$' => AttrOp::Suffix,
                    _ => AttrOp::Substring,
                }
            }
            _ => return None,
        };
        self.skip_ws();
        let value = match self.peek()? {
            q @ ('"' | '\'') => {
                self.i += 1;
                let mut v = String::new();
                loop {
                    let c = self.peek()?;
                    self.i += 1;
                    if c == q {
                        break;
                    }
                    if c == '\\' {
                        if let Some(n) = self.peek() {
                            v.push(n);
                            self.i += 1;
                        }
                        continue;
                    }
                    v.push(c);
                }
                v
            }
            _ => self.ident()?,
        };
        self.skip_ws();
        let mut case_insensitive = false;
        if matches!(self.peek(), Some('i' | 'I' | 's' | 'S')) {
            case_insensitive = matches!(self.peek(), Some('i' | 'I'));
            self.i += 1;
            self.skip_ws();
        }
        if self.peek() != Some(']') {
            return None;
        }
        self.i += 1;
        Some(AttrSel {
            name,
            op,
            value,
            case_insensitive,
        })
    }

    fn pseudo(&mut self, comp: &mut Compound) -> Option<()> {
        // After ':'.
        if self.peek() == Some(':') {
            self.i += 1;
            let name = self.ident()?.to_ascii_lowercase();
            let mut arg = None;
            if self.peek() == Some('(') {
                self.i += 1;
                arg = Some(self.paren_arg()?);
            }
            match (name.as_str(), arg) {
                ("slotted", Some(a)) => {
                    let mut l = parse_selector_list(&a)?;
                    let one = l.pop().filter(|s| l.is_empty() && s.compounds.len() == 1)?;
                    comp.slotted = Some(Box::new(one));
                    return Some(());
                }
                ("part", Some(a)) => {
                    comp.parts = a.split_whitespace().map(str::to_string).collect();
                    return (!comp.parts.is_empty()).then_some(());
                }
                _ => {}
            }
            comp.pseudo_element = Some(name);
            return Some(());
        }
        let name = self.ident()?.to_ascii_lowercase();
        if self.peek() == Some('(') {
            self.i += 1;
            let arg = self.paren_arg()?;
            let p = match name.as_str() {
                "not" => PseudoClass::Not(parse_selector_list(&arg)?),
                "is" | "matches" | "-webkit-any" | "-moz-any" => {
                    PseudoClass::Is(parse_forgiving(&arg))
                }
                "where" => PseudoClass::Where(parse_forgiving(&arg)),
                "nth-child" | "nth-last-child" | "nth-of-type" | "nth-last-of-type" => {
                    let low = arg.to_ascii_lowercase();
                    let at = low.find(" of ").filter(|_| name.ends_with("child"));
                    let ab = at.map_or(&arg[..], |i| &arg[..i]);
                    let of = match at {
                        Some(i) => parse_selector_list(&arg[i + 4..])?,
                        None => Vec::new(),
                    };
                    let (a, b) = parse_nth(ab)?;
                    match name.as_str() {
                        "nth-child" => PseudoClass::NthChild(a, b, of),
                        "nth-last-child" => PseudoClass::NthLastChild(a, b, of),
                        "nth-of-type" => PseudoClass::NthOfType(a, b),
                        _ => PseudoClass::NthLastOfType(a, b),
                    }
                }
                "has" => PseudoClass::Has(relative_list(&arg)?),
                "lang" => PseudoClass::Lang(
                    arg.split(',')
                        .map(|l| l.trim().trim_matches(['"', '\'']).to_ascii_lowercase())
                        .filter(|l| !l.is_empty())
                        .collect(),
                ),
                "dir" => PseudoClass::Dir(arg.trim().to_ascii_lowercase()),
                "host" | "host-context" => {
                    let mut l = parse_selector_list(&arg)?;
                    let one = l.pop().filter(|s| l.is_empty() && s.compounds.len() == 1)?;
                    match name.as_str() {
                        "host" => PseudoClass::Host(Some(Box::new(one))),
                        _ => PseudoClass::HostContext(Box::new(one)),
                    }
                }
                "state" => PseudoClass::State(arg.trim().to_string()),
                "active-view-transition-type" => PseudoClass::Dynamic(name),
                _ => return None,
            };
            comp.pseudos.push(p);
            return Some(());
        }
        let p = match name.as_str() {
            "first-child" => PseudoClass::FirstChild,
            "last-child" => PseudoClass::LastChild,
            "only-child" => PseudoClass::OnlyChild,
            "first-of-type" => PseudoClass::FirstOfType,
            "last-of-type" => PseudoClass::LastOfType,
            "only-of-type" => PseudoClass::OnlyOfType,
            "root" => PseudoClass::Root,
            "empty" => PseudoClass::Empty,
            "link" | "any-link" => PseudoClass::Link,
            "checked" => PseudoClass::Checked,
            "disabled" => PseudoClass::Disabled,
            "enabled" => PseudoClass::Enabled,
            "required" => PseudoClass::Required,
            "optional" => PseudoClass::Optional,
            "placeholder-shown" => PseudoClass::PlaceholderShown,
            "read-only" => PseudoClass::ReadOnly,
            "read-write" => PseudoClass::ReadWrite,
            // Old single-colon pseudo-elements.
            "before" | "after" | "first-line" | "first-letter" => {
                comp.pseudo_element = Some(name);
                return Some(());
            }
            "hover" => PseudoClass::Hover,
            "active" => PseudoClass::Active,
            "focus" => PseudoClass::Focus,
            "focus-visible" => PseudoClass::FocusVisible,
            "focus-within" => PseudoClass::FocusWithin,
            "target" => PseudoClass::Target,
            "scope" => PseudoClass::Scope,
            "defined" => PseudoClass::Defined,
            "valid" => PseudoClass::Live(Live::Valid),
            "invalid" => PseudoClass::Live(Live::Invalid),
            "in-range" => PseudoClass::Live(Live::InRange),
            "out-of-range" => PseudoClass::Live(Live::OutOfRange),
            "default" => PseudoClass::Live(Live::Default),
            "indeterminate" => PseudoClass::Live(Live::Indeterminate),
            "modal" => PseudoClass::Live(Live::Modal),
            "popover-open" => PseudoClass::Live(Live::PopoverOpen),
            "open" => PseudoClass::Live(Live::Open),
            "fullscreen" => PseudoClass::Live(Live::Fullscreen),
            "host" => PseudoClass::Host(None),
            // What CoGgg has none of: films playing and so on.
            "visited"
            | "target-within"
            | "user-invalid"
            | "user-valid"
            | "autofill"
            | "-webkit-autofill"
            | "playing"
            | "paused"
            | "local-link"
            | "past"
            | "current"
            | "future"
            | "muted"
            | "seeking"
            | "buffering"
            | "stalled"
            | "picture-in-picture"
            | "active-view-transition"
            | "blank"
            | "target-current" => PseudoClass::Dynamic(name),
            _ => return None,
        };
        comp.pseudos.push(p);
        Some(())
    }

    fn compound(&mut self) -> Option<Compound> {
        let mut comp = Compound::default();
        let mut any = false;
        while let Some(c) = self.peek() {
            match c {
                '*' if !any => {
                    self.i += 1;
                    comp.any = true;
                }
                '#' | '.' => {
                    self.i += 1;
                    let name = self.ident()?;
                    if name.starts_with(|c: char| c.is_ascii_digit()) {
                        return None;
                    }
                    if c == '#' {
                        comp.id = Some(name);
                    } else {
                        comp.classes.push(name);
                    }
                }
                '[' => {
                    self.i += 1;
                    comp.attrs.push(self.attr()?);
                }
                ':' => {
                    self.i += 1;
                    self.pseudo(&mut comp)?;
                }
                c if !any && is_ident_char(c) => {
                    let name = self.ident()?;
                    if name.starts_with(|c: char| c.is_ascii_digit()) {
                        return None;
                    }
                    comp.tag = Some(name.to_ascii_lowercase());
                }
                _ => break,
            }
            any = true;
        }
        any.then_some(comp)
    }

    /// One complex selector, stopping before `,`, `)` or the end.
    fn complex(&mut self) -> Option<Selector> {
        self.skip_ws();
        let start = self.i;
        let mut compounds = Vec::new();
        let mut combinators = Vec::new();
        loop {
            let comp = self.compound()?;
            compounds.push(comp);
            let before_ws = self.i;
            self.skip_ws();
            let comb = match self.peek() {
                None | Some(',') | Some(')') => {
                    self.i = before_ws;
                    break;
                }
                Some('>') => {
                    self.i += 1;
                    Combinator::Child
                }
                Some('+') => {
                    self.i += 1;
                    Combinator::NextSibling
                }
                Some('~') => {
                    self.i += 1;
                    Combinator::SubsequentSibling
                }
                Some(_) if self.i > before_ws => Combinator::Descendant,
                Some(_) => return None,
            };
            combinators.push(comb);
            self.skip_ws();
        }
        let text = self.c[start..self.i]
            .iter()
            .collect::<String>()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        Some(Selector {
            compounds,
            combinators,
            text,
        })
    }
}

/// `an+b`, `odd`, `even`, `n`, `-n+3`, `5`.
fn parse_nth(s: &str) -> Option<(i32, i32)> {
    let s: String = s
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_ascii_lowercase();
    match s.as_str() {
        "odd" => return Some((2, 1)),
        "even" => return Some((2, 0)),
        _ => {}
    }
    if let Some(npos) = s.find('n') {
        let a = match &s[..npos] {
            "" | "+" => 1,
            "-" => -1,
            t => t.parse().ok()?,
        };
        let rest = &s[npos + 1..];
        let b = if rest.is_empty() {
            0
        } else {
            rest.trim_start_matches('+').parse().ok()?
        };
        Some((a, b))
    } else {
        Some((0, s.parse().ok()?))
    }
}

/// Parse one complex selector. Returns `None` for anything outside the
/// supported grammar, which makes the whole rule invalid, as CSS requires.
pub fn parse_selector(input: &str) -> Option<Selector> {
    let chars: Vec<char> = input.trim().chars().collect();
    if chars.is_empty() {
        return None;
    }
    let mut p = Parser { c: &chars, i: 0 };
    let s = p.complex()?;
    p.skip_ws();
    (p.i == chars.len()).then_some(s)
}

/// What `:has()` takes: selectors that may start with a combinator.
fn relative_list(input: &str) -> Option<Vec<(Combinator, Selector)>> {
    let one = |s: &String| {
        let s = s.trim();
        let (how, rest) = match s.chars().next()? {
            '>' => (Combinator::Child, &s[1..]),
            '+' => (Combinator::NextSibling, &s[1..]),
            '~' => (Combinator::SubsequentSibling, &s[1..]),
            _ => (Combinator::Descendant, s),
        };
        let selector = parse_selector(rest)?;
        // `:has()` can't be inside another.
        let nested = |c: &Compound| c.pseudos.iter().any(|p| matches!(p, PseudoClass::Has(_)));
        (!selector.compounds.iter().any(nested)).then_some((how, selector))
    };
    split_list(input).iter().map(one).collect()
}

/// Split a selector list at top-level commas (not inside parentheses,
/// brackets or quotes).
fn split_list(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut place = super::Nest::default();
    let mut cur = String::new();
    for c in input.chars() {
        if place.plain(c) && c == ',' {
            out.push(std::mem::take(&mut cur));
            continue;
        }
        cur.push(c);
    }
    out.push(cur);
    out
}

/// Parse a comma-separated selector list. Any invalid member invalidates
/// the list.
pub fn parse_selector_list(input: &str) -> Option<Vec<Selector>> {
    if super::nested_too_deeply(input) {
        return None;
    }
    split_list(input)
        .iter()
        .map(|s| parse_selector(s))
        .collect()
}

/// `:is()` and `:where()` take a forgiving list: invalid members are
/// dropped instead of invalidating the rule.
fn parse_forgiving(input: &str) -> Vec<Selector> {
    split_list(input)
        .iter()
        .filter_map(|s| parse_selector(s))
        .collect()
}
