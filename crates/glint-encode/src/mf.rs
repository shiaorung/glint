//! AAC-LC through the Windows Media Foundation encoder: the master format in,
//! raw AAC frames out, 1024 frames each.
//!
//! Output `k` carries input frames `k * 1024` on, minus [`AAC_DELAY`] (measured: 0),
//! so each packet's frame is exact; a clip starts one packet early for the overlap AAC
//! carries between packets, and its edit list skips that packet.
//!
//! FFI module: `unsafe` is allowed here only. Each block states its invariant.
#![expect(unsafe_code, reason = "FFI: each unsafe block states its invariant")]

use std::sync::{Arc, OnceLock};

use glint_core::audio::{CHANNELS, RATE};
use glint_core::media::{AudioCodec, AudioInfo};
use windows::Win32::Media::MediaFoundation::{
    IMFMediaType, IMFSample, IMFTransform, MF_E_TRANSFORM_NEED_MORE_INPUT, MF_MT_AAC_PAYLOAD_TYPE,
    MF_MT_AUDIO_AVG_BYTES_PER_SECOND, MF_MT_AUDIO_BITS_PER_SAMPLE, MF_MT_AUDIO_NUM_CHANNELS,
    MF_MT_AUDIO_SAMPLES_PER_SECOND, MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE, MF_VERSION, MFAudioFormat_AAC,
    MFAudioFormat_PCM, MFCreateMediaType, MFCreateMemoryBuffer, MFCreateSample, MFMediaType_Audio,
    MFSTARTUP_FULL, MFStartup, MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, MFT_OUTPUT_DATA_BUFFER,
    MFT_OUTPUT_STREAM_PROVIDES_SAMPLES,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
};

use crate::EncodeError;
use crate::audio::{AudioEncoder, AudioPacket};

/// The in-box Microsoft AAC encoder (`CLSID_AACMFTEncoder` in `wmcodecdsp.h`).
const CLSID_AAC_ENCODER: windows::core::GUID =
    windows::core::GUID::from_u128(0x93af0c51_2275_45d2_a35b_f2ba21caed00);

/// Frames the Media Foundation AAC encoder delays its output by. Measured with the
/// `aac_delay` example through ffmpeg: clicks land on their exact frame at 0, and
/// 1024 frames early at 1024.
pub const AAC_DELAY: i64 = 0;

fn fail(what: &str, e: &windows::core::Error) -> EncodeError {
    EncodeError::Backend(format!("{what}: {e}"))
}

/// COM on this thread, and Media Foundation once per process. Every thread that
/// uses Media Foundation calls it first.
pub fn startup() -> Result<(), EncodeError> {
    // SAFETY: joins this thread to the MTA; already joined is fine. Every thread
    // that touches Media Foundation needs it.
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    started()
}

/// Media Foundation, started once for the process's life, for a thread that has
/// joined COM itself.
pub fn started() -> Result<(), EncodeError> {
    static STARTED: OnceLock<Result<(), String>> = OnceLock::new();
    STARTED
        .get_or_init(|| {
            glint_core::paths::media_foundation()?;
            // SAFETY: starts Media Foundation for the process's life. It is there: a
            // packaged Glint loads it at this call.
            unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL).map_err(|e| e.to_string()) }
        })
        .clone()
        .map_err(|e| EncodeError::Backend(format!("Media Foundation: {e}")))
}

/// The AAC encoder.
pub struct MfAac {
    transform: IMFTransform,
    info: AudioInfo,
    pending: Vec<f32>,
    fed: u64,
    produced: i64,
    silence: Arc<[u8]>,
}

// SAFETY: the transform is created and used on the track's thread only; Media
// Foundation transforms are free-threaded COM objects in the MTA.
unsafe impl Send for MfAac {}

fn audio_type(
    subtype: &windows::core::GUID,
    bitrate: Option<u32>,
) -> Result<IMFMediaType, EncodeError> {
    // SAFETY: a fresh media type, attributes set by value.
    unsafe {
        let t = MFCreateMediaType().map_err(|e| fail("media type", &e))?;
        let set = |key, value: u32| t.SetUINT32(key, value);
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)
            .and_then(|()| t.SetGUID(&MF_MT_SUBTYPE, subtype))
            .and_then(|()| set(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16))
            .and_then(|()| set(&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE))
            .and_then(|()| set(&MF_MT_AUDIO_NUM_CHANNELS, CHANNELS as u32))
            .map_err(|e| fail("media type", &e))?;
        if let Some(bitrate) = bitrate {
            set(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, bitrate / 8)
                .and_then(|()| set(&MF_MT_AAC_PAYLOAD_TYPE, 0))
                .map_err(|e| fail("AAC type", &e))?;
        }
        Ok(t)
    }
}

impl MfAac {
    /// An encoder at `bitrate` bit/s: 96, 128, 160 or 192 kbit/s.
    pub fn new(bitrate: u32) -> Result<Self, EncodeError> {
        let mut encoder = Self::open(bitrate)?;
        // One packet of encoded silence from a separate encoder, past its priming.
        let mut quiet = Self::open(bitrate)?;
        let zeros = vec![0.0f32; 4 * AudioInfo::PACKET_FRAMES as usize * CHANNELS];
        let packets = quiet.encode(&zeros)?;
        encoder.silence = packets
            .last()
            .map(|p| Arc::from(p.data.as_slice()))
            .ok_or_else(|| EncodeError::Backend("no silence packet".into()))?;
        Ok(encoder)
    }

    fn open(bitrate: u32) -> Result<Self, EncodeError> {
        startup()?;
        // SAFETY: creates the in-box AAC encoder; the output type is set before the
        // input type, as the encoder requires.
        let transform = unsafe {
            let transform: IMFTransform =
                CoCreateInstance(&CLSID_AAC_ENCODER, None, CLSCTX_INPROC_SERVER)
                    .map_err(|e| fail("AAC encoder", &e))?;
            transform
                .SetOutputType(0, &audio_type(&MFAudioFormat_AAC, Some(bitrate))?, 0)
                .map_err(|e| fail("AAC output type", &e))?;
            transform
                .SetInputType(0, &audio_type(&MFAudioFormat_PCM, None)?, 0)
                .map_err(|e| fail("AAC input type", &e))?;
            transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)
                .map_err(|e| fail("begin streaming", &e))?;
            transform
        };
        Ok(Self {
            transform,
            info: AudioInfo {
                codec: AudioCodec::Aac,
                rate: RATE,
                channels: CHANNELS as u16,
                bitrate,
            },
            pending: Vec::new(),
            fed: 0,
            produced: 0,
            silence: Arc::from(Vec::new()),
        })
    }

    /// Feeds one block of 16-bit PCM.
    fn feed(&mut self, samples: &[f32]) -> Result<(), EncodeError> {
        let bytes: Vec<u8> = samples
            .iter()
            .flat_map(|s| ((s.clamp(-1.0, 1.0) * 32767.0).round() as i16).to_le_bytes())
            .collect();
        let frames = (samples.len() / CHANNELS) as u64;
        // A buffer's length is a u32: one that wrapped would be too small to fill.
        let length = u32::try_from(bytes.len())
            .map_err(|_| EncodeError::Backend(format!("{} bytes at once", bytes.len())))?;
        // SAFETY: the buffer is sized for `bytes`, filled while locked, unlocked
        // before the sample is handed to the encoder.
        unsafe {
            let buffer = MFCreateMemoryBuffer(length).map_err(|e| fail("buffer", &e))?;
            let mut ptr = std::ptr::null_mut();
            buffer
                .Lock(&mut ptr, None, None)
                .map_err(|e| fail("lock", &e))?;
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
            let _ = buffer.Unlock();
            buffer
                .SetCurrentLength(length)
                .map_err(|e| fail("length", &e))?;
            let sample = MFCreateSample().map_err(|e| fail("sample", &e))?;
            sample
                .AddBuffer(&buffer)
                .map_err(|e| fail("add buffer", &e))?;
            let hns = |f: u64| i64::try_from(f * 10_000_000 / u64::from(RATE)).unwrap_or(0);
            let _ = sample.SetSampleTime(hns(self.fed));
            let _ = sample.SetSampleDuration(hns(frames));
            self.transform
                .ProcessInput(0, &sample, 0)
                .map_err(|e| fail("encode", &e))?;
        }
        self.fed += frames;
        Ok(())
    }

    /// Every packet the encoder has ready.
    fn drain(&mut self) -> Result<Vec<AudioPacket>, EncodeError> {
        let mut out = Vec::new();
        loop {
            // SAFETY: an output sample of the size the encoder asks for is provided
            // when the encoder does not provide its own; the result is copied out
            // while locked.
            let data = unsafe {
                let info = self
                    .transform
                    .GetOutputStreamInfo(0)
                    .map_err(|e| fail("output info", &e))?;
                let provides = info.dwFlags & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32) != 0;
                let sample: Option<IMFSample> = if provides {
                    None
                } else {
                    let sample = MFCreateSample().map_err(|e| fail("sample", &e))?;
                    let buffer = MFCreateMemoryBuffer(info.cbSize.max(8192))
                        .map_err(|e| fail("buffer", &e))?;
                    sample
                        .AddBuffer(&buffer)
                        .map_err(|e| fail("add buffer", &e))?;
                    Some(sample)
                };
                let mut buffers = [MFT_OUTPUT_DATA_BUFFER {
                    dwStreamID: 0,
                    pSample: std::mem::ManuallyDrop::new(sample),
                    dwStatus: 0,
                    pEvents: std::mem::ManuallyDrop::new(None),
                }];
                let mut status = 0u32;
                let result = self.transform.ProcessOutput(0, &mut buffers, &mut status);
                let sample = std::mem::ManuallyDrop::take(&mut buffers[0].pSample);
                let _ = std::mem::ManuallyDrop::take(&mut buffers[0].pEvents);
                match result {
                    Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => break,
                    Err(e) => return Err(fail("encode output", &e)),
                    Ok(()) => {}
                }
                let Some(sample) = sample else {
                    break;
                };
                let buffer = sample
                    .ConvertToContiguousBuffer()
                    .map_err(|e| fail("output buffer", &e))?;
                let mut ptr = std::ptr::null_mut();
                let mut len = 0u32;
                buffer
                    .Lock(&mut ptr, None, Some(&mut len))
                    .map_err(|e| fail("lock", &e))?;
                let data = std::slice::from_raw_parts(ptr, len as usize).to_vec();
                let _ = buffer.Unlock();
                data
            };
            if data.is_empty() {
                continue;
            }
            out.push(AudioPacket {
                frame: self.produced * i64::from(AudioInfo::PACKET_FRAMES) - AAC_DELAY,
                data,
            });
            self.produced += 1;
        }
        Ok(out)
    }
}

impl AudioEncoder for MfAac {
    fn info(&self) -> AudioInfo {
        self.info
    }

    fn backend(&self) -> String {
        "Media Foundation AAC".into()
    }

    fn silence(&self) -> Arc<[u8]> {
        Arc::clone(&self.silence)
    }

    fn encode(&mut self, samples: &[f32]) -> Result<Vec<AudioPacket>, EncodeError> {
        // Whole packets in, so the encoder never waits on a partial frame.
        self.pending.extend_from_slice(samples);
        let per = AudioInfo::PACKET_FRAMES as usize * CHANNELS;
        let whole = self.pending.len() / per * per;
        if whole == 0 {
            return Ok(Vec::new());
        }
        let block: Vec<f32> = self.pending.drain(..whole).collect();
        self.feed(&block)?;
        self.drain()
    }
}
