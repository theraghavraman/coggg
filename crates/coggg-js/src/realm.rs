//! Realms: worlds with built-in objects and global variables of their own
//! that share one memory, so that programs in one can use what is in
//! another. The page in a frame has one, and the page around it.
//!
//! What the running realm has of its own is in the [`Vm`] itself; that of
//! the others waits here. A function always runs in the realm it was made
//! in: calls look at that and change over for as long as the call takes.

use crate::heap::{HeapWorld, Kind, Marker};
use crate::string::{Atom, QuickMap};
use crate::value::{ObjId, Value};
use crate::vm::{Host, Intrinsics, Vm};

/// What a realm has of its own, while another runs.
pub struct World {
    global: ObjId,
    lexical: Vec<(Atom, Value, bool)>,
    lexical_index: QuickMap<Atom, u32>,
    intr: Intrinsics,
    heap: HeapWorld,
    arguments_shapes: [Option<(u32, Value)>; 2],
    typed_classes: Vec<ObjId>,
    internal: QuickMap<&'static str, Value>,
    regexp_epoch: u32,
    host: Option<Box<dyn Host>>,
    waiting_imports: Vec<crate::modules::Waiting>,
    js_tag: Option<ObjId>,
    known: crate::jit::KnownList,
    /// Nobody holds it but functions of its own that are still in use.
    let_go: bool,
}

impl World {
    fn new() -> World {
        World {
            global: ObjId(0),
            lexical: Vec::new(),
            lexical_index: Default::default(),
            intr: Intrinsics::none(),
            heap: HeapWorld::default(),
            arguments_shapes: [None, None],
            typed_classes: Vec::new(),
            internal: Default::default(),
            regexp_epoch: 0,
            host: None,
            waiting_imports: Vec::new(),
            js_tag: None,
            known: Default::default(),
            let_go: false,
        }
    }

    fn trace(&self, m: &mut Marker) {
        self.lexical.iter().for_each(|l| m.value(&l.1));
        m.objs.push(self.global);
        m.objs.extend(self.intr.all());
        m.objs.extend(self.heap.protos.0);
        m.objs.extend(self.typed_classes.iter());
        self.internal.values().for_each(|v| m.value(v));
        self.waiting_imports.iter().for_each(|x| x.trace(m));
        m.objs.extend(self.js_tag);
        crate::jit::trace_known(&self.known, m);
    }
}

/// All realms; nothing stands for the one that runs, and for ones that are
/// gone.
#[derive(Default)]
pub struct Worlds(Vec<Option<Box<World>>>);

impl Worlds {
    /// What the collector has to keep because of realms: of those that are
    /// held, or of one that has turned out to be in use.
    pub fn trace(&self, which: Option<u32>, m: &mut Marker) {
        match which {
            None => {
                for w in self.0.iter().flatten().filter(|w| !w.let_go) {
                    w.trace(m);
                }
            }
            Some(r) => {
                if let Some(Some(w)) = self.0.get(r as usize) {
                    if w.let_go {
                        w.trace(m);
                    }
                }
            }
        }
    }

    /// Forget those that nothing uses any more, `used` being the others.
    pub fn forget(&mut self, used: &dyn Fn(u32) -> bool) {
        for (i, w) in self.0.iter_mut().enumerate() {
            if w.as_ref().is_some_and(|w| w.let_go) && !used(i as u32) {
                *w = None;
            }
        }
    }
}

impl Vm {
    /// A new realm, with everything a program finds at the start.
    pub fn new_realm(&mut self) -> u32 {
        if self.worlds.0.is_empty() {
            self.worlds.0.push(None);
        }
        let free = (self.worlds.0.iter().enumerate())
            .position(|(i, w)| w.is_none() && i as u32 != self.realm);
        let id = free.unwrap_or(self.worlds.0.len());
        if free.is_none() {
            self.worlds.0.push(None);
        }
        self.worlds.0[id] = Some(Box::new(World::new()));
        // Setting up takes itself for the beginning of everything.
        let temps = std::mem::take(&mut self.temps);
        let native = self.in_native;
        self.in_realm(id as u32, |vm| {
            crate::builtins::setup(vm);
            vm.note_known();
        });
        self.in_native = native;
        self.temps = temps;
        id as u32
    }

    /// Do something in another realm.
    pub fn in_realm<T>(&mut self, realm: u32, f: impl FnOnce(&mut Vm) -> T) -> T {
        let from = self.realm;
        if from == realm || !self.change_to(realm) {
            return f(self);
        }
        let r = f(self);
        self.change_to(from);
        r
    }

    /// Nobody asks for the realm by its number any more. What is in it lives
    /// on for as long as something uses it.
    pub fn let_go(&mut self, realm: u32) {
        if realm == self.realm {
            self.realm_let_go = true;
        } else if let Some(Some(w)) = self.worlds.0.get_mut(realm as usize) {
            w.let_go = true;
            w.host = None;
        }
    }

    pub fn has_realm(&self, realm: u32) -> bool {
        realm == self.realm || matches!(self.worlds.0.get(realm as usize), Some(Some(_)))
    }

    fn change_to(&mut self, realm: u32) -> bool {
        let Some(mut w) = self.worlds.0.get_mut(realm as usize).and_then(|w| w.take()) else {
            return false;
        };
        use std::mem::swap;
        swap(&mut self.global, &mut w.global);
        swap(&mut self.lexical, &mut w.lexical);
        swap(&mut self.lexical_index, &mut w.lexical_index);
        swap(&mut self.intr, &mut w.intr);
        self.heap.swap_world(&mut w.heap);
        swap(&mut self.arguments_shapes, &mut w.arguments_shapes);
        swap(&mut self.typed_classes, &mut w.typed_classes);
        swap(&mut self.internal, &mut w.internal);
        swap(&mut self.regexp_epoch, &mut w.regexp_epoch);
        swap(&mut self.host, &mut w.host);
        swap(&mut self.waiting_imports, &mut w.waiting_imports);
        swap(&mut self.wasm.js_tag, &mut w.js_tag);
        self.jit.swap_known(&mut w.known);
        swap(&mut self.realm_let_go, &mut w.let_go);
        self.worlds.0[self.realm as usize] = Some(w);
        self.realm = realm;
        true
    }

    /// The realm of whoever called the function that runs.
    pub(crate) fn caller_realm(&self) -> u32 {
        let (frames, realm) = self.abroad;
        if frames == self.frames.len() && self.has_realm(realm) {
            realm
        } else {
            self.realm
        }
    }

    /// `new f` for a function of another realm, which gets to know that.
    pub(crate) fn construct_abroad<T>(&mut self, realm: u32, f: impl FnOnce(&mut Vm) -> T) -> T {
        let new = (self.frames.len() + 1, self.realm);
        let was = std::mem::replace(&mut self.abroad, new);
        let r = self.in_realm(realm, f);
        self.abroad = was;
        r
    }

    /// Whether this is the `Array` of another realm.
    pub fn is_foreign_array(&self, f: ObjId) -> bool {
        let world = self.worlds.0.get(self.realm_of(f) as usize);
        matches!(world, Some(Some(w)) if w.intr.array == f)
    }

    /// The realm of a function, or of what is behind a proxy.
    pub fn realm_of(&self, f: ObjId) -> u32 {
        let mut at = f;
        loop {
            at = match &self.heap.obj(at).kind {
                Kind::Function(c) => return c.proto.realm.get(),
                Kind::Native(x) => return x.realm,
                Kind::Bound(b) => b.target,
                Kind::Proxy(p) => match p.both {
                    Some((t, _)) => t,
                    None => return self.realm,
                },
                _ => return self.realm,
            };
        }
    }
}
