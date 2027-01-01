//! What `webgl.js` asks for: the 3D contexts of a page's canvases. The
//! drawing is done by the `coggg-gl` crate.

use crate::canvas::{source, Item, Store};
use crate::{arg_str, array, host, s, type_err, Does};
use coggg_canvas::straighten;
use coggg_gl::format::Rows;
use coggg_gl::ty::Ty;
use coggg_gl::{Context, Wishes, CALLS};
use coggg_js::heap::Args;
use coggg_js::value::Value;
use coggg_js::vm::{Res, Vm};

/// Most 3D canvases a page has at once.
const MOST: usize = 32;

fn num(vm: &Vm, a: Args, i: usize) -> f64 {
    let v = vm.arg(a, i);
    match v.get() {
        coggg_js::value::V::Bool(b) => b as u32 as f64,
        _ => v.num().filter(|v| v.is_finite()).unwrap_or(0.0),
    }
}

impl Store {
    fn gl(&mut self, id: u32) -> Does<&mut Context> {
        match self.gl.get_mut(&id) {
            Some(c) => Ok(c),
            None => Err(type_err("the canvas has no 3D context")),
        }
    }

    /// Put what was drawn in 3D on its canvas.
    pub(crate) fn show(&mut self, id: u32) -> bool {
        let Some(c) = self.gl.get_mut(&id).filter(|c| c.fresh) else {
            return false;
        };
        let Some(Item::Canvas(canvas)) = self.items.get(&id) else {
            return false;
        };
        let (w, h) = c.size();
        let bytes = c.show();
        let mut p = canvas.live.get();
        if (p.width, p.height) == (w, h) {
            p.data = bytes;
        }
        true
    }

    pub(crate) fn show_all(&mut self) -> bool {
        let ids: Vec<u32> = self.gl.keys().copied().collect();
        ids.into_iter().fold(false, |any, id| self.show(id) | any)
    }
}

/// Calls with numbers only.
fn call(vm: &mut Vm, a: Args) -> Res<Value> {
    let id = num(vm, a, 0) as u32;
    let op = num(vm, a, 1) as usize;
    let v: [f64; 10] = std::array::from_fn(|i| num(vm, a, 2 + i));
    host(vm, |h| {
        let c = h.store.gl(id)?;
        let r = CALLS.get(op).map_or(0.0, |f| f.1(c, &v));
        if c.fresh {
            h.out.painted = true;
        }
        Ok(Value::from(r))
    })
}

fn words(b: &[u8]) -> Vec<u32> {
    let one = |c: &[u8]| u32::from_le_bytes([c[0], c[1], c[2], c[3]]);
    b.chunks_exact(4).map(one).collect()
}

/// The pixels of a picture that a texture is made of: size, and straight
/// colours from the top.
type Pixels = (usize, usize, Vec<u8>);

/// What an old format makes of a colour picture.
fn shaded(internal: u32, data: &mut [u8]) {
    if matches!(internal, 0x1909 | 0x190a) {
        for p in data.as_chunks_mut::<4>().0 {
            (p[1], p[2]) = (p[0], p[0]);
        }
    }
}

/// The rest.
fn other(vm: &mut Vm, a: Args) -> Res<Value> {
    let kind = arg_str(vm, a, 0)?;
    if kind == "names" {
        let all = CALLS.iter().map(|c| s(c.0)).collect();
        return Ok(array(vm, all));
    }
    let id = num(vm, a, 1) as u32;
    let v: [f64; 14] = std::array::from_fn(|i| num(vm, a, 2 + i));
    let n = |i: usize| v[i] as u32;
    let size = |i: usize| [i, i + 1, i + 2].map(|i| v[i].max(0.0) as usize);
    let text = |vm: &mut Vm, i: usize| arg_str(vm, a, 2 + i);
    let bytes = |vm: &mut Vm, i: usize| {
        let b = vm.arg(a, 2 + i);
        if b.is_nullish() {
            None
        } else {
            Some(vm.source_bytes(&b).unwrap_or_default())
        }
    };
    // A picture by kind and number, and how a script wants it.
    let pixels = |vm: &mut Vm, i: usize, internal: u32| -> Res<Option<(Pixels, Rows)>> {
        let (kind, which) = (v[i], v[i + 1]);
        host(vm, |h| {
            let Some((p, clean, _)) = source(h, kind, which)? else {
                return Ok(None);
            };
            if !clean {
                return Err(type_err("the picture is from another site"));
            }
            let mut data = p.data.clone();
            data.as_chunks_mut::<4>().0.iter_mut().for_each(straighten);
            shaded(internal, &mut data);
            let own = h.store.gl(id)?.rows;
            let rows = Rows {
                flip: own.flip,
                multiply: own.multiply,
                ..Default::default()
            };
            Ok(Some(((p.width as usize, p.height as usize, data), rows)))
        })
    };
    let done = |vm: &mut Vm, f: &mut dyn FnMut(&mut Context)| {
        host(vm, |h| {
            let c = h.store.gl(id)?;
            f(c);
            Ok(Value::Undefined)
        })
    };
    // Bytes of the buffer that is bound for them.
    let from_buffer = |vm: &mut Vm, i: usize| -> Res<Vec<u8>> {
        host(vm, |h| {
            let c = h.store.gl(id)?;
            let at = CALLS.iter().find(|x| x.0 == "bufferSize");
            let all = at.map_or(0.0, |f| f.1(c, &[0x88ec as f64])) as usize;
            let from = (v[i] as usize).min(all);
            Ok(c.read_buffer(0x88ec, from, all - from))
        })
    };
    const RGBA: (u32, u32) = (0x1908, 0x1401);
    match kind.as_str() {
        "new" => {
            let on = |i: usize| v[i] != 0.0;
            let wishes = Wishes {
                newer: on(0),
                alpha: on(1),
                depth: on(2),
                stencil: on(3),
                smooth: on(4),
                multiplied: on(5),
                keep: on(6),
            };
            host(vm, |h| {
                if h.store.gl.len() >= MOST {
                    return Err(type_err("the page has too many 3D canvases"));
                }
                let (w, hh) = match h.store.items.get(&id) {
                    Some(Item::Canvas(c)) => c.size(),
                    _ => return Err(type_err("not a canvas")),
                };
                h.store
                    .gl
                    .insert(id, Box::new(Context::quick(w, hh, wishes)));
                Ok(Value::Undefined)
            })
        }
        "size" => host(vm, |h| {
            let (w, hh) = h.store.gl(id)?.size();
            Ok(Value::from(w as f64 * 65536.0 + hh as f64))
        }),
        "setSource" => {
            let t = text(vm, 1)?;
            done(vm, &mut |c| c.shader_source(n(0), &t))
        }
        "source" | "shaderLog" | "programLog" => host(vm, |h| {
            let c = h.store.gl(id)?;
            let t = match kind.as_str() {
                "source" => c.shader_text(n(0)),
                "shaderLog" => c.shader_log(n(0)),
                _ => c.program_log(n(0)),
            };
            Ok(s(&t))
        }),
        "bindAttrib" => {
            let t = text(vm, 2)?;
            done(vm, &mut |c| c.bind_attrib(n(0), n(1), &t))
        }
        "location" | "attribLocation" | "output" => {
            let t = text(vm, 1)?;
            host(vm, |h| {
                let c = h.store.gl(id)?;
                let r = match kind.as_str() {
                    "location" => c.uniform_location(n(0), &t),
                    "attribLocation" => c.attrib_location(n(0), &t),
                    _ => c.output_location(n(0), &t),
                };
                Ok(Value::from(r as f64))
            })
        }
        "attribs" => {
            let all = host(vm, |h| Ok(h.store.gl(id)?.attribs(n(0))))?;
            let flat = all
                .iter()
                .flat_map(|x| [s(&x.name), Value::from(1.0), Value::from(x.ty.gl() as f64)]);
            let flat = flat.collect();
            Ok(array(vm, flat))
        }
        "uniforms" => {
            let all = host(vm, |h| Ok(h.store.gl(id)?.uniforms(n(0))))?;
            let mut flat = Vec::new();
            for u in &all {
                let (ty, count) = match &u.ty {
                    // One in an array is still an array.
                    Ty::Array(t, n) => ((**t).clone(), if *n == 1 { -1.0 } else { *n as f64 }),
                    t => (t.clone(), 1.0),
                };
                flat.extend([s(&u.name), Value::from(count), Value::from(ty.gl() as f64)]);
                let place = match u.block {
                    Some((b, at, step, lines, rows)) => {
                        let step = if count == 1.0 { 0 } else { step };
                        [
                            b as f64,
                            at as f64,
                            step as f64,
                            lines as f64,
                            rows as u32 as f64,
                        ]
                    }
                    None => [-1.0, -1.0, -1.0, -1.0, 0.0],
                };
                flat.extend(place.map(Value::from));
            }
            Ok(array(vm, flat))
        }
        "blocks" => {
            let all = host(vm, |h| Ok(h.store.gl(id)?.blocks(n(0))))?;
            let flat = all.iter().flat_map(|(name, size, used, at)| {
                [
                    s(name),
                    Value::from(*size as f64),
                    Value::from(used[0]),
                    Value::from(used[1]),
                    Value::from(*at as f64),
                ]
            });
            let flat = flat.collect();
            Ok(array(vm, flat))
        }
        // Location, how many values one has, whole numbers, matrix by rows.
        "uniform" => {
            let data = words(&bytes(vm, 4).unwrap_or_default());
            let matrix = (v[3] >= 0.0).then_some(v[3] != 0.0);
            done(vm, &mut |c| {
                c.set_uniform(v[0] as i32, v[1] as usize, v[2] != 0.0, matrix, &data)
            })
        }
        "getUniform" => {
            let all = host(vm, |h| Ok(h.store.gl(id)?.uniform(n(0), v[1] as i32)))?;
            Ok(array(
                vm,
                all.into_iter().map(|v| Value::from(v as f64)).collect(),
            ))
        }
        "bufferData" => {
            let data = bytes(vm, 2);
            done(vm, &mut |c| {
                c.buffer_data(n(0), v[1].max(0.0) as usize, data.as_deref())
            })
        }
        "bufferPart" => {
            let data = bytes(vm, 2).unwrap_or_default();
            done(vm, &mut |c| c.buffer_part(n(0), v[1] as usize, &data))
        }
        "readBuffer" => {
            let data = host(vm, |h| {
                let c = h.store.gl(id)?;
                Ok(c.read_buffer(n(0), v[1].max(0.0) as usize, v[2] as usize))
            })?;
            vm.bytes_value(&data)
        }
        "texImage" | "texBuffer" => {
            let data = if kind == "texBuffer" {
                Some(from_buffer(vm, 8)?)
            } else {
                bytes(vm, 8)
            };
            done(vm, &mut |c| {
                let shape = (n(6), n(7));
                c.tex_image(
                    n(0),
                    v[1] as usize,
                    n(2),
                    size(3),
                    shape,
                    data.as_deref(),
                    None,
                )
            })
        }
        "texPart" | "texPartBuffer" => {
            let data = if kind == "texPartBuffer" {
                from_buffer(vm, 10)?
            } else {
                bytes(vm, 10).unwrap_or_default()
            };
            let at = [2, 3, 4].map(|i| v[i] as i32);
            done(vm, &mut |c| {
                c.tex_part(n(0), v[1] as usize, at, size(5), (n(8), n(9)), &data, None)
            })
        }
        "texSource" => {
            let Some(((w, hh, data), rows)) = pixels(vm, 8, n(2))? else {
                return Ok(Value::Undefined);
            };
            let sized = [v[3] as usize, v[4] as usize, v[5] as usize];
            let data = fitted(&data, (w, hh), sized);
            done(vm, &mut |c| {
                // A float texture stays one.
                let inner = match (n(2), n(7)) {
                    (0x1908, 0x1406 | 0x140b | 0x8d61) => 0x8814,
                    (0x1907, 0x1406 | 0x140b | 0x8d61) => 0x8815,
                    (i, _) => i,
                };
                c.tex_image(
                    n(0),
                    v[1] as usize,
                    inner,
                    sized,
                    RGBA,
                    Some(&data),
                    Some(rows),
                )
            })
        }
        "texPartSource" => {
            let Some(((w, hh, data), rows)) = pixels(vm, 10, n(8))? else {
                return Ok(Value::Undefined);
            };
            let at = [2, 3, 4].map(|i| v[i] as i32);
            let sized = [v[5] as usize, v[6] as usize, v[7] as usize];
            let data = fitted(&data, (w, hh), sized);
            done(vm, &mut |c| {
                c.tex_part(n(0), v[1] as usize, at, sized, RGBA, &data, Some(rows))
            })
        }
        "readPixels" => {
            let mut data = bytes(vm, 7).unwrap_or_default();
            let at = [0, 1, 2, 3].map(|i| v[i] as i32);
            host(vm, |h| {
                h.store.gl(id)?.read_pixels(at, (n(4), n(5)), &mut data);
                Ok(())
            })?;
            vm.bytes_value(&data)
        }
        "readToBuffer" => {
            let at = [0, 1, 2, 3].map(|i| v[i] as i32);
            done(vm, &mut |c| {
                c.read_to_buffer(at, (n(4), n(5)), v[6] as usize)
            })
        }
        _ => Ok(Value::Undefined),
    }
}

/// The upper left part of a picture, if a script wants less than all; with
/// several layers they are below each other.
fn fitted(data: &[u8], (w, h): (usize, usize), [tw, th, td]: [usize; 3]) -> Vec<u8> {
    if (tw, th * td) == (w, h) {
        return data.to_vec();
    }
    let mut out = vec![0; tw * th * td * 4];
    for y in 0..(th * td).min(h) {
        let n = tw.min(w) * 4;
        out[y * tw * 4..][..n].copy_from_slice(&data[y * w * 4..][..n]);
    }
    out
}

pub(crate) fn install(vm: &mut Vm) {
    native!(vm, "__c_gl", 2, call);
    native!(vm, "__c_glx", 2, other);
}
