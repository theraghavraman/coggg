//! What `webrtc.js` asks: tracks of sound, and the connections of a page.
//!
//! Scripts have numbers for both. They are the process's own, so that a
//! graph ([`crate::media::sound`]) can find a track by its number.

use super::line::Line;
use super::voices::{self, From, OnMicrophone, Track};
use crate::mail::Address;
use coggg_browser::calls::{CallNews, CallOrder, Helper};
use coggg_browser::wire::Bytes;
use coggg_media::voice::clean::Wants;
use coggg_media::voice::jitter::How;
use coggg_media::voice::pipe::Pipe;
use coggg_script::{Answer, Datum};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use url::Url;

const MOST_CALLS: usize = 32;
const MOST_TRACKS: usize = 1000;

static TRACKS: Mutex<Option<HashMap<u64, Arc<Track>>>> = Mutex::new(None);

fn tracks() -> MutexGuard<'static, Option<HashMap<u64, Arc<Track>>>> {
    TRACKS.lock().unwrap_or_else(|e| e.into_inner())
}

fn new_number() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

pub fn track(id: u64) -> Option<Arc<Track>> {
    tracks().as_ref()?.get(&id).cloned()
}

fn keep(id: u64, t: Track) {
    tracks()
        .get_or_insert_with(Default::default)
        .insert(id, Arc::new(t));
}

/// A track for what a graph makes.
pub fn made() -> (u64, Arc<Pipe>) {
    let pipe: Arc<Pipe> = Arc::default();
    let id = new_number();
    keep(
        id,
        Track {
            pipe: pipe.clone(),
            on: Arc::new(AtomicBool::new(true)),
            loud: Arc::default(),
            from: From::Graph,
        },
    );
    (id, pipe)
}

fn let_go(id: u64) {
    let gone = tracks().as_mut().and_then(|t| t.remove(&id));
    let Some(t) = gone else { return };
    // Whoever sends or plays it has it still.
    t.on.store(false, Ordering::Relaxed);
    if let From::Microphone(_) = t.from {
        voices::microphone_done(id);
    }
}

/// A connection.
struct Made {
    /// Its number for [`voices`].
    number: u64,
    line: Arc<Line>,
}

impl Drop for Made {
    fn drop(&mut self) {
        voices::hush(self.number, None);
    }
}

/// All of a page's.
#[derive(Default)]
pub struct Calls {
    made: HashMap<u64, Made>,
    tracks: HashSet<u64>,
}

impl Drop for Calls {
    fn drop(&mut self) {
        self.tracks.drain().for_each(let_go);
    }
}

fn no<T>(name: &str, why: &str) -> Result<T, (String, String)> {
    Err((name.into(), why.into()))
}

fn how(s: &str) -> How {
    match s {
        "pcmu" => How::MuLaw,
        "pcma" => How::ALaw,
        _ => How::Opus,
    }
}

/// "111 opus;0 pcmu"
fn pairs(s: &str) -> Vec<(u8, String)> {
    let one = |p: &str| {
        let (n, what) = p.split_once(' ')?;
        Some((n.parse().ok()?, what.to_string()))
    };
    s.split(';').filter_map(one).collect()
}

impl Calls {
    pub fn is_empty(&self) -> bool {
        self.made.is_empty() && self.tracks.is_empty()
    }

    /// A graph made this one: it ends with the page.
    pub fn owns(&mut self, track: u64) {
        self.tracks.insert(track);
    }

    pub fn ask(&mut self, what: &str, v: &[Datum], home: &Address, page: &Url) -> Answer {
        let n = |i: usize| v.get(i).map_or(0.0, Datum::number);
        let u = |i: usize| n(i).max(0.0) as u64;
        let on = |i: usize| v.get(i) == Some(&Datum::Flag(true));
        let text = |i: usize| v.get(i).map_or("", Datum::text).to_string();
        let some = |i: usize| match v.get(i) {
            Some(Datum::Number(n)) if *n >= 0.0 => Some(*n as u16),
            _ => None,
        };
        let id = u(0);
        match what {
            "open" => return self.open(id, on(1), &v[2.min(v.len())..], home, page),
            "close" => {
                self.made.remove(&id);
                return Ok(Vec::new());
            }
            "microphone" | "copy" if self.tracks.len() >= MOST_TRACKS => {
                return no("NotReadableError", "There are too many tracks");
            }
            // The page's number for news of it, and its wishes.
            "microphone" => {
                let wants = Wants {
                    echo: on(1),
                    noise: on(2),
                    level: on(3),
                };
                let new = new_number();
                // It may be told of before it is kept.
                self.tracks.insert(new);
                keep(new, voices::microphone(new, wants, telling(id, home)));
                return Ok(vec![(new as f64).into()]);
            }
            "copy" => {
                let Some(old) = track(id) else {
                    return Ok(vec![0.0.into()]);
                };
                let new = new_number();
                if let From::Microphone(_) = old.from {
                    voices::microphone_copy(new, telling(u(1), home));
                }
                self.tracks.insert(new);
                keep(
                    new,
                    Track {
                        pipe: old.pipe.clone(),
                        on: Arc::new(AtomicBool::new(old.on.load(Ordering::Relaxed))),
                        loud: old.loud.clone(),
                        from: old.from.clone(),
                    },
                );
                return Ok(vec![(new as f64).into()]);
            }
            "on" => {
                if let Some(t) = track(id) {
                    t.on.store(on(1), Ordering::Relaxed);
                }
                return Ok(Vec::new());
            }
            "stop" => {
                if self.tracks.remove(&id) {
                    let_go(id);
                }
                return Ok(Vec::new());
            }
            "loud" => {
                let loud = track(id).map(|t| f32::from_bits(t.loud.load(Ordering::Relaxed)));
                return Ok(vec![f64::from(loud.unwrap_or(0.0)).into()]);
            }
            _ => {}
        }
        let Some(m) = self.made.get(&id) else {
            return no("InvalidStateError", "The connection is closed");
        };
        let order = |o: CallOrder| {
            m.line.order(o);
            Ok(Vec::new())
        };
        match what {
            "look" => order(CallOrder::Look {}),
            "rename" => order(CallOrder::Rename {}),
            "again" => order(CallOrder::Again {
                user: text(1),
                word: text(2),
            }),
            "try" => order(CallOrder::Try { way: text(1) }),
            "connect" => order(CallOrder::Connect {
                controls: on(1),
                first: on(2),
                user: text(3),
                word: text(4),
                print: text(5),
                messages: on(6),
                kinds: pairs(&text(7)),
                extras: pairs(&text(8)),
            }),
            // mid, own number, theirs
            "voice" => {
                let to = text(3);
                order(CallOrder::Voice {
                    mid: text(1),
                    from: n(2) as u32,
                    to: to.split(' ').filter_map(|n| n.parse().ok()).collect(),
                })
            }
            // name: a track of what will come.
            "listen" if self.tracks.len() >= MOST_TRACKS => {
                no("OperationError", "There are too many tracks")
            }
            "listen" => {
                let new = new_number();
                keep(new, voices::expect(m.number, &text(1)));
                self.tracks.insert(new);
                Ok(vec![(new as f64).into()])
            }
            // name, mid, what may come
            "bind" => {
                let kinds = pairs(&text(3)).into_iter();
                let kinds = kinds.map(|(n, w)| (n, how(&w))).collect();
                voices::bind(m.number, &text(1), &text(2), kinds);
                Ok(Vec::new())
            }
            // name, mid, kind, how, track or 0.
            "send" => {
                let t = track(u(5));
                let (mid, kind, how) = (text(2), n(3) as u8, how(&text(4)));
                voices::send(m.number, &m.line, &text(1), &mid, kind, how, t.as_deref());
                Ok(Vec::new())
            }
            "hush" => {
                voices::hush(m.number, Some(&text(1)));
                match text(2) {
                    m if m.is_empty() => Ok(Vec::new()),
                    mid => order(CallOrder::Hush { mid }),
                }
            }
            "channel" => order(CallOrder::Channel {
                number: n(1) as u32,
                label: text(2),
                protocol: text(3),
                ordered: on(4),
                long: some(5),
                often: some(6),
                known: some(7),
            }),
            "say" => order(CallOrder::Send {
                number: n(1) as u32,
                binary: matches!(v.get(2), Some(Datum::Bytes(_))),
                bytes: match v.get(2) {
                    Some(Datum::Bytes(b)) => Bytes(b.clone()),
                    _ => Bytes(text(2).into_bytes()),
                },
            }),
            "shut" => order(CallOrder::Shut {
                number: n(1) as u32,
            }),
            "count" => order(CallOrder::Count { ask: u(1) }),
            // name: what is known here of a voice from there.
            "received" => {
                let Some((s, last)) = voices::received(m.number, &text(1)) else {
                    return Ok(Vec::new());
                };
                let mut out: Vec<Datum> = [
                    s.packets as f64,
                    s.bytes as f64,
                    s.lost as f64,
                    s.late as f64,
                    s.given as f64,
                    s.made_up as f64,
                    s.jitter,
                    s.energy,
                    f64::from(s.loud),
                ]
                .map(Datum::from)
                .to_vec();
                if let Some((from, time, level)) = last {
                    out.extend([f64::from(from), time as f64, f64::from(level)].map(Datum::from));
                }
                Ok(out)
            }
            "sent" => {
                let s = voices::sent(m.number, &text(1));
                Ok(s.map_or(Vec::new(), |(e, t)| vec![e.into(), t.into()]))
            }
            _ => Ok(Vec::new()),
        }
    }

    /// `more`: address, name and word of each server that helps.
    fn open(
        &mut self,
        id: u64,
        relay_only: bool,
        more: &[Datum],
        home: &Address,
        page: &Url,
    ) -> Answer {
        if self.made.len() >= MOST_CALLS {
            return no("OperationError", "There are too many connections");
        }
        let number = new_number();
        let home = home.clone();
        let tell = move |n: CallNews| said(number, id, &home, n);
        let Some(line) = Line::new(Arc::new(tell)) else {
            return no("OperationError", "No connection can be made");
        };
        let helper = |c: &[Datum]| Helper {
            url: c[0].text().into(),
            user: c[1].text().into(),
            word: c[2].text().into(),
        };
        line.order(CallOrder::Open {
            helpers: more.chunks_exact(3).map(helper).collect(),
            // The window knows these; without rooms, this is the window.
            shy: !super::voices::has_microphone(),
            relay_only,
            proxied: coggg_browser::calls::proxied(Some(page)),
            inside: coggg_browser::scriptnet::is_private_host(page),
        });
        let line = Arc::new(line);
        self.made.insert(id, Made { number, line });
        Ok(Vec::new())
    }
}

fn telling(id: u64, home: &Address) -> OnMicrophone {
    let home = home.clone();
    Arc::new(move |hears, why| match hears {
        true => home.tell(id, "hears", Vec::new()),
        false => home.tell(id, "deaf", vec![Datum::Text(why.into())]),
    })
}

/// Tell the page what happened, but for voices, which go their own way.
fn said(number: u64, id: u64, home: &Address, n: CallNews) {
    let num = |n: u32| Datum::Number(f64::from(n));
    let opt = |n: Option<u16>| n.map_or(Datum::None, |n| Datum::Number(f64::from(n)));
    let (kind, values) = match n {
        CallNews::Voice {
            mid,
            kind,
            number: n,
            time,
            from,
            level,
            bytes,
        } => {
            return voices::came(number, &mid, kind, n, time, from, level, bytes.0);
        }
        CallNews::Names { user, word, print } => {
            ("names", vec![user.into(), word.into(), print.into()])
        }
        CallNews::Way { way, url } => ("way", vec![way.into(), url.into()]),
        CallNews::AllWays {} => ("ways", Vec::new()),
        CallNews::State { state } => ("state", vec![f64::from(state).into()]),
        CallNews::Ready {} => ("ready", Vec::new()),
        CallNews::Channel {
            number,
            label,
            protocol,
            ordered,
            long,
            often,
            id,
        } => (
            "channel",
            vec![
                num(number),
                label.into(),
                protocol.into(),
                Datum::Flag(ordered),
                opt(long),
                opt(often),
                num(id.into()),
            ],
        ),
        CallNews::Open { number, id } => ("open", vec![num(number), num(id.into())]),
        CallNews::Message {
            number,
            binary,
            bytes,
        } => {
            let d = match binary {
                true => Datum::Bytes(bytes.0),
                false => Datum::Text(String::from_utf8_lossy(&bytes.0).into_owned()),
            };
            ("message", vec![num(number), d])
        }
        CallNews::Sent { number, bytes } => ("sent", vec![num(number), (bytes as f64).into()]),
        CallNews::Shut { number } => ("shut", vec![num(number)]),
        CallNews::Over {} => ("over", Vec::new()),
        CallNews::Counts {
            ask,
            numbers,
            words,
        } => {
            let mut all = vec![(ask as f64).into()];
            for (k, v) in numbers {
                all.extend([Datum::Text(k), v.into()]);
            }
            for (k, v) in words {
                all.extend([Datum::Text(k), Datum::Text(v)]);
            }
            ("counts", all)
        }
        CallNews::Failed { why } => ("failed", vec![why.into()]),
    };
    home.tell(id, kind, values);
}
