//! Does what a context says ([`Order`]) with the graphics card, through
//! `wgpu`. This is the only place where shaders of pages meet the card's
//! driver, and it runs in a process of its own.
//!
//! Nothing here trusts an order: what doesn't make sense, and whatever
//! `wgpu` refuses, breaks the drawer, and the page's own process then goes
//! on without it.

use coggg_gl::card::*;
use coggg_gl::ty::Dim;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use wgpu::TextureFormat as F;

/// Bytes of uniforms written before a new buffer is begun, and the most a
/// shader has.
const CHUNK: usize = 4 << 20;
const MOST_UNIFORMS: usize = 64 << 10;
/// Kept sets of pictures.
const MOST_SETS: usize = 2000;
/// How long the card may take before it counts as broken.
const PATIENCE: Duration = Duration::from_secs(10);

struct Picture {
    texture: wgpu::Texture,
    form: Form,
}

struct Piped {
    pipeline: wgpu::RenderPipeline,
    /// Which layout its pictures have.
    set: Option<Vec<Slot>>,
    strides: Vec<u64>,
    squares: bool,
}

/// Uniforms for drawings that aren't sent yet.
struct Chunk {
    buffer: wgpu::Buffer,
    group: wgpu::BindGroup,
    data: Vec<u8>,
}

/// A pipeline of the drawer's own: fills or copies.
#[derive(Clone, PartialEq, Eq, Hash)]
enum Own {
    Wipe {
        colors: Vec<Option<(Kind, u32)>>,
        deep: Option<Kind>,
        depth: bool,
        stencil: Option<u32>,
        samples: u32,
    },
    Copy {
        from: Kind,
        many: bool,
        to: Kind,
        samples: u32,
        smooth: bool,
        write: u32,
    },
    Show,
}

pub struct Drawer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    broken: Arc<AtomicBool>,
    pub can: Can,
    /// Depth and stencil together.
    both: F,
    pictures: HashMap<u64, Picture>,
    streams: HashMap<u64, wgpu::Buffer>,
    shaders: HashMap<u64, wgpu::ShaderModule>,
    pipes: HashMap<u64, Piped>,
    layouts: HashMap<Vec<Slot>, wgpu::BindGroupLayout>,
    samplers: HashMap<Vec<u8>, wgpu::Sampler>,
    sets: HashMap<(Vec<Slot>, Vec<u8>), wgpu::BindGroup>,
    own: HashMap<Own, wgpu::RenderPipeline>,
    plain: wgpu::BindGroupLayout,
    chunk: Chunk,
    step: usize,
    orders: Option<wgpu::CommandEncoder>,
    pass: Option<(Place, wgpu::RenderPass<'static>)>,
    /// What the orders that aren't sent yet use.
    used: HashSet<u64>,
    /// Say on the error output what is wrong (`COGGG_GPU_ERRORS=1`).
    tell: bool,
}

/// What an order asked for that isn't so.
struct Nonsense;
type Does<T = ()> = Result<T, Nonsense>;

fn compare(f: u32) -> Does<wgpu::CompareFunction> {
    use wgpu::CompareFunction::*;
    Ok(match f {
        0x200 => Never,
        0x201 => Less,
        0x202 => Equal,
        0x203 => LessEqual,
        0x204 => Greater,
        0x205 => NotEqual,
        0x206 => GreaterEqual,
        0x207 => Always,
        _ => return Err(Nonsense),
    })
}

fn stencil_op(o: u32) -> wgpu::StencilOperation {
    use wgpu::StencilOperation::*;
    match o {
        0 => Zero,
        0x1e01 => Replace,
        0x1e02 => IncrementClamp,
        0x1e03 => DecrementClamp,
        0x8507 => IncrementWrap,
        0x8508 => DecrementWrap,
        0x150a => Invert,
        _ => Keep,
    }
}

fn factor(f: u32) -> Does<wgpu::BlendFactor> {
    use wgpu::BlendFactor::*;
    Ok(match f {
        0 => Zero,
        1 => One,
        0x300 => Src,
        0x301 => OneMinusSrc,
        0x302 => SrcAlpha,
        0x303 => OneMinusSrcAlpha,
        0x304 => DstAlpha,
        0x305 => OneMinusDstAlpha,
        0x306 => Dst,
        0x307 => OneMinusDst,
        0x308 => SrcAlphaSaturated,
        0x8001 | 0x8003 => Constant,
        0x8002 | 0x8004 => OneMinusConstant,
        _ => return Err(Nonsense),
    })
}

fn blending(b: [u32; 6]) -> Does<wgpu::BlendState> {
    use wgpu::BlendOperation::*;
    let one = |from: u32, to: u32, how: u32| {
        let operation = match how {
            0x8006 => Add,
            0x8007 => Min,
            0x8008 => Max,
            0x800a => Subtract,
            0x800b => ReverseSubtract,
            _ => return Err(Nonsense),
        };
        let plain = matches!(operation, Min | Max);
        Ok(wgpu::BlendComponent {
            src_factor: if plain {
                wgpu::BlendFactor::One
            } else {
                factor(from)?
            },
            dst_factor: if plain {
                wgpu::BlendFactor::One
            } else {
                factor(to)?
            },
            operation,
        })
    };
    Ok(wgpu::BlendState {
        color: one(b[0], b[1], b[2])?,
        alpha: one(b[3], b[4], b[5])?,
    })
}

fn writes(w: [bool; 4]) -> wgpu::ColorWrites {
    let bits = (0..4).filter(|k| w[*k]).fold(0, |a, k| a | 1 << k);
    wgpu::ColorWrites::from_bits_truncate(bits)
}

fn bits(w: [bool; 4]) -> u32 {
    writes(w).bits()
}

fn view_of(d: Dim) -> wgpu::TextureViewDimension {
    match d {
        Dim::D2 => wgpu::TextureViewDimension::D2,
        Dim::Cube => wgpu::TextureViewDimension::Cube,
        Dim::D3 => wgpu::TextureViewDimension::D3,
        Dim::Array => wgpu::TextureViewDimension::D2Array,
    }
}

/// Corners of a triangle that covers everything.
const COVER: &str = "
struct Numbers { v: array<vec4<f32>, 4> };
@group(0) @binding(0) var<uniform> U: Numbers;
@group(0) @binding(1) var<uniform> W: Numbers;
@vertex fn corner(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    return vec4<f32>(f32(i32(i & 1u) * 4 - 1), f32(i32(i >> 1u) * 4 - 1), U.v[0].x, 1.0);
}
";

impl Drawer {
    /// The card there is; or why it isn't used.
    pub fn new() -> Result<Drawer, String> {
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        // OpenGL can't do all that is asked here.
        desc.backends = wgpu::Backends::PRIMARY;
        let instance = wgpu::Instance::new(desc);
        let adapter = crate::gpu::wait(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter: false,
            compatible_surface: None,
            apply_limit_buckets: false,
        }))
        .map_err(|e| format!("no graphics card: {e}"))?;
        let info = adapter.get_info();
        // A driver that draws with the processor (llvmpipe, WARP) is welcome
        // here: it makes machine code of the shaders, and draws a scene with
        // much to work out three times as fast as CoGgg's own.
        let wished = wgpu::Features::FLOAT32_FILTERABLE
            | wgpu::Features::FLOAT32_BLENDABLE
            | wgpu::Features::DEPTH32FLOAT_STENCIL8;
        let features = adapter.features() & wished;
        let limits = adapter.limits();
        let (device, queue) = crate::gpu::wait(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("coggg pages"),
            required_features: features,
            required_limits: limits.clone(),
            ..Default::default()
        }))
        .map_err(|e| format!("the card refused: {e}"))?;
        let broken = Arc::new(AtomicBool::new(false));
        let b = broken.clone();
        device.set_device_lost_callback(move |_, _| b.store(true, Ordering::Relaxed));
        let b = broken.clone();
        let tell = std::env::var_os("COGGG_GPU_ERRORS").is_some();
        device.on_uncaptured_error(Arc::new(move |e| {
            if tell {
                eprintln!("coggg graphics: {e}");
            }
            b.store(true, Ordering::Relaxed);
        }));
        let most = (limits.max_uniform_buffer_binding_size as usize).min(MOST_UNIFORMS);
        let entry = |binding, visibility| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: true,
                min_binding_size: None,
            },
            count: None,
        };
        let plain = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[
                entry(0, wgpu::ShaderStages::VERTEX_FRAGMENT),
                entry(1, wgpu::ShaderStages::FRAGMENT),
            ],
        });
        let chunk = Chunk::new(&device, &plain, most);
        Ok(Drawer {
            can: Can {
                name: format!("{:?}, {}", info.backend, info.name),
                longest: limits
                    .max_texture_dimension_2d
                    .min(limits.max_texture_dimension_3d * 4),
                smooth_floats: features.contains(wgpu::Features::FLOAT32_FILTERABLE),
                mix_floats: features.contains(wgpu::Features::FLOAT32_BLENDABLE),
                uniforms: most as u32,
                feeds: limits.max_vertex_buffers.min(limits.max_vertex_attributes),
            },
            both: if features.contains(wgpu::Features::DEPTH32FLOAT_STENCIL8) {
                F::Depth32FloatStencil8
            } else {
                F::Depth24PlusStencil8
            },
            step: limits.min_uniform_buffer_offset_alignment.max(64) as usize,
            device,
            queue,
            broken,
            pictures: HashMap::new(),
            streams: HashMap::new(),
            shaders: HashMap::new(),
            pipes: HashMap::new(),
            layouts: HashMap::new(),
            samplers: HashMap::new(),
            sets: HashMap::new(),
            own: HashMap::new(),
            plain,
            chunk,
            orders: None,
            pass: None,
            used: HashSet::new(),
            tell,
        })
    }

    pub fn broken(&self) -> bool {
        self.broken.load(Ordering::Relaxed)
    }

    fn format(&self, k: Kind) -> F {
        match k {
            Kind::Byte => F::Rgba8Unorm,
            Kind::Srgb => F::Rgba8UnormSrgb,
            Kind::Half => F::Rgba16Float,
            Kind::Float => F::Rgba32Float,
            Kind::Int => F::Rgba32Uint,
            Kind::Depth => F::Depth32Float,
            Kind::Both => self.both,
        }
    }

    /// Do what is asked. An answer to a question, empty if it broke.
    pub fn obey(&mut self, o: Order) -> Option<Vec<u8>> {
        let asks = o.asks();
        let r = if self.broken() {
            Err(Nonsense)
        } else {
            self.try_to(o)
        };
        match r {
            Ok(b) => b,
            Err(Nonsense) => {
                self.broken.store(true, Ordering::Relaxed);
                asks.then(Vec::new)
            }
        }
    }

    fn try_to(&mut self, o: Order) -> Does<Option<Vec<u8>>> {
        match o {
            Order::Make { id, form } => self.make(id, form)?,
            Order::Fill {
                id,
                level,
                layer,
                size,
                bytes,
            } => self.fill(id, level, layer, size, &bytes.0)?,
            Order::Drop { ids } => {
                for id in ids {
                    if self.pictures.remove(&id).is_some() {
                        self.sets.clear();
                    }
                    self.streams.remove(&id);
                    self.shaders.remove(&id);
                    self.pipes.remove(&id);
                }
            }
            Order::Stream { id, bytes } => {
                let b = self.device.create_buffer(&wgpu::BufferDescriptor {
                    label: None,
                    size: (bytes.0.len().max(4) as u64).div_ceil(4) * 4,
                    usage: wgpu::BufferUsages::VERTEX
                        | wgpu::BufferUsages::INDEX
                        | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                if bytes.0.len() % 4 != 0 {
                    return Err(Nonsense);
                }
                self.queue.write_buffer(&b, 0, &bytes.0);
                self.streams.insert(id, b);
            }
            Order::Shader { id, text } => {
                let m = self
                    .device
                    .create_shader_module(wgpu::ShaderModuleDescriptor {
                        label: None,
                        source: wgpu::ShaderSource::Wgsl(text.as_str().into()),
                    });
                if self.tell {
                    for m in crate::gpu::wait(m.get_compilation_info()).messages {
                        eprintln!("coggg graphics: {} {:?}\n{text}", m.message, m.location);
                    }
                }
                self.shaders.insert(id, m);
            }
            Order::Pipe { id, pipe } => {
                let p = self.piped(pipe)?;
                self.pipes.insert(id, p);
            }
            Order::Draw { .. } => self.draw(o)?,
            Order::Wipe { .. } => self.wipe(o)?,
            Order::Blit { .. } => self.blit(o)?,
            Order::Read { from, at } => return self.read(from, at).map(Some),
            Order::Show { from, multiply } => return self.show(from, multiply).map(Some),
            Order::Flush {} => self.flush(),
            Order::Done {} => {
                self.flush();
                self.rest()?;
                return Ok(Some(vec![1]));
            }
        }
        Ok(None)
    }

    fn picture(&self, id: u64) -> Does<&Picture> {
        self.pictures.get(&id).ok_or(Nonsense)
    }

    fn make(&mut self, id: u64, form: Form) -> Does {
        let deep = !form.kind.is_color();
        let many = form.samples > 1;
        let mut usage =
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        if !deep && !many {
            usage |= wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::COPY_SRC;
        }
        let size = wgpu::Extent3d {
            width: form.size[0],
            height: form.size[1],
            depth_or_array_layers: form.size[2],
        };
        // So much is never asked for by a page that means well.
        let all = form.size.iter().map(|s| *s as u64).product::<u64>();
        if all == 0 || all > 1 << 28 || !matches!(form.samples, 1 | 4) {
            return Err(Nonsense);
        }
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size,
            mip_level_count: form.levels,
            sample_count: form.samples,
            dimension: if form.dim == Dim::D3 {
                wgpu::TextureDimension::D3
            } else {
                wgpu::TextureDimension::D2
            },
            format: self.format(form.kind),
            usage,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        self.pictures.insert(id, Picture { texture, form });
        Ok(())
    }

    fn fill(&mut self, id: u64, level: u32, layer: u32, size: [u32; 3], b: &[u8]) -> Does {
        // What was said before must not see it.
        if self.used.contains(&id) {
            self.flush();
        }
        let p = self.picture(id)?;
        let each = p.form.kind.bytes();
        let n = size.iter().map(|s| *s as usize).product::<usize>();
        if each == 0 || b.len() != n * each || p.form.samples > 1 {
            return Err(Nonsense);
        }
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &p.texture,
                mip_level: level,
                origin: wgpu::Origin3d {
                    x: 0,
                    y: 0,
                    z: layer,
                },
                aspect: wgpu::TextureAspect::All,
            },
            b,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(size[0] * each as u32),
                rows_per_image: Some(size[1]),
            },
            wgpu::Extent3d {
                width: size[0],
                height: size[1],
                depth_or_array_layers: size[2],
            },
        );
        Ok(())
    }

    /// Send all that was said.
    fn flush(&mut self) {
        self.pass = None;
        if !self.chunk.data.is_empty() {
            self.queue
                .write_buffer(&self.chunk.buffer, 0, &self.chunk.data);
            // Written again only after it is sent.
        }
        if let Some(o) = self.orders.take() {
            self.queue.submit([o.finish()]);
        }
        self.chunk.data.clear();
        self.used.clear();
    }

    /// Wait until the card has nothing to do.
    fn rest(&self) -> Does {
        let r = self.device.poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: Some(PATIENCE),
        });
        if r.is_err() || self.broken() {
            return Err(Nonsense);
        }
        Ok(())
    }

    /// Room for uniforms: where they are.
    fn numbers(&mut self, words: &[u32]) -> Does<u32> {
        let most = self.can.uniforms as usize;
        if words.len() * 4 > most {
            return Err(Nonsense);
        }
        if self.chunk.data.len() + most * 2 > CHUNK {
            self.queue
                .write_buffer(&self.chunk.buffer, 0, &self.chunk.data);
            self.chunk = Chunk::new(&self.device, &self.plain, most);
        }
        let at = self.chunk.data.len();
        self.chunk
            .data
            .extend(words.iter().flat_map(|w| w.to_le_bytes()));
        let end = self.chunk.data.len().div_ceil(self.step) * self.step;
        self.chunk.data.resize(end, 0);
        Ok(at as u32)
    }

    /// A view of one layer to draw into.
    fn target(&self, p: Part) -> Does<(wgpu::TextureView, Option<u32>)> {
        let x = self.picture(p.id)?;
        let solid = x.form.dim == Dim::D3;
        if p.level >= x.form.levels {
            return Err(Nonsense);
        }
        let v = x.texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(if solid {
                wgpu::TextureViewDimension::D3
            } else {
                wgpu::TextureViewDimension::D2
            }),
            base_mip_level: p.level,
            mip_level_count: Some(1),
            base_array_layer: if solid { 0 } else { p.layer },
            array_layer_count: Some(1),
            ..Default::default()
        });
        Ok((v, solid.then_some(p.layer)))
    }

    fn orders(&mut self) -> &mut wgpu::CommandEncoder {
        let d = &self.device;
        self.orders
            .get_or_insert_with(|| d.create_command_encoder(&Default::default()))
    }

    /// Draw into `place` from now on. With `clear` its parts begin so:
    /// colours (none for those that stay), depth and stencil.
    #[allow(clippy::type_complexity)]
    fn enter(
        &mut self,
        place: &Place,
        clear: Option<(Vec<Option<wgpu::Color>>, Option<f32>, Option<u32>)>,
    ) -> Does {
        if clear.is_none() && self.pass.as_ref().is_some_and(|p| p.0 == *place) {
            return Ok(());
        }
        self.pass = None;
        let views: Vec<_> = place
            .colors
            .iter()
            .map(|p| p.map(|p| self.target(p)).transpose())
            .collect::<Result<_, _>>()?;
        let deep = place.depth.map(|p| self.target(p)).transpose()?;
        let kind = match place.depth {
            Some(p) => Some(self.picture(p.id)?.form.kind),
            None => None,
        };
        for p in place.colors.iter().flatten().chain(&place.depth) {
            self.used.insert(p.id);
        }
        let (colors, depth, stencil) = clear.unwrap_or_default();
        let all: Vec<_> = views
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let (view, depth_slice) = v.as_ref()?;
                let c = colors.get(i).copied().flatten();
                Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: *depth_slice,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: c.map_or(wgpu::LoadOp::Load, wgpu::LoadOp::Clear),
                        store: wgpu::StoreOp::Store,
                    },
                })
            })
            .collect();
        let orders = self.orders();
        let pass = orders.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: None,
            color_attachments: &all,
            depth_stencil_attachment: deep.as_ref().map(|(view, _)| {
                wgpu::RenderPassDepthStencilAttachment {
                    view,
                    depth_ops: Some(wgpu::Operations {
                        load: depth.map_or(wgpu::LoadOp::Load, wgpu::LoadOp::Clear),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: (kind == Some(Kind::Both)).then_some(wgpu::Operations {
                        load: stencil.map_or(wgpu::LoadOp::Load, wgpu::LoadOp::Clear),
                        store: wgpu::StoreOp::Store,
                    }),
                }
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        self.pass = Some((place.clone(), pass.forget_lifetime()));
        Ok(())
    }

    fn layout(&mut self, slots: &[Slot]) -> wgpu::BindGroupLayout {
        if let Some(l) = self.layouts.get(slots) {
            return l.clone();
        }
        let mut entries = Vec::new();
        for (i, s) in slots.iter().enumerate() {
            let visibility = if s.vertex {
                wgpu::ShaderStages::VERTEX
            } else {
                wgpu::ShaderStages::FRAGMENT
            };
            use wgpu::{SamplerBindingType as S, TextureSampleType as T};
            let (sample_type, feel) = match s.taste {
                Taste::Smooth => (T::Float { filterable: true }, S::Filtering),
                Taste::Sharp => (T::Float { filterable: false }, S::NonFiltering),
                Taste::Whole => (T::Uint, S::NonFiltering),
                Taste::Depth => (T::Depth, S::NonFiltering),
                Taste::Compare => (T::Depth, S::Comparison),
            };
            entries.push(wgpu::BindGroupLayoutEntry {
                binding: i as u32 * 2,
                visibility,
                ty: wgpu::BindingType::Texture {
                    sample_type,
                    view_dimension: view_of(s.dim),
                    multisampled: false,
                },
                count: None,
            });
            entries.push(wgpu::BindGroupLayoutEntry {
                binding: i as u32 * 2 + 1,
                visibility,
                ty: wgpu::BindingType::Sampler(feel),
                count: None,
            });
        }
        let l = self
            .device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: None,
                entries: &entries,
            });
        self.layouts.insert(slots.to_vec(), l.clone());
        l
    }

    fn piped(&mut self, p: Pipe) -> Does<Piped> {
        let set = self.layout(&p.slots);
        let all = self
            .device
            .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: None,
                bind_group_layouts: &[Some(&self.plain), Some(&set)],
                immediate_size: 0,
            });
        let format = |f: &Feed| {
            use wgpu::VertexFormat::*;
            Ok(match (f.count, f.whole) {
                (1, false) => Float32,
                (2, false) => Float32x2,
                (3, false) => Float32x3,
                (4, false) => Float32x4,
                (1, true) => Uint32,
                (2, true) => Uint32x2,
                (3, true) => Uint32x3,
                (4, true) => Uint32x4,
                _ => return Err(Nonsense),
            })
        };
        let attributes: Vec<_> = p
            .feeds
            .iter()
            .enumerate()
            .map(|(i, f)| {
                Ok([wgpu::VertexAttribute {
                    format: format(f)?,
                    offset: 0,
                    shader_location: i as u32,
                }])
            })
            .collect::<Result<_, Nonsense>>()?;
        let strides: Vec<u64> = p.feeds.iter().map(|f| f.count as u64 * 4).collect();
        let buffers: Vec<_> = p
            .feeds
            .iter()
            .zip(&attributes)
            .zip(&strides)
            .map(|((f, a), s)| {
                Some(wgpu::VertexBufferLayout {
                    array_stride: *s,
                    step_mode: if f.each {
                        wgpu::VertexStepMode::Instance
                    } else {
                        wgpu::VertexStepMode::Vertex
                    },
                    attributes: a,
                })
            })
            .collect();
        let blend = p.blend.map(blending).transpose()?;
        let targets: Vec<_> = p
            .colors
            .iter()
            .map(|c| {
                c.map(|c| wgpu::ColorTargetState {
                    format: self.format(c.kind),
                    blend: blend.filter(|_| c.kind != Kind::Int),
                    write_mask: writes(c.write),
                })
            })
            .collect();
        let face = |s: &[u32]| {
            Ok(wgpu::StencilFaceState {
                compare: compare(s[0])?,
                fail_op: stencil_op(s[1]),
                depth_fail_op: stencil_op(s[2]),
                pass_op: stencil_op(s[3]),
            })
        };
        let stencil = match p.stencil {
            Some(s) => wgpu::StencilState {
                front: face(&s[..4])?,
                back: face(&s[4..])?,
                read_mask: p.stencil_masks[0],
                write_mask: p.stencil_masks[1],
            },
            None => Default::default(),
        };
        let depth_stencil = match p.deep {
            None => None,
            Some(k) if k.is_color() => return Err(Nonsense),
            Some(k) => Some(wgpu::DepthStencilState {
                format: self.format(k),
                depth_write_enabled: Some(p.depth.is_some_and(|d| d[1] != 0)),
                depth_compare: Some(match p.depth {
                    Some(d) => compare(d[0])?,
                    None => wgpu::CompareFunction::Always,
                }),
                stencil,
                bias: match p.offset.map(|o| o.map(f32::from_bits)) {
                    Some([factor, units]) => wgpu::DepthBiasState {
                        constant: units.round() as i32,
                        slope_scale: if factor.is_finite() { factor } else { 0.0 },
                        clamp: 0.0,
                    },
                    None => Default::default(),
                },
            }),
        };
        let vertex = self.shaders.get(&p.vertex).ok_or(Nonsense)?;
        let fragment = self.shaders.get(&p.fragment).ok_or(Nonsense)?;
        let pipeline = self
            .device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: None,
                layout: Some(&all),
                vertex: wgpu::VertexState {
                    module: vertex,
                    entry_point: Some("main"),
                    compilation_options: Default::default(),
                    buffers: &buffers,
                },
                primitive: wgpu::PrimitiveState {
                    topology: match p.shape {
                        0 => wgpu::PrimitiveTopology::TriangleList,
                        1 => wgpu::PrimitiveTopology::LineList,
                        2 => wgpu::PrimitiveTopology::TriangleStrip,
                        _ => return Err(Nonsense),
                    },
                    strip_index_format: None,
                    // Everything is drawn upside down.
                    front_face: if p.ccw {
                        wgpu::FrontFace::Cw
                    } else {
                        wgpu::FrontFace::Ccw
                    },
                    cull_mode: match p.cull {
                        1 => Some(wgpu::Face::Front),
                        2 => Some(wgpu::Face::Back),
                        _ => None,
                    },
                    ..Default::default()
                },
                depth_stencil,
                multisample: wgpu::MultisampleState {
                    count: p.samples,
                    mask: !0,
                    alpha_to_coverage_enabled: p.alpha_to_coverage,
                },
                fragment: Some(wgpu::FragmentState {
                    module: fragment,
                    entry_point: Some("main"),
                    compilation_options: Default::default(),
                    targets: &targets,
                }),
                multiview_mask: None,
                cache: None,
            });
        Ok(Piped {
            pipeline,
            set: (!p.slots.is_empty()).then_some(p.slots),
            strides,
            squares: p.shape == 2,
        })
    }

    fn sampler(&mut self, u: &Use, taste: Taste) -> Does<wgpu::Sampler> {
        let mut key = Vec::new();
        let feel = Use {
            id: 0,
            first: 0,
            count: 0,
            ..*u
        };
        feel.put(&mut key);
        if let Some(s) = self.samplers.get(&key) {
            return Ok(s.clone());
        }
        let wrap = |w: u8| match w {
            0 => wgpu::AddressMode::Repeat,
            1 => wgpu::AddressMode::ClampToEdge,
            _ => wgpu::AddressMode::MirrorRepeat,
        };
        let filter = |smooth: bool| {
            if smooth {
                wgpu::FilterMode::Linear
            } else {
                wgpu::FilterMode::Nearest
            }
        };
        let good = u.least.is_finite() && u.most.is_finite() && u.least >= 0.0;
        if !good || u.most < u.least {
            return Err(Nonsense);
        }
        let s = self.device.create_sampler(&wgpu::SamplerDescriptor {
            label: None,
            address_mode_u: wrap(u.wrap[0]),
            address_mode_v: wrap(u.wrap[1]),
            address_mode_w: wrap(u.wrap[2]),
            mag_filter: filter(u.large),
            min_filter: filter(u.small),
            mipmap_filter: if u.mip == 2 {
                wgpu::MipmapFilterMode::Linear
            } else {
                wgpu::MipmapFilterMode::Nearest
            },
            lod_min_clamp: u.least,
            lod_max_clamp: u.most,
            compare: match taste {
                Taste::Compare => Some(compare(u.compare)?),
                _ => None,
            },
            ..Default::default()
        });
        self.samplers.insert(key, s.clone());
        Ok(s)
    }

    /// The pictures for a drawing as one thing.
    fn set(&mut self, slots: &[Slot], uses: &[Use]) -> Does<wgpu::BindGroup> {
        let mut key = Vec::new();
        uses.iter().for_each(|u| u.put(&mut key));
        let key = (slots.to_vec(), key);
        if let Some(g) = self.sets.get(&key) {
            return Ok(g.clone());
        }
        if uses.len() != slots.len() {
            return Err(Nonsense);
        }
        let layout = self.layout(slots);
        let mut parts = Vec::new();
        for (u, s) in uses.iter().zip(slots) {
            let sampler = self.sampler(u, s.taste)?;
            let p = self.picture(u.id)?;
            if p.form.dim != s.dim || u.first + u.count > p.form.levels || u.count == 0 {
                return Err(Nonsense);
            }
            let view = p.texture.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(view_of(s.dim)),
                base_mip_level: u.first,
                mip_level_count: Some(u.count),
                aspect: match p.form.kind {
                    Kind::Both | Kind::Depth => wgpu::TextureAspect::DepthOnly,
                    _ => wgpu::TextureAspect::All,
                },
                ..Default::default()
            });
            parts.push((view, sampler));
        }
        let entries: Vec<_> = parts
            .iter()
            .enumerate()
            .flat_map(|(i, (v, s))| {
                [
                    wgpu::BindGroupEntry {
                        binding: i as u32 * 2,
                        resource: wgpu::BindingResource::TextureView(v),
                    },
                    wgpu::BindGroupEntry {
                        binding: i as u32 * 2 + 1,
                        resource: wgpu::BindingResource::Sampler(s),
                    },
                ]
            })
            .collect();
        let g = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &layout,
            entries: &entries,
        });
        if self.sets.len() >= MOST_SETS {
            self.sets.clear();
        }
        self.sets.insert(key, g.clone());
        Ok(g)
    }

    fn draw(&mut self, o: Order) -> Does {
        let Order::Draw {
            pipe,
            place,
            uniforms,
            textures,
            streams,
            list,
            first,
            count,
            copies,
            range,
            scissor,
            reference,
            color,
        } = o
        else {
            return Err(Nonsense);
        };
        let slots = self.pipes.get(&pipe).ok_or(Nonsense)?.set.clone();
        let set = match &slots {
            Some(s) => self.set(s, &textures)?,
            None => self.set(&[], &[])?,
        };
        self.used.extend(textures.iter().map(|t| t.id));
        let at = [self.numbers(&uniforms[0].0)?, self.numbers(&uniforms[1].0)?];
        self.enter(&place, None)?;
        let Some((_, pass)) = &mut self.pass else {
            return Err(Nonsense);
        };
        let p = self.pipes.get(&pipe).ok_or(Nonsense)?;
        pass.set_pipeline(&p.pipeline);
        pass.set_bind_group(0, &self.chunk.group, &at);
        pass.set_bind_group(1, &set, &[]);
        if streams.len() != p.strides.len() {
            return Err(Nonsense);
        }
        for (i, (s, stride)) in streams.iter().zip(&p.strides).enumerate() {
            let b = self.streams.get(s).ok_or(Nonsense)?;
            let from = if p.squares { first as u64 * stride } else { 0 };
            if from >= b.size() {
                return Err(Nonsense);
            }
            pass.set_vertex_buffer(i as u32, b.slice(from..));
        }
        let (w, h) = (place.width as f32, place.height as f32);
        let inside = |v: f32| (0.0..=1.0).contains(&v);
        let [x, y, sw, sh] = scissor;
        let fits = x.checked_add(sw).is_some_and(|r| r <= place.width)
            && y.checked_add(sh).is_some_and(|b| b <= place.height);
        if !inside(range[0]) || !inside(range[1]) || range[0] > range[1] || !fits {
            return Err(Nonsense);
        }
        pass.set_viewport(0.0, 0.0, w, h, range[0], range[1]);
        pass.set_scissor_rect(x, y, sw, sh);
        pass.set_stencil_reference(reference);
        let [r, g, b, a] = color.map(|v| v as f64);
        pass.set_blend_constant(wgpu::Color { r, g, b, a });
        let end = first.checked_add(count).ok_or(Nonsense)?;
        if p.squares {
            pass.draw(0..4, 0..count);
        } else if let Some(l) = list {
            let b = self.streams.get(&l).ok_or(Nonsense)?;
            pass.set_index_buffer(b.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..count, 0, 0..copies);
        } else {
            pass.draw(first..end, 0..copies);
        }
        Ok(())
    }

    fn wipe(&mut self, o: Order) -> Does {
        let Order::Wipe {
            place,
            colors,
            color,
            depth,
            stencil,
            stencil_mask,
            scissor,
        } = o
        else {
            return Err(Nonsense);
        };
        let kind = |p: &Option<Part>| -> Does<Option<(Kind, u32)>> {
            let p = match p {
                Some(p) => &self.picture(p.id)?.form,
                None => return Ok(None),
            };
            Ok(Some((p.kind, p.samples)))
        };
        let kinds = place
            .colors
            .iter()
            .map(kind)
            .collect::<Result<Vec<_>, _>>()?;
        let deep = kind(&place.depth)?;
        let samples = kinds.iter().flatten().chain(&deep).next();
        let samples = samples.ok_or(Nonsense)?.1;
        let write = |i: usize| {
            colors
                .get(i)
                .copied()
                .flatten()
                .map_or(0, |c| bits(c.write))
        };
        let whole = scissor == [0, 0, place.width, place.height];
        let clean = (0..kinds.len()).all(|i| matches!(write(i), 0 | 15));
        if whole && clean && (stencil.is_none() || stencil_mask & 255 == 255) {
            let all = kinds
                .iter()
                .enumerate()
                .map(|(i, k)| {
                    let (k, _) = (*k)?;
                    (write(i) == 15).then(|| {
                        let [r, g, b, a] = color.map(|c| match k {
                            Kind::Int => c as f64,
                            _ => f32::from_bits(c) as f64,
                        });
                        wgpu::Color { r, g, b, a }
                    })
                })
                .collect();
            let depth = depth.filter(|_| deep.is_some());
            return self.enter(&place, Some((all, depth, stencil)));
        }
        let own = Own::Wipe {
            colors: kinds
                .iter()
                .enumerate()
                .map(|(i, k)| k.map(|k| (k.0, write(i))))
                .collect(),
            deep: deep.map(|d| d.0),
            depth: depth.is_some() && deep.is_some(),
            stencil: stencil
                .filter(|_| deep.is_some_and(|d| d.0 == Kind::Both))
                .map(|_| stencil_mask & 255),
            samples,
        };
        let pipeline = self.own(own)?;
        let mut v = [0; 16];
        v[0] = depth.unwrap_or(0.0).to_bits();
        v[4..8].copy_from_slice(&color);
        let at = self.numbers(&v)?;
        self.enter(&place, None)?;
        self.cover(&pipeline, at, None, &place, scissor, stencil.unwrap_or(0))
    }

    /// Draw over all of `scissor`.
    fn cover(
        &mut self,
        pipeline: &wgpu::RenderPipeline,
        at: u32,
        set: Option<&wgpu::BindGroup>,
        place: &Place,
        [x, y, w, h]: [u32; 4],
        reference: u32,
    ) -> Does {
        let Some((_, pass)) = &mut self.pass else {
            return Err(Nonsense);
        };
        let fits = x.checked_add(w).is_some_and(|r| r <= place.width)
            && y.checked_add(h).is_some_and(|b| b <= place.height);
        if !fits {
            return Err(Nonsense);
        }
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &self.chunk.group, &[at, at]);
        if let Some(s) = set {
            pass.set_bind_group(1, s, &[]);
        }
        pass.set_viewport(0.0, 0.0, place.width as f32, place.height as f32, 0.0, 1.0);
        pass.set_scissor_rect(x, y, w, h);
        pass.set_stencil_reference(reference);
        pass.draw(0..3, 0..1);
        Ok(())
    }

    /// A pipeline of its own, made once.
    fn own(&mut self, own: Own) -> Does<wgpu::RenderPipeline> {
        if let Some(p) = self.own.get(&own) {
            return Ok(p.clone());
        }
        let mut text = COVER.to_string();
        let mut targets = Vec::new();
        let mut depth_stencil = None;
        let mut samples = 1;
        let always = wgpu::CompareFunction::Always;
        match &own {
            Own::Wipe {
                colors,
                deep,
                depth,
                stencil,
                samples: n,
            } => {
                samples = *n;
                let (mut out, mut set) = (String::new(), String::new());
                for (i, c) in colors.iter().enumerate() {
                    targets.push(c.map(|(k, w)| wgpu::ColorTargetState {
                        format: self.format(k),
                        blend: None,
                        write_mask: wgpu::ColorWrites::from_bits_truncate(w),
                    }));
                    let Some((k, _)) = c else { continue };
                    let (ty, v) = if *k == Kind::Int {
                        ("u32", "bitcast<vec4<u32>>(W.v[1])")
                    } else {
                        ("f32", "W.v[1]")
                    };
                    out += &format!("@location({i}) c{i}: vec4<{ty}>,\n");
                    set += &format!("o.c{i} = {v};\n");
                }
                if out.is_empty() {
                    text += "@fragment fn pixel() {}\n";
                } else {
                    text += &format!(
                        "struct Out {{\n{out}}};\n@fragment fn pixel() -> Out {{ var o: Out;\n{set}return o; }}\n"
                    );
                }
                let face = wgpu::StencilFaceState {
                    compare: always,
                    fail_op: wgpu::StencilOperation::Keep,
                    depth_fail_op: wgpu::StencilOperation::Keep,
                    pass_op: wgpu::StencilOperation::Replace,
                };
                depth_stencil = deep.map(|k| wgpu::DepthStencilState {
                    format: self.format(k),
                    depth_write_enabled: Some(*depth),
                    depth_compare: Some(always),
                    stencil: match stencil {
                        Some(m) => wgpu::StencilState {
                            front: face,
                            back: face,
                            read_mask: 255,
                            write_mask: *m,
                        },
                        None => Default::default(),
                    },
                    bias: Default::default(),
                });
            }
            Own::Copy {
                from,
                many,
                to,
                samples: n,
                smooth,
                write,
            } => {
                samples = *n;
                let deep = !to.is_color();
                let kind = match (from, many) {
                    (Kind::Depth | Kind::Both, false) => "texture_depth_2d",
                    (Kind::Depth | Kind::Both, true) => "texture_depth_multisampled_2d",
                    (Kind::Int, _) => "texture_2d<u32>",
                    _ => "texture_2d<f32>",
                };
                if deep == from.is_color() {
                    return Err(Nonsense);
                }
                text += &format!(
                    "@group(1) @binding(0) var T: {kind};\n@group(1) @binding(1) var S: sampler;\n"
                );
                // Where it comes from; outside there is nothing.
                let find = "let s = W.v[1]; let g = W.v[2];
let p = s.xy + (at.xy - g.xy) / (g.zw - g.xy) * (s.zw - s.xy);
let n = vec2<f32>(textureDimensions(T));
if (p.x < 0.0 || p.y < 0.0 || p.x >= n.x || p.y >= n.y) { discard; }\n";
                let load = "textureLoad(T, vec2<i32>(p), 0)";
                text += &if deep {
                    format!("@fragment fn pixel(@builtin(position) at: vec4<f32>) -> @builtin(frag_depth) f32 {{ {find} return {load}; }}\n")
                } else if *from == Kind::Int {
                    format!("@fragment fn pixel(@builtin(position) at: vec4<f32>) -> @location(0) vec4<u32> {{ {find} return {load}; }}\n")
                } else {
                    let v = if *smooth {
                        "textureSampleLevel(T, S, p / n, 0.0)"
                    } else {
                        load
                    };
                    format!("@fragment fn pixel(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {{ {find} return {v}; }}\n")
                };
                if deep {
                    depth_stencil = Some(wgpu::DepthStencilState {
                        format: self.format(*to),
                        depth_write_enabled: Some(true),
                        depth_compare: Some(always),
                        stencil: Default::default(),
                        bias: Default::default(),
                    });
                } else {
                    targets.push(Some(wgpu::ColorTargetState {
                        format: self.format(*to),
                        blend: None,
                        write_mask: wgpu::ColorWrites::from_bits_truncate(*write),
                    }));
                }
            }
            Own::Show => {
                text += "@group(1) @binding(0) var T: texture_2d<f32>;\n@group(1) @binding(1) var S: sampler;
@fragment fn pixel(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let n = vec2<i32>(textureDimensions(T));
    let c = textureLoad(T, vec2<i32>(i32(at.x), n.y - 1 - i32(at.y)), 0);
    return vec4<f32>(c.rgb * mix(1.0, c.a, W.v[1].x), c.a);
}\n";
                targets.push(Some(wgpu::ColorTargetState {
                    format: F::Rgba8Unorm,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                }));
            }
        }
        let module = self
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: None,
                source: wgpu::ShaderSource::Wgsl(text.into()),
            });
        let set = self.source_layout(&own);
        let mut groups = vec![Some(&self.plain)];
        groups.extend(set.iter().map(Some));
        let layout = self
            .device
            .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: None,
                bind_group_layouts: &groups,
                immediate_size: 0,
            });
        let p = self
            .device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: None,
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("corner"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: Default::default(),
                depth_stencil,
                multisample: wgpu::MultisampleState {
                    count: samples,
                    ..Default::default()
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("pixel"),
                    compilation_options: Default::default(),
                    targets: &targets,
                }),
                multiview_mask: None,
                cache: None,
            });
        self.own.insert(own, p.clone());
        Ok(p)
    }

    /// How the picture that is copied from is bound.
    fn source_layout(&self, own: &Own) -> Option<wgpu::BindGroupLayout> {
        use wgpu::{SamplerBindingType as S, TextureSampleType as T};
        let (sample_type, multisampled, feel) = match own {
            Own::Wipe { .. } => return None,
            Own::Show => (T::Float { filterable: false }, false, S::NonFiltering),
            Own::Copy {
                from, many, smooth, ..
            } => {
                let t = match from {
                    Kind::Depth | Kind::Both => T::Depth,
                    Kind::Int => T::Uint,
                    _ => T::Float {
                        filterable: *smooth,
                    },
                };
                let feel = if *smooth {
                    S::Filtering
                } else {
                    S::NonFiltering
                };
                (t, *many, feel)
            }
        };
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty,
            count: None,
        };
        Some(
            self.device
                .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: None,
                    entries: &[
                        entry(
                            0,
                            wgpu::BindingType::Texture {
                                sample_type,
                                view_dimension: wgpu::TextureViewDimension::D2,
                                multisampled,
                            },
                        ),
                        entry(1, wgpu::BindingType::Sampler(feel)),
                    ],
                }),
        )
    }

    /// Copy with `own` from `view` into `place`.
    fn copy(
        &mut self,
        own: Own,
        view: &wgpu::TextureView,
        numbers: [f32; 16],
        place: &Place,
        scissor: [u32; 4],
    ) -> Does {
        let smooth = matches!(own, Own::Copy { smooth: true, .. });
        let pipeline = self.own(own.clone())?;
        let layout = self.source_layout(&own).ok_or(Nonsense)?;
        let filter = if smooth {
            wgpu::FilterMode::Linear
        } else {
            wgpu::FilterMode::Nearest
        };
        let sampler = self.device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: filter,
            min_filter: filter,
            ..Default::default()
        });
        let set = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ],
        });
        let at = self.numbers(&numbers.map(f32::to_bits))?;
        self.enter(place, None)?;
        self.cover(&pipeline, at, Some(&set), place, scissor, 0)
    }

    /// A picture with one sample a pixel of one with more.
    fn mixed(&mut self, p: Part) -> Does<(wgpu::Texture, wgpu::TextureView)> {
        self.pass = None;
        self.used.insert(p.id);
        let (from, _) = self.target(p)?;
        let form = self.picture(p.id)?.form;
        let t = self.scratch(form.size[0], form.size[1], self.format(form.kind));
        let view = t.create_view(&Default::default());
        let orders = self.orders();
        orders.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: None,
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &from,
                depth_slice: None,
                resolve_target: Some(&view),
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        Ok((t, view))
    }

    fn scratch(&self, width: u32, height: u32, format: F) -> wgpu::Texture {
        self.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        })
    }

    fn blit(&mut self, o: Order) -> Does {
        let Order::Blit {
            from,
            to,
            source,
            goal,
            smooth,
            scissor,
            write,
        } = o
        else {
            return Err(Nonsense);
        };
        let a = self.picture(from.id)?.form;
        let b = self.picture(to.id)?.form;
        if a.dim == Dim::D3 || from.id == to.id && from.level == to.level && from.layer == to.layer
        {
            return Err(Nonsense);
        }
        let size = |n: u32| (n >> to.level).max(1);
        let place = Place {
            colors: if b.kind.is_color() {
                vec![Some(to)]
            } else {
                vec![]
            },
            depth: (!b.kind.is_color()).then_some(to),
            width: size(b.size[0]),
            height: size(b.size[1]),
        };
        // Only where it goes.
        let low = |v: f32| v.clamp(0.0, 65536.0) as u32;
        let (x0, x1) = (low(goal[0].min(goal[2])), low(goal[0].max(goal[2])));
        let (y0, y1) = (low(goal[1].min(goal[3])), low(goal[1].max(goal[3])));
        let (l, b0) = (x0.max(scissor[0]), y0.max(scissor[1]));
        let r = x1
            .min(scissor[0].saturating_add(scissor[2]))
            .min(place.width);
        let t = y1
            .min(scissor[1].saturating_add(scissor[3]))
            .min(place.height);
        if l >= r || b0 >= t {
            return Ok(());
        }
        let many = a.samples > 1;
        let deep = !a.kind.is_color();
        let kept;
        let view = if many && !deep {
            kept = self.mixed(from)?;
            kept.1.clone()
        } else {
            self.used.insert(from.id);
            let p = self.picture(from.id)?;
            p.texture.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2),
                base_mip_level: from.level,
                mip_level_count: Some(1),
                base_array_layer: from.layer,
                array_layer_count: Some(1),
                aspect: if deep {
                    wgpu::TextureAspect::DepthOnly
                } else {
                    wgpu::TextureAspect::All
                },
                ..Default::default()
            })
        };
        let can = match a.kind {
            Kind::Float => self.can.smooth_floats,
            k => k.is_color() && k != Kind::Int,
        };
        let own = Own::Copy {
            from: a.kind,
            many: many && deep,
            to: b.kind,
            samples: b.samples,
            smooth: smooth && can,
            write: bits(write),
        };
        let mut v = [0.0; 16];
        v[4..8].copy_from_slice(&source);
        v[8..12].copy_from_slice(&goal);
        self.copy(own, &view, v, &place, [l, b0, r - l, t - b0])
    }

    /// The pixels of a part of a texture, row by row.
    fn pixels(
        &mut self,
        t: &wgpu::Texture,
        level: u32,
        [x, y, w, h]: [u32; 4],
        z: u32,
        each: u32,
    ) -> Does<Vec<u8>> {
        self.pass = None;
        let row = (w * each).div_ceil(256) * 256;
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: row as u64 * h as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        self.orders().copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: t,
                mip_level: level,
                origin: wgpu::Origin3d { x, y, z },
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: None,
                },
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        self.flush();
        let slice = buffer.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        self.rest()?;
        let data = slice.get_mapped_range().map_err(|_| Nonsense)?;
        let mut out = Vec::with_capacity((w * h * each) as usize);
        for y in 0..h as usize {
            let from = y * row as usize;
            out.extend_from_slice(&data[from..from + (w * each) as usize]);
        }
        Ok(out)
    }

    fn read(&mut self, p: Part, at: [u32; 4]) -> Does<Vec<u8>> {
        let form = self.picture(p.id)?.form;
        let size = |n: u32| (n >> p.level).max(1);
        let [x, y, w, h] = at;
        let inside = x.checked_add(w).is_some_and(|r| r <= size(form.size[0]))
            && y.checked_add(h).is_some_and(|t| t <= size(form.size[1]));
        if !form.kind.is_color() || !inside || w == 0 || h == 0 {
            return Err(Nonsense);
        }
        let each = form.kind.bytes() as u32;
        if form.samples > 1 {
            let (t, _) = self.mixed(p)?;
            return self.pixels(&t, 0, at, 0, each);
        }
        let t = self.picture(p.id)?.texture.clone();
        self.pixels(&t, p.level, at, p.layer, each)
    }

    fn show(&mut self, p: Part, multiply: bool) -> Does<Vec<u8>> {
        let form = self.picture(p.id)?.form;
        if form.kind != Kind::Byte || form.dim != Dim::D2 {
            return Err(Nonsense);
        }
        let kept;
        let view = if form.samples > 1 {
            kept = self.mixed(p)?;
            kept.1.clone()
        } else {
            self.used.insert(p.id);
            self.target(p)?.0
        };
        let [w, h, _] = form.size;
        // A picture of its own, known only for a moment.
        let id = u64::MAX;
        let t = self.scratch(w, h, F::Rgba8Unorm);
        let shown = Picture {
            texture: t.clone(),
            form: Form {
                samples: 1,
                levels: 1,
                ..form
            },
        };
        self.pictures.insert(id, shown);
        let place = Place {
            colors: vec![Some(Part {
                id,
                level: 0,
                layer: 0,
            })],
            depth: None,
            width: w,
            height: h,
        };
        let mut v = [0.0; 16];
        v[4] = multiply as u32 as f32;
        let r = self.copy(Own::Show, &view, v, &place, [0, 0, w, h]);
        self.pictures.remove(&id);
        r?;
        self.pixels(&t, 0, [0, 0, w, h], 0, 4)
    }
}

impl Chunk {
    fn new(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, most: usize) -> Chunk {
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: (CHUNK + most) as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let part = || {
            wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                buffer: &buffer,
                offset: 0,
                size: std::num::NonZeroU64::new(most as u64),
            })
        };
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: part(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: part(),
                },
            ],
        });
        Chunk {
            buffer,
            group,
            data: Vec::new(),
        }
    }
}

/// A card of this same process: for tests, and to measure without the way
/// between processes.
pub struct Near(pub Drawer);

impl Card for Near {
    fn can(&self) -> &Can {
        &self.0.can
    }
    fn say(&mut self, o: Order) {
        self.0.obey(o);
    }
    fn ask(&mut self, o: Order) -> Option<Vec<u8>> {
        self.0.obey(o).filter(|b| !b.is_empty())
    }
    fn gone(&self) -> bool {
        self.0.broken()
    }
}
