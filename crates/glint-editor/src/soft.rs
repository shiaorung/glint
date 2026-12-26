//! The software backend (any OS): the software H.264 codec, cropping on the CPU
//! and the PCM test codec. Tests and the self-test export with it.
//!
//! Also builds synthetic clips in which every frame and every audio sample says
//! where it came from: frames carry their index as a pattern of blocks, and each
//! audio sample its frame number. So a test can check an export is cut to the
//! frame and to the sample.

use std::io::{Read, Seek};
use std::sync::Arc;
use std::time::Duration;

use glint_core::audio_ring::AudioRing;
use glint_core::clock::Timestamp;
use glint_core::media::{AudioCodec, AudioInfo, Bgra, Codec, Packet};
use glint_core::ring::{Limits, RingBuffer};
use glint_encode::audio::{AudioEncoder, PcmEncoder};
use glint_encode::software::{SoftwareDecoder, SoftwareH264};
use glint_encode::{Encoder, Settings};
use glint_mux::mp4::{AudioTrack, File};
use glint_mux::nal::split_sample;
use glint_mux::{ClipAudio, write_clip};

use crate::export::{AudioDecode, Backend, Each, ExportError, Mixer, read_sample};

/// Exports with the software codec from a clip it can read.
pub struct SoftBackend<R> {
    video: File,
    data: R,
}

impl<R: Read + Seek> SoftBackend<R> {
    /// A backend for the picture file indexed as `video`, read from `data`.
    pub fn new(video: File, data: R) -> Self {
        Self { video, data }
    }
}

/// `picture` cut to `crop` (left, top, width, height).
pub fn crop(picture: &Bgra, crop: Option<(u32, u32, u32, u32)>) -> Bgra {
    let Some((x, y, w, h)) = crop else {
        return picture.clone();
    };
    let mut data = Vec::with_capacity((w * h * 4) as usize);
    for row in y..y + h {
        let at = ((row * picture.width + x) * 4) as usize;
        data.extend_from_slice(&picture.data[at..at + (w * 4) as usize]);
    }
    Bgra {
        width: w,
        height: h,
        data: Arc::from(data),
    }
}

/// `image` mixed toward `with` (`None`: black) by `weight`, 0 to 1, channel by
/// channel. Opaque. Pictures of different sizes mix with black.
pub fn blend(image: &Bgra, with: Option<&Bgra>, weight: f32) -> Bgra {
    let w = (weight.clamp(0.0, 1.0) * 256.0).round() as u32;
    let with = with.filter(|o| (o.width, o.height) == (image.width, image.height));
    let mut data = Vec::with_capacity(image.data.len());
    match with {
        Some(other) => {
            for (a, b) in image.data.chunks(4).zip(other.data.chunks(4)) {
                for c in 0..3 {
                    let v = (u32::from(a[c]) * (256 - w) + u32::from(b[c]) * w + 128) >> 8;
                    data.push(v as u8);
                }
                data.push(255);
            }
        }
        None => {
            for a in image.data.chunks(4) {
                for &v in &a[..3] {
                    data.push(((u32::from(v) * (256 - w) + 128) >> 8) as u8);
                }
                data.push(255);
            }
        }
    }
    Bgra {
        width: image.width,
        height: image.height,
        data: Arc::from(data),
    }
}

/// `image` with each of `over` laid on it: straight-alpha pictures, each
/// at its top left in px, as much of each as it says. Opaque. What falls outside
/// the frame is cut off.
pub fn overlay(image: &Bgra, over: &[crate::export::Over<'_>]) -> Bgra {
    let mut data = image.data.to_vec();
    let (w, h) = (image.width as i64, image.height as i64);
    for (picture, (left, top), shown) in over {
        let shown = shown.clamp(0.0, 1.0);
        for y in 0..i64::from(picture.height) {
            let fy = i64::from(*top) + y;
            if !(0..h).contains(&fy) {
                continue;
            }
            for x in 0..i64::from(picture.width) {
                let fx = i64::from(*left) + x;
                if !(0..w).contains(&fx) {
                    continue;
                }
                let s = ((y * i64::from(picture.width) + x) * 4) as usize;
                let src = &picture.data[s..s + 4];
                let a = (f32::from(src[3]) / 255.0 * shown * 256.0).round() as u32;
                if a == 0 {
                    continue;
                }
                let d = ((fy * w + fx) * 4) as usize;
                for c in 0..3 {
                    let v = (u32::from(data[d + c]) * (256 - a) + u32::from(src[c]) * a + 128) >> 8;
                    data[d + c] = v as u8;
                }
                data[d + 3] = 255;
            }
        }
    }
    Bgra {
        width: image.width,
        height: image.height,
        data: Arc::from(data),
    }
}

/// Mixes pictures in memory.
#[derive(Debug, Default)]
pub struct SoftMixer {
    held: Vec<Option<Bgra>>,
}

impl Mixer<Bgra> for SoftMixer {
    fn hold(&mut self, slot: usize, image: &Bgra) -> Result<(), ExportError> {
        if self.held.len() <= slot {
            self.held.resize(slot + 1, None);
        }
        self.held[slot] = Some(image.clone());
        Ok(())
    }

    fn mix(&mut self, image: &Bgra, with: Option<usize>, weight: f32) -> Result<Bgra, ExportError> {
        let other = with.and_then(|s| self.held.get(s)).and_then(Option::as_ref);
        Ok(blend(image, other, weight))
    }

    fn overlay(
        &mut self,
        image: &Bgra,
        over: &[crate::export::Over<'_>],
    ) -> Result<Bgra, ExportError> {
        Ok(overlay(image, over))
    }
}

impl<R: Read + Seek> Backend for SoftBackend<R> {
    type Image = Bgra;
    type Encoder = SoftwareH264;
    type Mixer = SoftMixer;

    fn pictures(
        &mut self,
        from: usize,
        to: usize,
        crop_to: Option<(u32, u32, u32, u32)>,
        size: (u32, u32),
        each: &mut Each<'_, Bgra>,
    ) -> Result<(), ExportError> {
        let mut decoder = SoftwareDecoder::new(self.video.track.width, self.video.track.height)
            .with_color(glint_core::media::Color::from_codes(self.video.track.color));
        let samples = &self.video.samples;
        let key = (0..=from.min(samples.len().saturating_sub(1)))
            .rev()
            .find(|&k| samples[k].sync)
            .unwrap_or(0);
        for i in key..to.min(self.video.samples.len()) {
            let bytes = read_sample(&mut self.data, &self.video.samples[i])?;
            let picture = decoder
                .decode(split_sample(&bytes))
                .map_err(|e| ExportError::Decode(e.to_string()))?
                .ok_or_else(|| ExportError::Decode(format!("sample {i} has no picture")))?;
            if i >= from {
                each(i, &crop(&picture, crop_to).resized(size.0, size.1))?;
            }
        }
        Ok(())
    }

    fn black(&mut self, size: (u32, u32)) -> Result<Bgra, ExportError> {
        let mut data = vec![0u8; (size.0 * size.1 * 4) as usize];
        for px in data.chunks_mut(4) {
            px[3] = 255;
        }
        Ok(Bgra {
            width: size.0,
            height: size.1,
            data: Arc::from(data),
        })
    }

    fn encoder(&mut self, settings: Settings) -> Result<SoftwareH264, ExportError> {
        Ok(SoftwareH264::new(settings)?)
    }

    fn mixer(&mut self, _size: (u32, u32)) -> Result<SoftMixer, ExportError> {
        Ok(SoftMixer::default())
    }

    fn thumbnail(
        &mut self,
        from: usize,
        at: usize,
        crop_to: Option<(u32, u32, u32, u32)>,
    ) -> Result<Option<Bgra>, ExportError> {
        let mut last = None;
        let (fw, fh) = (self.video.track.width, self.video.track.height);
        let (_, _, w, h) = crop_to.unwrap_or((0, 0, fw, fh));
        self.pictures(from, at + 1, crop_to, (w, h), &mut |_, p| {
            last = Some(p.clone());
            Ok(())
        })?;
        Ok(last)
    }

    fn audio_decoder(&mut self, track: &AudioTrack) -> Result<Box<dyn AudioDecode>, ExportError> {
        match track.codec {
            AudioCodec::Pcm => Ok(Box::new(PcmDecoder {
                channels: usize::from(track.channels.max(1)),
            })),
            AudioCodec::Aac => Err(ExportError::Unsupported(
                "AAC sound needs the Windows backend".into(),
            )),
        }
    }

    fn audio_encoder(&mut self) -> Result<Box<dyn AudioEncoder>, ExportError> {
        Ok(Box::new(PcmEncoder::new()))
    }
}

/// 16-bit little-endian PCM to interleaved stereo float.
struct PcmDecoder {
    channels: usize,
}

impl AudioDecode for PcmDecoder {
    fn decode(&mut self, packet: &[u8]) -> Result<Vec<f32>, ExportError> {
        let values: Vec<f32> = packet
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| f32::from(i16::from_le_bytes(*b)) / 32767.0)
            .collect();
        Ok(match self.channels {
            2 => values,
            1 => values.iter().flat_map(|v| [*v, *v]).collect(),
            n => values.chunks(n).flat_map(|f| [f[0], f[1]]).collect(),
        })
    }
}

// ---- synthetic clips ----------------------------------------------------------------

/// Side of a pattern block, pixels.
pub const BLOCK: u32 = 16;
/// Bits a frame pattern carries.
pub const BITS: u32 = 12;

/// Frame `index` of a synthetic clip: a grid of blocks, black or white for the
/// index's bits (block `b` carries bit `b % BITS`), so any part of the picture
/// a few blocks wide still tells which frame it is.
pub fn pattern(index: u32, size: (u32, u32)) -> Bgra {
    let (w, h) = size;
    let columns = w.div_ceil(BLOCK);
    let mut data = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let block = (y / BLOCK) * columns + x / BLOCK;
            let on = (index >> (block % BITS)) & 1 == 1;
            let v = if on { 235 } else { 20 };
            let at = ((y * w + x) * 4) as usize;
            data[at..at + 4].copy_from_slice(&[v, v, v, 255]);
        }
    }
    Bgra {
        width: w,
        height: h,
        data: Arc::from(data),
    }
}

/// Which frame a picture of a synthetic clip shows. `origin` is where the
/// picture's top-left sits in the clip's frame (a crop's offset), `size` the
/// clip's frame size. `None` if the picture shows too little, or is black.
pub fn read_pattern(picture: &Bgra, origin: (u32, u32), size: (u32, u32)) -> Option<u32> {
    let columns = size.0.div_ceil(BLOCK);
    let mut bits = [None::<bool>; BITS as usize];
    for by in 0..size.1.div_ceil(BLOCK) {
        for bx in 0..columns {
            // The block's centre, in the picture.
            let (cx, cy) = (bx * BLOCK + BLOCK / 2, by * BLOCK + BLOCK / 2);
            if cx < origin.0 + 2 || cy < origin.1 + 2 {
                continue;
            }
            let (px, py) = (cx - origin.0, cy - origin.1);
            if px + 2 >= picture.width || py + 2 >= picture.height {
                continue;
            }
            let v = picture.pixel(px, py)[1];
            let bit = ((by * columns + bx) % BITS) as usize;
            bits[bit] = Some(v > 128);
        }
    }
    let mut index = 0;
    let mut any = false;
    for (b, bit) in bits.iter().enumerate() {
        let on = (*bit)?;
        any |= on;
        index |= u32::from(on) << b;
    }
    let black = picture.pixel(picture.width / 2, picture.height / 2)[1] < 8;
    (!(black && !any)).then_some(index)
}

/// Audio sample values of a synthetic clip: track `track`, frame `frame` (48 kHz,
/// from the clip's first video frame) is left `frame % 32000`, right
/// `frame / 32000 + 100 * (track + 1)`, as 16-bit values.
pub fn audio_value(track: usize, frame: u64) -> (i16, i16) {
    (
        (frame % 32_000) as i16,
        (frame / 32_000 + 100 * (track as u64 + 1)) as i16,
    )
}

/// The track and frame a synthetic audio sample came from.
pub fn read_audio(left: i16, right: i16) -> Option<(usize, u64)> {
    let track = usize::try_from(right / 100).ok()?.checked_sub(1)?;
    let frame = u64::try_from(right % 100).ok()? * 32_000 + u64::try_from(left).ok()?;
    Some((track, frame))
}

/// What a synthetic clip is like.
#[derive(Clone, Copy, Debug)]
pub struct Synthetic {
    /// Frames.
    pub frames: u32,
    /// Frames per second.
    pub fps: u32,
    /// Frames from one keyframe to the next.
    pub gop: u32,
    /// Picture size.
    pub size: (u32, u32),
    /// PCM audio tracks.
    pub tracks: usize,
    /// How its pictures' color is coded.
    pub color: glint_core::media::Color,
}

/// When a synthetic clip's first frame is, on the capture clock.
pub(crate) const SYNTHETIC_START: Timestamp = Timestamp::from_nanos(1_000_000_000);

/// A synthetic clip's frames as the replay buffer holds them: software H.264,
/// frame `i` showing [`pattern`]`(i)` at [`SYNTHETIC_START`] plus `i` frames.
pub(crate) fn synthetic_frames(spec: Synthetic) -> glint_core::ring::Snapshot {
    let start = SYNTHETIC_START;
    let frame_ns = 1_000_000_000 / u64::from(spec.fps.max(1));
    let settings = Settings {
        codec: Codec::H264,
        rate_control: glint_core::media::RateControl::Cqp,
        bitrate: 0,
        peak: 0,
        depth: None,
        color: spec.color,
        qp: 0,
        fps: spec.fps,
        gop_frames: spec.gop,
        width: spec.size.0,
        height: spec.size.1,
    };
    let mut encoder = SoftwareH264::new(settings).expect("software encoder");
    let mut ring = RingBuffer::new(Limits {
        max_age: Duration::from_secs(3600),
        max_bytes: usize::MAX,
    });
    ring.begin(settings.stream());
    for i in 0..spec.frames {
        let time = Timestamp::from_nanos(start.as_nanos() + u64::from(i) * frame_ns);
        encoder
            .encode(&pattern(i, spec.size), time, i % spec.gop.max(1) == 0)
            .expect("encode");
        while let Some(p) = encoder.receive().expect("receive") {
            ring.push(p);
        }
    }
    ring.snapshot(Duration::from_secs(3600)).expect("frames")
}

/// A synthetic clip, written the way the service writes clips: software H.264
/// frames through the replay buffer, PCM tracks through the audio ring, muxed by
/// the clip writer.
pub fn synthetic_clip(spec: Synthetic) -> Vec<u8> {
    let snapshot = synthetic_frames(spec);
    let start = SYNTHETIC_START;
    let frame_ns = 1_000_000_000 / u64::from(spec.fps.max(1));
    let end = Timestamp::from_nanos(start.as_nanos() + u64::from(spec.frames) * frame_ns);
    let info = AudioInfo {
        codec: AudioCodec::Pcm,
        rate: 48_000,
        channels: 2,
        bitrate: 0,
    };
    let cuts: Vec<_> = (0..spec.tracks)
        .map(|track| {
            let mut audio = AudioRing::new(Duration::from_secs(3600));
            audio.begin(info, Arc::from(vec![0u8; 4096]));
            let total = u64::from(spec.frames) * 48_000 / u64::from(spec.fps.max(1)) + 4096;
            for k in 0..total.div_ceil(1024) {
                let mut data = Vec::with_capacity(4096);
                for n in 0..1024 {
                    let (l, r) = audio_value(track, k * 1024 + n);
                    data.extend_from_slice(&l.to_le_bytes());
                    data.extend_from_slice(&r.to_le_bytes());
                }
                let time =
                    Timestamp::from_nanos(start.as_nanos() + k * 1024 * 1_000_000_000 / 48_000);
                audio.push(
                    Packet {
                        time,
                        keyframe: true,
                        data: Arc::from(data),
                    },
                    Arc::from(vec![0u16; 4]),
                );
            }
            audio.cut(start, end).expect("audio cut")
        })
        .collect();
    let names = ["Game", "Mic", "App", "App 2"];
    let audio: Vec<ClipAudio<'_>> = cuts
        .iter()
        .enumerate()
        .map(|(i, cut)| ClipAudio {
            cut,
            name: names[i % names.len()],
            enabled: i == 0,
        })
        .collect();
    let (_, bytes) = write_clip(&snapshot, &audio, Vec::new()).expect("mux");
    bytes
}

impl From<glint_encode::software::DecodeError> for ExportError {
    fn from(error: glint_encode::software::DecodeError) -> Self {
        ExportError::Decode(error.to_string())
    }
}
