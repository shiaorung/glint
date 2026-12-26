//! Pictures brought back from the graphics card for an encoder that runs on the
//! processor: x264, fed by [`Download`], and Windows' own software encoder. Each frame
//! is drawn into NV12 on the GPU (the converter AMF uses), copied into a staging
//! texture and read into system memory, rows packed, two frames later, so the thread
//! that records never waits for the GPU. `upload::Upload` is the other way round.
//!
//! FFI module: `unsafe` is allowed here only. Each block states its invariant.
#![expect(unsafe_code, reason = "FFI: each unsafe block states its invariant")]

use std::sync::Arc;

use glint_core::clock::Timestamp;
use glint_core::media::{Packet, StreamInfo};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CPU_ACCESS_READ, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_STAGING, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
};

use crate::amf::nv12::Nv12;
use crate::turns::{SLOTS, Turns};
use crate::{EncodeError, Encoder, Settings};

fn fail(what: &str, e: &windows::core::Error) -> EncodeError {
    EncodeError::Backend(format!("{what}: {e}"))
}

/// What is said of a picture: its time, and whether it starts a group.
type Said = (Timestamp, bool);

/// NV12 pictures on their way back from the graphics card.
pub(crate) struct ReadBack {
    context: ID3D11DeviceContext,
    slots: Vec<ID3D11Texture2D>,
    turns: Turns<Said>,
    /// Width and height, both even.
    size: (usize, usize),
}

impl ReadBack {
    /// For pictures like `nv12`, `size` in size, on `device`.
    pub(crate) fn new(
        device: &ID3D11Device,
        nv12: &ID3D11Texture2D,
        size: (u32, u32),
    ) -> Result<Self, EncodeError> {
        // SAFETY: `nv12` described into a plain struct, then staging textures like it;
        // out parameters are owned on return.
        unsafe {
            let context = device
                .GetImmediateContext()
                .map_err(|e| fail("context", &e))?;
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            nv12.GetDesc(&mut desc);
            let staged = D3D11_TEXTURE2D_DESC {
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
                ..desc
            };
            let slot = || {
                let mut staging = None;
                device
                    .CreateTexture2D(&staged, None, Some(&mut staging))
                    .map_err(|e| fail("staging texture", &e))?;
                staging.ok_or_else(|| EncodeError::Backend("no staging texture".into()))
            };
            Ok(Self {
                context,
                slots: (0..SLOTS).map(|_| slot()).collect::<Result<_, _>>()?,
                turns: Turns::default(),
                size: (size.0 as usize, size.1 as usize),
            })
        }
    }

    /// Starts `nv12` on its way back. Returns the slot to [`Self::read`] now and what
    /// was said of its picture, once there is one.
    pub(crate) fn turn(&mut self, nv12: &ID3D11Texture2D, said: Said) -> Option<(usize, Said)> {
        let (into, ready) = self.turns.turn(said);
        // SAFETY: two textures of one description on one device. Flushed, or the copy
        // would only start once something waits for it.
        unsafe {
            self.context.CopyResource(&self.slots[into], nv12);
            self.context.Flush();
        }
        ready
    }

    /// The next slot still to read, when no more pictures come.
    pub(crate) fn rest(&mut self) -> Option<(usize, Said)> {
        self.turns.rest()
    }

    /// Bytes in a picture.
    pub(crate) fn len(&self) -> usize {
        self.size.0 * self.size.1 * 3 / 2
    }

    /// Gives `row` each row of the picture in `slot`, top to bottom: `height` of luma,
    /// then `height / 2` of chroma, `width` bytes each.
    pub(crate) fn read(&self, slot: usize, mut row: impl FnMut(&[u8])) -> Result<(), EncodeError> {
        let (w, h) = self.size;
        let staging = &self.slots[slot];
        // SAFETY: the staging texture is the picture's size and mapped for reading while
        // its rows are: `h` luma rows then `h / 2` chroma rows, each `RowPitch` apart,
        // the chroma plane after `RowPitch * h` (D3D11's NV12 layout).
        unsafe {
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.context
                .Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .map_err(|e| fail("read back", &e))?;
            let pitch = mapped.RowPitch as usize;
            let src = mapped.pData as *const u8;
            for y in 0..h + h / 2 {
                row(std::slice::from_raw_parts(src.add(y * pitch), w));
            }
            self.context.Unmap(staging, 0);
        }
        Ok(())
    }
}

/// A CPU encoder fed GPU frames.
pub struct Download<E> {
    inner: E,
    nv12: Nv12,
    back: ReadBack,
}

// SAFETY: as the encoder it holds; the context, converter and staging textures
// belong to the same multithread-protected device and are used by the encoding
// thread only.
unsafe impl<E: Send> Send for Download<E> {}

impl<E: Encoder<Image = Arc<Vec<u8>>>> Download<E> {
    /// `inner`, reading frames of its size and color from textures on `device`.
    pub fn new(device: &ID3D11Device, inner: E) -> Result<Self, EncodeError> {
        let settings = inner.settings();
        let size = (settings.width, settings.height);
        let nv12 = Nv12::new(device, size, settings.color).map_err(EncodeError::Backend)?;
        let back = ReadBack::new(device, nv12.texture(), size)?;
        Ok(Self { inner, nv12, back })
    }

    /// Gives the encoder the picture in `slot`.
    fn feed(&mut self, (slot, (time, keyframe)): (usize, Said)) -> Result<(), EncodeError> {
        let mut picture = Vec::with_capacity(self.back.len());
        self.back.read(slot, |row| picture.extend_from_slice(row))?;
        self.inner.encode(&Arc::new(picture), time, keyframe)
    }
}

impl<E: Encoder<Image = Arc<Vec<u8>>>> Encoder for Download<E> {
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
        let nv12 = self.nv12.convert(image).map_err(EncodeError::Backend)?;
        match self.back.turn(nv12, (time, keyframe)) {
            Some(ready) => self.feed(ready),
            None => Ok(()),
        }
    }

    fn receive(&mut self) -> Result<Option<Packet>, EncodeError> {
        self.inner.receive()
    }

    fn flush(&mut self) -> Result<Vec<Packet>, EncodeError> {
        while let Some(ready) = self.back.rest() {
            self.feed(ready)?;
        }
        self.inner.flush()
    }
}
