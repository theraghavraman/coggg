//! The way from a page's process to `coggg --graphics` and back: through
//! the window, as for films ([`crate::media::line`]), which passes on what
//! it doesn't look into.

use super::{seen, News};
use crate::room::shared::Shared;
use coggg_gl::card::{Can, Card, Order, Plain};
use std::collections::HashMap;
use std::sync::mpsc::{channel, Sender};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::Duration;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

type Way = Box<dyn Fn(Vec<u8>) + Send + Sync>;

static WAY: OnceLock<Way> = OnceLock::new();
static MEMORY: OnceLock<Shared> = OnceLock::new();

/// Large answers are in this memory.
pub fn see(m: Shared) {
    let _ = MEMORY.set(m);
}

/// Bytes that are gathered before they are sent off without a question.
const MUCH: usize = 1 << 20;
/// How long to wait for the process to start, and for an answer.
const START: Duration = Duration::from_secs(5);
const ANSWER: Duration = Duration::from_secs(20);

#[derive(Default)]
struct Far {
    /// What it said first; `Some(None)` if there is no card.
    can: Option<Option<Can>>,
    greeters: Vec<Sender<()>>,
    /// Another for each process there was.
    turn: u64,
    /// How many ended by themselves.
    ended: u32,
    asked: HashMap<u64, Sender<Vec<u8>>>,
    next: u64,
    /// Answers whose memory is free again.
    looked: Vec<u64>,
}

static FAR: Mutex<Option<Far>> = Mutex::new(None);

fn far<T>(f: impl FnOnce(&mut Far) -> T) -> T {
    f(lock(&FAR).get_or_insert_with(Default::default))
}

/// Orders go this way from now on, and new 3D contexts use the card.
pub fn go_through(way: Way) {
    let _ = WAY.set(way);
    coggg_gl::card::find_with(Box::new(find));
}

/// Something came from `coggg --graphics`.
pub fn heard(bytes: &[u8]) {
    let Some(mut n) = News::from_bytes(bytes) else {
        return;
    };
    if let News::Placed { ask, turn, at, len } = n {
        let mut bytes = vec![0; (len as usize).min(crate::room::shared::SIZE)];
        if !MEMORY.get().is_some_and(|m| m.read(at, &mut bytes)) {
            bytes.clear();
        }
        // Said with the next orders: this thread must not wait for anybody.
        far(|f| f.looked.push(turn));
        n = News::Answer { ask, bytes };
    }
    far(|f| match n {
        News::Hello { can, .. } => {
            f.can = Some(can);
            f.greeters.clear();
        }
        News::Answer { ask, bytes } => {
            if let Some(a) = f.asked.remove(&ask) {
                let _ = a.send(bytes);
            }
        }
        News::Placed { .. } => {}
        News::Gone => {
            f.turn += 1;
            // Without a card it ends by itself, and isn't asked again.
            if !matches!(f.can, Some(None)) {
                f.ended += 1;
                f.can = (f.ended >= 3).then_some(None);
            }
            f.greeters.clear();
            f.asked.clear();
            f.looked.clear();
        }
    });
}

/// The card, if there is one. The first who asks waits until it is known.
fn find() -> Option<Box<dyn Card>> {
    let way = WAY.get()?;
    let known = |f: &mut Far| f.can.clone().map(|c| (c, f.turn));
    let (can, turn) = match far(known) {
        Some(k) => k,
        None => {
            let (tx, rx) = channel();
            let first = far(|f| {
                f.greeters.push(tx);
                f.greeters.len() == 1
            });
            if first {
                // Nothing to do yet: this starts it.
                way(vec![0; 8]);
            }
            // Its end of the line is dropped when the word is there.
            let _ = rx.recv_timeout(START);
            far(|f| {
                if f.can.is_none() {
                    // Too slow, or it ended: no card from now on.
                    f.can = Some(None);
                }
                (f.can.clone().flatten(), f.turn)
            })
        }
    };
    Some(Box::new(Line {
        can: can?,
        turn,
        said: vec![0; 8],
        gone: false,
    }))
}

/// A context's end of the line.
struct Line {
    can: Can,
    turn: u64,
    /// Orders that aren't sent yet, after room for a question's number.
    said: Vec<u8>,
    gone: bool,
}

impl Line {
    fn send(&mut self, ask: u64) {
        let mut b = std::mem::replace(&mut self.said, vec![0; 8]);
        b[..8].copy_from_slice(&ask.to_le_bytes());
        if let Some(way) = WAY.get() {
            far(|f| std::mem::take(&mut f.looked))
                .into_iter()
                .for_each(|t| way(seen(t)));
            way(b);
        }
    }
}

impl Card for Line {
    fn can(&self) -> &Can {
        &self.can
    }

    fn say(&mut self, o: Order) {
        if self.gone() {
            return;
        }
        let now = matches!(o, Order::Flush {});
        o.put(&mut self.said);
        if now || self.said.len() > MUCH {
            self.send(0);
        }
    }

    fn ask(&mut self, o: Order) -> Option<Vec<u8>> {
        if self.gone() {
            return None;
        }
        o.put(&mut self.said);
        let (tx, rx) = channel();
        let id = far(|f| {
            f.next += 1;
            f.asked.insert(f.next, tx);
            f.next
        });
        self.send(id);
        let r = rx.recv_timeout(ANSWER).ok().filter(|b| !b.is_empty());
        if r.is_none() {
            self.gone = true;
            far(|f| f.asked.remove(&id));
        }
        r
    }

    fn gone(&self) -> bool {
        self.gone || far(|f| f.turn != self.turn)
    }
}
