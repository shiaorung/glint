//! A GPU encoder for frames in CPU memory, like a camera's: each frame is
//! uploaded into one reusable BGRA texture, which the encoder reads during its
//! `encode` on the same immediate context (AMF copies it; Media Foundation's draw
//! it into NV12 first), so the next upload never overwrites a frame
//! still being read.
//!
//! FFI module: `unsafe` is allowed here only. Each block states its invariant.
#![expect(unsafe_code, reason = "FFI: each unsafe block states its invariant")]

use glint_core::clock::Timestamp;
use glint_core::media::{Bgra, Packet, StreamInfo};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_SHADER_RESOURCE, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, ID3D11Device,
    ID3D11DeviceContext, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};

use crate::{EncodeError, Encoder, Settings};

/// A GPU encoder fed from CPU frames.
pub struct Upload<E> {
    inner: E,
    context: ID3D11DeviceContext,
    texture: ID3D11Texture2D,
}

// SAFETY: as the encoder it holds; the context and texture belong to the same
// multithread-protected device and are used by the encoding thread only.
unsafe impl<E: Send> Send for Upload<E> {}

impl<E: Encoder<Image = ID3D11Texture2D>> Upload<E> {
    /// `inner`, opened on `device`, reading CPU frames of its size.
    pub fn new(device: &ID3D11Device, inner: E) -> Result<Self, EncodeError> {
        let settings = inner.settings();
        let desc = D3D11_TEXTURE2D_DESC {
            Width: settings.width,
            Height: settings.height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let backend =
            |what: &str, e: windows::core::Error| EncodeError::Backend(format!("{what}: {e}"));
        // SAFETY: a plain texture description; out parameters are owned on return.
        let (texture, context) = unsafe {
            let mut texture = None;
            device
                .CreateTexture2D(&desc, None, Some(&mut texture))
                .map_err(|e| backend("upload texture", e))?;
            let context = device
                .GetImmediateContext()
                .map_err(|e| backend("context", e))?;
            (texture, context)
        };
        Ok(Self {
            inner,
            context,
            texture: texture.ok_or_else(|| EncodeError::Backend("no upload texture".into()))?,
        })
    }
}

impl<E: Encoder<Image = ID3D11Texture2D>> Encoder for Upload<E> {
    type Image = Bgra;

    fn stream(&self) -> StreamInfo {
        self.inner.stream()
    }

    fn backend(&self) -> String {
        self.inner.backend()
    }

    fn settings(&self) -> Settings {
        self.inner.settings()
    }

    fn encode(&mut self, image: &Bgra, time: Timestamp, keyframe: bool) -> Result<(), EncodeError> {
        let s = self.inner.settings();
        if (image.width & !1, image.height & !1) != (s.width, s.height) {
            return Err(EncodeError::Size {
                got: (image.width, image.height),
                want: (s.width, s.height),
            });
        }
        // SAFETY: the source rows are `image.width * 4` bytes apart and the data
        // holds `height` of them; the copy reads within that.
        unsafe {
            self.context.UpdateSubresource(
                &self.texture,
                0,
                None,
                image.data.as_ptr().cast(),
                image.width * 4,
                0,
            );
        }
        self.inner.encode(&self.texture, time, keyframe)
    }

    fn receive(&mut self) -> Result<Option<Packet>, EncodeError> {
        self.inner.receive()
    }

    fn flush(&mut self) -> Result<Vec<Packet>, EncodeError> {
        self.inner.flush()
    }
}

/// A `w` by `h` BGRA gradient on `device`.
pub(crate) fn gradient(
    device: &ID3D11Device,
    w: u32,
    h: u32,
) -> Result<ID3D11Texture2D, EncodeError> {
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_BIND_SHADER_RESOURCE, D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE2D_DESC,
        D3D11_USAGE_DEFAULT,
    };
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};

    let mut pixels = vec![0u8; (w * h * 4) as usize];
    for (i, px) in pixels.chunks_mut(4).enumerate() {
        let (x, y) = (i as u32 % w, i as u32 / w);
        px.copy_from_slice(&[(x % 256) as u8, (y % 256) as u8, 128, 255]);
    }
    let desc = D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let data = D3D11_SUBRESOURCE_DATA {
        pSysMem: pixels.as_ptr().cast(),
        SysMemPitch: w * 4,
        SysMemSlicePitch: 0,
    };
    let mut texture = None;
    // SAFETY: `data` points at w * h * 4 bytes alive for the call; out param valid.
    unsafe { device.CreateTexture2D(&desc, Some(&data), Some(&mut texture)) }
        .map_err(|e| EncodeError::Backend(e.to_string()))?;
    texture.ok_or_else(|| EncodeError::Backend("no texture".into()))
}
