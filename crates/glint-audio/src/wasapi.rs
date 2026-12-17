//! WASAPI shared-mode output for sound cues. One thread owns the device. It
//! blocks on its command channel while silent (no timers, no stream running), starts
//! the stream for a cue, and stops it when the last cue ends. The device opens on the
//! first cue and reopens after it is lost (headphones unplugged).
//!
//! FFI module: `unsafe` is allowed here only. Each block states its invariant.
#![expect(unsafe_code, reason = "FFI: each unsafe block states its invariant")]

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use glint_core::clock::{Clock, Timestamp};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::{
    AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_EVENTCALLBACK, IAudioClient, IAudioRenderClient,
    IMMDeviceEnumerator, MMDeviceEnumerator, WAVEFORMATEX, WAVEFORMATEXTENSIBLE, eConsole, eRender,
};
use windows::Win32::Media::KernelStreaming::{KSDATAFORMAT_SUBTYPE_PCM, WAVE_FORMAT_EXTENSIBLE};
use windows::Win32::Media::Multimedia::{KSDATAFORMAT_SUBTYPE_IEEE_FLOAT, WAVE_FORMAT_IEEE_FLOAT};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};

use crate::{CueBank, CuePlayer, Played};

/// Requested device buffer: short, so a cue starts quickly.
const BUFFER_100NS: i64 = 200_000; // 20 ms

/// Renders the cue bank at a given sample rate.
pub type Render = Box<dyn Fn(u32) -> CueBank + Send>;

enum Command {
    Play(String, Sender<Timestamp>),
}

/// The player handle. Cheap to share; the audio thread ends when it is dropped.
pub struct WasapiPlayer {
    tx: Mutex<Sender<Command>>,
    volume: Arc<AtomicU32>,
}

impl WasapiPlayer {
    /// Starts the audio thread. `render` is called with the device's sample rate the
    /// first time a device opens, and again if a new device has another rate.
    pub fn start(clock: Arc<dyn Clock>, volume: f32, render: Render) -> Self {
        let (tx, rx) = mpsc::channel();
        let shared = Arc::new(AtomicU32::new(volume.clamp(0.0, 1.0).to_bits()));
        let thread_volume = Arc::clone(&shared);
        let spawned = std::thread::Builder::new()
            .name("glint-cues".into())
            .spawn(move || run(&rx, &*clock, &thread_volume, &render));
        if let Err(error) = spawned {
            tracing::error!(%error, "cue thread did not start; cues are silent");
        }
        Self {
            tx: Mutex::new(tx),
            volume: shared,
        }
    }
}

impl CuePlayer for WasapiPlayer {
    fn play(&self, cue: &str) -> Played {
        let (tx, played) = Played::channel();
        let sent = self
            .tx
            .lock()
            .map(|sender| sender.send(Command::Play(cue.to_owned(), tx)).is_ok())
            .unwrap_or(false);
        if sent { played } else { Played::never() }
    }

    fn set_volume(&self, volume: f32) {
        self.volume
            .store(volume.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
    }
}

struct Voice {
    samples: Arc<[f32]>,
    pos: usize,
    started: Option<Sender<Timestamp>>,
}

struct Device {
    client: IAudioClient,
    render: IAudioRenderClient,
    event: HANDLE,
    rate: u32,
    channels: usize,
    float: bool,
    buffer_frames: u32,
    latency: Duration,
}

impl Drop for Device {
    fn drop(&mut self) {
        // SAFETY: the event was created by `open` and is closed once.
        unsafe {
            let _ = self.client.Stop();
            let _ = CloseHandle(self.event);
        }
    }
}

fn run(rx: &Receiver<Command>, clock: &dyn Clock, volume: &AtomicU32, render: &Render) {
    // SAFETY: initializes COM for this thread, which lives until the player is dropped.
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let mut device: Option<Device> = None;
    let mut bank = CueBank::new();
    let mut bank_rate = 0;
    let mut voices: Vec<Voice> = Vec::new();
    // Idle: block until a cue is asked for.
    while let Ok(command) = rx.recv() {
        if device.is_none() {
            match open() {
                Ok(d) => device = Some(d),
                Err(error) => {
                    tracing::warn!(%error, "no audio output; cue skipped");
                    continue;
                }
            }
        }
        let Some(dev) = device.as_ref() else {
            continue;
        };
        if bank_rate != dev.rate {
            bank = render(dev.rate);
            bank_rate = dev.rate;
        }
        add(&mut voices, &bank, command);
        if let Err(error) = play(dev, rx, &bank, &mut voices, clock, volume) {
            tracing::warn!(%error, "audio device lost; reopening on the next cue");
            device = None;
            voices.clear();
        }
    }
}

fn add(voices: &mut Vec<Voice>, bank: &CueBank, command: Command) {
    let Command::Play(name, started) = command;
    if let Some(samples) = bank.get(&name) {
        voices.push(Voice {
            samples: Arc::clone(samples),
            pos: 0,
            started: Some(started),
        });
    } else {
        tracing::warn!(cue = %name, "unknown cue");
    }
}

/// Runs the stream until every voice has played out.
fn play(
    dev: &Device,
    rx: &Receiver<Command>,
    bank: &CueBank,
    voices: &mut Vec<Voice>,
    clock: &dyn Clock,
    volume: &AtomicU32,
) -> windows::core::Result<()> {
    // SAFETY: the client is initialized; Start on a stopped stream is valid.
    unsafe { dev.client.Start() }?;
    let result = (|| loop {
        while let Ok(command) = rx.try_recv() {
            add(voices, bank, command);
        }
        // SAFETY: plain query on a running stream.
        let padding = unsafe { dev.client.GetCurrentPadding() }?;
        let free = dev.buffer_frames.saturating_sub(padding);
        if free > 0 && !voices.is_empty() {
            let gain = f32::from_bits(volume.load(Ordering::Relaxed));
            // SAFETY: GetBuffer returns `free` frames of the mix format, writable until
            // ReleaseBuffer; the slice covers exactly that.
            unsafe {
                let data = dev.render.GetBuffer(free)?;
                let samples = free as usize * dev.channels;
                if dev.float {
                    let out = std::slice::from_raw_parts_mut(data.cast::<f32>(), samples);
                    mix(voices, out, dev.channels, gain, |s| s);
                } else {
                    let out = std::slice::from_raw_parts_mut(data.cast::<i16>(), samples);
                    mix(voices, out, dev.channels, gain, |s| (s * 32767.0) as i16);
                }
                dev.render.ReleaseBuffer(free, 0)?;
            }
            // Audible once what was already queued has played, plus device latency.
            let queued = Duration::from_secs_f64(f64::from(padding) / f64::from(dev.rate));
            let audible = clock.now() + queued + dev.latency;
            for voice in voices.iter_mut() {
                if let Some(started) = voice.started.take() {
                    let _ = started.send(audible);
                }
            }
            voices.retain(|v| v.pos < v.samples.len());
        }
        if voices.is_empty() && padding == 0 {
            return Ok(());
        }
        // SAFETY: waits on our own event with a timeout.
        let _ = unsafe { WaitForSingleObject(dev.event, 50) } == WAIT_OBJECT_0;
    })();
    // SAFETY: stopping and resetting a started stream is valid in any state.
    unsafe {
        let _ = dev.client.Stop();
        let _ = dev.client.Reset();
    }
    result
}

/// Adds every voice into `out` (interleaved frames), the same sample on each channel.
fn mix<T: Copy + Default>(
    voices: &mut [Voice],
    out: &mut [T],
    channels: usize,
    gain: f32,
    convert: impl Fn(f32) -> T,
) {
    for frame in out.chunks_mut(channels) {
        let mut sum = 0.0f32;
        for voice in voices.iter_mut() {
            if let Some(s) = voice.samples.get(voice.pos) {
                sum += s;
                voice.pos += 1;
            }
        }
        let value = convert((sum * gain).clamp(-1.0, 1.0));
        frame.fill(value);
    }
}

/// Opens the default output once and describes it, like `48000 Hz, 2 ch, float32`,
/// for `glint doctor`. Plays nothing.
pub fn probe() -> Result<String, String> {
    // SAFETY: initializes COM for the calling thread; repeated calls are harmless.
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let device = open().map_err(|e| e.to_string())?;
    Ok(format!(
        "{} Hz, {} ch, {}, {:.1} ms latency",
        device.rate,
        device.channels,
        if device.float { "float32" } else { "int16" },
        device.latency.as_secs_f64() * 1000.0
    ))
}

fn open() -> windows::core::Result<Device> {
    // SAFETY: standard WASAPI setup on a COM-initialized thread. The mix format is
    // read, used for Initialize, then freed once.
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let endpoint = enumerator.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let client: IAudioClient = endpoint.Activate(CLSCTX_ALL, None)?;
        let format = client.GetMixFormat()?;
        let (rate, channels, float) = describe(&*format);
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
        if float.is_none() {
            return Err(windows::core::Error::new(
                windows::Win32::Foundation::E_NOTIMPL,
                "mix format is neither float32 nor int16",
            ));
        }
        let event = CreateEventW(None, false, false, None)?;
        client.SetEventHandle(event)?;
        let render: IAudioRenderClient = client.GetService()?;
        let buffer_frames = client.GetBufferSize()?;
        let latency = Duration::from_nanos(
            u64::try_from(client.GetStreamLatency().unwrap_or(0)).unwrap_or(0) * 100,
        );
        tracing::info!(rate, channels, buffer_frames, ?latency, "audio output open");
        Ok(Device {
            client,
            render,
            event,
            rate,
            channels: usize::from(channels),
            float: float == Some(true),
            buffer_frames,
            latency,
        })
    }
}

/// Rate, channels, and whether samples are float32 (`Some(true)`), int16
/// (`Some(false)`) or something this player does not write (`None`).
///
/// # Safety
/// `format` must point at a valid `WAVEFORMATEX`, extended when its tag says so.
unsafe fn describe(format: *const WAVEFORMATEX) -> (u32, u16, Option<bool>) {
    // SAFETY: guaranteed by the caller.
    let f = unsafe { *format };
    let tag = u32::from(f.wFormatTag);
    let sub = if tag == WAVE_FORMAT_EXTENSIBLE {
        // SAFETY: the tag says the structure is extensible.
        Some(unsafe { (*format.cast::<WAVEFORMATEXTENSIBLE>()).SubFormat })
    } else {
        None
    };
    let is_float = tag == WAVE_FORMAT_IEEE_FLOAT || sub == Some(KSDATAFORMAT_SUBTYPE_IEEE_FLOAT);
    let is_pcm = tag == 1 || sub == Some(KSDATAFORMAT_SUBTYPE_PCM);
    let kind = match (is_float, is_pcm, f.wBitsPerSample) {
        (true, _, 32) => Some(true),
        (_, true, 16) => Some(false),
        _ => None,
    };
    (f.nSamplesPerSec, f.nChannels, kind)
}

#[cfg(test)]
mod tests {
    use super::{Voice, mix};
    use std::sync::Arc;

    #[test]
    fn mixes_voices_into_every_channel_and_clamps() {
        let mut voices = vec![
            Voice {
                samples: Arc::from(vec![0.5f32, 0.5, 0.5]),
                pos: 0,
                started: None,
            },
            Voice {
                samples: Arc::from(vec![0.75f32]),
                pos: 0,
                started: None,
            },
        ];
        let mut out = [0.0f32; 6];
        mix(&mut voices, &mut out, 2, 1.0, |s| s);
        assert_eq!(out, [1.0, 1.0, 0.5, 0.5, 0.5, 0.5]);
    }
}
