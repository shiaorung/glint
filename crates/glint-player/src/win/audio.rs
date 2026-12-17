//! The clip's sound. Every audio track is read from the file in the file's
//! own track order (the order the sidecar lists them in): Glint's MP4 reader indexes
//! the samples, and Media Foundation's AAC decoder transform
//! ([`AacDecoder`]) decodes each track.
//! The tracks mix with the gain ramps of [`crate::mix`] into WASAPI shared mode, on
//! one thread that blocks while silent. At another speed (the transport's, or a
//! piece's) each track is retimed by `glint_core::retime`: read faster or
//! slower as tape, or stretched with its pitch kept. Playing restarts it at the
//! position asked.
//!
//! Media Foundation's own file reader was used first: it lists an MP4's audio
//! streams in reverse, and nothing it exposes says which track is which, so solo
//! and mute reached the wrong track. Reading the file ourselves keeps the order.
//!
//! FFI module: `unsafe` is allowed here only. Each block states its invariant.
#![expect(unsafe_code, reason = "FFI: each unsafe block states its invariant")]

use std::collections::VecDeque;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::JoinHandle;
use std::time::Duration;

use glint_encode::mf_decode::AacDecoder;
use glint_mux::mp4::{AudioTrack, index};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::{
    AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_EVENTCALLBACK, IAudioClient, IAudioRenderClient,
    IMMDeviceEnumerator, MMDeviceEnumerator, WAVEFORMATEX, WAVEFORMATEXTENSIBLE, eConsole, eRender,
};
use windows::Win32::Media::KernelStreaming::{KSDATAFORMAT_SUBTYPE_PCM, WAVE_FORMAT_EXTENSIBLE};
use windows::Win32::Media::Multimedia::{KSDATAFORMAT_SUBTYPE_IEEE_FLOAT, WAVE_FORMAT_IEEE_FLOAT};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize,
};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};

use crate::mix::{Ramp, Resampler, mix_into};
use glint_core::retime::Stretch;

/// Device buffer asked for: short, so a seek is heard soon.
const BUFFER_100NS: i64 = 300_000; // 30 ms

/// Channels decoded and mixed (stereo); the device's others get silence.
const CHANNELS: usize = 2;

/// 100 ns units per second (Media Foundation's time).
const HNS: i64 = 10_000_000;

enum Order {
    /// From this media time, read `tape` times as fast (the pitch moving), then
    /// stretched `stretch` times as fast (the pitch kept).
    Play {
        from: Duration,
        tape: f64,
        stretch: f64,
    },
    Stop,
    Gains(Vec<f32>),
}

/// The sound of an open clip.
pub(crate) struct Sound {
    tx: Option<Sender<Order>>,
    thread: Option<JoinHandle<()>>,
    latency_ns: Arc<AtomicU64>,
}

impl Sound {
    /// Opens `path`'s audio tracks, silent.
    pub(crate) fn open(path: &Path, gains: Vec<f32>) -> Self {
        let (tx, rx) = mpsc::channel();
        let latency_ns = Arc::new(AtomicU64::new(0));
        let latency = Arc::clone(&latency_ns);
        let path = path.to_path_buf();
        let thread = std::thread::Builder::new()
            .name("glint-sound".into())
            .spawn(move || {
                // SAFETY: this thread's own apartment, left when it ends.
                let init = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
                if let Err(error) = run(&path, gains, &rx, &latency) {
                    tracing::warn!(%error, "clip sound");
                }
                if init.is_ok() {
                    // SAFETY: balances the CoInitializeEx above.
                    unsafe { CoUninitialize() };
                }
            })
            .ok();
        Self {
            tx: Some(tx),
            thread,
            latency_ns,
        }
    }

    /// Sounds from `position` on, `tape` times as fast as tape plays (the pitch
    /// moving with it) and `stretch` times as fast with its pitch kept.
    pub(crate) fn play(&self, position: Duration, tape: f64, stretch: f64) {
        self.send(Order::Play {
            from: position,
            tape,
            stretch,
        });
    }

    /// Silent.
    pub(crate) fn stop(&self) {
        self.send(Order::Stop);
    }

    /// Each track's gain, in file order.
    pub(crate) fn gains(&self, gains: Vec<f32>) {
        self.send(Order::Gains(gains));
    }

    /// How late sound is heard after it is written.
    pub(crate) fn latency(&self) -> Duration {
        Duration::from_nanos(self.latency_ns.load(Ordering::Relaxed))
    }

    fn send(&self, order: Order) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(order);
        }
    }
}

impl Drop for Sound {
    fn drop(&mut self) {
        self.tx.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

// ---- the output device ------------------------------------------------------------

struct Device {
    client: IAudioClient,
    render: IAudioRenderClient,
    event: HANDLE,
    rate: u32,
    channels: usize,
    float: bool,
    buffer_frames: u32,
}

impl Drop for Device {
    fn drop(&mut self) {
        // SAFETY: stops our own stream; the event was made by `open_device`.
        unsafe {
            let _ = self.client.Stop();
            let _ = CloseHandle(self.event);
        }
    }
}

fn open_device() -> windows::core::Result<(Device, Duration)> {
    // SAFETY: standard WASAPI setup on a COM thread; the mix format is read, used for
    // Initialize, then freed once.
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let endpoint = enumerator.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let client: IAudioClient = endpoint.Activate(CLSCTX_ALL, None)?;
        let format = client.GetMixFormat()?;
        let (rate, channels, float) = describe(format);
        let init = client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
            BUFFER_100NS,
            0,
            format,
            None,
        );
        CoTaskMemFree(Some(format.cast()));
        init?;
        let Some(float) = float else {
            return Err(windows::core::Error::new(
                windows::Win32::Foundation::E_NOTIMPL,
                "mix format is neither float32 nor int16",
            ));
        };
        let event = CreateEventW(None, false, false, None)?;
        client.SetEventHandle(event)?;
        let render: IAudioRenderClient = client.GetService()?;
        let buffer_frames = client.GetBufferSize()?;
        let stream = u64::try_from(client.GetStreamLatency().unwrap_or(0)).unwrap_or(0) * 100;
        let buffer = u64::from(buffer_frames) * 1_000_000_000 / u64::from(rate.max(1));
        Ok((
            Device {
                client,
                render,
                event,
                rate,
                channels: usize::from(channels),
                float,
                buffer_frames,
            },
            Duration::from_nanos(stream + buffer),
        ))
    }
}

/// Rate, channels, and float32 (`Some(true)`), int16 (`Some(false)`) or neither.
///
/// # Safety
/// `format` must point at a valid `WAVEFORMATEX`, extended when its tag says so.
unsafe fn describe(format: *const WAVEFORMATEX) -> (u32, u16, Option<bool>) {
    // SAFETY: guaranteed by the caller.
    let f = unsafe { *format };
    let tag = u32::from(f.wFormatTag);
    let sub = (tag == WAVE_FORMAT_EXTENSIBLE)
        // SAFETY: the tag says the structure is extensible.
        .then(|| unsafe { (*format.cast::<WAVEFORMATEXTENSIBLE>()).SubFormat });
    let is_float = tag == WAVE_FORMAT_IEEE_FLOAT || sub == Some(KSDATAFORMAT_SUBTYPE_IEEE_FLOAT);
    let is_pcm = tag == 1 || sub == Some(KSDATAFORMAT_SUBTYPE_PCM);
    let kind = match (is_float, is_pcm, f.wBitsPerSample) {
        (true, _, 32) => Some(true),
        (_, true, 16) => Some(false),
        _ => None,
    };
    (f.nSamplesPerSec, f.nChannels, kind)
}

// ---- tracks -------------------------------------------------------------------------

/// One audio track: where its samples are, its decoder, and what is decoded.
struct Track {
    info: AudioTrack,
    decoder: AacDecoder,
    /// The next sample to decode.
    next: usize,
    /// After a seek: decoded sound before this media time (100 ns) is dropped.
    from: Option<i64>,
    /// Silence first, frames at the track's rate: the track starts after the clip.
    lead: usize,
    /// Decoded, interleaved stereo at the track's rate.
    samples: VecDeque<f32>,
    ended: bool,
    ramp: Ramp,
    resampler: Resampler,
    /// At a speed with the pitch kept: what is decoded passes through this first.
    stretch: Option<Stretch>,
}

impl Track {
    fn hns(&self, ticks: u64) -> i64 {
        i64::try_from(u128::from(ticks) * HNS as u128 / u128::from(self.info.timescale.max(1)))
            .unwrap_or(i64::MAX)
    }

    /// Goes to presentation time `to`: one frame early, for the overlap AAC carries
    /// between frames, and drops what comes before `to`.
    fn seek(&mut self, to: Duration) {
        self.decoder.flush();
        self.samples.clear();
        self.ended = false;
        let rate = u64::from(self.info.rate.max(1));
        let delay = Duration::from_millis(self.info.delay_ms);
        let (lead, into) = match to.checked_sub(delay) {
            Some(into) => (Duration::ZERO, into),
            None => (delay - to, Duration::ZERO),
        };
        self.lead =
            usize::try_from(lead.as_nanos() * u128::from(rate) / 1_000_000_000).unwrap_or(0);
        let ticks = self.info.skip
            + u64::try_from(into.as_nanos() * u128::from(self.info.timescale) / 1_000_000_000)
                .unwrap_or(0);
        let at = self
            .info
            .samples
            .partition_point(|s| s.time <= ticks)
            .saturating_sub(1);
        self.next = at.saturating_sub(1);
        self.from = Some(self.hns(ticks));
    }

    /// Decodes the next sample from `file`. Returns false at the end.
    fn decode_next(&mut self, file: &mut std::fs::File) -> Result<bool, String> {
        let Some(s) = self.info.samples.get(self.next).copied() else {
            self.ended = true;
            return Ok(false);
        };
        self.next += 1;
        let mut frame = vec![0u8; s.size as usize];
        file.seek(SeekFrom::Start(s.offset))
            .and_then(|_| file.read_exact(&mut frame))
            .map_err(|e| e.to_string())?;
        let (time, duration) = (self.hns(s.time), self.hns(u64::from(s.duration)));
        let blocks = self
            .decoder
            .decode(&frame, time, duration)
            .map_err(|e| e.to_string())?;
        let rate = i64::from(self.info.rate.max(1));
        for (at, block) in blocks {
            let block = match self.from {
                Some(from) => {
                    let frames = block.len() / CHANNELS;
                    let skip = usize::try_from(((from - at).max(0)) * rate / HNS)
                        .unwrap_or(0)
                        .min(frames);
                    if skip < frames {
                        self.from = None;
                    }
                    block[skip * CHANNELS..].to_vec()
                }
                None => block,
            };
            if self.lead > 0 {
                self.samples
                    .extend(std::iter::repeat_n(0.0, self.lead * CHANNELS));
                self.lead = 0;
            }
            self.samples.extend(block);
        }
        Ok(true)
    }
}

/// Every audio track of `path`, in file order, with decoders.
fn tracks(
    path: &Path,
    gains: &[f32],
    device_rate: u32,
) -> Result<(std::fs::File, Vec<Track>), String> {
    let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let parsed = index(&mut file).map_err(|e| e.to_string())?;
    let mut tracks = Vec::new();
    for (i, info) in parsed.audio.into_iter().enumerate() {
        let config = glint_mux::aac::config_from_esds(&info.config)
            .ok_or_else(|| format!("track {} has no AAC configuration", i + 1))?;
        let decoder = AacDecoder::new(&config, info.rate, info.channels)?;
        let resampler = Resampler::new(info.rate, device_rate);
        tracks.push(Track {
            info,
            decoder,
            next: 0,
            from: None,
            lead: 0,
            samples: VecDeque::new(),
            ended: false,
            ramp: Ramp::new(gains.get(i).copied().unwrap_or(1.0)),
            resampler,
            stretch: None,
        });
    }
    Ok((file, tracks))
}

/// Decodes the first second of each audio track, in the order playback uses, and
/// says how often its left channel crosses zero per second (a tone's pitch,
/// doubled), with its name. For checking track order against a file; plays nothing.
pub fn probe_pitch(path: &Path) -> Result<Vec<(String, usize)>, String> {
    let (mut file, mut tracks) = tracks(path, &[], 48_000)?;
    let mut out = Vec::new();
    for t in &mut tracks {
        t.seek(Duration::ZERO);
        let want = t.info.rate as usize * CHANNELS;
        while t.samples.len() < want && t.decode_next(&mut file)? {}
        let left: Vec<f32> = t
            .samples
            .iter()
            .step_by(CHANNELS)
            .take(t.info.rate as usize)
            .copied()
            .collect();
        let crossings = left
            .windows(2)
            .filter(|w| (w[0] < 0.0) != (w[1] < 0.0))
            .count();
        out.push((t.info.name.clone(), crossings));
    }
    Ok(out)
}

fn run(
    path: &Path,
    mut gains: Vec<f32>,
    rx: &Receiver<Order>,
    latency: &AtomicU64,
) -> Result<(), String> {
    let (device, delay) = open_device().map_err(|e| e.to_string())?;
    latency.store(
        u64::try_from(delay.as_nanos()).unwrap_or(0),
        Ordering::Relaxed,
    );
    let (mut file, mut tracks) = tracks(path, &gains, device.rate)?;
    tracing::info!(
        tracks = tracks.len(),
        names = ?tracks.iter().map(|t| t.info.name.clone()).collect::<Vec<_>>(),
        rate = device.rate,
        ?delay,
        "clip sound open"
    );
    let mut playing = false;
    let mut mixed: Vec<f32> = Vec::new();
    loop {
        let order = if playing {
            match rx.try_recv() {
                Ok(order) => Some(order),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => return Ok(()),
            }
        } else {
            match rx.recv() {
                Ok(order) => Some(order),
                Err(_) => return Ok(()),
            }
        };
        match order {
            Some(Order::Play {
                from,
                tape,
                stretch,
            }) => {
                // SAFETY: our own stream.
                unsafe {
                    let _ = device.client.Stop();
                    let _ = device.client.Reset();
                }
                for (i, t) in tracks.iter_mut().enumerate() {
                    t.seek(from);
                    t.ramp = Ramp::new(gains.get(i).copied().unwrap_or(1.0));
                    let rate = f64::from(t.info.rate.max(1)) / f64::from(device.rate.max(1));
                    t.resampler = Resampler::by(rate * tape);
                    t.stretch = (stretch != 1.0).then(|| Stretch::new(stretch));
                }
                feed(&device, &mut file, &mut tracks, &mut mixed)?;
                // SAFETY: our own stream.
                unsafe { device.client.Start() }.map_err(|e| e.to_string())?;
                playing = true;
                continue;
            }
            Some(Order::Stop) => {
                // SAFETY: our own stream.
                unsafe {
                    let _ = device.client.Stop();
                    let _ = device.client.Reset();
                }
                playing = false;
                continue;
            }
            Some(Order::Gains(g)) => {
                for (t, gain) in tracks.iter_mut().zip(&g) {
                    t.ramp.set(*gain);
                }
                gains = g;
                if !playing {
                    continue;
                }
            }
            None => {}
        }
        // SAFETY: waits on our own event, at most a short while, so orders are seen.
        let woke = unsafe { WaitForSingleObject(device.event, 50) };
        if woke == WAIT_OBJECT_0 {
            feed(&device, &mut file, &mut tracks, &mut mixed)?;
        }
    }
}

/// Fills the device's free space with the mix.
fn feed(
    device: &Device,
    file: &mut std::fs::File,
    tracks: &mut [Track],
    mixed: &mut Vec<f32>,
) -> Result<(), String> {
    // SAFETY: queries our own stream.
    let padding = unsafe { device.client.GetCurrentPadding() }.map_err(|e| e.to_string())?;
    let frames = device.buffer_frames.saturating_sub(padding) as usize;
    if frames == 0 {
        return Ok(());
    }
    mixed.clear();
    mixed.resize(frames * CHANNELS, 0.0);
    for track in tracks.iter_mut() {
        // Enough decoded (and stretched) for this many device frames.
        let need = track.resampler.input_for(frames) * CHANNELS;
        let mut reads = 0;
        let block = match track.stretch.take() {
            None => {
                while !track.ended && track.samples.len() < need && reads < 64 {
                    reads += 1;
                    track.decode_next(file)?;
                }
                track.resampler.take(&mut track.samples, frames)
            }
            Some(mut stretch) => {
                while stretch.ready().len() < need && reads < 64 {
                    if track.samples.is_empty() {
                        if track.ended {
                            stretch.finish();
                            break;
                        }
                        reads += 1;
                        track.decode_next(file)?;
                    }
                    let decoded: Vec<f32> = track.samples.drain(..).collect();
                    stretch.push(&decoded);
                }
                let block = track.resampler.take(stretch.ready(), frames);
                track.stretch = Some(stretch);
                block
            }
        };
        mix_into(mixed, &block, CHANNELS, &mut track.ramp);
    }
    // SAFETY: the buffer holds `frames` frames of the device's format; written
    // fully, then released.
    unsafe {
        let data = device
            .render
            .GetBuffer(frames as u32)
            .map_err(|e| e.to_string())?;
        let channels = device.channels.max(1);
        if device.float {
            let out = std::slice::from_raw_parts_mut(data.cast::<f32>(), frames * channels);
            for (f, frame) in out.chunks_mut(channels).enumerate() {
                for (c, s) in frame.iter_mut().enumerate() {
                    *s = if c < CHANNELS {
                        mixed[f * CHANNELS + c].clamp(-1.0, 1.0)
                    } else {
                        0.0
                    };
                }
            }
        } else {
            let out = std::slice::from_raw_parts_mut(data.cast::<i16>(), frames * channels);
            for (f, frame) in out.chunks_mut(channels).enumerate() {
                for (c, s) in frame.iter_mut().enumerate() {
                    let v = if c < CHANNELS {
                        mixed[f * CHANNELS + c]
                    } else {
                        0.0
                    };
                    *s = (v.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16;
                }
            }
        }
        device
            .render
            .ReleaseBuffer(frames as u32, 0)
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}
