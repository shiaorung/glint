//! A video file as a Studio source: decoded on the pipeline's
//! device by Media Foundation (the clip player's decoder), each frame copied into a
//! texture of its own for the compositor, played in real time from its start and
//! round again at its end. The scene opens it while it shows and closes it while
//! hidden, so it starts over each time it is shown. Its sound is not mixed.
//!
//! FFI module: `unsafe` is allowed here only. Each block states its invariant.
#![expect(unsafe_code, reason = "FFI: each unsafe block states its invariant")]

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use glint_capture::{CaptureError, CaptureSource, Frame, Reading};
use glint_core::clock::{Clock, Timestamp};
use glint_encode::mf_video::Decoder;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_SHADER_RESOURCE, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, ID3D11Device,
    ID3D11DeviceContext, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;

/// A video file playing on the pipeline's device.
pub struct VideoFile {
    path: String,
    decoder: Decoder,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    clock: Arc<dyn Clock>,
    start: Timestamp,
    /// Which time round the file it is playing.
    round: u128,
    /// The texture each frame is copied into, and its size.
    picture: Option<(ID3D11Texture2D, (u32, u32))>,
}

// SAFETY: D3D11 objects are free-threaded (the pipeline's device is created
// multithread-protected); the capture is used by one thread at a time: the one that
// opens it, then the pipeline's, then the one that closes it.
unsafe impl Send for VideoFile {}

impl VideoFile {
    /// Starts playing `path` on `device` from its start.
    pub fn open(
        device: &ID3D11Device,
        path: &str,
        clock: Arc<dyn Clock>,
    ) -> Result<Self, CaptureError> {
        let decoder = Decoder::open(Path::new(path), device).map_err(CaptureError::Failed)?;
        // SAFETY: the device's own immediate context, returned with a reference.
        let context = unsafe { device.GetImmediateContext() }
            .map_err(|e| CaptureError::Failed(e.to_string()))?;
        let start = clock.now();
        Ok(Self {
            path: path.to_owned(),
            decoder,
            device: device.clone(),
            context,
            clock,
            start,
            round: 0,
            picture: None,
        })
    }

    /// Copies subresource `index` of `texture` into the picture, made again when the
    /// size changes. Returns the picture and its size.
    fn copy(
        &mut self,
        texture: &ID3D11Texture2D,
        index: u32,
    ) -> Result<(ID3D11Texture2D, (u32, u32)), CaptureError> {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: fills a plain struct.
        unsafe { texture.GetDesc(&mut desc) };
        let size = (desc.Width, desc.Height);
        if self.picture.as_ref().is_none_or(|(_, at)| *at != size) {
            let own = D3D11_TEXTURE2D_DESC {
                Width: size.0,
                Height: size.1,
                MipLevels: 1,
                ArraySize: 1,
                Format: desc.Format,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let mut made = None;
            // SAFETY: the description above; out parameter valid.
            unsafe { self.device.CreateTexture2D(&own, None, Some(&mut made)) }
                .map_err(|e| CaptureError::Failed(e.to_string()))?;
            let made = made.ok_or_else(|| CaptureError::Failed("no texture".into()))?;
            self.picture = Some((made, size));
        }
        let (picture, _) = self.picture.as_ref().expect("made above");
        // SAFETY: both textures are on this device, the same size and format; the
        // decoder's sample is held by the caller until the copy is queued.
        unsafe {
            self.context
                .CopySubresourceRegion(picture, 0, 0, 0, 0, texture, index, None);
        }
        Ok((picture.clone(), size))
    }
}

impl CaptureSource for VideoFile {
    type Image = ID3D11Texture2D;

    fn describe(&self) -> String {
        format!("video {}", self.path)
    }

    fn latest(&mut self) -> Result<Option<Frame<ID3D11Texture2D>>, CaptureError> {
        let now = self.clock.now();
        let mut played = now.saturating_since(self.start);
        // Round again at the end: from the start, decoded afresh.
        if let Some(length) = self.decoder.duration().filter(|d| !d.is_zero()) {
            let round = played.as_nanos() / length.as_nanos();
            if round != self.round {
                self.round = round;
                self.decoder.seek(Duration::ZERO);
            }
            played = Duration::from_nanos(
                u64::try_from(played.as_nanos() % length.as_nanos()).unwrap_or(0),
            );
        }
        let Some(frame) = self.decoder.take(played) else {
            return Ok(None);
        };
        let (image, (width, height)) = self.copy(&frame.texture, frame.index)?;
        Ok(Some(Frame {
            image,
            time: now,
            width,
            height,
        }))
    }

    fn thumbnail(&mut self, image: &ID3D11Texture2D, least: (u32, u32)) -> Option<Reading> {
        glint_capture::d3d::thumbnail(&self.device, &self.context, image, least)
    }
}
