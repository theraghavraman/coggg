//! Vorbis, unpacked by CoGgg itself: some systems have no decoder for it,
//! and games and older pages are full of it. After the specification
//! "Vorbis I" of the Xiph.Org Foundation.

use std::f64::consts::PI;

const BAD: &str = "a Vorbis header is wrong";

/// Bits of a packet, the lowest of each byte first. `None`: it is over.
struct Bits<'a> {
    b: &'a [u8],
    at: usize,
}

impl Bits<'_> {
    fn bit(&mut self) -> Option<usize> {
        let v = self.b.get(self.at / 8)? >> (self.at % 8) & 1;
        self.at += 1;
        Some(usize::from(v))
    }

    /// A number of up to 32 bits.
    fn get(&mut self, n: u32) -> Option<u32> {
        let mut v = 0;
        for i in 0..n {
            v |= (self.bit()? as u32) << i;
        }
        Some(v)
    }

    fn size(&mut self, n: u32) -> Option<usize> {
        self.get(n).map(|v| v as usize)
    }

    /// A number with a fraction, as code books have them.
    fn float(&mut self) -> Option<f32> {
        let v = self.get(32)?;
        let m = f64::from(v & 0x1f_ffff);
        let m = if v >> 31 == 1 { -m } else { m };
        Some((m * 2f64.powi((v >> 21 & 0x3ff) as i32 - 788)) as f32)
    }
}

/// How many bits a number needs.
fn ilog(v: usize) -> u32 {
    usize::BITS - v.leading_zeros()
}

/// Words for entries, and entries for vectors.
struct Book {
    dims: usize,
    entries: usize,
    /// A tree of the words: for each knot where a 0 and a 1 lead. What is
    /// negative is an entry (from -1 on), and 0 leads nowhere.
    tree: Vec<[i32; 2]>,
    /// The vectors, one after the other, if it has any.
    vectors: Vec<f32>,
}

/// Most numbers in all vectors of a book.
const MOST_VALUES: usize = 1 << 21;

impl Book {
    fn read(b: &mut Bits) -> Option<Book> {
        if b.get(24)? != 0x56_4342 {
            return None;
        }
        let (dims, entries) = (b.size(16)?, b.size(24)?);
        // Real ones have a few thousand.
        if entries > 1 << 16 {
            return None;
        }
        let mut lengths: Vec<u8> = Vec::new();
        if b.bit()? == 1 {
            // In order: how many there are of each length.
            let mut len = b.get(5)? + 1;
            while lengths.len() < entries {
                let n = b.size(ilog(entries - lengths.len()))?;
                if lengths.len() + n > entries || len > 32 {
                    return None;
                }
                lengths.resize(lengths.len() + n, len as u8);
                len += 1;
            }
        } else {
            let sparse = b.bit()? == 1;
            for _ in 0..entries {
                let there = !sparse || b.bit()? == 1;
                lengths.push(if there { b.get(5)? as u8 + 1 } else { 0 });
            }
        }
        let kind = b.get(4)?;
        let mut vectors = Vec::new();
        if kind == 1 || kind == 2 {
            let (least, step) = (b.float()?, b.float()?);
            let bits = b.get(4)? + 1;
            let sums = b.bit()? == 1;
            if dims == 0 || entries.checked_mul(dims)? > MOST_VALUES {
                return None;
            }
            let n = match kind {
                1 => root(entries, dims),
                _ => entries * dims,
            };
            let values: Vec<f32> = (0..n)
                .map(|_| Some(b.get(bits)? as f32 * step + least))
                .collect::<Option<_>>()?;
            vectors.reserve(entries * dims);
            for e in 0..entries {
                let (mut last, mut div) = (0.0, 1);
                for d in 0..dims {
                    let i = match kind {
                        1 => e / div % n,
                        _ => e * dims + d,
                    };
                    let v = values.get(i)? + last;
                    if sums {
                        last = v;
                    }
                    vectors.push(v);
                    div = if kind == 1 { div.saturating_mul(n) } else { 1 };
                }
            }
        } else if kind != 0 {
            return None;
        }
        let tree = tree(&lengths)?;
        Some(Book {
            dims,
            entries,
            tree,
            vectors,
        })
    }

    /// The next word's entry.
    fn entry(&self, b: &mut Bits) -> Option<usize> {
        let mut at = 0;
        loop {
            let next = self.tree.get(at)?[b.bit()?];
            match next {
                0 => return None,
                n if n < 0 => return Some((-1 - n) as usize),
                n => at = n as usize,
            }
        }
    }

    fn vector(&self, b: &mut Bits) -> Option<&[f32]> {
        let e = self.entry(b)?;
        self.vectors.get(e * self.dims..(e + 1) * self.dims)
    }
}

/// The largest number whose power `dims` isn't more than `entries`.
fn root(entries: usize, dims: usize) -> usize {
    let fits = |r: usize| {
        let mut all = 1usize;
        (0..dims).all(|_| {
            all = all.saturating_mul(r);
            all <= entries
        })
    };
    let mut r = (entries as f64).powf(1.0 / dims as f64) as usize + 1;
    while r > 0 && !fits(r) {
        r -= 1;
    }
    r
}

/// Each entry gets the first word of its length that is still free.
fn tree(lengths: &[u8]) -> Option<Vec<[i32; 2]>> {
    let mut tree = vec![[0i32; 2]];
    // The free word of each length, its first bit the highest.
    let mut free = [0u64; 33];
    let mut used = 0;
    for (e, len) in lengths.iter().enumerate().filter(|l| *l.1 > 0) {
        let len = usize::from(*len);
        let word = if used == 0 {
            (1..=len).for_each(|i| free[i] = 1 << (32 - i));
            0
        } else {
            let z = (1..=len).rev().find(|z| free[*z] != 0)?;
            let word = free[z];
            free[z] = 0;
            for (y, f) in free.iter_mut().enumerate().take(len + 1).skip(z + 1) {
                *f = word + (1 << (32 - y));
            }
            word
        };
        used += 1;
        let mut at = 0;
        for i in 0..len {
            let side = (word >> (31 - i) & 1) as usize;
            if i + 1 == len {
                tree[at][side] = -1 - e as i32;
                break;
            }
            if tree[at][side] <= 0 {
                tree.push([0; 2]);
                tree[at][side] = tree.len() as i32 - 1;
            }
            at = tree[at][side] as usize;
        }
    }
    if used == 1 {
        // The only word there is: whatever the bit says.
        let one = tree[0][0].min(tree[0][1]);
        if one < 0 {
            tree[0] = [one; 2];
        }
    }
    Some(tree)
}

/// The rough shape of a spectrum, as lines between points.
struct Floor {
    /// For each part, its class.
    parts: Vec<usize>,
    classes: Vec<Class>,
    times: usize,
    xs: Vec<usize>,
    /// The points from left to right.
    order: Vec<usize>,
    /// For each point from the third on, those next to it among the ones
    /// before it.
    near: Vec<(usize, usize)>,
}

struct Class {
    dims: usize,
    bits: u32,
    main: usize,
    books: Vec<Option<usize>>,
}

impl Floor {
    fn read(b: &mut Bits, books: usize) -> Option<Floor> {
        // The older kind was never in use after the first tries.
        if b.get(16)? != 1 {
            return None;
        }
        let n = b.size(5)?;
        let parts: Vec<usize> = (0..n).map(|_| b.size(4)).collect::<Option<_>>()?;
        let most = parts.iter().max().map_or(0, |m| m + 1);
        let mut classes = Vec::new();
        for _ in 0..most {
            let (dims, bits) = (b.size(3)? + 1, b.get(2)?);
            let main = if bits > 0 { b.size(8)? } else { 0 };
            let sub = |b: &mut Bits| {
                let n = b.size(8)?;
                (n <= books).then(|| n.checked_sub(1))
            };
            let subs = (0..1 << bits).map(|_| sub(b)).collect::<Option<_>>()?;
            classes.push(Class {
                dims,
                bits,
                main,
                books: subs,
            });
        }
        if classes.iter().any(|c| c.main >= books) {
            return None;
        }
        let times = b.size(2)? + 1;
        let bits = b.get(4)?;
        let mut xs = vec![0, 1 << bits];
        for p in &parts {
            for _ in 0..classes[*p].dims {
                xs.push(b.size(bits)?);
            }
        }
        let mut order: Vec<usize> = (0..xs.len()).collect();
        order.sort_by_key(|i| xs[*i]);
        if order.windows(2).any(|w| xs[w[0]] == xs[w[1]]) {
            return None;
        }
        let near = (2..xs.len()).map(|i| {
            let before = 0..i;
            let low = before.clone().filter(|j| xs[*j] < xs[i]);
            let high = before.filter(|j| xs[*j] > xs[i]);
            Some((low.max_by_key(|j| xs[*j])?, high.min_by_key(|j| xs[*j])?))
        });
        Some(Floor {
            near: near.collect::<Option<_>>()?,
            parts,
            classes,
            times,
            xs,
            order,
        })
    }

    /// The heights of the points of a packet; `None` if this channel is
    /// silent.
    fn heights(&self, b: &mut Bits, books: &[Book]) -> Option<Vec<usize>> {
        if b.bit()? == 0 {
            return None;
        }
        let range = [256, 128, 86, 64][self.times - 1];
        let first = ilog(range - 1);
        let mut ys = vec![b.size(first)?, b.size(first)?];
        for p in &self.parts {
            let c = &self.classes[*p];
            let mut v = match c.bits {
                0 => 0,
                _ => books[c.main].entry(b)?,
            };
            for _ in 0..c.dims {
                let book = c.books[v & ((1 << c.bits) - 1)];
                v >>= c.bits;
                ys.push(match book {
                    Some(i) => books[i].entry(b)?,
                    None => 0,
                });
            }
        }
        Some(ys)
    }

    /// Multiply `out` with the shape.
    fn shape(&self, ys: &[usize], out: &mut [f32]) {
        let range = [256i64, 128, 86, 64][self.times - 1];
        let mut real: Vec<i64> = ys.iter().map(|y| *y as i64).collect();
        let mut used = vec![false; ys.len()];
        (used[0], used[1]) = (true, true);
        for i in 2..ys.len() {
            let (low, high) = self.near[i - 2];
            let x = |i: usize| self.xs[i] as i64;
            let (dy, dx) = (real[high] - real[low], x(high) - x(low));
            let off = dy.abs() * (x(i) - x(low)) / dx;
            let guess = real[low] + if dy < 0 { -off } else { off };
            let v = real[i];
            if v == 0 {
                real[i] = guess;
                continue;
            }
            (used[low], used[high], used[i]) = (true, true, true);
            let (above, below) = (range - guess, guess);
            real[i] = if v >= 2 * above.min(below) {
                match above > below {
                    true => v - below + guess,
                    false => guess - v + above - 1,
                }
            } else if v % 2 == 1 {
                guess - (v + 1) / 2
            } else {
                guess + v / 2
            };
        }
        let n = out.len() as i64;
        let height = |i: usize| real[i].clamp(0, range - 1) * self.times as i64;
        let (mut lx, mut ly) = (0, height(self.order[0]));
        for &i in self.order[1..].iter().filter(|i| used[**i]) {
            let (hx, hy) = (self.xs[i] as i64, height(i));
            line((lx, ly), (hx, hy), n, out);
            (lx, ly) = (hx, hy);
        }
        line((lx, ly), (n.max(lx + 1), ly), n, out);
    }
}

/// How loud a step of a floor is.
fn loud(y: i64) -> f32 {
    use std::sync::OnceLock;
    static TABLE: OnceLock<[f32; 256]> = OnceLock::new();
    let step = 1.064_986_3e-7f64.ln() / 255.0;
    let make = || std::array::from_fn(|i| ((255 - i) as f64 * step).exp() as f32);
    TABLE.get_or_init(make)[y.clamp(0, 255) as usize]
}

/// Multiply what lies under a line from `a` to `b` with its height, in whole
/// steps.
fn line(a: (i64, i64), b: (i64, i64), n: i64, out: &mut [f32]) {
    let (dy, dx) = (b.1 - a.1, b.0 - a.0);
    if dx <= 0 {
        return;
    }
    let base = dy / dx;
    let side = if dy < 0 { base - 1 } else { base + 1 };
    let rest = dy.abs() - (base * dx).abs();
    let (mut y, mut err) = (a.1, 0);
    for x in a.0..b.0.min(n) {
        if x > a.0 {
            err += rest;
            if err >= dx {
                err -= dx;
                y += side;
            } else {
                y += base;
            }
        }
        out[x as usize] *= loud(y);
    }
}

/// The fine part of a spectrum.
struct Residue {
    kind: u32,
    begin: usize,
    end: usize,
    part: usize,
    classes: usize,
    main: usize,
    /// For each class, the book of each pass.
    books: Vec<[Option<usize>; 8]>,
}

impl Residue {
    fn read(b: &mut Bits, books: &[Book]) -> Option<Residue> {
        let kind = b.get(16).filter(|k| *k <= 2)?;
        let (begin, end) = (b.size(24)?, b.size(24)?);
        let (part, classes, main) = (b.size(24)? + 1, b.size(6)? + 1, b.size(8)?);
        let mut cascade = Vec::new();
        for _ in 0..classes {
            let low = b.get(3)?;
            let high = if b.bit()? == 1 { b.get(5)? } else { 0 };
            cascade.push(high << 3 | low);
        }
        let mut all = Vec::new();
        for c in cascade {
            let mut own = [None; 8];
            for (i, o) in own.iter_mut().enumerate() {
                if c >> i & 1 == 1 {
                    let n = b.size(8)?;
                    // It has to have vectors, which fill a part.
                    let book = books.get(n).filter(|k| !k.vectors.is_empty())?;
                    if part % book.dims != 0 {
                        return None;
                    }
                    *o = Some(n);
                }
            }
            all.push(own);
        }
        let fits = books.get(main).is_some_and(|m| m.dims > 0 && m.entries > 0);
        (fits && begin <= end).then_some(Residue {
            kind,
            begin,
            end,
            part,
            classes,
            main,
            books: all,
        })
    }

    /// Add to the spectra in `out`, each with whether it is of use.
    fn add(&self, b: &mut Bits, books: &[Book], out: &mut [(&mut Vec<f32>, bool)]) {
        if self.kind < 2 {
            self.passes(b, books, out);
            return;
        }
        // All channels as one, taking turns.
        if !out.iter().any(|o| o.1) {
            return;
        }
        let (n, len) = (out.len(), out.first().map_or(0, |o| o.0.len()));
        let mut all = vec![0.0; n * len];
        self.passes(b, books, &mut [(&mut all, true)]);
        for (c, o) in out.iter_mut().enumerate() {
            for (i, v) in o.0.iter_mut().enumerate() {
                *v += all[i * n + c];
            }
        }
    }

    /// What is there is used, also when the packet ends too soon.
    fn passes(
        &self,
        b: &mut Bits,
        books: &[Book],
        out: &mut [(&mut Vec<f32>, bool)],
    ) -> Option<()> {
        let size = out.first()?.0.len();
        let (begin, end) = (self.begin.min(size), self.end.min(size));
        let parts = (end - begin) / self.part;
        let main = &books[self.main];
        let mut class = vec![vec![0; parts + main.dims]; out.len()];
        for pass in 0..8 {
            let mut p = 0;
            while p < parts {
                if pass == 0 {
                    for (j, _) in out.iter().enumerate().filter(|o| o.1 .1) {
                        let mut v = main.entry(b)?;
                        for i in (0..main.dims).rev() {
                            class[j][p + i] = v % self.classes;
                            v /= self.classes;
                        }
                    }
                }
                for _ in 0..main.dims {
                    if p >= parts {
                        break;
                    }
                    for (j, (o, used)) in out.iter_mut().enumerate() {
                        let book = self.books[class[j][p]][pass].filter(|_| *used);
                        let Some(book) = book.map(|n| &books[n]) else {
                            continue;
                        };
                        let from = begin + p * self.part;
                        let o = &mut o[from..from + self.part];
                        let steps = self.part / book.dims;
                        for i in 0..steps {
                            let v = book.vector(b)?;
                            for (k, v) in v.iter().enumerate() {
                                match self.kind {
                                    0 => o[i + k * steps] += v,
                                    _ => o[i * book.dims + k] += v,
                                }
                            }
                        }
                    }
                    p += 1;
                }
            }
        }
        Some(())
    }
}

struct Mapping {
    /// Channels that are stored as one and its difference to another.
    pairs: Vec<(usize, usize)>,
    /// For each channel, which floor and residue it uses.
    mux: Vec<usize>,
    subs: Vec<(usize, usize)>,
}

impl Mapping {
    fn read(b: &mut Bits, channels: usize, floors: usize, residues: usize) -> Option<Mapping> {
        if b.get(16)? != 0 {
            return None;
        }
        let subs = if b.bit()? == 1 { b.size(4)? + 1 } else { 1 };
        let mut pairs = Vec::new();
        if b.bit()? == 1 {
            let bits = ilog(channels - 1);
            for _ in 0..b.size(8)? + 1 {
                let (m, a) = (b.size(bits)?, b.size(bits)?);
                if m == a || m >= channels || a >= channels {
                    return None;
                }
                pairs.push((m, a));
            }
        }
        if b.get(2)? != 0 {
            return None;
        }
        let mut mux = vec![0; channels];
        if subs > 1 {
            for m in &mut mux {
                *m = b.size(4).filter(|m| *m < subs)?;
            }
        }
        let mut each = || {
            b.get(8)?;
            let (f, r) = (b.size(8)?, b.size(8)?);
            (f < floors && r < residues).then_some((f, r))
        };
        let subs = (0..subs).map(|_| each()).collect::<Option<_>>()?;
        Some(Mapping { pairs, mux, subs })
    }
}

/// Turns a spectrum into sound: the inverse of a "modified discrete cosine
/// transform", by way of a Fourier transform of a quarter of its size.
struct Turn {
    /// Values in the spectrum: half of a block.
    n: usize,
    twist: Vec<(f32, f32)>,
    roots: Vec<(f32, f32)>,
}

impl Turn {
    fn new(block: usize) -> Turn {
        let n = block / 2;
        let of = |a: f64| (a.cos() as f32, a.sin() as f32);
        let twist = |k| of(-PI * (8 * k + 1) as f64 / (8 * n) as f64);
        let roots = |k| of(-2.0 * PI * k as f64 / (n / 2) as f64);
        Turn {
            n,
            twist: (0..n / 2).map(twist).collect(),
            roots: (0..n / 4).map(roots).collect(),
        }
    }

    /// `n` values of a spectrum to a block of `2 n`.
    fn run(&self, x: &[f32], out: &mut Vec<f32>) {
        let (n, half) = (self.n, self.n / 2);
        let times = |a: (f32, f32), b: (f32, f32)| (a.0 * b.0 - a.1 * b.1, a.0 * b.1 + a.1 * b.0);
        let mut z: Vec<(f32, f32)> = (0..half)
            .map(|k| times((x[2 * k], x[n - 1 - 2 * k]), self.twist[k]))
            .collect();
        // The Fourier transform.
        let bits = half.trailing_zeros();
        for i in 0..half {
            let j = if bits == 0 {
                0
            } else {
                i.reverse_bits() >> (usize::BITS - bits)
            };
            if i < j {
                z.swap(i, j);
            }
        }
        let mut len = 2;
        while len <= half {
            let step = half / len;
            for part in z.chunks_exact_mut(len) {
                let (a, b) = part.split_at_mut(len / 2);
                for (k, (a, b)) in a.iter_mut().zip(b).enumerate() {
                    let t = times(*b, self.roots[k * step]);
                    (*a, *b) = ((a.0 + t.0, a.1 + t.1), (a.0 - t.0, a.1 - t.1));
                }
            }
            len *= 2;
        }
        let mut d = vec![0.0; n];
        for (k, z) in z.iter().enumerate() {
            let v = times(*z, self.twist[k]);
            d[2 * k] = v.0;
            d[n - 1 - 2 * k] = -v.1;
        }
        out.clear();
        out.extend(&d[half..]);
        out.extend(d.iter().rev().map(|v| -v));
        out.extend(d[..half].iter().map(|v| -v));
    }
}

pub struct Vorbis {
    channels: usize,
    /// The sizes of short and long blocks.
    blocks: [usize; 2],
    books: Vec<Book>,
    floors: Vec<Floor>,
    residues: Vec<Residue>,
    mappings: Vec<Mapping>,
    modes: Vec<(bool, usize)>,
    turns: [Turn; 2],
    /// How a short and a long block begin.
    slopes: [Vec<f32>; 2],
    /// The second half of the block before, of each channel.
    last: Option<Vec<Vec<f32>>>,
}

fn header<'a>(b: &'a [u8], kind: u8) -> Option<Bits<'a>> {
    let rest = b.strip_prefix(&[kind])?.strip_prefix(b"vorbis")?;
    Some(Bits { b: rest, at: 0 })
}

impl Vorbis {
    /// `config`: the three headers, each after its length in four bytes.
    pub fn new(config: &[u8]) -> Result<Vorbis, &'static str> {
        let mut rest = config;
        let mut next = || {
            let (len, more) = rest.split_first_chunk::<4>()?;
            let (one, more) = more.split_at_checked(u32::from_be_bytes(*len) as usize)?;
            rest = more;
            Some(one)
        };
        let (Some(id), Some(_), Some(setup)) = (next(), next(), next()) else {
            return Err(BAD);
        };
        Vorbis::read(id, setup).ok_or(BAD)
    }

    fn read(id: &[u8], setup: &[u8]) -> Option<Vorbis> {
        let mut b = header(id, 1)?;
        if b.get(32)? != 0 {
            return None;
        }
        let channels = b.size(8).filter(|c| (1..=64).contains(c))?;
        b.get(32)?;
        (0..3).try_for_each(|_| b.get(32).map(drop))?;
        let blocks = [1 << b.get(4)?, 1 << b.get(4)?];
        if blocks[0] < 64 || blocks[0] > blocks[1] || blocks[1] > 8192 {
            return None;
        }
        let b = &mut header(setup, 5)?;
        let n = b.size(8)? + 1;
        let books: Vec<Book> = (0..n).map(|_| Book::read(b)).collect::<Option<_>>()?;
        for _ in 0..b.size(6)? + 1 {
            b.get(16).filter(|t| *t == 0)?;
        }
        let n = b.size(6)? + 1;
        let read = |_| Floor::read(b, books.len());
        let floors: Vec<Floor> = (0..n).map(read).collect::<Option<_>>()?;
        let n = b.size(6)? + 1;
        let read = |_| Residue::read(b, &books);
        let residues: Vec<Residue> = (0..n).map(read).collect::<Option<_>>()?;
        let n = b.size(6)? + 1;
        let read = |_| Mapping::read(b, channels, floors.len(), residues.len());
        let mappings: Vec<Mapping> = (0..n).map(read).collect::<Option<_>>()?;
        let n = b.size(6)? + 1;
        let read = |_| {
            let (long, plain) = (b.bit()? == 1, b.get(32)? == 0);
            let m = b.size(8)?;
            (plain && m < mappings.len()).then_some((long, m))
        };
        let modes: Vec<(bool, usize)> = (0..n).map(read).collect::<Option<_>>()?;
        if b.bit()? != 1 {
            return None;
        }
        let slope = |n: usize| {
            let at = |i| ((i as f64 + 0.5) / (n / 2) as f64 * PI / 2.0).sin();
            let v = |i| (PI / 2.0 * at(i) * at(i)).sin() as f32;
            (0..n / 2).map(v).collect()
        };
        Some(Vorbis {
            channels,
            blocks,
            books,
            floors,
            residues,
            mappings,
            modes,
            turns: blocks.map(Turn::new),
            slopes: blocks.map(slope),
            last: None,
        })
    }

    /// Sound of the next packet, one value for each channel in turn.
    fn packet(&mut self, bytes: &[u8], out: &mut Vec<f32>) -> Option<()> {
        let b = &mut Bits { b: bytes, at: 0 };
        if b.bit()? != 0 {
            // Not one with sound.
            return None;
        }
        let (long, mapping) = *self.modes.get(b.size(ilog(self.modes.len() - 1))?)?;
        let n = self.blocks[usize::from(long)];
        // Long blocks are shaped after the ones next to them.
        let sides = match long {
            true => [b.bit()? == 1, b.bit()? == 1],
            false => [false; 2],
        };
        let map = &self.mappings[mapping];
        let floor = |c: usize| &self.floors[map.subs[map.mux[c]].0];
        let heights: Vec<Option<Vec<usize>>> = (0..self.channels)
            .map(|c| floor(c).heights(b, &self.books))
            .collect();
        let mut used: Vec<bool> = heights.iter().map(Option::is_some).collect();
        for (m, a) in &map.pairs {
            if used[*m] || used[*a] {
                (used[*m], used[*a]) = (true, true);
            }
        }
        let mut spectra = vec![vec![0.0f32; n / 2]; self.channels];
        for (i, sub) in map.subs.iter().enumerate() {
            let own = spectra.iter_mut().enumerate();
            let mut own: Vec<_> = own
                .filter(|(c, _)| map.mux[*c] == i)
                .map(|(c, s)| (s, used[c]))
                .collect();
            self.residues[sub.1].add(b, &self.books, &mut own);
        }
        for &(m, a) in map.pairs.iter().rev() {
            let Some((mag, ang)) = two(&mut spectra, m, a) else {
                continue;
            };
            for (m, a) in mag.iter_mut().zip(ang.iter_mut()) {
                let (x, y) = (*m, *a);
                (*m, *a) = match (x > 0.0, y > 0.0) {
                    (true, true) => (x, x - y),
                    (true, false) => (x + y, x),
                    (false, true) => (x, x + y),
                    (false, false) => (x - y, x),
                };
            }
        }
        let mut blocks = Vec::with_capacity(self.channels);
        for (c, s) in spectra.iter_mut().enumerate() {
            let mut block = Vec::new();
            match &heights[c] {
                Some(h) => {
                    floor(c).shape(h, s);
                    self.turns[usize::from(long)].run(s, &mut block);
                    self.window(&mut block, sides);
                }
                None => block.resize(n, 0.0),
            }
            blocks.push(block);
        }
        self.join(&blocks, out);
        let rest = |b: Vec<f32>| b[n / 2..].to_vec();
        self.last = Some(blocks.into_iter().map(rest).collect());
        Some(())
    }

    /// Let a block begin and end softly, over as much as it shares with the
    /// ones next to it.
    fn window(&self, block: &mut [f32], sides: [bool; 2]) {
        let half = block.len() / 2;
        for (side, long) in sides.into_iter().enumerate() {
            let slope = &self.slopes[usize::from(long)];
            // Short blocks have short slopes, which fill them.
            let from = half / 2 - slope.len() / 2;
            for i in 0..half {
                let k = match i {
                    i if i < from => 0.0,
                    i => slope.get(i - from).copied().unwrap_or(1.0),
                };
                let i = if side == 0 { i } else { 2 * half - 1 - i };
                block[i] *= k;
            }
        }
    }

    /// What this block and the one before it share, and what lies between.
    fn join(&self, blocks: &[Vec<f32>], out: &mut Vec<f32>) {
        let Some(last) = &self.last else { return };
        let (a, b) = (last[0].len(), blocks[0].len() / 2);
        // Their middles are a quarter of each apart.
        let n = (a + b) / 2;
        let order: &[usize] = match self.channels {
            3 => &[0, 2, 1],
            5 => &[0, 2, 1, 3, 4],
            6 => &[0, 2, 1, 5, 3, 4],
            _ => &[],
        };
        for i in 0..n {
            for c in 0..self.channels {
                let c = order.get(c).copied().unwrap_or(c);
                let x = last[c].get(i).copied().unwrap_or(0.0);
                let at = (i + b).checked_sub(n);
                let y = at.map_or(0.0, |at| blocks[c][at]);
                out.push(x + y);
            }
        }
    }
}

impl crate::system::Sounds for Vorbis {
    fn feed(&mut self, bytes: &[u8], out: &mut Vec<f32>) -> Result<(), String> {
        let done = self.packet(bytes, out);
        done.ok_or("a packet of Vorbis is damaged".into())
    }

    fn reset(&mut self) {
        self.last = None;
    }
}

/// Two different items of a list, both to change.
fn two<T>(v: &mut [T], a: usize, b: usize) -> Option<(&mut T, &mut T)> {
    if a < b {
        let (l, r) = v.split_at_mut(b);
        Some((l.get_mut(a)?, r.first_mut()?))
    } else if b < a {
        let (l, r) = v.split_at_mut(a);
        Some((r.first_mut()?, l.get_mut(b)?))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_spectrum_becomes_sound() {
        for block in [64, 256, 2048] {
            let half = block / 2;
            let x: Vec<f32> = (0..half)
                .map(|i| ((i * 37 % 101) as f32 - 50.0) / 50.0)
                .collect();
            let mut out = Vec::new();
            Turn::new(block).run(&x, &mut out);
            assert_eq!(out.len(), block);
            for i in (0..block).step_by(block / 16 + 1) {
                let turn = |k: usize| {
                    let a = (2 * i + 1 + half) as f64 * (2 * k + 1) as f64;
                    (a * PI / (2 * block) as f64).cos()
                };
                let sum = |s: f64, (k, x): (usize, &f32)| s + f64::from(*x) * turn(k);
                let want = x.iter().enumerate().fold(0.0, sum);
                assert!((want - f64::from(out[i])).abs() < 1e-3, "{block}: {i}");
            }
        }
    }

    #[test]
    fn words_are_given_out_in_order() {
        // The example of the specification.
        let t = tree(&[2, 4, 4, 4, 4, 2, 3, 3]).unwrap();
        let words = ["00", "0100", "0101", "0110", "0111", "10", "110", "111"];
        for (e, w) in words.iter().enumerate() {
            let bits = w.bytes().rev().fold(0, |v, b| v << 1 | (b - b'0'));
            let book = Book {
                dims: 1,
                entries: 8,
                tree: t.clone(),
                vectors: Vec::new(),
            };
            let b = &mut Bits { b: &[bits], at: 0 };
            assert_eq!((book.entry(b), b.at), (Some(e), w.len()));
        }
        // More words than there can be.
        assert!(tree(&[1, 1, 1]).is_none());
    }

    #[test]
    fn small_things() {
        assert_eq!((ilog(0), ilog(1), ilog(7), ilog(8)), (0, 1, 3, 4));
        assert_eq!((root(625, 4), root(624, 4), root(1, 3)), (5, 4, 1));
        assert!((loud(0) - 1.064_986_3e-7).abs() < 1e-12 && loud(255) == 1.0);
    }
}
