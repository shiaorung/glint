//! Hardware video decode: a Media Foundation source reader bound
//! to a D3D11 device manager, on a thread of its own. Frames stay on the GPU; the
//! thread keeps a few decoded ahead of what is shown and starts over at every seek
//! (from the keyframe before, decoding forward to the frame asked for). Shared by
//! the clip player and the service's video file source.
//!
//! FFI module: `unsafe` is allowed here only. Each block states its invariant.
#![expect(unsafe_code, reason = "FFI: each unsafe block states its invariant")]

use std::collections::VecDeque;
use std::path::Path;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11Texture2D};
use windows::Win32::Media::MediaFoundation::{
    IMFAttributes, IMFDXGIBuffer, IMFDXGIDeviceManager, IMFSample, IMFSourceReader, MF_PD_DURATION,
    MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, MF_SOURCE_READER_ALL_STREAMS,
    MF_SOURCE_READER_D3D_MANAGER, MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING,
    MF_SOURCE_READER_FIRST_VIDEO_STREAM, MF_SOURCE_READER_MEDIASOURCE,
    MF_SOURCE_READERF_ENDOFSTREAM, MFCreateAttributes, MFCreateDXGIDeviceManager,
    MFCreateSourceReaderFromURL,
};
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use windows::core::{GUID, HSTRING, Interface};

use crate::mf_decode::bgra_at_display_size;

/// Frames decoded ahead of the one shown.
const AHEAD: usize = 4;
/// How long the thread waits for news when it has decoded enough.
const IDLE: Duration = Duration::from_millis(20);

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;

/// A decoded frame, on the GPU. Holding it keeps its surface out of the decoder's
/// pool; dropping it gives it back.
pub struct Frame {
    /// Media time.
    pub time: Duration,
    /// The picture.
    pub texture: ID3D11Texture2D,
    /// Its subresource in `texture`.
    pub index: u32,
    _sample: IMFSample,
}

// SAFETY: D3D11 objects are free-threaded (the device is multithread-protected) and
// Media Foundation samples are agile; a frame moves from the decoder to the renderer.
unsafe impl Send for Frame {}

struct Queue {
    frames: VecDeque<Frame>,
    /// The seek the frames belong to.
    generation: u64,
}

enum Order {
    /// Go to this media time; frames after belong to this generation.
    Seek(Duration, u64),
    /// This is shown now: decode up to [`AHEAD`] frames past it.
    Showing(Duration),
}

/// The decoder thread.
pub struct Decoder {
    tx: Option<Sender<Order>>,
    queue: Arc<Mutex<Queue>>,
    thread: Option<JoinHandle<()>>,
    generation: u64,
    duration: Option<Duration>,
}

struct SendDevice(ID3D11Device);
// SAFETY: the device is free-threaded and multithread-protected.
unsafe impl Send for SendDevice {}

impl Decoder {
    /// Starts decoding `path` on `device`, from the start.
    pub fn open(path: &Path, device: &ID3D11Device) -> Result<Self, String> {
        let (tx, rx) = mpsc::channel();
        let queue = Arc::new(Mutex::new(Queue {
            frames: VecDeque::new(),
            generation: 0,
        }));
        let (ready_tx, ready_rx) = mpsc::channel::<Result<Option<Duration>, String>>();
        let shared = Arc::clone(&queue);
        let device = SendDevice(device.clone());
        let path = path.to_path_buf();
        let thread = std::thread::Builder::new()
            .name("glint-video".into())
            .spawn(move || {
                // SAFETY: this thread's own apartment, left when the thread ends.
                let init = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
                let device = device;
                // Started here too: the clip player starts it, but a video source
                // in the service may be the first to decode.
                let opened = crate::mf::started()
                    .map_err(|e| e.to_string())
                    .and_then(|()| reader(&path, &device.0).map_err(|e| e.to_string()));
                match opened {
                    Ok(reader) => {
                        let _ = ready_tx.send(Ok(duration(&reader)));
                        run(&reader, &shared, &rx);
                    }
                    Err(error) => {
                        let _ = ready_tx.send(Err(error));
                    }
                }
                if init.is_ok() {
                    // SAFETY: balances the CoInitializeEx above on this thread.
                    unsafe { CoUninitialize() };
                }
            })
            .map_err(|e| e.to_string())?;
        let duration = ready_rx
            .recv()
            .map_err(|_| "the video thread ended".to_owned())??;
        let mut decoder = Self {
            tx: Some(tx),
            queue,
            thread: Some(thread),
            generation: 0,
            duration,
        };
        decoder.seek(Duration::ZERO);
        Ok(decoder)
    }

    /// How long the video plays, where the file says.
    pub fn duration(&self) -> Option<Duration> {
        self.duration
    }

    /// Starts over at `to`: what was decoded is dropped.
    pub fn seek(&mut self, to: Duration) {
        self.generation += 1;
        if let Ok(mut q) = self.queue.lock() {
            q.frames.clear();
            q.generation = self.generation;
        }
        if let Some(tx) = &self.tx {
            let _ = tx.send(Order::Seek(to, self.generation));
        }
    }

    /// The newest decoded frame at or before `position`, if a new one is there.
    pub fn take(&self, position: Duration) -> Option<Frame> {
        if let Some(tx) = &self.tx {
            let _ = tx.send(Order::Showing(position));
        }
        let mut q = self.queue.lock().ok()?;
        let mut newest = None;
        // A frame is due once the position reaches it (a millisecond of slack for
        // frame times rounded to the stream's timescale).
        let due = position + Duration::from_millis(1);
        while q.frames.front().is_some_and(|f| f.time <= due) {
            newest = q.frames.pop_front();
        }
        newest
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        self.tx.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// How long the file plays, if it says.
fn duration(reader: &IMFSourceReader) -> Option<Duration> {
    // SAFETY: a presentation attribute of the media source, read into a PROPVARIANT
    // that is dropped (cleared) here.
    let value = unsafe {
        reader.GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION)
    }
    .ok()?;
    let units = u64::try_from(&value).ok()?;
    (units > 0).then(|| Duration::from_nanos(units.saturating_mul(100)))
}

fn reader(path: &Path, device: &ID3D11Device) -> windows::core::Result<IMFSourceReader> {
    let mut token = 0u32;
    let mut manager: Option<IMFDXGIDeviceManager> = None;
    // SAFETY: out parameters receive the reset token and the manager.
    unsafe { MFCreateDXGIDeviceManager(&mut token, &mut manager) }?;
    let manager = manager.ok_or_else(windows::core::Error::empty)?;
    // SAFETY: binds our device to the manager with its own token.
    unsafe { manager.ResetDevice(device, token) }?;
    let mut attributes: Option<IMFAttributes> = None;
    // SAFETY: out parameter receives the attribute store.
    unsafe { MFCreateAttributes(&mut attributes, 3) }?;
    let attributes = attributes.ok_or_else(windows::core::Error::empty)?;
    // SAFETY: documented source-reader attributes with valid values.
    unsafe {
        attributes.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, &manager)?;
        attributes.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
        attributes.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
    }
    let url = HSTRING::from(path.as_os_str());
    // SAFETY: a valid path; the attributes live for the call.
    let reader = unsafe { MFCreateSourceReaderFromURL(&url, &attributes) }?;
    // SAFETY: plain stream selection.
    unsafe {
        reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
        reader.SetStreamSelection(VIDEO, true)?;
    }
    // Pictures at the size shown: a picture coded larger (a crop export, 1080p
    // H.264) would otherwise come with black bars.
    bgra_at_display_size(&reader, VIDEO)?;
    Ok(reader)
}

/// One decoded sample: `None` at the end of the stream.
fn read(reader: &IMFSourceReader) -> windows::core::Result<Option<Frame>> {
    loop {
        let mut flags = 0u32;
        let mut time = 0i64;
        let mut sample: Option<IMFSample> = None;
        // SAFETY: every out pointer is valid for the call.
        unsafe {
            reader.ReadSample(
                VIDEO,
                0,
                None,
                Some(&mut flags),
                Some(&mut time),
                Some(&mut sample),
            )?;
        }
        if flags & (MF_SOURCE_READERF_ENDOFSTREAM.0 as u32) != 0 {
            return Ok(None);
        }
        let Some(sample) = sample else {
            continue; // a stream tick or a format change
        };
        // SAFETY: a video sample has a buffer; its texture comes back with one
        // reference, which `from_raw` takes over.
        let texture = unsafe {
            let buffer = sample.GetBufferByIndex(0)?;
            let dxgi: IMFDXGIBuffer = buffer.cast()?;
            let mut raw = std::ptr::null_mut();
            dxgi.GetResource(&ID3D11Texture2D::IID, &mut raw)?;
            let index = dxgi.GetSubresourceIndex()?;
            (ID3D11Texture2D::from_raw(raw), index)
        };
        return Ok(Some(Frame {
            time: Duration::from_nanos(u64::try_from(time).unwrap_or(0) * 100),
            texture: texture.0,
            index: texture.1,
            _sample: sample,
        }));
    }
}

fn run(reader: &IMFSourceReader, queue: &Mutex<Queue>, rx: &Receiver<Order>) {
    let mut generation = 0;
    let mut showing = Duration::ZERO;
    // After a seek: frames before this are dropped, but the newest of them is kept
    // until one at or after it comes (the frame on screen at that time).
    let mut seeking: Option<(Duration, Option<Frame>)> = None;
    let mut ended = false;
    loop {
        // Orders first; the newest seek wins.
        let enough = queue.lock().map_or(true, |q| q.frames.len() >= AHEAD) || ended;
        let first = if enough && seeking.is_none() {
            match rx.recv_timeout(IDLE) {
                Ok(order) => Some(order),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        } else {
            match rx.try_recv() {
                Ok(order) => Some(order),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => return,
            }
        };
        let mut seek = None;
        for order in first
            .into_iter()
            .chain(std::iter::from_fn(|| rx.try_recv().ok()))
        {
            match order {
                Order::Seek(to, g) => seek = Some((to, g)),
                Order::Showing(at) => showing = at,
            }
        }
        if let Some((to, g)) = seek {
            generation = g;
            ended = false;
            let position = PROPVARIANT::from(i64::try_from(to.as_nanos() / 100).unwrap_or(0));
            // SAFETY: GUID_NULL means 100 ns units; a VT_I8 position.
            if let Err(error) = unsafe { reader.SetCurrentPosition(&GUID::zeroed(), &position) } {
                tracing::warn!(%error, "video seek");
            }
            seeking = Some((to, None));
            showing = to;
        }
        let behind = queue
            .lock()
            .map_or(0, |q| q.frames.iter().filter(|f| f.time > showing).count());
        if ended || (seeking.is_none() && behind >= AHEAD) {
            continue;
        }
        let frame = match read(reader) {
            Ok(Some(frame)) => frame,
            Ok(None) => {
                ended = true;
                if let Some((_, Some(last))) = seeking.take() {
                    push(queue, generation, last);
                }
                continue;
            }
            Err(error) => {
                tracing::warn!(%error, "video decode");
                ended = true;
                continue;
            }
        };
        match seeking.take() {
            // Before the target: the newest so far replaces the one held.
            Some((to, _)) if frame.time < to => seeking = Some((to, Some(frame))),
            Some((to, held)) => {
                // The first frame at or past the target: the one before it covers
                // the target itself, unless this one lands on it.
                if frame.time > to
                    && let Some(held) = held
                {
                    push(queue, generation, held);
                }
                push(queue, generation, frame);
            }
            None => push(queue, generation, frame),
        }
    }
}

fn push(queue: &Mutex<Queue>, generation: u64, frame: Frame) {
    if let Ok(mut q) = queue.lock()
        && q.generation == generation
    {
        q.frames.push_back(frame);
    }
}
