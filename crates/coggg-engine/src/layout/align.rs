//! Where boxes go in room that is larger or smaller than they are (CSS Box
//! Alignment 3).
//!
//! Sides are told apart by a number: 0 is the left or the top one, 1 the
//! right or the bottom one. What is between them stands for a place between
//! them, so that the offset of a box is that share of the free room.

use crate::dom::NodeId;
use crate::style::{ContentAlign, ItemAlign, Safety};

/// The sides an alignment can mean.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Sides {
    /// Where text and blocks begin in the container.
    pub start: f32,
    /// Where they begin in the box itself.
    pub own: f32,
    /// Where the items of a flex container begin.
    pub flow: f32,
    /// This is about left and right, not about top and bottom.
    pub across: bool,
}

impl Sides {
    /// Left and right, for a container and a box with these directions.
    pub fn across(rtl: bool, own_rtl: bool) -> Sides {
        let of = |rtl| if rtl { 1.0 } else { 0.0 };
        Sides {
            start: of(rtl),
            own: of(own_rtl),
            flow: of(rtl),
            across: true,
        }
    }

    pub const DOWN: Sides = Sides {
        start: 0.0,
        own: 0.0,
        flow: 0.0,
        across: false,
    };
}

/// A place in the free room.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Put {
    pub share: f32,
    /// What is too large goes to the start instead.
    pub safe: bool,
    pub start: f32,
}

impl Put {
    pub fn at(share: f32) -> Put {
        Put {
            share,
            safe: false,
            start: share,
        }
    }

    pub fn offset(self, free: f32) -> f32 {
        let share = if self.safe && free < 0.0 {
            self.start
        } else {
            self.share
        };
        share * free
    }
}

pub(crate) fn item(how: ItemAlign, safety: Safety, s: Sides) -> Put {
    use ItemAlign as A;
    let share = match how {
        A::Start => s.start,
        A::End => 1.0 - s.start,
        A::SelfStart => s.own,
        A::SelfEnd => 1.0 - s.own,
        A::Center => 0.5,
        A::Left if s.across => 0.0,
        A::Right if s.across => 1.0,
        A::Left | A::Right => s.start,
        A::FlexEnd | A::LastBaseline => 1.0 - s.flow,
        A::Normal | A::Stretch | A::FlexStart | A::Baseline => s.flow,
    };
    Put {
        share,
        safe: safety == Safety::Safe,
        start: s.start,
    }
}

/// `justify-content` or `align-content` as if there was one thing alone.
pub(crate) fn alone(how: ContentAlign, safety: Safety, s: Sides) -> Put {
    use ContentAlign as A;
    let mut safe = safety == Safety::Safe;
    let share = match how {
        A::Start | A::Baseline => s.start,
        A::End | A::LastBaseline => 1.0 - s.start,
        A::FlexStart | A::Normal | A::Stretch | A::SpaceBetween => s.flow,
        A::FlexEnd => 1.0 - s.flow,
        A::Center => 0.5,
        A::SpaceAround | A::SpaceEvenly => {
            safe = true;
            0.5
        }
        A::Left if s.across => 0.0,
        A::Right if s.across => 1.0,
        A::Left | A::Right => s.start,
    };
    Put {
        share,
        safe,
        start: s.start,
    }
}

/// How `n` things share `free` pixels: the space before the first, and what
/// is added between them. They follow each other from the side `s.flow` on.
pub(crate) fn content(
    how: ContentAlign,
    safety: Safety,
    s: Sides,
    free: f32,
    n: usize,
) -> (f32, f32) {
    let count = n as f32;
    if free > 0.0 {
        match how {
            ContentAlign::SpaceBetween if n > 1 => return (0.0, free / (count - 1.0)),
            ContentAlign::SpaceAround if n > 0 => return (free / count / 2.0, free / count),
            ContentAlign::SpaceEvenly if n > 0 => {
                let each = free / (count + 1.0);
                return (each, each);
            }
            _ => {}
        }
    }
    let at = alone(how, safety, s).offset(free);
    // From the other side, if that is where they begin.
    (if s.flow > 0.5 { free - at } else { at }, 0.0)
}

/// Where an absolutely positioned box would be if it were not: somewhere in
/// this area.
#[derive(Clone, Copy, Debug)]
pub(crate) struct StaticAt {
    pub node: NodeId,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub across: Put,
    pub down: Put,
    /// Its grid area (x, y, width, height), which counts if the grid is what
    /// it is placed against.
    pub area: Option<[f32; 4]>,
}

impl StaticAt {
    pub fn point(node: NodeId, x: f32, y: f32) -> StaticAt {
        StaticAt {
            node,
            x,
            y,
            w: 0.0,
            h: 0.0,
            across: Put::default(),
            down: Put::default(),
            area: None,
        }
    }

    pub fn shift(&mut self, dx: f32, dy: f32) {
        self.x += dx;
        self.y += dy;
        if let Some(a) = &mut self.area {
            a[0] += dx;
            a[1] += dy;
        }
    }
}
