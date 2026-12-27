//! The way from a page's process to `coggg --media` and back.
//!
//! In a room it leads through the window, which starts the process when it
//! is first needed ([`Projector`]) and passes the messages on without
//! looking into them. Without rooms this process starts it itself.

use super::{News, Order, CODECS};
use crate::room::shared::{spawn_with, Shared};
use coggg_browser::wire::{from_bytes, read_frame, to_bytes, write_frame, Bytes};
use coggg_media::film::Codec;
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

type Tell = Arc<dyn Fn(Vec<u8>) + Send + Sync>;

/// `coggg --media` or `coggg --graphics` for one room: started by the first
/// order, and again by the next one if it ended.
pub struct Projector {
    exe: PathBuf,
    /// What the program is started with.
    how: Vec<&'static str>,
    /// Memory it shares with the room.
    memory: Option<Arc<Shared>>,
    /// What is said when it ends.
    gone: Vec<u8>,
    /// What its first word says of its sandbox.
    hello: fn(&[u8]) -> Option<String>,
    watch: Watch,
    tell: Tell,
}

/// What `coggg://processes` shows of a [`Projector`]: its process, and
/// what that said of its sandbox.
#[derive(Clone, Default)]
pub struct Watch {
    running: Arc<Mutex<Option<Running>>>,
    sandbox: Arc<Mutex<String>>,
}

impl Watch {
    /// The process there is now.
    pub fn pid(&self) -> Option<u32> {
        lock(&self.running).as_ref().map(|r| r.child.id())
    }

    pub fn sandbox(&self) -> String {
        lock(&self.sandbox).clone()
    }
}

struct Running {
    number: u64,
    child: Child,
    input: ChildStdin,
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Projector {
    /// `tell` gets what the process says, from another thread.
    pub fn new(exe: PathBuf, quiet: bool, tell: Tell) -> Projector {
        let mut how = vec!["--media"];
        if quiet {
            how.push("--no-sound");
        }
        let hello = |b: &[u8]| match from_bytes::<News>(b) {
            Ok(News::Hello { sandbox }) => Some(sandbox),
            _ => None,
        };
        Projector {
            exe,
            how,
            memory: None,
            gone: to_bytes(&News::Gone {}),
            hello,
            watch: Watch::default(),
            tell,
        }
    }

    /// The same for `coggg --graphics`, without a sandbox if `open`.
    pub fn of_pictures(
        exe: PathBuf,
        open: bool,
        memory: Option<Arc<Shared>>,
        tell: Tell,
    ) -> Projector {
        use crate::graphics::News;
        let mut how = vec!["--graphics"];
        if open {
            how.push("--no-sandbox");
        }
        let hello = |b: &[u8]| match News::from_bytes(b)? {
            News::Hello { can, why, walls } => Some(match can {
                Some(c) => format!("{}; {walls}", c.name),
                None => format!("no graphics card: {why}; {walls}"),
            }),
            _ => None,
        };
        Projector {
            exe,
            how,
            memory,
            gone: News::Gone.to_bytes(),
            hello,
            watch: Watch::default(),
            tell,
        }
    }

    /// The same for `coggg --microphone` (5.1).
    pub fn of_microphone(exe: PathBuf, open: bool, tell: Tell) -> Projector {
        use crate::calls::MicNews;
        let mut how = vec!["--microphone"];
        if open {
            how.push("--no-sandbox");
        }
        let hello = |b: &[u8]| match from_bytes::<MicNews>(b) {
            Ok(MicNews::Hello { sandbox }) => Some(sandbox),
            _ => None,
        };
        Projector {
            exe,
            how,
            memory: None,
            gone: to_bytes(&MicNews::Gone {}),
            hello,
            watch: Watch::default(),
            tell,
        }
    }

    /// Pass on an [`Order`]; an empty one means that nothing is played any
    /// more, and ends the process.
    pub fn order(&self, bytes: &[u8]) {
        let mut running = lock(&self.watch.running);
        if bytes.is_empty() {
            *running = None;
            return;
        }
        if running.is_none() {
            *running = self.start();
        }
        let sent = match &mut *running {
            Some(r) => write_frame(&mut r.input, bytes).is_ok(),
            None => false,
        };
        drop(running);
        if !sent {
            (self.tell)(self.gone.clone());
        }
    }

    fn start(&self) -> Option<Running> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let mut c = Command::new(&self.exe);
        c.args(&self.how);
        c.stdin(Stdio::piped()).stdout(Stdio::piped());
        let memory: Vec<&Shared> = self.memory.iter().map(|m| &**m).collect();
        let mut child = spawn_with(c, &memory).ok()?;
        let (input, mut output) = (child.stdin.take()?, child.stdout.take()?);
        let (tell, running) = (self.tell.clone(), self.watch.running.clone());
        let said = self.watch.sandbox.clone();
        let (gone, hello) = (self.gone.clone(), self.hello);
        let read = move || {
            let mut first = true;
            while let Ok(Some(f)) = read_frame(&mut output) {
                if std::mem::take(&mut first) {
                    if let Some(sandbox) = hello(&f) {
                        *lock(&said) = sandbox;
                    }
                }
                tell(f);
            }
            // It is another one by now if this one was ended on purpose.
            let mut r = lock(&running);
            if r.as_ref().is_some_and(|r| r.number == number) {
                *r = None;
                drop(r);
                tell(gone);
            }
        };
        let thread = std::thread::Builder::new().name("films".into());
        thread.spawn(read).ok()?;
        Some(Running {
            number,
            child,
            input,
        })
    }

    /// The process there is now.
    pub fn pid(&self) -> Option<u32> {
        self.watch.pid()
    }

    pub fn watch(&self) -> Watch {
        self.watch.clone()
    }
}

type Way = Box<dyn Fn(Vec<u8>) + Send + Sync>;
type Listener = Arc<dyn Fn(News) + Send + Sync>;

static WAY: OnceLock<Way> = OnceLock::new();
static HEARD: AtomicBool = AtomicBool::new(false);
static LISTENERS: Mutex<Option<HashMap<u64, Listener>>> = Mutex::new(None);

/// Orders go this way from now on: in a room, to the window.
pub fn go_through(way: Way) {
    let _ = WAY.set(way);
}

/// Somebody listens: there is a window. Without one films make no sound.
pub fn be_heard() {
    HEARD.store(true, Ordering::Relaxed);
}

static PROGRAM: OnceLock<PathBuf> = OnceLock::new();

/// Start this program to play films, instead of this one itself (tests).
pub fn program(exe: PathBuf) {
    let _ = PROGRAM.set(exe);
}

fn way() -> &'static Way {
    WAY.get_or_init(|| {
        let exe = PROGRAM.get().cloned();
        let exe = exe.unwrap_or_else(crate::room::host::Rooms::default_exe);
        let quiet = !HEARD.load(Ordering::Relaxed);
        let p = Projector::new(exe, quiet, Arc::new(|b| heard(&b)));
        Box::new(move |b| p.order(&b))
    })
}

pub fn order(o: &Order) {
    way()(to_bytes(o));
}

/// A new number for a film; `f` hears what is said of it, on another thread.
pub fn listen(f: Listener) -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    lock(&LISTENERS)
        .get_or_insert_with(Default::default)
        .insert(id, f);
    id
}

/// Nobody wants to hear of a film any more. After the last one the process
/// can go.
pub fn close(id: u64) {
    let mut all = lock(&LISTENERS);
    if let Some(l) = all.as_mut() {
        if l.remove(&id).is_some() {
            order(&Order::Close { player: id });
            if l.is_empty() {
                way()(Vec::new());
            }
        }
    }
}

/// Something came from `coggg --media`.
pub fn heard(bytes: &[u8]) {
    // It reads what strangers have made: what it says may be nonsense.
    let Ok(n) = from_bytes::<News>(bytes) else {
        return;
    };
    let player = match &n {
        News::Hello { .. } => return,
        News::Missing { what } => {
            let _ = MISSING.set(what.clone());
            return;
        }
        News::Answer { ask, .. } | News::Unpacked { ask, .. } => *ask,
        News::Time { player, .. }
        | News::Want { player, .. }
        | News::Picture { player, .. }
        | News::Ended { player, .. }
        | News::Heard { player, .. }
        | News::Failed { player, .. } => *player,
        News::Gone {} => {
            let all: Vec<Listener> = lock(&LISTENERS)
                .iter()
                .flat_map(|l| l.values().cloned())
                .collect();
            all.iter().for_each(|f| f(News::Gone {}));
            return;
        }
    };
    let f = lock(&LISTENERS)
        .as_ref()
        .and_then(|l| l.get(&player).cloned());
    if let Some(f) = f {
        f(n);
    }
}

/// What the system lacks to play films, once `coggg --media` has said so.
static MISSING: OnceLock<String> = OnceLock::new();

/// Why no decoder could be found for a film.
pub fn why_not() -> &'static str {
    MISSING
        .get()
        .map_or("this computer has no decoder for it", String::as_str)
}

/// Whether this computer can play such films and sounds. The first question
/// waits for the answers to all of them.
pub fn can(codec: Codec) -> bool {
    static KNOWN: Mutex<Option<[bool; CODECS.len()]>> = Mutex::new(None);
    if matches!(codec, Codec::Pcm(_)) {
        return true;
    }
    let mut known = lock(&KNOWN);
    let all = known.get_or_insert_with(|| {
        let (tx, rx) = channel();
        let ask = |(i, _): (usize, &Codec)| {
            let tx: Sender<(usize, bool)> = tx.clone();
            let id = listen(Arc::new(move |n| {
                let can = matches!(n, News::Answer { can: true, .. });
                let _ = tx.send((i, can));
            }));
            order(&Order::Can {
                ask: id,
                codec: i as u8,
                config: Bytes(Vec::new()),
            });
            id
        };
        let asked: Vec<u64> = CODECS.iter().enumerate().map(ask).collect();
        let mut all = [false; CODECS.len()];
        for _ in 0..all.len() {
            let Ok((i, can)) = rx.recv_timeout(Duration::from_secs(5)) else {
                break;
            };
            all[i] = can;
        }
        asked.into_iter().for_each(close);
        all
    });
    CODECS
        .iter()
        .position(|c| *c == codec)
        .is_some_and(|i| all[i])
}

/// Films that have a player at the same time. Each has a decoder, and a
/// page may have a hundred of them.
const SEATS: usize = 24;

/// How many have one, and when somebody last found none.
static TAKEN: Mutex<(usize, Option<Instant>)> = Mutex::new((0, None));

/// The right to have a player.
pub struct Seat(());

impl Drop for Seat {
    fn drop(&mut self) {
        lock(&TAKEN).0 -= 1;
    }
}

pub fn sit() -> Option<Seat> {
    let mut t = lock(&TAKEN);
    if t.0 >= SEATS {
        t.1 = Some(Instant::now());
        return None;
    }
    t.0 += 1;
    Some(Seat(()))
}

/// Whether somebody waits for a seat.
pub fn crowded() -> bool {
    let t = lock(&TAKEN).1;
    t.is_some_and(|t| t.elapsed() < Duration::from_secs(1))
}
