//! What WebGL remembers between calls, and the calls. Things that scripts
//! hold (buffers, textures …) go by numbers; 0 is none.

use crate::carded::{stamp, Carded};
use crate::exec::{run, slot, Patience};
use crate::format::*;
use crate::ir::*;
use crate::raster::*;
use crate::tex::*;
use crate::ty::{Dim, Ty, B};
use crate::{compile, Stage};
use std::collections::HashMap;
use std::sync::Arc;

pub const NO_ERROR: u32 = 0;
pub const INVALID_ENUM: u32 = 0x500;
pub const INVALID_VALUE: u32 = 0x501;
pub const INVALID_OPERATION: u32 = 0x502;
pub const INVALID_FRAMEBUFFER: u32 = 0x506;
pub const CONTEXT_LOST: u32 = 0x9242;
pub const OUT_OF_MEMORY: u32 = 0x505;

pub const ATTRIBS: usize = 16;
pub const UNITS: usize = 32;
pub const TARGETS: usize = 8;
/// Longest side of anything.
pub const LARGEST: u32 = 8192;
/// Most corners worked on at once.
const MOST_CORNERS: usize = 1 << 22;
/// Most bytes one context may keep.
const MOST_BYTES: usize = 1 << 30;

pub(crate) type Does<T = ()> = Result<T, u32>;

#[derive(Default)]
pub(crate) struct Shader {
    vertex: bool,
    source: String,
    code: Option<Arc<Code>>,
    log: String,
}

/// Where a uniform's value goes: in the vertex shader, the fragment shader.
#[derive(Clone, Debug)]
pub struct Uni {
    pub name: String,
    pub ty: Ty,
    /// How many, for an array.
    pub count: usize,
    at: [Option<u32>; 2],
    /// Of a block: which, where, and the steps of arrays and matrices.
    pub block: Option<(usize, u32, u32, u32, bool)>,
}

#[derive(Clone, Debug)]
pub struct Attrib {
    pub name: String,
    pub ty: Ty,
    pub location: u32,
    pub(crate) cols: Vec<Col>,
}

#[derive(Default)]
pub(crate) struct Program {
    shaders: [u32; 2],
    asked: HashMap<String, u32>,
    log: String,
    linked: Option<Linked>,
}

pub(crate) struct Linked {
    pub(crate) code: [Arc<Code>; 2],
    pub(crate) attribs: Vec<Attrib>,
    pub(crate) uniforms: Vec<Uni>,
    /// A location is one uniform or one of an array.
    pub(crate) locations: Vec<(usize, usize)>,
    pub(crate) values: [Vec<u32>; 2],
    /// Columns with constants and uniforms in place, while nothing changed.
    pub(crate) ready: [Vec<Column>; 2],
    pub(crate) changed: bool,
    pub(crate) blocks: Vec<(String, u32, [Option<usize>; 2])>,
    pub(crate) bindings: Vec<u32>,
    pub(crate) inputs: Inputs,
    /// Of the vertex shader, what goes on.
    pub(crate) sent: Vec<Col>,
    /// Of its two shaders, for the card.
    pub(crate) numbers: [u64; 2],
}

#[derive(Default)]
pub(crate) struct Buffer {
    pub(crate) data: Vec<u8>,
    pub(crate) index: bool,
    /// Another with each change.
    pub(crate) stamp: u64,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Pointer {
    pub(crate) on: bool,
    pub(crate) buffer: u32,
    pub(crate) size: u32,
    pub(crate) ty: u32,
    pub(crate) normal: bool,
    pub(crate) whole: bool,
    pub(crate) stride: u32,
    pub(crate) from: usize,
    pub(crate) divisor: u32,
}

impl Default for Pointer {
    fn default() -> Self {
        Pointer {
            on: false,
            buffer: 0,
            size: 4,
            ty: FLOAT,
            normal: false,
            whole: false,
            stride: 0,
            from: 0,
            divisor: 0,
        }
    }
}

#[derive(Default, Clone)]
pub(crate) struct Arrays {
    pub(crate) pointers: [Pointer; ATTRIBS],
    pub(crate) elements: u32,
}

pub(crate) struct Render {
    pub(crate) level: Level,
    pub(crate) samples: usize,
    /// With more than one sample there are more texels than the size says.
    pub(crate) stencil: Option<Vec<u8>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub(crate) enum Attached {
    #[default]
    None,
    Render(u32),
    /// Texture, level, side and layer.
    Texture(u32, usize, usize, usize),
}

#[derive(Clone)]
pub(crate) struct Frame {
    pub(crate) colors: [Attached; TARGETS],
    pub(crate) depth: Attached,
    pub(crate) stencil: Attached,
    pub(crate) draws: [u32; TARGETS],
    pub(crate) reads: u32,
}

impl Default for Frame {
    fn default() -> Self {
        let mut draws = [0; TARGETS];
        draws[0] = 0x8ce0;
        Frame {
            colors: Default::default(),
            depth: Attached::None,
            stencil: Attached::None,
            draws,
            reads: 0x8ce0,
        }
    }
}

/// What a script asked for when it made the context.
#[derive(Clone, Copy, Debug)]
pub struct Wishes {
    pub newer: bool,
    pub alpha: bool,
    pub depth: bool,
    pub stencil: bool,
    pub smooth: bool,
    pub multiplied: bool,
    pub keep: bool,
}

pub struct Context {
    pub wishes: Wishes,
    pub(crate) screen: Target,
    /// The picture was shown: the next one begins empty.
    pub(crate) shown: bool,
    /// Something was drawn on the screen since it was shown last.
    pub fresh: bool,
    pub(crate) error: u32,
    pub(crate) last: u32,
    pub(crate) bytes: usize,
    pub(crate) shaders: HashMap<u32, Shader>,
    pub(crate) programs: HashMap<u32, Program>,
    pub(crate) buffers: HashMap<u32, Buffer>,
    pub(crate) textures: HashMap<u32, Texture>,
    pub(crate) samplers: HashMap<u32, How>,
    pub(crate) renders: HashMap<u32, Render>,
    pub(crate) frames: HashMap<u32, Frame>,
    pub(crate) arrays: HashMap<u32, Arrays>,
    pub(crate) program: u32,
    pub(crate) array: u32,
    pub(crate) bound: HashMap<u32, u32>,
    /// Uniform buffers: which, from where, how much.
    pub(crate) ranges: Vec<(u32, usize, usize)>,
    pub(crate) unit: usize,
    pub(crate) units: Vec<[u32; 4]>,
    pub(crate) unit_samplers: [u32; UNITS],
    pub(crate) empty: [Texture; 4],
    pub(crate) draw_frame: u32,
    pub(crate) read_frame: u32,
    pub(crate) render: u32,
    pub(crate) constants: [[u32; 4]; ATTRIBS],
    pub rows: Rows,
    pub pack: Rows,
    pub(crate) on: HashMap<u32, bool>,
    pub(crate) viewport: [i32; 4],
    pub(crate) scissor: [i32; 4],
    pub(crate) range: [f32; 2],
    pub(crate) clear_color: [f32; 4],
    pub(crate) clear_depth: f32,
    pub(crate) clear_stencil: u8,
    pub(crate) mask: [bool; 4],
    pub(crate) depth_mask: bool,
    pub(crate) depth_func: u32,
    pub(crate) cull: u32,
    pub(crate) front: u32,
    pub(crate) offset: [f32; 2],
    pub(crate) blend: Blend,
    pub(crate) faces: [Face; 2],
    pub(crate) line: f32,
    /// Whether anything was drawn, for those who asked.
    pub any_drawn: bool,
    /// Something took far too long; nothing is drawn any more.
    pub(crate) tired: bool,
    /// The graphics card, if one draws.
    pub(crate) card: Option<Box<Carded>>,
}

fn screen(w: u32, h: u32, how: &Wishes) -> Target {
    let samples = if how.smooth { 4 } else { 1 };
    let n = w as usize * h as usize * samples;
    let blank = [0, 0, 0, if how.alpha { 0 } else { 255 }];
    Target {
        width: w as usize,
        height: h as usize,
        samples,
        colors: vec![Some(Surface {
            texels: Texels::Byte(vec![blank; n]),
            srgb: false,
            has: [true, true, true, how.alpha],
        })],
        depth: how.depth.then(|| vec![1.0; n]),
        stencil: how.stencil.then(|| vec![0; n]),
    }
}

impl Context {
    pub fn new(w: u32, h: u32, wishes: Wishes) -> Context {
        let face = Face {
            func: 0x207,
            reference: 0,
            mask: 255,
            write: 255,
            ops: [0x1e00; 3],
        };
        Context {
            screen: screen(w, h, &wishes),
            shown: false,
            fresh: true,
            error: NO_ERROR,
            last: 0,
            bytes: 0,
            shaders: HashMap::new(),
            programs: HashMap::new(),
            buffers: HashMap::new(),
            textures: HashMap::new(),
            samplers: HashMap::new(),
            renders: HashMap::new(),
            frames: HashMap::new(),
            arrays: HashMap::from([(0, Arrays::default())]),
            program: 0,
            array: 0,
            bound: HashMap::new(),
            ranges: vec![(0, 0, 0); 24],
            unit: 0,
            units: vec![[0; 4]; UNITS],
            unit_samplers: [0; UNITS],
            empty: [Dim::D2, Dim::Cube, Dim::D3, Dim::Array].map(Texture::new),
            draw_frame: 0,
            read_frame: 0,
            render: 0,
            constants: [[0, 0, 0, 1f32.to_bits()]; ATTRIBS],
            rows: Rows::default(),
            pack: Rows::default(),
            // Dithering is on, and does nothing.
            on: HashMap::from([(0xbd0, true)]),
            viewport: [0, 0, w as i32, h as i32],
            scissor: [0, 0, w as i32, h as i32],
            range: [0.0, 1.0],
            clear_color: [0.0; 4],
            clear_depth: 1.0,
            clear_stencil: 0,
            mask: [true; 4],
            depth_mask: true,
            depth_func: 0x201,
            cull: 0x405,
            front: 0x901,
            offset: [0.0; 2],
            blend: Blend {
                from: [1; 2],
                to: [0; 2],
                how: [0x8006; 2],
                color: [0.0; 4],
            },
            faces: [face; 2],
            line: 1.0,
            any_drawn: false,
            tired: false,
            card: None,
            wishes,
        }
    }

    /// The same, drawn by a graphics card if there is one.
    pub fn quick(w: u32, h: u32, wishes: Wishes) -> Context {
        let mut c = Context::new(w, h, wishes);
        if let Some(card) = crate::card::find() {
            c.use_card(card);
        }
        c
    }

    /// The canvas has another size, or the same again: it is empty.
    pub fn resize(&mut self, w: u32, h: u32) {
        self.renew_screen();
        self.screen = screen(w, h, &self.wishes);
        self.fresh = true;
        self.shown = false;
    }

    pub fn size(&self) -> (u32, u32) {
        (self.screen.width as u32, self.screen.height as u32)
    }

    /// The picture as the page shows it: from the top, colours multiplied
    /// by their opacity.
    pub fn show(&mut self) -> Vec<u8> {
        self.fresh = false;
        if let Some(b) = self.show_by_card() {
            return b;
        }
        self.shown = !self.wishes.keep;
        let (w, h, n) = (self.screen.width, self.screen.height, self.screen.samples);
        let mut out = Vec::with_capacity(w * h * 4);
        let Some(Some(Surface {
            texels: Texels::Byte(t),
            ..
        })) = self.screen.colors.first()
        else {
            return vec![0; w * h * 4];
        };
        let multiply = self.wishes.alpha && !self.wishes.multiplied;
        for y in (0..h).rev() {
            for p in t[y * w * n..(y + 1) * w * n].chunks_exact(n) {
                let mut c = p[0];
                if n > 1 {
                    let sum = |k: usize| p.iter().map(|p| p[k] as u32).sum::<u32>();
                    c = std::array::from_fn(|k| ((sum(k) + n as u32 / 2) / n as u32) as u8);
                }
                if multiply {
                    let a = c[3] as u32;
                    (0..3).for_each(|k| c[k] = ((c[k] as u32 * a + 127) / 255) as u8);
                }
                out.extend(c);
            }
        }
        out
    }

    pub fn fail(&mut self, e: u32) {
        if self.error == NO_ERROR {
            self.error = e;
        }
    }

    pub fn take_error(&mut self) -> u32 {
        std::mem::replace(&mut self.error, NO_ERROR)
    }

    fn done(&mut self, r: Does) {
        if let Err(e) = r {
            self.fail(e);
        }
    }

    fn id(&mut self) -> u32 {
        self.last += 1;
        self.last
    }

    pub(crate) fn is_on(&self, what: u32) -> bool {
        self.on.get(&what).copied().unwrap_or(false)
    }

    /// Room for so many bytes more.
    fn room(&mut self, n: usize) -> Does {
        if self.bytes + n > MOST_BYTES {
            return Err(OUT_OF_MEMORY);
        }
        self.bytes += n;
        Ok(())
    }

    // -------------------------------------------------- shaders and programs

    pub fn shader_source(&mut self, id: u32, text: &str) {
        if let Some(s) = self.shaders.get_mut(&id) {
            s.source = text.to_string();
        }
    }

    pub fn compile(&mut self, id: u32) {
        let newer = self.wishes.newer;
        let Some(s) = self.shaders.get_mut(&id) else {
            return self.fail(INVALID_VALUE);
        };
        let stage = if s.vertex {
            Stage::Vertex
        } else {
            Stage::Fragment
        };
        let r = compile(&s.source, stage);
        (s.code, s.log) = match r {
            Ok(c) if c.version == 300 && !newer => (
                None,
                "ERROR: 0:1: '300' : version number not supported".into(),
            ),
            Ok(c) => (Some(Arc::new(c)), String::new()),
            Err(e) => (None, format!("ERROR: 0:{}: {}\n", e.line, e.what)),
        };
    }

    pub fn shader_log(&self, id: u32) -> String {
        self.shaders
            .get(&id)
            .map_or(String::new(), |s| s.log.clone())
    }
    pub fn shader_text(&self, id: u32) -> String {
        self.shaders
            .get(&id)
            .map_or(String::new(), |s| s.source.clone())
    }
    pub fn program_log(&self, id: u32) -> String {
        self.programs
            .get(&id)
            .map_or(String::new(), |s| s.log.clone())
    }
    pub fn bind_attrib(&mut self, id: u32, location: u32, name: &str) {
        if let Some(p) = self.programs.get_mut(&id) {
            p.asked.insert(name.to_string(), location);
        }
    }

    fn link(&mut self, id: u32) {
        let Some(p) = self.programs.get(&id) else {
            return self.fail(INVALID_VALUE);
        };
        let codes = p
            .shaders
            .map(|s| self.shaders.get(&s).and_then(|s| s.code.clone()));
        let asked = p.asked.clone();
        let made = match codes {
            [Some(a), Some(b)] => link([a, b], &asked),
            _ => Err("a shader is missing or was not compiled".into()),
        };
        if let Some(p) = self.programs.get_mut(&id) {
            (p.linked, p.log) = match made {
                Ok(l) => (Some(l), String::new()),
                Err(e) => (None, e),
            };
        }
    }

    fn linked(&self, id: u32) -> Option<&Linked> {
        self.programs.get(&id)?.linked.as_ref()
    }

    pub fn attrib_location(&self, id: u32, name: &str) -> i32 {
        let l = self.linked(id);
        let a = l.and_then(|l| l.attribs.iter().find(|a| a.name == name));
        a.map_or(-1, |a| a.location as i32)
    }

    /// The number of a uniform's place, or -1.
    pub fn uniform_location(&self, id: u32, name: &str) -> i32 {
        let Some(l) = self.linked(id) else { return -1 };
        let (bare, n) = match name.strip_suffix(']').and_then(|n| n.rsplit_once('[')) {
            Some((b, n)) => match n.parse::<usize>() {
                Ok(n) => (b, Some(n)),
                Err(_) => return -1,
            },
            None => (name, None),
        };
        let find = |u: &(usize, usize)| {
            let v = &l.uniforms[u.0];
            let array = matches!(v.ty, Ty::Array(..));
            v.block.is_none()
                && if array {
                    v.name == bare && u.1 == n.unwrap_or(0) || v.name == name && u.1 == 0
                } else {
                    v.name == name
                }
        };
        l.locations.iter().position(find).map_or(-1, |i| i as i32)
    }

    /// Which target an output of the fragment shader goes to, or -1.
    pub fn output_location(&self, id: u32, name: &str) -> i32 {
        let l = self.linked(id);
        let o = l.and_then(|l| l.code[1].outputs.iter().find(|o| o.name == name));
        o.map_or(-1, |o| o.location.unwrap_or(0) as i32)
    }

    pub fn attribs(&self, id: u32) -> Vec<Attrib> {
        self.linked(id).map_or(Vec::new(), |l| l.attribs.clone())
    }
    pub fn uniforms(&self, id: u32) -> Vec<Uni> {
        self.linked(id).map_or(Vec::new(), |l| l.uniforms.clone())
    }
    /// Name, size, whether each shader has it, and its binding.
    pub fn blocks(&self, id: u32) -> Vec<(String, u32, [bool; 2], u32)> {
        let Some(l) = self.linked(id) else {
            return Vec::new();
        };
        let all = l.blocks.iter().zip(&l.bindings);
        all.map(|(b, at)| (b.0.clone(), b.1, b.2.map(|x| x.is_some()), *at))
            .collect()
    }

    /// Set a uniform from floats or whole numbers, by their bits. `kind` is
    /// 0 for floats, 1 for whole numbers.
    pub fn set_uniform(
        &mut self,
        location: i32,
        size: usize,
        whole: bool,
        matrix: Option<bool>,
        v: &[u32],
    ) {
        if location < 0 {
            return;
        }
        let Some(l) = self
            .programs
            .get_mut(&self.program)
            .and_then(|p| p.linked.as_mut())
        else {
            return self.fail(INVALID_OPERATION);
        };
        let Some(&(which, first)) = l.locations.get(location as usize) else {
            return self.fail(INVALID_OPERATION);
        };
        let u = l.uniforms[which].clone();
        let one = match &u.ty {
            Ty::Array(t, _) => (**t).clone(),
            t => t.clone(),
        };
        let base = match one {
            Ty::Sampler(_) => B::Int,
            _ => one.base().unwrap_or(B::Int),
        };
        let fits = one.size() == size
            && matches!(one, Ty::Mat(..)) == matrix.is_some()
            && match base {
                B::Bool => true,
                B::Float => !whole,
                _ => whole,
            };
        if !fits || size == 0 || !v.len().is_multiple_of(size) || v.is_empty() {
            let e = if fits {
                INVALID_VALUE
            } else {
                INVALID_OPERATION
            };
            return self.fail(e);
        }
        let count = (v.len() / size).min(u.count - first);
        for i in 0..count {
            for k in 0..size {
                let from = match (matrix, &one) {
                    // Given by rows.
                    (Some(true), Ty::Mat(_, r)) => {
                        let (r, c) = (*r as usize, size / *r as usize);
                        k % r * c + k / r
                    }
                    _ => k,
                };
                let mut x = v[i * size + from];
                if base == B::Bool {
                    let on = if whole {
                        x != 0
                    } else {
                        f32::from_bits(x) != 0.0
                    };
                    x = if on { !0 } else { 0 };
                }
                for (at, values) in u.at.iter().zip(&mut l.values) {
                    if let Some(at) = at {
                        let p = &mut values[*at as usize + (first + i) * size + k];
                        l.changed |= *p != x;
                        *p = x;
                    }
                }
            }
        }
    }

    /// A uniform's value, by its bits.
    pub fn uniform(&self, id: u32, location: i32) -> Vec<u32> {
        let get = || {
            let l = self.linked(id)?;
            let (which, n) = *l.locations.get(location as usize)?;
            let u = &l.uniforms[which];
            let size = u.ty.size()
                / if matches!(u.ty, Ty::Array(..)) {
                    u.count
                } else {
                    1
                };
            let stage = u.at.iter().position(Option::is_some)?;
            let at = u.at[stage]? as usize + n * size;
            Some(l.values[stage][at..at + size].to_vec())
        };
        get().unwrap_or_default()
    }

    // ------------------------------------------------------------- buffers

    fn buffer_at(&mut self, target: u32) -> Does<&mut Buffer> {
        let id = if target == 0x8893 {
            self.arrays.get(&self.array).map_or(0, |a| a.elements)
        } else {
            self.bound.get(&target).copied().unwrap_or(0)
        };
        self.buffers.get_mut(&id).ok_or(INVALID_OPERATION)
    }

    pub fn buffer_data(&mut self, target: u32, size: usize, data: Option<&[u8]>) {
        let r = (|| {
            let old = self.buffer_at(target)?.data.len();
            self.bytes = self.bytes.saturating_sub(old);
            self.room(data.map_or(size, <[u8]>::len))?;
            let b = self.buffer_at(target)?;
            b.index = target == 0x8893;
            b.stamp = stamp();
            b.data = data.map_or_else(|| vec![0; size], <[u8]>::to_vec);
            self.uniforms_changed();
            Ok(())
        })();
        self.done(r);
    }

    pub fn buffer_part(&mut self, target: u32, from: usize, data: &[u8]) {
        let r = (|| {
            let b = self.buffer_at(target)?;
            b.stamp = stamp();
            let to = b
                .data
                .get_mut(from..from + data.len())
                .ok_or(INVALID_VALUE)?;
            to.copy_from_slice(data);
            Ok(())
        })();
        self.done(r);
    }

    pub fn read_buffer(&mut self, target: u32, from: usize, n: usize) -> Vec<u8> {
        let r = self.buffer_at(target).and_then(|b| {
            let d = b.data.get(from..from + n).ok_or(INVALID_VALUE)?;
            Ok(d.to_vec())
        });
        r.unwrap_or_else(|e| {
            self.fail(e);
            Vec::new()
        })
    }

    fn uniforms_changed(&mut self) {
        // Blocks are read again at each drawing anyway.
    }

    // ------------------------------------------------------------- textures

    fn texture_at(&mut self, target: u32) -> Does<(&mut Texture, usize)> {
        let (dim, side) = target_of(target).ok_or(INVALID_ENUM)?;
        let id = self.units[self.unit][dim as usize];
        if id == 0 {
            return Err(INVALID_OPERATION);
        }
        let t = self.textures.get_mut(&id).ok_or(INVALID_OPERATION)?;
        Ok((t, side))
    }

    /// What only the card has of the texture bound there comes back.
    fn fetch_at(&mut self, target: u32) {
        if let Some((dim, _)) = target_of(target) {
            self.fetch(self.units[self.unit][dim as usize]);
        }
    }

    fn halve(&mut self, target: u32) -> Does {
        let (dim, _) = target_of(target).ok_or(INVALID_ENUM)?;
        let id = self.units[self.unit][dim as usize];
        if let Some(r) = self.halve_by_card(id) {
            return r;
        }
        self.fetch(id);
        let (t, _) = self.texture_at(target)?;
        if t.level(0, t.base).is_none() {
            return Err(INVALID_OPERATION);
        }
        t.halve();
        Ok(())
    }

    /// `texImage2D` and `texImage3D`: a new picture for a level. `shape` is
    /// format and type of `data`.
    pub fn tex_image(
        &mut self,
        target: u32,
        level: usize,
        internal: u32,
        size: [usize; 3],
        shape: (u32, u32),
        data: Option<&[u8]>,
        rows: Option<Rows>,
    ) {
        let r = (|| {
            let internal = sized(internal, shape.1);
            let [w, h, d] = size;
            if level > 14 || size.iter().any(|s| *s > LARGEST as usize) {
                return Err(INVALID_VALUE);
            }
            self.texture_at(target)?;
            let bytes = w * h * d * 4;
            self.room(bytes)?;
            let rows = rows.unwrap_or(self.rows);
            let new = match data {
                Some(data) => {
                    let pixel = pixel_size(shape.0, shape.1).ok_or(INVALID_ENUM)?;
                    if data.len() < rows.needs(w, h, d, pixel) {
                        return Err(INVALID_OPERATION);
                    }
                    unpack(internal, shape, data, size, &rows)
                }
                None => blank(internal, size),
            };
            let new = new.ok_or(INVALID_ENUM)?;
            let (t, side) = self.texture_at(target)?;
            if t.fixed {
                return Err(INVALID_OPERATION);
            }
            let old = t.level(side, level).map_or(0, |l| l.texels.len() * 4);
            t.put(side, level, new);
            self.bytes = self.bytes.saturating_sub(old);
            Ok(())
        })();
        self.done(r);
    }

    /// `texSubImage…`: a part of a level.
    pub fn tex_part(
        &mut self,
        target: u32,
        level: usize,
        at: [i32; 3],
        size: [usize; 3],
        shape: (u32, u32),
        data: &[u8],
        rows: Option<Rows>,
    ) {
        let rows = rows.unwrap_or(self.rows);
        self.fetch_at(target);
        let r = (|| {
            let (t, side) = self.texture_at(target)?;
            let l = t.level(side, level).ok_or(INVALID_OPERATION)?;
            let pixel = pixel_size(shape.0, shape.1).ok_or(INVALID_ENUM)?;
            if data.len() < rows.needs(size[0], size[1], size[2], pixel) {
                return Err(INVALID_OPERATION);
            }
            let new = unpack(l.format, shape, data, size, &rows).ok_or(INVALID_ENUM)?;
            t.paste(side, level, at, &new).ok_or(INVALID_VALUE)
        })();
        self.done(r);
    }

    pub fn tex_storage(&mut self, target: u32, levels: usize, internal: u32, size: [usize; 3]) {
        let r = (|| {
            let [mut w, mut h, mut d] = size;
            if levels == 0 || levels > 14 || size.iter().any(|s| *s == 0 || *s > LARGEST as usize) {
                return Err(INVALID_VALUE);
            }
            self.room(w * h * d * 6)?;
            let (t, _) = self.texture_at(target)?;
            if t.fixed {
                return Err(INVALID_OPERATION);
            }
            let sides = if t.dim == Dim::Cube { 6 } else { 1 };
            t.levels.clear();
            for n in 0..levels {
                for s in 0..sides {
                    let l = blank(internal, [w, h, d]).ok_or(INVALID_ENUM)?;
                    t.put(s, n, l);
                }
                (w, h) = ((w / 2).max(1), (h / 2).max(1));
                if t.dim == Dim::D3 {
                    d = (d / 2).max(1);
                }
            }
            t.fixed = true;
            Ok(())
        })();
        self.done(r);
    }

    fn tex_parameter(&mut self, target: u32, name: u32, v: f64) {
        let sampler = self.texture_at(target).map(|t| t.0);
        let r = match (sampler, name) {
            (Err(e), _) => Err(e),
            (Ok(t), 0x813c) => {
                t.base = v.max(0.0) as usize;
                Ok(())
            }
            (Ok(t), 0x813d) => {
                t.last = v.max(0.0) as usize;
                Ok(())
            }
            (Ok(t), _) => parameter(&mut t.how, name, v),
        };
        self.done(r);
    }

    /// A parameter as it was set, for `getTexParameter`.
    pub fn tex_parameter_of(&mut self, target: u32, name: u32) -> f64 {
        match self.texture_at(target) {
            Ok((t, _)) => match name {
                0x813c => t.base as f64,
                0x813d => t.last as f64,
                0x912f => t.fixed as u32 as f64,
                0x82df => t.levels.len() as f64,
                _ => parameter_of(&t.how, name),
            },
            Err(e) => {
                self.fail(e);
                0.0
            }
        }
    }

    // --------------------------------------------------------- framebuffers

    /// Size, samples, and whether all is there. 0x8cd5 is well.
    pub(crate) fn status(&self, id: u32) -> (u32, usize, usize, usize) {
        if id == 0 {
            return (
                0x8cd5,
                self.screen.width,
                self.screen.height,
                self.screen.samples,
            );
        }
        let Some(f) = self.frames.get(&id) else {
            return (0x8cdd, 0, 0, 1);
        };
        let mut size = None;
        let mut parts = f
            .colors
            .iter()
            .chain([&f.depth, &f.stencil])
            .filter(|a| **a != Attached::None);
        let bad = parts.any(|a| {
            let now = match *a {
                Attached::Render(r) => self
                    .renders
                    .get(&r)
                    .map(|r| (r.level.width, r.level.height, r.samples)),
                Attached::Texture(t, level, side, _) => {
                    let l = self.textures.get(&t).and_then(|t| t.level(side, level));
                    l.map(|l| (l.width, l.height, 1))
                }
                Attached::None => None,
            };
            let Some(now) = now.filter(|n| n.0 > 0 && n.1 > 0) else {
                return true;
            };
            *size.get_or_insert(now) != now
        });
        match (bad, size) {
            (true, _) => (0x8cd6, 0, 0, 1),
            (_, None) => (0x8cd7, 0, 0, 1),
            (_, Some((w, h, n))) => (0x8cd5, w as usize, h as usize, n),
        }
    }

    /// Take a level or a layer of it out of its place.
    fn take(&mut self, a: Attached) -> Option<Level> {
        match a {
            Attached::None => None,
            Attached::Render(r) => {
                let l = &mut self.renders.get_mut(&r)?.level;
                let empty = l.texels.like(0);
                let texels = std::mem::replace(&mut l.texels, empty);
                Some(Level { texels, ..*l })
            }
            Attached::Texture(t, level, side, layer) => {
                let t = self.textures.get_mut(&t)?;
                let place = t.levels.get_mut(level)?.get_mut(side)?;
                if place.as_ref()?.depth <= 1 {
                    return place.take();
                }
                place.as_ref()?.layer(layer)
            }
        }
    }

    fn give_back(&mut self, a: Attached, l: Level) {
        match a {
            Attached::None => {}
            Attached::Render(r) => {
                if let Some(r) = self.renders.get_mut(&r) {
                    r.level.texels = l.texels;
                }
            }
            Attached::Texture(t, level, side, layer) => {
                let Some(t) = self.textures.get_mut(&t) else {
                    return;
                };
                if t.level(side, level).is_none() {
                    t.put(side, level, l);
                } else {
                    t.paste(side, level, [0, 0, layer as i32], &l);
                }
            }
        }
    }

    /// The target that drawing goes to, for as long as `f` runs.
    fn drawing<T>(&mut self, f: impl FnOnce(&mut Context, &mut Target) -> T) -> Does<T> {
        let (status, w, h, samples) = self.status(self.draw_frame);
        if status != 0x8cd5 {
            return Err(INVALID_FRAMEBUFFER);
        }
        let nothing = Target {
            width: 0,
            height: 0,
            samples: 1,
            colors: Vec::new(),
            depth: None,
            stencil: None,
        };
        let id = self.draw_frame;
        if id == 0 {
            if std::mem::take(&mut self.shown) {
                self.screen = screen(w as u32, h as u32, &self.wishes);
            }
            let mut t = std::mem::replace(&mut self.screen, nothing);
            let r = f(self, &mut t);
            self.screen = t;
            self.fresh = true;
            return Ok(r);
        }
        let frame = self.frames[&id].clone();
        let mut t = Target {
            width: w,
            height: h,
            samples,
            ..nothing
        };
        let mut levels = Vec::new();
        for (i, a) in frame.colors.iter().enumerate() {
            let on = frame.draws[i] == 0x8ce0 + i as u32;
            let level = if on { self.take(*a) } else { None };
            t.colors.push(level.map(|mut l| {
                let empty = l.texels.like(0);
                let texels = std::mem::replace(&mut l.texels, empty);
                let (_, srgb, has) = kept(l.format).unwrap_or((Kept::Byte, false, [true; 4]));
                levels.push((i, l));
                Surface { texels, srgb, has }
            }));
        }
        let depth = self.take(frame.depth);
        if let Some(Level {
            texels: Texels::Depth(d),
            ..
        }) = &depth
        {
            t.depth = Some(d.clone());
        }
        let stencil = match frame.stencil {
            Attached::Render(r) => self.renders.get_mut(&r),
            _ => None,
        };
        t.stencil = stencil.and_then(|r| r.stencil.take());
        let r = f(self, &mut t);
        for (i, mut l) in levels {
            if let Some(s) = t.colors[i].take() {
                l.texels = s.texels;
            }
            self.give_back(frame.colors[i], l);
        }
        if let (Some(mut l), Some(d)) = (depth, t.depth) {
            l.texels = Texels::Depth(d);
            self.give_back(frame.depth, l);
        }
        if let (Attached::Render(r), Some(s)) = (frame.stencil, t.stencil) {
            if let Some(r) = self.renders.get_mut(&r) {
                r.stencil = Some(s);
            }
        }
        Ok(r)
    }

    /// The colours that reading goes to, at least where it is asked for;
    /// and where the first one is.
    fn reading_at(&mut self, at: Option<[i32; 4]>) -> Does<(Level, [i32; 2])> {
        if self.status(self.read_frame).0 == 0x8cd5 {
            if let Some(Some(l)) = self.read_by_card(at) {
                return Ok(l);
            }
        }
        self.reading().map(|l| (l.0, [0; 2]))
    }

    /// The colours that reading goes to, one sample a pixel.
    fn reading(&mut self) -> Does<(Level, bool)> {
        let (status, w, h, n) = self.status(self.read_frame);
        if status != 0x8cd5 {
            return Err(INVALID_FRAMEBUFFER);
        }
        let (texels, format, srgb) = if self.read_frame == 0 {
            if std::mem::take(&mut self.shown) {
                self.screen = screen(w as u32, h as u32, &self.wishes);
            }
            match &self.screen.colors[0] {
                Some(s) => (
                    s.texels.clone(),
                    if self.wishes.alpha { 0x8058 } else { 0x8051 },
                    false,
                ),
                None => return Err(INVALID_OPERATION),
            }
        } else {
            let f = &self.frames[&self.read_frame];
            let at = f.reads.wrapping_sub(0x8ce0) as usize;
            let a = *f.colors.get(at).ok_or(INVALID_OPERATION)?;
            let l = self.look(a).ok_or(INVALID_OPERATION)?;
            (l.texels, l.format, l.srgb)
        };
        let l = Level {
            width: w as u32,
            height: h as u32,
            depth: 1,
            format,
            srgb,
            texels: resolved(texels, n),
            mark: Default::default(),
        };
        Ok((l, n > 1))
    }

    fn look(&self, a: Attached) -> Option<Level> {
        match a {
            Attached::None => None,
            Attached::Render(r) => self.renders.get(&r).map(|r| r.level.clone()),
            Attached::Texture(t, level, side, layer) => {
                let l = self.textures.get(&t)?.level(side, level)?;
                if l.depth <= 1 {
                    Some(l.clone())
                } else {
                    l.layer(layer)
                }
            }
        }
    }

    pub fn read_pixels(&mut self, [x, y, w, h]: [i32; 4], shape: (u32, u32), out: &mut [u8]) {
        let r = (|| {
            let pixel = pixel_size(shape.0, shape.1).ok_or(INVALID_ENUM)?;
            if w < 0 || h < 0 {
                return Err(INVALID_VALUE);
            }
            let (l, [left, low]) = self.reading_at(Some([x, y, w, h]))?;
            let rows = self.pack;
            let need = rows.needs(w as usize, h as usize, 1, pixel);
            if out.len() < need {
                return Err(INVALID_OPERATION);
            }
            let row = if rows.length > 0 {
                rows.length
            } else {
                w as usize
            };
            let row = (row * pixel).div_ceil(rows.align) * rows.align;
            let first = rows.skip_rows * row + rows.skip_pixels * pixel;
            for j in 0..h {
                for i in 0..w {
                    let (px, py) = (x + i - left, y + j - low);
                    if px < 0 || py < 0 || px >= l.width as i32 || py >= l.height as i32 {
                        continue;
                    }
                    let c = l.bits(py as usize * l.width as usize + px as usize);
                    let at = first + j as usize * row + i as usize * pixel;
                    pack(shape.0, shape.1, c, &mut out[at..at + pixel]);
                }
            }
            Ok(())
        })();
        self.done(r);
    }

    /// Into the buffer that is bound for it.
    pub fn read_to_buffer(&mut self, at: [i32; 4], shape: (u32, u32), from: usize) {
        let taken = self.buffer_at(0x88eb).map(|b| std::mem::take(&mut b.data));
        let Ok(mut data) = taken else {
            return self.fail(INVALID_OPERATION);
        };
        match data.get_mut(from..) {
            Some(out) => self.read_pixels(at, shape, out),
            None => self.fail(INVALID_VALUE),
        }
        if let Ok(b) = self.buffer_at(0x88eb) {
            b.data = data;
            b.stamp = stamp();
        }
    }

    /// `copyTexImage2D` (with a format) and `copyTexSubImage…`.
    fn copy_tex(
        &mut self,
        target: u32,
        level: usize,
        internal: Option<u32>,
        to: [i32; 3],
        [x, y, w, h]: [i32; 4],
    ) -> Does {
        if internal.is_none() {
            let (dim, side) = target_of(target).ok_or(INVALID_ENUM)?;
            let id = self.units[self.unit][dim as usize];
            if self
                .textures
                .get(&id)
                .is_some_and(|t| t.level(side, level).is_some())
            {
                if let Some(r) = self.copy_by_card(id, (level, side), to, [x, y, w, h]) {
                    return r;
                }
            }
        }
        let (from, _) = self.reading_at(None)?;
        let format = match internal {
            Some(i) => sized(i, BYTE),
            None => {
                let (t, side) = self.texture_at(target)?;
                t.level(side, level).ok_or(INVALID_OPERATION)?.format
            }
        };
        if w < 0 || h < 0 {
            return Err(INVALID_VALUE);
        }
        let mut new = blank(format, [w as usize, h as usize, 1]).ok_or(INVALID_ENUM)?;
        for j in 0..h {
            for i in 0..w {
                let (px, py) = (x + i, y + j);
                if px >= 0 && py >= 0 && px < from.width as i32 && py < from.height as i32 {
                    let c = from.bits(py as usize * from.width as usize + px as usize);
                    new.set_bits((j * w + i) as usize, c);
                }
            }
        }
        self.fetch_at(target);
        let (t, side) = self.texture_at(target)?;
        match internal {
            Some(_) => t.put(side, level, new),
            None => return t.paste(side, level, to, &new).ok_or(INVALID_VALUE),
        }
        Ok(())
    }

    fn clear(&mut self, what: u32) -> Does {
        let color = (what & 0x4000 != 0).then_some(self.clear_color.map(f32::to_bits));
        let depth = (what & 0x100 != 0).then_some(self.clear_depth);
        let stencil = (what & 0x400 != 0).then_some(self.clear_stencil);
        self.wipe(None, color, depth, stencil)
    }

    /// `clear` and `clearBuffer…`: one target or all of them.
    pub fn wipe(
        &mut self,
        only: Option<usize>,
        color: Option<[u32; 4]>,
        depth: Option<f32>,
        stencil: Option<u8>,
    ) -> Does {
        if let Some(r) = self.wipe_by_card(only, color, depth, stencil) {
            return r;
        }
        let scissor = self.is_on(0xc11).then_some(self.scissor);
        let (mask, depth_mask) = (self.mask, self.depth_mask);
        let write = self.faces[0].write;
        self.drawing(|_, t| {
            let (w, h, n) = (t.width as i32, t.height as i32, t.samples);
            let [x, y, sw, sh] = scissor.unwrap_or([0, 0, w, h]);
            let (x0, x1) = (x.clamp(0, w), x.saturating_add(sw).clamp(0, w));
            let (y0, y1) = (y.clamp(0, h), y.saturating_add(sh).clamp(0, h));
            if x0 >= x1 || y0 >= y1 {
                return;
            }
            let rows = move |y: i32| (y * w + x0) as usize * n..(y * w + x1) as usize * n;
            if let Some(c) = color {
                for (i, s) in t.colors.iter_mut().enumerate() {
                    let Some(s) = s.as_mut().filter(|_| only.is_none_or(|o| o == i)) else {
                        continue;
                    };
                    s.wipe(c, mask, (y0..y1).map(rows));
                }
            }
            if let (Some(v), Some(d)) = (depth.filter(|_| depth_mask), &mut t.depth) {
                (y0..y1).for_each(|y| d[rows(y)].fill(v.clamp(0.0, 1.0)));
            }
            if let (Some(v), Some(d)) = (stencil, &mut t.stencil) {
                for y in y0..y1 {
                    d[rows(y)]
                        .iter_mut()
                        .for_each(|s| *s = *s & !write | v & write);
                }
            }
        })
    }

    fn blit(&mut self, from: [i32; 4], to: [i32; 4], what: u32, smooth: bool) -> Does {
        if let Some(r) = self.blit_by_card(from, to, what, smooth) {
            return r;
        }
        let place = |p: [i32; 4]| {
            let (x, y) = (
                [p[0].min(p[2]), p[0].max(p[2])],
                [p[1].min(p[3]), p[1].max(p[3])],
            );
            (x, y, p[2] < p[0], p[3] < p[1])
        };
        let ((sx, sy, fx, fy), (dx, dy, gx, gy)) = (place(from), place(to));
        let scissor = self.is_on(0xc11).then_some(self.scissor);
        // For each pixel there, where it comes from.
        let find = move |x: i32, y: i32| -> Option<[f32; 2]> {
            if let Some([a, b, w, h]) = scissor {
                if x < a || y < b || x >= a + w || y >= b + h {
                    return None;
                }
            }
            let mut u = (x - dx[0]) as f32 + 0.5;
            let mut v = (y - dy[0]) as f32 + 0.5;
            let (dw, dh) = ((dx[1] - dx[0]) as f32, (dy[1] - dy[0]) as f32);
            if fx != gx {
                u = dw - u;
            }
            if fy != gy {
                v = dh - v;
            }
            Some([
                sx[0] as f32 + u * (sx[1] - sx[0]) as f32 / dw,
                sy[0] as f32 + v * (sy[1] - sy[0]) as f32 / dh,
            ])
        };
        if what & 0x4000 != 0 {
            let (mut l, _) = self.reading()?;
            let (w, h) = (l.width as i32, l.height as i32);
            if let (true, Texels::Byte(v)) = (l.srgb, &l.texels) {
                // As light, not as it is kept.
                l.texels = Texels::Float((0..v.len()).map(|i| l.color(i)).collect());
            }
            self.drawing(|_, t| {
                for s in t.colors.iter_mut().flatten() {
                    for y in dy[0].max(0)..dy[1].min(t.height as i32) {
                        for x in dx[0].max(0)..dx[1].min(t.width as i32) {
                            let Some([u, v]) = find(x, y) else { continue };
                            if u < 0.0 || v < 0.0 || u >= w as f32 || v >= h as f32 {
                                continue;
                            }
                            let c = if smooth {
                                l.between(u - 0.5, v - 0.5)
                            } else {
                                l.bits(v as usize * w as usize + u as usize)
                            };
                            let c = if s.srgb && matches!(s.texels, Texels::Byte(_)) {
                                crate::format::srgb(c.map(f32::from_bits)).map(f32::to_bits)
                            } else {
                                c
                            };
                            let at = (y as usize * t.width + x as usize) * t.samples;
                            (at..at + t.samples).for_each(|i| s.set_bits(i, c));
                        }
                    }
                }
            })?;
        }
        if what & 0x100 != 0 && self.read_frame != self.draw_frame {
            let from = if self.read_frame == 0 {
                self.screen
                    .depth
                    .clone()
                    .map(|d| (d, self.screen.width, self.screen.samples))
            } else {
                let f = self.frames[&self.read_frame].depth;
                let n = self.status(self.read_frame).3;
                self.look(f).and_then(|l| match l.texels {
                    Texels::Depth(d) => Some((d, l.width as usize, n)),
                    _ => None,
                })
            };
            let Some((d, w, n)) = from else { return Ok(()) };
            self.drawing(|_, t| {
                let Some(out) = &mut t.depth else { return };
                for y in dy[0].max(0)..dy[1].min(t.height as i32) {
                    for x in dx[0].max(0)..dx[1].min(t.width as i32) {
                        let Some([u, v]) = find(x, y) else { continue };
                        let v = d
                            .get((v.max(0.0) as usize * w + u.max(0.0) as usize) * n)
                            .copied();
                        let at = (y as usize * t.width + x as usize) * t.samples;
                        (at..at + t.samples).for_each(|i| out[i] = v.unwrap_or(1.0));
                    }
                }
            })?;
        }
        Ok(())
    }

    fn storage(&mut self, format: u32, samples: usize, w: usize, h: usize) -> Does {
        let r = self.render;
        if w > LARGEST as usize || h > LARGEST as usize {
            return Err(INVALID_VALUE);
        }
        let n = if samples > 1 { 4 } else { 1 };
        self.room(w * h * n * 4)?;
        let stencil = matches!(format, 0x8d48 | DEPTH_STENCIL | 0x88f0 | 0x8cad);
        let kept = if format == 0x8d48 { 0x81a5 } else { format };
        let mut level = blank(kept, [w, h, n]).ok_or(INVALID_ENUM)?;
        level.depth = 1;
        level.format = kept;
        level.mark = Mark::new();
        let new = Render {
            level,
            samples: n,
            stencil: stencil.then(|| vec![0; w * h * n]),
        };
        if r == 0 {
            return Err(INVALID_OPERATION);
        }
        self.renders.insert(r, new);
        Ok(())
    }

    // -------------------------------------------------------------- drawing

    pub(crate) fn state(&self) -> State {
        let on = |w| self.is_on(w);
        State {
            viewport: self.viewport,
            range: self.range,
            scissor: on(0xc11).then_some(self.scissor),
            cull: if on(0xb44) {
                [self.cull != 0x405, self.cull != 0x404]
            } else {
                [false; 2]
            },
            ccw: self.front == 0x901,
            depth: on(0xb71).then_some((self.depth_func, self.depth_mask)),
            stencil: on(0xb90).then_some(self.faces),
            blend: on(0xbe2).then_some(self.blend),
            mask: self.mask,
            offset: on(0x8037).then_some(self.offset),
            alpha_to_coverage: on(0x809e),
        }
    }

    /// `drawArrays`, `drawElements` and their kin. `elements` is the type of
    /// the numbers and where they begin.
    pub fn draw(
        &mut self,
        mode: u32,
        first: usize,
        count: usize,
        elements: Option<(u32, usize)>,
        instances: usize,
    ) {
        let r = self.try_draw(mode, first, count, elements, instances);
        self.done(r);
    }

    fn try_draw(
        &mut self,
        mode: u32,
        first: usize,
        count: usize,
        elements: Option<(u32, usize)>,
        instances: usize,
    ) -> Does {
        if mode > 6 {
            return Err(INVALID_ENUM);
        }
        if self.linked(self.program).is_none() {
            return Err(INVALID_OPERATION);
        }
        if self.status(self.draw_frame).0 != 0x8cd5 {
            return Err(INVALID_FRAMEBUFFER);
        }
        if self.tired {
            return Err(CONTEXT_LOST);
        }
        if count == 0 || instances == 0 {
            return Ok(());
        }
        let arrays = self.arrays.get(&self.array).cloned().unwrap_or_default();
        if self.card.is_some() {
            self.prepare()?;
            let program = self.program;
            let p = self.programs.get_mut(&program);
            if let Some(p) = p.and_then(|p| p.linked.take()) {
                let range = (first, count);
                let r = self.by_card(|gl, c| {
                    gl.draw_by_card(c, &p, &arrays, mode, range, elements, instances)
                });
                if let Some(x) = self.programs.get_mut(&program) {
                    x.linked = Some(p);
                }
                if let Some(r) = r {
                    return r;
                }
            }
        }
        // Not too many corners at once, where one shape has nothing to do
        // with the one before.
        let apart = matches!(mode, 0 | 1 | 4);
        let mut each = if apart { 6 << 16 } else { count };
        let data = match elements {
            None => None,
            Some((ty, from)) => {
                let b = self.buffers.get(&arrays.elements);
                let size = match ty {
                    BYTE => 1,
                    0x1403 => 2,
                    0x1405 => 4,
                    _ => return Err(INVALID_ENUM),
                };
                let all = &b.ok_or(INVALID_OPERATION)?.data;
                let end = count.checked_mul(size).and_then(|n| n.checked_add(from));
                let d = all.get(from..end.ok_or(INVALID_OPERATION)?);
                Some((d.ok_or(INVALID_OPERATION)?, size))
            }
        };
        // The highest number begins a new strip.
        let newer = self.wishes.newer;
        let cut = |size: usize| (newer && size < 4).then(|| (1u32 << (8 * size)) - 1);
        let read = |(d, size): (&[u8], usize)| -> Vec<u32> {
            let one = |p: &[u8]| p.iter().rev().fold(0u32, |a, b| a << 8 | *b as u32);
            let cut = cut(size);
            let all = d.chunks_exact(size).map(one);
            all.map(|i| if Some(i) == cut { u32::MAX } else { i })
                .collect()
        };
        if let Some((d, size)) = data.filter(|_| newer && apart) {
            if d.chunks_exact(size).any(|c| c.iter().all(|b| *b == 255)) {
                each = count;
            }
        }
        if count.min(each) > MOST_CORNERS || first + count > u32::MAX as usize {
            return Err(OUT_OF_MEMORY);
        }
        // Its own copy, as the rest changes the context.
        let data = data.map(|(d, size)| (d.to_vec(), size));
        self.prepare()?;
        let program = self.program;
        let Some(mut p) = self
            .programs
            .get_mut(&program)
            .and_then(|p| p.linked.take())
        else {
            return Err(INVALID_OPERATION);
        };
        let mut left = Patience::new();
        let whole = count <= each;
        let mut r = Ok(());
        for k in 0..if whole { 1 } else { instances } {
            for from in (0..count).step_by(each) {
                let to = (from + each).min(count);
                let list: Vec<u32> = match &data {
                    None => ((first + from) as u32..(first + to) as u32).collect(),
                    Some((d, size)) => read((&d[from * size..to * size], *size)),
                };
                let which = if whole { 0..instances } else { k..k + 1 };
                r = r.and_then(|_| self.draw_with(&mut p, mode, &list, &arrays, which, &mut left));
            }
            if r.is_err() {
                break;
            }
        }
        if let Some(x) = self.programs.get_mut(&program) {
            x.linked = Some(p);
        }
        if left.over {
            self.tired = true;
            return Err(CONTEXT_LOST);
        }
        r
    }

    /// Put the uniforms in their columns, if any changed.
    fn prepare(&mut self) -> Does {
        let ranges = self.ranges.clone();
        let Some(p) = self
            .programs
            .get_mut(&self.program)
            .and_then(|p| p.linked.as_mut())
        else {
            return Err(INVALID_OPERATION);
        };
        for u in p.uniforms.iter().filter(|u| u.block.is_some()) {
            let Some((which, from, step, lines, rows)) = u.block else {
                continue;
            };
            let (id, start, len) = ranges[p.bindings[which] as usize % ranges.len()];
            let Some(b) = self.buffers.get(&id) else {
                return Err(INVALID_OPERATION);
            };
            let end = if len == 0 {
                b.data.len()
            } else {
                (start + len).min(b.data.len())
            };
            let data = b.data.get(start..end).unwrap_or(&[]);
            let one = match &u.ty {
                Ty::Array(t, _) => (**t).clone(),
                t => t.clone(),
            };
            let size = one.size();
            for i in 0..u.count {
                for k in 0..size {
                    let inside = match one {
                        Ty::Mat(_, r) => {
                            let (c, r) = (k / r as usize, k % r as usize);
                            let (line, at) = if rows { (r, c) } else { (c, r) };
                            line * lines as usize + at * 4
                        }
                        _ => k * 4,
                    };
                    let at = from as usize + i * step as usize + inside;
                    let mut v = data
                        .get(at..at + 4)
                        .map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
                    if one.base() == Some(B::Bool) && v != 0 {
                        v = !0;
                    }
                    for (at, values) in u.at.iter().zip(&mut p.values) {
                        if let Some(at) = at {
                            let x = &mut values[*at as usize + i * size + k];
                            p.changed |= *x != v;
                            *x = v;
                        }
                    }
                }
            }
        }
        if !p.changed && !p.ready[0].is_empty() {
            return Ok(());
        }
        for s in 0..2 {
            let code = &p.code[s];
            let r = &mut p.ready[s];
            r.resize(code.columns, [0; N]);
            for (c, v) in r.iter_mut().zip(&code.consts) {
                *c = [*v; N];
            }
            for (u, col) in &code.uniform_cols {
                if let Some(v) = p.values[s].get(*u as usize) {
                    r[*col as usize] = [*v; N];
                }
            }
            run(&code.before, code, r, &[], &mut Patience::new());
        }
        p.changed = false;
        Ok(())
    }

    fn draw_with(
        &mut self,
        p: &mut Linked,
        mode: u32,
        list: &[u32],
        arrays: &Arrays,
        instances: std::ops::Range<usize>,
        left: &mut Patience,
    ) -> Does {
        let state = self.state();
        // Each corner once, however often it is used.
        let used = || list.iter().copied().filter(|i| *i != u32::MAX);
        let (low, high) = used().fold((u32::MAX, 0), |(a, b), i| (a.min(i), b.max(i)));
        if low > high {
            return Ok(());
        }
        let span = (high - low) as usize + 1;
        let dense = span <= list.len() * 2 + 64;
        let (numbers, map): (Vec<u32>, HashMap<u32, u32>) = if dense {
            ((low..=high).collect(), HashMap::new())
        } else {
            let mut all: Vec<u32> = used().collect();
            all.sort_unstable();
            all.dedup();
            let map = all
                .iter()
                .enumerate()
                .map(|(i, v)| (*v, i as u32))
                .collect();
            (all, map)
        };
        let place = |i: u32| if dense { i - low } else { map[&i] };
        let shapes = shapes(mode, list, &place);
        if shapes.is_empty() {
            return Ok(());
        }
        // Pictures that both shaders read.
        let mut wanted = vec![false; UNITS * 4];
        for (s, code) in p.code.iter().enumerate() {
            for t in &code.tex {
                let unit = p.ready[s][t.sampler as usize][0] as usize;
                if unit < UNITS {
                    wanted[slot(unit, t.dim)] = true;
                }
            }
        }
        for instance in instances {
            if left.look() {
                return Ok(());
            }
            let corners = self.corners(p, arrays, &numbers, instance, &wanted, left)?;
            let r = self.drawing(|gl, target| {
                let textures = gl.pictures(&wanted);
                let job = Job {
                    state: &state,
                    code: &p.code[1],
                    ready: &p.ready[1],
                    textures: &textures,
                    inputs: &p.inputs,
                    left: *left,
                };
                let [_, _, vw, vh] = state.viewport;
                let wide = Wide {
                    size: [vw as f32, vh as f32],
                    line: gl.line,
                    point: p.inputs.point,
                };
                match &shapes {
                    Shapes::Triangles(all) => triangles(&job, &corners, all, true, target),
                    Shapes::Lines(all) => {
                        let (c, t) = wide.lines(&corners, all);
                        triangles(&job, &c, &t, false, target)
                    }
                    Shapes::Points(all) => {
                        let (c, t) = wide.points(&corners, all);
                        triangles(&job, &c, &t, false, target)
                    }
                }
            })?;
            self.any_drawn |= r;
        }
        Ok(())
    }

    fn pictures(&self, wanted: &[bool]) -> Vec<Option<Bound<'_>>> {
        let of = |(i, on): (usize, &bool)| {
            if !on {
                return None;
            }
            let (unit, dim) = (i / 4, i % 4);
            let id = self.units[unit][dim];
            let t = self.textures.get(&id).unwrap_or(&self.empty[dim]);
            let how = self.samplers.get(&self.unit_samplers[unit]).copied();
            t.bind(how.unwrap_or(t.how))
        };
        wanted.iter().enumerate().map(of).collect()
    }

    /// Run the vertex shader for all corners of an instance.
    fn corners(
        &self,
        p: &Linked,
        arrays: &Arrays,
        numbers: &[u32],
        instance: usize,
        wanted: &[bool],
        left: &Patience,
    ) -> Does<Corners> {
        let code = &p.code[0];
        let size_at = 4;
        // Position, size, then what goes on to the fragment shader.
        let stride = 5 + p.sent.len();
        let mut feeds = Vec::new();
        for a in &p.attribs {
            let columns = match &a.ty {
                Ty::Mat(c, r) => (*c as usize, *r as usize),
                t => (1, t.size()),
            };
            for i in 0..columns.0 {
                let at = a.location as usize + i;
                let cols = &a.cols[i * columns.1..(i + 1) * columns.1];
                let ptr = arrays.pointers.get(at).filter(|p| p.on);
                let constant = self.constants.get(at).copied().unwrap_or_default();
                let feed = match ptr {
                    None => None,
                    Some(ptr) => {
                        let b = self.buffers.get(&ptr.buffer).ok_or(INVALID_OPERATION)?;
                        let one = pixel_size(RED_ONE, ptr.ty).unwrap_or(4);
                        let whole = if matches!(ptr.ty, 0x8368 | 0x8d9f) {
                            4
                        } else {
                            one * ptr.size as usize
                        };
                        let step = if ptr.stride > 0 {
                            ptr.stride as usize
                        } else {
                            whole
                        };
                        let last = if ptr.divisor > 0 {
                            instance / ptr.divisor as usize
                        } else {
                            numbers.last().copied().unwrap_or(0) as usize
                        };
                        if ptr.from + last * step + whole > b.data.len() {
                            return Err(INVALID_OPERATION);
                        }
                        Some((*ptr, &b.data, step, one))
                    }
                };
                feeds.push((cols, feed, constant));
            }
        }
        let textures = self.pictures(wanted);
        let one = |chunk: &[u32], out: &mut Vec<f32>, r: &mut Vec<Column>, left: &mut Patience| {
            for (cols, feed, constant) in &feeds {
                for (k, col) in cols.iter().enumerate() {
                    let c = &mut r[*col as usize];
                    let Some((ptr, data, step, one)) = feed else {
                        *c = [constant[k]; N];
                        continue;
                    };
                    let get = |n: u32| {
                        if k >= ptr.size as usize {
                            return if k < 3 {
                                0
                            } else if ptr.whole {
                                1
                            } else {
                                1f32.to_bits()
                            };
                        }
                        part(ptr, &data[ptr.from + n as usize * step..], k, *one)
                    };
                    if ptr.divisor > 0 {
                        *c = [get((instance / ptr.divisor as usize) as u32); N];
                    } else {
                        for (c, n) in c.iter_mut().zip(chunk) {
                            *c = get(*n);
                        }
                    }
                }
            }
            if let Some(c) = code.vertex_id {
                r[c as usize] = std::array::from_fn(|i| chunk.get(i).copied().unwrap_or(0));
            }
            if let Some(c) = code.instance_id {
                r[c as usize] = [instance as u32; N];
            }
            run(&code.ops, code, r, &textures, left);
            for i in 0..chunk.len() {
                for c in &code.position {
                    out.push(f32::from_bits(r[*c as usize][i]));
                }
                let size = code.size.map_or(1.0, |c| f32::from_bits(r[c as usize][i]));
                out.push(size);
                for c in &p.sent {
                    out.push(f32::from_bits(r[*c as usize][i]));
                }
            }
        };
        debug_assert_eq!(size_at, 4);
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        let threads = cores.min(numbers.len() * code.ops.len().max(20) / 2_000_000 + 1);
        let mut data = Vec::with_capacity(numbers.len() * stride);
        if threads <= 1 {
            let (mut r, mut left) = (p.ready[0].clone(), *left);
            for chunk in numbers.chunks(N) {
                one(chunk, &mut data, &mut r, &mut left);
            }
        } else {
            let share = numbers.len().div_ceil(threads).div_ceil(N) * N;
            let one = &one;
            let parts: Vec<Vec<f32>> = std::thread::scope(|scope| {
                let all: Vec<_> = numbers
                    .chunks(share)
                    .map(|part| {
                        scope.spawn(move || {
                            let mut out = Vec::with_capacity(part.len() * stride);
                            let (mut r, mut left) = (p.ready[0].clone(), *left);
                            part.chunks(N)
                                .for_each(|c| one(c, &mut out, &mut r, &mut left));
                            out
                        })
                    })
                    .collect();
                all.into_iter()
                    .map(|t| t.join().unwrap_or_default())
                    .collect()
            });
            parts.into_iter().for_each(|p| data.extend(p));
        }
        Ok(Corners { stride, data })
    }
}

pub(crate) const RED_ONE: u32 = 0x1903;

/// One value of a corner's attribute.
#[inline(always)]
pub(crate) fn part(p: &Pointer, d: &[u8], k: usize, size: usize) -> u32 {
    if matches!(p.ty, 0x8368 | 0x8d9f) {
        let v = u32::from_le_bytes([d[0], d[1], d[2], d[3]]);
        let bits = if k == 3 { 2 } else { 10 };
        let v = v >> (10 * k) & ((1 << bits) - 1);
        let f = if p.ty == 0x8368 {
            let most = ((1 << bits) - 1) as f32;
            v as f32 / if p.normal { most } else { 1.0 }
        } else {
            let s = (v << (32 - bits)) as i32 >> (32 - bits);
            let most = ((1 << (bits - 1)) - 1) as f32;
            if p.normal {
                (s as f32 / most).max(-1.0)
            } else {
                s as f32
            }
        };
        return f.to_bits();
    }
    let d = &d[k * size..k * size + size];
    if p.ty == FLOAT {
        return u32::from_le_bytes([d[0], d[1], d[2], d[3]]);
    }
    let (v, most) = match p.ty {
        0x1400 => (d[0] as i8 as i32 as i64, 127.0),
        BYTE => (d[0] as i64, 255.0),
        0x1402 => (i16::from_le_bytes([d[0], d[1]]) as i64, 32767.0),
        0x1403 => (u16::from_le_bytes([d[0], d[1]]) as i64, 65535.0),
        0x1404 => (
            i32::from_le_bytes([d[0], d[1], d[2], d[3]]) as i64,
            2147483647.0,
        ),
        0x1405 => (
            u32::from_le_bytes([d[0], d[1], d[2], d[3]]) as i64,
            4294967295.0,
        ),
        _ => return from_half(u16::from_le_bytes([d[0], d[1]])).to_bits(),
    };
    if p.whole {
        v as u32
    } else if p.normal {
        (v as f32 / most).max(-1.0).to_bits()
    } else {
        (v as f32).to_bits()
    }
}

pub(crate) enum Shapes {
    Points(Vec<u32>),
    Lines(Vec<[u32; 2]>),
    Triangles(Vec<[u32; 3]>),
}

impl Shapes {
    fn is_empty(&self) -> bool {
        match self {
            Shapes::Points(v) => v.is_empty(),
            Shapes::Lines(v) => v.is_empty(),
            Shapes::Triangles(v) => v.is_empty(),
        }
    }
}

pub(crate) fn shapes(mode: u32, list: &[u32], place: &dyn Fn(u32) -> u32) -> Shapes {
    let runs = || {
        list.split(|i| *i == u32::MAX)
            .map(|r| r.iter().map(|i| place(*i)).collect::<Vec<_>>())
    };
    match mode {
        0 => Shapes::Points(runs().flatten().collect()),
        1 => Shapes::Lines(
            runs()
                .flat_map(|r| r.chunks_exact(2).map(|c| [c[0], c[1]]).collect::<Vec<_>>())
                .collect(),
        ),
        2 | 3 => {
            let mut all = Vec::new();
            for r in runs() {
                all.extend(r.windows(2).map(|c| [c[0], c[1]]));
                if mode == 2 && r.len() > 1 {
                    all.push([r[r.len() - 1], r[0]]);
                }
            }
            Shapes::Lines(all)
        }
        4 => Shapes::Triangles(
            runs()
                .flat_map(|r| {
                    r.chunks_exact(3)
                        .map(|c| [c[0], c[1], c[2]])
                        .collect::<Vec<_>>()
                })
                .collect(),
        ),
        5 => {
            let mut all = Vec::new();
            for r in runs() {
                for (i, c) in r.windows(3).enumerate() {
                    all.push(if i % 2 == 0 {
                        [c[0], c[1], c[2]]
                    } else {
                        [c[1], c[0], c[2]]
                    });
                }
            }
            Shapes::Triangles(all)
        }
        _ => {
            let mut all = Vec::new();
            for r in runs() {
                all.extend(r.windows(2).skip(1).map(|c| [r[0], c[0], c[1]]));
            }
            Shapes::Triangles(all)
        }
    }
}

/// Points and lines as squares and stripes.
struct Wide {
    size: [f32; 2],
    line: f32,
    point: Option<usize>,
}

impl Wide {
    fn corner(&self, from: &[f32], x: f32, y: f32, at: [f32; 2], out: &mut Vec<f32>) {
        let w = from[3];
        out.push(from[0] + x * w * 2.0 / self.size[0]);
        out.push(from[1] + y * w * 2.0 / self.size[1]);
        out.extend(&from[2..]);
        if self.point.is_some() {
            out.extend(at);
        }
    }

    fn all(&self, c: &Corners, data: Vec<f32>) -> (Corners, Vec<[u32; 3]>) {
        let stride = c.stride + if self.point.is_some() { 2 } else { 0 };
        let n = (data.len() / stride / 4) as u32;
        let list = (0..n).flat_map(|i| {
            [
                [i * 4, i * 4 + 1, i * 4 + 2],
                [i * 4 + 2, i * 4 + 1, i * 4 + 3],
            ]
        });
        let list = list.collect();
        (Corners { stride, data }, list)
    }

    fn points(&self, c: &Corners, all: &[u32]) -> (Corners, Vec<[u32; 3]>) {
        let mut out = Vec::new();
        for i in all {
            let v = &c.data[*i as usize * c.stride..][..c.stride];
            let w = v[3];
            // As a whole, by its middle.
            if w <= 0.0 || v[0].abs() > w || v[1].abs() > w || v[2].abs() > w {
                continue;
            }
            let h = v[4].clamp(1.0, 1024.0) / 2.0;
            for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                self.corner(
                    v,
                    x * h,
                    y * h,
                    [(x + 1.0) / 2.0, (1.0 - y) / 2.0],
                    &mut out,
                );
            }
        }
        self.all(c, out)
    }

    fn lines(&self, c: &Corners, all: &[[u32; 2]]) -> (Corners, Vec<[u32; 3]>) {
        let mut out = Vec::new();
        for l in all {
            let [a, b] = l.map(|i| c.data[i as usize * c.stride..][..c.stride].to_vec());
            // The part in front of the eye.
            let near = |v: &[f32]| v[2] + v[3];
            let (da, db) = (near(&a), near(&b));
            if da <= 0.0 && db <= 0.0 {
                continue;
            }
            let cut = |a: &[f32], b: &[f32], t: f32| {
                a.iter()
                    .zip(b)
                    .map(|(a, b)| a + (b - a) * t)
                    .collect::<Vec<f32>>()
            };
            let (a, b) = if da < 0.0 {
                (cut(&a, &b, da / (da - db) + 1e-5), b)
            } else if db < 0.0 {
                let e = cut(&a, &b, da / (da - db) - 1e-5);
                (a, e)
            } else {
                (a, b)
            };
            if a[3] <= 0.0 || b[3] <= 0.0 {
                continue;
            }
            let at = |v: &[f32]| [v[0] / v[3] * self.size[0], v[1] / v[3] * self.size[1]];
            let (p, q) = (at(&a), at(&b));
            let h = self.line.max(1.0) / 2.0;
            // Wide across the direction it goes in most.
            let (x, y) = if (p[0] - q[0]).abs() >= (p[1] - q[1]).abs() {
                (0.0, h)
            } else {
                (h, 0.0)
            };
            for (v, s) in [(&a, -1.0), (&b, -1.0), (&a, 1.0), (&b, 1.0)] {
                self.corner(v, x * s, y * s, [0.0; 2], &mut out);
            }
        }
        self.all(c, out)
    }
}

fn link(code: [Arc<Code>; 2], asked: &HashMap<String, u32>) -> Result<Linked, String> {
    if code[0].version != code[1].version {
        return Err("the shaders are of different versions of the language".into());
    }
    // Attributes: where they ask to be, then where there is room.
    let mut taken = [false; ATTRIBS];
    let wide = |t: &Ty| {
        if let Ty::Mat(c, _) = t {
            *c as usize
        } else {
            1
        }
    };
    let mut attribs = Vec::new();
    let place = |i: &Port| i.location.or_else(|| asked.get(&i.name).copied());
    for i in code[0].inputs.iter() {
        if let Some(l) = place(i) {
            for k in 0..wide(&i.ty) {
                match taken.get_mut(l as usize + k) {
                    Some(t) => *t = true,
                    None => return Err(format!("the attribute '{}' has no such place", i.name)),
                }
            }
        }
    }
    for i in code[0].inputs.iter() {
        let n = wide(&i.ty);
        let location = match place(i) {
            Some(l) => l,
            None => {
                let free = (0..=ATTRIBS - n).find(|l| !taken[*l..*l + n].iter().any(|t| *t));
                let Some(l) = free else {
                    return Err("too many attributes".into());
                };
                taken[l..l + n].fill(true);
                l as u32
            }
        };
        attribs.push(Attrib {
            name: i.name.clone(),
            ty: i.ty.clone(),
            location,
            cols: i.cols.clone(),
        });
    }
    // What goes from one shader to the other.
    let (mut sent, mut cols) = (Vec::new(), vec![(Col::MAX, false)]);
    for i in &code[1].inputs {
        let Some(o) = code[0].outputs.iter().find(|o| o.name == i.name) else {
            return Err(format!(
                "FRAGMENT varying {} does not match any VERTEX varying",
                i.name
            ));
        };
        if o.ty != i.ty {
            return Err(format!(
                "Types of varying '{}' differ between VERTEX and FRAGMENT shaders",
                i.name
            ));
        }
        sent.extend(&o.cols);
        cols.extend(i.cols.iter().map(|c| (*c, i.flat || o.flat)));
    }
    let point = (!code[1].point.is_empty()).then_some(cols.len());
    // Uniforms and blocks of both.
    let mut uniforms: Vec<Uni> = Vec::new();
    let mut blocks: Vec<(String, u32, [Option<usize>; 2])> = Vec::new();
    for (s, c) in code.iter().enumerate() {
        let mut own = Vec::new();
        for (i, b) in c.blocks.iter().enumerate() {
            let at = blocks
                .iter()
                .position(|x| x.0 == b.name)
                .unwrap_or_else(|| {
                    blocks.push((b.name.clone(), b.size, [None; 2]));
                    blocks.len() - 1
                });
            blocks[at].2[s] = Some(i);
            own.push(at);
        }
        let used: std::collections::HashSet<u32> = c.uniform_cols.iter().map(|u| u.0).collect();
        // Of a structure all is there if any of it is needed.
        let root = |n: &str| n.split(['.', '[']).next().unwrap_or_default().to_string();
        let any =
            |u: &crate::ir::Uniform| (u.at..u.at + u.ty.size() as u32).any(|i| used.contains(&i));
        let roots: std::collections::HashSet<String> = c
            .uniforms
            .iter()
            .filter(|u| any(u))
            .map(|u| root(&u.name))
            .collect();
        for u in &c.uniforms {
            let seen = roots.contains(&root(&u.name));
            let block = u.block.map(|(b, a, c, d, e)| (own[b], a, c, d, e));
            // What no pixel depends on isn't there.
            if !seen && block.is_none() {
                continue;
            }
            let old = uniforms
                .iter_mut()
                .find(|x| x.name == u.name && x.block.map(|b| b.0) == block.map(|b| b.0));
            if let Some(x) = old {
                if x.ty != u.ty {
                    return Err(format!(
                        "Types of uniform '{}' differ between VERTEX and FRAGMENT shaders",
                        u.name
                    ));
                }
                x.at[s] = Some(u.at);
                continue;
            }
            let count = if let Ty::Array(_, n) = &u.ty { *n } else { 1 };
            let mut at = [None; 2];
            at[s] = Some(u.at);
            uniforms.push(Uni {
                name: u.name.clone(),
                ty: u.ty.clone(),
                count,
                at,
                block,
            });
        }
    }
    let mut locations = Vec::new();
    for (i, u) in uniforms.iter().enumerate().filter(|u| u.1.block.is_none()) {
        locations.extend((0..u.count).map(|k| (i, k)));
    }
    let values = [0, 1].map(|s: usize| vec![0; code[s].uniform_size]);
    Ok(Linked {
        attribs,
        uniforms,
        locations,
        values,
        ready: [Vec::new(), Vec::new()],
        changed: true,
        bindings: vec![0; blocks.len()],
        blocks,
        inputs: Inputs { cols, point },
        sent,
        code,
        numbers: [stamp(), stamp()],
    })
}

fn target_of(t: u32) -> Option<(Dim, usize)> {
    Some(match t {
        0xde1 => (Dim::D2, 0),
        0x8513 => (Dim::Cube, 0),
        0x8515..=0x851a => (Dim::Cube, (t - 0x8515) as usize),
        0x806f => (Dim::D3, 0),
        0x8c1a => (Dim::Array, 0),
        _ => return None,
    })
}

/// A format without a size, by the type that comes with it.
fn sized(internal: u32, ty: u32) -> u32 {
    let float = matches!(ty, FLOAT | HALF | HALF_OES);
    match internal {
        RGBA if float => 0x8814,
        RGB if float => 0x8815,
        LUMINANCE if float => 0x8815,
        LUMINANCE_ALPHA | ALPHA if float => 0x8814,
        i => i,
    }
}

fn parameter(h: &mut How, name: u32, v: f64) -> Does {
    let wrap = |v: u32| match v {
        0x2901 => Ok(Wrap::Repeat),
        0x812f => Ok(Wrap::Clamp),
        0x8370 => Ok(Wrap::Mirror),
        _ => Err(INVALID_ENUM),
    };
    let i = v as u32;
    match name {
        0x2800 => h.smooth_large = i == 0x2601,
        0x2801 => {
            h.smooth_small = matches!(i, 0x2601 | 0x2701 | 0x2703);
            h.mip = match i {
                0x2600 | 0x2601 => None,
                0x2700 | 0x2701 => Some(false),
                0x2702 | 0x2703 => Some(true),
                _ => return Err(INVALID_ENUM),
            };
        }
        0x2802 => h.wrap[0] = wrap(i)?,
        0x2803 => h.wrap[1] = wrap(i)?,
        0x8072 => h.wrap[2] = wrap(i)?,
        0x813a => h.least = v as f32,
        0x813b => h.most = v as f32,
        0x884c => h.compare = (i != 0).then_some(h.compare.unwrap_or(0x203)),
        0x884d => {
            // Remembered for when it is turned on.
            if h.compare.is_some() {
                h.compare = Some(i);
            }
        }
        // How slanted pictures are smoothed.
        0x84fe => {}
        _ => return Err(INVALID_ENUM),
    }
    Ok(())
}

fn parameter_of(h: &How, name: u32) -> f64 {
    let wrap = |w: Wrap| match w {
        Wrap::Repeat => 0x2901,
        Wrap::Clamp => 0x812f,
        Wrap::Mirror => 0x8370,
    };
    (match name {
        0x2800 => 0x2600 + h.smooth_large as u32,
        0x2801 => match h.mip {
            None => 0x2600 + h.smooth_small as u32,
            Some(m) => 0x2700 + h.smooth_small as u32 + 2 * m as u32,
        },
        0x2802 => wrap(h.wrap[0]),
        0x2803 => wrap(h.wrap[1]),
        0x8072 => wrap(h.wrap[2]),
        0x813a => return h.least as f64,
        0x813b => return h.most as f64,
        0x884c => h.compare.map_or(0, |_| 0x884e),
        0x884d => h.compare.unwrap_or(0x203),
        _ => 1,
    }) as f64
}

/// One sample for each pixel, from `n`.
fn resolved(t: Texels, n: usize) -> Texels {
    if n <= 1 {
        return t;
    }
    let by = 1.0 / n as f32;
    match t {
        Texels::Byte(v) => Texels::Byte(
            v.chunks_exact(n)
                .map(|p| {
                    std::array::from_fn(|k| {
                        ((p.iter().map(|c| c[k] as usize).sum::<usize>() + n / 2) / n) as u8
                    })
                })
                .collect(),
        ),
        Texels::Float(v) => Texels::Float(
            v.chunks_exact(n)
                .map(|p| std::array::from_fn(|k| p.iter().map(|c| c[k]).sum::<f32>() * by))
                .collect(),
        ),
        Texels::Int(v) => Texels::Int(v.chunks_exact(n).map(|p| p[0]).collect()),
        Texels::Depth(v) => Texels::Depth(v.chunks_exact(n).map(|p| p[0]).collect()),
    }
}

type Call = fn(&mut Context, &[f64]) -> f64;

/// Calls that take only numbers and give at most one; those that make
/// something give its number.
#[rustfmt::skip]
pub const CALLS: &[(&str, Call)] = &[
    ("activeTexture", |c, n| { let u = n[0] as usize; if (0x84c0..0x84c0 + UNITS).contains(&u) { c.unit = u - 0x84c0 } else { c.fail(INVALID_ENUM) } 0.0 }),
    ("attachShader", |c, n| { let v = c.shaders.get(&(n[1] as u32)).map(|s| s.vertex); if let (Some(p), Some(v)) = (c.programs.get_mut(&(n[0] as u32)), v) { p.shaders[!v as usize] = n[1] as u32 } else { c.fail(INVALID_VALUE) } 0.0 }),
    ("detachShader", |c, n| { if let Some(p) = c.programs.get_mut(&(n[0] as u32)) { p.shaders.iter_mut().filter(|s| **s == n[1] as u32).for_each(|s| *s = 0) } 0.0 }),
    ("bindBuffer", |c, n| { let (t, b) = (n[0] as u32, n[1] as u32); if b != 0 && !c.buffers.contains_key(&b) { c.fail(INVALID_OPERATION); return 0.0; }
        if t == 0x8893 { if let Some(a) = c.arrays.get_mut(&c.array) { a.elements = b } } else { c.bound.insert(t, b); } 0.0 }),
    ("bindBufferRange", |c, n| { let (t, i, b) = (n[0] as u32, n[1] as usize, n[2] as u32); c.bound.insert(t, b); if t == 0x8a11 { if let Some(r) = c.ranges.get_mut(i) { *r = (b, n[3] as usize, n[4] as usize) } else { c.fail(INVALID_VALUE) } } 0.0 }),
    ("copyBufferSubData", |c, n| { let d = c.read_buffer(n[0] as u32, n[2] as usize, n[4] as usize); c.buffer_part(n[1] as u32, n[3] as usize, &d); 0.0 }),
    ("bindTexture", |c, n| { let Some((d, _)) = target_of(n[0] as u32) else { c.fail(INVALID_ENUM); return 0.0 }; let id = n[1] as u32; if id != 0 { let t = c.textures.entry(id).or_insert_with(|| Texture::new(d)); if t.dim != d { if t.levels.is_empty() { *t = Texture::new(d) } else { c.fail(INVALID_OPERATION); return 0.0 } } } let u = c.unit; c.units[u][d as usize] = id; 0.0 }),
    ("bindSampler", |c, n| { if let Some(u) = c.unit_samplers.get_mut(n[0] as usize) { *u = n[1] as u32 } else { c.fail(INVALID_VALUE) } 0.0 }),
    ("bindFramebuffer", |c, n| { let (t, f) = (n[0] as u32, n[1] as u32); if t != 0x8ca8 { c.draw_frame = f; }
        if t != 0x8ca9 { c.read_frame = f } 0.0 }),
    ("bindRenderbuffer", |c, n| { c.render = n[1] as u32; 0.0 }),
    ("bindVertexArray", |c, n| { c.array = n[0] as u32; 0.0 }),
    ("createBuffer", |c, _| { let i = c.id(); c.buffers.insert(i, Buffer::default()); i as f64 }),
    ("createTexture", |c, _| { let i = c.id(); c.textures.insert(i, Texture::new(Dim::D2)); i as f64 }),
    ("createSampler", |c, _| { let i = c.id(); c.samplers.insert(i, How::default()); i as f64 }),
    ("createFramebuffer", |c, _| { let i = c.id(); c.frames.insert(i, Frame::default()); i as f64 }),
    ("createRenderbuffer", |c, _| c.id() as f64),
    ("createVertexArray", |c, _| { let i = c.id(); c.arrays.insert(i, Arrays::default()); i as f64 }),
    ("createProgram", |c, _| { let i = c.id(); c.programs.insert(i, Program::default()); i as f64 }),
    ("createShader", |c, n| { let vertex = n[0] == 35633.0; if !vertex && n[0] != 35632.0 { c.fail(INVALID_ENUM); return 0.0; } let i = c.id(); c.shaders.insert(i, Shader { vertex, ..Default::default() }); i as f64 }),
    ("deleteBuffer", |c, n| { let i = n[0] as u32; if let Some(b) = c.buffers.remove(&i) { c.bytes = c.bytes.saturating_sub(b.data.len()) } c.bound.values_mut().filter(|b| **b == i).for_each(|b| *b = 0); 0.0 }),
    ("deleteTexture", |c, n| { let i = n[0] as u32; c.dropped_texture(i); if let Some(t) = c.textures.remove(&i) { let n: usize = t.levels.iter().flatten().flatten().map(|l| l.texels.len() * 4).sum(); c.bytes = c.bytes.saturating_sub(n) } c.units.iter_mut().flatten().filter(|t| **t == i).for_each(|t| *t = 0); 0.0 }),
    ("deleteSampler", |c, n| { let i = n[0] as u32; c.samplers.remove(&i); c.unit_samplers.iter_mut().filter(|t| **t == i).for_each(|t| *t = 0); 0.0 }),
    ("deleteFramebuffer", |c, n| { let i = n[0] as u32; c.frames.remove(&i); if c.draw_frame == i { c.draw_frame = 0; }
        if c.read_frame == i { c.read_frame = 0 } 0.0 }),
    ("deleteRenderbuffer", |c, n| { let i = n[0] as u32; c.dropped_render(i); if let Some(r) = c.renders.remove(&i) { c.bytes = c.bytes.saturating_sub(r.level.texels.len() * 4) }
        if c.render == i { c.render = 0 } 0.0 }),
    ("deleteVertexArray", |c, n| { let i = n[0] as u32; if i != 0 { c.arrays.remove(&i); }
        if c.array == i { c.array = 0 } 0.0 }),
    ("deleteProgram", |c, n| { let i = n[0] as u32; if c.program != i { c.programs.remove(&i); } 0.0 }),
    ("deleteShader", |_, _| 0.0),
    ("useProgram", |c, n| { let i = n[0] as u32; if i != 0 && c.linked(i).is_none() { c.fail(INVALID_OPERATION) } else { c.program = i } 0.0 }),
    ("compileShader", |c, n| { c.compile(n[0] as u32); 0.0 }),
    ("linkProgram", |c, n| { c.link(n[0] as u32); 0.0 }),
    ("shaderGood", |c, n| c.shaders.get(&(n[0] as u32)).is_some_and(|s| s.code.is_some()) as u32 as f64),
    ("programGood", |c, n| c.linked(n[0] as u32).is_some() as u32 as f64),
    ("uniformBlockBinding", |c, n| { if let Some(l) = c.programs.get_mut(&(n[0] as u32)).and_then(|p| p.linked.as_mut()) { if let Some(b) = l.bindings.get_mut(n[1] as usize) { *b = n[2] as u32 } } 0.0 }),
    ("uniform1f", |c, n| { c.set_uniform(n[0] as i32, 1, false, None, &[(n[1] as f32).to_bits()]); 0.0 }),
    ("uniform2f", |c, n| { c.set_uniform(n[0] as i32, 2, false, None, &[1, 2].map(|i| (n[i] as f32).to_bits())); 0.0 }),
    ("uniform3f", |c, n| { c.set_uniform(n[0] as i32, 3, false, None, &[1, 2, 3].map(|i| (n[i] as f32).to_bits())); 0.0 }),
    ("uniform4f", |c, n| { c.set_uniform(n[0] as i32, 4, false, None, &[1, 2, 3, 4].map(|i| (n[i] as f32).to_bits())); 0.0 }),
    ("uniform1i", |c, n| { c.set_uniform(n[0] as i32, 1, true, None, &[n[1] as i64 as u32]); 0.0 }),
    ("uniform2i", |c, n| { c.set_uniform(n[0] as i32, 2, true, None, &[1, 2].map(|i| n[i] as i64 as u32)); 0.0 }),
    ("uniform3i", |c, n| { c.set_uniform(n[0] as i32, 3, true, None, &[1, 2, 3].map(|i| n[i] as i64 as u32)); 0.0 }),
    ("uniform4i", |c, n| { c.set_uniform(n[0] as i32, 4, true, None, &[1, 2, 3, 4].map(|i| n[i] as i64 as u32)); 0.0 }),
    ("vertexAttribPointer", |c, n| { let b = c.bound.get(&0x8892).copied().unwrap_or(0); if n[5] < 0.0 || !(1.0..=4.0).contains(&n[1]) || n[4] < 0.0 || n[4] > 255.0 { c.fail(INVALID_VALUE); return 0.0; }
        if b == 0 && n[5] != 0.0 { c.fail(INVALID_OPERATION); return 0.0; }
        if let Some(p) = c.arrays.get_mut(&c.array).and_then(|a| a.pointers.get_mut(n[0] as usize)) { *p = Pointer { buffer: b, size: n[1] as u32, ty: n[2] as u32, normal: n[3] != 0.0, stride: n[4] as u32, from: n[5] as usize, whole: n[6] != 0.0, ..*p } } else { c.fail(INVALID_VALUE) } 0.0 }),
    ("enableVertexAttribArray", |c, n| { if let Some(p) = c.arrays.get_mut(&c.array).and_then(|a| a.pointers.get_mut(n[0] as usize)) { p.on = n[1] != 0.0 } else { c.fail(INVALID_VALUE) } 0.0 }),
    ("vertexAttribDivisor", |c, n| { if let Some(p) = c.arrays.get_mut(&c.array).and_then(|a| a.pointers.get_mut(n[0] as usize)) { p.divisor = n[1] as u32 } else { c.fail(INVALID_VALUE) } 0.0 }),
    ("vertexAttrib4f", |c, n| { if let Some(p) = c.constants.get_mut(n[0] as usize) { *p = [1, 2, 3, 4].map(|i| if n[5] != 0.0 { n[i] as i64 as u32 } else { (n[i] as f32).to_bits() }) } else { c.fail(INVALID_VALUE) } 0.0 }),
    // Which of an attribute's settings: 0 on, 1 buffer, 2 size, 3 type …
    ("attribState", |c, n| { let a = c.arrays.get(&c.array).and_then(|a| a.pointers.get(n[0] as usize)).copied(); a.map_or(0.0, |p| match n[1] as u32 { 0 => p.on as u32 as f64, 1 => p.buffer as f64, 2 => p.size as f64, 3 => p.ty as f64, 4 => p.normal as u32 as f64, 5 => p.stride as f64, 6 => p.from as f64, 7 => p.whole as u32 as f64, _ => p.divisor as f64 }) }),
    ("elements", |c, _| c.arrays.get(&c.array).map_or(0, |a| a.elements) as f64),
    ("bufferSize", |c, n| c.buffer_at(n[0] as u32).map_or(0, |b| b.data.len()) as f64),
    ("texParameter", |c, n| { c.tex_parameter(n[0] as u32, n[1] as u32, n[2]); 0.0 }),
    ("getTexParameter", |c, n| c.tex_parameter_of(n[0] as u32, n[1] as u32)),
    ("samplerParameter", |c, n| { let r = c.samplers.get_mut(&(n[0] as u32)).map_or(Err(INVALID_OPERATION), |s| parameter(s, n[1] as u32, n[2])); c.done(r); 0.0 }),
    ("getSamplerParameter", |c, n| c.samplers.get(&(n[0] as u32)).map_or(0.0, |s| parameter_of(s, n[1] as u32))),
    ("generateMipmap", |c, n| { let r = c.halve(n[0] as u32); c.done(r); 0.0 }),
    ("texStorage", |c, n| { c.tex_storage(n[0] as u32, n[1] as usize, n[2] as u32, [n[3] as usize, n[4] as usize, n[5] as usize]); 0.0 }),
    ("copyTexImage2D", |c, n| { let r = c.copy_tex(n[0] as u32, n[1] as usize, Some(n[2] as u32), [0; 3], [n[3] as i32, n[4] as i32, n[5] as i32, n[6] as i32]); c.done(r); 0.0 }),
    ("copyTexSubImage", |c, n| { let r = c.copy_tex(n[0] as u32, n[1] as usize, None, [n[2] as i32, n[3] as i32, n[4] as i32], [n[5] as i32, n[6] as i32, n[7] as i32, n[8] as i32]); c.done(r); 0.0 }),
    ("renderbufferStorage", |c, n| { let r = c.storage(n[0] as u32, n[1] as usize, n[2] as usize, n[3] as usize); c.done(r); 0.0 }),
    ("renderbufferState", |c, n| c.renders.get(&c.render).map_or(0.0, |r| match n[0] as u32 { 0x8d42 => r.level.width as f64, 0x8d43 => r.level.height as f64, 0x8d44 => r.level.format as f64, 0x8cab => if r.samples > 1 { r.samples as f64 } else { 0.0 }, _ => { let (k, _, has) = kept(r.level.format).unwrap_or((Kept::Byte, false, [false; 4])); match (n[0] as u32, k) { (0x8d54, Kept::Depth) => 24.0, (0x8d55, _) => if r.stencil.is_some() { 8.0 } else { 0.0 }, (i @ 0x8d50..=0x8d53, k) if k != Kept::Depth && has[(i - 0x8d50) as usize] => 8.0, _ => 0.0 } } })),
    // Where, a texture or not, its number, level, target and layer.
    ("attach", |c, n| {
        let id = if n[0] as u32 == 0x8ca8 { c.read_frame } else { c.draw_frame };
        let side = target_of(n[5] as u32).map_or(0, |t| t.1);
        let a = match (n[3] as u32, n[2] != 0.0) { (0, _) => Attached::None, (i, true) => Attached::Texture(i, n[4] as usize, side, n[6] as usize), (i, false) => Attached::Render(i) };
        let Some(f) = c.frames.get_mut(&id) else { c.fail(INVALID_OPERATION); return 0.0 };
        match n[1] as u32 {
            i @ 0x8ce0..=0x8ce7 => f.colors[(i - 0x8ce0) as usize] = a,
            0x8d00 => f.depth = a,
            0x8d20 => f.stencil = a,
            0x821a => { f.depth = a; f.stencil = a }
            _ => c.fail(INVALID_ENUM),
        }
        0.0
    }),
    // 0 what kind (0, render 1, texture 2), 1 its number, 2 level, 3 side, 4 layer.
    ("attached", |c, n| {
        let id = if n[0] as u32 == 0x8ca8 { c.read_frame } else { c.draw_frame };
        let Some(f) = c.frames.get(&id) else { return 0.0 };
        let a = match n[1] as u32 { i @ 0x8ce0..=0x8ce7 => f.colors[(i - 0x8ce0) as usize], 0x8d20 => f.stencil, _ => f.depth };
        (match (a, n[2] as u32) { (Attached::None, _) => 0, (Attached::Render(_), 0) => 1, (Attached::Render(i), 1) => i, (Attached::Render(_), _) => 0, (Attached::Texture(..), 0) => 2, (Attached::Texture(i, ..), 1) => i, (Attached::Texture(_, l, ..), 2) => l as u32, (Attached::Texture(_, _, s, _), 3) => s as u32, (Attached::Texture(.., l), _) => l as u32 }) as f64
    }),
    ("checkFramebufferStatus", |c, n| c.status(if n[0] as u32 == 0x8ca8 { c.read_frame } else { c.draw_frame }).0 as f64),
    ("readBuffer", |c, n| { let i = c.read_frame; if let Some(f) = c.frames.get_mut(&i) { f.reads = n[0] as u32 } 0.0 }),
    ("drawBuffer", |c, n| { let i = c.draw_frame; if let Some(d) = c.frames.get_mut(&i).and_then(|f| f.draws.get_mut(n[0] as usize)) { *d = n[1] as u32 } 0.0 }),
    ("blitFramebuffer", |c, n| { let r = c.blit([n[0] as i32, n[1] as i32, n[2] as i32, n[3] as i32], [n[4] as i32, n[5] as i32, n[6] as i32, n[7] as i32], n[8] as u32, n[9] as u32 == 0x2601); c.done(r); 0.0 }),
    ("clear", |c, n| { let r = c.clear(n[0] as u32); c.done(r); 0.0 }),
    // Which target, what kind (0 floats, 1 whole, 2 depth, 3 stencil, 4 both), the values.
    ("clearBuffer", |c, n| { let v = [2, 3, 4, 5].map(|i| n[i]); let i = Some(n[0] as usize); let r = match n[1] as u32 { 0 => c.wipe(i, Some(v.map(|v| (v as f32).to_bits())), None, None), 1 => c.wipe(i, Some(v.map(|v| v as i64 as u32)), None, None), 2 => c.wipe(None, None, Some(v[0] as f32), None), 3 => c.wipe(None, None, None, Some(v[0] as i64 as u8)), _ => c.wipe(None, None, Some(v[0] as f32), Some(v[1] as i64 as u8)) }; c.done(r); 0.0 }),
    ("clearColor", |c, n| { c.clear_color = [0, 1, 2, 3].map(|i| n[i] as f32); 0.0 }),
    ("clearDepth", |c, n| { c.clear_depth = (n[0] as f32).clamp(0.0, 1.0); 0.0 }),
    ("clearStencil", |c, n| { c.clear_stencil = n[0] as i64 as u8; 0.0 }),
    ("colorMask", |c, n| { c.mask = [0, 1, 2, 3].map(|i| n[i] != 0.0); 0.0 }),
    ("depthMask", |c, n| { c.depth_mask = n[0] != 0.0; 0.0 }),
    ("depthFunc", |c, n| { if (0x200..0x208).contains(&(n[0] as u32)) { c.depth_func = n[0] as u32 } else { c.fail(INVALID_ENUM) } 0.0 }),
    ("depthRange", |c, n| { c.range = [0, 1].map(|i| (n[i] as f32).clamp(0.0, 1.0)); 0.0 }),
    ("enable", |c, n| { if !matches!(n[0] as u32, 0xbe2 | 0xb44 | 0xb71 | 0xbd0 | 0x8037 | 0x809e | 0x80a0 | 0xc11 | 0xb90 | 0x8c89) { c.fail(INVALID_ENUM); return 0.0 } c.on.insert(n[0] as u32, n[1] != 0.0); 0.0 }),
    ("isEnabled", |c, n| c.is_on(n[0] as u32) as u32 as f64),
    ("cullFace", |c, n| { c.cull = n[0] as u32; 0.0 }),
    ("frontFace", |c, n| { c.front = n[0] as u32; 0.0 }),
    ("lineWidth", |c, n| { if n[0] > 0.0 { c.line = 1.0 } else { c.fail(INVALID_VALUE) } 0.0 }),
    ("polygonOffset", |c, n| { c.offset = [n[0] as f32, n[1] as f32]; 0.0 }),
    ("scissor", |c, n| { if n[2] < 0.0 || n[3] < 0.0 { c.fail(INVALID_VALUE) } else { c.scissor = [0, 1, 2, 3].map(|i| n[i] as i32) } 0.0 }),
    ("viewport", |c, n| { if n[2] < 0.0 || n[3] < 0.0 { c.fail(INVALID_VALUE) } else { c.viewport = [n[0] as i32, n[1] as i32, (n[2] as i32).min(LARGEST as i32), (n[3] as i32).min(LARGEST as i32)] } 0.0 }),
    ("blendColor", |c, n| { c.blend.color = [0, 1, 2, 3].map(|i| n[i] as f32); 0.0 }),
    ("blendEquationSeparate", |c, n| { c.blend.how = [n[0] as u32, n[1] as u32]; 0.0 }),
    ("blendFuncSeparate", |c, n| { let kind = |f: f64| match f as u32 { 0x8001 | 0x8002 => 1, 0x8003 | 0x8004 => 2, _ => 0 }; if kind(n[0]) + kind(n[1]) == 3 && kind(n[0]) * kind(n[1]) == 2 { c.fail(INVALID_OPERATION); return 0.0 } c.blend.from = [n[0] as u32, n[2] as u32]; c.blend.to = [n[1] as u32, n[3] as u32]; 0.0 }),
    ("stencilFuncSeparate", |c, n| { for (i, f) in c.faces.iter_mut().enumerate() { if n[0] as u32 != [0x405, 0x404][i] { f.func = n[1] as u32; f.reference = n[2].clamp(0.0, 255.0) as u8; f.mask = n[3] as i64 as u8 } } 0.0 }),
    ("stencilMaskSeparate", |c, n| { for (i, f) in c.faces.iter_mut().enumerate() { if n[0] as u32 != [0x405, 0x404][i] { f.write = n[1] as i64 as u8 } } 0.0 }),
    ("stencilOpSeparate", |c, n| { for (i, f) in c.faces.iter_mut().enumerate() { if n[0] as u32 != [0x405, 0x404][i] { f.ops = [n[1] as u32, n[2] as u32, n[3] as u32] } } 0.0 }),
    ("drawArrays", |c, n| { if n[1] < 0.0 || n[2] < 0.0 || n[3] < 0.0 { c.fail(INVALID_VALUE) } else { c.draw(n[0] as u32, n[1] as usize, n[2] as usize, None, n[3] as usize) } 0.0 }),
    ("drawElements", |c, n| { if n[1] < 0.0 || n[3] < 0.0 || n[4] < 0.0 { c.fail(INVALID_VALUE) } else { c.draw(n[0] as u32, 0, n[1] as usize, Some((n[2] as u32, n[3] as usize)), n[4] as usize) } 0.0 }),
    ("getError", |c, _| c.take_error() as f64),
    ("pixelStore", |c, n| { let v = n[1] as usize; match n[0] as u32 { 0xcf5 => c.rows.align = v.max(1), 0xcf2 => c.rows.length = v, 0xcf3 => c.rows.skip_rows = v, 0xcf4 => c.rows.skip_pixels = v, 0x806d => c.rows.skip_images = v, 0x806e => c.rows.image_height = v, 0x9240 => c.rows.flip = v != 0, 0x9241 => c.rows.multiply = v != 0, 0xd05 => c.pack.align = v.max(1), 0xd02 => c.pack.length = v, 0xd03 => c.pack.skip_rows = v, 0xd04 => c.pack.skip_pixels = v, 0x9243 => {}, _ => c.fail(INVALID_ENUM) } 0.0 }),
    ("tired", |c, _| c.tired as u32 as f64),
    ("anyDrawn", |c, _| std::mem::take(&mut c.any_drawn) as u32 as f64),
    ("fail", |c, n| { c.fail(n[0] as u32); 0.0 }),
    // One number of the state: what, and which of several.
    ("state", |c, n| {
        let i = n[1] as usize;
        let (f, b) = (&c.faces[0], &c.faces[1]);
        match n[0] as u32 {
            0xba2 => c.viewport[i] as f64, 0xc10 => c.scissor[i] as f64, 0xb70 => c.range[i] as f64, 0xc22 => c.clear_color[i] as f64,
            0xb73 => c.clear_depth as f64, 0xb91 => c.clear_stencil as f64, 0xc23 => c.mask[i] as u32 as f64, 0xb72 => c.depth_mask as u32 as f64,
            0xb74 => c.depth_func as f64, 0xb45 => c.cull as f64, 0xb46 => c.front as f64, 0xb21 => c.line as f64, 0x8038 => c.offset[0] as f64, 0x2a00 => c.offset[1] as f64,
            0x8005 => c.blend.color[i] as f64, 0x8009 => c.blend.how[0] as f64, 0x883d => c.blend.how[1] as f64,
            0x80c9 => c.blend.from[0] as f64, 0x80cb => c.blend.from[1] as f64, 0x80c8 => c.blend.to[0] as f64, 0x80ca => c.blend.to[1] as f64,
            0xb92 => f.func as f64, 0xb97 => f.reference as f64, 0xb93 => f.mask as f64, 0xb98 => f.write as f64, 0xb94 => f.ops[0] as f64, 0xb95 => f.ops[1] as f64, 0xb96 => f.ops[2] as f64,
            0x8800 => b.func as f64, 0x8ca3 => b.reference as f64, 0x8ca4 => b.mask as f64, 0x8ca5 => b.write as f64, 0x8801 => b.ops[0] as f64, 0x8802 => b.ops[1] as f64, 0x8803 => b.ops[2] as f64,
            0x84e0 => (0x84c0 + c.unit) as f64, 0xcf5 => c.rows.align as f64, 0xd05 => c.pack.align as f64, 0x9240 => c.rows.flip as u32 as f64, 0x9241 => c.rows.multiply as u32 as f64,
            0xcf2 => c.rows.length as f64, 0xcf3 => c.rows.skip_rows as f64, 0xcf4 => c.rows.skip_pixels as f64, 0x806d => c.rows.skip_images as f64, 0x806e => c.rows.image_height as f64,
            0x80a9 => { let s = c.status(c.draw_frame).3; if s > 1 { s as f64 } else { 0.0 } }
            0xc02 => c.frames.get(&c.read_frame).map_or(0x405, |f| f.reads) as f64,
            i @ 0x8825..=0x882c => c.frames.get(&c.draw_frame).map_or(0x405, |f| f.draws[(i - 0x8825) as usize]) as f64,
            _ => f64::NAN,
        }
    }),
];
