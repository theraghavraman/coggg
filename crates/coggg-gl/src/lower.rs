//! From the tree of a shader to steps. Functions are put in where they are
//! called. A variable has no place of its own: it is known for each of its
//! values which column it is in now. Where only some of the 64 go on, a
//! mask says which, and what is set takes the new value for these alone.

use crate::build::{f, Build, Mark};
use crate::ir::*;
use crate::lex::{read, wrong, Wrong};
use crate::parse::*;
use crate::ty::*;
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Stage {
    Vertex,
    Fragment,
}

pub(crate) type Res<X> = Result<X, Wrong>;

/// A value: its type, and the column of each part.
#[derive(Clone, Debug)]
pub(crate) struct V {
    pub ty: Ty,
    pub c: Vec<Col>,
}

struct Var {
    ty: Ty,
    now: Arc<Vec<Col>>,
    /// Who was there when it began: nobody else will ever read it.
    born: Col,
    fixed: bool,
}

/// Something that can be set: parts of a variable, or one of several, each
/// with who means it.
struct Place {
    var: usize,
    ty: Ty,
    ways: Vec<(Option<Col>, Vec<u32>)>,
}

struct Frame {
    scopes: usize,
    ret: usize,
    value: usize,
    /// `break` and `continue` of the loops and switches it is in.
    ways_out: Vec<(usize, usize)>,
}

pub(crate) struct Lower {
    pub b: Build,
    pub stage: Stage,
    pub version: u32,
    funcs: HashMap<Name, Vec<Arc<Func>>>,
    structs: HashMap<Name, Arc<Struct>>,
    vars: Vec<Var>,
    scopes: Vec<HashMap<Name, usize>>,
    pub mask: Col,
    frames: Vec<Frame>,
    calls: Vec<Name>,
    killed: usize,
    inputs: u32,
    code: Code,
}

/// Most steps a shader may come to.
const MOST_STEPS: usize = 60_000;
/// A loop is written out if that comes to no more steps than this.
const MOST_WRITTEN_OUT: usize = 6000;
/// Parts longer than this are worth a jump when nobody wants them.
const LONG: usize = 16;

struct Saved {
    now: Vec<Arc<Vec<Col>>>,
    mark: Mark,
    mask: Col,
}

pub fn compile(text: &str, stage: Stage) -> Res<Code> {
    let tree = parse(read(text)?)?;
    let mut b = Build::new();
    let mask = b.yes();
    let mut l = Lower {
        b,
        stage,
        version: tree.version,
        funcs: HashMap::new(),
        structs: tree.structs.clone(),
        vars: Vec::new(),
        scopes: vec![HashMap::new()],
        mask,
        frames: Vec::new(),
        calls: Vec::new(),
        killed: 0,
        inputs: 0,
        code: Code {
            version: tree.version,
            ..Default::default()
        },
    };
    l.shader(tree)?;
    let Lower {
        b,
        inputs,
        mut code,
        ..
    } = l;
    let mut done = Code::default();
    // An input that nothing comes of isn't one; its value may still go
    // straight to an output.
    let mut straight = Vec::new();
    for c in code
        .outputs
        .iter()
        .flat_map(|p| &p.cols)
        .chain(&code.position)
        .chain(code.depth.iter())
        .chain(code.size.iter())
    {
        straight.push(*c);
    }
    let own: Vec<Vec<Col>> = code.inputs.iter().map(|p| p.cols.clone()).collect();
    {
        let c = &mut code;
        b.finish(inputs, &mut done, &mut |f| {
            let ports = c.outputs.iter_mut().chain(&mut c.inputs);
            ports.flat_map(|p| &mut p.cols).for_each(&mut *f);
            let more = c
                .position
                .iter_mut()
                .chain(&mut c.frag_coord)
                .chain(&mut c.point);
            let single = [
                &mut c.size,
                &mut c.depth,
                &mut c.killed,
                &mut c.front,
                &mut c.vertex_id,
                &mut c.instance_id,
            ];
            more.chain(single.into_iter().flatten()).for_each(&mut *f);
        });
    }
    let mut own = own.iter();
    code.inputs.retain(|_| {
        let read =
            |c: &Col| done.read.get((c & !KIND) as usize) == Some(&true) || straight.contains(c);
        own.next().is_some_and(|cols| cols.iter().any(read))
    });
    code.before = done.before;
    code.ops = done.ops;
    code.tex = done.tex;
    code.tables = done.tables;
    code.consts = done.consts;
    code.uniform_cols = done.uniform_cols;
    code.columns = done.columns;
    code.settled = done.settled;
    Ok(code)
}

fn part_of(n: &str) -> Option<Vec<u32>> {
    for set in ["xyzw", "rgba", "stpq"] {
        let all: Option<Vec<u32>> = n.chars().map(|c| set.find(c).map(|i| i as u32)).collect();
        if all.is_some() && n.len() <= 4 {
            return all;
        }
    }
    None
}

impl Lower {
    // ------------------------------------------------------------ the whole

    fn shader(&mut self, tree: Tree) -> Res<()> {
        self.known_names();
        let es3 = tree.version == 300;
        // Uniforms first, so that their numbers are the first.
        let mut seen: HashMap<Name, ()> = HashMap::new();
        for t in &tree.tops {
            match t {
                Top::Global(g) if g.decl.way == Way::Uniform => {
                    let ty = self.sized(&g.decl)?;
                    if seen.insert(g.decl.name.clone(), ()).is_some() {
                        continue;
                    }
                    let at = self.code.uniform_size as u32;
                    self.uniforms(&g.decl.name, &ty, at);
                    let v = self.uniform_value(ty);
                    self.declare(&g.decl.name, v, true);
                }
                Top::Global(g) if g.decl.way == Way::Const => {
                    // Sizes may need it.
                    let v = self.initial(&g.decl)?;
                    self.declare(&g.decl.name, v, true);
                }
                Top::Block(bl) => self.block(bl)?,
                _ => {}
            }
        }
        for t in tree.tops {
            match t {
                Top::Func(f) => {
                    let all = self.funcs.entry(f.name.clone()).or_default();
                    all.push(f);
                }
                Top::Global(g) => self.global(g, es3)?,
                Top::Block(_) => {}
            }
        }
        let no = self.b.no();
        self.killed = self.variable(BOOL, vec![no]);
        let Some(main) = self.funcs.get("main").and_then(|f| f.first()).cloned() else {
            return wrong(0, "'main' : function not defined");
        };
        self.call(&main, Vec::new(), Vec::new(), 0)?;
        let mut outs = std::mem::take(&mut self.code.outputs);
        for o in &mut outs {
            // It was only noted which variable it is.
            o.cols = self.vars[o.cols[0] as usize].now.to_vec();
        }
        if self.stage == Stage::Vertex {
            self.code.position = self.named("gl_Position");
            self.code.size = self.named("gl_PointSize").first().copied();
        } else {
            if !es3 {
                let color = self.named("gl_FragColor");
                let data = self.named("gl_FragData");
                let used = |c: &[Col], b: &Build| c.iter().any(|c| b.known(*c) != Some(0));
                if used(&data, &self.b) {
                    for (i, c) in data.chunks(4).enumerate() {
                        outs.push(port("gl_FragData", Some(i as u32), c.to_vec()));
                    }
                } else {
                    outs.push(port("gl_FragColor", Some(0), color));
                }
            }
            let d = self.named("gl_FragDepth");
            self.code.depth = d
                .first()
                .copied()
                .filter(|d| self.b.known(*d) != Some(f(-1.0)));
            let k = self.vars[self.killed].now[0];
            self.code.killed = (self.b.known(k) != Some(0)).then_some(k);
        }
        self.code.outputs = outs;
        Ok(())
    }

    fn named(&self, n: &str) -> Vec<Col> {
        match self.scopes[0].get(n) {
            Some(v) => self.vars[*v].now.to_vec(),
            None => Vec::new(),
        }
    }

    fn input(&mut self, n: usize) -> Vec<Col> {
        let from = self.inputs;
        self.inputs += n as u32;
        (from..self.inputs).map(|i| INPUT | i).collect()
    }

    fn known_names(&mut self) {
        let es3 = self.version == 300;
        let zero = self.b.no();
        let one = self.b.float(1.0);
        let v4 = Ty::Vec(B::Float, 4);
        if self.stage == Stage::Vertex {
            self.global_var("gl_Position", v4, vec![zero; 4]);
            self.global_var("gl_PointSize", FLOAT, vec![one]);
            if es3 {
                for (n, vertex) in [("gl_VertexID", true), ("gl_InstanceID", false)] {
                    let c = self.input(1);
                    let at = if vertex {
                        &mut self.code.vertex_id
                    } else {
                        &mut self.code.instance_id
                    };
                    *at = Some(c[0]);
                    self.declare(n, V { ty: INT, c }, true);
                }
            }
        } else {
            let c = self.input(4);
            self.code.frag_coord = c.clone();
            self.declare("gl_FragCoord", V { ty: v4.clone(), c }, true);
            let c = self.input(1);
            self.code.front = Some(c[0]);
            self.declare("gl_FrontFacing", V { ty: BOOL, c }, true);
            let c = self.input(2);
            self.code.point = c.clone();
            let ty = Ty::Vec(B::Float, 2);
            self.declare("gl_PointCoord", V { ty, c }, true);
            let none = self.b.float(-1.0);
            self.global_var("gl_FragDepth", FLOAT, vec![none]);
            if !es3 {
                let d = self.scopes[0]["gl_FragDepth"];
                self.scopes[0].insert("gl_FragDepthEXT".into(), d);
                self.global_var("gl_FragColor", v4.clone(), vec![zero; 4]);
                self.global_var("gl_FragData", Ty::Array(Arc::new(v4), 8), vec![zero; 32]);
            }
        }
        for (n, v) in [
            ("gl_MaxVertexAttribs", 16),
            ("gl_MaxVertexUniformVectors", 1024),
            ("gl_MaxVaryingVectors", 16),
            ("gl_MaxVertexTextureImageUnits", 16),
            ("gl_MaxCombinedTextureImageUnits", 32),
            ("gl_MaxTextureImageUnits", 16),
            ("gl_MaxFragmentUniformVectors", 1024),
            ("gl_MaxDrawBuffers", 8),
        ] {
            let c = vec![self.b.constant(v)];
            self.declare(n, V { ty: INT, c }, true);
        }
    }

    fn global_var(&mut self, n: &str, ty: Ty, c: Vec<Col>) {
        self.declare(n, V { ty, c }, false);
    }

    fn uniform_value(&mut self, ty: Ty) -> V {
        let c = (0..ty.size()).map(|_| self.b.uniform()).collect::<Vec<_>>();
        self.code.uniform_size += c.len();
        V { ty, c }
    }

    /// Note a uniform under its name, or each member of a structure.
    fn uniforms(&mut self, name: &str, ty: &Ty, at: u32) {
        match ty {
            Ty::Struct(s) => {
                let mut at = at;
                for (n, t) in &s.fields {
                    self.uniforms(&format!("{name}.{n}"), t, at);
                    at += t.size() as u32;
                }
            }
            Ty::Array(t, n) if matches!(**t, Ty::Struct(_) | Ty::Array(..)) => {
                for i in 0..*n {
                    let at = at + (i * t.size()) as u32;
                    self.uniforms(&format!("{name}[{i}]"), t, at);
                }
            }
            _ => self.code.uniforms.push(Uniform {
                name: name.to_string(),
                ty: ty.clone(),
                at,
                block: None,
            }),
        }
    }

    /// The same for a block, as `std140` puts them. Returns where the next
    /// may begin.
    fn in_block(
        &mut self,
        name: &str,
        ty: &Ty,
        at: u32,
        (which, from, rows): (usize, u32, bool),
    ) -> u32 {
        let up = |v: u32, to: u32| v.div_ceil(to) * to;
        match ty {
            Ty::Struct(s) => {
                let (mut at, mut from) = (at, up(from, 16));
                for (n, t) in &s.fields {
                    from = self.in_block(&format!("{name}.{n}"), t, at, (which, from, rows));
                    at += t.size() as u32;
                }
                up(from, 16)
            }
            Ty::Array(t, n) if matches!(**t, Ty::Struct(_) | Ty::Array(..)) => {
                let mut from = from;
                for i in 0..*n {
                    let at = at + (i * t.size()) as u32;
                    from = self.in_block(&format!("{name}[{i}]"), t, at, (which, from, rows));
                }
                from
            }
            _ => {
                let (one, n) = match ty {
                    Ty::Array(t, n) => (&**t, *n as u32),
                    t => (t, 0),
                };
                let (align, size, lines) = match one {
                    Ty::Vec(_, 1) => (4, 4, 0),
                    Ty::Vec(_, 2) => (8, 8, 0),
                    Ty::Vec(_, 3) => (16, 12, 0),
                    Ty::Mat(c, r) => (16, 16 * if rows { *r } else { *c } as u32, 16),
                    _ => (16, 16, 0),
                };
                let align = if n > 0 { 16 } else { align };
                let from = up(from, align);
                let step = up(size, 16);
                self.code.uniforms.push(Uniform {
                    name: name.to_string(),
                    ty: ty.clone(),
                    at,
                    block: Some((which, from, step, lines, rows)),
                });
                from + if n > 0 { step * n } else { size }
            }
        }
    }

    fn block(&mut self, bl: &Block) -> Res<()> {
        let mut n = None;
        for s in &bl.sizes {
            n = Some(self.size_of(s, bl.line)?);
        }
        let mut fields = Vec::new();
        for (d, rows) in &bl.fields {
            fields.push((d.name.clone(), self.sized(d)?, *rows));
        }
        let ty = Ty::Struct(Arc::new(Struct {
            name: bl.name.clone(),
            fields: fields.iter().map(|x| (x.0.clone(), x.1.clone())).collect(),
        }));
        let whole = match n {
            Some(n) => Ty::Array(Arc::new(ty.clone()), n),
            None => ty.clone(),
        };
        for i in 0..n.unwrap_or(1) {
            let which = self.code.blocks.len();
            let mut from = 0;
            let mut at = (self.code.uniform_size + i * ty.size()) as u32;
            for (name, t, rows) in &fields {
                let name = match &bl.instance {
                    Some(_) => format!("{}.{name}", bl.name),
                    None => name.to_string(),
                };
                from = self.in_block(&name, t, at, (which, from, *rows));
                at += t.size() as u32;
            }
            self.code.blocks.push(UniformBlock {
                name: match n {
                    Some(_) => format!("{}[{i}]", bl.name),
                    None => bl.name.to_string(),
                },
                size: from.div_ceil(16) * 16,
            });
        }
        let v = self.uniform_value(whole);
        match &bl.instance {
            Some(n) => {
                self.declare(n, v, true);
            }
            None => {
                let mut at = 0;
                for (name, t, _) in fields {
                    let c = v.c[at..at + t.size()].to_vec();
                    at += c.len();
                    self.declare(&name, V { ty: t, c }, true);
                }
            }
        }
        Ok(())
    }

    fn global(&mut self, g: Global, es3: bool) -> Res<()> {
        let vertex = self.stage == Stage::Vertex;
        let way = match g.decl.way {
            Way::Attribute => Way::In,
            Way::Varying if vertex => Way::Out,
            Way::Varying => Way::In,
            w => w,
        };
        let ty = match way {
            Way::Uniform | Way::Const => return Ok(()),
            _ => self.sized(&g.decl)?,
        };
        let name = &g.decl.name;
        match way {
            Way::In => {
                let c = self.input(ty.size());
                self.code.inputs.push(Port {
                    name: name.to_string(),
                    ty: ty.clone(),
                    location: g.layout.location.filter(|_| vertex),
                    flat: g.flat
                        || !matches!(ty.base(), Some(B::Float)) && !matches!(ty, Ty::Array(..)),
                    cols: c.clone(),
                });
                self.declare(name, V { ty, c }, true);
            }
            Way::Out => {
                let zero = self.b.no();
                let c = vec![zero; ty.size()];
                let ty2 = ty.clone();
                let var = self.declare(name, V { ty, c }, false);
                if !vertex && !es3 {
                    return wrong(g.decl.line, format!("'{name}' : syntax error"));
                }
                self.code.outputs.push(Port {
                    name: name.to_string(),
                    ty: ty2,
                    location: g.layout.location,
                    flat: g.flat,
                    cols: vec![var as u32],
                });
            }
            _ => {
                let v = if g.decl.init.is_some() {
                    self.initial(&g.decl)?
                } else {
                    let zero = self.b.no();
                    let c = vec![zero; ty.size()];
                    V { ty, c }
                };
                self.declare(name, v, false);
            }
        }
        Ok(())
    }

    // ------------------------------------------------------- names and types

    fn variable(&mut self, ty: Ty, c: Vec<Col>) -> usize {
        self.vars.push(Var {
            ty,
            now: Arc::new(c),
            born: self.mask,
            fixed: false,
        });
        self.vars.len() - 1
    }

    fn declare(&mut self, n: &str, v: V, fixed: bool) -> usize {
        let i = self.variable(v.ty, v.c);
        self.vars[i].fixed = fixed;
        if let Some(s) = self.scopes.last_mut() {
            s.insert(n.into(), i);
        }
        i
    }

    fn find(&self, n: &str) -> Option<usize> {
        let from = self.frames.last().map_or(1, |f| f.scopes);
        let own = self.scopes[from.min(self.scopes.len())..].iter().rev();
        own.chain(&self.scopes[..1]).find_map(|s| s.get(n)).copied()
    }

    fn size_of(&mut self, s: &Option<Ex>, line: u32) -> Res<usize> {
        let Some(e) = s else {
            return wrong(line, "an array needs a size");
        };
        let v = self.expr(e)?;
        match v.c.first().and_then(|c| self.b.known(*c)) {
            Some(n) if (1..=MOST_VALUES as u32).contains(&n) && v.ty.is_scalar() => Ok(n as usize),
            _ => wrong(
                line,
                "array size must be a constant integer expression, and positive",
            ),
        }
    }

    fn sized(&mut self, d: &Decl) -> Res<Ty> {
        let mut ty = d.ty.clone();
        for s in d.sizes.iter().rev() {
            let n = match (s, &d.init) {
                // `float a[] = float[](…)`
                (None, Some(i)) => match &i.e {
                    E::Array(_, _, all) => all.len(),
                    _ => return wrong(d.line, "an array needs a size"),
                },
                _ => self.size_of(s, d.line)?,
            };
            if ty.size().saturating_mul(n) > MOST_VALUES {
                return wrong(d.line, "an array is too large");
            }
            ty = Ty::Array(Arc::new(ty), n);
        }
        Ok(ty)
    }

    fn initial(&mut self, d: &Decl) -> Res<V> {
        let ty = self.sized(d)?;
        let Some(i) = &d.init else {
            // Whatever it holds: nothing, here.
            let zero = self.b.no();
            let c = vec![zero; ty.size()];
            return Ok(V { ty, c });
        };
        let v = self.expr(i)?;
        if v.ty != ty {
            return wrong(
                d.line,
                format!("'=' : cannot convert from '{}' to '{ty}'", v.ty),
            );
        }
        Ok(v)
    }

    // ------------------------------------------------------------ statements

    fn dead(&self) -> bool {
        self.b.known(self.mask) == Some(0)
    }

    fn save(&self) -> Saved {
        Saved {
            now: self.vars.iter().map(|v| v.now.clone()).collect(),
            mark: self.b.mark(),
            mask: self.mask,
        }
    }

    fn restore(&mut self, s: &Saved) {
        self.vars.truncate(s.now.len());
        for (v, n) in self.vars.iter_mut().zip(&s.now) {
            v.now = n.clone();
        }
        self.b.undo(s.mark);
        self.mask = s.mask;
    }

    /// Those parts of variables that are in another column than before.
    fn moved(&self, s: &[Arc<Vec<Col>>]) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        for (v, old) in s.iter().enumerate() {
            let now = &self.vars[v].now;
            if !Arc::ptr_eq(now, old) {
                let all = now.iter().zip(old.iter()).enumerate();
                out.extend(all.filter(|(_, (a, b))| a != b).map(|(i, _)| (v, i)));
            }
        }
        out
    }

    fn set_col(&mut self, (v, i): (usize, usize), c: Col) {
        if self.vars[v].now[i] != c {
            Arc::make_mut(&mut self.vars[v].now)[i] = c;
        }
    }

    /// Do something for those in `mask` only, and jump over it if there are
    /// none.
    fn only(&mut self, mask: Col, what: &mut dyn FnMut(&mut Lower) -> Res<()>) -> Res<()> {
        if self.b.known(mask) == Some(0) {
            return Ok(());
        }
        let before = self.save();
        self.mask = mask;
        what(self)?;
        self.mask = before.mask;
        let new = self.b.since(before.mark);
        let long = new.len() > LONG || new.iter().any(|o| matches!(o.k, K::Tex | K::Label));
        if !long || self.b.known(mask).is_some() {
            return Ok(());
        }
        let end = self.b.label();
        let (mut first, mut last) = (Vec::new(), Vec::new());
        for (v, i) in self.moved(&before.now) {
            let home = self.b.temp();
            first.push(Op {
                k: K::Mov,
                d: home,
                a: before.now[v][i],
                b: 0,
                c: 0,
            });
            last.push((home, self.vars[v].now[i]));
            self.set_col((v, i), home);
        }
        let zero = self.b.no();
        for o in &mut first {
            (o.b, o.c) = (zero, zero);
        }
        first.push(Op {
            k: K::JumpNone,
            d: zero,
            a: mask,
            b: end,
            c: zero,
        });
        self.b.insert(before.mark, first);
        for (home, c) in last {
            self.b.mov(home, c);
        }
        self.b.push(K::Label, zero, end, zero);
        self.b.forget(before.mark);
        Ok(())
    }

    /// Of `outer`, those who are still there: not returned, broken off …
    fn left(&mut self, outer: Col) -> Col {
        let mut m = outer;
        let mut gone = vec![self.killed];
        if let Some(f) = self.frames.last() {
            gone.push(f.ret);
            if let Some((b, c)) = f.ways_out.last() {
                gone.extend([*b, *c]);
            }
        }
        for g in gone {
            let c = self.vars[g].now[0];
            m = self.b.bi(K::AndNot, m, c);
        }
        m
    }

    fn leave(&mut self, how: usize) {
        let (c, m) = (self.vars[how].now[0], self.mask);
        let c = self.b.bi(K::Or, c, m);
        self.set_col((how, 0), c);
        self.mask = self.b.no();
    }

    fn block_of(&mut self, all: &[Stmt]) -> Res<()> {
        self.scopes.push(HashMap::new());
        let outer = self.mask;
        let mut r = Ok(());
        for s in all {
            r = self.stmt(s);
            if r.is_err() {
                break;
            }
            self.mask = self.left(outer);
            if self.dead() {
                break;
            }
        }
        self.scopes.pop();
        self.mask = outer;
        r
    }

    fn stmt(&mut self, s: &Stmt) -> Res<()> {
        if self.b.ops.len() > MOST_STEPS {
            return wrong(s.line, "the shader is too long");
        }
        match &s.s {
            S::Block(all) => return self.block_of(all),
            S::Decl(all) => {
                for d in all {
                    let v = self.initial(d)?;
                    self.declare(&d.name, v, d.way == Way::Const);
                }
            }
            S::Expr(e) => {
                self.expr(e)?;
            }
            S::If(c, a, b) => {
                let c = self.truth(c)?;
                let outer = self.mask;
                let m = self.b.bi(K::And, outer, c);
                self.only(m, &mut |l| l.block_of(std::slice::from_ref(a)))?;
                if let Some(b) = b {
                    let m = self.b.bi(K::AndNot, outer, c);
                    self.only(m, &mut |l| l.block_of(std::slice::from_ref(b)))?;
                }
            }
            S::For(first, c, step, body) => {
                self.scopes.push(HashMap::new());
                if let Some(f) = first {
                    self.stmt(f)?;
                }
                let r = self.repeat(c.as_deref(), step.as_deref(), body, false);
                self.scopes.pop();
                r?;
            }
            S::DoWhile(body, c) => self.repeat(Some(c), None, body, true)?,
            S::Switch(v, cases) => self.switch(v, cases)?,
            S::Return(v) => {
                let f = self.frames.last().map(|f| (f.ret, f.value));
                let Some((ret, value)) = f else { return Ok(()) };
                if let Some(v) = v {
                    let v = self.expr(v)?;
                    if v.ty != self.vars[value].ty {
                        let want = self.vars[value].ty.clone();
                        return wrong(s.line, format!("'return' : '{}' is not '{want}'", v.ty));
                    }
                    self.set_all(value, &v.c);
                }
                self.leave(ret);
            }
            S::Break | S::Continue => {
                let brk = matches!(s.s, S::Break);
                let out = self.frames.last().and_then(|f| {
                    let mut all = f.ways_out.iter().rev();
                    // A switch has no `continue` of its own.
                    all.find(|w| brk || w.1 != usize::MAX)
                });
                let Some(w) = out.copied() else {
                    return wrong(s.line, "break or continue outside of a loop");
                };
                self.leave(if brk { w.0 } else { w.1 });
            }
            S::Discard => {
                if self.stage == Stage::Vertex {
                    return wrong(s.line, "'discard' : only in fragment shaders");
                }
                self.leave(self.killed);
            }
        }
        Ok(())
    }

    fn switch(&mut self, v: &Expr, cases: &[(Vec<Option<Ex>>, Vec<Stmt>)]) -> Res<()> {
        let v = self.expr(v)?;
        let mut hits = Vec::new();
        let mut any = self.b.no();
        for (labels, _) in cases {
            let mut hit = self.b.no();
            for l in labels.iter().flatten() {
                let l = self.expr(l)?;
                let e = self.b.bi(K::IEq, v.c[0], l.c[0]);
                hit = self.b.bi(K::Or, hit, e);
            }
            any = self.b.bi(K::Or, any, hit);
            hits.push(hit);
        }
        let no = self.b.no();
        let brk = self.variable(BOOL, vec![no]);
        // `continue` in here means the loop around.
        let cont = self
            .frames
            .last()
            .and_then(|f| f.ways_out.last())
            .map(|w| w.1);
        let cont = match cont {
            Some(c) if c != usize::MAX => c,
            _ => self.variable(BOOL, vec![no]),
        };
        if let Some(f) = self.frames.last_mut() {
            f.ways_out.push((brk, cont));
        }
        self.scopes.push(HashMap::new());
        let outer = self.mask;
        let mut fall = self.b.no();
        for ((labels, body), hit) in cases.iter().zip(hits) {
            let mut on = hit;
            if labels.iter().any(Option::is_none) {
                let rest = self.b.not(any);
                on = self.b.bi(K::Or, on, rest);
            }
            let on = self.b.bi(K::And, outer, on);
            let on = self.b.bi(K::Or, fall, on);
            let on = self.left(on);
            self.only(on, &mut |l| l.block_of(body))?;
            fall = self.left(on);
        }
        self.scopes.pop();
        if let Some(f) = self.frames.last_mut() {
            f.ways_out.pop();
        }
        Ok(())
    }

    fn repeat(
        &mut self,
        c: Option<&Expr>,
        step: Option<&Expr>,
        body: &Stmt,
        after: bool,
    ) -> Res<()> {
        let no = self.b.no();
        let ways = (self.variable(BOOL, vec![no]), self.variable(BOOL, vec![no]));
        let before = self.save();
        if let Some(f) = self.frames.last_mut() {
            f.ways_out.push(ways);
        }
        let r = match self.write_out(c, step, body, after, ways) {
            Ok(true) => Ok(()),
            Ok(false) => {
                self.restore(&before);
                self.go_round(c, step, body, after, ways)
            }
            Err(e) => Err(e),
        };
        if let Some(f) = self.frames.last_mut() {
            f.ways_out.pop();
        }
        self.mask = before.mask;
        r
    }

    /// One round of a loop: its body, then its step.
    fn round(
        &mut self,
        step: Option<&Expr>,
        body: &Stmt,
        mask: Col,
        ways: (usize, usize),
    ) -> Res<()> {
        let no = self.b.no();
        self.mask = mask;
        self.block_of(std::slice::from_ref(body))?;
        // Those who went on to the next round are back.
        self.set_col((ways.1, 0), no);
        self.mask = self.left(mask);
        if let Some(s) = step.filter(|_| !self.dead()) {
            self.expr(s)?;
        }
        Ok(())
    }

    /// Write a loop out if it is known how often it runs, and not too long.
    fn write_out(
        &mut self,
        c: Option<&Expr>,
        step: Option<&Expr>,
        body: &Stmt,
        after: bool,
        ways: (usize, usize),
    ) -> Res<bool> {
        let outer = self.mask;
        let mark = self.b.mark();
        let mut skip = after;
        for i in 0.. {
            if self.dead() {
                return Ok(true);
            }
            if let Some(c) = c.filter(|_| !std::mem::take(&mut skip)) {
                let v = self.truth(c)?;
                match self.b.known(v) {
                    Some(0) => return Ok(true),
                    Some(_) => {}
                    None => return Ok(false),
                }
            }
            let most = if i < 65 {
                MOST_WRITTEN_OUT
            } else {
                MOST_WRITTEN_OUT / 4
            };
            if self.b.since(mark).len() > most || i > 1100 {
                return Ok(false);
            }
            let m = self.left(outer);
            self.round(step, body, m, ways)?;
        }
        Ok(false)
    }

    /// A loop with a jump back. What changes in it has a column of its own
    /// for all rounds; which that is shows only once it was tried.
    fn go_round(
        &mut self,
        c: Option<&Expr>,
        step: Option<&Expr>,
        body: &Stmt,
        after: bool,
        ways: (usize, usize),
    ) -> Res<()> {
        let mut changing: Vec<(usize, usize)> = Vec::new();
        loop {
            let before = self.save();
            let zero = self.b.no();
            let mut homes = Vec::new();
            for &(v, i) in &changing {
                let home = self.b.temp();
                let now = self.vars[v].now[i];
                self.b.mov(home, now);
                self.set_col((v, i), home);
                homes.push(home);
            }
            let run = self.b.temp();
            self.b.mov(run, before.mask);
            let (top, end) = (self.b.label(), self.b.label());
            self.b.push(K::Label, zero, top, zero);
            let inside = self.b.mark();
            let began: Vec<_> = self.vars.iter().map(|v| v.now.clone()).collect();
            let mut m = run;
            if let Some(c) = c.filter(|_| !after) {
                self.mask = m;
                let v = self.truth(c)?;
                m = self.b.bi(K::And, m, v);
            }
            self.b.push(K::JumpNone, zero, m, end);
            self.round(step, body, m, ways)?;
            if let Some(c) = c.filter(|_| after && !self.dead()) {
                let v = self.truth(c)?;
                self.mask = self.b.bi(K::And, self.mask, v);
            }
            let new = self.moved(&began);
            let new: Vec<_> = new.into_iter().filter(|x| !changing.contains(x)).collect();
            if !new.is_empty() {
                changing.extend(new);
                self.restore(&before);
                continue;
            }
            // All at once: one may be on the way to another's place.
            let mut moves = vec![(run, self.mask)];
            for (x, home) in changing.iter().zip(&homes) {
                moves.push((*home, self.vars[x.0].now[x.1]));
            }
            moves.retain(|(d, a)| d != a);
            let places: Vec<Col> = moves.iter().map(|m| m.0).collect();
            for m in &mut moves {
                if places.contains(&m.1) {
                    let t = self.b.temp();
                    self.b.mov(t, m.1);
                    m.1 = t;
                }
            }
            for (d, a) in moves {
                self.b.mov(d, a);
            }
            self.b.push(K::Jump, zero, top, zero);
            self.b.push(K::Label, zero, end, zero);
            self.b.forget(inside);
            for (x, home) in changing.iter().zip(&homes) {
                self.set_col(*x, *home);
            }
            return Ok(());
        }
    }

    // --------------------------------------------------------------- setting

    fn set_part(&mut self, var: usize, i: usize, c: Col, who: Option<Col>) {
        let old = self.vars[var].now[i];
        let m = match who {
            Some(w) => self.b.bi(K::And, self.mask, w),
            None if self.mask == self.vars[var].born => self.b.yes(),
            None => self.mask,
        };
        let c = self.b.op(K::Sel, m, c, old);
        self.set_col((var, i), c);
    }

    fn set_all(&mut self, var: usize, c: &[Col]) {
        for (i, c) in c.iter().enumerate() {
            self.set_part(var, i, *c, None);
        }
    }

    fn set(&mut self, p: &Place, v: &V, line: u32) -> Res<()> {
        if v.ty != p.ty {
            return wrong(
                line,
                format!("'=' : cannot convert from '{}' to '{}'", v.ty, p.ty),
            );
        }
        for (who, at) in &p.ways {
            for (a, c) in at.iter().zip(&v.c) {
                self.set_part(p.var, *a as usize, *c, *who);
            }
        }
        Ok(())
    }

    fn get(&mut self, p: &Place) -> V {
        let now = self.vars[p.var].now.clone();
        let mut c: Vec<Col> = p.ways[0].1.iter().map(|i| now[*i as usize]).collect();
        for (who, at) in &p.ways[1..] {
            for (c, i) in c.iter_mut().zip(at) {
                let who = who.unwrap_or(self.mask);
                *c = self.b.op(K::Sel, who, now[*i as usize], *c);
            }
        }
        V {
            ty: p.ty.clone(),
            c,
        }
    }

    fn place(&mut self, e: &Expr) -> Res<Place> {
        match &e.e {
            E::Var(n) => {
                let Some(var) = self.find(n) else {
                    return wrong(e.line, format!("'{n}' : undeclared identifier"));
                };
                if self.vars[var].fixed {
                    return wrong(
                        e.line,
                        format!("'{n}' : l-value required (can't modify it)"),
                    );
                }
                let ty = self.vars[var].ty.clone();
                let all = (0..ty.size() as u32).collect();
                Ok(Place {
                    var,
                    ty,
                    ways: vec![(None, all)],
                })
            }
            E::Field(a, n) => {
                let mut p = self.place(a)?;
                let (ty, parts) = self.field(&p.ty, n, e.line)?;
                for w in &mut p.ways {
                    w.1 = parts.iter().map(|i| w.1[*i as usize]).collect();
                }
                p.ty = ty;
                Ok(p)
            }
            E::Index(a, i) => {
                let mut p = self.place(a)?;
                let i = self.expr(i)?;
                let (ty, n) = element(&p.ty, e.line)?;
                let step = ty.size();
                let at = |w: &[u32], i: usize| w[i * step..(i + 1) * step].to_vec();
                let which = i.c[0];
                if let Some(k) = self.b.known(which) {
                    let k = (k as i32).clamp(0, n as i32 - 1) as usize;
                    p.ways.iter_mut().for_each(|w| w.1 = at(&w.1, k));
                } else {
                    let mut ways = Vec::new();
                    for (who, w) in &p.ways {
                        for k in 0..n {
                            let kc = self.b.constant(k as u32);
                            let mut c = self.b.bi(K::IEq, which, kc);
                            if let Some(x) = who {
                                c = self.b.bi(K::And, c, *x);
                            }
                            ways.push((Some(c), at(w, k)));
                        }
                    }
                    p.ways = ways;
                }
                p.ty = ty;
                Ok(p)
            }
            _ => wrong(e.line, "l-value required"),
        }
    }

    /// A member of a structure or parts of a vector: type and places.
    fn field(&self, ty: &Ty, n: &str, line: u32) -> Res<(Ty, Vec<u32>)> {
        match ty {
            Ty::Struct(s) => {
                let mut at = 0;
                for (name, t) in &s.fields {
                    if &**name == n {
                        return Ok((t.clone(), (at..at + t.size() as u32).collect()));
                    }
                    at += t.size() as u32;
                }
            }
            Ty::Vec(b, size) => {
                if let Some(p) = part_of(n).filter(|p| p.iter().all(|i| *i < *size as u32)) {
                    return Ok((Ty::Vec(*b, p.len() as u8), p));
                }
            }
            _ => {}
        }
        wrong(line, format!("'{n}' : no such field in '{ty}'"))
    }

    // ----------------------------------------------------------- expressions

    /// A condition.
    fn truth(&mut self, e: &Expr) -> Res<Col> {
        let v = self.expr(e)?;
        if v.ty != BOOL {
            return wrong(e.line, "boolean expression expected");
        }
        Ok(v.c[0])
    }

    pub fn index(&mut self, a: &V, i: Col, line: u32) -> Res<V> {
        let (ty, n) = element(&a.ty, line)?;
        let step = ty.size();
        let c = (0..step)
            .map(|p| {
                let table = (0..n).map(|k| a.c[k * step + p]).collect();
                self.b.load(table, i)
            })
            .collect();
        Ok(V { ty, c })
    }

    pub fn expr(&mut self, e: &Expr) -> Res<V> {
        let line = e.line;
        Ok(match &e.e {
            E::Float(v) => V {
                ty: FLOAT,
                c: vec![self.b.float(*v)],
            },
            E::Int(v) => V {
                ty: INT,
                c: vec![self.b.constant(*v as u32)],
            },
            E::Uint(v) => V {
                ty: UINT,
                c: vec![self.b.constant(*v)],
            },
            E::Bool(v) => V {
                ty: BOOL,
                c: vec![if *v { self.b.yes() } else { self.b.no() }],
            },
            E::Var(n) => match self.find(n) {
                Some(v) => V {
                    ty: self.vars[v].ty.clone(),
                    c: self.vars[v].now.to_vec(),
                },
                None => return wrong(line, format!("'{n}' : undeclared identifier")),
            },
            E::Length(a) => {
                let v = self.expr(a)?;
                let Ty::Array(_, n) = v.ty else {
                    return wrong(line, "'length' : only for arrays");
                };
                let c = vec![self.b.constant(n as u32)];
                V { ty: INT, c }
            }
            E::Field(a, n) => {
                let v = self.expr(a)?;
                let (ty, parts) = self.field(&v.ty, n, line)?;
                let c = parts.iter().map(|i| v.c[*i as usize]).collect();
                V { ty, c }
            }
            E::Index(a, i) => {
                let v = self.expr(a)?;
                let i = self.expr(i)?;
                if !matches!(i.ty, Ty::Vec(B::Int | B::Uint, 1)) {
                    return wrong(line, "'[]' : integer expression required");
                }
                self.index(&v, i.c[0], line)?
            }
            E::Then(a, b) => {
                self.expr(a)?;
                self.expr(b)?
            }
            E::Un(op, a) => {
                let v = self.expr(a)?;
                self.unary(op, v, line)?
            }
            E::Bin(op @ ("&&" | "||"), a, b) => {
                let a = self.truth(a)?;
                let and = *op == "&&";
                let on = if and { K::And } else { K::AndNot };
                let m = self.b.bi(on, self.mask, a);
                // What follows is done only for those who need it.
                let r = self.variable(BOOL, vec![a]);
                self.vars[r].born = self.b.no();
                self.only(m, &mut |l| {
                    let v = l.truth(b)?;
                    l.set_part(r, 0, v, None);
                    Ok(())
                })?;
                let c = self.vars[r].now[0];
                V {
                    ty: BOOL,
                    c: vec![c],
                }
            }
            E::Bin(op, a, b) => {
                let a = self.expr(a)?;
                let b = self.expr(b)?;
                self.binary(op, a, b, line)?
            }
            E::If(c, a, b) => {
                let c = self.truth(c)?;
                if let Some(k) = self.b.known(c) {
                    return self.expr(if k != 0 { a } else { b });
                }
                let outer = self.mask;
                let mut got: [Option<V>; 2] = [None, None];
                let m = [self.b.bi(K::And, outer, c), self.b.bi(K::AndNot, outer, c)];
                // First without jumps, to see how long they are.
                let before = self.save();
                for (i, e) in [a, b].into_iter().enumerate() {
                    self.mask = m[i];
                    got[i] = Some(self.expr(e)?);
                }
                self.mask = outer;
                let [Some(x), Some(y)] = got else {
                    return wrong(line, "nothing to choose from");
                };
                if x.ty != y.ty {
                    return wrong(line, format!("'?:' : '{}' is not '{}'", x.ty, y.ty));
                }
                if self.b.since(before.mark).len() <= 2 * LONG {
                    let c = x.c.iter().zip(&y.c);
                    let c = c.map(|(x, y)| self.b.op(K::Sel, m[0], *x, *y)).collect();
                    return Ok(V { ty: x.ty, c });
                }
                self.restore(&before);
                let zero = self.b.no();
                let r = self.variable(x.ty.clone(), vec![zero; x.c.len()]);
                self.vars[r].born = zero;
                for (i, e) in [a, b].into_iter().enumerate() {
                    self.only(m[i], &mut |l| {
                        let v = l.expr(e)?;
                        l.set_all(r, &v.c);
                        Ok(())
                    })?;
                }
                V {
                    ty: x.ty,
                    c: self.vars[r].now.to_vec(),
                }
            }
            E::Set(op, a, b) => {
                let v = self.expr(b)?;
                let p = self.place(a)?;
                let v = if op.is_empty() {
                    v
                } else {
                    let old = self.get(&p);
                    self.binary(op, old, v, line)?
                };
                self.set(&p, &v, line)?;
                v
            }
            E::Step(first, by, a) => {
                let p = self.place(a)?;
                let old = self.get(&p);
                let one = match old.ty.base() {
                    Some(B::Float) => V {
                        ty: FLOAT,
                        c: vec![self.b.float(1.0)],
                    },
                    Some(b @ (B::Int | B::Uint)) => V {
                        ty: Ty::Vec(b, 1),
                        c: vec![self.b.constant(1)],
                    },
                    _ => return wrong(line, "'++' : wrong operand type"),
                };
                let op = if *by > 0 { "+" } else { "-" };
                let new = self.binary(op, old.clone(), one, line)?;
                self.set(&p, &new, line)?;
                if *first {
                    new
                } else {
                    old
                }
            }
            E::Array(ty, size, all) => {
                let mut c = Vec::new();
                for a in all {
                    let v = self.expr(a)?;
                    if v.ty != *ty {
                        return wrong(line, format!("'constructor' : '{}' is not '{ty}'", v.ty));
                    }
                    c.extend(v.c);
                }
                if let Some(s) = size {
                    let n = self.expr(s)?;
                    if self.b.known(n.c[0]) != Some(all.len() as u32) {
                        return wrong(line, "'constructor' : wrong number of elements");
                    }
                }
                V {
                    ty: Ty::Array(Arc::new(ty.clone()), all.len()),
                    c,
                }
            }
            E::Call(n, args) => return self.called(n, args, line),
        })
    }

    fn called(&mut self, n: &Name, args: &[Ex], line: u32) -> Res<V> {
        // Texture functions and the like need no variables; those with `out`
        // parameters are the shader's own, and `modf`.
        let own = self.funcs.get(n).cloned();
        let mut vals = Vec::new();
        for a in args {
            vals.push(self.expr(a)?);
        }
        if let Some(all) = own {
            let mut fit = None;
            for f in all {
                let mut same = f.takes.len() == vals.len();
                for (t, v) in f.takes.iter().zip(&vals) {
                    same = same && self.sized(t)? == v.ty;
                }
                if same {
                    fit = Some(f);
                    break;
                }
            }
            if let Some(f) = fit {
                let mut places = Vec::new();
                for (t, a) in f.takes.iter().zip(args) {
                    places.push(match t.way {
                        Way::Out | Way::InOut => Some(self.place(a)?),
                        _ => None,
                    });
                }
                return self.call(&f, vals, places, line);
            }
        }
        if let Some(s) = self.structs.get(n).cloned() {
            let given: Vec<&Ty> = vals.iter().map(|v| &v.ty).collect();
            let wants: Vec<&Ty> = s.fields.iter().map(|f| &f.1).collect();
            if given != wants {
                return wrong(line, format!("'{n}' : wrong arguments for the structure"));
            }
            let c = vals.into_iter().flat_map(|v| v.c).collect();
            return Ok(V {
                ty: Ty::Struct(s),
                c,
            });
        }
        if let Some(ty) = Ty::named(n) {
            return self.construct(ty, vals, line);
        }
        if &**n == "modf" && args.len() == 2 {
            let p = self.place(&args[1])?;
            let c: Vec<Col> = vals[0].c.iter().map(|c| self.b.un(K::FTrunc, *c)).collect();
            let whole = V {
                ty: vals[0].ty.clone(),
                c,
            };
            self.set(&p, &whole, line)?;
            return self.binary("-", vals.swap_remove(0), whole, line);
        }
        match self.builtin(n, &vals, line)? {
            Some(v) => Ok(v),
            None => {
                let types: Vec<String> = vals.iter().map(|v| v.ty.to_string()).collect();
                let types = types.join(", ");
                wrong(
                    line,
                    format!("'{n}' : no matching overloaded function found for ({types})"),
                )
            }
        }
    }

    fn call(
        &mut self,
        func: &Arc<Func>,
        vals: Vec<V>,
        places: Vec<Option<Place>>,
        line: u32,
    ) -> Res<V> {
        if self.calls.len() > 100 || self.calls.contains(&func.name) && self.frames.len() > 60 {
            return wrong(line, format!("'{}' : recursive function call", func.name));
        }
        let outer = self.mask;
        let zero = self.b.no();
        let ret = self.variable(BOOL, vec![zero]);
        let value = self.variable(func.gives.clone(), vec![zero; func.gives.size()]);
        self.calls.push(func.name.clone());
        self.scopes.push(HashMap::new());
        self.frames.push(Frame {
            scopes: self.scopes.len() - 1,
            ret,
            value,
            ways_out: Vec::new(),
        });
        let mut own = Vec::new();
        for (t, mut v) in func.takes.iter().zip(vals) {
            if t.way == Way::Out {
                v.c = vec![zero; v.c.len()];
            }
            own.push(self.declare(&t.name, v, false));
        }
        let r = self.block_of(&func.body);
        self.frames.pop();
        self.scopes.pop();
        self.calls.pop();
        r?;
        self.mask = self.left(outer);
        for (p, var) in places.iter().zip(own) {
            if let Some(p) = p {
                let v = V {
                    ty: self.vars[var].ty.clone(),
                    c: self.vars[var].now.to_vec(),
                };
                self.set(p, &v, line)?;
            }
        }
        Ok(V {
            ty: func.gives.clone(),
            c: self.vars[value].now.to_vec(),
        })
    }
}

fn port(n: &str, location: Option<u32>, cols: Vec<Col>) -> Port {
    Port {
        name: n.into(),
        ty: Ty::Vec(B::Float, 4),
        location,
        flat: false,
        cols,
    }
}

/// What `[…]` gives, and how many there are.
pub(crate) fn element(ty: &Ty, line: u32) -> Res<(Ty, usize)> {
    match ty {
        Ty::Array(t, n) => Ok(((**t).clone(), *n)),
        Ty::Vec(b, n) if *n > 1 => Ok((Ty::Vec(*b, 1), *n as usize)),
        Ty::Mat(c, r) => Ok((Ty::Vec(B::Float, *r), *c as usize)),
        _ => wrong(
            line,
            format!("'[' : '{ty}' is not an array, matrix or vector"),
        ),
    }
}
