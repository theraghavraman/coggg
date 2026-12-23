//! Reading a WebAssembly module: everything but the bodies of functions,
//! which `compile.rs` checks and translates.

use super::code::*;
use super::compile;
use super::types::*;
use crate::string::{QuickMap, QuickSet};
use std::rc::Rc;

/// What is wrong with a module, and where.
#[derive(Debug)]
pub struct Bad {
    pub what: String,
    pub at: usize,
}

pub type Read<T> = Result<T, Bad>;

pub struct Reader<'a> {
    pub b: &'a [u8],
    pub at: usize,
    /// A reference to an exception was among the types.
    exn: bool,
}

impl<'a> Reader<'a> {
    fn new(b: &'a [u8], at: usize) -> Self {
        Reader { b, at, exn: false }
    }
}

impl<'a> Reader<'a> {
    pub fn bad<T>(&self, what: impl Into<String>) -> Read<T> {
        Err(Bad {
            what: what.into(),
            at: self.at,
        })
    }
    pub fn more(&self) -> bool {
        self.at < self.b.len()
    }
    #[inline]
    pub fn byte(&mut self) -> Read<u8> {
        match self.b.get(self.at) {
            Some(b) => {
                self.at += 1;
                Ok(*b)
            }
            None => self.bad("unexpected end"),
        }
    }
    pub fn peek(&self) -> Option<u8> {
        self.b.get(self.at).copied()
    }
    pub fn bytes(&mut self, n: usize) -> Read<&'a [u8]> {
        match self.b.get(self.at..self.at.saturating_add(n)) {
            Some(b) => {
                self.at += n;
                Ok(b)
            }
            None => self.bad("unexpected end"),
        }
    }
    pub fn u64(&mut self) -> Read<u64> {
        self.unsigned(64)
    }
    #[inline]
    pub fn u32(&mut self) -> Read<u32> {
        if let Some(b @ 0..=127) = self.peek() {
            self.at += 1;
            return Ok(b as u32);
        }
        Ok(self.unsigned(32)? as u32)
    }
    fn unsigned(&mut self, bits: u32) -> Read<u64> {
        let (mut v, mut shift) = (0u64, 0);
        loop {
            let b = self.byte()?;
            let left = bits - shift;
            if left < 7 && (b & 0x7f) >> left != 0 {
                return self.bad("integer too large");
            }
            v |= ((b & 0x7f) as u64) << shift;
            if b & 0x80 == 0 {
                return Ok(v);
            }
            shift += 7;
            if shift >= bits {
                return self.bad("integer representation too long");
            }
        }
    }
    pub fn signed(&mut self, bits: u32) -> Read<i64> {
        let (mut v, mut shift) = (0i64, 0);
        loop {
            let b = self.byte()?;
            let left = bits - shift;
            if left < 7 {
                // What is left over must repeat the sign.
                let extra = ((b << 1) as i8) >> left;
                if extra != 0 && extra != -1 {
                    return self.bad("integer too large");
                }
            }
            v |= ((b & 0x7f) as i64) << shift;
            shift += 7;
            if b & 0x80 == 0 {
                return Ok(if shift < 64 && b & 0x40 != 0 {
                    v | (-1i64 << shift)
                } else {
                    v
                });
            }
            if shift >= bits {
                return self.bad("integer representation too long");
            }
        }
    }
    /// How many things follow.
    pub fn count(&mut self, most: u32, what: &str) -> Read<u32> {
        let n = self.u32()?;
        if n > most {
            return self.bad(format!("too many {what}: {n}"));
        }
        if n as usize > self.b.len() - self.at {
            return self.bad("length out of bounds");
        }
        Ok(n)
    }
    pub fn name(&mut self) -> Read<String> {
        let n = self.u32()? as usize;
        let b = self.bytes(n)?;
        match std::str::from_utf8(b) {
            Ok(s) => Ok(s.to_string()),
            Err(_) => self.bad("malformed UTF-8 encoding"),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub min: u64,
    pub max: Option<u64>,
    pub wide: bool,
    pub shared: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct TableType {
    pub ty: Ref,
    pub limits: Limits,
}

#[derive(Clone, Copy, Debug)]
pub struct GlobalType {
    pub ty: Ty,
    pub mutable: bool,
}

#[derive(Clone, Copy, Debug)]
pub enum Extern {
    Func(u32),
    Table(TableType),
    Memory(Limits),
    Global(GlobalType),
    Tag(u32),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum What {
    Func,
    Table,
    Memory,
    Global,
    Tag,
}

impl What {
    pub fn name(self) -> &'static str {
        match self {
            What::Func => "function",
            What::Table => "table",
            What::Memory => "memory",
            What::Global => "global",
            What::Tag => "tag",
        }
    }
}

#[derive(Debug)]
pub struct Import {
    pub module: String,
    pub name: String,
    pub ty: Extern,
}

#[derive(Debug)]
pub struct Export {
    pub name: String,
    pub what: What,
    pub index: u32,
}

/// How a value is made before the program runs.
#[derive(Clone, Copy, Debug)]
pub enum Init {
    Bits(u64),
    Func(u32),
    Global(u32),
    /// The function in `Module::funcs` that computes it.
    Run(u32),
}

#[derive(Clone, Copy, Debug)]
pub enum Mode {
    Passive,
    /// Elements that only say which functions may be referred to.
    Declared,
    /// Put into this table or memory at the start.
    Active(u32, Init),
}

#[derive(Debug)]
pub struct Elements {
    pub mode: Mode,
    pub ty: Ref,
    pub items: Vec<Init>,
}

#[derive(Debug)]
pub struct Data {
    pub mode: Mode,
    pub from: usize,
    pub len: usize,
}

/// A function of the module, translated.
#[derive(Clone, Copy, Debug, Default)]
pub struct Body {
    pub entry: u32,
    /// Registers of the parameters, and of all variables.
    pub params: u32,
    pub locals: u32,
    pub frame: u32,
    /// What catches exceptions, in `Module::handlers`.
    pub handlers: (u32, u32),
}

#[derive(Default, Debug)]
pub struct Module {
    pub bytes: Rc<[u8]>,
    /// The module's types by their number in `Types`.
    pub types: Vec<u32>,
    pub imports: Vec<Import>,
    pub exports: Vec<Export>,
    /// The type of every function, imported ones first.
    pub func_types: Vec<u32>,
    pub imported_funcs: u32,
    pub tables: Vec<(TableType, Option<Init>)>,
    pub imported_tables: u32,
    pub memories: Vec<Limits>,
    pub imported_memories: u32,
    pub globals: Vec<(GlobalType, Init)>,
    pub imported_globals: u32,
    pub tags: Vec<u32>,
    pub imported_tags: u32,
    pub elems: Vec<Elements>,
    pub datas: Vec<Data>,
    pub start: Option<u32>,
    pub customs: Vec<(String, usize, usize)>,

    pub code: Vec<Op>,
    pub pool: Vec<u64>,
    /// By number less `imported_funcs`; what computes values comes last.
    pub bodies: Vec<Body>,
    pub handlers: Vec<Handler>,
    /// Where each global is: its place in the instance's own ones, or among
    /// those that are shared, with `SHARED` set.
    pub places: Vec<u32>,
    pub own_globals: u32,

    /// Functions that something outside the code refers to.
    pub declared: QuickSet<u32>,
    pub data_count: Option<u32>,
    /// Which instructions for exceptions it uses, if any.
    pub older_exceptions: Option<bool>,
    /// Imports that the engine itself provides: which, by number.
    pub builtins: QuickMap<u32, u8>,
    /// The module name whose imports are texts.
    pub texts: Option<String>,
}

/// Marks a global that others can see change.
pub const SHARED: u32 = 1 << 31;
/// The most things of a kind a module may have.
const MOST: u32 = 1_000_000;
pub const MOST_ELEMENTS: u64 = 10_000_000;
pub const PAGE: usize = 65536;
/// Pages of a memory with 32-bit addresses.
pub const MOST_PAGES: u64 = 65536;

/// What the page asked the engine to provide.
#[derive(Default, Clone, Debug)]
pub struct Provide {
    /// Module names whose functions on strings are the engine's own.
    pub strings: Vec<String>,
    pub texts: Option<String>,
}

pub fn read(bytes: Rc<[u8]>, types: &mut Types, provide: &Provide) -> Read<Module> {
    let mut m = Module {
        bytes: bytes.clone(),
        texts: provide.texts.clone(),
        ..Default::default()
    };
    let mut r = Reader::new(&bytes, 0);
    if r.bytes(4).ok() != Some(b"\0asm") {
        r.at = 0;
        return r.bad("expected magic word 00 61 73 6d");
    }
    if r.bytes(4).ok() != Some(&[1, 0, 0, 0]) {
        r.at = 4;
        return r.bad("expected version 01 00 00 00");
    }
    let mut last = 0;
    let mut code = None;
    let mut wanted = 0;
    while r.more() {
        let id = r.byte()?;
        let size = r.u32()? as usize;
        let from = r.at;
        if size > bytes.len() - from {
            return r.bad("length out of bounds");
        }
        let end = from + size;
        let mut s = Reader::new(&bytes[..end], from);
        if id == 0 {
            let name = s.name()?;
            m.customs.push((name, s.at, end));
            r.at = end;
            continue;
        }
        // Tags come between memories and globals, the count of data before
        // the code.
        let Some(order) = [1, 2, 3, 4, 5, 13, 6, 7, 8, 9, 12, 10, 11]
            .iter()
            .position(|x| *x == id)
        else {
            r.at = from;
            return r.bad("malformed section id");
        };
        if order + 1 <= last {
            return r.bad("unexpected section");
        }
        last = order + 1;
        match id {
            1 => type_section(&mut s, &mut m, types)?,
            2 => imports(&mut s, &mut m, types, provide)?,
            3 => {
                let n = s.count(MOST, "functions")?;
                for _ in 0..n {
                    let t = func_type(&mut s, &m, types)?;
                    m.func_types.push(t);
                }
                wanted = n;
            }
            4 => tables(&mut s, &mut m, types)?,
            5 => {
                for _ in 0..s.count(100, "memories")? {
                    let l = memory(&mut s)?;
                    m.memories.push(l);
                }
            }
            13 => {
                for _ in 0..s.count(MOST, "tags")? {
                    let t = tag(&mut s, &m, types)?;
                    m.tags.push(t);
                }
            }
            6 => {
                for _ in 0..s.count(MOST, "globals")? {
                    let g = global(&mut s, &m, types)?;
                    let i = init(&mut s, &mut m, types, g.ty)?;
                    m.globals.push((g, i));
                }
            }
            7 => exports(&mut s, &mut m)?,
            8 => {
                let f = s.u32()?;
                let t = m.func_types.get(f as usize).and_then(|t| types.as_func(*t));
                match t {
                    Some(t) if t.params.is_empty() && t.results.is_empty() => m.start = Some(f),
                    Some(_) => return s.bad("start function"),
                    None => return s.bad("unknown function"),
                }
            }
            9 => elements(&mut s, &mut m, types)?,
            12 => m.data_count = Some(s.u32()?),
            10 => {
                // Checked once the rest of the module is known.
                if s.count(MOST, "functions")? != wanted {
                    return s.bad("function and code section have inconsistent lengths");
                }
                code = Some((s.at, end));
                s.at = end;
            }
            _ => datas(&mut s, &mut m, types)?,
        }
        if s.at != end {
            return s.bad("section size mismatch");
        }
        r.exn |= s.exn;
        r.at = end;
    }
    if m.data_count.is_some_and(|n| n as usize != m.datas.len()) {
        return r.bad("data count and data section have inconsistent lengths");
    }
    place_globals(&mut m);
    // The code of initial values was put first; it has numbers after the
    // module's functions.
    let inits = std::mem::take(&mut m.bodies);
    match code {
        Some((at, end)) => {
            let mut s = Reader::new(&bytes[..end], at);
            for i in 0..wanted {
                let size = s.u32()? as usize;
                let from = s.at;
                if size > end - from {
                    return s.bad("length out of bounds");
                }
                if size > 7_654_321 {
                    return s.bad("function body too large");
                }
                let mut f = Reader::new(&bytes[..from + size], from);
                let t = m.func_types[(m.imported_funcs + i) as usize];
                let b = compile::function(&mut f, &mut m, types, t)?;
                m.bodies.push(b);
                r.exn |= f.exn;
                s.at = from + size;
            }
            if s.at != end {
                return s.bad("section size mismatch");
            }
        }
        None if wanted > 0 => {
            return r.bad("function and code section have inconsistent lengths");
        }
        None => {}
    }
    if r.exn && m.older_exceptions == Some(true) {
        return r.bad("module uses a mix of legacy and new exception handling instructions");
    }
    m.bodies.extend(inits);
    m.code.shrink_to_fit();
    Ok(m)
}

impl Module {
    /// Where a value that must be computed has its code.
    pub fn init_body(&self, n: u32) -> u32 {
        self.func_types.len() as u32 - self.imported_funcs + n
    }
}

/// Decide which globals others may see change.
fn place_globals(m: &mut Module) {
    let mut seen = vec![false; m.globals.len()];
    seen[..m.imported_globals as usize].fill(true);
    for e in &m.exports {
        if e.what == What::Global {
            seen[e.index as usize] = true;
        }
    }
    let (mut own, mut shared) = (0, 0);
    for (i, (g, _)) in m.globals.iter().enumerate() {
        if seen[i] && g.mutable {
            m.places.push(shared | SHARED);
            shared += 1;
        } else {
            m.places.push(own);
            own += g.ty.slots();
        }
    }
    m.own_globals = own;
}

// ---- types ----

pub fn heap_type(r: &mut Reader, types: &dyn Fn(u32) -> Option<u32>) -> Read<Heap> {
    let n = r.signed(33)?;
    if n >= 0 {
        return match types(n as u32) {
            Some(t) => Ok(Heap::Type(t)),
            None => r.bad("unknown type"),
        };
    }
    match short_heap((n & 0x7f) as u8) {
        Some(h) if n >= -64 => {
            r.exn |= matches!(h, Heap::Exn | Heap::NoExn);
            Ok(h)
        }
        _ => r.bad("malformed heap type"),
    }
}

fn short_heap(b: u8) -> Option<Heap> {
    Some(match b {
        0x74 => Heap::NoExn,
        0x73 => Heap::NoFunc,
        0x72 => Heap::NoExtern,
        0x71 => Heap::None,
        0x70 => Heap::Func,
        0x6f => Heap::Extern,
        0x6e => Heap::Any,
        0x6d => Heap::Eq,
        0x6c => Heap::I31,
        0x6b => Heap::Struct,
        0x6a => Heap::Array,
        0x69 => Heap::Exn,
        _ => return None,
    })
}

pub fn ref_type(r: &mut Reader, types: &dyn Fn(u32) -> Option<u32>) -> Read<Ref> {
    let b = r.byte()?;
    match b {
        0x63 | 0x64 => Ok(Ref {
            null: b == 0x63,
            heap: heap_type(r, types)?,
        }),
        _ => match short_heap(b) {
            Some(heap) => {
                r.exn |= matches!(heap, Heap::Exn | Heap::NoExn);
                Ok(Ref { null: true, heap })
            }
            None => {
                r.at -= 1;
                r.bad("malformed reference type")
            }
        },
    }
}

pub fn val_type(r: &mut Reader, types: &dyn Fn(u32) -> Option<u32>) -> Read<Ty> {
    let t = match r.peek() {
        Some(0x7f) => Ty::I32,
        Some(0x7e) => Ty::I64,
        Some(0x7d) => Ty::F32,
        Some(0x7c) => Ty::F64,
        Some(0x7b) => Ty::V128,
        _ => return Ok(Ty::Ref(ref_type(r, types)?)),
    };
    r.at += 1;
    Ok(t)
}

fn mutable(r: &mut Reader) -> Read<bool> {
    match r.byte()? {
        0 => Ok(false),
        1 => Ok(true),
        _ => r.bad("malformed mutability"),
    }
}

fn type_section(r: &mut Reader, m: &mut Module, types: &mut Types) -> Read<()> {
    let mut left = r.count(MOST, "types")?;
    while left > 0 {
        left -= 1;
        let start = m.types.len() as u32;
        let n = if r.peek() == Some(0x4e) {
            r.at += 1;
            r.count(MOST, "types in a group")?
        } else {
            1
        };
        if m.types.len() + n as usize > MOST as usize {
            return r.bad("too many types");
        }
        let mut defs = Vec::with_capacity(n as usize);
        for i in 0..n {
            let known = &m.types;
            let find = |t: u32| match t {
                t if t < start => Some(known[t as usize]),
                t if t < start + n => Some((t - start) | REC),
                _ => None,
            };
            let (mut sup, mut fin) = (None, true);
            if let Some(b @ (0x50 | 0x4f)) = r.peek() {
                r.at += 1;
                fin = b == 0x4f;
                match r.u32()? {
                    0 => {}
                    1 => {
                        let s = r.u32()?;
                        if s >= start + i {
                            return r.bad("unknown type");
                        }
                        sup = find(s);
                    }
                    _ => return r.bad("too many supertypes"),
                }
            }
            defs.push(Def {
                comp: comp_type(r, &find)?,
                sup,
                fin,
            });
        }
        let base = types.group(defs);
        for i in 0..n {
            if !types.keeps(base + i) {
                return r.bad(format!(
                    "sub type {} does not match its super type",
                    start + i
                ));
            }
            m.types.push(base + i);
        }
    }
    Ok(())
}

fn comp_type(r: &mut Reader, find: &dyn Fn(u32) -> Option<u32>) -> Read<Comp> {
    let field = |r: &mut Reader| -> Read<Field> {
        let ty = match r.peek() {
            Some(0x78) => Storage::I8,
            Some(0x77) => Storage::I16,
            _ => Storage::Val(val_type(r, find)?),
        };
        if ty.packed() {
            r.at += 1;
        }
        Ok(Field {
            ty,
            mutable: mutable(r)?,
        })
    };
    Ok(match r.byte()? {
        0x60 => {
            let list = |r: &mut Reader, what| -> Read<Rc<[Ty]>> {
                let n = r.count(1000, what)?;
                (0..n).map(|_| val_type(r, find)).collect()
            };
            Comp::Func(FuncType {
                params: list(r, "parameters")?,
                results: list(r, "results")?,
            })
        }
        0x5f => {
            let n = r.count(10_000, "fields")?;
            Comp::Struct((0..n).map(|_| field(r)).collect::<Read<_>>()?)
        }
        0x5e => Comp::Array(field(r)?),
        _ => {
            r.at -= 1;
            return r.bad("malformed composite type");
        }
    })
}

fn limits(r: &mut Reader, flags: u8) -> Read<Limits> {
    let wide = flags & 4 != 0;
    let size = |r: &mut Reader| if wide { r.u64() } else { Ok(r.u32()? as u64) };
    let min = size(r)?;
    let max = if flags & 1 != 0 { Some(size(r)?) } else { None };
    if max.is_some_and(|m| m < min) {
        return r.bad("size minimum must not be greater than maximum");
    }
    Ok(Limits {
        min,
        max,
        wide,
        shared: flags & 2 != 0,
    })
}

fn memory(r: &mut Reader) -> Read<Limits> {
    let flags = r.byte()?;
    if flags > 7 {
        return r.bad("malformed limits flags");
    }
    let l = limits(r, flags)?;
    let most = if l.wide { 1 << 48 } else { MOST_PAGES };
    if l.min > most || l.max.is_some_and(|m| m > most) {
        return r.bad("memory size must be at most 65536 pages (4GiB)");
    }
    if l.shared && l.max.is_none() {
        return r.bad("shared memory must have maximum");
    }
    Ok(l)
}

fn table(r: &mut Reader, m: &Module) -> Read<TableType> {
    let ty = ref_type(r, &|t| m.types.get(t as usize).copied())?;
    let flags = r.byte()?;
    if flags > 7 || flags & 2 != 0 {
        return r.bad("malformed limits flags");
    }
    let limits = limits(r, flags)?;
    Ok(TableType { ty, limits })
}

fn tables(r: &mut Reader, m: &mut Module, types: &mut Types) -> Read<()> {
    for _ in 0..r.count(100_000, "tables")? {
        if r.peek() == Some(0x40) {
            r.at += 1;
            if r.byte()? != 0 {
                return r.bad("malformed table");
            }
            let t = table(r, m)?;
            let i = init(r, m, types, Ty::Ref(t.ty))?;
            m.tables.push((t, Some(i)));
        } else {
            let t = table(r, m)?;
            if !t.ty.null {
                return r.bad("type mismatch: a table without an initial value must allow null");
            }
            m.tables.push((t, None));
        }
    }
    Ok(())
}

fn global(r: &mut Reader, m: &Module, _: &Types) -> Read<GlobalType> {
    Ok(GlobalType {
        ty: val_type(r, &|t| m.types.get(t as usize).copied())?,
        mutable: mutable(r)?,
    })
}

fn func_type(r: &mut Reader, m: &Module, types: &Types) -> Read<u32> {
    let t = r.u32()?;
    match m.types.get(t as usize) {
        Some(t) if types.as_func(*t).is_some() => Ok(*t),
        _ => r.bad("unknown type"),
    }
}

fn tag(r: &mut Reader, m: &Module, types: &Types) -> Read<u32> {
    if r.byte()? != 0 {
        return r.bad("malformed tag attribute");
    }
    let t = func_type(r, m, types)?;
    if types.as_func(t).is_some_and(|t| !t.results.is_empty()) {
        return r.bad("non-empty tag result type");
    }
    Ok(t)
}

// ---- the other sections ----

fn imports(r: &mut Reader, m: &mut Module, types: &mut Types, provide: &Provide) -> Read<()> {
    for _ in 0..r.count(MOST, "imports")? {
        let (module, name) = (r.name()?, r.name()?);
        let ty = match r.byte()? {
            0 => {
                let t = func_type(r, m, types)?;
                if provide.strings.contains(&module) {
                    if let Some(b) = super::strings::named(&name) {
                        if !super::strings::fits(b, t, types) {
                            return r
                                .bad(format!("import {module} {name}: wrong type for a builtin"));
                        }
                        m.builtins.insert(m.func_types.len() as u32, b);
                    }
                }
                m.func_types.push(t);
                Extern::Func(t)
            }
            1 => {
                let t = table(r, m)?;
                m.tables.push((t, None));
                Extern::Table(t)
            }
            2 => {
                let l = memory(r)?;
                m.memories.push(l);
                Extern::Memory(l)
            }
            3 => {
                let g = global(r, m, types)?;
                if provide.texts.as_ref() == Some(&module) {
                    let wants = Ty::never_null(Heap::Extern);
                    if g.mutable || !types.is(wants, g.ty) {
                        return r.bad("a string constant must be an immutable externref");
                    }
                }
                m.globals.push((g, Init::Bits(0)));
                Extern::Global(g)
            }
            4 => {
                let t = tag(r, m, types)?;
                m.tags.push(t);
                Extern::Tag(t)
            }
            _ => return r.bad("malformed import kind"),
        };
        m.imports.push(Import { module, name, ty });
    }
    m.imported_funcs = m.func_types.len() as u32;
    m.imported_tables = m.tables.len() as u32;
    m.imported_memories = m.memories.len() as u32;
    m.imported_globals = m.globals.len() as u32;
    m.imported_tags = m.tags.len() as u32;
    Ok(())
}

fn exports(r: &mut Reader, m: &mut Module) -> Read<()> {
    let mut names = std::collections::HashSet::new();
    for _ in 0..r.count(MOST, "exports")? {
        let name = r.name()?;
        let kind = r.byte()?;
        let index = r.u32()?;
        let (what, most) = match kind {
            0 => (What::Func, m.func_types.len()),
            1 => (What::Table, m.tables.len()),
            2 => (What::Memory, m.memories.len()),
            3 => (What::Global, m.globals.len()),
            4 => (What::Tag, m.tags.len()),
            _ => return r.bad("malformed export kind"),
        };
        if index as usize >= most {
            return r.bad(format!("unknown {} {index}", what.name()));
        }
        if what == What::Func {
            m.declared.insert(index);
        }
        if !names.insert(name.clone()) {
            return r.bad(format!("duplicate export name \"{name}\""));
        }
        m.exports.push(Export { name, what, index });
    }
    Ok(())
}

/// A value that is computed before the program runs.
fn init(r: &mut Reader, m: &mut Module, types: &mut Types, ty: Ty) -> Read<Init> {
    compile::constant(r, m, types, ty)
}

fn elements(r: &mut Reader, m: &mut Module, types: &mut Types) -> Read<()> {
    for _ in 0..r.count(MOST, "element segments")? {
        let flags = r.u32()?;
        if flags > 7 {
            return r.bad("malformed elements segment kind");
        }
        let mode = if flags & 1 == 0 {
            let t = if flags & 2 != 0 { r.u32()? } else { 0 };
            let Some((table, _)) = m.tables.get(t as usize) else {
                return r.bad(format!("unknown table {t}"));
            };
            let at = if table.limits.wide { Ty::I64 } else { Ty::I32 };
            Mode::Active(t, init(r, m, types, at)?)
        } else if flags & 2 != 0 {
            Mode::Declared
        } else {
            Mode::Passive
        };
        let exprs = flags & 4 != 0;
        let ty = if flags & 3 == 0 {
            // The short forms.
            Ref {
                null: exprs,
                heap: Heap::Func,
            }
        } else if exprs {
            ref_type(r, &|t| m.types.get(t as usize).copied())?
        } else {
            if r.byte()? != 0 {
                return r.bad("malformed element kind");
            }
            Ref {
                null: false,
                heap: Heap::Func,
            }
        };
        if let Mode::Active(t, _) = mode {
            if !types.is_ref(ty, m.tables[t as usize].0.ty) {
                return r.bad("type mismatch between elements and table");
            }
        }
        let n = r.count(MOST_ELEMENTS as u32, "elements")?;
        let mut items = Vec::with_capacity(n as usize);
        for _ in 0..n {
            items.push(if exprs {
                init(r, m, types, Ty::Ref(ty))?
            } else {
                let f = r.u32()?;
                if f as usize >= m.func_types.len() {
                    return r.bad(format!("unknown function {f}"));
                }
                m.declared.insert(f);
                Init::Func(f)
            });
        }
        m.elems.push(Elements { mode, ty, items });
    }
    Ok(())
}

fn datas(r: &mut Reader, m: &mut Module, types: &mut Types) -> Read<()> {
    for _ in 0..r.count(100_000, "data segments")? {
        let flags = r.u32()?;
        let mode = match flags {
            0 | 2 => {
                let i = if flags == 2 { r.u32()? } else { 0 };
                let Some(l) = m.memories.get(i as usize) else {
                    return r.bad(format!("unknown memory {i}"));
                };
                let at = if l.wide { Ty::I64 } else { Ty::I32 };
                Mode::Active(i, init(r, m, types, at)?)
            }
            1 => Mode::Passive,
            _ => return r.bad("malformed data segment kind"),
        };
        let len = r.u32()? as usize;
        let from = r.at;
        r.bytes(len)?;
        m.datas.push(Data { mode, from, len });
    }
    Ok(())
}
