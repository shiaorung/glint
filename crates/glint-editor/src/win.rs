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
use glint_core::media::Bgra;
use glint_encode::Settings;
use glint_encode::audio::AudioEncoder;
use glint_encode::gpu::{self, GpuEncoder};
use glint_encode::mf::{MfAac, startup};
use glint_encode::mf_decode::{AacDecoder, bgra_at_display_size, bgra_scaled};
use glint_mux::mp4::{AudioTrack, File};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_SHADER_RESOURCE, D3D11_BOX, D3D11_CPU_ACCESS_READ, D3D11_MAP_READ,
    D3D11_MAPPED_SUBRESOURCE, D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE2D_DESC, D3D11_USAGE,
    D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Media::MediaFoundation::{
    IMFAttributes, IMFDXGIBuffer, IMFDXGIDeviceManager, IMFSample, IMFSourceReader,
    MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, MF_SOURCE_READER_ALL_STREAMS,
    MF_SOURCE_READER_D3D_MANAGER, MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING,
    MF_SOURCE_READER_FIRST_VIDEO_STREAM, MF_SOURCE_READERF_ENDOFSTREAM, MFCreateAttributes,
    MFCreateDXGIDeviceManager, MFCreateSourceReaderFromURL,
};
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::core::{GUID, HSTRING, Interface};

use crate::export::{AudioDecode, Backend, Each, ExportError, Mixer};

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;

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
    reader: Option<IMFSourceReader>,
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

    /// The reader, giving pictures of `asked` (`None`: the shown size).
    fn reader(&mut self, asked: Option<(u32, u32)>) -> Result<IMFSourceReader, ExportError> {
        if let Some(r) = &self.reader
            && self.asked == asked
        {
            return Ok(r.clone());
        }
        let reader = open_reader(&self.path, &self.device, asked).map_err(failed("open"))?;
        self.asked = asked;
        // The offset, from the first picture.
        let first = read(&reader)
            .map_err(failed("first picture"))?
            .ok_or_else(|| ExportError::Decode("the file has no pictures".into()))?;
        self.offset = Some(first.0 - self.times.first().copied().unwrap_or(0));
        self.reader = Some(reader.clone());
        Ok(reader)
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
        let reader = self.reader(asked)?;
        let offset = self.offset.unwrap_or(0);
        let target = self.shaped((w, h))?;
        let position = PROPVARIANT::from(self.times[from] + offset + SEEK_NUDGE);
        // SAFETY: GUID_NULL means 100 ns units; a VT_I8 position.
        unsafe { reader.SetCurrentPosition(&GUID::zeroed(), &position) }.map_err(failed("seek"))?;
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
            let Some((time, texture, index, _sample)) = read(&reader).map_err(failed("decode"))?
            else {
                return Err(ExportError::Decode(format!(
                    "the file ended at sample {next} of {to}"
                )));
            };
            let i = self.index_at(time, offset);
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
            // decoder's surface); `_sample` keeps the surface alive until the copy is
            // queued.
            unsafe {
                self.context.CopySubresourceRegion(
                    &target,
                    0,
                    0,
                    0,
                    0,
                    &texture,
                    index,
                    Some(&region),
                );
            }
            each(i, &target)?;
            next += 1;
        }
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
        let staging = self.texture(
            (w, h),
            D3D11_USAGE_STAGING,
            D3D11_CPU_ACCESS_READ.0 as u32,
            None,
        )?;
        let context = self.context.clone();
        let mut got = false;
        self.pictures(from, at + 1, crop, (w, h), &mut |i, picture| {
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
        map(&self.context, &staging, (w, h)).map(Some)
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

fn open_reader(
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
    // Pictures at the size shown, so a copy from the corner is the picture; or
    // scaled whole to the size asked for.
    match asked {
        None => bgra_at_display_size(&reader, VIDEO)?,
        Some(size) => bgra_scaled(&reader, VIDEO, size)?,
    };
    Ok(reader)
}

/// The next picture: its time (100 ns), its texture and subresource, and the
/// sample that keeps them alive. `None` at the end.
fn read(
    reader: &IMFSourceReader,
) -> windows::core::Result<Option<(i64, ID3D11Texture2D, u32, IMFSample)>> {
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
        return Ok(Some((time, texture, index, sample)));
    }
}

/// A small picture of each keyframe of the video at `path` (the timeline's
/// filmstrip), fitted inside `fit`, handed to `each` with its time in the
/// file (µs) as it is read; `each` answering `false` stops. With more than `most`
/// keyframes, `most` of them spread from the first to the last (`film::spread`,
/// Clips' hover scrub). The file is only read.
pub fn filmstrip(
    device: ID3D11Device,
    path: &Path,
    fit: (u32, u32),
    most: usize,
    each: &mut dyn FnMut(u64, Bgra) -> bool,
) -> Result<(), ExportError> {
    let mut file = std::fs::File::open(path).map_err(|e| ExportError::Read(e.to_string()))?;
    let video = glint_mux::mp4::index(&mut file).map_err(|e| ExportError::Read(e.to_string()))?;
    let timescale = u64::from(video.track.timescale.max(1));
    let keys: Vec<(usize, u64)> = video
        .samples
        .iter()
        .enumerate()
        .filter(|(_, s)| s.sync)
        .map(|(i, s)| (i, s.time * 1_000_000 / timescale))
        .collect();
    let keys: Vec<(usize, u64)> = crate::film::spread(keys.len(), most)
        .into_iter()
        .map(|k| keys[k])
        .collect();
    let mut backend = WinBackend::new(device, path, video, 0)?;
    for (i, at) in keys {
        if let Some(picture) = backend.thumbnail(i, i, None)?
            && !each(at, picture.fit(fit.0, fit.1))
        {
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{D3D11_SUBRESOURCE_DATA, D3D11_USAGE_DEFAULT, ID3D11Device, picture};
    use glint_core::clock::Timestamp;
    use glint_core::config::EncoderChoice;
    use glint_core::media::{Codec, Color, RateControl};
    use glint_encode::{Settings, gpu};
    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_WARP;
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice,
    };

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
