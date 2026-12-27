//! Sound that scripts make (5.0): the graph of nodes of the Web Audio API,
//! worked out in blocks of 128 moments. It knows nothing of pages or of
//! loudspeakers: whoever uses it asks for the next block.

pub mod fft;
mod nodes;
pub mod param;

pub use nodes::*;
use param::Param;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

pub const BLOCK: usize = 128;
pub type Block = [f32; BLOCK];
pub const MOST_CHANNELS: usize = 32;
const MOST_NODES: usize = 50_000;

/// A block of sound with some channels. None of them: silence, which
/// everybody takes for one channel.
#[derive(Clone, Debug, Default)]
pub struct Bus(pub Vec<Block>);

impl Bus {
    pub fn silent(channels: usize) -> Bus {
        Bus(vec![[0.0; BLOCK]; channels])
    }

    pub fn is_silent(&self) -> bool {
        self.0.is_empty()
    }

    /// With this many channels: mixed as loudspeakers are, or `discrete`.
    pub fn mixed(&self, to: usize, discrete: bool) -> Bus {
        let c = &self.0;
        let from = c.len();
        if from == to || from == 0 || to == 0 {
            return if from == 0 {
                Bus::silent(to)
            } else {
                self.clone()
            };
        }
        let mut out = Bus::silent(to);
        let mut add = |to: usize, of: usize, k: f32| {
            out.0[to]
                .iter_mut()
                .zip(&c[of])
                .for_each(|(o, v)| *o += v * k);
        };
        const R: f32 = std::f32::consts::FRAC_1_SQRT_2;
        match (from, to, discrete) {
            (1, 2 | 4, false) => {
                add(0, 0, 1.0);
                add(1, 0, 1.0);
            }
            (1, 6, false) => add(2, 0, 1.0),
            (2, 1, false) => (0..2).for_each(|i| add(0, i, 0.5)),
            (4, 1, false) => (0..4).for_each(|i| add(0, i, 0.25)),
            (6, 1, false) => {
                add(0, 0, R);
                add(0, 1, R);
                add(0, 2, 1.0);
                add(0, 4, 0.5);
                add(0, 5, 0.5);
            }
            (4, 2, false) => (0..4).for_each(|i| add(i % 2, i, 0.5)),
            (6, 2, false) => {
                for i in 0..2 {
                    add(i, i, 1.0);
                    add(i, 2, R);
                    add(i, 4 + i, R);
                }
            }
            (4, 6, false) => {
                (0..2).for_each(|i| add(i, i, 1.0));
                (0..2).for_each(|i| add(4 + i, 2 + i, 1.0));
            }
            (6, 4, false) => {
                for i in 0..2 {
                    add(i, i, 1.0);
                    add(i, 2, R);
                    add(2 + i, 4 + i, 1.0);
                }
            }
            _ => (0..from.min(to)).for_each(|i| add(i, i, 1.0)),
        }
        out
    }

    fn add(&mut self, other: &Bus) {
        for (a, b) in self.0.iter_mut().zip(&other.0) {
            a.iter_mut().zip(b).for_each(|(a, b)| *a += b);
        }
    }
}

/// How many channels a node's input has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// As many as the one with the most that is connected.
    Max,
    /// The same, but not more than the node's count.
    Clamped,
    Explicit,
}

pub struct Node {
    pub kind: Kind,
    /// For each input, which outputs of which nodes go into it.
    inputs: Vec<Vec<(u32, usize)>>,
    outputs: Vec<Bus>,
    pub params: Vec<Param>,
    pub channels: usize,
    pub mode: Mode,
    pub discrete: bool,
    /// Scripts have let go of it.
    loose: bool,
    /// Blocks since something came in.
    quiet: u32,
}

/// The graph.
pub struct Graph {
    pub rate: f32,
    /// Moments that have been worked out.
    pub done: u64,
    nodes: HashMap<u32, Node>,
    /// In the order of working out, or empty when that has to be found.
    order: Vec<(u32, bool)>,
    /// Sources that ended since somebody asked.
    pub ended: Vec<u32>,
    /// Blocks for scripts: node, moment, and what came in.
    pub scripts: Vec<(u32, u64, Vec<Vec<f32>>)>,
    destination: u32,
}

pub const DESTINATION: u32 = 0;
pub const LISTENER: u32 = 1;

impl Graph {
    pub fn new(rate: f32, channels: usize) -> Graph {
        let mut g = Graph {
            rate,
            done: 0,
            nodes: HashMap::new(),
            order: Vec::new(),
            ended: Vec::new(),
            scripts: Vec::new(),
            destination: DESTINATION,
        };
        g.add(DESTINATION, Kind::Through);
        g.add(LISTENER, Kind::Listener);
        if let Some(d) = g.nodes.get_mut(&DESTINATION) {
            (d.channels, d.mode) = (channels, Mode::Explicit);
        }
        g
    }

    pub fn now(&self) -> f64 {
        self.done as f64 / f64::from(self.rate)
    }

    /// False if there are too many.
    pub fn add(&mut self, id: u32, kind: Kind) -> bool {
        if self.nodes.len() >= MOST_NODES {
            return false;
        }
        let (inputs, outputs) = kind.ends();
        let (channels, mode, discrete) = kind.mixing();
        self.nodes.insert(
            id,
            Node {
                params: kind.params(self.rate),
                kind,
                inputs: vec![Vec::new(); inputs],
                outputs: vec![Bus::default(); outputs],
                channels,
                mode,
                discrete,
                loose: false,
                quiet: 0,
            },
        );
        self.order.clear();
        true
    }

    pub fn node(&mut self, id: u32) -> Option<&mut Node> {
        self.nodes.get_mut(&id)
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    pub fn connect(&mut self, from: u32, output: usize, to: u32, input: usize) {
        if !self
            .nodes
            .get(&from)
            .is_some_and(|n| output < n.outputs.len())
        {
            return;
        }
        if let Some(l) = self
            .nodes
            .get_mut(&to)
            .and_then(|n| n.inputs.get_mut(input))
        {
            if !l.contains(&(from, output)) {
                l.push((from, output));
                self.order.clear();
            }
        }
    }

    pub fn connect_param(&mut self, from: u32, output: usize, to: u32, param: usize) {
        if !self
            .nodes
            .get(&from)
            .is_some_and(|n| output < n.outputs.len())
        {
            return;
        }
        if let Some(p) = self
            .nodes
            .get_mut(&to)
            .and_then(|n| n.params.get_mut(param))
        {
            if !p.inputs.contains(&(from, output)) {
                p.inputs.push((from, output));
                self.order.clear();
            }
        }
    }

    /// Undo what `from` is connected to: all of it, or what fits.
    pub fn disconnect(
        &mut self,
        from: u32,
        output: Option<usize>,
        to: Option<u32>,
        end: Option<(bool, usize)>,
    ) {
        let gone = |c: &(u32, usize)| c.0 == from && output.is_none_or(|o| o == c.1);
        for (id, n) in &mut self.nodes {
            if to.is_some_and(|t| t != *id) {
                continue;
            }
            for (i, l) in n.inputs.iter_mut().enumerate() {
                if end.is_none_or(|e| e == (false, i)) {
                    l.retain(|c| !gone(c));
                }
            }
            for (i, p) in n.params.iter_mut().enumerate() {
                if end.is_none_or(|e| e == (true, i)) {
                    p.inputs.retain(|c| !gone(c));
                }
            }
        }
        self.order.clear();
    }

    /// Scripts can't reach the node any more: it goes once it is silent.
    pub fn let_go(&mut self, id: u32) {
        if let Some(n) = self.nodes.get_mut(&id).filter(|_| id > LISTENER) {
            n.loose = true;
        }
    }

    /// Sort the nodes so that each comes after those it hears. In a ring
    /// the delays give what they have before they hear anything; a ring
    /// without a delay stays silent.
    fn sort(&mut self) {
        // 1 while it is being looked at, 2 when it is done.
        let mut state: HashMap<u32, u8> = HashMap::new();
        let mut rings: HashSet<u32> = HashSet::new();
        let mut ids: Vec<u32> = self.nodes.keys().copied().collect();
        ids.sort_unstable();
        // First which delays are in rings: those that hear themselves.
        for &id in &ids {
            if matches!(self.nodes[&id].kind, Kind::Delay(_)) {
                let mut todo = self.heard_by(id);
                let mut seen = HashSet::new();
                while let Some(n) = todo.pop() {
                    if n == id {
                        rings.insert(id);
                        break;
                    }
                    if seen.insert(n) {
                        todo.extend(self.heard_by(n));
                    }
                }
            }
        }
        let mut order: Vec<(u32, bool)> = rings.iter().map(|&r| (r, true)).collect();
        order.sort_unstable();
        let mut silent = HashSet::new();
        for id in ids {
            // By hand: the graph may be deeper than the stack.
            let mut todo = vec![(id, false)];
            while let Some((n, over)) = todo.pop() {
                if over {
                    state.insert(n, 2);
                    order.push((n, false));
                    continue;
                }
                match state.get(&n) {
                    Some(1) => {
                        silent.insert(n);
                        continue;
                    }
                    Some(_) => continue,
                    None => {}
                }
                state.insert(n, 1);
                todo.push((n, true));
                for h in self.heard_by(n) {
                    if !rings.contains(&h) && state.get(&h) != Some(&2) {
                        if state.get(&h) == Some(&1) {
                            silent.insert(h);
                        } else {
                            todo.push((h, false));
                        }
                    }
                }
            }
        }
        for (id, n) in &mut self.nodes {
            if let Kind::Delay(d) = &mut n.kind {
                d.ring = rings.contains(id);
            }
        }
        order.retain(|(id, _)| !silent.contains(id));
        for id in silent {
            if let Some(n) = self.nodes.get_mut(&id) {
                n.outputs.iter_mut().for_each(|o| o.0.clear());
            }
        }
        self.order = order;
    }

    fn heard_by(&self, id: u32) -> Vec<u32> {
        let Some(n) = self.nodes.get(&id) else {
            return Vec::new();
        };
        let ends = n.inputs.iter().flatten();
        let more = n.params.iter().flat_map(|p| &p.inputs);
        let all = ends.chain(more).map(|c| c.0);
        all.filter(|c| self.nodes.contains_key(c)).collect()
    }

    /// What goes into one input.
    fn gather(&self, n: &Node, input: usize) -> Bus {
        let from: Vec<&Bus> = n.inputs[input]
            .iter()
            .filter_map(|(id, o)| self.nodes.get(id)?.outputs.get(*o))
            .filter(|b| !b.is_silent())
            .collect();
        if from.is_empty() {
            return Bus::default();
        }
        let most = from.iter().map(|b| b.0.len()).max().unwrap_or(1);
        let channels = match n.mode {
            Mode::Max => most,
            Mode::Clamped => most.min(n.channels),
            Mode::Explicit => n.channels,
        };
        if let [one] = from[..] {
            return one.mixed(channels, n.discrete);
        }
        let mut sum = Bus::silent(channels);
        from.iter()
            .for_each(|b| sum.add(&b.mixed(channels, n.discrete)));
        sum
    }

    /// Work out the next block, and give what goes to the loudspeaker.
    pub fn work(&mut self) -> Bus {
        if self.order.is_empty() {
            self.sort();
        }
        let t = self.now();
        let step = 1.0 / f64::from(self.rate);
        let listener = self.nodes.get_mut(&LISTENER).map(|l| {
            let mut at = [0.0; 9];
            for (p, v) in l.params.iter_mut().zip(&mut at) {
                let mut b = [0.0; BLOCK];
                p.fill(t, step, None, &mut b);
                *v = b[0];
            }
            at
        });
        let listener = listener.unwrap_or_default();
        let order = std::mem::take(&mut self.order);
        for &(id, early) in &order {
            let Some(mut n) = self.nodes.remove(&id) else {
                continue;
            };
            if early {
                // The delay's time can't follow what comes later.
                let mut values = vec![[0.0; BLOCK]; n.params.len()];
                for (p, v) in n.params.iter_mut().zip(&mut values) {
                    p.fill(t, step, None, v);
                }
                if let Kind::Delay(d) = &mut n.kind {
                    n.outputs[0] = d.give(&values[0], self.rate);
                }
                self.nodes.insert(id, n);
                continue;
            }
            let inputs: Vec<Bus> = (0..n.inputs.len()).map(|i| self.gather(&n, i)).collect();
            let mut values = vec![[0.0; BLOCK]; n.params.len()];
            let mut same = true;
            for (p, v) in n.params.iter_mut().zip(&mut values) {
                let mut more: Option<Block> = None;
                for (from, o) in &p.inputs {
                    let b = self.nodes.get(from).and_then(|f| f.outputs.get(*o));
                    if let Some(b) = b.filter(|b| !b.is_silent()) {
                        let one = b.mixed(1, false);
                        let sum = more.get_or_insert([0.0; BLOCK]);
                        sum.iter_mut().zip(&one.0[0]).for_each(|(s, v)| *s += v);
                    }
                }
                same &= p.fill(t, step, more.as_ref(), v);
            }
            n.quiet = if inputs.iter().all(Bus::is_silent) {
                n.quiet.saturating_add(1)
            } else {
                0
            };
            let mut world = World {
                id,
                done: self.done,
                rate: self.rate,
                steady: same,
                listener: &listener,
                quiet: n.quiet,
                ended: &mut self.ended,
                scripts: &mut self.scripts,
            };
            n.kind.work(&inputs, &values, &mut n.outputs, &mut world);
            self.nodes.insert(id, n);
        }
        self.order = order;
        self.done += BLOCK as u64;
        if self.done.is_multiple_of(BLOCK as u64 * 64) {
            self.tidy();
        }
        let out = self
            .nodes
            .get(&self.destination)
            .map(|d| (d.outputs[0].clone(), d.channels));
        let (out, channels) = out.unwrap_or_default();
        match out.is_silent() {
            true => Bus::silent(channels),
            false => out,
        }
    }

    /// Remove nodes that nobody can use or hear any more.
    fn tidy(&mut self) {
        // Ten seconds of silence end every echo.
        let long = (self.rate * 10.0 / BLOCK as f32) as u32;
        let over: Vec<u32> = self
            .nodes
            .iter()
            .filter(|(_, n)| {
                let deaf = n.inputs.iter().all(Vec::is_empty)
                    && n.params.iter().all(|p| p.inputs.is_empty());
                n.loose
                    && match n.kind.sounds() {
                        Some(playing) => !playing,
                        None => deaf && (!n.kind.echoes() || n.quiet > long),
                    }
            })
            .map(|(id, _)| *id)
            .collect();
        for id in &over {
            self.nodes.remove(id);
        }
        if !over.is_empty() {
            let there: HashSet<u32> = self.nodes.keys().copied().collect();
            for n in self.nodes.values_mut() {
                n.inputs
                    .iter_mut()
                    .for_each(|l| l.retain(|c| there.contains(&c.0)));
                n.params
                    .iter_mut()
                    .for_each(|p| p.inputs.retain(|c| there.contains(&c.0)));
            }
            self.order.clear();
        }
    }
}

/// What a node knows of the rest.
pub struct World<'a> {
    pub id: u32,
    pub done: u64,
    pub rate: f32,
    /// All its params are the same through the block.
    pub steady: bool,
    pub listener: &'a [f32; 9],
    pub quiet: u32,
    pub ended: &'a mut Vec<u32>,
    pub scripts: &'a mut Vec<(u32, u64, Vec<Vec<f32>>)>,
}

/// Sound in memory: `AudioBuffer`.
#[derive(Debug, Default)]
pub struct Sound {
    pub rate: f32,
    pub channels: Vec<Vec<f32>>,
}

impl Sound {
    pub fn len(&self) -> usize {
        self.channels.first().map_or(0, Vec::len)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The same with another rate.
    pub fn at_rate(self: Arc<Sound>, rate: f32) -> Arc<Sound> {
        if (self.rate - rate).abs() < 0.5 || self.is_empty() {
            return self;
        }
        let k = f64::from(self.rate) / f64::from(rate);
        let n = (self.len() as f64 / k).round() as usize;
        // A windowed sinc, 16 to each side, wider when it goes down.
        let wide = k.max(1.0);
        let reach = (16.0 * wide).ceil() as i64;
        let one = |c: &Vec<f32>| {
            let value = |i: usize| {
                let at = i as f64 * k;
                let mid = at.floor() as i64;
                let (mut sum, mut all) = (0.0, 0.0);
                for j in mid - reach + 1..=mid + reach {
                    let x = (j as f64 - at) / wide;
                    let w = 0.5 + 0.5 * (std::f64::consts::PI * x / 16.0).cos();
                    let px = std::f64::consts::PI * x;
                    let s = if px.abs() < 1e-9 { 1.0 } else { px.sin() / px };
                    let k = if x.abs() < 16.0 { s * w } else { 0.0 };
                    all += k;
                    if let Some(v) = usize::try_from(j).ok().and_then(|j| c.get(j)) {
                        sum += f64::from(*v) * k;
                    }
                }
                (sum / all) as f32
            };
            (0..n).map(value).collect()
        };
        Arc::new(Sound {
            rate,
            channels: self.channels.iter().map(one).collect(),
        })
    }
}

#[cfg(test)]
mod tests;
