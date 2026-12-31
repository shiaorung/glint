//! A video capture device as a Studio source: a camera or capture
//! card, read on a thread of its own so its slow start never holds the pipeline, its
//! newest frame uploaded into a texture of its own on the pipeline's device. The
//! scene opens it while it shows and closes it while hidden. Its sound is not mixed.
//!
//! FFI module: `unsafe` is allowed here only. Each block states its invariant.
#![expect(unsafe_code, reason = "FFI: each unsafe block states its invariant")]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use glint_capture::camera::Camera;
use glint_capture::{CaptureError, CaptureSource, Frame, Reading};
use glint_core::clock::Clock;
use glint_core::media::Bgra;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_SHADER_RESOURCE, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, ID3D11Device,
    ID3D11DeviceContext, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};

/// The mode asked of a device, as width, height and frames per second: it gives the
/// closest it has. Capture cards and most cameras offer 1080p.
const WANTED: (u32, u32, u32) = (1920, 1080, 60);

/// How long the reader rests when the device had nothing new.
const REST: Duration = Duration::from_millis(5);

/// How long closing waits for the reader to let the device go, so it can be opened
/// again at once. A read in flight ends within a frame; a card without a signal may
/// never answer, and the pipeline does not wait on it.
const LET_GO: Duration = Duration::from_millis(100);

/// What the reader hands over: how many frames came, the newest, or why it stopped.
#[derive(Default)]
struct Slot {
    count: u64,
    frame: Option<Frame<Bgra>>,
    stopped: Option<CaptureError>,
}

/// A video capture device playing on the pipeline's device.
pub struct Device {
    name: String,
    slot: Arc<Mutex<Slot>>,
    stop: Arc<AtomicBool>,
    /// Closes when the reader ends.
    done: Receiver<()>,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    /// The count of the last frame taken.
    seen: u64,
    /// The texture each frame is uploaded into, and its size.
    picture: Option<(ID3D11Texture2D, (u32, u32))>,
}

// SAFETY: D3D11 objects are free-threaded (the pipeline's device is created
// multithread-protected); the capture is made and used on the pipeline thread.
unsafe impl Send for Device {}

impl Device {
    /// Starts reading the device named `name` ([`glint_core::config::pick_camera`]).
    /// Returns at once: a device that cannot be opened fails its first frames.
    pub fn open(
        device: &ID3D11Device,
        name: &str,
        clock: Arc<dyn Clock>,
    ) -> Result<Self, CaptureError> {
        // SAFETY: the device's own immediate context, returned with a reference.
        let context = unsafe { device.GetImmediateContext() }
            .map_err(|e| CaptureError::Failed(e.to_string()))?;
        let slot = Arc::new(Mutex::new(Slot::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let (ended, done) = channel();
        let (to, flag, wanted) = (Arc::clone(&slot), Arc::clone(&stop), name.to_owned());
        std::thread::Builder::new()
            .name("glint-device".into())
            .spawn(move || read(&wanted, clock, &to, &flag, ended))
            .map_err(|e| CaptureError::Failed(e.to_string()))?;
        Ok(Self {
            name: name.to_owned(),
            slot,
            stop,
            done,
            device: device.clone(),
            context,
            seen: 0,
            picture: None,
        })
    }

    /// Uploads `image` into the picture, made again when the size changes.
    fn upload(&mut self, image: &Bgra) -> Result<ID3D11Texture2D, CaptureError> {
        let size = (image.width, image.height);
        let rows = (image.width as usize) * 4;
        if image.data.len() < rows * image.height as usize {
            return Err(CaptureError::Failed("a short frame".into()));
        }
        if self.picture.as_ref().is_none_or(|(_, at)| *at != size) {
            let desc = D3D11_TEXTURE2D_DESC {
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
                BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            let mut made = None;
            // SAFETY: the description above; out parameter valid.
            unsafe { self.device.CreateTexture2D(&desc, None, Some(&mut made)) }
                .map_err(|e| CaptureError::Failed(e.to_string()))?;
            let made = made.ok_or_else(|| CaptureError::Failed("no texture".into()))?;
            self.picture = Some((made, size));
        }
        let (picture, _) = self.picture.as_ref().expect("made above");
        // SAFETY: the picture is `size` BGRA; the data holds `height` rows of `rows`
        // bytes, checked above, and lives until the call returns (it copies).
        unsafe {
            self.context.UpdateSubresource(
                picture,
                0,
                None,
                image.data.as_ptr().cast(),
                u32::try_from(rows).unwrap_or(u32::MAX),
                0,
            );
        }
        Ok(picture.clone())
    }
}

/// The reader: opens the device and hands over each frame until told to stop or
/// the device fails. `ended` drops with it.
fn read(
    name: &str,
    clock: Arc<dyn Clock>,
    slot: &Mutex<Slot>,
    stop: &AtomicBool,
    ended: Sender<()>,
) {
    let _ended = ended;
    let (width, height, fps) = WANTED;
    let stopped = match Camera::open(name, width, height, fps, clock) {
        Ok(mut camera) => loop {
            if stop.load(Ordering::SeqCst) {
                return;
            }
            match camera.latest() {
                Ok(Some(frame)) => {
                    if let Ok(mut slot) = slot.lock() {
                        slot.count += 1;
                        slot.frame = Some(frame);
                    }
                }
                Ok(None) => std::thread::sleep(REST),
                Err(error) => break error,
            }
        },
        Err(error) => error,
    };
    // The compositor tells of it, once: it is tried again every few seconds.
    tracing::debug!(device = name, %stopped, "video capture device stopped");
    if let Ok(mut slot) = slot.lock() {
        slot.stopped = Some(stopped);
    }
}

impl CaptureSource for Device {
    type Image = ID3D11Texture2D;

    fn describe(&self) -> String {
        format!("device {}", self.name)
    }

    fn latest(&mut self) -> Result<Option<Frame<ID3D11Texture2D>>, CaptureError> {
        let frame = {
            let mut slot = self.slot.lock().map_err(|_| CaptureError::Closed)?;
            if let Some(error) = slot.stopped.take() {
                return Err(error);
            }
            if slot.count == self.seen {
                return Ok(None);
            }
            self.seen = slot.count;
            slot.frame.take()
        };
        let Some(frame) = frame else {
            return Ok(None);
        };
        let image = self.upload(&frame.image)?;
        Ok(Some(Frame {
            image,
            time: frame.time,
            width: frame.width,
            height: frame.height,
        }))
    }

    fn thumbnail(&mut self, image: &ID3D11Texture2D, least: (u32, u32)) -> Option<Reading> {
        glint_capture::d3d::thumbnail(&self.device, &self.context, image, least)
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = self.done.recv_timeout(LET_GO);
    }
}
