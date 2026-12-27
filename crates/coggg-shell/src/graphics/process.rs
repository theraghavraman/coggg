//! `coggg --graphics`: reads orders on its standard input and writes
//! [`News`] on its standard output. Each frame of orders begins with the
//! number of the question it ends with, or 0.

use super::drawer::{Drawer, Near};
use super::{News, SEEN};
use crate::room::shared::{handed, Lane};
use coggg_browser::wire::{read_frame, write_frame};
use coggg_gl::card::{from_bytes, Can, Card, Order};
use coggg_gl::{Context, Wishes, CALLS};
use std::cell::RefCell;
use std::rc::Rc;

/// Answers up to this size go through the pipe.
const SMALL: usize = 16 << 10;

pub fn run() -> i32 {
    let lane = handed().into_iter().next().map(Lane::new);
    let mut out = std::io::stdout().lock();
    let mut say = |n: &News| write_frame(&mut out, &n.to_bytes()).is_ok();
    let no = |why: String, walls: String| News::Hello {
        can: None,
        why,
        walls,
    };
    if std::env::var_os("COGGG_NO_GPU").is_some() {
        say(&no("not asked for (--no-gpu)".into(), String::new()));
        return 0;
    }
    let card = match Drawer::new() {
        Ok(d) => d,
        Err(why) => {
            say(&no(why, String::new()));
            return 0;
        }
    };
    // Drivers load the rest of themselves with the first picture.
    let card = match trial(card) {
        Ok(d) => d,
        Err(why) => {
            say(&no(why, String::new()));
            return 0;
        }
    };
    let walls = match std::env::args().any(|a| a == "--no-sandbox") {
        true => "no sandbox (asked for)".into(),
        false => crate::room::sandbox::enter_graphics(),
    };
    let mut card = match trial(card) {
        Ok(d) => d,
        Err(why) => {
            say(&no(format!("{why}, behind the walls"), walls));
            return 0;
        }
    };
    let hello = News::Hello {
        can: Some(card.can.clone()),
        why: String::new(),
        walls,
    };
    if !say(&hello) {
        return 0;
    }
    let mut input = std::io::stdin().lock();
    while let Ok(Some(b)) = read_frame(&mut input) {
        let Some((ask, orders)) = b.split_first_chunk::<8>() else {
            return 1;
        };
        let ask = u64::from_le_bytes(*ask);
        if ask == SEEN {
            if let (Some(l), Some(turn)) = (&lane, orders.first_chunk::<8>()) {
                l.free(u64::from_le_bytes(*turn));
            }
            continue;
        }
        // A page's process that says nonsense is not trusted.
        let Some(orders) = from_bytes(orders) else {
            return 1;
        };
        let mut answer = None;
        for o in orders {
            answer = card.obey(o).or(answer);
        }
        if card.broken() {
            // Its driver may be in any state: the page goes on without it.
            return 1;
        }
        if ask != 0 {
            let bytes: Vec<u8> = answer.unwrap_or_default();
            let place = lane.as_ref().filter(|_| bytes.len() > SMALL);
            let place = place.and_then(|l| Some((l, l.take(bytes.len())?)));
            let news = match place {
                Some((l, (turn, at))) => {
                    l.memory.write(at, &bytes);
                    let len = bytes.len() as u64;
                    News::Placed { ask, turn, at, len }
                }
                None => News::Answer { ask, bytes },
            };
            if !say(&news) {
                return 0;
            }
        }
    }
    0
}

/// Draw something and look whether it is right: a driver may promise much.
fn trial(card: Drawer) -> Result<Drawer, String> {
    let name = card.can.name.clone();
    let wishes = Wishes {
        newer: false,
        alpha: true,
        depth: true,
        stencil: true,
        smooth: true,
        multiplied: true,
        keep: true,
    };
    let slot = Rc::new(RefCell::new(None));
    let mut c = Context::new(32, 32, wishes);
    c.use_card(Box::new(Lent {
        card: Some(Near(card)),
        back: slot.clone(),
    }));
    let go = |c: &mut Context, name: &str, a: &[f64]| {
        let mut v = [0.0; 10];
        v[..a.len()].copy_from_slice(a);
        let f = CALLS.iter().find(|c| c.0 == name);
        f.map_or(0.0, |f| f.1(c, &v))
    };
    let p = go(&mut c, "createProgram", &[]);
    for (kind, text) in [
        (0x8b31, "attribute vec2 a;varying vec2 v;void main(){v=a;gl_Position=vec4(a*2.0-1.0,0.0,1.0);}"),
        (0x8b30, "precision highp float;varying vec2 v;uniform vec4 u;void main(){vec4 o=u;for(int i=0;i<4;i++)o.x+=0.05;gl_FragColor=v.x>0.5?o:vec4(0.0,v.y>0.5?1.0:0.0,0.0,1.0);}"),
    ] {
        let s = go(&mut c, "createShader", &[kind as f64]);
        c.shader_source(s as u32, text);
        c.compile(s as u32);
        go(&mut c, "attachShader", &[p, s]);
    }
    go(&mut c, "linkProgram", &[p]);
    go(&mut c, "useProgram", &[p]);
    let at = c.uniform_location(p as u32, "u");
    c.set_uniform(at, 4, false, None, &[0.8, 0.0, 0.0, 1.0].map(f32::to_bits));
    let b = go(&mut c, "createBuffer", &[]);
    go(&mut c, "bindBuffer", &[0x8892 as f64, b]);
    let corners = [0f32, 0.0, 2.0, 0.0, 0.0, 2.0];
    let bytes: Vec<u8> = corners.iter().flat_map(|v| v.to_le_bytes()).collect();
    c.buffer_data(0x8892, bytes.len(), Some(&bytes));
    let at = c.attrib_location(p as u32, "a") as f64;
    go(&mut c, "enableVertexAttribArray", &[at, 1.0]);
    go(
        &mut c,
        "vertexAttribPointer",
        &[at, 2.0, 5126.0, 0.0, 0.0, 0.0],
    );
    go(&mut c, "clearColor", &[0.0, 0.0, 1.0, 1.0]);
    go(&mut c, "clear", &[0x4500 as f64]);
    go(&mut c, "drawArrays", &[4.0, 0.0, 3.0, 1.0]);
    let seen = c.show();
    let on = c.on_card();
    drop(c);
    let card = slot.borrow_mut().take();
    let at = |x: usize, y: usize| seen.get((y * 32 + x) * 4..(y * 32 + x) * 4 + 4);
    // From the top: green over black on the left, red on the right.
    let right = at(4, 4) == Some(&[0, 255, 0, 255])
        && at(4, 28) == Some(&[0, 0, 0, 255])
        && at(28, 16) == Some(&[255, 0, 0, 255]);
    match card {
        Some(c) if on && right && !c.broken() => Ok(c),
        _ => Err(format!("{name} doesn't draw as it should")),
    }
}

/// A card for a moment, given back in the end.
struct Lent {
    card: Option<Near>,
    back: Rc<RefCell<Option<Drawer>>>,
}

impl Card for Lent {
    fn can(&self) -> &Can {
        static NONE: std::sync::OnceLock<Can> = std::sync::OnceLock::new();
        match &self.card {
            Some(c) => c.can(),
            None => NONE.get_or_init(Can::default),
        }
    }
    fn say(&mut self, o: Order) {
        self.card.iter_mut().for_each(|c| c.say(o.clone()));
    }
    fn ask(&mut self, o: Order) -> Option<Vec<u8>> {
        self.card.as_mut()?.ask(o)
    }
    fn gone(&self) -> bool {
        self.card.as_ref().is_none_or(|c| c.gone())
    }
}

impl Drop for Lent {
    fn drop(&mut self) {
        *self.back.borrow_mut() = self.card.take().map(|c| c.0);
    }
}
