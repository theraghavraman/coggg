//! Where things are in memory. Rust says so for the fields of the engine's
//! own types; for those of its library it is found out when the engine
//! starts, by looking at some.

use super::{CodeJit, Jit};
use crate::code::{Code, Proto};
use crate::heap::*;
use crate::string::JsStr;
use crate::value::*;
use crate::vm::*;
use std::cell::OnceCell;
use std::mem::{offset_of, size_of, transmute_copy, MaybeUninit};
use std::rc::Rc;
use std::sync::OnceLock;

/// What the first word of a [`Value`] says.
pub mod tag {
    pub const UNDEFINED: i32 = 0;
    pub const NULL: i32 = 1;
    pub const BOOL: i32 = 2;
    pub const NUM: i32 = 3;
    pub const OBJ: i32 = 4;
    pub const EMPTY: i32 = 6;
    /// From here on, values point to something that counts its users.
    pub const STR: i32 = 8;
}

/// The three words of a list.
#[derive(Clone, Copy, PartialEq, Debug)]
struct List {
    ptr: i32,
    cap: i32,
    len: i32,
}

/// What is counted begins with the count; the thing itself is behind it.
pub const COUNTED: usize = 16;

static LIST: OnceLock<Option<List>> = OnceLock::new();

fn list() -> List {
    LIST.get().copied().flatten().unwrap_or(List {
        ptr: 0,
        cap: 0,
        len: 0,
    })
}

fn words<T, const N: usize>(v: &T) -> Option<[usize; N]> {
    if size_of::<T>() != N * 8 {
        return None;
    }
    let mut w = [MaybeUninit::<usize>::uninit(); N];
    // SAFETY: `v` has `N` words, all of them set: it is only used for types
    // without gaps.
    unsafe {
        std::ptr::copy_nonoverlapping((v as *const T).cast(), w.as_mut_ptr(), N);
        Some(w.map(|x| x.assume_init()))
    }
}

/// Find out how a list looks.
fn look<T>(make: impl Fn() -> T) -> Option<List> {
    let mut v = Vec::with_capacity(7);
    v.extend([make(), make(), make()]);
    let w = words::<_, 3>(&v)?;
    let find = |x: usize| {
        let mut all = (0..3).filter(|i| w[*i] == x);
        let first = all.next()?;
        all.next().is_none().then_some(first as i32 * 8)
    };
    Some(List {
        ptr: find(v.as_ptr() as usize)?,
        cap: find(v.capacity())?,
        len: find(3)?,
    })
}

/// Whether everything is as machine code expects it.
pub fn known() -> Option<()> {
    (*LIST.get_or_init(find_out)).map(|_| ())
}

fn find_out() -> Option<List> {
    let l = look(|| Value::Undefined)?;
    let same = look(|| 1u8)? == l
        && look(Obj::default)? == l
        && look(Env::default)? == l
        && look(Frame::default)? == l
        && look(|| (crate::names::LENGTH, Value::Undefined, false))? == l;
    let sizes = size_of::<Obj>() == OBJ_SIZE
        && size_of::<Kind>() == 16
        && size_of::<Env>() == 32
        && size_of::<Value>() == 16;
    // Values, word by word.
    let first = |v: &Value| words::<_, 2>(v).map(|w| w[0] as i32);
    let s = JsStr::from("text");
    let (text, held) = (Value::Str(s.clone()), Rc::new(5u64));
    let tags = [
        (Value::Undefined, tag::UNDEFINED),
        (Value::Null, tag::NULL),
        (Value::Empty, tag::EMPTY),
        (Value::Obj(ObjId(0x1234_5678)), tag::OBJ),
        (Value::Num(1.5), tag::NUM),
        (Value::Bool(true), tag::BOOL),
    ]
    .iter()
    .all(|(v, t)| tag_of(v) == *t)
        && first(&text)? == tag::STR
        && tag_of(&Value::Big(Rc::default())) > tag::STR
        && words::<_, 2>(&Value::Num(1.5))?[1] == 1.5f64.to_bits() as usize
        && half(&Value::Obj(ObjId(0x1234_5678))) == 0x1234_5678
        && words::<_, 2>(&text)?[1] == words::<_, 1>(&s)?[0];
    // Counted things.
    let at = words::<_, 1>(&held)?[0];
    let other = held.clone();
    // SAFETY: that is where `Rc` keeps its two counts, both of which are set;
    // if not, it is still within what it has.
    let count = unsafe { *(at as *const usize) };
    let counted = Rc::as_ptr(&other) as usize == at + COUNTED && count == 2;
    let made = OnceCell::from(held.clone());
    let cell = words::<_, 1>(&made)?[0] == at
        && words::<_, 1>(&OnceCell::<Rc<Code>>::new())?[0] == 0
        && size_of::<OnceCell<Rc<Code>>>() == 8;
    // A number that may be missing, and kinds of objects.
    let maybe = words::<_, 2>(&Some(77usize))? == [1, 77];
    let none = [None::<usize>, None].iter().all(|x| {
        let p = (x as *const Option<usize>).cast::<u32>();
        // SAFETY: the first word says whether there is a number.
        unsafe { *p == 0 }
    });
    let target = [Some(ObjId(7))]
        .iter()
        .all(|x| words::<_, 1>(x) == Some([7 << 32 | 1]));
    let kinds = kind(&Kind::Function(Box::new(closure()))) == KIND_FUNCTION
        && kind(&Kind::Typed(Box::new(typed()))) == KIND_TYPED
        && kind(&Kind::Buffer(Box::default())) == KIND_BUFFER;
    let elems = Elem::ALL
        .iter()
        .all(|e| words_u8(e) == *e as u8 && size_of::<Elem>() == 1);
    let ids = size_of::<EnvId>() == 4 && size_of::<ObjId>() == 4;
    let more = size_of::<Option<Box<More>>>() == 8 && words::<_, 1>(&None::<Box<More>>)? == [0];
    (same
        && sizes
        && tags
        && counted
        && cell
        && maybe
        && none
        && target
        && kinds
        && elems
        && ids
        && more)
        .then_some(l)
}

fn tag_of(v: &Value) -> i32 {
    // SAFETY: a value begins with a word that says what it is.
    unsafe { *(v as *const Value).cast::<u64>() as i32 }
}
fn half(v: &Value) -> u32 {
    // SAFETY: only asked of an object, whose number is there.
    unsafe { *(v as *const Value).cast::<u32>().add(2) }
}
fn kind(k: &Kind) -> u8 {
    // SAFETY: `Kind` is declared to begin with a byte that says which it is.
    unsafe { *(k as *const Kind).cast::<u8>() }
}
fn words_u8(e: &Elem) -> u8 {
    // SAFETY: `Elem` is declared to be one byte.
    unsafe { *(e as *const Elem).cast::<u8>() }
}
fn typed() -> Typed {
    Typed {
        buffer: ObjId(0),
        elem: Elem::U8,
        offset: 0,
        length: None,
    }
}
fn closure() -> Closure {
    Closure {
        proto: Rc::new(Proto::empty()),
        env: EnvId(0),
        home: None,
        fields: None,
        made: Made::UNKNOWN,
    }
}

pub const OBJ_SIZE: usize = 80;
pub const OBJ_SHAPE: i32 = offset_of!(Obj, shape) as i32;
pub const OBJ_FLAGS: i32 = offset_of!(Obj, flags) as i32;
pub const OBJ_KIND: i32 = offset_of!(Obj, kind) as i32;
pub const ENV_PARENT: i32 = offset_of!(Env, parent) as i32;
pub const FRAME_SIZE: i32 = size_of::<Frame>() as i32;
pub const LEXICAL_SIZE: i32 = size_of::<(crate::string::Atom, Value, bool)>() as i32;
pub const LEXICAL_VALUE: i32 = offset_of!((crate::string::Atom, Value, bool), 1) as i32;

macro_rules! places {
    ($($n:ident = $e:expr;)*) => {
        $(pub fn $n() -> i32 { ($e) as i32 })*
    };
}
places! {
    obj_slots = offset_of!(Obj, slots) as i32 + list().ptr;
    obj_slots_len = offset_of!(Obj, slots) as i32 + list().len;
    obj_slots_cap = offset_of!(Obj, slots) as i32 + list().cap;
    obj_elems = offset_of!(Obj, elems) as i32 + list().ptr;
    obj_elems_len = offset_of!(Obj, elems) as i32 + list().len;
    env_vals = offset_of!(Env, vals) as i32 + list().ptr;
    typed_elem = offset_of!(Typed, elem);
    typed_length = offset_of!(Typed, length);
    typed_buffer = offset_of!(Typed, buffer);
    typed_offset = offset_of!(Typed, offset);
    buffer_max = offset_of!(Buffer, max);
    buffer_gone = offset_of!(Buffer, detached);
    buffer_len = offset_of!(Buffer, data) as i32 + list().len;
    buffer_data = offset_of!(Buffer, data) as i32 + list().ptr;
    text_length = COUNTED + JsStr::LENGTH_AT;
    closure_proto = offset_of!(Closure, proto);
    closure_env = offset_of!(Closure, env);
    proto_code = COUNTED + offset_of!(Proto, code);
    code_how = COUNTED + offset_of!(Code, jit) + offset_of!(CodeJit, how);
    code_entry = COUNTED + offset_of!(Code, jit) + offset_of!(CodeJit, entry);
    frame_code = offset_of!(Frame, code);
    frame_more = offset_of!(Frame, more);
    frame_back = offset_of!(Frame, back);
    frame_pc = offset_of!(Frame, pc);
    frame_base = offset_of!(Frame, base);
    frame_env = offset_of!(Frame, env);
    frame_func = offset_of!(Frame, func);
    frame_target = offset_of!(Frame, target);
    frame_argc = offset_of!(Frame, argc);
    frame_ret = offset_of!(Frame, ret);
    vm_fuel = offset_of!(Vm, fuel);
    vm_bytes = offset_of!(Vm, heap) + offset_of!(Heap, bytes);
    vm_epoch = offset_of!(Vm, heap) + offset_of!(Heap, epoch);
    vm_objs = (offset_of!(Vm, heap) + offset_of!(Heap, objs)) as i32 + list().ptr;
    vm_envs = (offset_of!(Vm, heap) + offset_of!(Heap, envs)) as i32 + list().ptr;
    vm_lexical = offset_of!(Vm, lexical) as i32 + list().ptr;
    vm_lexical_len = offset_of!(Vm, lexical) as i32 + list().len;
    vm_frames_len = offset_of!(Vm, frames) + Frames::LEN_AT;
    jit_regs = offset_of!(Vm, jit) + offset_of!(Jit, regs);
    jit_frame = offset_of!(Vm, jit) + offset_of!(Jit, frame);
    jit_last_frame = offset_of!(Vm, jit) + offset_of!(Jit, last_frame);
    jit_last_regs = offset_of!(Vm, jit) + offset_of!(Jit, last_regs);
    jit_go = offset_of!(Vm, jit) + offset_of!(Jit, go);
    jit_spare = offset_of!(Vm, jit) + offset_of!(Jit, spare);
    jit_version = offset_of!(Vm, jit) + offset_of!(Jit, version);
}

/// Where a string points to.
pub fn text_address(s: &JsStr) -> u64 {
    // SAFETY: a string is one word, as `known` has seen.
    unsafe { transmute_copy::<JsStr, u64>(s) }
}
