//! What sites keep with IndexedDB (3.2): databases of named stores, whose
//! records are found by key, and indexes on them.
//!
//! The values and the keys are put into words by the scripts' side: a value
//! is a text and some bytes, a key a text that sorts as the key does. Here
//! they are kept, in memory and (with a profile folder) in a file per
//! database, and transactions of all the pages and workers of a site are
//! kept apart. What a file holds is a list of changes: a commit adds to its
//! end, and once it has grown much beyond what is in it, it is written anew.

use crate::sitefiles::{Folder, SiteFiles};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::io::Write;
use std::ops::Bound;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

/// Most one site keeps, and most databases it has.
const MOST_BYTES: usize = 512 << 20;
const MOST_DATABASES: usize = 1000;

/// A key as text; see `idb.js` and `keys.rs` in the script crate.
pub type Key = String;

/// Something given or answered.
#[derive(Clone, Debug, PartialEq)]
pub enum Word {
    None,
    Flag(bool),
    Number(f64),
    Text(String),
    Bytes(Vec<u8>),
}

impl Word {
    fn text(&self) -> &str {
        match self {
            Word::Text(t) => t,
            _ => "",
        }
    }
    fn number(&self) -> f64 {
        match self {
            Word::Number(n) => *n,
            _ => 0.0,
        }
    }
    fn flag(&self) -> bool {
        *self == Word::Flag(true)
    }
    fn key(&self) -> Option<Key> {
        match self {
            Word::Text(t) => Some(t.clone()),
            _ => None,
        }
    }
}

/// Why something can't be done: the name of the error scripts get, and words.
#[derive(Clone, Debug, PartialEq)]
pub struct Refusal(pub &'static str, pub String);

type Does<T> = Result<T, Refusal>;

fn no<T>(name: &'static str, why: impl Into<String>) -> Does<T> {
    Err(Refusal(name, why.into()))
}

#[derive(Debug, PartialEq)]
struct Value {
    text: String,
    parts: Vec<Vec<u8>>,
}

impl Value {
    fn size(&self) -> usize {
        self.text.len() + self.parts.iter().map(|p| p.len()).sum::<usize>() + 48
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Record {
    value: Arc<Value>,
    /// Its keys in each index.
    keys: Vec<(String, Vec<Key>)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Index {
    /// The key path, as JSON.
    path: String,
    unique: bool,
    multi: bool,
    /// Key in the index, then in the store.
    entries: BTreeSet<(Key, Key)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Store {
    path: String,
    auto: bool,
    /// The next number an automatic key gets.
    next: f64,
    records: BTreeMap<Key, Record>,
    indexes: BTreeMap<String, Index>,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Data {
    version: f64,
    stores: BTreeMap<String, Store>,
}

/// Tells the scripts of a page or worker what happened to something of
/// theirs, by its number.
pub type Tell = Arc<dyn Fn(u64, &'static str, Vec<Word>) + Send + Sync>;

/// A script's connection to a database.
struct Connection {
    id: u64,
    tell: Tell,
    /// Has heard that somebody wants a new version, and done what it wants.
    asked: bool,
    answered: bool,
}

/// Somebody wants to open a database, or to delete it.
struct Request {
    id: u64,
    connection: u64,
    transaction: u64,
    /// `None` for any; and `delete` for none.
    version: Option<f64>,
    delete: bool,
    tell: Tell,
    blocked: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Mode {
    Read,
    Write,
    /// Changes what stores there are.
    Upgrade,
}

struct Transaction {
    id: u64,
    connection: u64,
    tell: Tell,
    stores: BTreeSet<String>,
    mode: Mode,
    begun: bool,
    /// How to take back what it did, the last first; or all as it was.
    undo: Vec<Undo>,
    before: Option<Box<Data>>,
    /// What it did, for the file.
    done: Vec<u8>,
}

enum Undo {
    Record(String, Key, Option<Record>),
    Next(String, f64),
    Cleared(String, BTreeMap<Key, Record>),
}

#[derive(Default)]
struct Database {
    data: Data,
    /// Whether there is one; it is made by its first upgrade.
    exists: bool,
    connections: Vec<Connection>,
    waiting: VecDeque<Request>,
    /// The one being upgraded for.
    upgrading: Option<Request>,
    transactions: Vec<Transaction>,
    /// Bytes in its file, and those written when it was last written anew.
    written: usize,
    fresh: usize,
}

#[derive(Default)]
struct Inside {
    all: BTreeMap<String, Database>,
    loaded: bool,
    used: usize,
}

/// The databases of one site.
pub struct Site {
    files: Option<Arc<dyn SiteFiles>>,
    inside: Mutex<Inside>,
}

/// Where a site's files are made: a folder for each site, or (in a room) the
/// window's.
pub type FilesOf = Arc<dyn Fn(&str) -> Arc<dyn SiteFiles> + Send + Sync>;

/// Those of all sites, for one profile.
#[derive(Default)]
pub struct Databases {
    dir: Option<PathBuf>,
    files: Option<FilesOf>,
    sites: Mutex<HashMap<String, Arc<Site>>>,
}

fn guard<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// A name for a file that says nothing to others.
pub fn file_name(text: &str) -> String {
    let sum = ring::digest::digest(&ring::digest::SHA256, text.as_bytes());
    sum.as_ref()[..16]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

impl std::fmt::Debug for Databases {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Databases({} sites)", guard(&self.sites).len())
    }
}

impl Databases {
    /// With a folder they last; without one they go with the program.
    pub fn new(dir: Option<PathBuf>) -> Databases {
        let files = dir.clone().map(|d| {
            let f: FilesOf = Arc::new(move |site: &str| {
                Arc::new(Folder(d.join(file_name(site)))) as Arc<dyn SiteFiles>
            });
            f
        });
        Databases {
            dir,
            files,
            sites: Default::default(),
        }
    }

    /// Kept where `files` says (3.4: a room's are the window's).
    pub fn with_files(files: Option<FilesOf>) -> Databases {
        Databases {
            dir: None,
            files,
            sites: Default::default(),
        }
    }

    pub fn of(&self, site: &str) -> Arc<Site> {
        let mut all = guard(&self.sites);
        all.entry(site.to_string())
            .or_insert_with(|| {
                Arc::new(Site {
                    files: self.files.as_ref().map(|f| f(site)),
                    inside: Default::default(),
                })
            })
            .clone()
    }

    /// Forget everything. Pages that have a database open find it empty.
    pub fn clear(&self) {
        for s in guard(&self.sites).drain() {
            let mut i = guard(&s.1.inside);
            for db in i.all.values_mut() {
                for c in &db.connections {
                    (c.tell)(c.id, "closed", Vec::new());
                }
            }
            *i = Inside {
                loaded: true,
                ..Default::default()
            };
        }
        if let Some(d) = &self.dir {
            let _ = std::fs::remove_dir_all(d);
        }
    }
}

// ------------------------------------------------------------------- files

const MAGIC: &[u8] = b"Cognet database 1\n";

fn put_bytes(out: &mut Vec<u8>, b: &[u8]) {
    out.extend((b.len() as u32).to_le_bytes());
    out.extend(b);
}

fn put_text(out: &mut Vec<u8>, t: &str) {
    put_bytes(out, t.as_bytes());
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn bytes(&mut self) -> Option<Vec<u8>> {
        let (n, rest) = self.0.split_first_chunk::<4>()?;
        let n = u32::from_le_bytes(*n) as usize;
        let b = rest.get(..n)?.to_vec();
        self.0 = &rest[n..];
        Some(b)
    }
    fn text(&mut self) -> Option<String> {
        String::from_utf8(self.bytes()?).ok()
    }
    fn number(&mut self) -> Option<f64> {
        let (n, rest) = self.0.split_first_chunk::<8>()?;
        self.0 = rest;
        Some(f64::from_le_bytes(*n))
    }
    fn count(&mut self) -> Option<usize> {
        let (n, rest) = self.0.split_first_chunk::<4>()?;
        self.0 = rest;
        Some(u32::from_le_bytes(*n) as usize)
    }
    fn byte(&mut self) -> Option<u8> {
        let (b, rest) = self.0.split_first()?;
        self.0 = rest;
        Some(*b)
    }
}

fn put_record(out: &mut Vec<u8>, store: &str, key: &str, r: &Record) {
    out.push(b'P');
    put_text(out, store);
    put_text(out, key);
    put_text(out, &r.value.text);
    out.extend((r.value.parts.len() as u32).to_le_bytes());
    for p in &r.value.parts {
        put_bytes(out, p);
    }
    out.extend((r.keys.len() as u32).to_le_bytes());
    for (index, keys) in &r.keys {
        put_text(out, index);
        out.extend((keys.len() as u32).to_le_bytes());
        for k in keys {
            put_text(out, k);
        }
    }
}

/// Do what a piece of a file says; `None` if it makes no sense.
fn replay(data: &mut Data, name: &mut String, piece: &[u8]) -> Option<()> {
    let mut r = Reader(piece);
    while let Some(op) = r.byte() {
        match op {
            b'V' => {
                *name = r.text()?;
                data.version = r.number()?;
            }
            b'S' => {
                let name = r.text()?;
                let store = Store {
                    path: r.text()?,
                    auto: r.byte()? != 0,
                    next: r.number()?,
                    ..Default::default()
                };
                data.stores.insert(name, store);
            }
            b'I' => {
                let store = data.stores.get_mut(&r.text()?)?;
                let name = r.text()?;
                let index = Index {
                    path: r.text()?,
                    unique: r.byte()? != 0,
                    multi: r.byte()? != 0,
                    ..Default::default()
                };
                store.indexes.insert(name, index);
            }
            b'P' => {
                let store = data.stores.get_mut(&r.text()?)?;
                let key = r.text()?;
                let text = r.text()?;
                let mut parts = Vec::new();
                for _ in 0..r.count()? {
                    parts.push(r.bytes()?);
                }
                let mut keys = Vec::new();
                for _ in 0..r.count()? {
                    let index = r.text()?;
                    let mut list = Vec::new();
                    for _ in 0..r.count()? {
                        list.push(r.text()?);
                    }
                    keys.push((index, list));
                }
                let value = Arc::new(Value { text, parts });
                store.set(key, Some(Record { value, keys }));
            }
            b'D' => {
                let store = data.stores.get_mut(&r.text()?)?;
                store.set(r.text()?, None);
            }
            b'C' => data.stores.get_mut(&r.text()?)?.clear(),
            b'N' => {
                let store = data.stores.get_mut(&r.text()?)?;
                store.next = r.number()?;
            }
            _ => return None,
        }
    }
    Some(())
}

/// A checksum, so that a piece that was only half written is noticed.
fn sum(b: &[u8]) -> u32 {
    let mut h = 0x811c_9dc5u32;
    for c in b.chunks(4) {
        let mut w = [0; 4];
        w[..c.len()].copy_from_slice(c);
        h = (h ^ u32::from_le_bytes(w)).wrapping_mul(0x0100_0193);
        h ^= h >> 15;
    }
    h ^ b.len() as u32
}

fn framed(piece: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(piece.len() + 8);
    out.extend((piece.len() as u32).to_le_bytes());
    out.extend(sum(piece).to_le_bytes());
    out.extend(piece);
    out
}

/// Read a database, as far as its file is whole; and how far that was.
fn read(bytes: &[u8]) -> Option<(String, Data, usize)> {
    let mut rest = bytes.strip_prefix(MAGIC)?;
    let (mut data, mut name) = (Data::default(), String::new());
    let mut good = MAGIC.len();
    while let Some((head, more)) = rest.split_first_chunk::<8>() {
        let [a, b, c, d, e, f, g, h] = *head;
        let len = u32::from_le_bytes([a, b, c, d]) as usize;
        let Some(piece) = more.get(..len) else { break };
        if sum(piece) != u32::from_le_bytes([e, f, g, h]) {
            break;
        }
        replay(&mut data, &mut name, piece)?;
        rest = &more[len..];
        good += 8 + len;
    }
    (good > MAGIC.len()).then_some((name, data, good))
}

/// Write it anew, whole or not at all; and how large it is then.
fn write(files: &dyn SiteFiles, file: &str, name: &str, data: &Data) -> std::io::Result<usize> {
    const PIECE: usize = 1 << 20;
    let mut size = MAGIC.len();
    let mut f = Vec::new();
    {
        f.write_all(MAGIC)?;
        let mut piece = Vec::new();
        piece.push(b'V');
        put_text(&mut piece, name);
        piece.extend(data.version.to_le_bytes());
        let mut flush = |piece: &mut Vec<u8>, most: usize| -> std::io::Result<()> {
            if piece.len() > most {
                size += piece.len() + 8;
                f.write_all(&framed(piece))?;
                piece.clear();
            }
            Ok(())
        };
        for (n, s) in &data.stores {
            piece.push(b'S');
            put_text(&mut piece, n);
            put_text(&mut piece, &s.path);
            piece.push(s.auto as u8);
            piece.extend(s.next.to_le_bytes());
            for (i, x) in &s.indexes {
                piece.push(b'I');
                put_text(&mut piece, n);
                put_text(&mut piece, i);
                put_text(&mut piece, &x.path);
                piece.extend([x.unique as u8, x.multi as u8]);
            }
            for (k, r) in &s.records {
                put_record(&mut piece, n, k, r);
                flush(&mut piece, PIECE)?;
            }
        }
        flush(&mut piece, 0)?;
    }
    files.replace(file, &f)?;
    Ok(size)
}

// ------------------------------------------------------------------ stores

impl Store {
    /// Put a record in place of the one there, or take it out; what was
    /// there before.
    fn set(&mut self, key: Key, new: Option<Record>) -> Option<Record> {
        let old = match new {
            Some(r) => {
                let keys = r.keys.clone();
                let old = self.records.insert(key.clone(), r);
                self.unlist(&key, old.as_ref());
                for (index, list) in keys {
                    if let Some(i) = self.indexes.get_mut(&index) {
                        i.entries.extend(list.into_iter().map(|k| (k, key.clone())));
                    }
                }
                old
            }
            None => {
                let old = self.records.remove(&key);
                self.unlist(&key, old.as_ref());
                old
            }
        };
        old
    }

    fn unlist(&mut self, key: &Key, old: Option<&Record>) {
        for (index, list) in old.iter().flat_map(|o| &o.keys) {
            if let Some(i) = self.indexes.get_mut(index) {
                for k in list {
                    i.entries.remove(&(k.clone(), key.clone()));
                }
            }
        }
    }

    fn clear(&mut self) {
        self.records.clear();
        for i in self.indexes.values_mut() {
            i.entries.clear();
        }
    }
}

/// The keys from one to another.
#[derive(Clone, Debug)]
struct Range {
    low: Bound<Key>,
    high: Bound<Key>,
}

impl Range {
    /// From four words: the ends, or none, and whether they are left out.
    fn of(w: &[Word]) -> Range {
        let end = |k: usize, open: usize| match (w.get(k).and_then(Word::key), w.get(open)) {
            (Some(k), Some(Word::Flag(true))) => Bound::Excluded(k),
            (Some(k), _) => Bound::Included(k),
            (None, _) => Bound::Unbounded,
        };
        Range {
            low: end(0, 2),
            high: end(1, 3),
        }
    }

    fn is_empty(&self) -> bool {
        match (&self.low, &self.high) {
            (Bound::Included(a), Bound::Included(b)) => a > b,
            (Bound::Included(a) | Bound::Excluded(a), Bound::Included(b) | Bound::Excluded(b)) => {
                a >= b
            }
            _ => false,
        }
    }

    /// The same for entries of an index, whose keys come in pairs.
    fn pairs(&self) -> (Bound<Found>, Bound<Found>) {
        // After every key: no key begins with this.
        let last = || "\u{10ffff}".to_string();
        let low = match &self.low {
            Bound::Included(k) => Bound::Included((k.clone(), String::new())),
            Bound::Excluded(k) => Bound::Excluded((k.clone(), last())),
            Bound::Unbounded => Bound::Unbounded,
        };
        let high = match &self.high {
            Bound::Included(k) => Bound::Included((k.clone(), last())),
            Bound::Excluded(k) => Bound::Excluded((k.clone(), String::new())),
            Bound::Unbounded => Bound::Unbounded,
        };
        (low, high)
    }
}

/// What is found: its key where it was looked for, and in the store.
type Found = (Key, Key);

/// Go through a store or an index in order, or backwards, until `f` says
/// stop.
fn walk(
    s: &Store,
    index: Option<&Index>,
    range: &Range,
    back: bool,
    f: &mut dyn FnMut(&Key, &Key) -> bool,
) {
    if range.is_empty() {
        return;
    }
    match index {
        None => {
            let mut all = s.records.range((range.low.clone(), range.high.clone()));
            while let Some((k, _)) = if back { all.next_back() } else { all.next() } {
                if !f(k, k) {
                    return;
                }
            }
        }
        Some(i) => {
            let mut all = i.entries.range(range.pairs());
            while let Some((k, p)) = if back { all.next_back() } else { all.next() } {
                if !f(k, p) {
                    return;
                }
            }
        }
    }
}

fn put_value(out: &mut Vec<Word>, r: Option<&Record>) {
    match r {
        Some(r) => {
            out.push(Word::Text(r.value.text.clone()));
            out.push(Word::Number(r.value.parts.len() as f64));
            out.extend(r.value.parts.iter().cloned().map(Word::Bytes));
        }
        None => out.push(Word::None),
    }
}

/// Text as JSON writes it.
fn json(t: &str) -> String {
    let mut out = String::from("\"");
    for c in t.chars() {
        match c {
            '"' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            c if c < ' ' => out += &format!("\\u{:04x}", c as u32),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

impl Data {
    /// What stores there are, as JSON.
    fn plan(&self) -> String {
        let stores = self.stores.iter().map(|(n, s)| {
            let indexes = s.indexes.iter().map(|(n, i)| {
                format!(
                    "{}:{{\"path\":{},\"unique\":{},\"multi\":{}}}",
                    json(n),
                    i.path,
                    i.unique,
                    i.multi
                )
            });
            let indexes: Vec<String> = indexes.collect();
            format!(
                "{}:{{\"path\":{},\"auto\":{},\"indexes\":{{{}}}}}",
                json(n),
                s.path,
                s.auto,
                indexes.join(",")
            )
        });
        let stores: Vec<String> = stores.collect();
        format!("{{{}}}", stores.join(","))
    }

    fn size(&self) -> usize {
        let of = |s: &Store| -> usize {
            let r = s.records.iter();
            r.map(|(k, r)| k.len() + r.value.size()).sum()
        };
        self.stores.values().map(of).sum()
    }
}

// -------------------------------------------------- connections and versions

impl Site {
    fn file(&self, name: &str) -> Option<String> {
        self.files.as_ref()?;
        Some(format!("{}.db", file_name(name)))
    }

    fn look(&self) -> MutexGuard<'_, Inside> {
        let mut i = guard(&self.inside);
        if !std::mem::replace(&mut i.loaded, true) {
            let list = self.files.as_ref().map(|f| f.list()).unwrap_or_default();
            for (file, on_disk) in list {
                if !file.ends_with(".db") {
                    continue;
                }
                let Some(bytes) = self.files.as_ref().and_then(|f| f.read(&file)) else {
                    continue;
                };
                let Some((name, data, size)) = read(&bytes) else {
                    continue;
                };
                let on_disk = on_disk as usize;
                i.used += data.size();
                let db = Database {
                    data,
                    exists: true,
                    // What follows the last whole piece must go first.
                    written: if on_disk > size { usize::MAX / 2 } else { size },
                    fresh: size,
                    ..Default::default()
                };
                i.all.insert(name, db);
            }
        }
        i
    }

    /// The databases there are, with their versions.
    pub fn list(&self) -> Vec<(String, f64)> {
        let i = self.look();
        let there = i
            .all
            .iter()
            .filter(|(_, d)| d.exists && d.data.version > 0.0);
        there.map(|(n, d)| (n.clone(), d.data.version)).collect()
    }

    /// Open a database, at a version or as it is, or delete it. `id` hears
    /// `opened`, `upgrade` (then `transaction` has begun), `blocked`,
    /// `deleted` or `failed`; `connection` later `versionchange` and `closed`.
    pub fn ask(
        &self,
        tell: Tell,
        name: &str,
        [id, connection, transaction]: [u64; 3],
        version: Option<f64>,
        delete: bool,
    ) {
        let mut i = self.look();
        if !i.all.contains_key(name) && i.all.len() >= MOST_DATABASES {
            let why = vec![
                Word::Text("QuotaExceededError".into()),
                Word::Text("the site has too many databases".into()),
            ];
            return tell(id, "failed", why);
        }
        let db = i.all.entry(name.to_string()).or_default();
        db.waiting.push_back(Request {
            id,
            connection,
            transaction,
            version,
            delete,
            tell,
            blocked: false,
        });
        self.go_on(&mut i, name);
    }

    /// See to those who want to open the database, one after the other.
    fn go_on(&self, i: &mut Inside, name: &str) {
        let Some(db) = i.all.get_mut(name) else {
            return;
        };
        while db.upgrading.is_none() {
            let Some(r) = db.waiting.front_mut() else {
                break;
            };
            let old = db.data.version;
            let new = r.version.unwrap_or(if db.exists { old } else { 1.0 });
            let fail = |r: &Request, name: &str, text: String| {
                let why = vec![Word::Text(name.into()), Word::Text(text)];
                (r.tell)(r.id, "failed", why);
            };
            if !r.delete && new < old {
                let text = format!("the database has version {old}, not {new}");
                fail(r, "VersionError", text);
                db.waiting.pop_front();
                continue;
            }
            if r.delete || new > old {
                // Nobody else may have it open.
                if !db.connections.is_empty() {
                    let to = if r.delete {
                        Word::None
                    } else {
                        Word::Number(new)
                    };
                    for c in db.connections.iter_mut().filter(|c| !c.asked) {
                        c.asked = true;
                        (c.tell)(c.id, "versionchange", vec![Word::Number(old), to.clone()]);
                    }
                    if db.connections.iter().all(|c| c.answered) && !r.blocked {
                        r.blocked = true;
                        (r.tell)(r.id, "blocked", vec![Word::Number(old), to]);
                    }
                    break;
                }
            }
            let Some(r) = db.waiting.pop_front() else {
                break;
            };
            if r.delete {
                i.used = i.used.saturating_sub(db.data.size());
                db.data = Data::default();
                db.exists = false;
                if let (Some(f), Some(files)) = (self.file(name), &self.files) {
                    files.remove(&f);
                }
                (r.tell)(r.id, "deleted", vec![Word::Number(old)]);
                continue;
            }
            db.connections.push(Connection {
                id: r.connection,
                tell: r.tell.clone(),
                asked: false,
                answered: false,
            });
            if new == old {
                let v = vec![Word::Number(new), Word::Text(db.data.plan())];
                (r.tell)(r.id, "opened", v);
                continue;
            }
            let before = Box::new(db.data.clone());
            db.data.version = new;
            db.transactions.push(Transaction {
                id: r.transaction,
                connection: r.connection,
                tell: r.tell.clone(),
                stores: BTreeSet::new(),
                mode: Mode::Upgrade,
                begun: true,
                undo: Vec::new(),
                before: Some(before),
                done: Vec::new(),
            });
            let v = vec![
                Word::Number(old),
                Word::Number(new),
                Word::Text(db.data.plan()),
            ];
            (r.tell)(r.id, "upgrade", v);
            db.upgrading = Some(r);
        }
        if !db.exists && db.connections.is_empty() && db.waiting.is_empty() {
            i.all.remove(name);
        }
    }

    /// The name of the database that has something.
    fn find(i: &Inside, has: impl Fn(&Database) -> bool) -> Option<String> {
        i.all.iter().find(|(_, d)| has(d)).map(|d| d.0.clone())
    }

    /// A connection has dealt with its `versionchange`.
    pub fn answered(&self, connection: u64) {
        let mut i = self.look();
        let Some(name) = Site::find(&i, |d| d.connections.iter().any(|c| c.id == connection))
        else {
            return;
        };
        if let Some(db) = i.all.get_mut(&name) {
            for c in db.connections.iter_mut().filter(|c| c.id == connection) {
                c.answered = true;
            }
        }
        self.go_on(&mut i, &name);
    }

    /// A connection is closed, once its transactions are done.
    pub fn close(&self, connection: u64) {
        let mut i = self.look();
        let Some(name) = Site::find(&i, |d| d.connections.iter().any(|c| c.id == connection))
        else {
            return;
        };
        if let Some(db) = i.all.get_mut(&name) {
            db.connections.retain(|c| c.id != connection);
        }
        self.go_on(&mut i, &name);
    }

    /// Those scripts are gone, with all that `is` theirs.
    pub fn gone(&self, is: &dyn Fn(&Tell) -> bool) {
        let mut i = self.look();
        let names: Vec<String> = i.all.keys().cloned().collect();
        for name in names {
            let left: Vec<u64> = match i.all.get_mut(&name) {
                Some(db) => {
                    db.waiting.retain(|r| !is(&r.tell));
                    let t = db.transactions.iter().filter(|t| is(&t.tell));
                    t.map(|t| t.id).collect()
                }
                None => continue,
            };
            for t in left {
                self.end(&mut i, &name, t, false);
            }
            if let Some(db) = i.all.get_mut(&name) {
                db.connections.retain(|c| !is(&c.tell));
            }
            self.go_on(&mut i, &name);
        }
    }

    // ----------------------------------------------------- transactions

    /// A transaction on some stores. It hears `go` when its turn has come:
    /// one that writes is alone with its stores.
    pub fn begin(&self, connection: u64, id: u64, stores: Vec<String>, write: bool) {
        let mut i = self.look();
        let Some(name) = Site::find(&i, |d| d.connections.iter().any(|c| c.id == connection))
        else {
            return;
        };
        let Some(db) = i.all.get_mut(&name) else {
            return;
        };
        let c = db.connections.iter().find(|c| c.id == connection);
        let Some(tell) = c.map(|c| c.tell.clone()) else {
            return;
        };
        db.transactions.push(Transaction {
            id,
            connection,
            tell,
            stores: stores.into_iter().collect(),
            mode: if write { Mode::Write } else { Mode::Read },
            begun: false,
            undo: Vec::new(),
            before: None,
            done: Vec::new(),
        });
        Site::next_ones(db);
    }

    /// Begin those whose turn it is.
    fn next_ones(db: &mut Database) {
        for i in 0..db.transactions.len() {
            let (before, rest) = db.transactions.split_at_mut(i);
            let t = &mut rest[0];
            let waits = |o: &Transaction| {
                o.mode == Mode::Upgrade
                    || (o.mode == Mode::Write || t.mode == Mode::Write)
                        && !o.stores.is_disjoint(&t.stores)
            };
            if !t.begun && !before.iter().any(waits) {
                t.begun = true;
                (t.tell)(t.id, "go", Vec::new());
            }
        }
    }

    /// End a transaction: what it did stays, or is taken back.
    pub fn finish(&self, id: u64, commit: bool) {
        let mut i = self.look();
        let name = Site::find(&i, |d| d.transactions.iter().any(|t| t.id == id));
        if let Some(name) = name {
            self.end(&mut i, &name, id, commit);
            self.go_on(&mut i, &name);
        }
    }

    fn end(&self, i: &mut Inside, name: &str, id: u64, commit: bool) {
        let Some(db) = i.all.get_mut(name) else {
            return;
        };
        let Some(at) = db.transactions.iter().position(|t| t.id == id) else {
            return;
        };
        let t = db.transactions.remove(at);
        let mut why = None;
        if commit {
            if let (Some(file), Some(files)) = (self.file(name), &self.files) {
                why = store(db, &**files, &file, name, &t).err();
            }
        }
        if t.mode == Mode::Upgrade {
            let r = db.upgrading.take();
            if commit && why.is_none() {
                db.exists = true;
                if let Some(r) = r {
                    let v = vec![Word::Number(db.data.version), Word::Text(db.data.plan())];
                    (t.tell)(t.id, "done", Vec::new());
                    (r.tell)(r.id, "opened", v);
                }
                return;
            }
            let now = db.data.size();
            if let Some(b) = t.before {
                db.data = *b;
            }
            i.used = (i.used + db.data.size()).saturating_sub(now);
            db.connections.retain(|c| c.id != t.connection);
        } else if !commit || why.is_some() {
            for u in t.undo.into_iter().rev() {
                match u {
                    Undo::Record(store, key, old) => {
                        if let Some(s) = db.data.stores.get_mut(&store) {
                            let add = old.as_ref().map_or(0, |r| r.value.size() + key.len());
                            let len = key.len();
                            let gone = s.set(key, old);
                            let gone = gone.map_or(0, |r| r.value.size() + len);
                            i.used = (i.used + add).saturating_sub(gone);
                        }
                    }
                    Undo::Next(store, n) => {
                        if let Some(s) = db.data.stores.get_mut(&store) {
                            s.next = n;
                        }
                    }
                    Undo::Cleared(store, records) => {
                        if let Some(s) = db.data.stores.get_mut(&store) {
                            for (k, r) in records {
                                i.used += r.value.size() + k.len();
                                s.set(k, Some(r));
                            }
                        }
                    }
                }
            }
        }
        match why {
            Some(e) => {
                let v = vec![
                    Word::Text("UnknownError".into()),
                    Word::Text(format!("it could not be written to the disk: {e}")),
                ];
                (t.tell)(t.id, "lost", v);
            }
            None if commit => (t.tell)(t.id, "done", Vec::new()),
            None => (t.tell)(t.id, "undone", Vec::new()),
        }
        Site::next_ones(db);
    }

    /// Do something in a transaction that has begun.
    pub fn run(&self, id: u64, what: &str, w: &[Word]) -> Does<Vec<Word>> {
        let mut i = self.look();
        let i = &mut *i;
        let Some((t, data)) = i.all.values_mut().find_map(|d| {
            let t = d.transactions.iter_mut().find(|t| t.id == id && t.begun);
            t.map(|t| (t, &mut d.data))
        }) else {
            return no("TransactionInactiveError", "the transaction is over");
        };
        let name = w.first().map_or("", |w| w.text());
        let upgrade = t.mode == Mode::Upgrade;
        let writes = matches!(what, "put" | "next" | "delete" | "clear");
        if writes && t.mode == Mode::Read {
            return no("ReadOnlyError", "the transaction only reads");
        }
        if !upgrade && !t.stores.contains(name) {
            return no("NotFoundError", format!("no store \"{name}\" here"));
        }
        let changes = matches!(
            what,
            "make-store" | "drop-store" | "name-store" | "make-index" | "drop-index" | "name-index"
        );
        if changes {
            if !upgrade {
                return no("InvalidStateError", "stores change only with the version");
            }
            return change(data, &mut i.used, what, name, w);
        }
        let Some(s) = data.stores.get_mut(name) else {
            return no("NotFoundError", format!("there is no store \"{name}\""));
        };
        let at = |n: usize| w.get(n).unwrap_or(&Word::None);
        match what {
            // The next automatic key.
            "next" => {
                let n = s.next;
                if n > 9_007_199_254_740_992.0 {
                    return no("ConstraintError", "the store has run out of numbers");
                }
                if !upgrade {
                    t.undo.push(Undo::Next(name.into(), n));
                }
                s.next = n + 1.0;
                note_next(t, name, s.next);
                Ok(vec![Word::Number(n)])
            }
            // Store, key, its number or nothing, whether one may be there,
            // how many indexes, for each its name, how many keys, the keys;
            // the text, the parts.
            "put" => {
                let Some(key) = at(1).key() else {
                    return no("DataError", "the key is not valid");
                };
                if at(3).flag() && s.records.contains_key(&key) {
                    return no("ConstraintError", "there is a record with this key already");
                }
                let mut p = 4;
                let mut next = || {
                    p += 1;
                    w.get(p - 1).unwrap_or(&Word::None)
                };
                let mut keys = Vec::new();
                for _ in 0..next().number() as usize {
                    let index = next().text().to_string();
                    let n = next().number() as usize;
                    let list: Vec<Key> = (0..n).filter_map(|_| next().key()).collect();
                    let Some(i) = s.indexes.get(&index) else {
                        continue;
                    };
                    if i.unique {
                        for k in &list {
                            let only = Range {
                                low: Bound::Included(k.clone()),
                                high: Bound::Included(k.clone()),
                            };
                            if i.entries.range(only.pairs()).any(|e| e.1 != key) {
                                let why = format!("the index \"{index}\" has this key already");
                                return no("ConstraintError", why);
                            }
                        }
                    }
                    keys.push((index, list));
                }
                let text = next().text().to_string();
                let parts = w[p.min(w.len())..].iter().map(|b| match b {
                    Word::Bytes(b) => b.clone(),
                    _ => Vec::new(),
                });
                let value = Value {
                    text,
                    parts: parts.collect(),
                };
                let size = value.size() + key.len();
                if i.used + size > MOST_BYTES {
                    return no("QuotaExceededError", "the site keeps too much");
                }
                let number = at(2).number();
                if s.auto && number >= s.next {
                    if !upgrade {
                        t.undo.push(Undo::Next(name.into(), s.next));
                    }
                    s.next = (number.floor() + 1.0).min(9_007_199_254_740_993.0);
                    note_next(t, name, s.next);
                }
                let r = Record {
                    value: Arc::new(value),
                    keys,
                };
                put_record(&mut t.done, name, &key, &r);
                let old = s.set(key.clone(), Some(r));
                let gone = old.as_ref().map_or(0, |r| r.value.size() + key.len());
                i.used = (i.used + size).saturating_sub(gone);
                if !upgrade {
                    t.undo.push(Undo::Record(name.into(), key, old));
                }
                Ok(Vec::new())
            }
            "delete" => {
                let mut keys = Vec::new();
                walk(s, None, &Range::of(&w[1..]), false, &mut |k, _| {
                    keys.push(k.clone());
                    true
                });
                for k in keys {
                    t.done.push(b'D');
                    put_text(&mut t.done, name);
                    put_text(&mut t.done, &k);
                    let old = s.set(k.clone(), None);
                    let gone = old.as_ref().map_or(0, |r| r.value.size() + k.len());
                    i.used = i.used.saturating_sub(gone);
                    if !upgrade {
                        t.undo.push(Undo::Record(name.into(), k, old));
                    }
                }
                Ok(Vec::new())
            }
            "clear" => {
                t.done.push(b'C');
                put_text(&mut t.done, name);
                let gone: usize = s
                    .records
                    .iter()
                    .map(|(k, r)| k.len() + r.value.size())
                    .sum();
                i.used = i.used.saturating_sub(gone);
                let old = std::mem::take(&mut s.records);
                s.clear();
                if !upgrade {
                    t.undo.push(Undo::Cleared(name.into(), old));
                }
                Ok(Vec::new())
            }
            _ => look_up(s, what, w),
        }
    }
}

fn note_next(t: &mut Transaction, store: &str, n: f64) {
    t.done.push(b'N');
    put_text(&mut t.done, store);
    t.done.extend(n.to_le_bytes());
}

/// What only reads: a store's name, an index's or nothing, a range, and more.
fn look_up(s: &Store, what: &str, w: &[Word]) -> Does<Vec<Word>> {
    let at = |n: usize| w.get(n).unwrap_or(&Word::None);
    let index = match at(1) {
        Word::Text(n) => match s.indexes.get(n) {
            Some(i) => Some(i),
            None => return no("InvalidStateError", format!("the index \"{n}\" is gone")),
        },
        _ => None,
    };
    let mut range = Range::of(&w[2.min(w.len())..]);
    let mut out = Vec::new();
    match what {
        "count" => {
            let mut n = 0;
            walk(s, index, &range, false, &mut |_, _| {
                n += 1;
                true
            });
            out.push(Word::Number(n as f64));
        }
        // The first record: its value, or its key.
        "get" | "key" => {
            let mut first = None;
            walk(s, index, &range, false, &mut |_, p| {
                first = Some(p.clone());
                false
            });
            match first {
                Some(p) if what == "key" => out.push(Word::Text(p)),
                Some(p) => put_value(&mut out, s.records.get(&p)),
                None => out.push(Word::None),
            }
        }
        // As many as asked for, or all: values, keys or both; from the end;
        // each key once.
        "all" => {
            let most = match at(6) {
                Word::Number(n) if *n > 0.0 => *n as usize,
                _ => usize::MAX,
            };
            let (part, back, once) = (at(7).text(), at(8).flag(), at(9).flag());
            let mut found: Vec<Found> = Vec::new();
            walk(s, index, &range, back, &mut |k, p| {
                if once && found.last().is_some_and(|f| f.0 == *k) {
                    // Backwards, the first of its kind comes last.
                    if back {
                        if let Some(l) = found.last_mut() {
                            l.1 = p.clone();
                        }
                    }
                    return true;
                }
                if found.len() == most {
                    return false;
                }
                found.push((k.clone(), p.clone()));
                true
            });
            for (k, p) in found {
                if part == "records" {
                    out.push(Word::Text(k));
                }
                if part != "values" {
                    out.push(Word::Text(p.clone()));
                }
                if part != "keys" {
                    put_value(&mut out, s.records.get(&p));
                }
            }
        }
        // The next record after a place: its key, its key in the store, its
        // value. Then: which way, each key once, the place (key, key in the
        // store) or nothing, how many to skip, a key to go on to, one in the
        // store to go with it, whether the value is wanted.
        "step" => {
            let (back, once) = (at(6).flag(), at(7).flag());
            let from = (at(8).key(), at(9).key());
            let mut skip = at(10).number() as usize;
            let (to, to_own) = (at(11).key(), at(12).key());
            // Begin where it is, not at the start each time.
            let start = to.as_ref().or(from.0.as_ref());
            if let Some(k) = start {
                let nearer = |b: &Bound<Key>| match b {
                    Bound::Included(o) | Bound::Excluded(o) if back => o > k,
                    Bound::Included(o) | Bound::Excluded(o) => o < k,
                    Bound::Unbounded => true,
                };
                if back && nearer(&range.high) {
                    range.high = Bound::Included(k.clone());
                } else if !back && nearer(&range.low) {
                    range.low = Bound::Included(k.clone());
                }
            }
            let after = |a: &Found, b: (&Key, &Key)| {
                let b = (b.0, b.1);
                if back {
                    b < (&a.0, &a.1)
                } else {
                    b > (&a.0, &a.1)
                }
            };
            let mut found: Option<Found> = None;
            let mut last = from.0.clone().filter(|_| once);
            walk(s, index, &range, back, &mut |k, p| {
                if let Some(f) = &mut found {
                    // Backwards and once: the first of those with this key.
                    if back && once && f.0 == *k {
                        f.1 = p.clone();
                        return true;
                    }
                    return false;
                }
                if let (Some(a), Some(b)) = (&from.0, &from.1) {
                    if !after(&(a.clone(), b.clone()), (k, p)) {
                        return true;
                    }
                }
                if once && last.as_ref() == Some(k) {
                    return true;
                }
                if let (Some(t), Some(o)) = (&to, &to_own) {
                    // On to a record, or the next after it.
                    if k == t && if back { p > o } else { p < o } {
                        return true;
                    }
                }
                if skip > 0 {
                    skip -= 1;
                    if once {
                        last = Some(k.clone());
                    }
                    return true;
                }
                found = Some((k.clone(), p.clone()));
                back && once
            });
            match found {
                Some((k, p)) => {
                    out.push(Word::Text(k));
                    out.push(Word::Text(p.clone()));
                    if at(13).flag() {
                        put_value(&mut out, s.records.get(&p));
                    }
                }
                None => out.push(Word::None),
            }
        }
        _ => return no("UnknownError", "no such thing"),
    }
    Ok(out)
}

/// Stores and indexes come, go and get other names.
fn change(
    data: &mut Data,
    used: &mut usize,
    what: &str,
    name: &str,
    w: &[Word],
) -> Does<Vec<Word>> {
    let at = |n: usize| w.get(n).unwrap_or(&Word::None);
    let missing = |n: &str| no("NotFoundError", format!("there is no \"{n}\""));
    let taken = |n: &str| no("ConstraintError", format!("there is a \"{n}\" already"));
    match what {
        "make-store" => {
            if data.stores.contains_key(name) {
                return taken(name);
            }
            let s = Store {
                path: at(1).text().into(),
                auto: at(2).flag(),
                next: 1.0,
                ..Default::default()
            };
            data.stores.insert(name.into(), s);
        }
        "drop-store" => {
            let Some(s) = data.stores.remove(name) else {
                return missing(name);
            };
            let gone = s.records.iter().map(|(k, r)| k.len() + r.value.size());
            *used = used.saturating_sub(gone.sum());
        }
        "name-store" => {
            let new = at(1).text();
            if new != name && data.stores.contains_key(new) {
                return taken(new);
            }
            let Some(s) = data.stores.remove(name) else {
                return missing(name);
            };
            data.stores.insert(new.into(), s);
        }
        _ => {
            let Some(s) = data.stores.get_mut(name) else {
                return missing(name);
            };
            let index = at(1).text().to_string();
            match what {
                // Its name, path, whether each key is there once, whether
                // lists count as many keys; then the records there are: each
                // key and its key in the store.
                "make-index" => {
                    if s.indexes.contains_key(&index) {
                        return taken(&index);
                    }
                    let mut i = Index {
                        path: at(2).text().into(),
                        unique: at(3).flag(),
                        multi: at(4).flag(),
                        ..Default::default()
                    };
                    let rest = w.get(5..).unwrap_or(&[]);
                    let mut by_record: BTreeMap<&str, Vec<Key>> = BTreeMap::new();
                    for pair in rest.as_chunks::<2>().0 {
                        let (k, p) = (pair[0].text(), pair[1].text());
                        i.entries.insert((k.into(), p.into()));
                        by_record.entry(p).or_default().push(k.into());
                    }
                    if i.unique {
                        let mut last: Option<&Key> = None;
                        for (k, _) in &i.entries {
                            if last == Some(k) {
                                let why = format!("\"{index}\" would have a key twice");
                                return no("ConstraintError", why);
                            }
                            last = Some(k);
                        }
                    }
                    for (p, keys) in by_record {
                        if let Some(r) = s.records.get_mut(p) {
                            r.keys.push((index.clone(), keys));
                        }
                    }
                    s.indexes.insert(index, i);
                }
                "drop-index" => {
                    if s.indexes.remove(&index).is_none() {
                        return missing(&index);
                    }
                    for r in s.records.values_mut() {
                        r.keys.retain(|k| k.0 != index);
                    }
                }
                _ => {
                    let new = at(2).text().to_string();
                    if new != index && s.indexes.contains_key(&new) {
                        return taken(&new);
                    }
                    let Some(i) = s.indexes.remove(&index) else {
                        return missing(&index);
                    };
                    s.indexes.insert(new.clone(), i);
                    for r in s.records.values_mut() {
                        for k in r.keys.iter_mut().filter(|k| k.0 == index) {
                            k.0 = new.clone();
                        }
                    }
                }
            }
        }
    }
    Ok(Vec::new())
}

/// Write down what a transaction did.
fn store(
    db: &mut Database,
    files: &dyn SiteFiles,
    file: &str,
    name: &str,
    t: &Transaction,
) -> std::io::Result<()> {
    let anew = t.mode == Mode::Upgrade
        || db.written + t.done.len() > (db.fresh * 3).max(4 << 20)
        || t.done.len() > u32::MAX as usize / 2;
    if anew {
        db.fresh = write(files, file, name, &db.data)?;
        db.written = db.fresh;
        return Ok(());
    }
    if t.done.is_empty() {
        return Ok(());
    }
    let piece = framed(&t.done);
    files.append_at(file, db.written as u64, &piece)?;
    db.written += piece.len();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    type Log = Arc<Mutex<Vec<String>>>;

    fn ear() -> (Tell, Log) {
        let log: Log = Default::default();
        let l = log.clone();
        let tell = Arc::new(move |id: u64, kind: &'static str, _: Vec<Word>| {
            guard(&l).push(format!("{id} {kind}"));
        });
        (tell, log)
    }

    fn take(l: &Log) -> String {
        guard(l).drain(..).collect::<Vec<_>>().join(", ")
    }

    fn t(s: &str) -> Word {
        Word::Text(s.into())
    }

    fn put(s: &Site, tx: u64, key: &str, value: &str, keys: &[(&str, &str)]) -> Does<Vec<Word>> {
        let mut w = vec![
            t("s"),
            t(key),
            Word::None,
            Word::Flag(false),
            Word::Number(keys.len() as f64),
        ];
        for (i, k) in keys {
            w.extend([t(i), Word::Number(1.0), t(k)]);
        }
        w.extend([t(value), Word::Bytes(vec![1, 2])]);
        s.run(tx, "put", &w)
    }

    fn get(s: &Site, tx: u64, key: &str) -> Vec<Word> {
        let w = [
            t("s"),
            Word::None,
            t(key),
            t(key),
            Word::Flag(false),
            Word::Flag(false),
        ];
        s.run(tx, "get", &w).unwrap()
    }

    /// A database with a store `s` that has an index `i`.
    fn made(dbs: &Databases) -> (Arc<Site>, Tell, Log) {
        let s = dbs.of("https://a.example");
        let (tell, log) = ear();
        s.ask(tell.clone(), "d", [1, 2, 3], None, false);
        assert_eq!(take(&log), "1 upgrade");
        s.run(3, "make-store", &[t("s"), t("null"), Word::Flag(true)])
            .unwrap();
        let w = [
            t("s"),
            t("i"),
            t("\"x\""),
            Word::Flag(true),
            Word::Flag(false),
        ];
        s.run(3, "make-index", &w).unwrap();
        put(&s, 3, "a", "one", &[("i", "k1")]).unwrap();
        s.finish(3, true);
        assert_eq!(take(&log), "3 done, 1 opened");
        (s, tell, log)
    }

    #[test]
    fn transactions_take_turns_and_can_be_taken_back() {
        let (s, _, log) = made(&Databases::default());
        let stores = || vec!["s".to_string()];
        s.begin(2, 10, stores(), false);
        s.begin(2, 11, stores(), false);
        s.begin(2, 12, stores(), true);
        s.begin(2, 13, stores(), false);
        assert_eq!(take(&log), "10 go, 11 go");
        assert_eq!(put(&s, 10, "b", "two", &[]).unwrap_err().0, "ReadOnlyError");
        assert_eq!(get(&s, 10, "a")[0], t("one"));
        s.finish(10, true);
        assert_eq!(take(&log), "10 done");
        s.finish(11, true);
        assert_eq!(take(&log), "11 done, 12 go");
        put(&s, 12, "a", "other", &[("i", "k2")]).unwrap();
        put(&s, 12, "b", "two", &[("i", "k1")]).unwrap();
        let twice = put(&s, 12, "c", "three", &[("i", "k1")]);
        assert_eq!(twice.unwrap_err().0, "ConstraintError");
        s.run(12, "clear", &[t("s")]).unwrap();
        s.finish(12, false);
        assert_eq!(take(&log), "12 undone, 13 go");
        assert_eq!(get(&s, 13, "a")[0], t("one"));
        assert_eq!(get(&s, 13, "b"), [Word::None]);
        let by_index = [
            t("s"),
            t("i"),
            Word::None,
            Word::None,
            Word::None,
            Word::None,
            Word::None,
            t("records"),
        ];
        let all = s.run(13, "all", &by_index).unwrap();
        assert_eq!(all[..3], [t("k1"), t("a"), t("one")]);
        assert_eq!(all.len(), 5);
    }

    #[test]
    fn a_new_version_waits_for_the_others() {
        let (s, tell, log) = made(&Databases::default());
        s.ask(tell.clone(), "d", [4, 5, 6], Some(2.0), false);
        assert_eq!(take(&log), "2 versionchange");
        s.answered(2);
        assert_eq!(take(&log), "4 blocked");
        s.close(2);
        assert_eq!(take(&log), "4 upgrade");
        // Taken back: the old version is there again.
        s.finish(6, false);
        assert_eq!(take(&log), "6 undone");
        assert_eq!(s.list(), [("d".to_string(), 1.0)]);
        s.ask(tell.clone(), "d", [7, 8, 9], Some(1.0), false);
        s.ask(tell.clone(), "d", [10, 11, 12], Some(0.5), false);
        s.ask(tell.clone(), "d", [13, 14, 15], None, true);
        assert_eq!(take(&log), "7 opened, 10 failed, 8 versionchange");
        s.close(8);
        assert_eq!(take(&log), "13 deleted");
        assert!(s.list().is_empty());
    }

    #[test]
    fn they_are_there_the_next_time() {
        let dir = std::env::temp_dir().join(format!("cognet-db-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = {
            let dbs = Databases::new(Some(dir.clone()));
            let (s, _, _) = made(&dbs);
            s.begin(2, 10, vec!["s".into()], true);
            put(&s, 10, "b", "two", &[("i", "k2")]).unwrap();
            s.run(10, "next", &[t("s")]).unwrap();
            s.finish(10, true);
            s.begin(2, 11, vec!["s".into()], true);
            let only_a = [t("s"), t("a"), t("a"), Word::Flag(false), Word::Flag(false)];
            s.run(11, "delete", &only_a).unwrap();
            s.finish(11, true);
            dir.join(file_name("https://a.example"))
                .join(s.file("d").unwrap())
        };
        let whole = std::fs::read(&file).unwrap();
        // Once whole, once with its last piece cut off.
        for (cut, a) in [(0, Word::None), (3, t("one"))] {
            std::fs::write(&file, &whole[..whole.len() - cut]).unwrap();
            let dbs = Databases::new(Some(dir.clone()));
            let s = dbs.of("https://a.example");
            let (tell, log) = ear();
            assert_eq!(s.list(), [("d".to_string(), 1.0)]);
            s.ask(tell, "d", [21, 22, 23], None, false);
            s.begin(22, 24, vec!["s".into()], true);
            assert_eq!(take(&log), "21 opened, 24 go");
            assert_eq!(get(&s, 24, "a")[0], a);
            assert_eq!(
                get(&s, 24, "b"),
                [t("two"), Word::Number(1.0), Word::Bytes(vec![1, 2])]
            );
            assert_eq!(s.run(24, "next", &[t("s")]).unwrap(), [Word::Number(2.0)]);
            put(&s, 24, "z", "last", &[]).unwrap();
            s.finish(24, true);
            assert_eq!(
                read(&std::fs::read(&file).unwrap()).unwrap().1.stores["s"]
                    .records
                    .len(),
                2 + (cut > 0) as usize
            );
        }
        Databases::new(Some(dir.clone())).clear();
        assert!(!dir.exists());
    }
}
