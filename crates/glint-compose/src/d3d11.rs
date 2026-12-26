//! The compositor on the GPU (Windows): D3D11, on the device capture and AMF already
//! share, so the game's frame never leaves the GPU. One quad per layer, drawn by
//! `d3d11.hlsl`, which carries the same math as [`crate::mask`] and
//! [`crate::cpu`]; the `compose_check` example compares the two pixel by pixel.
//!
//! FFI module: `unsafe` is allowed here only. Each block states its invariant.
#![expect(unsafe_code, reason = "Direct3D 11 is called through COM")]

use std::collections::HashMap;
use std::ffi::c_void;

use glint_core::clock::Timestamp;
use glint_core::config::ScaleFilter;
use glint_core::media::Bgra;
use glint_core::scene::{Kind, Layer, Shape, Source};
use windows::Win32::Graphics::Direct3D::Fxc::{D3DCOMPILE_OPTIMIZATION_LEVEL3, D3DCompile};
use windows::Win32::Graphics::Direct3D::{D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP, ID3DBlob};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE,
    D3D11_BLEND_DESC, D3D11_BLEND_INV_SRC_ALPHA, D3D11_BLEND_ONE, D3D11_BLEND_OP_ADD,
    D3D11_BLEND_SRC_ALPHA, D3D11_BLEND_ZERO, D3D11_BUFFER_DESC, D3D11_COLOR_WRITE_ENABLE_ALL,
    D3D11_COMPARISON_NEVER, D3D11_CULL_NONE, D3D11_FILL_SOLID, D3D11_FILTER_MIN_MAG_MIP_LINEAR,
    D3D11_RASTERIZER_DESC, D3D11_RENDER_TARGET_BLEND_DESC, D3D11_SAMPLER_DESC,
    D3D11_TEXTURE_ADDRESS_CLAMP, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_VIEWPORT,
    ID3D11BlendState, ID3D11Buffer, ID3D11Device, ID3D11DeviceContext, ID3D11PixelShader,
    ID3D11RasterizerState, ID3D11RenderTargetView, ID3D11SamplerState, ID3D11ShaderResourceView,
    ID3D11Texture2D, ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::core::s;

use crate::{ComposeError, Compositor, Inputs, Live, filter};

const SHADER: &str = include_str!("d3d11.hlsl");
/// Output textures in rotation: the pipeline keeps the last frame to repeat it while
/// the next one is drawn.
const OUTPUTS: usize = 3;
/// The webcam's place among the uploads: never a file's path.
const WEBCAM: &str = "\0webcam";

fn fail(what: &str, e: &windows::core::Error) -> ComposeError {
    ComposeError::Failed(format!("{what}: {e}"))
}

fn missing(what: &str) -> ComposeError {
    ComposeError::Failed(format!("{what}: none returned"))
}

/// The constant buffer, laid out as `cbuffer Layer` in the shader (128 bytes).
#[repr(C)]
struct Constants {
    dest: [f32; 4],
    uv: [f32; 4],
    border_color: [f32; 4],
    frame: [f32; 2],
    radius: f32,
    border: f32,
    opacity: f32,
    shape: u32,
    pad: [f32; 2],
    /// The point it turns about, then the cosine and sine of its turn.
    turn: [f32; 4],
    /// Source pixels under an output pixel on each axis, then the source's size.
    sampling: [f32; 4],
    /// The downscale filter: 0 bilinear, 1 bicubic, 2 Lanczos, 3 area.
    filter: u32,
    /// The filter's footprints, as `filter::footprint` gives them, and padding.
    footprint: [f32; 2],
    pad2: f32,
}

/// A CPU image uploaded to the GPU, kept while its stamp holds.
struct Uploaded {
    time: Timestamp,
    size: (u32, u32),
    texture: ID3D11Texture2D,
    view: ID3D11ShaderResourceView,
}

/// Composites on a D3D11 device.
pub struct D3d11Compositor {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    constants: ID3D11Buffer,
    sampler: ID3D11SamplerState,
    blend: ID3D11BlendState,
    raster: ID3D11RasterizerState,
    outputs: Vec<(ID3D11Texture2D, ID3D11RenderTargetView, (u32, u32))>,
    next: usize,
    uploads: HashMap<String, Uploaded>,
    filter: ScaleFilter,
}

// SAFETY: D3D11 devices are free-threaded and the capture device is created
// multithread-protected (glint-capture `d3d::create_device`); the compositor and its
// immediate context are used from one thread at a time (the pipeline's).
unsafe impl Send for D3d11Compositor {}

fn compile(entry: &str, target: &str) -> Result<ID3DBlob, ComposeError> {
    let entry = std::ffi::CString::new(entry).map_err(|_| missing("entry"))?;
    let target = std::ffi::CString::new(target).map_err(|_| missing("target"))?;
    let mut code = None;
    let mut errors = None;
    // SAFETY: the source pointer and length describe `SHADER`; the C strings outlive
    // the call; the out parameters receive blobs.
    let result = unsafe {
        D3DCompile(
            SHADER.as_ptr().cast::<c_void>(),
            SHADER.len(),
            s!("d3d11.hlsl"),
            None,
            None,
            windows::core::PCSTR(entry.as_ptr().cast()),
            windows::core::PCSTR(target.as_ptr().cast()),
            D3DCOMPILE_OPTIMIZATION_LEVEL3,
            0,
            &mut code,
            Some(&mut errors),
        )
    };
    if let Err(e) = result {
        let message = errors
            .map(|blob: ID3DBlob| String::from_utf8_lossy(bytes(&blob)).into_owned())
            .unwrap_or_default();
        return Err(ComposeError::Failed(format!("shader {e}: {message}")));
    }
    code.ok_or_else(|| missing("shader code"))
}

fn bytes(blob: &ID3DBlob) -> &[u8] {
    // SAFETY: a blob's pointer and size describe its buffer, alive as long as it is.
    unsafe {
        std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize())
    }
}

fn texture_desc(size: (u32, u32), bind: u32) -> D3D11_TEXTURE2D_DESC {
    D3D11_TEXTURE2D_DESC {
        Width: size.0,
        Height: size.1,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: bind,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    }
}

impl D3d11Compositor {
    /// A compositor on `device`: compiles its shaders and creates its fixed state.
    pub fn new(device: &ID3D11Device) -> Result<Self, ComposeError> {
        let vs_code = compile("vs", "vs_5_0")?;
        let ps_code = compile("ps", "ps_5_0")?;
        // SAFETY: every description is a plain struct filled here; out parameters
        // receive the created objects.
        unsafe {
            let context = device
                .GetImmediateContext()
                .map_err(|e| fail("context", &e))?;
            let mut vs = None;
            device
                .CreateVertexShader(bytes(&vs_code), None, Some(&mut vs))
                .map_err(|e| fail("vertex shader", &e))?;
            let mut ps = None;
            device
                .CreatePixelShader(bytes(&ps_code), None, Some(&mut ps))
                .map_err(|e| fail("pixel shader", &e))?;
            let mut constants = None;
            device
                .CreateBuffer(
                    &D3D11_BUFFER_DESC {
                        ByteWidth: u32::try_from(size_of::<Constants>()).unwrap_or(96),
                        Usage: D3D11_USAGE_DEFAULT,
                        BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                        ..Default::default()
                    },
                    None,
                    Some(&mut constants),
                )
                .map_err(|e| fail("constant buffer", &e))?;
            let mut sampler = None;
            device
                .CreateSamplerState(
                    &D3D11_SAMPLER_DESC {
                        Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
                        AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
                        AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
                        AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                        MipLODBias: 0.0,
                        MaxAnisotropy: 1,
                        ComparisonFunc: D3D11_COMPARISON_NEVER,
                        BorderColor: [0.0; 4],
                        MinLOD: 0.0,
                        MaxLOD: f32::MAX,
                    },
                    Some(&mut sampler),
                )
                .map_err(|e| fail("sampler", &e))?;
            let mut blend_desc = D3D11_BLEND_DESC::default();
            blend_desc.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
                BlendEnable: true.into(),
                SrcBlend: D3D11_BLEND_SRC_ALPHA,
                DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
                BlendOp: D3D11_BLEND_OP_ADD,
                // The frame stays opaque.
                SrcBlendAlpha: D3D11_BLEND_ZERO,
                DestBlendAlpha: D3D11_BLEND_ONE,
                BlendOpAlpha: D3D11_BLEND_OP_ADD,
                RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
            };
            let mut blend = None;
            device
                .CreateBlendState(&blend_desc, Some(&mut blend))
                .map_err(|e| fail("blend state", &e))?;
            let mut raster = None;
            device
                .CreateRasterizerState(
                    &D3D11_RASTERIZER_DESC {
                        FillMode: D3D11_FILL_SOLID,
                        CullMode: D3D11_CULL_NONE,
                        DepthClipEnable: true.into(),
                        ..Default::default()
                    },
                    Some(&mut raster),
                )
                .map_err(|e| fail("rasterizer state", &e))?;
            Ok(Self {
                device: device.clone(),
                context,
                vs: vs.ok_or_else(|| missing("vertex shader"))?,
                ps: ps.ok_or_else(|| missing("pixel shader"))?,
                constants: constants.ok_or_else(|| missing("constant buffer"))?,
                sampler: sampler.ok_or_else(|| missing("sampler"))?,
                blend: blend.ok_or_else(|| missing("blend state"))?,
                raster: raster.ok_or_else(|| missing("rasterizer state"))?,
                outputs: Vec::new(),
                next: 0,
                uploads: HashMap::new(),
                filter: ScaleFilter::Bilinear,
            })
        }
    }

    /// Resamples scaled pictures with `filter`.
    #[must_use]
    pub fn with_filter(mut self, filter: ScaleFilter) -> Self {
        self.filter = filter;
        self
    }

    /// The next output texture of `size`, created on first use or when the size
    /// changed.
    fn output(
        &mut self,
        size: (u32, u32),
    ) -> Result<(ID3D11Texture2D, ID3D11RenderTargetView), ComposeError> {
        self.next = (self.next + 1) % OUTPUTS;
        if self.outputs.get(self.next).is_none_or(|o| o.2 != size) {
            let bind = (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32;
            let mut texture = None;
            let mut view = None;
            // SAFETY: a plain render-target texture and its view; out parameters valid.
            unsafe {
                self.device
                    .CreateTexture2D(&texture_desc(size, bind), None, Some(&mut texture))
                    .map_err(|e| fail("output texture", &e))?;
                let texture = texture.as_ref().ok_or_else(|| missing("output texture"))?;
                self.device
                    .CreateRenderTargetView(texture, None, Some(&mut view))
                    .map_err(|e| fail("output view", &e))?;
            }
            let entry = (
                texture.ok_or_else(|| missing("output texture"))?,
                view.ok_or_else(|| missing("output view"))?,
                size,
            );
            if self.next < self.outputs.len() {
                self.outputs[self.next] = entry;
            } else {
                self.outputs.push(entry);
                self.next = self.outputs.len() - 1;
            }
        }
        let (texture, view, _) = &self.outputs[self.next];
        Ok((texture.clone(), view.clone()))
    }

    /// The view of a CPU image, uploaded when its stamp changed.
    fn upload(
        &mut self,
        key: &str,
        time: Timestamp,
        image: &Bgra,
    ) -> Result<ID3D11ShaderResourceView, ComposeError> {
        let size = (image.width, image.height);
        let stale = self
            .uploads
            .get(key)
            .is_none_or(|u| u.size != size || u.time != time);
        if !stale {
            return self
                .uploads
                .get(key)
                .map(|u| u.view.clone())
                .ok_or_else(|| missing("upload"));
        }
        let reuse = self.uploads.get(key).filter(|u| u.size == size);
        let (texture, view) = if let Some(u) = reuse {
            (u.texture.clone(), u.view.clone())
        } else {
            let mut texture = None;
            let mut view = None;
            // SAFETY: a plain sampled texture and its view; out parameters valid.
            unsafe {
                self.device
                    .CreateTexture2D(
                        &texture_desc(size, D3D11_BIND_SHADER_RESOURCE.0 as u32),
                        None,
                        Some(&mut texture),
                    )
                    .map_err(|e| fail("upload texture", &e))?;
                let texture = texture.as_ref().ok_or_else(|| missing("upload texture"))?;
                self.device
                    .CreateShaderResourceView(texture, None, Some(&mut view))
                    .map_err(|e| fail("upload view", &e))?;
            }
            (
                texture.ok_or_else(|| missing("upload texture"))?,
                view.ok_or_else(|| missing("upload view"))?,
            )
        };
        if image.data.len() < (size.0 * size.1 * 4) as usize {
            return Err(ComposeError::Failed("image data is short".into()));
        }
        // SAFETY: rows are `width * 4` bytes apart and `data` holds `height` of them
        // (checked above); the texture is `size`.
        unsafe {
            self.context.UpdateSubresource(
                &texture,
                0,
                None,
                image.data.as_ptr().cast(),
                size.0 * 4,
                0,
            );
        }
        self.uploads.insert(
            key.to_owned(),
            Uploaded {
                time,
                size,
                texture,
                view: view.clone(),
            },
        );
        Ok(view)
    }
}

impl Compositor for D3d11Compositor {
    type Image = ID3D11Texture2D;

    #[expect(
        clippy::too_many_lines,
        reason = "one frame's layers, each uploaded and drawn in order"
    )]
    fn compose(
        &mut self,
        frame: (u32, u32),
        layers: &[Layer],
        live: &Live<'_, ID3D11Texture2D>,
        inputs: &Inputs<'_>,
    ) -> Result<ID3D11Texture2D, ComposeError> {
        // A picture that left the scene leaves video memory with it.
        self.uploads.retain(|key, _| match key.as_str() {
            WEBCAM => inputs.webcam.is_some(),
            path => inputs.images.contains_key(path),
        });
        let mut views = Vec::with_capacity(layers.len());
        for layer in layers {
            let view = match layer.kind {
                Kind::Game | Kind::Display | Kind::Window | Kind::Video | Kind::Device => {
                    match live.of(layer, inputs.sources) {
                        Some(texture) => {
                            let mut view = None;
                            let mut desc = D3D11_TEXTURE2D_DESC::default();
                            // SAFETY: a captured texture is BGRA on this device with the
                            // shader-resource bind; out parameters valid.
                            unsafe {
                                texture.GetDesc(&mut desc);
                                self.device
                                    .CreateShaderResourceView(texture, None, Some(&mut view))
                                    .map_err(|e| fail("captured view", &e))?;
                            }
                            view.map(|v| (v, (desc.Width, desc.Height)))
                        }
                        None => None,
                    }
                }
                Kind::Webcam | Kind::Image | Kind::Color | Kind::Text | Kind::Slideshow => {
                    match inputs.of(layer) {
                        Some(stamped) => {
                            let source = inputs.sources.get(layer.index);
                            let key = match layer.kind {
                                Kind::Webcam => WEBCAM.to_owned(),
                                Kind::Color => source
                                    .map(|s| crate::color_key(&s.color))
                                    .unwrap_or_default(),
                                Kind::Text => source.and_then(Source::text_key).unwrap_or_default(),
                                Kind::Slideshow => {
                                    source.and_then(Source::slides_key).unwrap_or_default()
                                }
                                Kind::Image
                                | Kind::Game
                                | Kind::Display
                                | Kind::Window
                                | Kind::Video
                                | Kind::Device => {
                                    source.map(|s| s.path.clone()).unwrap_or_default()
                                }
                            };
                            let size = (stamped.value.width, stamped.value.height);
                            Some((self.upload(&key, stamped.time, &stamped.value)?, size))
                        }
                        None => None,
                    }
                }
            };
            if let Some((view, size)) = view {
                views.push((layer, view, size));
            }
        }
        let (texture, target) = self.output(frame)?;
        let (fw, fh) = (frame.0 as f32, frame.1 as f32);
        // SAFETY: every bound object was created on this device and lives through the
        // calls; the constants are a `repr(C)` value read during `UpdateSubresource`.
        unsafe {
            let c = &self.context;
            c.OMSetRenderTargets(Some(&[Some(target.clone())]), None);
            c.ClearRenderTargetView(&target, &[0.0, 0.0, 0.0, 1.0]);
            c.RSSetViewports(Some(&[D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: fw,
                Height: fh,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            }]));
            c.RSSetState(&self.raster);
            c.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            c.IASetInputLayout(None);
            c.VSSetShader(&self.vs, None);
            c.PSSetShader(&self.ps, None);
            c.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
            c.VSSetConstantBuffers(0, Some(&[Some(self.constants.clone())]));
            c.PSSetConstantBuffers(0, Some(&[Some(self.constants.clone())]));
            c.OMSetBlendState(&self.blend, None, u32::MAX);
            for (layer, view, (sw, sh)) in &views {
                let rgba = layer.border_rgba.map(|v| f32::from(v) / 255.0);
                let (sw, sh) = (*sw as f32, *sh as f32);
                // Source pixels under one output pixel, along the layer's own axes.
                let scale = (
                    (layer.uv.u1 - layer.uv.u0).abs() * sw / layer.dest.w.max(1e-3),
                    (layer.uv.v1 - layer.uv.v0).abs() * sh / layer.dest.h.max(1e-3),
                );
                let constants = Constants {
                    dest: [layer.dest.x, layer.dest.y, layer.dest.w, layer.dest.h],
                    uv: [layer.uv.u0, layer.uv.v0, layer.uv.u1, layer.uv.v1],
                    border_color: rgba,
                    frame: [fw, fh],
                    radius: layer.radius,
                    border: layer.border,
                    opacity: layer.opacity,
                    shape: match layer.shape {
                        Shape::Rect => 0,
                        Shape::Rounded => 1,
                        Shape::Circle => 2,
                        Shape::Chamfer => 3,
                    },
                    pad: [0.0; 2],
                    turn: {
                        let (cos, sin) = layer.turn();
                        let pivot = layer.pivot();
                        [pivot.0, pivot.1, cos, sin]
                    },
                    sampling: [scale.0, scale.1, sw, sh],
                    filter: match self.filter {
                        ScaleFilter::Bilinear => 0,
                        ScaleFilter::Bicubic => 1,
                        ScaleFilter::Lanczos => 2,
                        ScaleFilter::Area => 3,
                    },
                    footprint: [
                        filter::footprint(self.filter, scale.0),
                        filter::footprint(self.filter, scale.1),
                    ],
                    pad2: 0.0,
                };
                c.UpdateSubresource(
                    &self.constants,
                    0,
                    None,
                    (&raw const constants).cast(),
                    0,
                    0,
                );
                c.PSSetShaderResources(0, Some(&[Some(view.clone())]));
                c.Draw(4, 0);
            }
            c.PSSetShaderResources(0, Some(&[None]));
            c.OMSetRenderTargets(None, None);
        }
        Ok(texture)
    }

    fn release(&mut self) {
        self.uploads.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::D3d11Compositor;
    use crate::{Compositor, Inputs, Live, Stamped};
    use glint_core::clock::Timestamp;
    use glint_core::media::Bgra;
    use glint_core::scene::{self, Source};
    use std::collections::BTreeMap;
    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_WARP;
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice,
    };

    /// Pictures tried in Studio while the desktop is captured for days would otherwise
    /// all stay in the game's video memory.
    #[test]
    fn a_picture_that_left_the_scene_leaves_video_memory() {
        let mut device = None;
        // SAFETY: Windows' software device: no graphics card; the out parameter
        // receives it.
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_WARP,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                None,
            )
        }
        .expect("a WARP device");
        let mut c = D3d11Compositor::new(&device.expect("a device")).expect("a compositor");
        let frame = (64, 36);
        let (game, _) = c.output(frame).expect("a texture");
        let captures = BTreeMap::new();
        let picture = |w, h| Stamped {
            time: Timestamp::ZERO,
            value: Bgra {
                width: w,
                height: h,
                data: vec![200; (w * h * 4) as usize].into(),
            },
        };
        let camera = picture(16, 9);
        let mut draw = |paths: &[&str], camera: Option<&Stamped<Bgra>>| {
            let mut sources = vec![Source::webcam()];
            sources.extend(paths.iter().map(|p| Source::image(*p)));
            let images: BTreeMap<String, Stamped<Bgra>> = paths
                .iter()
                .map(|p| ((*p).to_owned(), picture(8, 4)))
                .collect();
            let layers = scene::layers(&sources, frame, |_, _| Some((8, 4)));
            let live = Live {
                game: &game,
                captures: &captures,
            };
            let inputs = Inputs {
                webcam: camera,
                images: &images,
                sources: &sources,
            };
            c.compose(frame, &layers, &live, &inputs).expect("drawn");
            let mut held: Vec<String> = c.uploads.keys().cloned().collect();
            held.sort();
            held
        };
        assert_eq!(draw(&["a.png", "b.png"], None), ["a.png", "b.png"]);
        assert_eq!(draw(&["b.png", "c.png"], None), ["b.png", "c.png"]);
        assert_eq!(draw(&["c.png"], Some(&camera)), [super::WEBCAM, "c.png"]);
        assert_eq!(draw(&["c.png"], None), ["c.png"]);
        // The game alone needs no drawing at all.
        c.release();
        assert!(c.uploads.is_empty());
    }

    /// The shader is compiled when a compositor is made, on the capture thread; a
    /// mistake in it would only show there. The compiler runs on the CPU.
    #[test]
    fn the_shader_compiles() {
        for (entry, target) in [("vs", "vs_5_0"), ("ps", "ps_5_0")] {
            if let Err(e) = super::compile(entry, target) {
                panic!("{entry}: {e}");
            }
        }
    }
}
