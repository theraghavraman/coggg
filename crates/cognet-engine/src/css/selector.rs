//! Selectors: type, class, ID and universal compounds joined by descendant
//! (` `) and child (`>`) combinators.

use crate::dom::{Document, NodeId};
use std::fmt;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Compound {
    pub tag: Option<String>,
    pub id: Option<String>,
    pub classes: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Combinator {
    Descendant,
    Child,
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

impl Selector {
    pub fn specificity(&self) -> Specificity {
        let mut s = Specificity::default();
        for c in &self.compounds {
            if c.id.is_some() {
                s.ids += 1;
            }
            s.classes += c.classes.len() as u32;
            if c.tag.is_some() {
                s.types += 1;
            }
        }
        s
    }

    pub fn matches(&self, doc: &Document, node: NodeId) -> bool {
        if self.compounds.is_empty() {
            return false;
        }
        self.match_from(doc, node, self.compounds.len() - 1)
    }

    fn match_from(&self, doc: &Document, node: NodeId, idx: usize) -> bool {
        if !compound_matches(&self.compounds[idx], doc, node) {
            return false;
        }
        if idx == 0 {
            return true;
        }
        match self.combinators[idx - 1] {
            Combinator::Child => match doc.parent_element(node) {
                Some(p) => self.match_from(doc, p, idx - 1),
                None => false,
            },
            Combinator::Descendant => {
                let mut cur = doc.parent_element(node);
                while let Some(p) = cur {
                    if self.match_from(doc, p, idx - 1) {
                        return true;
                    }
                    cur = doc.parent_element(p);
                }
                false
            }
        }
    }
}

fn compound_matches(c: &Compound, doc: &Document, node: NodeId) -> bool {
    let Some(el) = doc.element(node) else {
        return false;
    };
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
}

fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '-' || c == '_' || !c.is_ascii()
}

/// Parse one complex selector. Returns `None` for anything outside the
/// supported grammar (pseudo-classes, attribute selectors, `+`, `~`, ...),
/// which makes the whole rule invalid, as CSS requires.
pub fn parse_selector(input: &str) -> Option<Selector> {
    let chars: Vec<char> = input.trim().chars().collect();
    if chars.is_empty() {
        return None;
    }
    let mut compounds = Vec::new();
    let mut combinators = Vec::new();
    let mut i = 0;
    let mut pending: Option<Combinator> = None;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            if !compounds.is_empty() && pending.is_none() {
                pending = Some(Combinator::Descendant);
            }
            i += 1;
            continue;
        }
        if c == '>' {
            if compounds.is_empty() || pending == Some(Combinator::Child) {
                return None;
            }
            pending = Some(Combinator::Child);
            i += 1;
            continue;
        }
        // Parse a compound.
        let mut comp = Compound::default();
        let mut any = false;
        while i < chars.len() {
            let c = chars[i];
            if c == '*' {
                if any {
                    return None;
                }
                i += 1;
                any = true;
            } else if c == '#' || c == '.' {
                i += 1;
                let start = i;
                while i < chars.len() && is_ident_char(chars[i]) {
                    i += 1;
                }
                if i == start {
                    return None;
                }
                let name: String = chars[start..i].iter().collect();
                if name.starts_with(|c: char| c.is_ascii_digit()) {
                    return None;
                }
                if c == '#' {
                    comp.id = Some(name);
                } else {
                    comp.classes.push(name);
                }
                any = true;
            } else if is_ident_char(c) && !any {
                let start = i;
                while i < chars.len() && is_ident_char(chars[i]) {
                    i += 1;
                }
                let name: String = chars[start..i].iter().collect();
                if name.starts_with(|c: char| c.is_ascii_digit()) {
                    return None;
                }
                comp.tag = Some(name.to_ascii_lowercase());
                any = true;
            } else if c.is_whitespace() || c == '>' {
                break;
            } else {
                // ':', '[', '+', '~', ',' (handled by caller), escapes, ...
                return None;
            }
        }
        if !any {
            return None;
        }
        if !compounds.is_empty() {
            combinators.push(pending.take().unwrap_or(Combinator::Descendant));
        }
        pending = None;
        compounds.push(comp);
    }
    if pending == Some(Combinator::Child) || compounds.is_empty() {
        return None;
    }
    let text = chars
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

/// Parse a comma-separated selector list. Any invalid member invalidates
/// the list.
pub fn parse_selector_list(input: &str) -> Option<Vec<Selector>> {
    input.split(',').map(parse_selector).collect()
}
