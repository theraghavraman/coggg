//! WebAssembly's types. Those a module defines are shared between all
//! modules: two that mean the same have the same number.

use std::collections::HashMap;
use std::rc::Rc;

/// What a reference may refer to.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Heap {
    Func,
    NoFunc,
    Extern,
    NoExtern,
    Any,
    Eq,
    I31,
    Struct,
    Array,
    None,
    Exn,
    NoExn,
    /// Any of them: what a reference is in code that can't be reached.
    Bottom,
    /// One of `Types`; while its group is being read, `REC` and a place in it.
    Type(u32),
}

/// Marks a place in the group of types that is being read.
pub const REC: u32 = 1 << 31;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Ref {
    pub null: bool,
    pub heap: Heap,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Ty {
    I32,
    I64,
    F32,
    F64,
    V128,
    Ref(Ref),
    /// Anything: what code that can't be reached pushes.
    Bottom,
}

impl Ty {
    pub const FUNC: Ty = Ty::nullable(Heap::Func);
    pub const EXTERN: Ty = Ty::nullable(Heap::Extern);
    pub const EXN: Ty = Ty::nullable(Heap::Exn);

    pub const fn nullable(heap: Heap) -> Ty {
        Ty::Ref(Ref { null: true, heap })
    }
    pub const fn never_null(heap: Heap) -> Ty {
        Ty::Ref(Ref { null: false, heap })
    }
    /// How many registers it takes.
    pub fn slots(self) -> u32 {
        1 + (self == Ty::V128) as u32
    }
    /// A variable of the type has a value from the start.
    pub fn has_default(self) -> bool {
        !matches!(self, Ty::Ref(Ref { null: false, .. }))
    }
    pub fn is_ref(self) -> bool {
        matches!(self, Ty::Ref(_))
    }
}

pub fn slots(all: &[Ty]) -> u32 {
    all.iter().map(|t| t.slots()).sum()
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Storage {
    I8,
    I16,
    Val(Ty),
}

impl Storage {
    /// What it is once read.
    pub fn unpacked(self) -> Ty {
        match self {
            Storage::Val(t) => t,
            _ => Ty::I32,
        }
    }
    pub fn packed(self) -> bool {
        !matches!(self, Storage::Val(_))
    }
    pub fn bytes(self) -> usize {
        match self {
            Storage::I8 => 1,
            Storage::I16 => 2,
            Storage::Val(Ty::I32 | Ty::F32) => 4,
            Storage::Val(Ty::V128) => 16,
            Storage::Val(_) => 8,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Field {
    pub ty: Storage,
    pub mutable: bool,
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct FuncType {
    pub params: Rc<[Ty]>,
    pub results: Rc<[Ty]>,
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum Comp {
    Func(FuncType),
    Struct(Rc<[Field]>),
    Array(Field),
}

/// A type as it is written, or as it is known.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct Def {
    pub comp: Comp,
    pub sup: Option<u32>,
    pub fin: bool,
}

#[derive(Debug)]
pub struct Known {
    pub def: Def,
    /// The types above it, from the topmost to itself.
    chain: Box<[u32]>,
    /// For structs: where each field begins, and how many registers all take.
    pub places: Box<[u32]>,
    pub size: u32,
}

/// Every type any module has defined.
#[derive(Default, Debug)]
pub struct Types {
    pub all: Vec<Known>,
    groups: HashMap<Vec<Def>, u32>,
}

impl Types {
    /// The number of the first of a group of types. Those in it name each
    /// other with `REC`.
    pub fn group(&mut self, defs: Vec<Def>) -> u32 {
        if let Some(n) = self.groups.get(&defs) {
            return *n;
        }
        let base = self.all.len() as u32;
        let fix = |n: u32| if n & REC != 0 { base + (n & !REC) } else { n };
        let fix_ty = |t: Ty| match t {
            Ty::Ref(Ref {
                null,
                heap: Heap::Type(n),
            }) => Ty::Ref(Ref {
                null,
                heap: Heap::Type(fix(n)),
            }),
            t => t,
        };
        let fix_field = |f: &Field| Field {
            ty: match f.ty {
                Storage::Val(t) => Storage::Val(fix_ty(t)),
                s => s,
            },
            mutable: f.mutable,
        };
        for (i, d) in defs.iter().enumerate() {
            let me = base + i as u32;
            let def = Def {
                comp: match &d.comp {
                    Comp::Func(f) => Comp::Func(FuncType {
                        params: f.params.iter().map(|t| fix_ty(*t)).collect(),
                        results: f.results.iter().map(|t| fix_ty(*t)).collect(),
                    }),
                    Comp::Struct(f) => Comp::Struct(f.iter().map(fix_field).collect()),
                    Comp::Array(f) => Comp::Array(fix_field(f)),
                },
                sup: d.sup.map(fix),
                fin: d.fin,
            };
            let mut chain = match def.sup {
                Some(s) if s < me => self.all[s as usize].chain.to_vec(),
                _ => Vec::new(),
            };
            chain.push(me);
            let (mut places, mut size) = (Vec::new(), 0);
            if let Comp::Struct(f) = &def.comp {
                for f in f.iter() {
                    places.push(size);
                    size += f.ty.unpacked().slots();
                }
            }
            self.all.push(Known {
                def,
                chain: chain.into(),
                places: places.into(),
                size,
            });
        }
        self.groups.insert(defs, base);
        base
    }

    /// A function type that nothing else belongs to.
    pub fn func(&mut self, params: &[Ty], results: &[Ty]) -> u32 {
        self.group(vec![Def {
            comp: Comp::Func(FuncType {
                params: params.into(),
                results: results.into(),
            }),
            sup: None,
            fin: true,
        }])
    }

    pub fn comp(&self, n: u32) -> &Comp {
        &self.all[n as usize].def.comp
    }
    pub fn as_func(&self, n: u32) -> Option<&FuncType> {
        match self.comp(n) {
            Comp::Func(f) => Some(f),
            _ => None,
        }
    }
    pub fn as_struct(&self, n: u32) -> Option<&Rc<[Field]>> {
        match self.comp(n) {
            Comp::Struct(f) => Some(f),
            _ => None,
        }
    }
    pub fn as_array(&self, n: u32) -> Option<Field> {
        match self.comp(n) {
            Comp::Array(f) => Some(*f),
            _ => None,
        }
    }

    /// Whether type `a` is `b` or was declared to be below it.
    #[inline]
    pub fn below(&self, a: u32, b: u32) -> bool {
        a == b || {
            let depth = self.all[b as usize].chain.len() - 1;
            self.all[a as usize].chain.get(depth) == Some(&b)
        }
    }

    pub fn is_heap(&self, a: Heap, b: Heap) -> bool {
        use Heap::*;
        if a == b || a == Bottom {
            return true;
        }
        match (a, b) {
            (Type(x), Type(y)) => self.below(x, y),
            (Type(x), _) => match self.comp(x) {
                Comp::Func(_) => b == Func,
                Comp::Struct(_) => matches!(b, Struct | Eq | Any),
                Comp::Array(_) => matches!(b, Array | Eq | Any),
            },
            (None, Type(y)) => !matches!(self.comp(y), Comp::Func(_)),
            (NoFunc, Type(y)) => matches!(self.comp(y), Comp::Func(_)),
            (None, _) => matches!(b, Any | Eq | I31 | Struct | Array),
            (I31 | Struct | Array, _) => matches!(b, Eq | Any),
            (Eq, _) => b == Any,
            (NoFunc, _) => b == Func,
            (NoExtern, _) => b == Extern,
            (NoExn, _) => b == Exn,
            _ => false,
        }
    }

    pub fn is_ref(&self, a: Ref, b: Ref) -> bool {
        (b.null || !a.null) && self.is_heap(a.heap, b.heap)
    }

    /// Whether an `a` can be used where a `b` is wanted.
    pub fn is(&self, a: Ty, b: Ty) -> bool {
        match (a, b) {
            (Ty::Ref(x), Ty::Ref(y)) => x == y || self.is_ref(x, y),
            (Ty::Bottom, _) => true,
            _ => a == b,
        }
    }

    pub fn are(&self, a: &[Ty], b: &[Ty]) -> bool {
        a.len() == b.len() && a.iter().zip(b).all(|(a, b)| self.is(*a, *b))
    }

    /// The topmost type of what a reference may refer to.
    pub fn top(&self, h: Heap) -> Heap {
        use Heap::*;
        match h {
            Func | NoFunc => Func,
            Extern | NoExtern => Extern,
            Exn | NoExn => Exn,
            Type(n) if matches!(self.comp(n), Comp::Func(_)) => Func,
            _ => Any,
        }
    }

    fn is_field(&self, a: &Field, b: &Field) -> bool {
        if a.mutable != b.mutable {
            return false;
        }
        match (a.ty, b.ty) {
            (Storage::Val(x), Storage::Val(y)) if !a.mutable => self.is(x, y),
            (Storage::Val(x), Storage::Val(y)) => self.is(x, y) && self.is(y, x),
            (x, y) => x == y,
        }
    }

    /// Whether `a` keeps the promise to be a subtype of what it says.
    pub fn keeps(&self, n: u32) -> bool {
        let d = &self.all[n as usize].def;
        let Some(sup) = d.sup else { return true };
        let up = &self.all[sup as usize].def;
        if up.fin {
            return false;
        }
        match (&d.comp, &up.comp) {
            (Comp::Func(a), Comp::Func(b)) => {
                self.are(&b.params, &a.params) && self.are(&a.results, &b.results)
            }
            (Comp::Struct(a), Comp::Struct(b)) => {
                a.len() >= b.len() && a.iter().zip(b.iter()).all(|(a, b)| self.is_field(a, b))
            }
            (Comp::Array(a), Comp::Array(b)) => self.is_field(a, b),
            _ => false,
        }
    }

    pub fn show(&self, t: Ty) -> String {
        let name = |h: Heap| {
            match h {
                Heap::Type(n) => return format!("(type {n})"),
                Heap::Func => "func",
                Heap::NoFunc => "nofunc",
                Heap::Extern => "extern",
                Heap::NoExtern => "noextern",
                Heap::Any => "any",
                Heap::Eq => "eq",
                Heap::I31 => "i31",
                Heap::Struct => "struct",
                Heap::Array => "array",
                Heap::None => "none",
                Heap::Exn => "exn",
                Heap::NoExn => "noexn",
                Heap::Bottom => "anything",
            }
            .to_string()
        };
        match t {
            Ty::I32 => "i32".into(),
            Ty::I64 => "i64".into(),
            Ty::F32 => "f32".into(),
            Ty::F64 => "f64".into(),
            Ty::V128 => "v128".into(),
            Ty::Bottom => "anything".into(),
            Ty::Ref(Ref {
                null: true,
                heap: h @ (Heap::Func | Heap::Extern | Heap::Any | Heap::Eq | Heap::Exn),
            }) => name(h) + "ref",
            Ty::Ref(r) => format!(
                "(ref {}{})",
                if r.null { "null " } else { "" },
                name(r.heap)
            ),
        }
    }
}
