//! How far a change of one element reaches (4.0): which others may match
//! other rules when its class, its attributes or its state change. Worked
//! out once from the selectors of all style sheets.

use crate::css::selector::{Combinator, Compound, Live, PseudoClass, Selector};
use crate::css::Stylesheet;
use std::collections::HashMap;

/// Whose rules may change. Several at once are added up.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Far(u8);

impl Far {
    /// The element itself.
    pub const OWN: Far = Far(1);
    /// All that is in it.
    pub const BELOW: Far = Far(2);
    /// All that is in its parent.
    pub const BESIDE: Far = Far(4);
    /// Those it is in (`:has()`).
    pub const ABOVE: Far = Far(8);
    /// Any element of the page.
    pub const PAGE: Far = Far(16);

    pub fn has(self, o: Far) -> bool {
        self.0 & o.0 > 0
    }

    pub fn none(self) -> bool {
        self.0 == 0
    }
}

impl std::ops::BitOr for Far {
    type Output = Far;
    fn bitor(self, o: Far) -> Far {
        Far(self.0 | o.0)
    }
}

impl std::ops::BitOrAssign for Far {
    fn bitor_assign(&mut self, o: Far) {
        self.0 |= o.0;
    }
}

/// What the selectors of all sheets ask about.
#[derive(Debug, Default)]
pub struct Reach {
    classes: HashMap<String, Far>,
    ids: HashMap<String, Far>,
    attrs: HashMap<String, Far>,
    /// `:hover`, `:active`, `:focus` and `:focus-visible`, `:focus-within`,
    /// `:target`.
    pub hover: Far,
    pub active: Far,
    pub focus: Far,
    pub within: Far,
    pub target: Far,
    /// States that HTML attributes give an element: `:checked`, `:disabled`.
    pub state: Far,
    /// States that depend on other elements, such as `:invalid` on a form.
    pub form: Far,
    /// Its place among its siblings: `:first-child`, `:nth-child()`.
    pub place: Far,
    pub empty: Far,
    /// Something comes into or leaves an element and `+` or `~` may see it.
    pub siblings: bool,
    /// `:has()` may see it.
    pub has: Far,
    /// `:modal` and `:popover-open`.
    pub top: Far,
    /// Rules about containers.
    pub containers: bool,
}

impl Reach {
    pub fn of(sheets: &[Stylesheet]) -> Reach {
        let mut r = Reach::default();
        let mut seen = std::collections::HashSet::new();
        for s in sheets {
            r.containers |= !s.containers.is_empty();
            // Copies of a component have the same rules.
            if seen.insert(std::sync::Arc::as_ptr(&s.rules)) {
                for sel in s.rules.iter().flat_map(|r| &r.selectors) {
                    r.selector(sel, Far::OWN);
                }
            }
        }
        r
    }

    pub fn class(&self, name: &str) -> Far {
        self.classes.get(name).copied().unwrap_or_default()
    }

    pub fn id(&self, name: &str) -> Far {
        self.ids.get(name).copied().unwrap_or_default()
    }

    pub fn attr(&self, name: &str) -> Far {
        self.attrs.get(name).copied().unwrap_or_default()
    }

    /// `end`: who is meant if the last part of `s` matches.
    fn selector(&mut self, s: &Selector, end: Far) {
        let last = s.compounds.len().saturating_sub(1);
        for (i, c) in s.compounds.iter().enumerate() {
            let far = if i == last {
                end
            } else {
                let how = s.combinators[i];
                self.siblings |=
                    matches!(how, Combinator::NextSibling | Combinator::SubsequentSibling);
                match how {
                    Combinator::Descendant | Combinator::Child => Far::BELOW,
                    Combinator::NextSibling | Combinator::SubsequentSibling => Far::BESIDE,
                }
                .then(end)
            };
            self.compound(c, far);
        }
    }

    fn compound(&mut self, c: &Compound, end: Far) {
        // What is in a slot, or a part, is inside of what the rest is about.
        let far = match c.slotted.is_some() || !c.parts.is_empty() {
            true => Far::BELOW.then(end),
            false => end,
        };
        let add = |map: &mut HashMap<String, Far>, name: &String| {
            *map.entry(name.clone()).or_default() |= far;
        };
        c.classes.iter().for_each(|n| add(&mut self.classes, n));
        c.id.iter().for_each(|n| add(&mut self.ids, n));
        for a in &c.attrs {
            add(&mut self.attrs, &a.name);
        }
        if let Some(s) = &c.slotted {
            // The rest of the selector is about the slot it is in.
            self.selector(s, end);
        }
        if !c.parts.is_empty() {
            *self.attrs.entry("part".into()).or_default() |= end;
            *self.attrs.entry("exportparts".into()).or_default() |= far;
        }
        for p in &c.pseudos {
            self.pseudo(p, far);
        }
    }

    fn pseudo(&mut self, p: &PseudoClass, far: Far) {
        use PseudoClass as P;
        match p {
            P::Hover => self.hover |= far,
            P::Active => self.active |= far,
            P::Focus | P::FocusVisible => self.focus |= far,
            P::FocusWithin => self.within |= far,
            P::Target => self.target |= far,
            P::FirstChild
            | P::LastChild
            | P::OnlyChild
            | P::FirstOfType
            | P::LastOfType
            | P::OnlyOfType
            | P::NthOfType(..)
            | P::NthLastOfType(..) => self.place |= far,
            P::NthChild(_, _, of) | P::NthLastChild(_, _, of) => {
                self.place |= far;
                for s in of {
                    self.selector(s, Far::BESIDE.then(far));
                }
            }
            P::Empty => self.empty |= far,
            P::Not(l) | P::Is(l) | P::Where(l) => l.iter().for_each(|s| self.selector(s, far)),
            P::Host(Some(s)) => self.selector(s, far),
            P::HostContext(s) => self.selector(s, Far::BELOW.then(far)),
            P::Link
            | P::Checked
            | P::Disabled
            | P::Enabled
            | P::Required
            | P::Optional
            | P::PlaceholderShown
            | P::ReadOnly
            | P::ReadWrite
            | P::State(_)
            | P::Defined => self.state |= far,
            P::Live(Live::Modal | Live::PopoverOpen | Live::Fullscreen) => self.top |= far,
            P::Live(Live::Open) => self.state |= far,
            P::Live(_) => self.form |= far,
            P::Lang(_) => *self.attrs.entry("lang".into()).or_default() |= Far::BELOW.then(far),
            P::Dir(_) => *self.attrs.entry("dir".into()).or_default() |= Far::BELOW.then(far),
            P::Has(l) => {
                for (how, s) in l {
                    // From what is looked for back to who looks, and on.
                    let beside =
                        matches!(how, Combinator::NextSibling | Combinator::SubsequentSibling)
                            || s.combinators.iter().any(|c| {
                                matches!(c, Combinator::NextSibling | Combinator::SubsequentSibling)
                            });
                    let back = match far == Far::OWN && !beside {
                        true => Far::ABOVE,
                        false => Far::PAGE,
                    };
                    self.has |= back;
                    for c in &s.compounds {
                        self.compound(c, back);
                    }
                }
            }
            P::Root | P::Scope | P::Host(None) | P::Dynamic(_) => {}
        }
    }
}

impl Far {
    /// The first step of a way that goes on to `end`.
    fn then(self, end: Far) -> Far {
        // `:has()` starts over from someone else.
        if end.has(Far::ABOVE) || end.has(Far::PAGE) {
            return Far::PAGE;
        }
        // From a sibling, or from inside, one stays in the parent.
        match end.has(Far::BESIDE) && self == Far::BELOW {
            true => Far::BELOW,
            false => self,
        }
    }
}
