//! The GPU glass renderer: draws a [`Scene`] with real backdrop blur.
//!
//! Each frame:
//! 1. render the backdrop into an offscreen half-float texture;
//! 2. blur it with a dual Kawase chain sized from the `glass.surface.*.blur` tokens;
//!    The scene's backdrop items (fills, text, pictures: Studio's canvas) are drawn
//!    into it over the sky, so glass blurs them.
//! 3. copy the backdrop to the target, then draw every item in one instanced pass,
//!    split only where the texture an item reads changes (the glyph atlas, a
//!    picture). Glass (`crate::lens`) samples the blurred backdrop under itself, bent
//!    along its edge with a faint prism, saturates and tints it, and adds inner
//!    light, the bezel's sheen, a rim, the edge catching the light, grain and the
//!    glint band.
//!
//! Steps 1 and 2 run only when what is behind the glass changed.
//!
//! Per frame only transforms, opacity and shader parameters change, plus glyphs and
//! pictures seen for the first time (motion cost).

mod content;
mod timer;

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use bytemuck::{Pod, Zeroable};
use glint_core::tokens::{Color, Theme, Tokens};

use crate::scene::{Edge, Item, Rect, Scene, Surface, Turn};
use crate::sheet::raster::{ink, window_alpha as flat_alpha};
use crate::sky;
use crate::text::Fonts;
use content::{Bind, Content};
pub use timer::{GpuTimer, Timing};

/// Format of the offscreen backdrop and blur chain: half float avoids banding in
/// dark blurred gradients.
const BACKDROP_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// The most views (textures and buffers) bound at once. wgpu's DX12 device keeps a
/// shader-visible heap of this many from its start, 1,000,000 by default: about 30 MB
/// of memory and as much of the GPU's, held for nothing. The renderer
/// binds a few dozen of its own and one per picture drawn lately (`content::KEEP`):
/// hundreds at most, so this leaves a hundredfold.
const VIEWS: u32 = 65_536;

/// Why the GPU could not be used.
#[derive(Debug, thiserror::Error)]
pub enum GpuError {
    /// No adapter matched.
    #[error("no GPU adapter: {0}")]
    Adapter(String),
    /// The device could not be created.
    #[error("cannot open the GPU: {0}")]
    Device(String),
    /// A surface could not be created for the window.
    #[error("cannot draw to the window: {0}")]
    Surface(String),
}

/// One graphics device, shared by everything that draws.
pub struct Gpu {
    /// The wgpu instance.
    pub instance: wgpu::Instance,
    /// The chosen adapter.
    pub adapter: wgpu::Adapter,
    /// The device.
    pub device: wgpu::Device,
    /// Its queue.
    pub queue: wgpu::Queue,
    /// Whether GPU timestamps are available.
    pub timestamps: bool,
    /// Why it can draw no more, once it cannot.
    failure: Arc<OnceLock<String>>,
}

impl Gpu {
    /// Opens the high-performance adapter: DX12 on Windows, any native backend
    /// elsewhere. `surface` restricts the choice to adapters that can present to it.
    pub fn new(
        instance: wgpu::Instance,
        surface: Option<&wgpu::Surface<'_>>,
    ) -> Result<Self, GpuError> {
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter: false,
            compatible_surface: surface,
            ..Default::default()
        }))
        .map_err(|e| GpuError::Adapter(e.to_string()))?;
        let timing =
            wgpu::Features::TIMESTAMP_QUERY | wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS;
        let timestamps = adapter.features().contains(timing);
        let required_features = if timestamps {
            timing
        } else {
            wgpu::Features::empty()
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("glint"),
            required_features,
            required_limits: wgpu::Limits {
                max_non_sampler_bindings: VIEWS,
                // As wide as the GPU can: a window over several displays is wider
                // than wgpu's own limit.
                max_texture_dimension_2d: adapter.limits().max_texture_dimension_2d,
                ..wgpu::Limits::default()
            },
            // Memory in blocks of 8 to 64 MB as it is needed, not 128 to 256 MB
            // reserved at the first texture: the window's few textures
            // never fill one, and a frame costs the same.
            memory_hints: wgpu::MemoryHints::MemoryUsage,
            ..Default::default()
        }))
        .map_err(|e| GpuError::Device(e.to_string()))?;
        Ok(Self {
            instance,
            adapter,
            device,
            queue,
            timestamps,
            failure: Arc::default(),
        })
    }

    /// From now on an error, or the device going (its driver updated or reset, the
    /// card asleep or unplugged), is kept for [`Gpu::failed`]: wgpu ends the program
    /// on the first and says nothing of the second.
    pub fn watch(&self) {
        let told = Arc::clone(&self.failure);
        self.device
            .set_device_lost_callback(move |reason, message| {
                let _ = told.set(format!("device lost ({reason:?}): {message}"));
            });
        let told = Arc::clone(&self.failure);
        self.device
            .on_uncaptured_error(Arc::new(move |error: wgpu::Error| {
                let _ = told.set(error.to_string());
            }));
    }

    /// Why nothing more can be drawn with it, once that is so and it was watched: it
    /// and all that was made on it must be let go and made again.
    pub fn failed(&self) -> Option<&str> {
        self.failure.get().map(String::as_str)
    }

    /// A window's size as its surface may have it: a pixel at least (minimized, it has
    /// none), at most the widest picture the GPU takes.
    pub fn surface_size(&self, (width, height): (u32, u32)) -> (u32, u32) {
        let most = self.device.limits().max_texture_dimension_2d.max(1);
        (width.clamp(1, most), height.clamp(1, most))
    }

    /// Whether what draws is a program: there is no GPU, or none for now.
    pub fn software(&self) -> bool {
        self.adapter.get_info().device_type == wgpu::DeviceType::Cpu
    }

    /// A DX12-first instance. Nothing is drawn indirectly, so the
    /// compute pipelines wgpu builds with every device to check indirect calls are
    /// left out. Shaders are built by `dxcompiler.dll` where the setup put
    /// it beside the app, in a third of the time Windows' own compiler takes, and by
    /// Windows' own where it is missing (wgpu's `Auto`).
    pub fn instance() -> wgpu::Instance {
        let backends = if cfg!(windows) {
            wgpu::Backends::DX12
        } else {
            wgpu::Backends::PRIMARY
        };
        wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends,
            flags: wgpu::InstanceFlags::from_build_config()
                .difference(wgpu::InstanceFlags::VALIDATION_INDIRECT_CALL),
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        })
    }

    /// Adapter name and backend, for reports.
    pub fn describe(&self) -> String {
        let info = self.adapter.get_info();
        format!(
            "{} ({:?}, driver {})",
            info.name, info.backend, info.driver_info
        )
    }
}

/// Where a scene lands on the target: stage pixels map to physical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    /// Physical px of the stage origin.
    pub x: f32,
    /// Physical px of the stage origin.
    pub y: f32,
    /// Physical px per stage px.
    pub scale: f32,
}

impl Viewport {
    /// Fits a `stage` centered into a `w` by `h` physical region at `(x, y)`.
    pub fn fit(stage: (f64, f64), x: f32, y: f32, w: f32, h: f32) -> Self {
        let scale = (w / stage.0 as f32).min(h / stage.1 as f32);
        Self {
            x: x + (w - stage.0 as f32 * scale) / 2.0,
            y: y + (h - stage.1 as f32 * scale) / 2.0,
            scale,
        }
    }
}

/// A flat rectangle for debug overlays (the motion lab's frame-time graph).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Solid {
    /// Physical px.
    pub rect: [f32; 4],
    /// Straight (not premultiplied) linear RGBA.
    pub color: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
struct Globals {
    screen: [f32; 2],
    time: f32,
    scale: f32,
    sky0: [f32; 4],
    sky1: [f32; 4],
    sky2: [f32; 4],
    glow: [f32; 4],
    accent: [f32; 4],
    tint: [f32; 4],
    glass: [f32; 4],
    shadow: [f32; 4],
    shadow_geo: [f32; 4],
    text: [f32; 4],
    /// x: stand-in content strength in the backdrop (0 or 1); y: how much of the
    /// cool light's glow lights the glass rim.
    extras: [f32; 4],
    /// The sky's stops, sRGB: the sky is mixed in sRGB, as the CPU raster mixes it.
    sky_srgb: [[f32; 4]; 3],
    /// The sky's lights (`sky::lights`): center across and down, size across and
    /// down, fractions of the window.
    lights: [[f32; 4]; 3],
    /// Their colors, sRGB; alpha: the palette's `light_alpha` times their strength.
    light_colors: [[f32; 4]; 3],
    /// x: the warm haze (`haze` times the warm light's alpha); y: `sky::FALLOFF`.
    haze: [f32; 4],
    /// Liquid glass (`lens`): bezel, refraction (logical px), dispersion, highlight
    /// width (logical px).
    lens: [f32; 4],
    /// Toward the light (across, down), the edge facing it, the far edge's reflection.
    light: [f32; 4],
    /// The pointer as a light: where it is (physical px), its strength,
    /// how far it reaches (physical px).
    pointer: [f32; 4],
    /// The line along an edge that catches it (physical px), how far that line and
    /// the glass under it turn to its light, how far toward glacier that light is.
    pointer_look: [f32; 4],
    /// The near shadow: offset y, blur, spread (logical px), strength.
    contact: [f32; 4],
    /// The light a glint and the pointer turn white toward: glacier.
    lit: [f32; 4],
    /// The intro's ink stops, sRGB; alpha: where each sits along it.
    intro_ink: [[f32; 4]; 4],
    /// Its ground's lights: where (shares across and down), how far they reach (a
    /// share of the width), how far they drift.
    intro_lights: [[f32; 4]; 4],
    /// Their colors, sRGB; alpha: where in its drift each starts (radians).
    intro_light_colors: [[f32; 4]; 4],
    /// The night, sRGB; alpha: each light's strength over it.
    intro_night: [f32; 4],
    /// The lights' drift: how far (shares across and down), how fast (radians a
    /// second).
    intro_drift: [f32; 4],
    /// The vignette (at most, from how far out), and the last stroke's ink turning
    /// from the letter's (from, to: shares of its rise).
    intro_look: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
struct Instance {
    rect: [f32; 4],
    color: [f32; 4],
    p0: [f32; 4],
    p1: [f32; 4],
    p2: [f32; 4],
    p3: [f32; 4],
    /// A soft top edge: where gone, where whole (physical px), strength.
    fade: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
struct BlurParams {
    texel: [f32; 2],
    pad: [f32; 2],
}

struct Level {
    view: wgpu::TextureView,
    /// Samples this level (group 1).
    sample: wgpu::BindGroup,
    /// Texel size of this level (group 2), for passes that read it.
    params: wgpu::BindGroup,
}

/// The backdrop and its blur chain. The way back up draws into the way down's own
/// levels: each is read once, by the pass after it, before it is drawn over, so no
/// second chain is kept (a third less of the chain's memory, the same pixels).
struct Targets {
    size: (u32, u32),
    backdrop: Level,
    down: Vec<Level>,
}

/// What the backdrop and its blur were drawn from. While a frame's is the same,
/// they still hold and only the glass over them is drawn.
struct Under {
    globals: Globals,
    items: Vec<(Instance, Bind)>,
}

impl Under {
    fn of(globals: &Globals, items: &[(Instance, Bind)]) -> Self {
        Self {
            globals: Self::read(globals),
            items: items.to_vec(),
        }
    }

    /// The globals the backdrop reads: not where the pointer's light is, which only
    /// glass catches.
    fn read(globals: &Globals) -> Globals {
        Globals {
            pointer: [0.0; 4],
            ..*globals
        }
    }

    fn holds(&self, globals: &Globals, items: &[(Instance, Bind)]) -> bool {
        bytemuck::bytes_of(&self.globals) == bytemuck::bytes_of(&Self::read(globals))
            && self.items.len() == items.len()
            && self
                .items
                .iter()
                .zip(items)
                .all(|((a, x), (b, y))| x == y && bytemuck::bytes_of(a) == bytemuck::bytes_of(b))
    }
}

/// Draws scenes with glass. Create once per target format; it resizes itself.
pub struct Renderer {
    format: wgpu::TextureFormat,
    globals: wgpu::Buffer,
    globals_group: wgpu::BindGroup,
    sample_layout: wgpu::BindGroupLayout,
    params_layout: wgpu::BindGroupLayout,
    backdrop_pipeline: wgpu::RenderPipeline,
    down_pipeline: wgpu::RenderPipeline,
    up_pipeline: wgpu::RenderPipeline,
    copy_pipeline: wgpu::RenderPipeline,
    item_pipeline: wgpu::RenderPipeline,
    /// Items into the backdrop target, before the blur.
    item_backdrop_pipeline: wgpu::RenderPipeline,
    /// A 1x1 texture for group 1 while the backdrop itself is the target.
    blank_sample: wgpu::BindGroup,
    content: Content,
    instances: wgpu::Buffer,
    instance_capacity: usize,
    sampler: wgpu::Sampler,
    targets: Option<Targets>,
    /// What the backdrop and its blur hold; `None`: nothing to be kept.
    under: Option<Under>,
    levels: usize,
    /// GPU time per frame, when the adapter supports timestamps.
    pub timer: Option<GpuTimer>,
    /// Whether the frames drawn are timed.
    timed: bool,
}

/// One frame's content.
pub struct FrameInput<'a> {
    /// Scenes and where they go.
    pub scenes: &'a [(Scene, Viewport)],
    /// Debug rectangles drawn last.
    pub overlay: &'a [Solid],
    /// The sky: its lights' drift and the intro's fold.
    pub sky: sky::Sky,
    /// Physical px per logical px.
    pub scale: f32,
    /// When this frame shows: a picture's time undrawn is reckoned from it.
    pub now: glint_core::clock::Timestamp,
    /// Drifting tiles and lights in the backdrop: stand-ins for content behind the
    /// glass, for the lab. The app draws its real content instead.
    pub stand_ins: bool,
}

impl Renderer {
    /// Builds every pipeline for `format`.
    #[expect(
        clippy::too_many_lines,
        reason = "every pipeline the renderer draws with, laid out once"
    )]
    pub fn new(gpu: &Gpu, format: wgpu::TextureFormat) -> Self {
        let device = &gpu.device;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("glass"),
            source: wgpu::ShaderSource::Wgsl(include_str!("glass.wgsl").into()),
        });
        let globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("globals"),
            size: std::mem::size_of::<Globals>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("linear"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let globals_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("globals"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let globals_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("globals"),
            layout: &globals_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: globals.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ],
        });
        let sample_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sample"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
        let params_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("blur params"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });

        let layout = |groups: &[Option<&wgpu::BindGroupLayout>]| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: None,
                bind_group_layouts: groups,
                immediate_size: 0,
            })
        };
        let backdrop_layout = layout(&[Some(&globals_layout)]);
        let blur_layout = layout(&[
            Some(&globals_layout),
            Some(&sample_layout),
            Some(&params_layout),
        ]);
        let content = Content::new(device, &gpu.queue);
        let item_layout = layout(&[
            Some(&globals_layout),
            Some(&sample_layout),
            None,
            Some(&content.layout),
        ]);

        let full = |label: &str,
                    layout: &wgpu::PipelineLayout,
                    fs: &str,
                    target: wgpu::TextureFormat,
                    blend: Option<wgpu::BlendState>| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_full"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: target,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let backdrop_pipeline = full(
            "backdrop",
            &backdrop_layout,
            "fs_backdrop",
            BACKDROP_FORMAT,
            None,
        );
        let down_pipeline = full("blur down", &blur_layout, "fs_down", BACKDROP_FORMAT, None);
        let up_pipeline = full("blur up", &blur_layout, "fs_up", BACKDROP_FORMAT, None);
        let copy_pipeline = full("copy", &item_layout, "fs_copy", format, None);

        let attributes = wgpu::vertex_attr_array![
            0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4, 4 => Float32x4, 5 => Float32x4,
            6 => Float32x4
        ];
        let item_pipeline_for = |label: &str, format: wgpu::TextureFormat| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&item_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_item"),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<Instance>() as u64,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &attributes,
                    })],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs_item"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let item_pipeline = item_pipeline_for("items", format);
        let item_backdrop_pipeline = item_pipeline_for("backdrop items", BACKDROP_FORMAT);
        let blank = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("blank"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: BACKDROP_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let blank_view = blank.create_view(&wgpu::TextureViewDescriptor::default());
        let blank_sample = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("blank"),
            layout: &sample_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&blank_view),
            }],
        });

        let instance_capacity = 256;
        let instances = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("instances"),
            size: (instance_capacity * std::mem::size_of::<Instance>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let timer = gpu
            .timestamps
            .then(|| GpuTimer::new(&gpu.device, &gpu.queue));

        Self {
            format,
            globals,
            globals_group,
            sample_layout,
            params_layout,
            backdrop_pipeline,
            down_pipeline,
            up_pipeline,
            copy_pipeline,
            item_pipeline,
            item_backdrop_pipeline,
            blank_sample,
            content,
            instances,
            instance_capacity,
            sampler,
            targets: None,
            under: None,
            levels: 0,
            timer,
            timed: true,
        }
    }

    /// Whether the frames from here on are timed, as they are at first: each timed
    /// costs a readback, so a frame nobody weighs goes without.
    pub fn time(&mut self, on: bool) {
        self.timed = on;
    }

    /// Draws `texture` wherever a picture with `key` is drawn (a decoded video frame,
    /// already on the GPU). Use a new key for a new texture.
    pub fn show_texture(&mut self, gpu: &Gpu, key: u64, texture: &wgpu::Texture) {
        self.content.external(&gpu.device, key, texture);
    }

    /// Glyphs come from other fonts from now on: those kept are let go.
    pub fn forget_glyphs(&mut self) {
        self.content.forget_glyphs();
    }

    /// The pixels of a texture shown by [`Renderer::show_texture`] changed: what
    /// was drawn from it is drawn again.
    pub fn repainted(&mut self) {
        self.under = None;
    }

    /// The target format this renderer was built for.
    pub fn format(&self) -> wgpu::TextureFormat {
        self.format
    }

    fn level(&self, device: &wgpu::Device, size: (u32, u32), label: &str) -> Level {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: size.0.max(1),
                height: size.1.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: BACKDROP_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let sample = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(label),
            layout: &self.sample_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            }],
        });
        let params_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: std::mem::size_of::<BlurParams>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: true,
        });
        {
            let texel = BlurParams {
                texel: [1.0 / size.0.max(1) as f32, 1.0 / size.1.max(1) as f32],
                pad: [0.0; 2],
            };
            if let Ok(mut view) = params_buffer.slice(..).get_mapped_range_mut() {
                view.copy_from_slice(bytemuck::bytes_of(&texel));
            }
            params_buffer.unmap();
        }
        let params = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(label),
            layout: &self.params_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: params_buffer.as_entire_binding(),
            }],
        });
        Level {
            view,
            sample,
            params,
        }
    }

    /// Blur levels for a blur radius in physical px: each dual Kawase level roughly
    /// doubles the radius, starting near 1.5 px.
    pub fn levels_for(blur_px: f32) -> usize {
        if blur_px <= 0.0 {
            return 0;
        }
        ((blur_px / 1.5).log2().round() as i32).clamp(1, 6) as usize
    }

    fn ensure_targets(&mut self, device: &wgpu::Device, size: (u32, u32), levels: usize) {
        if self
            .targets
            .as_ref()
            .is_some_and(|t| t.size == size && self.levels == levels)
        {
            return;
        }
        let backdrop = self.level(device, size, "backdrop");
        let mut down = Vec::new();
        let mut s = size;
        for i in 0..levels {
            s = ((s.0 / 2).max(1), (s.1 / 2).max(1));
            down.push(self.level(device, s, &format!("blur {i}")));
        }
        self.targets = Some(Targets {
            size,
            backdrop,
            down,
        });
        self.levels = levels;
        self.under = None;
    }

    /// Draws `input` into `target` of `size` physical px and submits it. Text items
    /// need `fonts`; without them they are skipped.
    #[expect(clippy::too_many_arguments, reason = "one frame's inputs")]
    #[expect(
        clippy::too_many_lines,
        reason = "one frame's passes, in the order they run"
    )]
    pub fn render(
        &mut self,
        gpu: &Gpu,
        target: &wgpu::TextureView,
        size: (u32, u32),
        tokens: &Tokens,
        theme: Theme,
        input: &FrameInput<'_>,
        mut fonts: Option<&mut Fonts>,
    ) {
        let blur = tokens.glass.surface.card.blur as f32 * input.scale;
        self.ensure_targets(&gpu.device, size, Self::levels_for(blur));
        let globals = globals(tokens, theme, size, input);
        gpu.queue
            .write_buffer(&self.globals, 0, bytemuck::bytes_of(&globals));

        self.content.begin(input.now);
        let mut under = Vec::new();
        let mut over = Vec::new();
        // The instances of each scene within another, cut to it.
        let (mut cut_under, mut cut_over) = (Vec::new(), Vec::new());
        for (scene, v) in input.scenes {
            let mut push = |out: &mut Vec<(Instance, Bind)>, items: &[Item], fades: &[_], v| {
                push_items(
                    out,
                    items,
                    fades,
                    v,
                    tokens,
                    theme,
                    &mut self.content,
                    gpu,
                    fonts.as_deref_mut(),
                );
            };
            push(&mut under, &scene.backdrop, &[], *v);
            for i in &scene.insets {
                let at = Viewport {
                    x: v.x + i.x as f32 * v.scale,
                    y: v.y + i.y as f32 * v.scale,
                    scale: v.scale * i.scale as f32,
                };
                let within = scissor(place_round(i.within, *v), size);
                let (from, to) = (under.len(), over.len());
                push(&mut under, &i.scene.backdrop, &[], at);
                push(&mut over, &i.scene.items, &i.scene.fades, at);
                cut_under.push((from..under.len(), within));
                cut_over.push((to..over.len(), within));
            }
            push(&mut over, &scene.items, &scene.fades, *v);
        }
        for solid in input.overlay {
            let [r, g, b, a] = solid.color;
            over.push((
                Instance {
                    rect: solid.rect,
                    color: [r * a, g * a, b * a, a],
                    p0: [5.0, 0.0, 1.0, 1.0],
                    ..Instance::default()
                },
                Bind::None,
            ));
        }
        self.content.end(&gpu.queue);
        // The sky moves in slow steps and Studio's canvas a few times a second, the
        // glass over them at the display's rate: what is behind it is drawn, and
        // blurred, only when it changed.
        let still = self
            .under
            .as_ref()
            .is_some_and(|u| u.holds(&globals, &under));
        if !still {
            self.under = Some(Under::of(&globals, &under));
        }
        let split = under.len();
        let binds: Vec<Bind> = under.iter().chain(&over).map(|(_, b)| *b).collect();
        let instances: Vec<Instance> = under.into_iter().chain(over).map(|(i, _)| i).collect();
        if instances.len() > self.instance_capacity {
            self.instance_capacity = instances.len().next_power_of_two();
            self.instances = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("instances"),
                size: (self.instance_capacity * std::mem::size_of::<Instance>()) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        if !instances.is_empty() {
            gpu.queue
                .write_buffer(&self.instances, 0, bytemuck::cast_slice(&instances));
        }

        let Some(targets) = self.targets.as_ref() else {
            return;
        };
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("frame"),
            });
        let mut timer = self.timer.as_mut().filter(|_| self.timed);
        if let Some(timer) = &mut timer {
            timer.begin(&mut encoder);
        }
        if !still {
            let mut rp = pass(&mut encoder, &targets.backdrop.view, "backdrop");
            rp.set_pipeline(&self.backdrop_pipeline);
            rp.set_bind_group(0, &self.globals_group, &[]);
            rp.draw(0..3, 0..1);
            if split > 0 {
                rp.set_pipeline(&self.item_backdrop_pipeline);
                rp.set_bind_group(1, &self.blank_sample, &[]);
                rp.set_vertex_buffer(0, self.instances.slice(..));
                draw_runs(&self.content, &mut rp, &binds[..split], 0, &cut_under, size);
            }
        }
        // Down: backdrop -> d0 -> d1 ...; each pass reads the previous level.
        let mut source = &targets.backdrop;
        let down = if still { &[] } else { &targets.down[..] };
        for level in down {
            let mut rp = pass(&mut encoder, &level.view, "blur down");
            rp.set_pipeline(&self.down_pipeline);
            rp.set_bind_group(0, &self.globals_group, &[]);
            rp.set_bind_group(1, &source.sample, &[]);
            rp.set_bind_group(2, &source.params, &[]);
            rp.draw(0..3, 0..1);
            source = level;
        }
        // Up: smallest -> ... -> d0, each drawn over the level of its size, which the
        // way down has finished reading.
        let up = down.len().saturating_sub(1);
        for level in down[..up].iter().rev() {
            let mut rp = pass(&mut encoder, &level.view, "blur up");
            rp.set_pipeline(&self.up_pipeline);
            rp.set_bind_group(0, &self.globals_group, &[]);
            rp.set_bind_group(1, &source.sample, &[]);
            rp.set_bind_group(2, &source.params, &[]);
            rp.draw(0..3, 0..1);
            source = level;
        }
        let blurred = targets.down.first().unwrap_or(&targets.backdrop);
        {
            let mut rp = pass(&mut encoder, target, "composite");
            rp.set_pipeline(&self.copy_pipeline);
            rp.set_bind_group(0, &self.globals_group, &[]);
            rp.set_bind_group(1, &targets.backdrop.sample, &[]);
            rp.set_bind_group(3, &self.content.none, &[]);
            rp.draw(0..3, 0..1);
            if instances.len() > split {
                rp.set_pipeline(&self.item_pipeline);
                rp.set_bind_group(1, &blurred.sample, &[]);
                rp.set_vertex_buffer(0, self.instances.slice(..));
                draw_runs(
                    &self.content,
                    &mut rp,
                    &binds[split..],
                    split,
                    &cut_over,
                    size,
                );
            }
        }
        if let Some(timer) = &mut timer {
            timer.end(&mut encoder);
        }
        gpu.queue.submit([encoder.finish()]);
        if let Some(timer) = &mut timer {
            timer.after_submit(&gpu.device);
        }
        let _ = &self.sampler;
    }

    /// Renders one frame offscreen and returns RGBA8 pixels (sRGB), for screenshots
    /// and visual checks without a window.
    pub fn render_to_rgba(
        &mut self,
        gpu: &Gpu,
        size: (u32, u32),
        tokens: &Tokens,
        theme: Theme,
        input: &FrameInput<'_>,
        fonts: Option<&mut Fonts>,
    ) -> Option<Vec<u8>> {
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("shot"),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        self.render(gpu, &view, size, tokens, theme, input, fonts);
        let row = (size.0 * 4).div_ceil(256) * 256;
        let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("shot readback"),
            size: u64::from(row * size.1),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(size.1),
                },
            },
            wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
        );
        gpu.queue.submit([encoder.finish()]);
        buffer.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        gpu.device
            .poll(wgpu::PollType::Wait {
                submission_index: None,
                timeout: Some(Duration::from_secs(5)),
            })
            .ok()?;
        let data = buffer.slice(..).get_mapped_range().ok()?;
        let bgra = matches!(
            self.format,
            wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb
        );
        let mut out = Vec::with_capacity((size.0 * size.1 * 4) as usize);
        for y in 0..size.1 {
            let start = (y * row) as usize;
            for px in data[start..start + (size.0 * 4) as usize].chunks(4) {
                if bgra {
                    out.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
                } else {
                    out.extend_from_slice(px);
                }
            }
        }
        Some(out)
    }
}

fn pass<'e>(
    encoder: &'e mut wgpu::CommandEncoder,
    view: &'e wgpu::TextureView,
    label: &str,
) -> wgpu::RenderPass<'e> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(label),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    })
}

/// One sRGB component, 0 to 1, in linear light.
fn srgb_linear(c: f64) -> f64 {
    glint_core::srgb::decode(c.clamp(0.0, 1.0))
}

fn linear(c: Color, a: f32) -> [f32; 4] {
    let [r, g, b] = c.to_linear();
    [r as f32, g as f32, b as f32, a]
}

fn globals(tokens: &Tokens, theme: Theme, size: (u32, u32), input: &FrameInput<'_>) -> Globals {
    let p = tokens.palette(theme);
    let now = sky::lights(tokens, theme, input.sky.time);
    let light = |i: usize| now.get(i).copied();
    // The palette's, or the hues Studio's canvas lends them.
    let lit = sky::colors(tokens, theme, &input.sky);
    let gt = tokens.glass_theme(theme);
    let sh = &tokens.glass.shadow;
    Globals {
        screen: [size.0 as f32, size.1 as f32],
        time: input.sky.time as f32,
        scale: input.scale,
        sky0: linear(p.sky[0], 1.0),
        sky1: linear(p.sky[1], 1.0),
        sky2: linear(p.sky[2], 1.0),
        glow: linear(p.glow, p.glow_alpha as f32),
        accent: linear(tokens.accent(theme), 1.0),
        tint: linear(gt.tint, 1.0),
        glass: [
            gt.sheen as f32,
            gt.rim as f32,
            gt.inner_glow as f32,
            tokens.glass.grain as f32,
        ],
        shadow: linear(gt.shadow_color, gt.shadow as f32),
        shadow_geo: [
            sh.offset_y as f32,
            sh.blur as f32,
            sh.spread as f32,
            tokens.glass.saturate as f32,
        ],
        text: linear(p.text_primary, 1.0),
        extras: [
            if input.stand_ins { 1.0 } else { 0.0 },
            gt.rim_light as f32,
            gt.behind as f32,
            0.0,
        ],
        sky_srgb: p.sky.map(|c| srgb(c, 1.0)),
        lights: std::array::from_fn(|i| {
            light(i).map_or([0.0, 0.0, 1.0, 1.0], |l| {
                [
                    l.at.0 as f32,
                    l.at.1 as f32,
                    l.size.0 as f32,
                    l.size.1 as f32,
                ]
            })
        }),
        light_colors: std::array::from_fn(|i| {
            let strength = light(i).map_or(0.0, |l| l.strength);
            let [r, g, b] = lit[i].map(|v| v as f32);
            [r, g, b, (p.light_alpha[i] * strength) as f32]
        }),
        haze: [
            (p.haze * p.light_alpha[1]) as f32,
            sky::FALLOFF as f32,
            0.0,
            0.0,
        ],
        lens: [
            tokens.glass.bezel as f32,
            tokens.glass.refraction as f32,
            tokens.glass.dispersion as f32,
            tokens.glass.highlight_width as f32,
        ],
        light: [
            tokens.glass.light_dir[0] as f32,
            tokens.glass.light_dir[1] as f32,
            gt.specular as f32,
            gt.reflection as f32,
        ],
        pointer: pointer(tokens, input),
        pointer_look: [
            (tokens.glass.pointer.width * f64::from(input.scale)) as f32,
            gt.pointer as f32,
            gt.pointer_glow as f32,
            gt.pointer_tint as f32,
        ],
        contact: [
            tokens.glass.contact.offset_y as f32,
            tokens.glass.contact.blur as f32,
            tokens.glass.contact.spread as f32,
            gt.contact as f32,
        ],
        lit: linear(p.glacier, 1.0),
        ..intro_globals(tokens)
    }
}

/// The intro's share of the globals: always the night's colors.
fn intro_globals(tokens: &Tokens) -> Globals {
    let i = &tokens.motion.intro;
    let f = |v: f64| v as f32;
    let colors = crate::welcome::ink_colors(tokens);
    Globals {
        intro_ink: std::array::from_fn(|k| {
            let [r, g, b] = colors[k].map(f);
            [r, g, b, f(i.ink_stops[k])]
        }),
        intro_lights: i.lights.map(|l| [f(l[0]), f(l[1]), f(l[2]), f(l[3])]),
        intro_light_colors: std::array::from_fn(|k| srgb(i.light_colors[k], f(i.lights[k][4]))),
        intro_night: srgb(tokens.palette(Theme::Dark).bg, f(i.light_alpha)),
        intro_drift: i.drift.map(f),
        intro_look: [
            f(i.vignette[0]),
            f(i.vignette[1]),
            f(i.thread[0]),
            f(i.thread[1]),
        ],
        ..Globals::default()
    }
}

/// An arc (kind 3) round `(cx, cy)` at `radius`, `width` wide.
fn arc(
    out: &mut Vec<(Instance, Bind)>,
    v: Viewport,
    (cx, cy, radius, width): (f64, f64, f64, f64),
    (start_turn, sweep_turn): (f64, f64),
    opacity: f64,
) {
    let extent = radius + width * 2.0;
    plain(
        out,
        Instance {
            rect: place_round(Rect::centered(cx, cy, extent * 2.0, extent * 2.0), v),
            p0: [3.0, 0.0, opacity as f32, 1.0],
            p2: [
                radius as f32 * v.scale,
                width as f32 * v.scale,
                start_turn as f32,
                sweep_turn as f32,
            ],
            ..Instance::default()
        },
    );
}

/// A panel's two shadows: the far one (p0.w 1) and the near (p0.w 2), at
/// `contact` of the theme's near shadow, as its surface sits.
fn shadows(
    out: &mut Vec<(Instance, Bind)>,
    rect: [f32; 4],
    radius: f32,
    (opacity, contact): (f32, f32),
) {
    for (which, share) in [(1.0, 1.0), (2.0, contact)] {
        if share <= 0.0 {
            continue;
        }
        plain(
            out,
            Instance {
                rect,
                p0: [0.0, radius, opacity * share, which],
                ..Instance::default()
            },
        );
    }
}

/// The first scene's pointer that shines, in physical px (it lights every scene's
/// glass near it, as one light in the room would); none: strength 0.
fn pointer(tokens: &Tokens, input: &FrameInput<'_>) -> [f32; 4] {
    input
        .scenes
        .iter()
        .find_map(|(scene, v)| {
            let h = scene.pointer.filter(|h| h.strength > 0.0)?;
            Some([
                v.x + h.x as f32 * v.scale,
                v.y + h.y as f32 * v.scale,
                h.strength as f32,
                tokens.glass.pointer.radius as f32 * v.scale,
            ])
        })
        .unwrap_or([0.0, 0.0, 0.0, 1.0])
}

fn srgb(c: Color, a: f32) -> [f32; 4] {
    let [r, g, b] = crate::sky::rgb(c);
    [r as f32, g as f32, b as f32, a]
}

/// Where `rect`, grown `scale` times about its middle, lands in physical px, its
/// edges on whole pixels.
fn place(rect: Rect, scale: f64, v: Viewport) -> [f32; 4] {
    let grid = crate::pixel::Grid::new(
        (f64::from(v.x), f64::from(v.y)),
        (f64::from(v.scale), f64::from(v.scale)),
    );
    let r = grid.snap_scaled(rect, scale);
    [
        v.x + r.x as f32 * v.scale,
        v.y + r.y as f32 * v.scale,
        r.w as f32 * v.scale,
        r.h as f32 * v.scale,
    ]
}

/// Where a round thing's box lands in physical px, unsnapped: a curve gains nothing
/// from whole pixels, and its middle must stay where it is.
fn place_round(rect: Rect, v: Viewport) -> [f32; 4] {
    [
        v.x + rect.x as f32 * v.scale,
        v.y + rect.y as f32 * v.scale,
        rect.w as f32 * v.scale,
        rect.h as f32 * v.scale,
    ]
}

/// A turn as the shader takes it in p3 (fills and pictures): its pivot in physical
/// px, then its cosine and sine; all zeros for none.
fn turned(turn: Option<&Turn>, v: Viewport) -> [f32; 4] {
    turn.map_or([0.0; 4], |t| {
        let (sin, cos) = t.degrees.to_radians().sin_cos();
        [
            v.x + t.pivot.0 as f32 * v.scale,
            v.y + t.pivot.1 as f32 * v.scale,
            cos as f32,
            sin as f32,
        ]
    })
}

fn plain(out: &mut Vec<(Instance, Bind)>, instance: Instance) {
    out.push((instance, Bind::None));
}

/// A lens of light with no body: its light along its edge and a halo past it, as
/// `sheet::raster` draws them (kind 18). `None` for any other light.
fn lit_edge(
    tokens: &Tokens,
    theme: Theme,
    light: &crate::scene::Light,
    opacity: f64,
    v: Viewport,
) -> Option<Instance> {
    let crate::scene::Light::Lens {
        rect,
        radius,
        scale,
        body,
        edge,
        glow,
        brightness,
        tone,
        ..
    } = *light
    else {
        return None;
    };
    if body > 0.0 || edge.max(glow) <= 0.0 {
        return None;
    }
    let o = &tokens.overlay;
    let dim = brightness.clamp(0.0, 1.0);
    Some(Instance {
        rect: place(rect, scale, v),
        color: linear(crate::sheet::raster::tone_color(tokens, theme, tone), 1.0),
        p0: [18.0, (radius * scale) as f32 * v.scale, opacity as f32, 1.0],
        p1: [
            (o.edge * edge * brightness.max(1.0)) as f32,
            (o.glow_strength * glow * dim) as f32,
            o.glow as f32 * v.scale,
            v.scale,
        ],
        p2: [
            crate::blend::luminance(tokens.palette(theme).ground) as f32,
            0.0,
            0.0,
            0.0,
        ],
        ..Instance::default()
    })
}

/// Draws the instances `binds` are of, the first of them at `base`; those a cut
/// names are drawn only within it.
fn draw_runs(
    content: &Content,
    rp: &mut wgpu::RenderPass<'_>,
    binds: &[Bind],
    base: usize,
    cuts: &[Cut],
    (w, h): (u32, u32),
) {
    let mut at = 0;
    let whole = [0, 0, w, h];
    for (range, within) in cuts {
        for (part, [x, y, w, h]) in [(at..range.start, whole), (range.clone(), *within)] {
            if w > 0 && h > 0 {
                rp.set_scissor_rect(x, y, w, h);
                draw_part(content, rp, &binds[part.clone()], base + part.start);
            }
        }
        at = range.end;
    }
    if !cuts.is_empty() {
        rp.set_scissor_rect(0, 0, w, h);
    }
    draw_part(content, rp, &binds[at..], base + at);
}

fn draw_part(content: &Content, rp: &mut wgpu::RenderPass<'_>, binds: &[Bind], base: usize) {
    for (range, bind) in runs(binds, base) {
        rp.set_bind_group(3, content.bind(bind), &[]);
        rp.draw(0..6, range);
    }
}

/// Instances of a list that are drawn only within a part of the target: left, top,
/// width, height, px.
type Cut = (std::ops::Range<usize>, [u32; 4]);

/// The part of a target `(w, h)` big that `r` (left, top, width, height) covers.
fn scissor(r: [f32; 4], (w, h): (u32, u32)) -> [u32; 4] {
    let x0 = (r[0].round().max(0.0) as u32).min(w);
    let y0 = (r[1].round().max(0.0) as u32).min(h);
    let x1 = ((r[0] + r[2]).round().max(0.0) as u32).min(w);
    let y1 = ((r[1] + r[3]).round().max(0.0) as u32).min(h);
    [x0, y0, x1.saturating_sub(x0), y1.saturating_sub(y0)]
}

/// Consecutive instances that read the same texture, as one draw each. `base` is the
/// index of `binds[0]` in the instance buffer.
fn runs(binds: &[Bind], base: usize) -> Vec<(std::ops::Range<u32>, Bind)> {
    let mut out: Vec<(std::ops::Range<u32>, Bind)> = Vec::new();
    for (i, bind) in binds.iter().enumerate() {
        let at = (base + i) as u32;
        match out.last_mut() {
            Some((range, last)) if *last == *bind && range.end == at => range.end = at + 1,
            _ => out.push((at..at + 1, *bind)),
        }
    }
    out
}

fn premultiplied(c: [f32; 4]) -> [f32; 4] {
    [c[0] * c[3], c[1] * c[3], c[2] * c[3], c[3]]
}

/// A flat ink's color at `alpha`, premultiplied, for the window.
fn flat(tokens: &Tokens, theme: Theme, which: crate::scene::Ink, alpha: f64) -> [f32; 4] {
    let (c, _) = ink(tokens, theme, which);
    premultiplied(linear(c, flat_alpha(tokens, theme, which, alpha) as f32))
}

#[expect(clippy::too_many_arguments, reason = "one frame's inputs")]
#[expect(
    clippy::too_many_lines,
    clippy::cognitive_complexity,
    reason = "one arm per item kind, each turned into its quads"
)]
fn push_items(
    out: &mut Vec<(Instance, Bind)>,
    items: &[Item],
    fades: &[crate::scene::Fade],
    v: Viewport,
    tokens: &Tokens,
    theme: Theme,
    content: &mut Content,
    gpu: &Gpu,
    mut fonts: Option<&mut Fonts>,
) {
    // Each item's instances take its edge: set on the previous item's at the top
    // of each turn, so an item that pushes nothing (or skips out early) is fine.
    let mut pending: (usize, Option<Edge>) = (out.len(), None);
    let lay = |out: &mut Vec<(Instance, Bind)>, (start, edge): (usize, Option<Edge>)| {
        if let Some(e) = edge {
            let fade = [
                v.y + e.top as f32 * v.scale,
                v.y + e.bottom as f32 * v.scale,
                e.strength as f32,
                0.0,
            ];
            for (instance, _) in &mut out[start..] {
                instance.fade = fade;
            }
        }
    };
    for (i, item) in items.iter().enumerate() {
        lay(out, pending);
        pending = (
            out.len(),
            fades
                .iter()
                .find(|f| (f.from..f.to).contains(&i))
                .map(|f| f.edge),
        );
        match item {
            Item::Fill {
                rect,
                radius,
                ink: which,
                opacity,
                stroke,
                turn,
                ..
            } => {
                if *opacity <= 0.0 {
                    continue;
                }
                plain(
                    out,
                    Instance {
                        rect: place(*rect, 1.0, v),
                        color: flat(tokens, theme, *which, *opacity),
                        p0: [6.0, *radius as f32 * v.scale, 1.0, 1.0],
                        p2: [*stroke as f32 * v.scale, 0.0, 0.0, 0.0],
                        p3: turned(turn.as_ref(), v),
                        ..Instance::default()
                    },
                );
            }
            Item::Line {
                x0,
                y0,
                x1,
                y1,
                width,
                ink: which,
                opacity,
                ..
            } => {
                // Guides are horizontal or vertical: drawn as thin fills.
                if *opacity <= 0.0 {
                    continue;
                }
                let rect = if (x1 - x0).abs() >= (y1 - y0).abs() {
                    Rect::new(x0.min(*x1), y0 - width / 2.0, (x1 - x0).abs(), *width)
                } else {
                    Rect::new(x0 - width / 2.0, y0.min(*y1), *width, (y1 - y0).abs())
                };
                plain(
                    out,
                    Instance {
                        rect: place(rect, 1.0, v),
                        color: flat(tokens, theme, *which, *opacity),
                        p0: [6.0, 0.0, 1.0, 1.0],
                        ..Instance::default()
                    },
                );
            }
            Item::Image {
                rect,
                chamfer,
                radius,
                picture,
                opacity,
                clip,
                uv,
                turn,
                on_picture,
                ..
            } => {
                if *opacity <= 0.0 {
                    continue;
                }
                content.picture(&gpu.device, &gpu.queue, picture);
                let ground =
                    (!*on_picture).then(|| crate::blend::luminance(tokens.palette(theme).ground));
                // The frame it is also cut to: its rect in p1, its radius and a 1 in
                // p2's last two.
                let (p1, cut) = clip.map_or(([0.0; 4], [0.0, 0.0]), |c| {
                    (place(c.rect, 1.0, v), [c.radius as f32 * v.scale, 1.0])
                });
                out.push((
                    Instance {
                        rect: place(*rect, 1.0, v),
                        // The part of the picture shown, in place of a color.
                        color: uv.map(|c| c as f32),
                        p0: [8.0, *chamfer as f32 * v.scale, *opacity as f32, 1.0],
                        p1,
                        // What a faded picture lies on, for its blend; below
                        // 0 on another picture, where it mixes as light.
                        p2: [
                            ground.map_or(-1.0, |g| g as f32),
                            *radius as f32 * v.scale,
                            cut[0],
                            cut[1],
                        ],
                        p3: turned(turn.as_ref(), v),
                        fade: [0.0; 4],
                    },
                    Bind::Picture(picture.key),
                ));
            }
            Item::Shadow {
                rect,
                radius,
                opacity,
                ..
            } => {
                if *opacity <= 0.0 {
                    continue;
                }
                shadows(
                    out,
                    place(*rect, 1.0, v),
                    (*radius as f32) * v.scale,
                    (*opacity as f32, 0.0),
                );
            }
            Item::Bloom {
                rect,
                radius,
                reach,
                colors,
                opacity,
                ..
            } => {
                // kind 10, its corners' colors (linear) in color, p1, p2
                // and p3, its reach (physical px) in color's last.
                let strength = tokens.glass_theme(theme).bloom * opacity;
                if strength <= 0.0 {
                    continue;
                }
                let corner = |i: usize, w: f32| {
                    let [r, g, b] = colors[i].map(|c| srgb_linear(c) as f32);
                    [r, g, b, w]
                };
                plain(
                    out,
                    Instance {
                        rect: place(*rect, 1.0, v),
                        color: corner(0, *reach as f32 * v.scale),
                        p0: [10.0, *radius as f32 * v.scale, strength as f32, 1.0],
                        p1: corner(1, 0.0),
                        p2: corner(2, 0.0),
                        p3: corner(3, 0.0),
                        ..Instance::default()
                    },
                );
            }
            Item::Text {
                x,
                y,
                run,
                ink: which,
                opacity,
                ..
            } => {
                let Some(fonts) = fonts.as_deref_mut() else {
                    continue;
                };
                let (c, strength) = ink(tokens, theme, *which);
                if *opacity <= 0.0 {
                    continue;
                }
                let color = premultiplied(linear(c, (strength * opacity) as f32));
                // What it stands on, for its edges' correction.
                let under =
                    crate::blend::luminance(crate::sheet::raster::ground(tokens, theme, *which))
                        as f32;
                // Runs are shaped at the display's scale; glyph quads land on whole pixels.
                let ox = (v.x + *x as f32 * v.scale).round();
                let oy = (v.y + *y as f32 * v.scale).round();
                // On its way to the size it was shaped for, a scene's words are drawn
                // stretched.
                let stretch = v.scale / run.scale;
                let still = (stretch - 1.0).abs() < crate::text::SHAPED_FOR;
                let (ox, oy, k) = if still {
                    (ox, oy, 1.0)
                } else {
                    (
                        v.x + *x as f32 * v.scale,
                        v.y + *y as f32 * v.scale,
                        stretch,
                    )
                };
                for glyph in &run.glyphs {
                    let Some(slot) = content.glyph(fonts, glyph.key) else {
                        continue;
                    };
                    out.push((
                        Instance {
                            rect: [
                                ox + (glyph.x + slot.left) as f32 * k,
                                oy + (glyph.y - slot.top) as f32 * k,
                                slot.w as f32 * k,
                                slot.h as f32 * k,
                            ],
                            color,
                            p0: [7.0, under, 1.0, 1.0],
                            p1: [slot.x as f32, slot.y as f32, slot.w as f32, slot.h as f32],
                            p2: [if still { 0.0 } else { k }, 0.0, 0.0, 0.0],
                            ..Instance::default()
                        },
                        Bind::Atlas,
                    ));
                }
            }
            Item::Glass {
                rect,
                radius,
                surface,
                opacity,
                scale,
                brightness,
                glint,
                ..
            } => {
                if *opacity <= 0.0 {
                    continue;
                }
                let r = place(*rect, *scale, v);
                let radius = (*radius * scale) as f32 * v.scale;
                let look = surface.look(tokens);
                shadows(out, r, radius, (*opacity as f32, look.contact as f32));
                let g = glint.unwrap_or(crate::motion::GlintSample {
                    position: 0.0,
                    intensity: 0.0,
                    width: 0.0,
                    angle_deg: 0.0,
                    tint: 0.0,
                });
                plain(
                    out,
                    Instance {
                        rect: r,
                        p0: [1.0, radius, *opacity as f32, *brightness as f32],
                        p1: [
                            g.position as f32,
                            g.intensity as f32,
                            g.width as f32,
                            g.angle_deg as f32,
                        ],
                        // Its tint's opacity, the glint's tint, its edge's light.
                        p3: [look.alpha as f32, g.tint as f32, look.edge as f32, 0.0],
                        ..Instance::default()
                    },
                );
            }
            Item::Ring {
                cx,
                cy,
                radius,
                width,
                opacity,
                scale,
                glint_turn,
                glint_intensity,
                ..
            } => {
                if *opacity <= 0.0 {
                    continue;
                }
                let r = radius * scale;
                let extent = r + width * 2.0;
                plain(
                    out,
                    Instance {
                        rect: place_round(Rect::centered(*cx, *cy, extent * 2.0, extent * 2.0), v),
                        p0: [2.0, 0.0, *opacity as f32, 1.0],
                        p2: [
                            r as f32 * v.scale,
                            *width as f32 * v.scale,
                            *glint_turn as f32,
                            *glint_intensity as f32,
                        ],
                        ..Instance::default()
                    },
                );
            }
            Item::Rim {
                rect,
                radius,
                turn,
                strength,
                comet,
                comet_intensity,
                opacity,
                ..
            } => {
                if *opacity <= 0.0 {
                    continue;
                }
                let k = &tokens.island;
                let lit = tokens.island_theme(theme);
                // The outer light rises and falls with the rim's own, never
                // past its own brightest (a comet's swell lights only the line).
                let rise = (*strength / k.strength.max(1e-6)).min(1.0);
                let cool = linear(lit.cool, (k.glow_strength * rise) as f32);
                plain(
                    out,
                    Instance {
                        rect: place(*rect, 1.0, v),
                        color: linear(lit.warm, 1.0),
                        p0: [9.0, *radius as f32 * v.scale, *opacity as f32, 1.0],
                        p1: [
                            *turn as f32,
                            *comet as f32,
                            *comet_intensity as f32,
                            *strength as f32,
                        ],
                        p2: [
                            k.rim as f32 * v.scale,
                            k.glow as f32 * v.scale,
                            k.tail as f32,
                            lit.comet_tint as f32,
                        ],
                        p3: cool,
                        fade: [0.0; 4],
                    },
                );
            }
            Item::Arc {
                cx,
                cy,
                radius,
                width,
                start_turn,
                sweep_turn,
                opacity,
                ..
            } => {
                if *opacity <= 0.0 {
                    continue;
                }
                let extent = radius + width * 2.0;
                plain(
                    out,
                    Instance {
                        rect: place_round(Rect::centered(*cx, *cy, extent * 2.0, extent * 2.0), v),
                        p0: [
                            3.0,
                            0.0,
                            flat_alpha(tokens, theme, crate::scene::Ink::Accent, *opacity) as f32,
                            1.0,
                        ],
                        p2: [
                            *radius as f32 * v.scale,
                            *width as f32 * v.scale,
                            *start_turn as f32,
                            *sweep_turn as f32,
                        ],
                        ..Instance::default()
                    },
                );
            }
            Item::Thumb {
                rect,
                radius,
                blur,
                opacity,
                scale,
                ..
            } => {
                if *opacity <= 0.0 {
                    continue;
                }
                plain(
                    out,
                    Instance {
                        rect: place(*rect, *scale, v),
                        p0: [
                            4.0,
                            (*radius * scale) as f32 * v.scale,
                            *opacity as f32,
                            1.0,
                        ],
                        p2: [*blur as f32 * v.scale, 0.0, 0.0, 0.0],
                        ..Instance::default()
                    },
                );
            }
            // The overlay's light is drawn by the CPU raster; here a lens of light alone
            // is the window's ember, and for the lab one with a body, or a plate, is
            // popover glass and a mark or a spark an arc.
            Item::Light { light, opacity, .. } => {
                if *opacity <= 0.0 {
                    continue;
                }
                if let Some(lit) = lit_edge(tokens, theme, light, *opacity, v) {
                    plain(out, lit);
                    continue;
                }
                match *light {
                    crate::scene::Light::Lens {
                        rect,
                        radius,
                        scale,
                        body,
                        brightness,
                        ..
                    }
                    | crate::scene::Light::Plate {
                        rect,
                        radius,
                        scale,
                        body,
                        brightness,
                        ..
                    } => {
                        if body <= 0.0 {
                            continue;
                        }
                        let r = place(rect, scale, v);
                        let radius = (radius * scale) as f32 * v.scale;
                        let look = Surface::Popover.look(tokens);
                        let o = (*opacity * body) as f32;
                        // A plate is flat: no shadow.
                        if matches!(light, crate::scene::Light::Lens { .. }) {
                            shadows(out, r, radius, (o, look.contact as f32));
                        }
                        plain(
                            out,
                            Instance {
                                rect: r,
                                p0: [1.0, radius, o, brightness.min(1.0) as f32],
                                p3: [look.alpha as f32, 0.0, look.edge as f32, 0.0],
                                ..Instance::default()
                            },
                        );
                    }
                    crate::scene::Light::Mark {
                        cx,
                        cy,
                        radius,
                        width,
                        start_turn,
                        sweep_turn,
                        ..
                    } => {
                        let (r, w) = if radius <= 0.0 {
                            (width / 4.0, width / 2.0)
                        } else {
                            (radius, width)
                        };
                        arc(out, v, (cx, cy, r, w), (start_turn, sweep_turn), *opacity);
                    }
                    crate::scene::Light::Spark { cx, cy, radius, .. } => {
                        arc(out, v, (cx, cy, radius / 2.0, radius), (0.0, 1.0), *opacity);
                    }
                    crate::scene::Light::Star { cx, cy, arms, .. } => {
                        let r = arms.0.max(arms.1);
                        arc(out, v, (cx, cy, r / 4.0, r / 2.0), (0.0, 1.0), *opacity);
                    }
                    // A scrim needs the picture under it, and a streak is the CPU
                    // overlay's alone; the lab shows neither.
                    crate::scene::Light::Scrim { .. } | crate::scene::Light::Streak { .. } => {}
                }
            }
            Item::Intro { part, opacity, .. } => {
                if *opacity > 0.0 {
                    out.push(intro(part, *opacity, v, content, gpu));
                }
            }
            // Frost: it reads the blurred backdrop, as glass does.
            Item::Frost {
                rect,
                radius,
                opacity,
                ..
            } => {
                if *opacity <= 0.0 {
                    continue;
                }
                plain(
                    out,
                    Instance {
                        rect: place(*rect, 1.0, v),
                        p0: [11.0, *radius as f32 * v.scale, opacity.min(1.0) as f32, 1.0],
                        ..Instance::default()
                    },
                );
            }
        }
    }
    lay(out, pending);
}

/// A part of the intro as one instance, kinds 12 to 17: what
/// `welcome` lights a pixel by, in physical px, in the slots `glass.wgsl` reads.
fn intro(
    part: &crate::scene::IntroPart,
    opacity: f64,
    v: Viewport,
    content: &mut Content,
    gpu: &Gpu,
) -> (Instance, Bind) {
    use crate::scene::IntroPart;
    let o = opacity.min(1.0) as f32;
    let to = Physical(v);
    let f = |x: f64| x as f32;
    let rect = place_round(part.bounds(), v);
    match part {
        IntroPart::Ground(g) => (
            Instance {
                rect: place_round(g.window, v),
                p0: [12.0, 0.0, o, 0.0],
                p1: [f(g.time), f(g.strength), f(g.night), 0.0],
                ..Instance::default()
            },
            Bind::None,
        ),
        IntroPart::Aurora(a) => (aurora(a, o, v), Bind::None),
        IntroPart::Mark(m) => (intro_mark(m, o, rect, to), Bind::None),
        IntroPart::Line { rect, field, look } => {
            content.field(&gpu.device, &gpu.queue, field);
            let rect = place_round(*rect, v);
            (intro_line(look, o, rect, to), Bind::Picture(field.key))
        }
        IntroPart::Greeting { rect, field, look } => {
            content.field(&gpu.device, &gpu.queue, field);
            let rect = place_round(*rect, v);
            (intro_greeting(look, o, rect, to), Bind::Picture(field.key))
        }
        IntroPart::Outline(l) => (
            Instance {
                rect,
                color: place_round(l.island, v),
                p0: [16.0, f(l.drawn), o * f(l.strength), to.len(l.width)],
                p1: [to.y(l.down.0), to.len(l.down.1), 0.0, 0.0],
                ..Instance::default()
            },
            Bind::None,
        ),
        IntroPart::Light(l) => {
            let [ax, ay] = to.at(l.at);
            let [r, g, b] = l.color.map(f);
            (
                Instance {
                    rect,
                    color: [r, g, b, f(l.strength)],
                    p0: [17.0, 0.0, o, 0.0],
                    p1: [ax, ay, to.len(l.radius), 0.0],
                    ..Instance::default()
                },
                Bind::None,
            )
        }
    }
}

/// The northern lights (kind 19): their colors in linear light, and their clock.
fn aurora(a: &crate::aurora::Aurora, o: f32, v: Viewport) -> Instance {
    let l = a.lit();
    let with = |[r, g, b]: [f32; 3], w: f32| [r, g, b, w];
    Instance {
        rect: place_round(a.window, v),
        color: with(l.void, l.time),
        p0: [19.0, l.strength, o, l.horizon],
        p1: with(l.deep, l.across),
        p2: with(l.glow, 0.0),
        p3: with(l.veil, 0.0),
        fade: with(l.crest, 0.0),
    }
}

/// Stage px to a viewport's physical px, for the intro's parts.
#[derive(Clone, Copy)]
struct Physical(Viewport);

impl Physical {
    fn at(self, p: (f64, f64)) -> [f32; 2] {
        [self.x(p.0), self.y(p.1)]
    }

    fn x(self, x: f64) -> f32 {
        self.0.x + x as f32 * self.0.scale
    }

    fn y(self, y: f64) -> f32 {
        self.0.y + y as f32 * self.0.scale
    }

    fn len(self, l: f64) -> f32 {
        l as f32 * self.0.scale
    }
}

/// The mark (kind 13): its ring as written, its glint, how it goes, its band of light.
fn intro_mark(m: &crate::welcome::MarkLook, o: f32, rect: [f32; 4], to: Physical) -> Instance {
    let f = |x: f64| x as f32;
    let r = &m.mark;
    let [cx, cy] = to.at(r.center);
    let [gx, gy] = to.at(r.glint);
    let [mx, my] = to.at(r.middle);
    // In physical px: the blur over a sharp edge's own anti-aliasing.
    let sigma = f64::from(to.len(m.blur)).hypot(crate::welcome::EDGE);
    let band = m.sheen.unwrap_or(crate::welcome::Band::NONE);
    let [bx, by] = to.at((band.x, band.top));
    Instance {
        rect,
        color: [cx, cy, to.len(r.radius), to.len(r.width)],
        p0: [13.0, f(r.start), o * f(m.keep), f(r.sweep * m.written)],
        p1: [gx, gy, to.len(r.arms.0 * m.size), to.len(r.arms.1 * m.size)],
        p2: [mx, my, f(m.grow), f(sigma)],
        p3: [bx, by, f(band.lean), to.len(band.width)],
        fade: [
            f(band.strength),
            to.y(m.down.0),
            to.len(m.down.1),
            f(r.pinch),
        ],
    }
}

/// A line along its field's path (kind 14): the streak, or the greeting's last stroke.
fn intro_line(l: &crate::welcome::LineLook, o: f32, rect: [f32; 4], to: Physical) -> Instance {
    let f = |x: f64| x as f32;
    let (thread, across, rise, down) = match l.ink {
        crate::welcome::LineInk::Down(d) => (0.0, 0.0, (0.0, 0.0), d),
        crate::welcome::LineInk::Thread { across, rise, down } => (1.0, across, rise, down),
    };
    Instance {
        rect,
        color: [
            to.len(l.total),
            to.len(l.reach),
            to.len(l.span.0),
            to.len(l.span.1),
        ],
        p0: [14.0, to.len(l.width), o, f(l.under)],
        p1: [
            f(l.taper.0),
            f(l.taper.1),
            f(l.fade.keep),
            to.len(l.fade.from),
        ],
        p2: [to.len(l.fade.to), thread, f(across), to.y(rise.0)],
        p3: [to.y(rise.1), to.y(down.0), to.len(down.1), 0.0],
        ..Instance::default()
    }
}

/// The greeting (kind 15): its letters as written so far, and its band of light.
fn intro_greeting(
    g: &crate::welcome::GreetingLook,
    o: f32,
    rect: [f32; 4],
    to: Physical,
) -> Instance {
    let f = |x: f64| x as f32;
    let band = g.sheen.unwrap_or(crate::welcome::Band::NONE);
    let [bx, by] = to.at((band.x, band.top));
    Instance {
        rect,
        color: [to.x(g.front), to.len(g.feather), f(g.slant), to.y(g.base)],
        p0: [15.0, to.x(g.ink.0), o, to.len(g.ink.1)],
        p1: [f(g.keep), bx, by, f(band.lean)],
        p2: [to.len(band.width), f(band.strength), 0.0, 0.0],
        ..Instance::default()
    }
}

#[cfg(test)]
mod tests {
    use super::{Bind, FrameInput, Globals, Gpu, Instance, Renderer, Under, Viewport};
    use glint_core::tokens::{Theme, Tokens};

    /// The backdrop is kept while everything it is drawn from is the same, and only
    /// then; the pointer's light moving over the glass is not part of it.
    #[test]
    fn the_backdrop_is_kept_until_something_in_it_changes() {
        let globals = Globals {
            time: 4.0,
            ..Globals::default()
        };
        let item = (Instance::default(), Bind::Picture(7));
        let kept = Under::of(&globals, &[item]);
        assert!(kept.holds(&globals, &[item]));
        let pointed = Globals {
            pointer: [10.0, 20.0, 1.0, 90.0],
            ..globals
        };
        assert!(kept.holds(&pointed, &[item]));
        let drifted = Globals {
            time: 4.5,
            ..globals
        };
        assert!(!kept.holds(&drifted, &[item]));
        let moved = Instance {
            rect: [1.0, 0.0, 0.0, 0.0],
            ..item.0
        };
        assert!(!kept.holds(&globals, &[(moved, item.1)]));
        assert!(!kept.holds(&globals, &[(item.0, Bind::Picture(8))]));
        assert!(!kept.holds(&globals, &[]));
        assert!(!kept.holds(&globals, &[item, item]));
    }

    /// A device that checks what it is asked and draws nothing: no GPU is opened.
    fn blank_gpu() -> Gpu {
        let mut blank = wgpu::InstanceDescriptor::new_without_display_handle();
        blank.backends = wgpu::Backends::NOOP;
        blank.backend_options.noop.enable = true;
        let gpu = Gpu::new(wgpu::Instance::new(blank), None).expect("a blank device");
        gpu.watch();
        gpu
    }

    /// Draws a frame of `size` with a picture of `side` px and words on it; whether it
    /// can be read back.
    fn draws(gpu: &Gpu, renderer: &mut Renderer, side: u32, size: (u32, u32)) -> bool {
        use crate::scene::{Ink, Item, Picture, Rect, Scene};
        use crate::text::{Fonts, Weight};
        let tokens = Tokens::builtin();
        let picture = Picture {
            key: u64::from(side),
            width: side,
            height: side,
            bgra: vec![0; (side * side * 4) as usize].into(),
        };
        let shown = Item::Image {
            id: "picture",
            rect: Rect::new(0.0, 0.0, 64.0, 64.0),
            chamfer: 0.0,
            radius: 0.0,
            picture,
            opacity: 1.0,
            blur: 0.0,
            clip: None,
            uv: crate::scene::WHOLE,
            turn: None,
            on_picture: false,
        };
        let mut fonts = Fonts::embedded();
        let words = Item::Text {
            id: "words",
            x: 0.0,
            y: 0.0,
            run: fonts.layout("Glint 1080p60", 15.0, Weight::Medium, 1.25, 1.0),
            ink: Ink::Primary,
            opacity: 1.0,
        };
        let scene = Scene::new(64.0, 64.0, vec![shown, words]);
        let viewport = Viewport {
            x: 0.0,
            y: 0.0,
            scale: 1.0,
        };
        let input = FrameInput {
            sky: scene.sky,
            scenes: &[(scene, viewport)],
            overlay: &[],
            scale: 1.0,
            now: glint_core::clock::Timestamp::ZERO,
            stand_ins: false,
        };
        renderer
            .render_to_rgba(gpu, size, &tokens, Theme::Dark, &input, Some(&mut fonts))
            .is_some()
    }

    /// Nobody weighs a still window's frames: they are drawn without a timer.
    #[test]
    fn a_frame_is_timed_when_it_is_weighed() {
        let gpu = blank_gpu();
        let mut renderer = Renderer::new(&gpu, wgpu::TextureFormat::Bgra8UnormSrgb);
        let mut timed = |on: bool| {
            renderer.time(on);
            assert!(draws(&gpu, &mut renderer, 8, (64, 64)));
            renderer.timer.as_ref().expect("a timer").last()
        };
        assert_eq!([timed(true), timed(false), timed(false)], [1, 1, 1]);
        assert_eq!([timed(true), timed(true)], [2, 3]);
        assert_eq!(gpu.failed(), None);
    }

    /// Maximized over three 4K displays side by side; wgpu's own limit is 8,192 px.
    #[test]
    fn a_window_over_three_displays_is_drawn() {
        let gpu = blank_gpu();
        let mut renderer = Renderer::new(&gpu, wgpu::TextureFormat::Bgra8UnormSrgb);
        assert_eq!(gpu.surface_size((11_520, 2_160)), (11_520, 2_160));
        assert!(draws(&gpu, &mut renderer, 8, (11_520, 16)));
        assert_eq!(gpu.failed(), None);
        assert_eq!(gpu.surface_size((0, 0)), (1, 1), "minimized");
    }

    #[test]
    fn a_gpu_that_goes_says_so_and_the_next_one_draws() {
        let format = wgpu::TextureFormat::Bgra8UnormSrgb;
        let gpu = blank_gpu();
        let mut renderer = Renderer::new(&gpu, format);
        assert!(draws(&gpu, &mut renderer, 8, (64, 64)));
        assert_eq!(gpu.failed(), None);
        gpu.device.destroy();
        assert!(
            !draws(&gpu, &mut renderer, 9, (64, 64)),
            "nothing left to draw with"
        );
        assert!(gpu.failed().is_some());
        let gpu = blank_gpu();
        let mut renderer = Renderer::new(&gpu, format);
        assert!(draws(&gpu, &mut renderer, 8, (64, 64)));
        assert_eq!(gpu.failed(), None);
    }

    /// A failed export's ember, and that of edits that could not be kept, is light with
    /// no body: the window draws it, not the overlay alone.
    #[test]
    fn light_with_no_body_is_drawn_in_the_window() {
        use crate::scene::{Light, Rect, Tone};
        use glint_core::tokens::{Theme, Tokens};
        let v = super::Viewport::fit((800.0, 600.0), 0.0, 0.0, 800.0, 600.0);
        let ember = |edge: f64, glow: f64| Light::Lens {
            rect: Rect::new(10.0, 10.0, 200.0, 40.0),
            radius: 20.0,
            scale: 1.0,
            body: 0.0,
            edge,
            glow,
            fill: 0.0,
            brightness: 1.0,
            tone: Tone::Warm,
            glint: None,
        };
        let drawn = |light: &Light| {
            super::lit_edge(&Tokens::builtin(), Theme::Dark, light, 1.0, v).map(|i| i.p1)
        };
        let [line, halo, reach, _] = drawn(&ember(1.0, 0.35)).expect("drawn");
        assert!(line > 0.2 && halo > 0.1 && reach > 8.0);
        assert_eq!(drawn(&ember(0.0, 0.0)), None, "nothing lit");
    }

    /// The uniform block the shader reads is the one the app writes: a field added
    /// to one and not the other would only show on a GPU, as garbage or an error.
    #[test]
    fn the_globals_are_laid_out_as_the_shader_reads_them() {
        let source = include_str!("glass.wgsl");
        let module = naga::front::wgsl::parse_str(source).expect("parses");
        let mut layouter = naga::proc::Layouter::default();
        layouter.update(module.to_ctx()).expect("lays out");
        let (globals, _) = module
            .types
            .iter()
            .find(|(_, t)| t.name.as_deref() == Some("Globals"))
            .expect("the shader has Globals");
        assert_eq!(
            layouter[globals].size as usize,
            std::mem::size_of::<super::Globals>()
        );
    }

    /// A faint fill in the window reads as the snapshots show it: blended
    /// in linear light at its corrected coverage over the ground it lies on, it lands
    /// where the snapshot's sRGB blend does; uncorrected, a night wash is a slab.
    #[test]
    fn a_flat_fill_in_the_window_reads_as_in_the_snapshots() {
        use crate::scene::Ink;
        use crate::sheet::raster::{ink, under};
        use glint_core::tokens::{Theme, Tokens};
        let tokens = Tokens::builtin();
        let encode = |v: f64| 255.0 * glint_core::srgb::encode(v.clamp(0.0, 1.0));
        // The ground's luminance blended toward the ink's, in sRGB and in linear light.
        let blends = |theme, which, alpha: f64| {
            let (c, strength) = ink(&tokens, theme, which);
            let (t, g) = (
                crate::blend::luminance(c),
                crate::blend::luminance(under(&tokens, theme, which)),
            );
            let a = strength * alpha;
            let snapshot = encode(g) + a * (encode(t) - encode(g));
            let fixed = super::flat_alpha(&tokens, theme, which, alpha);
            let window = |k: f64| encode(g + k * (t - g));
            (
                (snapshot - window(fixed)).abs(),
                (snapshot - window(a)).abs(),
            )
        };
        for theme in [Theme::Dark, Theme::Light] {
            let look = &tokens.look;
            for (which, alpha) in [
                (Ink::Fill, 1.0),
                (Ink::Fill, look.hover),
                (Ink::Line, 1.0),
                (Ink::Accent, look.chosen),
                (Ink::Background, look.crop_dim),
            ] {
                let (fixed, raw) = blends(theme, which, alpha);
                assert!(fixed < 1.0, "{theme:?} {which:?} at {alpha}: {fixed} off");
                if theme == Theme::Dark && which == Ink::Fill {
                    assert!(
                        raw > 20.0,
                        "uncorrected, the night's wash is a slab ({raw})"
                    );
                }
            }
        }
    }

    #[test]
    fn blur_levels_grow_with_radius() {
        assert_eq!(Renderer::levels_for(0.0), 0);
        assert!(Renderer::levels_for(20.0) >= 3);
        assert!(Renderer::levels_for(40.0) > Renderer::levels_for(20.0));
    }

    #[test]
    fn viewport_fits_and_centers() {
        let v = Viewport::fit((400.0, 200.0), 0.0, 0.0, 800.0, 800.0);
        assert_eq!(v.scale, 2.0);
        assert_eq!(v.y, 200.0);
    }
}
