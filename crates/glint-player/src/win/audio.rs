//! The clip's sound. Every audio track is read from the file in the file's
//! own track order (the order the sidecar lists them in): Glint's MP4 reader indexes
//! the samples, and Media Foundation's AAC decoder transform
//! ([`AacDecoder`]) decodes each track.
//! The tracks mix with the gain ramps of [`crate::mix`] into WASAPI shared mode, on
//! one thread that blocks while silent. At another speed (the transport's, or a
//! piece's) each track is retimed by `glint_core::retime`: read faster or
//! slower as tape, or stretched with its pitch kept. Where it plays, and on which
//! device when one goes away, is [`crate::sounding`]'s.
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
use std::sync::mpsc::{self, Sender};
use std::thread::JoinHandle;
use std::time::Duration;

use glint_core::clock::{Clock, SystemClock};
use glint_encode::mf_decode::AacDecoder;
use glint_mux::mp4::{AudioTrack, index};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Media::Audio::{
    AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_EVENTCALLBACK, IAudioClient, IAudioRenderClient,
    IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, WAVEFORMATEX, WAVEFORMATEXTENSIBLE,
    eConsole, eRender,
};
use windows::Win32::Media::KernelStreaming::{KSDATAFORMAT_SUBTYPE_PCM, WAVE_FORMAT_EXTENSIBLE};
use windows::Win32::Media::Multimedia::{KSDATAFORMAT_SUBTYPE_IEEE_FLOAT, WAVE_FORMAT_IEEE_FLOAT};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize,
};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::{HSTRING, Owned};

use crate::mix::{Ramp, Resampler, mix_into};
use crate::sounding::{Order, Output, Play, Source, run};
use glint_core::retime::Stretch;

/// Device buffer asked for: short, so a seek is heard soon.
const BUFFER_100NS: i64 = 300_000; // 30 ms

/// Channels decoded and mixed (stereo); the device's others get silence.
const CHANNELS: usize = 2;

/// 100 ns units per second (Media Foundation's time).
const HNS: i64 = 10_000_000;

/// The longest hole in a track filled with silence at once: a damaged file's times
/// may be years apart.
const GAP_MOST: i64 = 10 * HNS;

/// The sound of an open clip.
pub(crate) struct Sound {
    tx: Option<Sender<Order>>,
    thread: Option<JoinHandle<()>>,
    latency_ns: Arc<AtomicU64>,
    clock: SystemClock,
    /// What plays, as last asked; `None` while silent.
    asked: Option<Play>,
}

impl Sound {
    /// Opens `path`'s audio tracks, silent.
    pub(crate) fn open(path: &Path, gains: Vec<f32>) -> Self {
        let (tx, rx) = mpsc::channel();
        let latency_ns = Arc::new(AtomicU64::new(0));
        let latency = Arc::clone(&latency_ns);
        let clock = SystemClock::new();
        let path = path.to_path_buf();
        let thread = std::thread::Builder::new()
            .name("glint-sound".into())
            .spawn(move || {
                // SAFETY: this thread's own apartment, left when it ends.
                let init = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
                // Its decoders need it, and the pictures' may not have started it yet.
                if let Err(error) = glint_encode::mf::started() {
                    tracing::warn!(%error, "clip sound");
                }
                match Tracks::open(&path, gains) {
                    Ok(mut tracks) => run(
                        &mut tracks,
                        || open_device().map_err(|e| e.to_string()),
                        &rx,
                        &clock,
                        &latency,
                    ),
                    Err(error) => tracing::warn!(%error, "clip sound"),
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
            clock,
            asked: None,
        }
    }

    /// Sounds from `position` on, `tape` times as fast as tape plays (the pitch
    /// moving with it) and `stretch` times as fast with its pitch kept. What plays
    /// that already goes on.
    pub(crate) fn play(&mut self, position: Duration, tape: f64, stretch: f64) {
        let next = Play {
            from: position,
            tape,
            stretch,
            at: self.clock.now(),
        };
        if self.asked.is_some_and(|was| was.goes_on(&next)) {
            return;
        }
        self.asked = Some(next);
        self.send(Order::Play(next));
    }

    /// Silent.
    pub(crate) fn stop(&mut self) {
        self.asked = None;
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
    event: Owned<HANDLE>,
    rate: u32,
    channels: usize,
    float: bool,
    buffer_frames: u32,
    latency: Duration,
    enumerator: IMMDeviceEnumerator,
    /// Windows' name for the device, to tell when another becomes the default.
    id: HSTRING,
}

impl Drop for Device {
    fn drop(&mut self) {
        // SAFETY: stops our own stream; its event closes after.
        unsafe {
            let _ = self.client.Stop();
        }
    }
}

impl Output for Device {
    fn rate(&self) -> u32 {
        self.rate
    }

    fn buffer(&self) -> usize {
        self.buffer_frames as usize
    }

    fn queued(&self) -> Result<usize, String> {
        // SAFETY: queries our own stream.
        let padding = unsafe { self.client.GetCurrentPadding() }.map_err(|e| e.to_string())?;
        Ok(padding as usize)
    }

    fn write(&self, mixed: &[f32]) -> Result<(), String> {
        let frames = mixed.len() / CHANNELS;
        let channels = self.channels.max(1);
        // SAFETY: the buffer holds `frames` frames of the device's format; written
        // fully, then released.
        unsafe {
            let data = self
                .render
                .GetBuffer(frames as u32)
                .map_err(|e| e.to_string())?;
            if self.float {
                let out = std::slice::from_raw_parts_mut(data.cast::<f32>(), frames * channels);
                spread(mixed, out, channels, |s| s);
            } else {
                let out = std::slice::from_raw_parts_mut(data.cast::<i16>(), frames * channels);
                spread(mixed, out, channels, |s| (s * f32::from(i16::MAX)) as i16);
            }
            self.render
                .ReleaseBuffer(frames as u32, 0)
                .map_err(|e| e.to_string())
        }
    }

    fn start(&self) -> Result<(), String> {
        // SAFETY: our own stream.
        unsafe { self.client.Start() }.map_err(|e| e.to_string())
    }

    fn silence(&self) {
        // SAFETY: our own stream.
        unsafe {
            let _ = self.client.Stop();
            let _ = self.client.Reset();
        }
    }

    fn wait(&self) {
        // SAFETY: waits on our own event, at most a short while, so orders are seen.
        let _ = unsafe { WaitForSingleObject(*self.event, 50) };
    }

    fn current(&self) -> bool {
        // SAFETY: asks for the default device's name, on this thread's apartment.
        let now = unsafe {
            self.enumerator
                .GetDefaultAudioEndpoint(eRender, eConsole)
                .and_then(|endpoint| id_of(&endpoint))
        };
        // Without an answer it stays: it says itself when it is gone.
        now.map_or(true, |id| id == self.id)
    }

    fn latency(&self) -> Duration {
        self.latency
    }
}

/// Interleaved stereo into a device's `channels`, each sample as `convert` makes it;
/// silence past the first two.
fn spread<T: Copy>(mixed: &[f32], out: &mut [T], channels: usize, convert: impl Fn(f32) -> T) {
    for (from, to) in mixed.chunks(CHANNELS).zip(out.chunks_mut(channels)) {
        for (c, s) in to.iter_mut().enumerate() {
            *s = convert(from.get(c).map_or(0.0, |v| v.clamp(-1.0, 1.0)));
        }
    }
}

/// Windows' name for `endpoint`.
///
/// # Safety
/// Called on a thread that has joined COM.
unsafe fn id_of(endpoint: &IMMDevice) -> windows::core::Result<HSTRING> {
    // SAFETY: the name is copied out, then its memory freed once.
    unsafe {
        let name = endpoint.GetId()?;
        let id = name.to_hstring();
        CoTaskMemFree(Some(name.as_ptr().cast()));
        Ok(id)
    }
}

fn open_device() -> windows::core::Result<Device> {
    // SAFETY: standard WASAPI setup on a COM thread; the mix format is read, used for
    // Initialize, then freed once.
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let endpoint = enumerator.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let id = id_of(&endpoint)?;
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
        // Owned from here, so a failure below closes it.
        let event = Owned::new(CreateEventW(None, false, false, None)?);
        client.SetEventHandle(*event)?;
        let render: IAudioRenderClient = client.GetService()?;
        let buffer_frames = client.GetBufferSize()?;
        let stream = u64::try_from(client.GetStreamLatency().unwrap_or(0)).unwrap_or(0) * 100;
        let buffer = u64::from(buffer_frames) * 1_000_000_000 / u64::from(rate.max(1));
        let latency = Duration::from_nanos(stream + buffer);
        tracing::info!(rate, channels, ?latency, "clip sound's output open");
        Ok(Device {
            client,
            render,
            event,
            rate,
            channels: usize::from(channels),
            float,
            buffer_frames,
            latency,
            enumerator,
            id,
        })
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
    /// Its place in the file, which its gain goes by.
    place: usize,
    info: AudioTrack,
    decoder: AacDecoder,
    /// The next sample to decode.
    next: usize,
    /// After a seek: decoded sound before this media time (100 ns) is dropped.
    from: Option<i64>,
    /// Where the sound decoded so far ends, media time (100 ns).
    due: i64,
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
        self.due = self.hns(ticks);
        self.from = Some(self.due);
    }

    /// How long the packet decoded for media time `at` lasts, frames at the track's rate:
    /// shorter than its sound where the track was started anew.
    fn lasting(&self, at: i64) -> usize {
        // Less than a frame: the decoder's times are rounded.
        const NEAR: i64 = 100;
        let samples = &self.info.samples;
        let after = samples.partition_point(|s| self.hns(s.time) <= at + NEAR);
        let Some(s) = after.checked_sub(1).and_then(|i| samples.get(i)) else {
            return usize::MAX / CHANNELS;
        };
        let frames = u64::from(s.duration) * u64::from(self.info.rate.max(1));
        usize::try_from(frames / u64::from(self.info.timescale.max(1)))
            .unwrap_or(usize::MAX / CHANNELS)
    }

    /// Decodes the next sample from `file`. Returns false at the end, or where the
    /// file reads no further.
    fn decode_next(&mut self, file: &mut std::fs::File) -> bool {
        let Some(s) = self.info.samples.get(self.next).copied() else {
            self.ended = true;
            return false;
        };
        self.next += 1;
        let mut frame = vec![0u8; s.size as usize];
        let read = file
            .seek(SeekFrom::Start(s.offset))
            .and_then(|_| file.read_exact(&mut frame));
        if let Err(error) = read {
            tracing::warn!(%error, track = self.place, "clip sound not read");
            self.ended = true;
            return false;
        }
        let (time, duration) = (self.hns(s.time), self.hns(u64::from(s.duration)));
        let rate = i64::from(self.info.rate.max(1));
        // One that does not decode leaves a gap, silent below.
        let blocks = self
            .decoder
            .decode(&frame, time, duration)
            .unwrap_or_else(|error| {
                tracing::debug!(%error, track = self.place, "packet not decoded");
                // It refuses every packet after one it failed on until it is flushed.
                self.decoder.flush();
                Vec::new()
            });
        for (at, mut block) in blocks {
            block.truncate(self.lasting(at) * CHANNELS);
            let frames = block.len() / CHANNELS;
            // Silence where nothing decoded, so what follows keeps its place.
            let gap = usize::try_from((at - self.due).min(GAP_MOST) * rate / HNS).unwrap_or(0);
            self.due = at + frames as i64 * HNS / rate;
            if gap > frames / 2 {
                self.samples
                    .extend(std::iter::repeat_n(0.0, gap * CHANNELS));
            }
            let block = match self.from {
                Some(from) => {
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
        true
    }

    /// The next `frames` for a device, interleaved stereo; silence past the end.
    fn take(&mut self, file: &mut std::fs::File, frames: usize) -> Vec<f32> {
        // Enough decoded (and stretched) for this many device frames.
        let need = self.resampler.input_for(frames) * CHANNELS;
        let mut reads = 0;
        let Some(mut stretch) = self.stretch.take() else {
            while !self.ended && self.samples.len() < need && reads < 64 {
                reads += 1;
                self.decode_next(file);
            }
            return self.resampler.take(&mut self.samples, frames);
        };
        while stretch.ready().len() < need && reads < 64 {
            if self.samples.is_empty() {
                if self.ended {
                    stretch.finish();
                    break;
                }
                reads += 1;
                self.decode_next(file);
            }
            let decoded: Vec<f32> = self.samples.drain(..).collect();
            stretch.push(&decoded);
        }
        let block = self.resampler.take(stretch.ready(), frames);
        self.stretch = Some(stretch);
        block
    }
}

/// A clip's audio tracks in file order, with decoders, mixed at their gains.
struct Tracks {
    file: std::fs::File,
    tracks: Vec<Track>,
    gains: Vec<f32>,
    mixed: Vec<f32>,
}

impl Tracks {
    /// Every track of `path` that can be decoded: one that cannot is left out, and
    /// the others sound.
    fn open(path: &Path, gains: Vec<f32>) -> Result<Self, String> {
        let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let parsed = index(&mut file).map_err(|e| e.to_string())?;
        let mut tracks = Vec::new();
        for (place, info) in parsed.audio.into_iter().enumerate() {
            let decoder = glint_mux::aac::config_from_esds(&info.config)
                .ok_or_else(|| "no AAC configuration".to_owned())
                .and_then(|config| AacDecoder::new(&config, info.rate, info.channels));
            let decoder = match decoder {
                Ok(decoder) => decoder,
                Err(error) => {
                    tracing::warn!(%error, track = place, "a track of the clip is silent");
                    continue;
                }
            };
            tracks.push(Track {
                place,
                info,
                decoder,
                next: 0,
                from: None,
                due: 0,
                lead: 0,
                samples: VecDeque::new(),
                ended: false,
                ramp: Ramp::new(gains.get(place).copied().unwrap_or(1.0)),
                resampler: Resampler::by(1.0),
                stretch: None,
            });
        }
        tracing::info!(
            tracks = tracks.len(),
            names = ?tracks.iter().map(|t| t.info.name.clone()).collect::<Vec<_>>(),
            "clip sound open"
        );
        Ok(Self {
            file,
            tracks,
            gains,
            mixed: Vec::new(),
        })
    }
}

impl Source for Tracks {
    fn gains(&mut self, gains: Vec<f32>) {
        for t in &mut self.tracks {
            if let Some(gain) = gains.get(t.place) {
                t.ramp.set(*gain);
            }
        }
        self.gains = gains;
    }

    fn seek(&mut self, to: Duration, tape: f64, stretch: f64, rate: u32) {
        for t in &mut self.tracks {
            t.seek(to);
            t.ramp = Ramp::new(self.gains.get(t.place).copied().unwrap_or(1.0));
            let step = f64::from(t.info.rate.max(1)) / f64::from(rate.max(1));
            t.resampler = Resampler::by(step * tape);
            t.stretch = (stretch != 1.0).then(|| Stretch::new(stretch));
        }
    }

    fn mix(&mut self, frames: usize) -> &[f32] {
        self.mixed.clear();
        self.mixed.resize(frames * CHANNELS, 0.0);
        for track in &mut self.tracks {
            let block = track.take(&mut self.file, frames);
            mix_into(&mut self.mixed, &block, CHANNELS, &mut track.ramp);
        }
        &self.mixed
    }
}

/// Decodes the first second of each audio track, in the order playback uses, and
/// says how often its left channel crosses zero per second (a tone's pitch,
/// doubled), with its name. For checking track order against a file; plays nothing.
pub fn probe_pitch(path: &Path) -> Result<Vec<(String, usize)>, String> {
    let Tracks {
        mut file,
        mut tracks,
        ..
    } = Tracks::open(path, Vec::new())?;
    let mut out = Vec::new();
    for t in &mut tracks {
        t.seek(Duration::ZERO);
        let want = t.info.rate as usize * CHANNELS;
        while t.samples.len() < want && t.decode_next(&mut file) {}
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

#[cfg(test)]
mod tests {
    use glint_core::audio_ring::AudioRing;
    use glint_core::clock::Timestamp;
    use glint_core::media::{Codec, Color, Packet, StreamInfo};
    use glint_core::ring::{Limits, RingBuffer};
    use glint_encode::audio::{AudioEncoder, PcmEncoder};
    use glint_encode::mf::MfAac;
    use glint_mux::{ClipAudio, nal::join_annex_b, write_clip};

    use super::*;
    use windows::Win32::Media::MediaFoundation::{
        MF_SOURCE_READER_FIRST_AUDIO_STREAM, MFCreateSourceReaderFromURL,
    };

    /// A 2 s clip of a placeholder picture and a half-scale level on each track:
    /// AAC, PCM (which this player does not read), AAC.
    fn clip() -> Vec<u8> {
        clip_heard_from(0)
    }

    /// The same, its sound taken from `first` frames after the picture on, or before.
    fn clip_heard_from(first: i64) -> Vec<u8> {
        const SPS: &[u8] = &[0x67, 66, 0xc0, 40, 0xf4];
        const PPS: &[u8] = &[0x68, 0xce, 0x38, 0x80];
        let at = |frame: i64| {
            let ns = 10_000_000_000 + frame * 1_000_000_000 / 48_000;
            Timestamp::from_nanos(u64::try_from(ns).expect("after the start"))
        };
        let mut video = RingBuffer::new(Limits {
            max_age: Duration::from_secs(60),
            max_bytes: usize::MAX,
        });
        video.begin(StreamInfo {
            codec: Codec::H264,
            width: 64,
            height: 64,
            fps: 10,
            color: Color::default(),
        });
        for i in 0..20 {
            let slice: &[u8] = &[0x65, 0x88, u8::try_from(i).expect("small")];
            video.push(Packet {
                time: at(i * 4_800),
                keyframe: true,
                data: Arc::from(join_annex_b([SPS, PPS, slice])),
            });
        }
        let snap = video.snapshot(Duration::from_secs(2)).expect("pictures");
        let encoders: [Box<dyn AudioEncoder>; 3] = [
            Box::new(MfAac::new(160_000).expect("an encoder")),
            Box::new(PcmEncoder::new()),
            Box::new(MfAac::new(160_000).expect("an encoder")),
        ];
        // A 1 kHz tone, so that it survives the encoder.
        let tone: Vec<f32> = (0..3 * 48_000)
            .flat_map(|i| [(std::f32::consts::TAU * i as f32 / 48.0).sin() * 0.5; 2])
            .collect();
        let cuts: Vec<_> = encoders
            .into_iter()
            .map(|mut encoder| {
                let mut ring = AudioRing::new(Duration::from_secs(60));
                ring.begin(encoder.info(), encoder.silence());
                for packet in encoder.encode(&tone).expect("encodes") {
                    let packet = Packet {
                        time: at(packet.frame + first),
                        keyframe: true,
                        data: Arc::from(packet.data),
                    };
                    ring.push(packet, Arc::from(vec![0u16; 4]));
                }
                ring.cut(snap.packets[0].time, snap.packets[0].time + snap.span)
                    .expect("sound")
            })
            .collect();
        let audio: Vec<_> = cuts
            .iter()
            .map(|cut| ClipAudio {
                cut,
                name: "Test",
                enabled: true,
            })
            .collect();
        let mut out = Vec::new();
        write_clip(&snap, &audio, &mut out).expect("written");
        out
    }

    /// Windows' own reader, and so any player that uses it, gives a clip's sound: where
    /// it begins with the picture, a little before, as nearly always, or after. An edit
    /// list with a length left it out whole.
    #[test]
    fn windows_own_reader_gives_a_clip_s_sound() {
        const AUDIO: u32 = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
        glint_encode::mf::startup().expect("Media Foundation");
        for first in [0, -1_700, 24_000] {
            let name = format!("glint-heard{first}-{}.mp4", std::process::id());
            let path = std::env::temp_dir().join(name);
            std::fs::write(&path, clip_heard_from(first)).expect("written");
            // SAFETY: a reader on this test's own file, its out parameters outliving
            // each call.
            let times: Vec<i64> = unsafe {
                let url = HSTRING::from(path.as_os_str());
                let reader = MFCreateSourceReaderFromURL(&url, None).expect("opens");
                std::iter::from_fn(|| {
                    let (mut flags, mut time, mut sample) = (0, 0, None);
                    reader
                        .ReadSample(
                            AUDIO,
                            0,
                            None,
                            Some(&mut flags),
                            Some(&mut time),
                            Some(&mut sample),
                        )
                        .expect("reads");
                    sample.map(|_| time)
                })
                .collect()
            };
            // Two seconds in packets of 1,024, silent up to where it begins.
            let packets = i64::try_from(times.len()).expect("few");
            let whole = 2 * 48_000;
            assert!(
                (packets * 1_024 - whole).abs() < 3 * 1_024,
                "{first}: {packets} packets"
            );
            assert!(times[0].abs() < 400_000, "{first}: from {}", times[0]);
            std::fs::remove_file(&path).expect("removed");
        }
    }

    /// A cut with nothing taken out, or the end of a dissolve: the player is told to
    /// play from where the sound is already. It goes on; starting again is heard.
    #[test]
    fn being_told_to_play_what_plays_sends_nothing() {
        let (tx, rx) = mpsc::channel();
        let mut sound = Sound {
            tx: Some(tx),
            thread: None,
            latency_ns: Arc::default(),
            clock: SystemClock::new(),
            asked: None,
        };
        let from = Duration::from_secs(3);
        sound.play(from, 1.0, 1.0);
        sound.play(from, 1.0, 1.0);
        assert_eq!(rx.try_iter().count(), 1, "the same place");
        sound.play(from + Duration::from_secs(2), 1.0, 1.0);
        assert_eq!(rx.try_iter().count(), 1, "two seconds taken out");
        sound.play(from + Duration::from_secs(2), 1.0, 2.0);
        assert_eq!(rx.try_iter().count(), 1, "another speed");
        sound.stop();
        sound.play(from + Duration::from_secs(2), 1.0, 2.0);
        assert_eq!(rx.try_iter().count(), 2, "silent since");
    }

    /// The loudest sample of each tenth of a second of `tracks`' mix, from the start.
    fn levels(tracks: &mut Tracks) -> Vec<f32> {
        tracks.seek(Duration::ZERO, 1.0, 1.0, 48_000);
        (0..19)
            .map(|_| tracks.mix(4_800).iter().fold(0.0f32, |m, s| m.max(s.abs())))
            .collect()
    }

    /// One packet that does not decode is silent, and one track that cannot be read
    /// is: the rest of the clip keeps its sound, each track at its own gain.
    #[test]
    fn a_bad_packet_or_track_silences_nothing_else() {
        glint_encode::mf::startup().expect("Media Foundation");
        let dir = std::env::temp_dir().join(format!("glint-sound-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a folder");
        let path = dir.join("clip.mp4");
        std::fs::write(&path, clip()).expect("written");
        // The damaged track alone: it goes on after the bad packet.
        let mut tracks = Tracks::open(&path, vec![1.0, 1.0, 0.0]).expect("opens");
        assert_eq!(tracks.tracks.len(), 2);
        // An empty one: Windows' decoder hides other damage by itself.
        tracks.tracks[0].info.samples[48].size = 0;
        let alone = levels(&mut tracks);
        // Both, the second at half.
        tracks.gains(vec![1.0, 1.0, 0.5]);
        let both = levels(&mut tracks);
        drop(tracks);
        let _ = std::fs::remove_dir_all(&dir);
        eprintln!("  alone {alone:?}\n  both {both:?}");
        for i in (0..9).chain(12..19) {
            assert!((alone[i] - 0.5).abs() < 0.1, "{i}: {alone:?}");
            assert!((both[i] - 0.75).abs() < 0.1, "{i}: {both:?}");
        }
    }

    /// Where a track was started anew, a packet lasts shorter than the sound in it: it is
    /// cut there, and what follows plays when it was heard, not that much later.
    #[test]
    fn a_packet_shorter_than_its_sound_makes_nothing_late() {
        glint_encode::mf::startup().expect("Media Foundation");
        let path = std::env::temp_dir().join(format!("glint-short-{}.mp4", std::process::id()));
        std::fs::write(&path, clip()).expect("written");
        let mut tracks = Tracks::open(&path, vec![1.0, 1.0, 0.0]).expect("opens");
        let mut heard = |first: u32| {
            let info = &mut tracks.tracks[0].info;
            info.skip = 0;
            let mut time = 0;
            for (i, s) in info.samples.iter_mut().enumerate() {
                s.time = time;
                s.duration = if i == 0 { first } else { 1_024 };
                time += u64::from(s.duration);
            }
            tracks.seek(Duration::ZERO, 1.0, 1.0, 48_000);
            tracks.mix(24_000).to_vec()
        };
        let (whole, short) = (heard(1_024), heard(300));
        drop(tracks);
        let _ = std::fs::remove_file(&path);
        // The tone, once the encoder has come up to it.
        let off = |by: usize| {
            let pairs = whole[(2_048 + by) * CHANNELS..]
                .iter()
                .zip(&short[2_048 * CHANNELS..]);
            pairs.fold(0.0f32, |m, (a, b)| m.max((a - b).abs()))
        };
        assert!(off(0) > 0.1, "nothing moved: {}", off(0));
        assert!(off(724) < 0.01, "{}", off(724));
    }
}
