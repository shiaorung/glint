//! A camera through Media Foundation: the source reader delivers 32-bit RGB
//! at the chosen size (Windows decodes MJPG or YUY2 itself), each frame with the
//! camera's own capture time, moved onto the service clock.
//!
//! Capture times: Media Foundation stamps camera frames on its system clock (the
//! performance counter, 100 ns units), so a frame's age is `MFGetSystemTime()` minus
//! its stamp when read. Should a driver stamp from zero instead, the first frame's
//! arrival anchors the rest; which one happened is in the log.
//!
//! FFI module: `unsafe` is allowed here only. Each block states its invariant.
#![expect(unsafe_code, reason = "FFI: each unsafe block states its invariant")]

use std::mem::MaybeUninit;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use glint_core::clock::{Clock, Timestamp};
use glint_core::media::Bgra;
use windows::Win32::Media::MediaFoundation::{
    IMF2DBuffer, IMFActivate, IMFAttributes, IMFMediaSource, IMFSourceReader,
    MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME, MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
    MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE,
    MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE, MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING,
    MF_SOURCE_READER_FIRST_VIDEO_STREAM, MF_SOURCE_READERF_ENDOFSTREAM, MF_SOURCE_READERF_ERROR,
    MF_VERSION, MFCreateAttributes, MFCreateMediaType, MFCreateSourceReaderFromMediaSource,
    MFEnumDeviceSources, MFGetSystemTime, MFMediaType_Video, MFSTARTUP_FULL, MFStartup,
    MFVideoFormat_RGB32,
};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree};

use crate::{CaptureError, CaptureSource, Frame, Reading, read};

fn fail(what: &str, e: &windows::core::Error) -> CaptureError {
    CaptureError::Failed(format!("{what}: {e}"))
}

fn startup() -> Result<(), CaptureError> {
    static STARTED: OnceLock<Result<(), String>> = OnceLock::new();
    // SAFETY: joins this thread to the MTA; already joined is fine. Every thread
    // that touches Media Foundation needs it.
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    STARTED
        .get_or_init(|| {
            glint_core::paths::media_foundation()?;
            // SAFETY: starts Media Foundation for the process's life. It is there: a
            // packaged Glint loads it at this call.
            unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL).map_err(|e| e.to_string()) }
        })
        .clone()
        .map_err(|e| CaptureError::Failed(format!("Media Foundation: {e}")))
}

/// Every camera's friendly name, in Windows' order.
pub fn cameras() -> Vec<String> {
    devices()
        .map(|list| list.into_iter().map(|(name, _)| name).collect())
        .unwrap_or_default()
}

fn devices() -> Result<Vec<(String, IMFActivate)>, CaptureError> {
    startup()?;
    // SAFETY: the activation array is copied into owned interfaces and freed with
    // CoTaskMemFree; each name string is freed the same way.
    unsafe {
        let mut attributes: Option<IMFAttributes> = None;
        MFCreateAttributes(&mut attributes, 1).map_err(|e| fail("attributes", &e))?;
        let attributes = attributes.ok_or_else(|| CaptureError::Failed("no attributes".into()))?;
        attributes
            .SetGUID(
                &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
                &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
            )
            .map_err(|e| fail("attributes", &e))?;
        let mut list: *mut Option<IMFActivate> = std::ptr::null_mut();
        let mut count = 0u32;
        MFEnumDeviceSources(&attributes, &mut list, &mut count).map_err(|e| fail("cameras", &e))?;
        let mut out = Vec::new();
        for i in 0..count as usize {
            if let Some(activate) = (*list.add(i)).take() {
                let mut text = windows::core::PWSTR::null();
                let mut len = 0u32;
                let name = if activate
                    .GetAllocatedString(&MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME, &mut text, &mut len)
                    .is_ok()
                {
                    let name = text.to_string().unwrap_or_default();
                    CoTaskMemFree(Some(text.0.cast()));
                    name
                } else {
                    String::new()
                };
                out.push((name, activate));
            }
        }
        CoTaskMemFree(Some(list.cast()));
        Ok(out)
    }
}

/// The `w` by `h` picture whose rows `row` gives, packed and opaque: RGB32 leaves each
/// pixel's fourth byte undefined. Written once, where it stays: a 1080p camera sends
/// 500 MB a second.
fn opaque<'a>(w: usize, h: usize, row: impl Fn(usize) -> &'a [u8]) -> Arc<[u8]> {
    let mut data = Arc::<[u8]>::new_uninit_slice(w * h * 4);
    let out = Arc::get_mut(&mut data).expect("nobody else has it yet");
    for (y, line) in out.chunks_exact_mut((w * 4).max(1)).enumerate() {
        let from = &row(y)[..w * 4];
        for (px, [b, g, r, _]) in line
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(from.as_chunks::<4>().0)
        {
            *px = [*b, *g, *r, 255].map(MaybeUninit::new);
        }
    }
    // SAFETY: `h` lines of `w` pixels are all there is, and each was written from a
    // row at least that long.
    unsafe { data.assume_init() }
}

/// How capture times are moved onto the service clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stamps {
    /// Not decided until the first frame.
    Unknown,
    /// On Media Foundation's system clock: age is measured directly.
    System,
    /// From an arbitrary zero: the first frame's arrival anchors the rest.
    Relative(Timestamp, i64),
}

/// An open camera.
pub struct Camera {
    reader: IMFSourceReader,
    _source: IMFMediaSource,
    name: String,
    width: u32,
    height: u32,
    fps: u32,
    clock: Arc<dyn Clock>,
    stamps: Stamps,
}

// SAFETY: the reader is created and used on the recording thread only, in the MTA.
unsafe impl Send for Camera {}

impl Drop for Camera {
    fn drop(&mut self) {
        // SAFETY: shuts the source down once; the reader goes with it.
        unsafe {
            let _ = self._source.Shutdown();
        }
    }
}

impl Camera {
    /// Opens the camera `device` means ([`glint_core::config::pick_camera`]: so named,
    /// else the first whose name holds it, the first when empty) at the size and
    /// rate closest to `width` by `height` at `fps`.
    pub fn open(
        device: &str,
        width: u32,
        height: u32,
        fps: u32,
        clock: Arc<dyn Clock>,
    ) -> Result<Self, CaptureError> {
        let mut found = devices()?;
        let names: Vec<String> = found.iter().map(|(name, _)| name.clone()).collect();
        let index = glint_core::config::pick_camera(device, &names)
            .ok_or_else(|| CaptureError::Failed("no camera found".into()))?;
        let (name, activate) = found.swap_remove(index);
        let stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
        // SAFETY: standard source-reader setup; every media type is a fresh COM
        // object, packed 64-bit attributes are read as Media Foundation documents.
        unsafe {
            let source: IMFMediaSource = activate
                .ActivateObject()
                .map_err(|e| fail("open camera", &e))?;
            let mut attributes: Option<IMFAttributes> = None;
            MFCreateAttributes(&mut attributes, 1).map_err(|e| fail("attributes", &e))?;
            let attributes =
                attributes.ok_or_else(|| CaptureError::Failed("no attributes".into()))?;
            attributes
                .SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)
                .map_err(|e| fail("attributes", &e))?;
            let reader = MFCreateSourceReaderFromMediaSource(&source, &attributes)
                .map_err(|e| fail("camera reader", &e))?;

            // The native mode closest to the wanted size, then rate.
            let mut best: Option<(u64, windows::Win32::Media::MediaFoundation::IMFMediaType)> =
                None;
            let mut index = 0;
            while let Ok(native) = reader.GetNativeMediaType(stream, index) {
                index += 1;
                let size = native.GetUINT64(&MF_MT_FRAME_SIZE).unwrap_or(0);
                let rate = native.GetUINT64(&MF_MT_FRAME_RATE).unwrap_or(0);
                let (w, h) = ((size >> 32) as u32, size as u32);
                let mode_fps = ((rate >> 32) as u32) / (rate as u32).max(1);
                let cost = u64::from(w.abs_diff(width)) * 1000
                    + u64::from(h.abs_diff(height)) * 1000
                    + u64::from(mode_fps.abs_diff(fps));
                if best.as_ref().is_none_or(|(c, _)| cost < *c) {
                    best = Some((cost, native));
                }
            }
            let (_, native) =
                best.ok_or_else(|| CaptureError::Failed("the camera offers no video mode".into()))?;
            reader
                .SetCurrentMediaType(stream, None, &native)
                .map_err(|e| fail("camera mode", &e))?;
            let size = native.GetUINT64(&MF_MT_FRAME_SIZE).unwrap_or(0);
            let rate = native.GetUINT64(&MF_MT_FRAME_RATE).unwrap_or(0);
            let (w, h) = ((size >> 32) as u32, size as u32);
            let mode_fps = (((rate >> 32) as u32) / (rate as u32).max(1)).max(1);
            let rgb = MFCreateMediaType().map_err(|e| fail("media type", &e))?;
            rgb.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
                .and_then(|()| rgb.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32))
                .and_then(|()| rgb.SetUINT64(&MF_MT_FRAME_SIZE, size))
                .map_err(|e| fail("media type", &e))?;
            reader
                .SetCurrentMediaType(stream, None, &rgb)
                .map_err(|e| fail("camera to RGB", &e))?;
            tracing::info!(camera = %name, w, h, fps = mode_fps, "camera open");
            Ok(Self {
                reader,
                _source: source,
                name,
                width: w,
                height: h,
                fps: mode_fps,
                clock,
                stamps: Stamps::Unknown,
            })
        }
    }

    /// The mode opened: width, height, frames per second.
    pub fn mode(&self) -> (u32, u32, u32) {
        (self.width, self.height, self.fps)
    }

    /// A frame's capture time on the service clock, from its Media Foundation stamp.
    fn time_of(&mut self, stamp_100ns: i64) -> Timestamp {
        let now = self.clock.now();
        // SAFETY: a plain clock query.
        let system = unsafe { MFGetSystemTime() };
        if self.stamps == Stamps::Unknown {
            let age = system - stamp_100ns;
            self.stamps = if (0..10_000_000).contains(&age) {
                tracing::info!(age_ms = age / 10_000, "camera stamps on the system clock");
                Stamps::System
            } else {
                tracing::info!(
                    stamp = stamp_100ns,
                    "camera stamps from zero; anchored at arrival"
                );
                Stamps::Relative(now, stamp_100ns)
            };
        }
        match self.stamps {
            Stamps::Relative(anchor, first) => {
                anchor
                    + Duration::from_nanos(
                        u64::try_from((stamp_100ns - first).max(0)).unwrap_or(0) * 100,
                    )
            }
            Stamps::Unknown | Stamps::System => {
                let age = u64::try_from((system - stamp_100ns).max(0)).unwrap_or(0) * 100;
                Timestamp::from_nanos(now.as_nanos().saturating_sub(age))
            }
        }
    }
}

impl CaptureSource for Camera {
    type Image = Bgra;

    fn describe(&self) -> String {
        self.name.clone()
    }

    /// Waits for the camera's next frame (at most one frame time).
    fn latest(&mut self) -> Result<Option<Frame<Bgra>>, CaptureError> {
        let stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
        let (mut flags, mut stamp) = (0u32, 0i64);
        let mut sample = None;
        // SAFETY: a synchronous read into locals; the buffer is read while locked,
        // row by row within its pitch.
        unsafe {
            self.reader
                .ReadSample(
                    stream,
                    0,
                    None,
                    Some(&mut flags),
                    Some(&mut stamp),
                    Some(&mut sample),
                )
                .map_err(|e| fail("camera read", &e))?;
            if flags & (MF_SOURCE_READERF_ERROR.0 as u32 | MF_SOURCE_READERF_ENDOFSTREAM.0 as u32)
                != 0
            {
                return Err(CaptureError::Closed);
            }
            let Some(sample) = sample else {
                return Ok(None);
            };
            let buffer = sample
                .GetBufferByIndex(0)
                .map_err(|e| fail("camera buffer", &e))?;
            let two_d: IMF2DBuffer =
                windows::core::Interface::cast(&buffer).map_err(|e| fail("camera buffer", &e))?;
            let mut scanline = std::ptr::null_mut();
            let mut pitch = 0i32;
            two_d
                .Lock2D(&mut scanline, &mut pitch)
                .map_err(|e| fail("camera lock", &e))?;
            let (w, h) = (self.width as usize, self.height as usize);
            let data = opaque(w, h, |y| {
                std::slice::from_raw_parts(scanline.offset(y as isize * pitch as isize), w * 4)
            });
            let _ = two_d.Unlock2D();
            let time = self.time_of(stamp);
            Ok(Some(Frame {
                image: Bgra {
                    width: self.width,
                    height: self.height,
                    data,
                },
                time,
                width: self.width,
                height: self.height,
            }))
        }
    }

    fn thumbnail(&mut self, image: &Bgra, _least: (u32, u32)) -> Option<Reading> {
        Some(read(image.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::opaque;

    #[test]
    fn a_camera_s_rows_become_one_opaque_picture() {
        // Two pixels a row, four bytes of padding after each; stored bottom-up, as some
        // drivers do.
        let stored: Vec<u8> = (0..36).collect();
        let picture = opaque(2, 3, |y| &stored[(2 - y) * 12..]);
        let line = |at: u8| [at, at + 1, at + 2, 255, at + 4, at + 5, at + 6, 255];
        assert_eq!(*picture, [line(24), line(12), line(0)].concat());
        assert!(opaque(0, 0, |_| &[]).is_empty());
    }
}
