//! What a context says to a graphics card (4.3). The card is in a process
//! of its own, so this is said in [`Order`]s that can be written down as
//! bytes. Whoever reads them trusts nothing: reading never panics, and the
//! card's driver never sees what wasn't checked.

use crate::ty::Dim;

/// Writes values one after another; reads them again.
pub trait Plain: Sized {
    fn put(&self, w: &mut Vec<u8>);
    fn get(r: &mut &[u8]) -> Option<Self>;
}

fn some<'a>(r: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
    let (a, b) = r.split_at_checked(n)?;
    *r = b;
    Some(a)
}

macro_rules! numbers {
    ($($t:ty)*) => {$(
        impl Plain for $t {
            fn put(&self, w: &mut Vec<u8>) {
                w.extend(self.to_le_bytes());
            }
            fn get(r: &mut &[u8]) -> Option<Self> {
                Some(<$t>::from_le_bytes(some(r, size_of::<$t>())?.try_into().ok()?))
            }
        }
    )*};
}
numbers!(u8 u32 i32 u64 f32);

impl Plain for bool {
    fn put(&self, w: &mut Vec<u8>) {
        w.push(*self as u8);
    }
    fn get(r: &mut &[u8]) -> Option<Self> {
        Some(u8::get(r)? != 0)
    }
}

impl<T: Plain + Copy + Default, const N: usize> Plain for [T; N] {
    fn put(&self, w: &mut Vec<u8>) {
        self.iter().for_each(|v| v.put(w));
    }
    fn get(r: &mut &[u8]) -> Option<Self> {
        let mut out = [T::default(); N];
        for o in &mut out {
            *o = T::get(r)?;
        }
        Some(out)
    }
}

impl<T: Plain> Plain for Option<T> {
    fn put(&self, w: &mut Vec<u8>) {
        self.is_some().put(w);
        self.iter().for_each(|v| v.put(w));
    }
    fn get(r: &mut &[u8]) -> Option<Self> {
        Some(if bool::get(r)? {
            Some(T::get(r)?)
        } else {
            None
        })
    }
}

/// A list; how long it is comes first.
fn list<T: Plain>(r: &mut &[u8]) -> Option<Vec<T>> {
    let n = u32::get(r)? as usize;
    // Nothing takes less than a byte.
    if n > r.len() {
        return None;
    }
    (0..n).map(|_| T::get(r)).collect()
}

macro_rules! lists {
    ($($t:ty)*) => {$(
        impl Plain for Vec<$t> {
            fn put(&self, w: &mut Vec<u8>) {
                (self.len() as u32).put(w);
                self.iter().for_each(|v| v.put(w));
            }
            fn get(r: &mut &[u8]) -> Option<Self> {
                list(r)
            }
        }
    )*};
}
lists!(u32 u64 Use Option<Part> Feed Slot Option<Color>);

/// Many bytes at once.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Lump(pub Vec<u8>);

impl Plain for Lump {
    fn put(&self, w: &mut Vec<u8>) {
        (self.0.len() as u32).put(w);
        w.extend(&self.0);
    }
    fn get(r: &mut &[u8]) -> Option<Self> {
        let n = u32::get(r)? as usize;
        Some(Lump(some(r, n)?.to_vec()))
    }
}

impl Plain for String {
    fn put(&self, w: &mut Vec<u8>) {
        (self.len() as u32).put(w);
        w.extend(self.as_bytes());
    }
    fn get(r: &mut &[u8]) -> Option<Self> {
        let n = u32::get(r)? as usize;
        String::from_utf8(some(r, n)?.to_vec()).ok()
    }
}

macro_rules! plain {
    ($(#[$m:meta])* pub struct $n:ident { $($(#[$fm:meta])* pub $f:ident: $t:ty,)* }) => {
        $(#[$m])*
        pub struct $n { $($(#[$fm])* pub $f: $t,)* }
        impl Plain for $n {
            fn put(&self, w: &mut Vec<u8>) {
                $(self.$f.put(w);)*
            }
            fn get(r: &mut &[u8]) -> Option<Self> {
                Some($n { $($f: Plain::get(r)?,)* })
            }
        }
    };
    ($(#[$m:meta])* pub enum $n:ident { $($(#[$fm:meta])* $v:ident = $i:literal,)* }) => {
        $(#[$m])*
        pub enum $n { $($(#[$fm])* $v = $i,)* }
        impl Plain for $n {
            fn put(&self, w: &mut Vec<u8>) {
                w.push(*self as u8);
            }
            fn get(r: &mut &[u8]) -> Option<Self> {
                Some(match u8::get(r)? { $($i => $n::$v,)* _ => return None })
            }
        }
    };
    ($(#[$m:meta])* pub enum $n:ident { $($(#[$fm:meta])* $v:ident = $i:literal { $($(#[$xm:meta])* $f:ident: $t:ty,)* },)* }) => {
        $(#[$m])*
        pub enum $n { $($(#[$fm])* $v { $($(#[$xm])* $f: $t,)* },)* }
        impl Plain for $n {
            fn put(&self, w: &mut Vec<u8>) {
                match self { $($n::$v { $($f,)* } => { w.push($i); $($f.put(w);)* })* }
            }
            fn get(r: &mut &[u8]) -> Option<Self> {
                Some(match u8::get(r)? { $($i => $n::$v { $($f: Plain::get(r)?,)* },)* _ => return None })
            }
        }
    };
}

plain! {
/// How a picture's pixels are kept on the card.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Kind {
    Byte = 0,
    Srgb = 1,
    /// Floats of 16 bits, and of 32.
    Half = 2,
    Float = 3,
    Int = 4,
    Depth = 5,
    /// Depth and stencil.
    Both = 6,
}}

impl Kind {
    /// Bytes of a pixel as they are sent; none for depths, which aren't.
    pub fn bytes(self) -> usize {
        match self {
            Kind::Byte | Kind::Srgb => 4,
            Kind::Half => 8,
            Kind::Float | Kind::Int => 16,
            Kind::Depth | Kind::Both => 0,
        }
    }
    pub fn is_color(self) -> bool {
        self.bytes() > 0
    }
}

plain! {
/// What a texture is read as.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Taste {
    /// Colours, smoothed or not.
    Smooth = 0,
    Sharp = 1,
    Whole = 2,
    Depth = 3,
    /// Whether something is in front of a depth.
    Compare = 4,
}}

impl Plain for Dim {
    fn put(&self, w: &mut Vec<u8>) {
        w.push(*self as u8);
    }
    fn get(r: &mut &[u8]) -> Option<Self> {
        Some(match u8::get(r)? {
            0 => Dim::D2,
            1 => Dim::Cube,
            2 => Dim::D3,
            3 => Dim::Array,
            _ => return None,
        })
    }
}

plain! {
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Form {
    pub dim: Dim,
    pub kind: Kind,
    /// The third is how many layers; 6 for a cube.
    pub size: [u32; 3],
    pub levels: u32,
    pub samples: u32,
}}

plain! {
/// A layer (or side) of a size of a texture.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Part {
    pub id: u64,
    pub level: u32,
    pub layer: u32,
}}

plain! {
/// A texture that a shader reads, and how. Numbers are WebGL's.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Use {
    pub id: u64,
    pub first: u32,
    pub count: u32,
    /// 0 again and again, 1 the edge, 2 mirrored.
    pub wrap: [u8; 3],
    pub large: bool,
    pub small: bool,
    /// Between sizes: 0 none, 1 the nearest, 2 both.
    pub mip: u8,
    pub least: f32,
    pub most: f32,
    pub compare: u32,
}}

plain! {
/// Where a drawing goes.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Place {
    pub colors: Vec<Option<Part>>,
    pub depth: Option<Part>,
    pub width: u32,
    pub height: u32,
}}

plain! {
/// Numbers of corners that a shader gets.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Feed {
    pub count: u32,
    pub whole: bool,
    /// One for each copy, not for each corner.
    pub each: bool,
}}

plain! {
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Slot {
    pub dim: Dim,
    pub taste: Taste,
    /// For the vertex shader, or the fragment shader.
    pub vertex: bool,
}}

plain! {
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Color {
    pub kind: Kind,
    pub write: [bool; 4],
}}

plain! {
/// All that belongs to a drawing but its numbers and pictures. What WebGL
/// has names for goes by its numbers.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct Pipe {
    pub vertex: u64,
    pub fragment: u64,
    pub feeds: Vec<Feed>,
    /// 0 triangles, 1 lines, 2 a square for each copy.
    pub shape: u8,
    /// Which side isn't drawn: 0 none, 1 front, 2 back.
    pub cull: u8,
    pub ccw: bool,
    /// The test and whether depth is written.
    pub depth: Option<[u32; 2]>,
    /// Bits of floats.
    pub offset: Option<[u32; 2]>,
    /// For front and back: the test and what then happens.
    pub stencil: Option<[u32; 8]>,
    /// What counts, and what is written.
    pub stencil_masks: [u32; 2],
    /// From, to and how for colours, and the same for alpha.
    pub blend: Option<[u32; 6]>,
    pub colors: Vec<Option<Color>>,
    pub deep: Option<Kind>,
    pub samples: u32,
    pub alpha_to_coverage: bool,
    pub slots: Vec<Slot>,
}}

plain! {
#[derive(Clone, PartialEq, Debug)]
pub enum Order {
    /// A picture, empty.
    Make = 0 { id: u64, form: Form, },
    /// Put layers of a level in it.
    Fill = 1 { id: u64, level: u32, layer: u32, size: [u32; 3], bytes: Lump, },
    /// These are done with: pictures, streams, shaders and pipes.
    Drop = 2 { ids: Vec<u64>, },
    /// Numbers of corners, or which corners belong together.
    Stream = 3 { id: u64, bytes: Lump, },
    Shader = 4 { id: u64, text: String, },
    Pipe = 5 { id: u64, pipe: Pipe, },
    Draw = 6 {
        pipe: u64,
        place: Place,
        uniforms: [Words; 2],
        textures: Vec<Use>,
        streams: Vec<u64>,
        list: Option<u64>,
        first: u32,
        count: u32,
        copies: u32,
        range: [f32; 2],
        /// x, y, width, height; inside the target.
        scissor: [u32; 4],
        reference: u32,
        color: [f32; 4],
    },
    /// Fill targets with one colour (bits), depth or stencil.
    Wipe = 7 {
        place: Place,
        /// What each is, and which of its channels.
        colors: Vec<Option<Color>>,
        color: [u32; 4],
        depth: Option<f32>,
        stencil: Option<u32>,
        stencil_mask: u32,
        scissor: [u32; 4],
    },
    /// A part of a picture onto a part of another. Corners as x, y, x, y.
    Blit = 8 {
        from: Part,
        to: Part,
        source: [f32; 4],
        goal: [f32; 4],
        smooth: bool,
        scissor: [u32; 4],
        write: [bool; 4],
    },
    /// Give me a part of a picture: x, y, width, height.
    Read = 9 { from: Part, at: [u32; 4], },
    /// The same, all of it from the top, colours multiplied by alpha if
    /// `multiply`.
    Show = 10 { from: Part, multiply: bool, },
    /// Do now what was said so far.
    Flush = 11 { },
    /// Give me an answer, so that I know all was done.
    Done = 12 { },
}}

/// Bits of uniforms.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Words(pub Vec<u32>);

impl Plain for [Words; 2] {
    fn put(&self, w: &mut Vec<u8>) {
        self.iter().for_each(|v| v.0.put(w));
    }
    fn get(r: &mut &[u8]) -> Option<Self> {
        Some([Words(Plain::get(r)?), Words(Plain::get(r)?)])
    }
}

impl Order {
    /// How many bytes are answered, if it is a question.
    pub fn asks(&self) -> bool {
        matches!(
            self,
            Order::Read { .. } | Order::Show { .. } | Order::Done {}
        )
    }
}

plain! {
/// What a card can do beyond what all can.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Can {
    pub name: String,
    pub longest: u32,
    pub smooth_floats: bool,
    pub mix_floats: bool,
    /// Bytes of a shader's uniforms.
    pub uniforms: u32,
    pub feeds: u32,
}}

/// A card, near or far.
pub trait Card {
    fn can(&self) -> &Can;
    fn say(&mut self, o: Order);
    /// The answer to a question; none if the card is gone.
    fn ask(&mut self, o: Order) -> Option<Vec<u8>>;
    /// It broke, refused something or ended. It doesn't come back.
    fn gone(&self) -> bool;
}

type Finder = Box<dyn Fn() -> Option<Box<dyn Card>> + Send + Sync>;
static FINDER: std::sync::OnceLock<Finder> = std::sync::OnceLock::new();

/// Where new contexts find a card from now on.
pub fn find_with(f: Finder) {
    let _ = FINDER.set(f);
}

/// A card for a new context, if there is one.
pub fn find() -> Option<Box<dyn Card>> {
    FINDER.get()?()
}

pub fn to_bytes(all: &[Order]) -> Vec<u8> {
    let mut w = Vec::new();
    all.iter().for_each(|o| o.put(&mut w));
    w
}

pub fn from_bytes(mut b: &[u8]) -> Option<Vec<Order>> {
    let mut all = Vec::new();
    while !b.is_empty() {
        all.push(Order::get(&mut b)?);
    }
    Some(all)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orders_are_read_as_they_were_written_and_nonsense_is_refused() {
        let part = Part {
            id: 7,
            level: 1,
            layer: 2,
        };
        let all = vec![
            Order::Make {
                id: 1 << 40,
                form: Form {
                    dim: Dim::Cube,
                    kind: Kind::Half,
                    size: [4, 4, 6],
                    levels: 3,
                    samples: 1,
                },
            },
            Order::Shader {
                id: 3,
                text: "fn main() {}".into(),
            },
            Order::Draw {
                pipe: 4,
                place: Place {
                    colors: vec![None, Some(part)],
                    depth: Some(part),
                    width: 5,
                    height: 6,
                },
                uniforms: [Words(vec![1, 2]), Words(vec![])],
                textures: vec![],
                streams: vec![9, 8],
                list: Some(3),
                first: 0,
                count: 3,
                copies: 1,
                range: [0.0, 1.0],
                scissor: [0, 0, 5, 6],
                reference: 0,
                color: [0.5; 4],
            },
            Order::Read {
                from: part,
                at: [0, 0, 1, 1],
            },
        ];
        let b = to_bytes(&all);
        assert_eq!(from_bytes(&b), Some(all));
        for n in 0..b.len() {
            // Cut anywhere: some orders, or none, but no panic.
            let _ = from_bytes(&b[..n]);
            let mut c = b.clone();
            c[n] ^= 0xff;
            let _ = from_bytes(&c);
        }
        assert_eq!(from_bytes(&[200]), None);
    }
}
