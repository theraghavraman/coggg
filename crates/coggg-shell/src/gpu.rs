//! Showing the window with the graphics card (3.7), through `wgpu`: Metal on
//! macOS, Direct3D 12 on Windows, Vulkan or OpenGL on Linux.
//!
//! The window's own parts and the picture of a page in a room are textures of
//! their own. Only the rows that changed go to the card, and the card puts
//! the two together, so a page that changes doesn't make the window copy its
//! whole picture, and toolbar and tabs aren't sent again with each picture of
//! the page. Rooms never touch the card: they keep sending rows of pixels,
//! which the window checks for size as before.
//!
//! Pixels are copied as they are, without filtering, so the picture is the
//! same as the processor's but where the window's parts lie over the page
//! with soft edges.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use winit::event_loop::ActiveEventLoop;
use winit::window::Window;

/// A picture to show: where its top left corner goes in the window, its size
/// and RGBA rows (premultiplied), and the rows that changed since last time
/// (`None`: all of them).
pub struct Layer<'a> {
    pub id: u64,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub pixels: &'a [u8],
    pub changed: Option<(u32, u32)>,
}

/// One picture on the card.
struct Picture {
    texture: wgpu::Texture,
    group: wgpu::BindGroup,
    place: wgpu::Buffer,
    size: (u32, u32),
    id: u64,
}

pub struct Gpu {
    /// None for a card without a window.
    surface: Option<wgpu::Surface<'static>>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    view_format: wgpu::TextureFormat,
    pipeline: wgpu::RenderPipeline,
    over: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    window: Option<Picture>,
    page: Option<Picture>,
    /// The window's picture as last sent, to find the rows that changed.
    sent: Vec<u8>,
    broken: Arc<AtomicBool>,
    /// What draws: "Vulkan, llvmpipe (LLVM 19.1.7, 256 bits)".
    pub name: String,
    /// How long the last pictures took to send and draw, for measuring.
    pub times: Vec<Duration>,
}

const SHADER: &str = r#"
struct Place { rect: vec4<f32>, screen: vec4<f32> };
@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var<uniform> place: Place;

struct Out { @builtin(position) at: vec4<f32> };

@vertex
fn corner(@builtin(vertex_index) i: u32) -> Out {
    let u = f32(i & 1u);
    let v = f32((i >> 1u) & 1u);
    let x = place.rect.x + u * place.rect.z;
    let y = place.rect.y + v * place.rect.w;
    var o: Out;
    o.at = vec4<f32>(x / place.screen.x * 2.0 - 1.0, 1.0 - y / place.screen.y * 2.0, 0.0, 1.0);
    return o;
}

@fragment
fn pixel(o: Out) -> @location(0) vec4<f32> {
    let p = vec2<i32>(o.at.xy) - vec2<i32>(place.rect.xy);
    return textureLoad(picture, p, 0);
}
"#;

/// Wait for a future of `wgpu`: on the systems we draw on, they are ready at
/// once or soon.
pub(crate) fn wait<F: std::future::Future>(f: F) -> F::Output {
    let mut f = std::pin::pin!(f);
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    let start = Instant::now();
    loop {
        if let std::task::Poll::Ready(v) = f.as_mut().poll(&mut cx) {
            return v;
        }
        if start.elapsed() > Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(10));
        } else {
            std::thread::yield_now();
        }
    }
}

/// What became of a picture for the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shown {
    Yes,
    /// It has to be drawn once more, now.
    Again,
    /// The card isn't ready: once more, but not at once.
    Later,
    /// Nobody can see the window (macOS): once more when it can be seen.
    Covered,
}

impl Gpu {
    /// The card for `window`, or why there is none to use.
    pub fn new(event_loop: &ActiveEventLoop, window: &Window) -> Result<Gpu, String> {
        let mut desc = wgpu::InstanceDescriptor::new_with_display_handle(Box::new(
            event_loop.owned_display_handle(),
        ));
        // Only what each system does well; OpenGL where Vulkan isn't there.
        desc.backends = wgpu::Backends::PRIMARY | wgpu::Backends::GL;
        let instance = wgpu::Instance::new(desc);
        // SAFETY: the window outlives the surface; `Win` drops this first.
        let surface = unsafe {
            let target =
                wgpu::SurfaceTargetUnsafe::from_window(window).map_err(|e| e.to_string())?;
            instance.create_surface_unsafe(target)
        }
        .map_err(|e| format!("no surface: {e}"))?;
        let size = window.inner_size();
        Gpu::with(&instance, Some(surface), size.width, size.height)
    }

    /// A card without a window, which draws into pictures that can be read
    /// back: for tests.
    pub fn offscreen() -> Result<Gpu, String> {
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        desc.backends = wgpu::Backends::PRIMARY | wgpu::Backends::GL;
        Gpu::with(&wgpu::Instance::new(desc), None, 1, 1)
    }

    fn with(
        instance: &wgpu::Instance,
        surface: Option<wgpu::Surface<'static>>,
        width: u32,
        height: u32,
    ) -> Result<Gpu, String> {
        let adapter = wait(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            force_fallback_adapter: false,
            compatible_surface: surface.as_ref(),
            apply_limit_buckets: false,
        }))
        .map_err(|e| format!("no graphics card: {e}"))?;
        let info = adapter.get_info();
        // A driver that draws with the processor (llvmpipe, WARP) is slower
        // than CoGgg's own drawing: measured 16 ms a picture against 2.4.
        if surface.is_some()
            && info.device_type == wgpu::DeviceType::Cpu
            && std::env::var_os("COGGG_GPU_SOFTWARE").is_none()
        {
            return Err(format!("{} draws with the processor too", info.name));
        }
        let (device, queue) = wait(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("coggg"),
            required_limits:
                wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits()),
            ..Default::default()
        }))
        .map_err(|e| format!("the card refused: {e}"))?;
        let broken = Arc::new(AtomicBool::new(false));
        let b = broken.clone();
        device.set_device_lost_callback(move |_, _| b.store(true, Ordering::Relaxed));
        let b = broken.clone();
        device.on_uncaptured_error(Arc::new(move |_| b.store(true, Ordering::Relaxed)));

        let (format, alpha_mode) = match &surface {
            Some(surface) => {
                let caps = surface.get_capabilities(&adapter);
                let Some(&format) = caps
                    .formats
                    .iter()
                    .find(|f| !f.has_srgb_suffix())
                    .or(caps.formats.first())
                else {
                    return Err("the window takes no picture format".into());
                };
                let alpha = if caps.alpha_modes.contains(&wgpu::CompositeAlphaMode::Opaque) {
                    wgpu::CompositeAlphaMode::Opaque
                } else {
                    caps.alpha_modes[0]
                };
                (format, alpha)
            }
            None => (
                wgpu::TextureFormat::Rgba8Unorm,
                wgpu::CompositeAlphaMode::Opaque,
            ),
        };
        // A window that wants sRGB gets the same bytes through a plain view.
        let view_format = format.remove_srgb_suffix();
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            color_space: wgpu::SurfaceColorSpace::Auto,
            width: width.max(1),
            height: height.max(1),
            // COGGG_GPU_NO_VSYNC=1 doesn't wait for the screen: for measuring.
            present_mode: match std::env::var_os("COGGG_GPU_NO_VSYNC") {
                Some(_) => wgpu::PresentMode::AutoNoVsync,
                None => wgpu::PresentMode::AutoVsync,
            },
            desired_maximum_frame_latency: 2,
            alpha_mode,
            view_formats: if view_format != format {
                vec![view_format]
            } else {
                vec![]
            },
        };
        if let Some(surface) = &surface {
            surface.configure(&device, &config);
        }

        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let pipes = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |blend: Option<wgpu::BlendState>| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: None,
                layout: Some(&pipes),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("corner"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleStrip,
                    ..Default::default()
                },
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("pixel"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: view_format,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let plain = pipeline(None);
        let over = pipeline(Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING));
        let mut name = format!("{:?}, {}", info.backend, info.name);
        if info.device_type == wgpu::DeviceType::Cpu {
            name += ", a driver that draws with the processor";
        }
        Ok(Gpu {
            surface,
            device,
            queue,
            config,
            view_format,
            pipeline: plain,
            over,
            layout,
            window: None,
            page: None,
            sent: Vec::new(),
            broken,
            name,
            times: Vec::new(),
        })
    }

    /// Whether the card was lost or refused something: the window then goes
    /// back to the processor.
    pub fn broken(&self) -> bool {
        self.broken.load(Ordering::Relaxed)
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        if (width, height) != (self.config.width, self.config.height) && width > 0 && height > 0 {
            self.config.width = width;
            self.config.height = height;
            if let Some(surface) = &self.surface {
                surface.configure(&self.device, &self.config);
            }
        }
    }

    fn texture(&self, w: u32, h: u32, id: u64) -> Picture {
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let place = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 32,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let view = texture.create_view(&Default::default());
        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: place.as_entire_binding(),
                },
            ],
        });
        Picture {
            texture,
            group,
            place,
            size: (w, h),
            id,
        }
    }

    /// Send the rows `a..b` of a picture `w` pixels wide.
    fn send(&self, p: &Picture, pixels: &[u8], w: u32, a: u32, b: u32) {
        let row = w as usize * 4;
        let (a, b) = (a.min(p.size.1), b.min(p.size.1));
        if a >= b || pixels.len() < b as usize * row {
            return;
        }
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &p.texture,
                mip_level: 0,
                origin: wgpu::Origin3d { x: 0, y: a, z: 0 },
                aspect: wgpu::TextureAspect::All,
            },
            &pixels[a as usize * row..b as usize * row],
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row as u32),
                rows_per_image: None,
            },
            wgpu::Extent3d {
                width: w,
                height: b - a,
                depth_or_array_layers: 1,
            },
        );
    }

    fn place(&self, p: &Picture, x: u32, y: u32) {
        let v: [f32; 8] = [
            x as f32,
            y as f32,
            p.size.0 as f32,
            p.size.1 as f32,
            self.config.width as f32,
            self.config.height as f32,
            0.0,
            0.0,
        ];
        let bytes: Vec<u8> = v.iter().flat_map(|f| f.to_ne_bytes()).collect();
        self.queue.write_buffer(&p.place, 0, &bytes);
    }

    /// Send what changed of the window's picture and of the page's. True
    /// if there is something to draw.
    fn send_all(&mut self, window: (u32, u32, &[u8]), page: Option<&Layer>) -> bool {
        let (w, h, pixels) = window;
        if w == 0 || h == 0 || pixels.len() < (w * h * 4) as usize {
            return false;
        }
        self.resize(w, h);
        // The window's own picture: only the rows that differ from last time.
        let fresh = self.window.as_ref().is_none_or(|p| p.size != (w, h));
        if fresh {
            self.window = Some(self.texture(w, h, 0));
            self.sent.clear();
        }
        let row = w as usize * 4;
        let (a, b) = if self.sent.len() != pixels.len() {
            (0, h)
        } else {
            let differs = |y: u32| {
                let r = y as usize * row..(y as usize + 1) * row;
                self.sent[r.clone()] != pixels[r]
            };
            match (0..h).find(|&y| differs(y)) {
                None => (0, 0),
                Some(a) => (a, (a..h).rev().find(|&y| differs(y)).unwrap_or(a) + 1),
            }
        };
        if let Some(p) = &self.window {
            self.send(p, pixels, w, a, b);
            self.place(p, 0, 0);
        }
        if self.sent.len() != pixels.len() {
            self.sent = pixels.to_vec();
        } else if a < b {
            self.sent[a as usize * row..b as usize * row]
                .copy_from_slice(&pixels[a as usize * row..b as usize * row]);
        }
        // The page in a room.
        if let Some(l) = page {
            let renew = self
                .page
                .as_ref()
                .is_none_or(|p| p.size != (l.width, l.height) || p.id != l.id);
            if renew && l.width > 0 && l.height > 0 {
                self.page = Some(self.texture(l.width, l.height, l.id));
            }
            if let Some(p) = &self.page {
                let (a, b) = match (renew, l.changed) {
                    (false, Some(c)) => c,
                    _ => (0, l.height),
                };
                self.send(p, l.pixels, l.width, a, b);
                self.place(p, l.x, l.y);
            }
        }
        true
    }

    /// The orders that put the pictures together in `view`.
    fn orders(&self, view: &wgpu::TextureView, page: bool) -> wgpu::CommandBuffer {
        let mut orders = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = orders.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::WHITE),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            if let (Some(p), true) = (&self.page, page) {
                pass.set_pipeline(&self.pipeline);
                pass.set_bind_group(0, &p.group, &[]);
                pass.draw(0..4, 0..1);
            }
            if let Some(p) = &self.window {
                pass.set_pipeline(&self.over);
                pass.set_bind_group(0, &p.group, &[]);
                pass.draw(0..4, 0..1);
            }
        }
        orders.finish()
    }

    /// Show the window: `window` is its whole picture (with the page's part
    /// left clear when `page` is given), `page` the picture of a page in a
    /// room.
    pub fn show(&mut self, window: (u32, u32, &[u8]), page: Option<Layer>) -> Shown {
        let start = Instant::now();
        if !self.send_all(window, page.as_ref()) {
            return Shown::Later;
        }
        let Some(surface) = &self.surface else {
            return Shown::Later;
        };
        let frame = match surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(f)
            | wgpu::CurrentSurfaceTexture::Suboptimal(f) => f,
            wgpu::CurrentSurfaceTexture::Outdated => {
                surface.configure(&self.device, &self.config);
                return Shown::Again;
            }
            wgpu::CurrentSurfaceTexture::Lost => {
                self.broken.store(true, Ordering::Relaxed);
                return Shown::Again;
            }
            wgpu::CurrentSurfaceTexture::Occluded => return Shown::Covered,
            _ => return Shown::Later,
        };
        let view = frame.texture.create_view(&wgpu::TextureViewDescriptor {
            format: Some(self.view_format),
            ..Default::default()
        });
        self.queue.submit([self.orders(&view, page.is_some())]);
        self.queue.present(frame);
        self.times.push(start.elapsed());
        if self.times.len() > 600 {
            self.times.drain(..300);
        }
        match self.broken() {
            true => Shown::Again,
            false => Shown::Yes,
        }
    }

    /// Put the pictures together as `show` does and read the result back
    /// (RGBA): for tests of a card without a window.
    pub fn picture(&mut self, window: (u32, u32, &[u8]), page: Option<Layer>) -> Option<Vec<u8>> {
        let (w, h, _) = window;
        if !self.send_all(window, page.as_ref()) {
            return None;
        }
        let target = self.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.view_format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = target.create_view(&Default::default());
        // Rows of a copy to a buffer are a multiple of 256 bytes long.
        let row = (w * 4).div_ceil(256) * 256;
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: (row * h) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut copy = self.device.create_command_encoder(&Default::default());
        copy.copy_texture_to_buffer(
            target.as_image_copy(),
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
        self.queue
            .submit([self.orders(&view, page.is_some()), copy.finish()]);
        let slice = buffer.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        self.device.poll(wgpu::PollType::wait_indefinitely()).ok()?;
        let data = slice.get_mapped_range().ok()?;
        let mut out = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h as usize {
            out.extend_from_slice(&data[y * row as usize..y * row as usize + w as usize * 4]);
        }
        let bgra = matches!(self.view_format, wgpu::TextureFormat::Bgra8Unorm);
        if bgra {
            for px in out.chunks_exact_mut(4) {
                px.swap(0, 2);
            }
        }
        Some(out)
    }
}
