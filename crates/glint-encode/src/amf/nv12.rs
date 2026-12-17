//! BGRA to NV12 on the GPU, in the stream's color, so the encoder
//! is fed what OBS feeds it: AMF reads ahead (pre-analysis, which QVBR and
//! look-ahead need) only from NV12, and Glint, not the driver, decides the matrix
//! and range. One NV12 texture is drawn each frame, its luma plane then its chroma
//! plane, and copied into the encoder's surface on the same immediate context, so
//! the next frame never overwrites one still being read.
//!
//! The math is `Color::to_yuv`, tested on any OS; `nv12.hlsl` applies it.
//!
//! FFI module: `unsafe` is allowed here only. Each block states its invariant.
#![expect(unsafe_code, reason = "FFI: each unsafe block states its invariant")]

use std::ffi::c_void;

use glint_core::media::Color;
use windows::Win32::Graphics::Direct3D::Fxc::{D3DCOMPILE_OPTIMIZATION_LEVEL3, D3DCompile};
use windows::Win32::Graphics::Direct3D::{D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, ID3DBlob};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_RENDER_TARGET, D3D11_BUFFER_DESC,
    D3D11_FORMAT_SUPPORT_RENDER_TARGET, D3D11_RENDER_TARGET_VIEW_DESC,
    D3D11_RENDER_TARGET_VIEW_DESC_0, D3D11_RTV_DIMENSION_TEXTURE2D, D3D11_TEX2D_RTV,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_VIEWPORT, ID3D11Buffer, ID3D11Device,
    ID3D11DeviceContext, ID3D11PixelShader, ID3D11RenderTargetView, ID3D11Texture2D,
    ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_NV12, DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_R8G8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::core::{PCSTR, s};

const SHADER: &str = include_str!("nv12.hlsl");

/// The constant buffer, laid out as `cbuffer Color` (64 bytes).
#[repr(C)]
struct Constants {
    rows: [[f32; 4]; 3],
    size: [i32; 4],
}

/// Draws BGRA pictures into one NV12 texture.
pub(crate) struct Nv12 {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    vs: ID3D11VertexShader,
    luma: ID3D11PixelShader,
    chroma: ID3D11PixelShader,
    constants: ID3D11Buffer,
    texture: ID3D11Texture2D,
    planes: [ID3D11RenderTargetView; 2],
    size: (u32, u32),
}

/// Compiles one entry point of `nv12.hlsl`.
pub(crate) fn compile(entry: &str, target: &str) -> Result<ID3DBlob, String> {
    let entry = std::ffi::CString::new(entry).map_err(|e| e.to_string())?;
    let target = std::ffi::CString::new(target).map_err(|e| e.to_string())?;
    let mut code = None;
    let mut errors = None;
    // SAFETY: the source pointer and length describe `SHADER`; the C strings outlive
    // the call; the out parameters receive blobs.
    let result = unsafe {
        D3DCompile(
            SHADER.as_ptr().cast::<c_void>(),
            SHADER.len(),
            s!("nv12.hlsl"),
            None,
            None,
            PCSTR(entry.as_ptr().cast()),
            PCSTR(target.as_ptr().cast()),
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
        return Err(format!("NV12 shader {e}: {message}"));
    }
    code.ok_or_else(|| "NV12 shader: no code".to_owned())
}

fn bytes(blob: &ID3DBlob) -> &[u8] {
    // SAFETY: a blob's pointer and size describe its buffer, alive as long as it is.
    unsafe {
        std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize())
    }
}

impl Nv12 {
    /// A converter for `size` (even) pictures in `color` on `device`, or why the
    /// device cannot draw into NV12.
    pub(crate) fn new(
        device: &ID3D11Device,
        size: (u32, u32),
        color: Color,
    ) -> Result<Self, String> {
        let at = |what: &'static str| move |e: windows::core::Error| format!("NV12 {what}: {e}");
        let vs_code = compile("vs", "vs_5_0")?;
        let luma_code = compile("ps_luma", "ps_5_0")?;
        let chroma_code = compile("ps_chroma", "ps_5_0")?;
        // SAFETY: plain descriptions filled here; out parameters receive the created
        // objects; the initial constants are a `repr(C)` value alive for the call.
        unsafe {
            let support = device
                .CheckFormatSupport(DXGI_FORMAT_NV12)
                .map_err(at("format support"))?;
            if support & D3D11_FORMAT_SUPPORT_RENDER_TARGET.0 as u32 == 0 {
                return Err("the device cannot draw into NV12".into());
            }
            let context = device.GetImmediateContext().map_err(at("context"))?;
            let mut vs = None;
            device
                .CreateVertexShader(bytes(&vs_code), None, Some(&mut vs))
                .map_err(at("vertex shader"))?;
            let mut luma = None;
            device
                .CreatePixelShader(bytes(&luma_code), None, Some(&mut luma))
                .map_err(at("luma shader"))?;
            let mut chroma = None;
            device
                .CreatePixelShader(bytes(&chroma_code), None, Some(&mut chroma))
                .map_err(at("chroma shader"))?;
            let values = Constants {
                rows: color.to_yuv(),
                size: [size.0 as i32, size.1 as i32, 0, 0],
            };
            let mut constants = None;
            device
                .CreateBuffer(
                    &D3D11_BUFFER_DESC {
                        ByteWidth: size_of::<Constants>() as u32,
                        Usage: D3D11_USAGE_DEFAULT,
                        BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                        ..Default::default()
                    },
                    Some(
                        &windows::Win32::Graphics::Direct3D11::D3D11_SUBRESOURCE_DATA {
                            pSysMem: (&raw const values).cast(),
                            SysMemPitch: 0,
                            SysMemSlicePitch: 0,
                        },
                    ),
                    Some(&mut constants),
                )
                .map_err(at("constants"))?;
            let mut texture = None;
            device
                .CreateTexture2D(
                    &D3D11_TEXTURE2D_DESC {
                        Width: size.0,
                        Height: size.1,
                        MipLevels: 1,
                        ArraySize: 1,
                        Format: DXGI_FORMAT_NV12,
                        SampleDesc: DXGI_SAMPLE_DESC {
                            Count: 1,
                            Quality: 0,
                        },
                        Usage: D3D11_USAGE_DEFAULT,
                        BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
                        CPUAccessFlags: 0,
                        MiscFlags: 0,
                    },
                    None,
                    Some(&mut texture),
                )
                .map_err(at("texture"))?;
            let texture = texture.ok_or("NV12 texture: none")?;
            // An R8 view is the luma plane, an R8G8 view the chroma plane.
            let plane = |format| -> Result<ID3D11RenderTargetView, String> {
                let mut view = None;
                device
                    .CreateRenderTargetView(
                        &texture,
                        Some(&D3D11_RENDER_TARGET_VIEW_DESC {
                            Format: format,
                            ViewDimension: D3D11_RTV_DIMENSION_TEXTURE2D,
                            Anonymous: D3D11_RENDER_TARGET_VIEW_DESC_0 {
                                Texture2D: D3D11_TEX2D_RTV { MipSlice: 0 },
                            },
                        }),
                        Some(&mut view),
                    )
                    .map_err(at("plane view"))?;
                view.ok_or_else(|| "NV12 plane view: none".to_owned())
            };
            let planes = [plane(DXGI_FORMAT_R8_UNORM)?, plane(DXGI_FORMAT_R8G8_UNORM)?];
            Ok(Self {
                device: device.clone(),
                context,
                vs: vs.ok_or("NV12 vertex shader: none")?,
                luma: luma.ok_or("NV12 luma shader: none")?,
                chroma: chroma.ok_or("NV12 chroma shader: none")?,
                constants: constants.ok_or("NV12 constants: none")?,
                texture,
                planes,
                size,
            })
        }
    }

    /// The NV12 texture it draws into: for textures made like it.
    pub(crate) fn texture(&self) -> &ID3D11Texture2D {
        &self.texture
    }

    /// Draws `picture` (BGRA, at least the converter's size, on its device) into
    /// the NV12 texture, and returns it.
    pub(crate) fn convert(
        &mut self,
        picture: &ID3D11Texture2D,
    ) -> Result<&ID3D11Texture2D, String> {
        let at = |what: &'static str| move |e: windows::core::Error| format!("NV12 {what}: {e}");
        let mut view = None;
        // SAFETY: the picture is a BGRA texture on this device with the shader-resource
        // bind (a capture's or the compositor's); every bound object lives through
        // the calls; bindings are cleared after, so the picture can be drawn into
        // again.
        unsafe {
            self.device
                .CreateShaderResourceView(picture, None, Some(&mut view))
                .map_err(at("picture view"))?;
            let c = &self.context;
            c.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            c.IASetInputLayout(None);
            c.RSSetState(None);
            c.OMSetBlendState(None, None, u32::MAX);
            c.VSSetShader(&self.vs, None);
            c.PSSetConstantBuffers(0, Some(&[Some(self.constants.clone())]));
            c.PSSetShaderResources(0, Some(&[view]));
            for (plane, shader, scale) in [
                (&self.planes[0], &self.luma, 1),
                (&self.planes[1], &self.chroma, 2),
            ] {
                c.OMSetRenderTargets(Some(&[Some(plane.clone())]), None);
                c.RSSetViewports(Some(&[D3D11_VIEWPORT {
                    TopLeftX: 0.0,
                    TopLeftY: 0.0,
                    Width: (self.size.0 / scale) as f32,
                    Height: (self.size.1 / scale) as f32,
                    MinDepth: 0.0,
                    MaxDepth: 1.0,
                }]));
                c.PSSetShader(shader, None);
                c.Draw(3, 0);
            }
            c.PSSetShaderResources(0, Some(&[None]));
            c.OMSetRenderTargets(None, None);
        }
        Ok(&self.texture)
    }
}

#[cfg(test)]
mod tests {
    /// The shader is compiled when an encoder opens, on the capture thread; a
    /// mistake in it would only show there. The compiler runs on the CPU.
    #[test]
    fn the_shader_compiles() {
        for (entry, target) in [
            ("vs", "vs_5_0"),
            ("ps_luma", "ps_5_0"),
            ("ps_chroma", "ps_5_0"),
        ] {
            if let Err(e) = super::compile(entry, target) {
                panic!("{entry}: {e}");
            }
        }
    }
}
