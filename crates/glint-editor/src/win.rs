//! The Windows backend: Media Foundation decodes the clip on the GPU into
//! BGRA textures, one copy per frame crops it, AMF encodes, and Media Foundation
//! decodes and encodes AAC.
//!
//! Pictures are asked for by sample index, but Media Foundation's reader works in
//! time. Clips have no B-frames, so pictures come out in sample order; each one's
//! time names its sample. How the reader's times sit against the file's (an edit
//! list it applies, or not) is learned once from the first picture, and every seek
//! and every match uses that offset.
//!
//! FFI module: `unsafe` is allowed here only. Each block states its invariant.
#![expect(
    unsafe_code,
    reason = "FFI module: Media Foundation and AMF; each block states its invariant"
)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use glint_core::config::EncoderChoice;
use glint_core::media::{Bgra, fitted};
use glint_encode::Settings;
use glint_encode::audio::AudioEncoder;
use glint_encode::ff_plan::Engine;
use glint_encode::gpu::{self, GpuEncoder};
use glint_encode::mf::{MfAac, startup};
use glint_encode::mf_decode::AacDecoder;
use glint_encode::mf_video::VideoReader;
use glint_mux::mp4::{AudioTrack, File};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_SHADER_RESOURCE, D3D11_BOX, D3D11_CPU_ACCESS_READ, D3D11_MAP_READ,
    D3D11_MAPPED_SUBRESOURCE, D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE2D_DESC, D3D11_USAGE,
    D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};

use crate::export::{AudioDecode, Backend, Each, ExportError, Mixer};

/// 100 ns units per second (Media Foundation's time).
const HNS: i64 = 10_000_000;

/// A seek lands this far past a keyframe's time (100 ns), so rounding can never put
/// it before the keyframe and make the reader start a group early.
const SEEK_NUDGE: i64 = 100;

fn failed(what: &str) -> impl Fn(windows::core::Error) -> ExportError + '_ {
    move |e| ExportError::Decode(format!("{what}: {e}"))
}

/// Exports on the GPU.
pub struct WinBackend {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    path: PathBuf,
    video: File,
    /// Each sample's time in the file, 100 ns.
    times: Vec<i64>,
    reader: Option<VideoReader>,
    /// The picture size the reader was asked for; `None` for the shown size.
    asked: Option<(u32, u32)>,
    /// Reader time minus file time, 100 ns; learned from the first picture.
    offset: Option<i64>,
    /// The shaped picture handed on, reused frame after frame (the encoder copies
    /// it on the same context before the next frame overwrites it).
    shaped: Option<((u32, u32), ID3D11Texture2D)>,
    audio_bitrate: u32,
    /// Which encoder re-encodes.
    choice: EncoderChoice,
    /// The one decoder to read with; `None` for Windows' with FFmpeg's behind.
    only: Option<Engine>,
}

impl WinBackend {
    /// A backend on `device` for the picture file at `path`, indexed as `video`.
    /// Re-encoded sound is AAC at `audio_bitrate` bit/s.
    pub fn new(
        device: ID3D11Device,
        path: &Path,
        video: File,
        audio_bitrate: u32,
    ) -> Result<Self, ExportError> {
        startup()?;
        // SAFETY: returns the device's immediate context with a new reference.
        let context = unsafe { device.GetImmediateContext() }.map_err(failed("context"))?;
        let ts = i64::from(video.track.timescale.max(1));
        let times = video
            .samples
            .iter()
            .map(|s| (s.time as i64 * HNS + ts / 2).div_euclid(ts))
            .collect();
        Ok(Self {
            device,
            context,
            path: path.to_path_buf(),
            video,
            times,
            reader: None,
            asked: None,
            offset: None,
            shaped: None,
            audio_bitrate,
            choice: EncoderChoice::Auto,
            only: None,
        })
    }

    /// Re-encodes with `choice`'s encoder, where it makes the clip's codec;
    /// Glint's pick otherwise.
    pub fn choosing(self, choice: EncoderChoice) -> Self {
        Self { choice, ..self }
    }

    /// The sample a picture at reader time `time` shows: the one whose time is
    /// nearest.
    fn index_at(&self, time: i64, offset: i64) -> usize {
        let file = time - offset;
        let n = self.times.len();
        match self.times.partition_point(|&t| t <= file) {
            0 => 0,
            a if a >= n => n - 1,
            a => {
                if file - self.times[a - 1] <= self.times[a] - file {
                    a - 1
                } else {
                    a
                }
            }
        }
    }

    /// The reader, giving pictures of `asked` (`None`: the shown size), taken
    /// out to be put back once read from.
    fn reader(&mut self, asked: Option<(u32, u32)>) -> Result<VideoReader, ExportError> {
        if self.asked == asked
            && let Some(reader) = self.reader.take()
        {
            return Ok(reader);
        }
        let opened = match self.only {
            Some(engine) => VideoReader::open_with(&self.path, &self.device, asked, &[engine]),
            None => VideoReader::open(&self.path, &self.device, asked),
        };
        let mut reader = opened.map_err(|e| ExportError::Decode(format!("open: {e}")))?;
        self.asked = asked;
        // The offset, from the first picture.
        let first = reader
            .read()
            .map_err(|e| ExportError::Decode(format!("first picture: {e}")))?
            .ok_or_else(|| ExportError::Decode("the file has no pictures".into()))?;
        self.offset = Some(first.time - self.times.first().copied().unwrap_or(0));
        Ok(reader)
    }

    /// Sample `at` (decoded from keyframe `from`), cropped and scaled to `size`, in
    /// memory.
    fn brought_back(
        &mut self,
        from: usize,
        at: usize,
        crop: Option<(u32, u32, u32, u32)>,
        size: (u32, u32),
    ) -> Result<Option<Bgra>, ExportError> {
        let cpu = D3D11_CPU_ACCESS_READ.0 as u32;
        let staging = self.texture(size, D3D11_USAGE_STAGING, cpu, None)?;
        let context = self.context.clone();
        let mut got = false;
        self.pictures(from, at + 1, crop, size, &mut |i, picture| {
            if i == at {
                // SAFETY: same size and format, both on this device.
                unsafe { context.CopyResource(&staging, picture) };
                got = true;
            }
            Ok(())
        })?;
        if !got {
            return Ok(None);
        }
        map(&self.context, &staging, size).map(Some)
    }

    /// A BGRA texture of `size`, filled from `data` if given.
    fn texture(
        &self,
        size: (u32, u32),
        usage: D3D11_USAGE,
        cpu: u32,
        data: Option<&[u8]>,
    ) -> Result<ID3D11Texture2D, ExportError> {
        let desc = picture(size, usage, cpu);
        let init = data.map(|d| D3D11_SUBRESOURCE_DATA {
            pSysMem: d.as_ptr().cast(),
            SysMemPitch: size.0 * 4,
            SysMemSlicePitch: 0,
        });
        let mut texture = None;
        // SAFETY: the description is complete; the initial data, if any, is
        // `size.0 * 4` bytes a row for `size.1` rows and outlives the call.
        unsafe {
            self.device.CreateTexture2D(
                &desc,
                init.as_ref().map(std::ptr::from_ref),
                Some(&mut texture),
            )
        }
        .map_err(failed("texture"))?;
        texture.ok_or_else(|| ExportError::Decode("texture: none made".into()))
    }

    /// Samples `from..to` decoded and brought back to memory, for checks (the
    /// self-test and the export gate compare pictures with it).
    pub fn read_back(
        &mut self,
        from: usize,
        to: usize,
        crop: Option<(u32, u32, u32, u32)>,
        each: &mut dyn FnMut(usize, Bgra) -> Result<(), ExportError>,
    ) -> Result<(), ExportError> {
        let (fw, fh) = (self.video.track.width, self.video.track.height);
        let (_, _, w, h) = crop.unwrap_or((0, 0, fw, fh));
        let staging = self.texture(
            (w, h),
            D3D11_USAGE_STAGING,
            D3D11_CPU_ACCESS_READ.0 as u32,
            None,
        )?;
        let context = self.context.clone();
        self.pictures(from, to, crop, (w, h), &mut |i, picture| {
            // SAFETY: same size and format, both on this device.
            unsafe { context.CopyResource(&staging, picture) };
            each(i, map(&context, &staging, (w, h))?)
        })
    }

    /// The texture pictures are shaped into, of `size`.
    fn shaped(&mut self, size: (u32, u32)) -> Result<ID3D11Texture2D, ExportError> {
        if let Some((s, t)) = &self.shaped
            && *s == size
        {
            return Ok(t.clone());
        }
        let t = self.texture(size, D3D11_USAGE_DEFAULT, 0, None)?;
        self.shaped = Some((size, t.clone()));
        Ok(t)
    }
}

/// Mixes pictures for transitions: each is read back, blended in memory
/// with [`crate::soft::blend`], and the result put in a texture the encoder takes.
/// Transitions are short, so the round trip costs little and needs nothing from
/// the driver beyond copies.
pub struct WinMixer {
    context: ID3D11DeviceContext,
    staging: ID3D11Texture2D,
    out: ID3D11Texture2D,
    size: (u32, u32),
    held: Vec<Option<Bgra>>,
}

impl WinMixer {
    fn read(&self, image: &ID3D11Texture2D) -> Result<Bgra, ExportError> {
        // SAFETY: both textures are on this device, of `size` and BGRA.
        unsafe { self.context.CopyResource(&self.staging, image) };
        map(&self.context, &self.staging, self.size)
    }
}

impl Mixer<ID3D11Texture2D> for WinMixer {
    fn hold(&mut self, slot: usize, image: &ID3D11Texture2D) -> Result<(), ExportError> {
        let picture = self.read(image)?;
        if self.held.len() <= slot {
            self.held.resize(slot + 1, None);
        }
        self.held[slot] = Some(picture);
        Ok(())
    }

    fn mix(
        &mut self,
        image: &ID3D11Texture2D,
        with: Option<usize>,
        weight: f32,
    ) -> Result<ID3D11Texture2D, ExportError> {
        if weight <= 0.0 {
            return Ok(image.clone());
        }
        let picture = self.read(image)?;
        let other = with.and_then(|s| self.held.get(s)).and_then(Option::as_ref);
        self.write(&crate::soft::blend(&picture, other, weight))
    }

    fn overlay(
        &mut self,
        image: &ID3D11Texture2D,
        over: &[crate::export::Over<'_>],
    ) -> Result<ID3D11Texture2D, ExportError> {
        let picture = self.read(image)?;
        self.write(&crate::soft::overlay(&picture, over))
    }
}

impl WinMixer {
    /// `picture` into the texture handed on.
    fn write(&self, picture: &Bgra) -> Result<ID3D11Texture2D, ExportError> {
        // SAFETY: `out` is a default-usage texture of `size`; the picture is that
        // size, `size.0 * 4` bytes a row for `size.1` rows, and outlives the call.
        unsafe {
            self.context.UpdateSubresource(
                &self.out,
                0,
                None,
                picture.data.as_ptr().cast(),
                self.size.0 * 4,
                0,
            );
        }
        Ok(self.out.clone())
    }
}

impl Backend for WinBackend {
    type Image = ID3D11Texture2D;
    type Encoder = GpuEncoder;
    type Mixer = WinMixer;

    fn pictures(
        &mut self,
        from: usize,
        to: usize,
        crop: Option<(u32, u32, u32, u32)>,
        size: (u32, u32),
        each: &mut Each<'_, ID3D11Texture2D>,
    ) -> Result<(), ExportError> {
        let to = to.min(self.video.samples.len());
        if from >= to {
            return Ok(());
        }
        let (fw, fh) = (self.video.track.width, self.video.track.height);
        let (x, y, w, h) = crop.unwrap_or((0, 0, fw, fh));
        // A smaller picture: the reader scales the whole frame so the crop comes
        // out at `size`, and the crop is taken from that.
        let ((x, y, w, h), asked) = if (w, h) == size {
            ((x, y, w, h), None)
        } else {
            let (sx, sy) = (
                f64::from(size.0) / f64::from(w.max(1)),
                f64::from(size.1) / f64::from(h.max(1)),
            );
            let full = (
                ((f64::from(fw) * sx).round() as u32).max(size.0),
                ((f64::from(fh) * sy).round() as u32).max(size.1),
            );
            let left = ((f64::from(x) * sx).round() as u32).min(full.0 - size.0);
            let top = ((f64::from(y) * sy).round() as u32).min(full.1 - size.1);
            ((left, top, size.0, size.1), Some(full))
        };
        let mut reader = self.reader(asked)?;
        let offset = self.offset.unwrap_or(0);
        let target = self.shaped((w, h))?;
        reader
            .seek(self.times[from] + offset + SEEK_NUDGE)
            .map_err(|e| ExportError::Decode(format!("seek: {e}")))?;
        let region = D3D11_BOX {
            left: x,
            top: y,
            front: 0,
            right: x + w,
            bottom: y + h,
            back: 1,
        };
        let mut next = from;
        while next < to {
            let Some(picture) = reader
                .read()
                .map_err(|e| ExportError::Decode(format!("decode: {e}")))?
            else {
                return Err(ExportError::Decode(format!(
                    "the file ended at sample {next} of {to}"
                )));
            };
            let i = self.index_at(picture.time, offset);
            if i < next {
                continue; // before the range: decoded only to reach it
            }
            if i > next {
                return Err(ExportError::Decode(format!(
                    "sample {next} was not decoded (got {i})"
                )));
            }
            // SAFETY: both textures are on this device; the region lies inside the
            // decoded picture (the crop is within the frame, the frame within the
            // decoder's surface); `picture` keeps the surface alive until the copy is
            // queued.
            unsafe {
                self.context.CopySubresourceRegion(
                    &target,
                    0,
                    0,
                    0,
                    0,
                    &picture.texture,
                    picture.index,
                    Some(&region),
                );
            }
            each(i, &target)?;
            next += 1;
        }
        self.reader = Some(reader);
        Ok(())
    }

    fn black(&mut self, size: (u32, u32)) -> Result<ID3D11Texture2D, ExportError> {
        let mut data = vec![0u8; (size.0 * size.1 * 4) as usize];
        for px in data.chunks_mut(4) {
            px[3] = 255;
        }
        self.texture(size, D3D11_USAGE_DEFAULT, 0, Some(&data))
    }

    fn encoder(&mut self, settings: Settings) -> Result<GpuEncoder, ExportError> {
        // The clip's codec only: re-encoded pieces join its own.
        Ok(gpu::open_in_codec(&self.device, self.choice, settings)?)
    }

    fn mixer(&mut self, size: (u32, u32)) -> Result<WinMixer, ExportError> {
        Ok(WinMixer {
            context: self.context.clone(),
            staging: self.texture(
                size,
                D3D11_USAGE_STAGING,
                D3D11_CPU_ACCESS_READ.0 as u32,
                None,
            )?,
            out: self.texture(size, D3D11_USAGE_DEFAULT, 0, None)?,
            size,
            held: Vec::new(),
        })
    }

    fn thumbnail(
        &mut self,
        from: usize,
        at: usize,
        crop: Option<(u32, u32, u32, u32)>,
    ) -> Result<Option<Bgra>, ExportError> {
        let (fw, fh) = (self.video.track.width, self.video.track.height);
        let (_, _, w, h) = crop.unwrap_or((0, 0, fw, fh));
        self.brought_back(from, at, crop, (w, h))
    }

    fn audio_decoder(&mut self, track: &AudioTrack) -> Result<Box<dyn AudioDecode>, ExportError> {
        match track.codec {
            glint_core::media::AudioCodec::Aac => {
                let config = glint_mux::aac::config_from_esds(&track.config).ok_or_else(|| {
                    ExportError::Read("an AAC track without its configuration".into())
                })?;
                let decoder = AacDecoder::new(&config, track.rate, track.channels)
                    .map_err(ExportError::Decode)?;
                Ok(Box::new(Aac {
                    decoder,
                    time: 0,
                    packet: 1024 * HNS / i64::from(track.rate.max(1)),
                }))
            }
            glint_core::media::AudioCodec::Pcm => {
                Err(ExportError::Unsupported("PCM sound in a clip".into()))
            }
        }
    }

    fn audio_encoder(&mut self) -> Result<Box<dyn AudioEncoder>, ExportError> {
        Ok(Box::new(MfAac::new(self.audio_bitrate)?))
    }
}

/// A BGRA picture of `size`, used as `usage` with `cpu` access. One on the GPU can
/// be drawn from: an encoder that converts to NV12 itself reads it through a
/// shader, and every picture an export hands on is one of
/// these. A staging copy for the CPU cannot be bound.
fn picture(size: (u32, u32), usage: D3D11_USAGE, cpu: u32) -> D3D11_TEXTURE2D_DESC {
    D3D11_TEXTURE2D_DESC {
        Width: size.0,
        Height: size.1,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: usage,
        BindFlags: if usage == D3D11_USAGE_DEFAULT {
            D3D11_BIND_SHADER_RESOURCE.0 as u32
        } else {
            0
        },
        CPUAccessFlags: cpu,
        MiscFlags: 0,
    }
}

/// A CPU-readable texture of `size`, copied out.
fn map(
    context: &ID3D11DeviceContext,
    staging: &ID3D11Texture2D,
    size: (u32, u32),
) -> Result<Bgra, ExportError> {
    let (w, h) = size;
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    // SAFETY: the staging texture is CPU-readable and `size` big; rows are read
    // within `RowPitch` and the texture is unmapped before return.
    let data = unsafe {
        context
            .Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            .map_err(failed("map"))?;
        let mut data = Vec::with_capacity((w * h * 4) as usize);
        for row in 0..h as usize {
            let p = mapped
                .pData
                .cast::<u8>()
                .add(row * mapped.RowPitch as usize);
            data.extend_from_slice(std::slice::from_raw_parts(p, w as usize * 4));
        }
        context.Unmap(staging, 0);
        data
    };
    Ok(Bgra {
        width: w,
        height: h,
        data: Arc::from(data),
    })
}

/// An AAC track's decoder, stamping packets one after another.
struct Aac {
    decoder: AacDecoder,
    time: i64,
    packet: i64,
}

impl AudioDecode for Aac {
    fn decode(&mut self, packet: &[u8]) -> Result<Vec<f32>, ExportError> {
        let blocks = self
            .decoder
            .decode(packet, self.time, self.packet)
            .map_err(failed("AAC"))?;
        self.time += self.packet;
        Ok(blocks.into_iter().flat_map(|(_, pcm)| pcm).collect())
    }
}

/// A small picture of each keyframe of the video at `path` (the timeline's
/// filmstrip), fitted inside `fit`, handed to `each` with the time it
/// shows at (µs) and its black bars ([`Bgra::bars`]) as it is read; `each` answering `false` stops. With more than `most`
/// keyframes, `most` of them spread from the first to the last (`film::spread`,
/// Clips' hover scrub). The file is only read.
pub fn filmstrip(
    device: ID3D11Device,
    path: &Path,
    fit: (u32, u32),
    most: usize,
    each: &mut dyn FnMut(u64, Bgra, (f64, f64)) -> bool,
) -> Result<(), ExportError> {
    let mut file = std::fs::File::open(path).map_err(|e| ExportError::Read(e.to_string()))?;
    let video = glint_mux::mp4::index(&mut file).map_err(|e| ExportError::Read(e.to_string()))?;
    let timing = crate::plan::Timing::of(&video);
    let mut keys: Vec<(usize, i64)> = video
        .samples
        .iter()
        .enumerate()
        .filter(|(_, s)| s.sync)
        .map(|(i, _)| (i, timing.start(i)))
        .collect();
    // Of those before the start, only the last shows.
    let before = keys.iter().filter(|(_, at)| *at <= 0).count();
    keys.drain(..before.saturating_sub(1));
    let keys: Vec<(usize, u64)> = crate::film::spread(keys.len(), most)
        .into_iter()
        .map(|k| (keys[k].0, u64::try_from(keys[k].1).unwrap_or(0)))
        .collect();
    let frame = (video.track.width, video.track.height);
    let (read, (w, h)) = (crate::film::read_size(frame, fit), fitted(frame, fit));
    let mut backend = WinBackend::new(device, path, video, 0)?;
    for (i, at) in keys {
        if let Some(picture) = backend.brought_back(i, i, None, read)?
            && !each(at, picture.resized(w, h), picture.bars())
        {
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        D3D11_CPU_ACCESS_READ, D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
        D3D11_USAGE_STAGING, Engine, ID3D11Device, ID3D11Texture2D, Path, VideoReader, WinBackend,
        picture,
    };
    use glint_core::clock::Timestamp;
    use glint_core::config::EncoderChoice;
    use glint_core::media::{Codec, Color, RateControl};
    use glint_encode::{Settings, gpu};
    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_WARP;
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice,
    };

    /// Every picture `reader` gives from where it is, brought back to memory:
    /// (media time in 100 ns, picture).
    fn all_of(
        reader: &mut VideoReader,
        device: &ID3D11Device,
        size: (u32, u32),
    ) -> Vec<(i64, glint_core::media::Bgra)> {
        first_of(reader, device, size, usize::MAX)
    }

    /// The first `count` pictures `reader` gives from where it is, as [`all_of`].
    fn first_of(
        reader: &mut VideoReader,
        device: &ID3D11Device,
        size: (u32, u32),
        count: usize,
    ) -> Vec<(i64, glint_core::media::Bgra)> {
        std::iter::from_fn(|| reader.read().expect("decodes"))
            .take(count)
            .map(|p| (p.time, picture_of(device, &p.texture, p.index, size)))
            .collect()
    }

    /// Subresource `index` of `texture`, `size` in its corner, brought back to memory.
    fn picture_of(
        device: &ID3D11Device,
        texture: &ID3D11Texture2D,
        index: u32,
        size: (u32, u32),
    ) -> glint_core::media::Bgra {
        // SAFETY: returns the device's immediate context with a new reference.
        let context = unsafe { device.GetImmediateContext() }.expect("a context");
        let mut staging = None;
        let desc = picture(size, D3D11_USAGE_STAGING, D3D11_CPU_ACCESS_READ.0 as u32);
        // SAFETY: a complete description; the out parameter receives the texture.
        unsafe { device.CreateTexture2D(&desc, None, Some(&mut staging)) }.expect("staging");
        let staging: ID3D11Texture2D = staging.expect("a staging texture");
        // SAFETY: both on this device, the picture `size` in its corner.
        unsafe { context.CopySubresourceRegion(&staging, 0, 0, 0, 0, texture, index, None) };
        super::map(&context, &staging, size).expect("mapped")
    }

    /// Which synthetic frame each picture shows, at what time (100 ns).
    fn frames_of(pictures: &[(i64, glint_core::media::Bgra)], size: (u32, u32)) -> Vec<(i64, u32)> {
        pictures
            .iter()
            .map(|(t, p)| {
                (
                    *t,
                    crate::soft::read_pattern(p, (0, 0), size).expect("a pattern"),
                )
            })
            .collect()
    }

    /// A camera file plays with its clip, whether its first picture came before the
    /// clip's start (its edit list skips to it) or after it: at each place the editor
    /// shows, and its filmstrip holds, the picture taken then.
    #[test]
    fn a_camera_file_plays_with_its_clip() {
        use crate::soft::{SYNTHETIC_START, Synthetic, read_pattern, synthetic_frames};
        use std::time::{Duration, Instant};
        glint_encode::mf::startup().expect("Media Foundation");
        let device = warp();
        let size = (256, 144);
        let frames = synthetic_frames(Synthetic {
            frames: 90,
            fps: 30,
            gop: 30,
            size,
            tracks: 0,
            color: Color::default(),
        });
        let dir = std::env::temp_dir().join(format!("glint-camera-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a folder");
        // The clip starts so many ms after the camera's first picture; its filmstrip.
        for (late, film) in [
            (0, vec![(0, 0), (1_000, 30), (2_000, 60)]),
            (500, vec![(0, 0), (500, 30), (1_500, 60)]),
            (1_400, vec![(0, 30), (600, 60)]),
            (-300, vec![(300, 0), (1_300, 30), (2_300, 60)]),
        ] {
            let start = SYNTHETIC_START.as_nanos() as i64 + late * 1_000_000;
            let start = Timestamp::from_nanos(start as u64);
            let (_, bytes) =
                glint_mux::write_aligned(&frames, start, 1_500, Vec::new()).expect("muxed");
            let path = dir.join(format!("{late}.webcam.mp4"));
            std::fs::write(&path, &bytes).expect("written");
            let mut decoder = glint_encode::mf_video::Decoder::open(&path, &device).expect("opens");
            for at in [0, 100, 1_000, 200, 0] {
                let to = Duration::from_millis(at);
                decoder.seek(to);
                let until = Instant::now() + Duration::from_secs(20);
                let mut shown = None;
                while decoder.settling() {
                    shown = decoder.take(to).or(shown);
                    assert!(Instant::now() < until, "still on its way to {at}");
                    std::thread::sleep(Duration::from_millis(1));
                }
                let shown = shown.expect("a picture");
                let picture = picture_of(&device, &shown.texture, shown.index, size);
                let n = read_pattern(&picture, (0, 0), size).expect("a pattern");
                // A millisecond of slack, as the decoder has.
                let taken = (at as i64 + late + 1).max(0) * 30 / 1_000;
                assert_eq!(i64::from(n), taken, "{late} ms late, at {at} ms");
                assert!(shown.time <= to + Duration::from_millis(1));
            }
            drop(decoder);
            let mut held = Vec::new();
            super::filmstrip(
                device.clone(),
                &path,
                size,
                usize::MAX,
                &mut |at, picture, _| {
                    let n = read_pattern(&picture, (0, 0), size).expect("a pattern");
                    held.push((at / 1_000, n));
                    true
                },
            )
            .expect("a filmstrip");
            assert_eq!(held, film, "{late} ms late");
        }
        std::fs::remove_dir_all(&dir).expect("removed");
    }

    /// FFmpeg reads a clip as Windows does: every picture in order at its time,
    /// each the picture Windows makes of it; a seek starts at the keyframe before;
    /// a size asked for is the size given; a camera file whose edit list skips its
    /// first frames or delays them has its frames at the times Windows gives. Runs
    /// where `GLINT_FFMPEG` names the folder of the build's libraries; without it
    /// there is nothing to load, and it checks nothing.
    #[test]
    fn ffmpeg_reads_a_clip_as_windows_does() {
        use crate::soft::{SYNTHETIC_START, Synthetic, synthetic_clip, synthetic_frames};
        if std::env::var_os("GLINT_FFMPEG").is_none() {
            return;
        }
        glint_encode::mf::startup().expect("Media Foundation");
        let version = glint_encode::ff::version().expect("FFmpeg loads");
        assert!(version.starts_with("8.1."), "{version}");
        let device = warp();
        let spec = Synthetic {
            frames: 45,
            fps: 30,
            gop: 15,
            size: (256, 144),
            tracks: 0,
            color: Color::default(),
        };
        let size = spec.size;
        let dir = std::env::temp_dir().join(format!("glint-ffmpeg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a folder");
        let write = |name: &str, bytes: &[u8]| {
            let path = dir.join(name);
            std::fs::write(&path, bytes).expect("written");
            path
        };
        let open = |path: &Path, asked, engine| {
            let reader = VideoReader::open_with(path, &device, asked, &[engine]).expect("opens");
            assert_eq!(reader.engine(), engine);
            reader
        };
        let frame = |n: i64| n * 10_000_000 / 30;
        let near = |a: i64, b: i64| a.abs_diff(b) <= 10_000;

        let clip = write("clip.mp4", &synthetic_clip(spec));
        let mut ffmpeg = open(&clip, None, Engine::Ffmpeg);
        let length = ffmpeg.duration().expect("a duration").as_nanos() as i64 / 100;
        assert!(near(length, frame(45)), "{length}");
        let pictures = all_of(&mut ffmpeg, &device, size);
        let shown = frames_of(&pictures, size);
        assert_eq!(shown.len(), 45);
        for (n, &(time, index)) in shown.iter().enumerate() {
            assert_eq!(index, n as u32, "picture {n}");
            assert!(near(time, frame(n as i64)), "picture {n} at {time}");
        }

        // From frame 20: the keyframe before it, 15, then on in order.
        ffmpeg.seek(frame(20)).expect("seeks");
        let after: Vec<u32> = frames_of(&all_of(&mut ffmpeg, &device, size), size)
            .into_iter()
            .map(|(_, n)| n)
            .collect();
        assert_eq!(after, (15..45).collect::<Vec<_>>());

        // A size asked for.
        let mut small = open(&clip, Some((128, 72)), Engine::Ffmpeg);
        let picture = small.read().expect("decodes").expect("a picture");
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: fills a plain struct.
        unsafe { picture.texture.GetDesc(&mut desc) };
        assert_eq!((desc.Width, desc.Height), (128, 72));

        // Windows' pictures of the same clip: the same times, the same pixels but
        // for rounding.
        let windows = all_of(&mut open(&clip, None, Engine::Windows), &device, size);
        assert_eq!(windows.len(), pictures.len());
        for (n, ((a, pa), (b, pb))) in pictures.iter().zip(&windows).enumerate() {
            assert!(near(*a, *b), "picture {n}: FFmpeg {a}, Windows {b}");
            let worst = pa
                .data
                .iter()
                .zip(pb.data.iter())
                .map(|(x, y)| x.abs_diff(*y))
                .max();
            assert!(
                worst.is_some_and(|d| d <= 8),
                "picture {n}: off by {worst:?}"
            );
        }

        // Camera files, which start where their clip does: after their first
        // frame (the edit list skips to it) or before it (it waits).
        let frames = synthetic_frames(spec);
        let ns = |n: i64| SYNTHETIC_START.as_nanos() as i64 + n * 1_000_000_000 / 30;
        for (name, start) in [("skip.mp4", ns(5) + 3_000_000), ("delay.mp4", ns(-6))] {
            let start = Timestamp::from_nanos(start as u64);
            let (_, bytes) =
                glint_mux::write_aligned(&frames, start, 1_000, Vec::new()).expect("muxed");
            let path = write(name, &bytes);
            let windows = frames_of(
                &all_of(&mut open(&path, None, Engine::Windows), &device, size),
                size,
            );
            let ffmpeg = frames_of(
                &all_of(&mut open(&path, None, Engine::Ffmpeg), &device, size),
                size,
            );
            assert_eq!(windows.len(), 45, "{name}");
            assert_eq!(ffmpeg.len(), windows.len(), "{name}");
            for ((a, fa), (b, fb)) in ffmpeg.iter().zip(&windows) {
                assert_eq!(fa, fb, "{name}");
                assert!(near(*a, *b), "{name}, frame {fa}: FFmpeg {a}, Windows {b}");
            }
        }
        drop((ffmpeg, small));
        std::fs::remove_dir_all(&dir).expect("removed");
    }

    /// A clip whose frames are not evenly spaced (the PC was busy as it was recorded)
    /// gives every picture, each at its own time. Windows' video processor evens the
    /// rate out unless told not to: pictures were left out, the others at times of its
    /// own, and no export of such a clip could find its frames.
    #[test]
    fn every_picture_of_an_uneven_clip_comes_at_its_own_time() {
        use crate::soft::{Synthetic, synthetic_clip};
        glint_encode::mf::startup().expect("Media Foundation");
        let mut bytes = synthetic_clip(Synthetic {
            frames: 60,
            fps: 60,
            gop: 60,
            size: (256, 144),
            tracks: 0,
            color: Color::default(),
        });
        // The recorder missed eight frames after frame 20, and two after frame 40.
        let even = glint_mux::mp4::read(&bytes).expect("a clip");
        for (i, missed) in [(20, 8), (40, 2)] {
            let s = even.samples[i];
            let entry = |ticks: u32| [ticks.to_be_bytes(), s.size.to_be_bytes()].concat();
            let was = entry(s.duration);
            let places: Vec<usize> = (0..bytes.len() - 8)
                .filter(|at| bytes[*at..*at + 8] == was)
                .collect();
            let nth = even.samples[..i]
                .iter()
                .filter(|t| t.size == s.size)
                .count();
            bytes[places[nth]..places[nth] + 8].copy_from_slice(&entry(s.duration * (1 + missed)));
        }
        // The length it states, ms: 70 frame times now.
        let stated = bytes
            .windows(4)
            .position(|w| w == b"mehd")
            .expect("a length");
        bytes[stated + 8..stated + 16].copy_from_slice(&1_167u64.to_be_bytes());
        let uneven = glint_mux::mp4::read(&bytes).expect("a clip");
        assert_eq!(uneven.duration_seconds(), 70.0 / 60.0);
        let path = std::env::temp_dir().join(format!("glint-uneven-{}.mp4", std::process::id()));
        std::fs::write(&path, &bytes).expect("written");
        let device = warp();
        for asked in [None, Some((128, 72))] {
            let mut reader =
                VideoReader::open_with(&path, &device, asked, &[Engine::Windows]).expect("opens");
            let mut times = Vec::new();
            while let Some(picture) = reader.read().expect("reads") {
                times.push(picture.time);
            }
            let ticks = i64::from(uneven.track.timescale);
            let own = uneven
                .samples
                .iter()
                .map(|s| s.time as i64 * 10_000_000 / ticks);
            assert_eq!(times.len(), 60, "{asked:?}");
            assert!(
                times.iter().zip(own).all(|(a, b)| a.abs_diff(b) < 1_000),
                "{times:?}"
            );
            // Played out, and sent to its very end: the last again, and no failure.
            let end = (uneven.duration_seconds() * 1e7) as i64;
            for to in [end, end + 1_000, end] {
                reader.seek(to).expect("sought");
                let mut last = None;
                while let Some(picture) = reader.read().expect("reads") {
                    last = Some(picture.time);
                }
                assert_eq!(last, times.last().copied(), "{asked:?}, sent to {to}");
            }
        }
        std::fs::remove_file(&path).expect("removed");
    }

    /// Windows' reader ends some files early: where the header of one of the last
    /// fragments lies across two of the 256 KiB pieces it reads. FFmpeg goes on from
    /// there, straight on or after a seek past it. Runs where `GLINT_FFMPEG` names the
    /// folder of its libraries.
    #[test]
    fn a_clip_windows_ends_early_is_read_to_its_end() {
        use crate::soft::{Synthetic, synthetic_clip};
        if std::env::var_os("GLINT_FFMPEG").is_none() {
            return;
        }
        glint_encode::mf::startup().expect("Media Foundation");
        let bytes = synthetic_clip(Synthetic {
            frames: 126,
            fps: 30,
            gop: 30,
            size: (256, 144),
            tracks: 0,
            color: Color::default(),
        });
        // The last fragment's header, moved to lie across two of them. It has six
        // frames: with a whole piece after it, Windows goes on.
        let boxes: Vec<(usize, usize)> = std::iter::successors(Some((0, 0)), |(at, long)| {
            let at = at + long;
            let size = bytes.get(at..at + 4)?;
            Some((at, u32::from_be_bytes(size.try_into().ok()?) as usize))
        })
        .skip(1)
        .collect();
        let headers: Vec<usize> = boxes
            .iter()
            .map(|(at, _)| *at)
            .filter(|at| &bytes[at + 4..at + 8] == b"moof")
            .collect();
        let (first, last) = (headers[0], headers[headers.len() - 1]);
        let piece = 256 * 1024;
        let free = (last / piece + 2) * piece - 100 - last;
        let mut moved = bytes[..first].to_vec();
        moved.extend((free as u32).to_be_bytes());
        moved.extend(b"free");
        moved.resize(first + free, 0);
        moved.extend(&bytes[first..]);
        let path = std::env::temp_dir().join(format!("glint-early-{}.mp4", std::process::id()));
        std::fs::write(&path, &moved).expect("written");
        let device = warp();
        let open = || VideoReader::open_with(&path, &device, None, &[Engine::Windows]);
        let mut reader = open().expect("opens");
        let mut frames = Vec::new();
        while let Some(picture) = reader.read().expect("reads") {
            frames.push((picture.time + 10_000) * 30 / 10_000_000);
        }
        assert_eq!(frames, (0..126).collect::<Vec<i64>>());
        // Were this Windows' reader still, it would read the file whole: nothing to go on
        // from, and Glint's own writer could stop leaving room.
        assert_eq!(reader.engine(), Engine::Ffmpeg);
        drop(reader);
        let mut reader = open().expect("opens");
        reader.seek(124 * 10_000_000 / 30).expect("sought");
        let picture = reader.read().expect("reads").expect("a picture");
        assert!(picture.time <= 124 * 10_000_000 / 30 + 10_000);
        drop(reader);
        std::fs::remove_file(&path).expect("removed");
    }

    /// Told to go to a place, FFmpeg gives the picture showing there first, then on in
    /// order. Each picture it gives has been converted and put on the GPU, so none on
    /// the way there costs that. Runs where `GLINT_FFMPEG` names the folder of its
    /// libraries.
    #[test]
    fn ffmpeg_goes_to_a_picture_without_making_those_before_it() {
        use crate::soft::{Synthetic, synthetic_clip};
        if std::env::var_os("GLINT_FFMPEG").is_none() {
            return;
        }
        let device = warp();
        let spec = Synthetic {
            frames: 45,
            fps: 30,
            gop: 15,
            size: (256, 144),
            tracks: 0,
            color: Color::default(),
        };
        let path = std::env::temp_dir().join(format!("glint-go-{}.mp4", std::process::id()));
        std::fs::write(&path, synthetic_clip(spec)).expect("written");
        let mut reader =
            VideoReader::open_with(&path, &device, None, &[Engine::Ffmpeg]).expect("opens");
        let frame = |n: i64| n * 10_000_000 / 30;
        // Halfway through frame 20, on its own time, past the end, the start.
        for (to, first) in [
            (frame(20) + frame(1) / 2, 20),
            (frame(20) + 1_000, 20),
            (frame(90), 44),
            (0, 0),
        ] {
            reader.go_to(to).expect("goes there");
            let given: Vec<u32> = frames_of(&all_of(&mut reader, &device, spec.size), spec.size)
                .into_iter()
                .map(|(_, n)| n)
                .collect();
            assert_eq!(given, (first..45).collect::<Vec<_>>(), "to {to}");
        }
        drop(reader);
        std::fs::remove_file(&path).expect("removed");
    }

    /// A strip's pictures are the keyframes, in order, at the size asked for: read small
    /// from the decoder, not whole, they still show the right frames.
    #[test]
    fn a_strip_shows_each_keyframe_at_its_size() {
        use crate::soft::{Synthetic, read_pattern, synthetic_clip};
        glint_encode::mf::startup().expect("Media Foundation");
        let spec = Synthetic {
            frames: 120,
            fps: 30,
            gop: 30,
            size: (1280, 720),
            tracks: 0,
            color: Color::default(),
        };
        let path = std::env::temp_dir().join(format!("glint-strip-{}.mp4", std::process::id()));
        std::fs::write(&path, synthetic_clip(spec)).expect("written");
        let mut strip = Vec::new();
        super::filmstrip(warp(), &path, (320, 90), usize::MAX, &mut |at, p, _| {
            assert_eq!((p.width, p.height), (160, 90));
            // An eighth of the size: a block of the pattern is two pixels wide.
            let large = p.resized(1280, 720);
            strip.push((at / 100_000, read_pattern(&large, (0, 0), spec.size)));
            true
        })
        .expect("read");
        let _ = std::fs::remove_file(&path);
        assert_eq!(
            strip,
            [(0, Some(0)), (10, Some(30)), (20, Some(60)), (30, Some(90))]
        );
    }

    /// An export reads the frames it cuts with either decoder: a crop of frames
    /// 17 to 24 (from the keyframe at 15), and a thumbnail of frame 31. FFmpeg's
    /// part runs where `GLINT_FFMPEG` names the folder of its libraries.
    #[test]
    fn an_export_reads_the_frames_it_cuts_with_either_decoder() {
        use crate::Backend;
        use crate::soft::{Synthetic, read_pattern, synthetic_clip};
        glint_encode::mf::startup().expect("Media Foundation");
        let spec = Synthetic {
            frames: 45,
            fps: 30,
            gop: 15,
            size: (256, 144),
            tracks: 1,
            color: Color::default(),
        };
        let bytes = synthetic_clip(spec);
        let file = glint_mux::mp4::read(&bytes).expect("reads");
        let dir = std::env::temp_dir().join(format!("glint-export-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a folder");
        let path = dir.join("clip.mp4");
        std::fs::write(&path, &bytes).expect("written");
        let mut engines = vec![Engine::Windows];
        if std::env::var_os("GLINT_FFMPEG").is_some() {
            engines.push(Engine::Ffmpeg);
        }
        for engine in engines {
            let mut backend = WinBackend::new(warp(), &path, file.clone(), 0).expect("a backend");
            backend.only = Some(engine);
            let crop = (32, 16, 128, 96);
            let mut cut = Vec::new();
            backend
                .read_back(17, 25, Some(crop), &mut |i, p| {
                    cut.push((i, read_pattern(&p, (crop.0, crop.1), spec.size)));
                    Ok(())
                })
                .expect("read back");
            let expected: Vec<_> = (17..25).map(|i| (i, Some(i as u32))).collect();
            assert_eq!(cut, expected, "{engine:?}");
            assert!(
                backend
                    .reader
                    .as_ref()
                    .is_some_and(|r| r.engine() == engine),
                "{engine:?}"
            );
            let thumbnail = backend
                .thumbnail(30, 31, None)
                .expect("decodes")
                .expect("a picture");
            assert_eq!(
                read_pattern(&thumbnail, (0, 0), spec.size),
                Some(31),
                "{engine:?}"
            );
            // The middle stretched to the whole width, and squeezed back to be read.
            let middle = (32, 0, 192, 144);
            let wide = backend
                .brought_back(30, 31, Some(middle), spec.size)
                .expect("decodes")
                .expect("a picture");
            assert_eq!((wide.width, wide.height), spec.size);
            assert_eq!(
                read_pattern(&wide.resized(192, 144), (32, 0), spec.size),
                Some(31),
                "{engine:?}"
            );
        }
        std::fs::remove_dir_all(&dir).expect("removed");
    }

    /// Real clips through both decoders, from the folder `GLINT_DECODE_CLIPS`
    /// names (with `GLINT_FFMPEG` set): what Windows refuses goes to FFmpeg, in the
    /// player's decoder too; what both read, both give alike, frame for frame.
    /// Says what it measured; checks nothing without the folder.
    #[test]
    fn real_clips_read_alike_through_both_decoders() {
        let Some(folder) = std::env::var_os("GLINT_DECODE_CLIPS") else {
            return;
        };
        glint_encode::mf::startup().expect("Media Foundation");
        let mut paths: Vec<_> = std::fs::read_dir(&folder)
            .expect("the folder")
            .map(|e| e.expect("an entry").path())
            .collect();
        paths.sort();
        for path in &paths {
            let name = path.display().to_string();
            let started = std::time::Instant::now();
            // A device each: one decoder's trouble with WARP stays its own.
            let device = warp();
            match VideoReader::open_with(path, &device, None, &[Engine::Windows]) {
                Ok(windows) => compare(path, &name, &device, windows),
                // Windows' AV1 decoder suspends WARP, sometimes before the first
                // picture: WARP's trouble, not a refusal.
                Err(error) if error.contains("0x887A0005") => {
                    let mut ffmpeg = VideoReader::open_with(path, &warp(), None, &[Engine::Ffmpeg])
                        .expect("FFmpeg reads it");
                    let count = times(&mut ffmpeg).expect("FFmpeg decodes it").len();
                    eprintln!(
                        "{name}: FFmpeg {count} pictures; Windows fails on WARP, \
                         nothing to compare ({error})"
                    );
                    assert!(count > 0, "{name}");
                }
                Err(error) => {
                    eprintln!(
                        "{name}: Windows refuses it in {:?} ({error})",
                        started.elapsed()
                    );
                    played_by_ffmpeg(path, &name, &warp());
                }
            }
        }
        let device = warp();
        // A clip named for a game, in a folder with spaces.
        let odd = std::env::temp_dir().join(format!("glint ffmpeg {}", std::process::id()));
        std::fs::create_dir_all(&odd).expect("a folder");
        let named = odd.join("Ünïcödé — 名前 clip.mp4");
        std::fs::copy(&paths[0], &named).expect("copied");
        let mut reader = VideoReader::open_with(&named, &device, None, &[Engine::Ffmpeg])
            .expect("FFmpeg opens it by that name");
        assert!(reader.read().expect("decodes").is_some());
        drop(reader);
        std::fs::remove_dir_all(&odd).expect("removed");
    }

    /// A clip both decoders read: the same number of pictures at the same times,
    /// and how far apart the first 40 are.
    fn compare(path: &Path, name: &str, windows_device: &ID3D11Device, mut windows: VideoReader) {
        let device = &warp();
        let chosen = VideoReader::open(path, &warp(), None)
            .expect("opens")
            .engine();
        let mut ffmpeg =
            VideoReader::open_with(path, device, None, &[Engine::Ffmpeg]).expect("FFmpeg reads it");
        let size = size_of_first(&mut ffmpeg);
        let started = std::time::Instant::now();
        let ffmpeg_times = times(&mut ffmpeg).expect("FFmpeg decodes it");
        let fps = ffmpeg_times.len() as f64 / started.elapsed().as_secs_f64();
        let windows_times = match times(&mut windows) {
            Ok(times) => times,
            Err(error) => {
                eprintln!(
                    "{name}: {}x{}, FFmpeg {} pictures at {fps:.0} fps on WARP; \
                     Windows fails on WARP, nothing to compare ({error})",
                    size.0,
                    size.1,
                    ffmpeg_times.len()
                );
                return;
            }
        };
        let worst_time = ffmpeg_times
            .iter()
            .zip(&windows_times)
            .map(|(a, b)| a.abs_diff(*b))
            .max()
            .unwrap_or(0);
        ffmpeg.seek(0).expect("seeks");
        windows.seek(0).expect("seeks");
        let a = first_of(&mut ffmpeg, device, size, 40);
        let b = first_of(&mut windows, windows_device, size, 40);
        let (mut worst, mut sum, mut far, mut count) = (0u8, 0u64, 0u64, 0u64);
        for ((_, pa), (_, pb)) in a.iter().zip(&b) {
            for (x, y) in pa.data.iter().zip(pb.data.iter()) {
                let d = x.abs_diff(*y);
                worst = worst.max(d);
                sum += u64::from(d);
                far += u64::from(d > 16);
                count += 1;
            }
        }
        let (mean, far) = (
            sum as f64 / count.max(1) as f64,
            far as f64 * 100.0 / count.max(1) as f64,
        );
        eprintln!(
            "{name}: {}x{} by {chosen:?}; pictures FFmpeg {} Windows {}; worst time {} us; \
             first {}: worst {worst}, mean {mean:.2} levels, {far:.3} % over 16; \
             FFmpeg {fps:.0} fps on WARP",
            size.0,
            size.1,
            ffmpeg_times.len(),
            windows_times.len(),
            worst_time / 10,
            a.len(),
        );
        assert_eq!(ffmpeg_times.len(), windows_times.len(), "{name}");
        assert!(worst_time <= 10_000, "{name}: {worst_time}");
        // Edges of strong color differ where the two upsample color apart; the
        // wrong matrix moves whole areas (a BT.709 clip read as BT.601: mean 5.45,
        // 16.6 % over 16).
        assert!(
            mean < 4.0 && far < 5.0,
            "{name}: mean {mean:.2}, {far:.3} %"
        );
    }

    /// A playhead dragged along a clip seeks the player's decoder once a frame,
    /// each seek decoding on from the keyframe before it. While the drag goes on,
    /// pictures still come: a newer seek waits for the one under way instead of
    /// throwing its work away. Then the drag's last place shows.
    #[test]
    fn a_dragged_playhead_shows_pictures_while_it_moves() {
        use crate::soft::{Synthetic, synthetic_clip};
        use std::time::{Duration, Instant};
        glint_encode::mf::startup().expect("Media Foundation");
        let device = warp();
        // A keyframe a second, as Glint records: up to 59 pictures decoded to
        // reach the one asked for.
        let spec = Synthetic {
            frames: 240,
            fps: 60,
            gop: 60,
            size: (1280, 720),
            tracks: 0,
            color: Color::default(),
        };
        let dir = std::env::temp_dir().join(format!("glint-drag-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a folder");
        let clip = dir.join("clip.mp4");
        std::fs::write(&clip, synthetic_clip(spec)).expect("written");
        let mut decoder = glint_encode::mf_video::Decoder::open(&clip, &device).expect("opens");
        // One seek a frame at 360 Hz, the playhead a frame on each time, for a second.
        let frame = Duration::from_micros(2_778);
        let step = Duration::from_nanos(1_000_000_000 / 60);
        let (from, to) = (Duration::from_millis(500), Duration::from_millis(3_500));
        let mut at = from;
        let mut shown = 0;
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(1) {
            at = if at + step > to { from } else { at + step };
            decoder.seek(at);
            let next = Instant::now() + frame;
            while Instant::now() < next {
                if decoder.take(at).is_some() {
                    shown += 1;
                }
                std::thread::sleep(Duration::from_micros(250));
            }
        }
        // Let go, paused: nothing moves, and the window draws on only while the
        // decoder says a seek is settling. When it stops, the last place shows.
        let until = Instant::now() + Duration::from_secs(5);
        let mut last = None;
        loop {
            let settling = decoder.settling();
            if let Some(frame) = decoder.take(at) {
                last = Some(frame.time);
            }
            if !settling {
                break;
            }
            assert!(Instant::now() < until, "still settling on {at:?}; {last:?}");
            std::thread::sleep(Duration::from_millis(1));
        }
        eprintln!("  {shown} pictures during a one-second drag; let go at {at:?}, shown {last:?}");
        let _ = std::fs::remove_dir_all(&dir);
        assert!(shown >= 2, "{shown} pictures in a one-second drag");
        assert!(
            last.is_some_and(|t| t.abs_diff(at) < step),
            "let go at {at:?}, the picture left at {last:?}"
        );
    }

    /// The player's second decoder is sent to a dissolve's start a second ahead, and
    /// nothing takes a picture from it until the dissolve comes. The seek gets there
    /// meanwhile, so the first picture taken is the dissolve's own, and a window
    /// that draws on while a seek settles stops.
    #[test]
    fn a_seek_settles_with_no_picture_taken() {
        use crate::soft::{Synthetic, synthetic_clip};
        use std::time::{Duration, Instant};
        glint_encode::mf::startup().expect("Media Foundation");
        let device = warp();
        let spec = Synthetic {
            frames: 240,
            fps: 60,
            gop: 60,
            size: (256, 144),
            tracks: 0,
            color: Color::default(),
        };
        let dir = std::env::temp_dir().join(format!("glint-poll-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a folder");
        let clip = dir.join("clip.mp4");
        std::fs::write(&clip, synthetic_clip(spec)).expect("written");
        let mut decoder = glint_encode::mf_video::Decoder::open(&clip, &device).expect("opens");
        let at = Duration::from_secs(3);
        decoder.seek(at);
        let until = Instant::now() + Duration::from_secs(5);
        while decoder.settling() && Instant::now() < until {
            decoder.poll();
            std::thread::sleep(Duration::from_millis(1));
        }
        let settled = !decoder.settling();
        let first = decoder.take(at).map(|f| f.time);
        drop(decoder);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(settled, "still settling after 5 s with nothing taken");
        assert!(
            first.is_some_and(|t| t.abs_diff(at) < Duration::from_millis(17)),
            "the first picture taken is {first:?}"
        );
    }

    /// Playing faster than the PC decodes: pictures are left out up to a keyframe, so
    /// what shows stays near what is heard. Decoded one by one, they would fall behind
    /// for as long as it plays: here by most of the clip.
    #[test]
    fn a_decoder_slower_than_playing_leaves_pictures_out() {
        use crate::soft::{Synthetic, synthetic_clip};
        use std::time::{Duration, Instant};
        glint_encode::mf::startup().expect("Media Foundation");
        let device = warp();
        let spec = Synthetic {
            frames: 1_800,
            fps: 60,
            gop: 60,
            size: (320, 180),
            tracks: 0,
            color: Color::default(),
        };
        let dir = std::env::temp_dir().join(format!("glint-late-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a folder");
        let clip = dir.join("clip.mp4");
        std::fs::write(&clip, synthetic_clip(spec)).expect("written");
        let mut decoder = glint_encode::mf_video::Decoder::open(&clip, &device).expect("opens");
        // Thirty seconds in 0.6 s, 50 times as fast.
        let started = Instant::now();
        let (mut last, mut shown) = (Duration::ZERO, 0);
        let at = loop {
            let at = started.elapsed() * 50;
            if at > Duration::from_secs(28) {
                break at;
            }
            if let Some(frame) = decoder.take(at) {
                assert!(frame.time >= last, "back from {last:?} to {:?}", frame.time);
                (last, shown) = (frame.time, shown + 1);
            }
            std::thread::sleep(Duration::from_millis(2));
        };
        drop(decoder);
        let _ = std::fs::remove_dir_all(&dir);
        eprintln!("  {shown} pictures shown; at {at:?} the last was {last:?}");
        assert!(last > at / 2, "at {at:?} the picture was {last:?}");
    }

    /// A video source plays its file round and round, as Studio's does: at each
    /// round's start the decoder seeks back to the start, and pictures come from
    /// there again in every round.
    #[test]
    fn a_looped_video_starts_over_each_round() {
        use crate::soft::{Synthetic, synthetic_clip};
        use std::time::{Duration, Instant};
        glint_encode::mf::startup().expect("Media Foundation");
        let device = warp();
        let spec = Synthetic {
            frames: 30,
            fps: 60,
            gop: 15,
            size: (256, 144),
            tracks: 0,
            color: Color::default(),
        };
        let dir = std::env::temp_dir().join(format!("glint-loop-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a folder");
        let clip = dir.join("clip.mp4");
        std::fs::write(&clip, synthetic_clip(spec)).expect("written");
        let mut decoder = glint_encode::mf_video::Decoder::open(&clip, &device).expect("opens");
        let length = decoder.duration().expect("a duration");
        // Three rounds, a frame each 16 ms, as the source's capture ticks.
        let mut shown: Vec<Vec<Duration>> = vec![Vec::new(); 3];
        let started = Instant::now();
        let mut round = 0;
        while started.elapsed() < length * 3 {
            let played = started.elapsed();
            let now = usize::try_from(played.as_nanos() / length.as_nanos()).unwrap_or(0);
            if now != round {
                round = now;
                decoder.seek(Duration::ZERO);
            }
            let at = Duration::from_nanos(
                u64::try_from(played.as_nanos() % length.as_nanos()).unwrap_or(0),
            );
            if let Some(frame) = decoder.take(at) {
                shown[round.min(2)].push(frame.time);
            }
            std::thread::sleep(Duration::from_millis(16));
        }
        let _ = std::fs::remove_dir_all(&dir);
        for (n, times) in shown.iter().enumerate() {
            eprintln!(
                "  round {n}: {} pictures, {:?} to {:?}",
                times.len(),
                times.first(),
                times.last()
            );
            assert!(times.len() >= 5, "round {n}: {times:?}");
            assert!(times[0] < length / 4, "round {n} starts at {:?}", times[0]);
            assert!(
                *times.last().expect("some") > length / 2,
                "round {n}: {times:?}"
            );
        }
    }

    /// `glint doctor`'s test encode goes through the encoder Glint would record
    /// with, of whichever maker: here Windows' software H.264 encoder, through
    /// Media Foundation as NVENC and Quick Sync are. Every frame comes out, a
    /// keyframe each second, the first carrying its parameter sets.
    #[test]
    fn the_doctors_encode_runs_through_any_encoder() {
        glint_encode::mf::startup().expect("Media Foundation");
        let device = warp();
        let settings = Settings {
            codec: Codec::H264,
            rate_control: RateControl::Cbr,
            bitrate: 2_000_000,
            peak: 2_000_000,
            depth: None,
            color: Color::default(),
            qp: 0,
            fps: 30,
            gop_frames: 30,
            width: 320,
            height: 180,
        };
        let p = gpu::probe(&device, EncoderChoice::Software, settings, 60).expect("encodes");
        eprintln!(
            "  {}: {} packets, {} keyframes, {} bytes",
            p.backend, p.packets, p.keyframes, p.bytes
        );
        assert_eq!((p.packets, p.keyframes), (60, 2));
        assert_eq!(p.settings.codec, Codec::H264);
        assert!(p.bytes > 0 && !p.keyframe.is_empty());
        assert!(
            glint_mux::nal::split_annex_b(&p.keyframe)
                .iter()
                .any(|&u| glint_mux::nal::kind(Codec::H264, u) == glint_mux::nal::Kind::Sps),
            "a keyframe without its parameter sets"
        );
    }

    /// A main display 5120 wide is recorded in H.264 at a size every encoder takes: the
    /// one opened says which, and the scene is drawn at it.
    #[test]
    fn a_display_wider_than_h264_opens_an_encoder_at_a_size_it_takes() {
        glint_encode::mf::startup().expect("Media Foundation");
        let encode = glint_core::config::Encode::default();
        let settings = Settings::from_config(&encode, 5120, 1440, 30);
        let mut encoder =
            gpu::open(&warp(), EncoderChoice::Software, settings).expect("an encoder opens");
        let opened = encoder.settings();
        assert_eq!((opened.width, opened.height), (4096, 1152));
        assert_eq!(encoder.stream(), opened.stream());
        assert!(encoder.flush().expect("it finishes").is_empty());
    }

    /// A picture brought back from the graphics card is read two pictures after it was
    /// copied, when the card has long finished it: waiting for the newest would hold the
    /// recording up behind the game. Each still comes with its own time and word on a
    /// keyframe, in order, the last ones at the end.
    #[test]
    fn a_processor_encoder_reads_each_picture_two_later_and_misses_none() {
        use glint_encode::download::Download;
        use glint_encode::upload::Upload;
        use glint_encode::{EncodeError, Encoder};
        use std::collections::VecDeque;
        use std::sync::Arc;

        /// Gives back each picture's first luma byte in place of a stream.
        struct Luma(Settings, VecDeque<glint_core::media::Packet>);
        impl Encoder for Luma {
            type Image = Arc<Vec<u8>>;
            fn stream(&self) -> glint_core::media::StreamInfo {
                self.0.stream()
            }
            fn backend(&self) -> String {
                "luma".into()
            }
            fn settings(&self) -> Settings {
                self.0
            }
            fn encode(
                &mut self,
                image: &Arc<Vec<u8>>,
                time: Timestamp,
                keyframe: bool,
            ) -> Result<(), EncodeError> {
                self.1.push_back(glint_core::media::Packet {
                    time,
                    keyframe,
                    data: Arc::from([image[0], image[image.len() * 2 / 3 - 1]]),
                });
                Ok(())
            }
            fn receive(&mut self) -> Result<Option<glint_core::media::Packet>, EncodeError> {
                Ok(self.1.pop_front())
            }
            fn flush(&mut self) -> Result<Vec<glint_core::media::Packet>, EncodeError> {
                Ok(self.1.drain(..).collect())
            }
        }

        let encode = glint_core::config::Encode::default();
        let settings = Settings::from_config(&encode, 64, 32, 30);
        let device = warp();
        let inner = Download::new(&device, Luma(settings, VecDeque::new())).expect("reads back");
        let mut encoder = Upload::new(&device, inner).expect("uploads");
        let at = |n: u64| Timestamp::from_nanos(n * 33_333_333);
        let mut came = Vec::new();
        for n in 0..10u64 {
            let picture = glint_core::media::Bgra {
                width: 64,
                height: 32,
                data: Arc::from([20 * n as u8, 20 * n as u8, 20 * n as u8, 255].repeat(64 * 32)),
            };
            encoder
                .encode(&picture, at(n), n % 4 == 0)
                .expect("encodes");
            while let Some(packet) = encoder.receive().expect("gives") {
                came.push(packet);
            }
            assert_eq!(
                came.len(),
                (n as usize + 1).saturating_sub(2),
                "picture {n}"
            );
        }
        came.extend(encoder.flush().expect("finishes"));
        let times: Vec<Timestamp> = came.iter().map(|p| p.time).collect();
        assert_eq!(times, (0..10).map(at).collect::<Vec<_>>());
        for (n, packet) in came.iter().enumerate() {
            assert_eq!(packet.keyframe, n % 4 == 0, "picture {n}");
            assert_eq!(packet.data[0], packet.data[1], "one shade all over");
        }
        assert!(
            came.windows(2).all(|w| w[0].data[0] < w[1].data[0]),
            "each its own picture"
        );
    }

    /// The time of every picture left in `reader`.
    fn times(reader: &mut VideoReader) -> Result<Vec<i64>, String> {
        let mut times = Vec::new();
        while let Some(p) = reader.read()? {
            times.push(p.time);
        }
        Ok(times)
    }

    /// A clip Windows refuses: read by FFmpeg, in order and in the player's
    /// decoder, from the start and after a seek to 1 s.
    fn played_by_ffmpeg(path: &Path, name: &str, device: &ID3D11Device) {
        use std::time::Duration;
        let chosen = VideoReader::open(path, device, None).expect("FFmpeg reads it");
        assert_eq!(chosen.engine(), Engine::Ffmpeg, "{name}");
        let mut decoder = glint_encode::mf_video::Decoder::open(path, device).expect("opens");
        let first = frame_at(&mut decoder, Duration::ZERO, name);
        decoder.seek(Duration::from_secs(1));
        let second = frame_at(&mut decoder, Duration::from_secs(1), name);
        eprintln!(
            "  read by FFmpeg; the player's decoder: {first:?}, then {second:?} after a seek to 1 s"
        );
        assert_eq!(first, Duration::ZERO, "{name}");
        assert!(
            second.abs_diff(Duration::from_secs(1)) < Duration::from_millis(40),
            "{name}: {second:?}"
        );
    }

    /// The time of the picture the player's decoder gives for `at`, once it has one.
    fn frame_at(
        decoder: &mut glint_encode::mf_video::Decoder,
        at: std::time::Duration,
        name: &str,
    ) -> std::time::Duration {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            if let Some(frame) = decoder.take(at) {
                return frame.time;
            }
            assert!(
                std::time::Instant::now() < until,
                "{name}: no picture for {at:?}"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// The size of the first picture, the reader put back at the start.
    fn size_of_first(reader: &mut VideoReader) -> (u32, u32) {
        let first = reader.read().expect("decodes").expect("a picture");
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: fills a plain struct.
        unsafe { first.texture.GetDesc(&mut desc) };
        reader.seek(0).expect("seeks");
        (desc.Width, desc.Height)
    }

    /// Windows' software device (WARP): Direct3D on the processor, no GPU.
    fn warp() -> ID3D11Device {
        let mut device = None;
        // SAFETY: the out parameter receives the device.
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_WARP,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                None,
            )
        }
        .expect("a WARP device");
        device.expect("a device")
    }

    /// a picture an export hands its encoder is one the encoder can
    /// convert to NV12 itself: each re-encoded export failed
    /// at its first frame with "NV12 picture view: The parameter is incorrect".
    /// Windows' software H.264 encoder takes it here, on WARP, at the square
    /// share's 1080 by 1080, so the check runs on the processor.
    #[test]
    fn an_export_s_picture_reaches_an_encoder_that_converts_it_to_nv12() {
        glint_encode::mf::startup().expect("Media Foundation");
        let device = warp();
        let size = (1080, 1080);
        let pixels = vec![128u8; 1080 * 1080 * 4];
        let data = D3D11_SUBRESOURCE_DATA {
            pSysMem: pixels.as_ptr().cast(),
            SysMemPitch: size.0 * 4,
            SysMemSlicePitch: 0,
        };
        let mut texture = None;
        // SAFETY: `data` is `size.0 * 4` bytes a row for `size.1` rows and outlives
        // the call; the out parameter receives the texture.
        unsafe {
            device.CreateTexture2D(
                &picture(size, D3D11_USAGE_DEFAULT, 0),
                Some(&raw const data),
                Some(&mut texture),
            )
        }
        .expect("the picture");
        let texture = texture.expect("a texture");
        let settings = Settings {
            codec: Codec::H264,
            rate_control: RateControl::Cbr,
            bitrate: 4_969_000,
            peak: 4_969_000,
            depth: None,
            color: Color::default(),
            qp: 0,
            fps: 60,
            gop_frames: 60,
            width: size.0,
            height: size.1,
        };
        let mut encoder =
            gpu::open_in_codec(&device, EncoderChoice::Software, settings).expect("opens");
        for n in 0..3u64 {
            encoder
                .encode(&texture, Timestamp::from_nanos(n * 16_666_667), n == 0)
                .expect("encodes");
        }
        let packets = encoder.flush().expect("flushes");
        assert!(
            packets.first().is_some_and(|p| p.keyframe),
            "{}",
            packets.len()
        );
    }
}
