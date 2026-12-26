//! Video decode to the GPU. [`VideoReader`] reads a file's pictures in order,
//! through Windows' decoders (a Media Foundation source reader bound to a D3D11
//! device manager), or through FFmpeg's where Windows has none for the file: HEVC
//! on a PC without the Store's extension, say. [`Decoder`] runs one on a thread of
//! its own, keeps a few pictures decoded ahead of what is shown and starts over at
//! every seek (from the keyframe before, decoding forward to the frame asked for).
//! One seek is under way at a time: a newer one waits for its picture, so a seek
//! asked for every frame (a dragged playhead) still shows pictures as it goes. Where
//! decoding is slower than playing, it goes on from the newest keyframe passed.
//! The reader is shared by the clip player, the service's video file source and
//! export.
//!
//! FFI module: `unsafe` is allowed here only. Each block states its invariant.
#![expect(unsafe_code, reason = "FFI: each unsafe block states its invariant")]

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use windows::Win32::Graphics::Direct3D11::{D3D11_TEXTURE2D_DESC, ID3D11Device, ID3D11Texture2D};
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

use crate::ff;
use crate::ff_plan::{Engine, first_that_reads, order};
use crate::mf_decode::{bgra_at_display_size, bgra_scaled};

/// Frames decoded ahead of the one shown.
const AHEAD: usize = 4;
/// How long the thread waits for news when it has decoded enough.
const IDLE: Duration = Duration::from_millis(20);
/// Pictures this far behind what is shown are left out up to the next keyframe:
/// decoding them all would leave the picture further and further behind the sound.
const LATE: Duration = Duration::from_millis(500);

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
    _sample: Option<IMFSample>,
}

// SAFETY: D3D11 objects are free-threaded (the device is multithread-protected) and
// Media Foundation samples are agile; a frame moves from the decoder to the renderer.
unsafe impl Send for Frame {}

/// A picture read from a video file, BGRA on the reader's device.
pub struct Picture {
    /// Media time, 100 ns: below zero for one an edit list puts before the start.
    pub time: i64,
    /// The picture, the size shown or the size asked for, in the texture's corner.
    pub texture: ID3D11Texture2D,
    /// Its subresource in `texture`.
    pub index: u32,
    /// Windows' sample, which keeps the surface out of its decoder's pool.
    sample: Option<IMFSample>,
}

enum Source {
    Windows(IMFSourceReader),
    Ffmpeg(ff::Reader),
}

/// A video file's pictures in order from the last seek, each BGRA on a D3D11
/// device.
pub struct VideoReader {
    source: Source,
    path: PathBuf,
    device: ID3D11Device,
    asked: Option<(u32, u32)>,
    /// The time of the last picture given, or the place sought since, 100 ns.
    given: Result<i64, i64>,
    /// When the file's last picture shows, 100 ns, where its index says.
    last: Option<i64>,
    /// The time its pictures come with where it starts to play, 100 ns: neither engine
    /// applies the edit list, which has a camera file start with its clip.
    start: i64,
    /// Opened anew since the last picture: if it fails again, it fails.
    anew: bool,
    /// The picture read when opening, to check the file decodes; read first.
    first: Option<Picture>,
}

impl VideoReader {
    /// Opens `path` for its pictures on `device`, each the size shown (or `asked`),
    /// from the start: with Windows' decoders, or FFmpeg's where Windows' cannot
    /// open the file or give its first picture. `GLINT_DECODER=ffmpeg` tries
    /// FFmpeg's first.
    pub fn open(
        path: &Path,
        device: &ID3D11Device,
        asked: Option<(u32, u32)>,
    ) -> Result<Self, String> {
        Self::open_with(path, device, asked, &order(ff::first()))
    }

    /// As [`VideoReader::open`], trying each engine of `order` in turn.
    pub fn open_with(
        path: &Path,
        device: &ID3D11Device,
        asked: Option<(u32, u32)>,
        order: &[Engine],
    ) -> Result<Self, String> {
        let open = |engine| match engine {
            Engine::Windows => windows_reader(path, device, asked)
                .map(Source::Windows)
                .map_err(|e| e.to_string()),
            Engine::Ffmpeg => ff::Reader::open(path, device, asked).map(Source::Ffmpeg),
        };
        let first = |source: &mut Source| next(source);
        let (engine, source, first) =
            first_that_reads(order, open, first).map_err(|e| e.join("; "))?;
        if order.first() != Some(&engine) {
            tracing::info!(?engine, "video decoder");
        }
        let file = index(path);
        let times = file.as_ref().map(times).unwrap_or_default();
        let begins = times.iter().min().map_or(0, |own| first.time - own);
        Ok(Self {
            source,
            path: path.to_path_buf(),
            device: device.clone(),
            asked,
            given: Err(0),
            last: times.last().copied(),
            start: begins + file.as_ref().map_or(0, edit),
            anew: false,
            first: Some(first),
        })
    }

    /// Which engine reads the file.
    pub fn engine(&self) -> Engine {
        match self.source {
            Source::Windows(_) => Engine::Windows,
            Source::Ffmpeg(_) => Engine::Ffmpeg,
        }
    }

    /// How long the file plays, where it says.
    pub fn duration(&self) -> Option<Duration> {
        match &self.source {
            Source::Windows(reader) => duration(reader),
            Source::Ffmpeg(reader) => reader.duration(),
        }
    }

    /// Its pictures' textures' size, px, before any is read.
    fn size(&self) -> (u32, u32) {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        if let Some(first) = &self.first {
            // SAFETY: fills a plain description of our own texture.
            unsafe { first.texture.GetDesc(&mut desc) };
        }
        (desc.Width, desc.Height)
    }

    /// Starts over from the keyframe at or before `to` (100 ns); past the last picture,
    /// from the one before that. Sent past it after reading to the end, Windows' reader
    /// gives nothing, or fails for good.
    pub fn seek(&mut self, to: i64) -> Result<(), String> {
        let to = self.last.map_or(to, |last| to.min(last));
        self.first = None;
        self.given = Err(to);
        match &mut self.source {
            Source::Windows(reader) => {
                // Past the length the file states it does not go, though a camera file's
                // pictures do: from there it reads on.
                let to = duration(reader).map_or(to, |stated| to.min(hns(stated)));
                let position = PROPVARIANT::from(to);
                // SAFETY: GUID_NULL means 100 ns units; a VT_I8 position.
                unsafe { reader.SetCurrentPosition(&GUID::zeroed(), &position) }
                    .map_err(|e| e.to_string())
            }
            Source::Ffmpeg(reader) => reader.seek(to),
        }
    }

    /// As [`VideoReader::seek`], for the picture showing at `to`: those before it may
    /// be left out.
    pub fn go_to(&mut self, to: i64) -> Result<(), String> {
        match &mut self.source {
            // Windows' decoders leave their pictures on the GPU: passing one costs
            // nothing more.
            Source::Windows(_) => self.seek(to),
            Source::Ffmpeg(reader) => {
                self.first = None;
                self.given = Err(to);
                reader.go_to(to)
            }
        }
    }

    /// The next picture: `None` at the end of the file.
    pub fn read(&mut self) -> Result<Option<Picture>, String> {
        let picture = match self.first.take() {
            Some(first) => Some(first),
            None => match next(&mut self.source) {
                Err(error) => self.start_anew(error)?,
                Ok(picture) => picture,
            },
        };
        let picture = match picture {
            None => self.go_on(),
            picture => picture,
        };
        if let Some(picture) = &picture {
            self.given = Ok(picture.time);
            self.anew = false;
        }
        Ok(picture)
    }

    /// Windows' reader failed with `error`, and gives nothing more: another goes on
    /// where it was. A clip played out and sent to its very end does it to some.
    fn start_anew(&mut self, error: String) -> Result<Option<Picture>, String> {
        let Source::Windows(_) = self.source else {
            return Err(error);
        };
        if std::mem::replace(&mut self.anew, true) {
            return Err(error);
        }
        tracing::info!(%error, "video decode starts anew");
        let reader = windows_reader(&self.path, &self.device, self.asked);
        self.source = Source::Windows(reader.map_err(|e| e.to_string())?);
        let given = self.given;
        self.seek(given.unwrap_or_else(|sought| sought))?;
        self.given = given;
        loop {
            let picture = next(&mut self.source)?;
            let again = |p: &Picture| given.is_ok_and(|given| p.time <= given);
            if !picture.as_ref().is_some_and(again) {
                return Ok(picture);
            }
        }
    }

    /// The picture Windows' reader should have given instead of the file's end, with
    /// FFmpeg's reading on from there. Windows' ends some files early: those where the
    /// header of one of the last fragments lies across two of the 256 KiB pieces it
    /// reads them in. Glint wrote such files once.
    fn go_on(&mut self) -> Option<Picture> {
        let Source::Windows(_) = self.source else {
            return None;
        };
        // Times in the file are rounded.
        let after = self
            .given
            .map_or_else(|sought| sought, |given| given + 5_000);
        if self.last.is_none_or(|last| last < after) {
            return None;
        }
        // Sought between two pictures, the first of them shows.
        let left = match self.given {
            Ok(_) => index(&self.path)
                .as_ref()
                .map(times)?
                .into_iter()
                .find(|time| *time > after)?,
            Err(sought) => sought,
        };
        let read_on = || {
            let mut reader = ff::Reader::open(&self.path, &self.device, self.asked)?;
            reader.go_to(left)?;
            let mut source = Source::Ffmpeg(reader);
            next(&mut source).map(|picture| (source, picture))
        };
        match read_on() {
            Ok((source, picture)) => {
                tracing::info!(
                    at = left / 10_000,
                    "Windows ends the clip early; FFmpeg goes on"
                );
                self.source = source;
                picture
            }
            Err(error) => {
                tracing::warn!(%error, at = left / 10_000, "Windows ends the clip early");
                None
            }
        }
    }
}

/// The next picture `source` decodes: `None` at the end of the file.
fn next(source: &mut Source) -> Result<Option<Picture>, String> {
    match source {
        Source::Windows(reader) => read(reader).map_err(|e| e.to_string()),
        Source::Ffmpeg(reader) => Ok(reader.read()?.map(|p| Picture {
            time: p.time,
            texture: p.texture,
            index: 0,
            sample: None,
        })),
    }
}

struct Queue {
    frames: VecDeque<Frame>,
    /// The seek the frames belong to.
    generation: u64,
    /// The newest seek that came to its place (or to the end, or to an error).
    settled: u64,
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
    size: (u32, u32),
    /// The reader's time where the file starts to play, 100 ns. The thread and its
    /// queue keep the reader's times; what is asked and given is from that start.
    start: i64,
    /// Where the seek under way goes, until it gets there.
    under_way: Option<Duration>,
    /// The newest seek asked for meanwhile.
    waiting: Option<Duration>,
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
            settled: 0,
        }));
        let (ready_tx, ready_rx) = mpsc::channel::<Result<_, String>>();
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
                    .and_then(|()| VideoReader::open(&path, &device.0, None));
                match opened {
                    Ok(mut reader) => {
                        let _ = ready_tx.send(Ok((reader.duration(), reader.size(), reader.start)));
                        run(&mut reader, &path, &shared, &rx);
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
        let (duration, size, start) = ready_rx
            .recv()
            .map_err(|_| "the video thread ended".to_owned())??;
        // It reads from the start on its own. A seek there would be under way when the
        // first is asked for, and show the start before that one's place.
        Ok(Self {
            tx: Some(tx),
            queue,
            thread: Some(thread),
            generation: 0,
            duration,
            size,
            start,
            under_way: None,
            waiting: None,
        })
    }

    /// How long the video plays, where the file says.
    pub fn duration(&self) -> Option<Duration> {
        self.duration
    }

    /// Its pictures' textures' size, px.
    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// Starts over at `to`: what was decoded is dropped. With a seek under way, `to`
    /// waits until that one shows its picture (the newest of those asked for
    /// meanwhile is the one that goes).
    pub fn seek(&mut self, to: Duration) {
        match self.under_way {
            Some(at) => self.waiting = (at != to).then_some(to),
            None => self.go(to),
        }
    }

    /// `at` from where the file starts to play, in the reader's time.
    fn reader_time(&self, at: Duration) -> Duration {
        moved(at, self.start)
    }

    /// Keeps a seek moving while nobody takes a picture: one that came to its place
    /// is over, and the one waiting for it starts. [`Decoder::take`] does this too.
    pub fn poll(&mut self) {
        if self.thread.as_ref().is_none_or(JoinHandle::is_finished) {
            self.under_way = None;
            self.waiting = None;
            return;
        }
        let settled = self
            .queue
            .lock()
            .is_ok_and(|q| q.settled == self.generation);
        if settled {
            self.arrived();
        }
    }

    /// The seek under way came to its place: the one waiting for it starts.
    fn arrived(&mut self) {
        if self.under_way.take().is_some()
            && let Some(to) = self.waiting.take()
        {
            self.go(to);
        }
    }

    /// Whether a seek is still on its way to its picture. Nothing else asks for
    /// that picture, so a window showing it draws on (each draw calling
    /// [`Decoder::take`], or [`Decoder::poll`] when it shows none) until this is
    /// false.
    pub fn settling(&self) -> bool {
        self.under_way.is_some()
    }

    fn go(&mut self, to: Duration) {
        self.generation += 1;
        if let Ok(mut q) = self.queue.lock() {
            q.frames.clear();
            q.generation = self.generation;
        }
        // A decoder whose thread has gone has no seek under way.
        let sent = self.tx.as_ref().is_some_and(|tx| {
            tx.send(Order::Seek(self.reader_time(to), self.generation))
                .is_ok()
        });
        self.under_way = sent.then_some(to);
    }

    /// The newest decoded frame at or before `position`, if a new one is there.
    /// While a seek waits, the one under way shows its own place instead, and once
    /// that has come the waiting one starts.
    pub fn take(&mut self, position: Duration) -> Option<Frame> {
        let position = match (self.under_way, self.waiting) {
            (Some(at), Some(_)) => at,
            _ => position,
        };
        let showing = self.reader_time(position);
        let alive = self
            .tx
            .as_ref()
            .is_some_and(|tx| tx.send(Order::Showing(showing)).is_ok());
        if !alive {
            self.under_way = None;
            self.waiting = None;
        }
        let (newest, settled) = {
            let mut q = self.queue.lock().ok()?;
            let mut newest = None;
            // A frame is due once the position reaches it (a millisecond of slack
            // for frame times rounded to the stream's timescale).
            let due = showing + Duration::from_millis(1);
            while q.frames.front().is_some_and(|f| f.time <= due) {
                newest = q.frames.pop_front();
            }
            (newest, q.settled == self.generation)
        };
        if settled {
            self.arrived();
        }
        // Before a late file's first picture, that one shows, as of now.
        newest.map(|frame| Frame {
            time: moved(frame.time, -self.start).min(position + Duration::from_millis(1)),
            ..frame
        })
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

/// A Media Foundation reader of `path`'s pictures on `device`, each the size shown
/// (or scaled whole to `asked`).
fn windows_reader(
    path: &Path,
    device: &ID3D11Device,
    asked: Option<(u32, u32)>,
) -> windows::core::Result<IMFSourceReader> {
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
    // H.264) would otherwise come with black bars. Or scaled whole to the size
    // asked for.
    match asked {
        None => bgra_at_display_size(&reader, VIDEO)?,
        Some(size) => bgra_scaled(&reader, VIDEO, size)?,
    };
    Ok(reader)
}

/// One decoded sample: `None` at the end of the stream.
fn read(reader: &IMFSourceReader) -> windows::core::Result<Option<Picture>> {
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
        let (texture, index) = unsafe {
            let buffer = sample.GetBufferByIndex(0)?;
            let dxgi: IMFDXGIBuffer = buffer.cast()?;
            let mut raw = std::ptr::null_mut();
            dxgi.GetResource(&ID3D11Texture2D::IID, &mut raw)?;
            let index = dxgi.GetSubresourceIndex()?;
            (ID3D11Texture2D::from_raw(raw), index)
        };
        return Ok(Some(Picture {
            time,
            texture,
            index,
            sample: Some(sample),
        }));
    }
}

/// The MP4 at `path`; `None` for another kind of file.
fn index(path: &Path) -> Option<glint_mux::mp4::File> {
    glint_mux::mp4::index(&mut std::fs::File::open(path).ok()?).ok()
}

/// `ticks` of `file`'s pictures' track, 100 ns.
fn ticks(file: &glint_mux::mp4::File, ticks: u64) -> i64 {
    let scale = i128::from(file.track.timescale.max(1));
    i64::try_from(i128::from(ticks) * 10_000_000 / scale).unwrap_or(i64::MAX)
}

/// When each picture of `file` shows, in order, 100 ns, its edit list aside.
fn times(file: &glint_mux::mp4::File) -> Vec<i64> {
    file.samples.iter().map(|s| ticks(file, s.time)).collect()
}

/// Where in its own times `file` starts to play, 100 ns: below zero, that long after
/// the start its first picture comes.
fn edit(file: &glint_mux::mp4::File) -> i64 {
    let delay = i64::try_from(file.track.delay_ms).unwrap_or(0);
    ticks(file, file.track.skip).saturating_sub(delay.saturating_mul(10_000))
}

/// When each keyframe of the MP4 at `path` shows, as [`times`].
fn keyframes(path: &Path) -> Vec<Duration> {
    let Some(file) = index(path) else {
        return Vec::new();
    };
    file.samples
        .iter()
        .filter(|s| s.sync)
        .map(|s| Duration::from_nanos(u64::try_from(ticks(&file, s.time)).unwrap_or(0) * 100))
        .collect()
}

/// The keyframe to go on from with `showing` on screen and the picture at `read` just
/// decoded: the newest one passed, where that leaves out [`LATE`] or more.
fn jump(read: Duration, showing: Duration, keyframes: &[Duration]) -> Option<Duration> {
    let passed = keyframes.partition_point(|k| *k <= showing);
    let key = *keyframes.get(passed.checked_sub(1)?)?;
    (key >= read + LATE).then_some(key)
}

/// The newest seek of the orders come, with `showing` brought up to date; `idle`, it
/// waits a little for one. An error once the decoder is let go.
fn orders(
    rx: &Receiver<Order>,
    idle: bool,
    showing: &mut Duration,
) -> Result<Option<(Duration, u64)>, mpsc::RecvError> {
    let wait = if idle { IDLE } else { Duration::ZERO };
    let first = match rx.recv_timeout(wait) {
        Ok(order) => Some(order),
        Err(RecvTimeoutError::Timeout) => None,
        Err(RecvTimeoutError::Disconnected) => return Err(mpsc::RecvError),
    };
    let mut seek = None;
    for order in first
        .into_iter()
        .chain(std::iter::from_fn(|| rx.try_recv().ok()))
    {
        match order {
            Order::Seek(to, g) => seek = Some((to, g)),
            Order::Showing(at) => *showing = at,
        }
    }
    Ok(seek)
}

fn run(reader: &mut VideoReader, path: &Path, queue: &Mutex<Queue>, rx: &Receiver<Order>) {
    let mut generation = 0;
    let mut showing = Duration::ZERO;
    // After a seek: frames before this are dropped, but the newest of them is kept
    // until one at or after it comes (the frame on screen at that time).
    let mut seeking: Option<(Duration, Option<Frame>)> = None;
    let mut ended = false;
    // The file's keyframes, once decoding falls behind, and the last gone on from.
    let mut keys: Option<Vec<Duration>> = None;
    let mut jumped = Duration::ZERO;
    loop {
        // Orders first; the newest seek wins.
        let enough = queue.lock().map_or(true, |q| q.frames.len() >= AHEAD) || ended;
        let Ok(seek) = orders(rx, enough && seeking.is_none(), &mut showing) else {
            return;
        };
        if let Some((to, g)) = seek {
            generation = g;
            ended = false;
            if let Err(error) = reader.go_to(hns(to)) {
                tracing::warn!(%error, "video seek");
            }
            seeking = Some((to, None));
            showing = to;
            jumped = Duration::ZERO;
        }
        let behind = queue
            .lock()
            .map_or(0, |q| q.frames.iter().filter(|f| f.time > showing).count());
        if ended || (seeking.is_none() && behind >= AHEAD) {
            continue;
        }
        let frame = match reader.read() {
            Ok(Some(picture)) => Frame {
                time: Duration::from_nanos(u64::try_from(picture.time).unwrap_or(0) * 100),
                texture: picture.texture,
                index: picture.index,
                _sample: picture.sample,
            },
            Ok(None) => {
                ended = true;
                if let Some((_, held)) = seeking.take() {
                    if let Some(last) = held {
                        push(queue, generation, last);
                    }
                    settle(queue, generation);
                }
                continue;
            }
            Err(error) => {
                tracing::warn!(%error, "video decode");
                ended = true;
                if seeking.take().is_some() {
                    settle(queue, generation);
                }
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
                settle(queue, generation);
            }
            None => {
                let time = frame.time;
                push(queue, generation, frame);
                if showing >= time + LATE
                    && let Some(key) =
                        jump(time, showing, keys.get_or_insert_with(|| keyframes(path)))
                    && key > jumped
                {
                    jumped = key;
                    // To what is shown: it lands on the keyframe before.
                    if let Err(error) = reader.seek(hns(showing)) {
                        tracing::warn!(%error, "video decode falls behind");
                    }
                }
            }
        }
    }
}

/// `time` moved by `by` (100 ns), not before zero.
fn moved(time: Duration, by: i64) -> Duration {
    let by_abs = Duration::from_nanos(by.unsigned_abs().saturating_mul(100));
    if by < 0 {
        time.saturating_sub(by_abs)
    } else {
        time.saturating_add(by_abs)
    }
}

/// `time` in 100 ns.
fn hns(time: Duration) -> i64 {
    i64::try_from(time.as_nanos() / 100).unwrap_or(0)
}

/// The seek of `generation` came to its place.
fn settle(queue: &Mutex<Queue>, generation: u64) {
    if let Ok(mut q) = queue.lock()
        && q.generation == generation
    {
        q.settled = generation;
    }
}

fn push(queue: &Mutex<Queue>, generation: u64, frame: Frame) {
    if let Ok(mut q) = queue.lock()
        && q.generation == generation
    {
        q.frames.push_back(frame);
    }
}

#[cfg(test)]
mod tests {
    use super::jump;
    use std::time::Duration;

    /// Decoding slower than playing goes on from the newest keyframe passed, so the
    /// picture is behind by the time between two at most, never further back than it
    /// was and never for a small gain.
    #[test]
    fn a_late_picture_goes_on_from_the_newest_keyframe_passed() {
        let ms = Duration::from_millis;
        let keys: Vec<Duration> = (0..10).map(|s| ms(s * 1_000)).collect();
        // Half a second behind and more, a keyframe passed since: from there.
        assert_eq!(jump(ms(2_300), ms(4_100), &keys), Some(ms(4_000)));
        assert_eq!(jump(ms(2_300), ms(3_050), &keys), Some(ms(3_000)));
        // Behind, but the picture is past the newest one, or nearly there.
        assert_eq!(jump(ms(3_100), ms(3_900), &keys), None);
        assert_eq!(jump(ms(2_700), ms(3_300), &keys), None);
        // Nothing passed; no keyframes known (not an MP4).
        assert_eq!(jump(ms(0), ms(700), &keys), None);
        assert_eq!(jump(ms(0), ms(9_000), &[]), None);
    }
}
