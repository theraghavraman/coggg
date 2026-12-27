//! WebGL with the graphics card (4.3), in a process of its own.
//!
//! A page's process keeps the state of its 3D contexts and says in short
//! orders what is to be drawn ([`coggg_gl::card`]); `coggg --graphics`, one
//! for each room that draws in three dimensions, does it with the card and
//! gives the picture back. Only that process ever hands a page's shaders to
//! the card's driver. It has walls like a room's, and if it ends, or the
//! driver fails, the page's process goes on drawing with the processor.
//!
//! * [`drawer`] draws.
//! * [`process`] is `coggg --graphics`.
//! * [`line`] is the way there from a page's process.

pub mod drawer;
pub mod line;
pub mod process;

use coggg_gl::card::{Can, Plain};

/// In place of a question's number: what follows is the number of an answer
/// that was looked at.
const SEEN: u64 = u64::MAX;

/// Tell `coggg --graphics` that an answer's memory is free again.
fn seen(turn: u64) -> Vec<u8> {
    let mut w = Vec::new();
    [SEEN, turn].put(&mut w);
    w
}

/// What `coggg --graphics` says.
#[derive(Debug, PartialEq)]
pub enum News {
    /// First of all: what the card can do, or why it isn't used; and what
    /// is in place of the walls.
    Hello {
        can: Option<Can>,
        why: String,
        walls: String,
    },
    /// The answer to a question, by its number.
    Answer { ask: u64, bytes: Vec<u8> },
    /// The same, but the bytes are in the memory both see, from `at`. Say
    /// that it is free again with [`seen`].
    Placed {
        ask: u64,
        turn: u64,
        at: u64,
        len: u64,
    },
    /// The process ended (said by who started it).
    Gone,
}

impl News {
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut w = Vec::new();
        match self {
            News::Hello { can, why, walls } => {
                w.push(0);
                can.put(&mut w);
                why.put(&mut w);
                walls.put(&mut w);
            }
            News::Answer { ask, bytes } => {
                w.reserve(bytes.len() + 9);
                w.push(1);
                ask.put(&mut w);
                w.extend(bytes);
            }
            News::Gone => w.push(2),
            News::Placed { ask, turn, at, len } => {
                w.push(3);
                [*ask, *turn, *at, *len].put(&mut w);
            }
        }
        w
    }

    pub fn from_bytes(mut b: &[u8]) -> Option<News> {
        let r = &mut b;
        Some(match u8::get(r)? {
            0 => News::Hello {
                can: Plain::get(r)?,
                why: Plain::get(r)?,
                walls: Plain::get(r)?,
            },
            1 => News::Answer {
                ask: Plain::get(r)?,
                bytes: r.to_vec(),
            },
            2 => News::Gone,
            3 => {
                let [ask, turn, at, len] = Plain::get(r)?;
                News::Placed { ask, turn, at, len }
            }
            _ => return None,
        })
    }
}
