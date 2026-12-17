//! A CPU encoder fed D3D11 textures, like x264: each frame is drawn
//! into NV12 on the GPU (the converter AMF uses) and read back through a staging
//! texture into system memory, rows packed, as Windows' software encoder's is.
//! `upload::Upload` is the other way round.
//!
//! FFI module: `unsafe` is allowed here only. Each block states its invariant.
#![expect(unsafe_code, reason = "FFI: each unsafe block states its invariant")]

use glint_core::clock::Timestamp;
use glint_core::media::{Packet, StreamInfo};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CPU_ACCESS_READ, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_STAGING, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
};

use crate::amf::nv12::Nv12;
use crate::{EncodeError, Encoder, Settings};

/// A CPU encoder fed GPU frames.
pub struct Download<E> {
    inner: E,
    context: ID3D11DeviceContext,
    nv12: Nv12,
    staging: ID3D11Texture2D,
}

// SAFETY: as the encoder it holds; the context, converter and staging texture
// belong to the same multithread-protected device and are used by the encoding
// thread only.
unsafe impl<E: Send> Send for Download<E> {}

fn fail(what: &str, e: &windows::core::Error) -> EncodeError {
    EncodeError::Backend(format!("{what}: {e}"))
}

impl<E: Encoder<Image = Vec<u8>>> Download<E> {
    /// `inner`, reading frames of its size and color from textures on `device`.
    pub fn new(device: &ID3D11Device, inner: E) -> Result<Self, EncodeError> {
        let settings = inner.settings();
        let nv12 = Nv12::new(device, (settings.width, settings.height), settings.color)
            .map_err(EncodeError::Backend)?;
        // SAFETY: the converter's own texture, described into a plain struct, then a
        // staging texture like it; out parameters are owned on return.
        let (context, staging) = unsafe {
            let context = device
                .GetImmediateContext()
                .map_err(|e| fail("context", &e))?;
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            nv12.texture().GetDesc(&mut desc);
            let staged = D3D11_TEXTURE2D_DESC {
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
                ..desc
            };
            let mut staging = None;
            device
                .CreateTexture2D(&staged, None, Some(&mut staging))
                .map_err(|e| fail("staging texture", &e))?;
            (
                context,
                staging.ok_or_else(|| EncodeError::Backend("no staging texture".into()))?,
            )
        };
        Ok(Self {
            inner,
            context,
            nv12,
            staging,
        })
    }

    /// `picture` as NV12 in system memory.
    fn read_back(&mut self, picture: &ID3D11Texture2D) -> Result<Vec<u8>, EncodeError> {
        let settings = self.inner.settings();
        let (w, h) = (settings.width as usize, settings.height as usize);
        let nv12 = self.nv12.convert(picture).map_err(EncodeError::Backend)?;
        let mut out = vec![0u8; w * h * 3 / 2];
        // SAFETY: the staging texture is the NV12 picture's size and mapped for
        // reading while copied: `h` luma rows then `h / 2` chroma rows, each
        // `RowPitch` apart, the chroma plane after `RowPitch * h` (D3D11's NV12
        // layout); `out` holds those rows packed, `w` bytes each.
        unsafe {
            self.context.CopyResource(&self.staging, nv12);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.context
                .Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .map_err(|e| fail("read back", &e))?;
            let pitch = mapped.RowPitch as usize;
            let src = mapped.pData as *const u8;
            for (row, dst) in out.chunks_exact_mut(w).enumerate() {
                std::ptr::copy_nonoverlapping(src.add(row * pitch), dst.as_mut_ptr(), w);
            }
            self.context.Unmap(&self.staging, 0);
        }
        Ok(out)
    }
}

impl<E: Encoder<Image = Vec<u8>>> Encoder for Download<E> {
    type Image = ID3D11Texture2D;

    fn stream(&self) -> StreamInfo {
        self.inner.stream()
    }

    fn backend(&self) -> String {
        self.inner.backend()
    }

    fn settings(&self) -> Settings {
        self.inner.settings()
    }

    fn encode(
        &mut self,
        image: &ID3D11Texture2D,
        time: Timestamp,
        keyframe: bool,
    ) -> Result<(), EncodeError> {
        let settings = self.inner.settings();
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: fills a plain struct.
        unsafe { image.GetDesc(&mut desc) };
        if desc.Width < settings.width || desc.Height < settings.height {
            return Err(EncodeError::Size {
                got: (desc.Width, desc.Height),
                want: (settings.width, settings.height),
            });
        }
        let picture = self.read_back(image)?;
        self.inner.encode(&picture, time, keyframe)
    }

    fn receive(&mut self) -> Result<Option<Packet>, EncodeError> {
        self.inner.receive()
    }

    fn flush(&mut self) -> Result<Vec<Packet>, EncodeError> {
        self.inner.flush()
    }
}
