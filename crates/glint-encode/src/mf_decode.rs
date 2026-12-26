//! AAC-LC decode through Media Foundation's in-box decoder: raw AAC frames in,
//! interleaved stereo float out. The player plays clips with it and exports re-mix
//! with it.
//!
//! Also the picture format the player's and the exporter's video readers ask for
//! ([`bgra_at_display_size`]).
//!
//! FFI module: `unsafe` is allowed here only. Each block states its invariant.
#![expect(unsafe_code, reason = "FFI: each unsafe block states its invariant")]

use windows::Win32::Media::MediaFoundation::{
    CLSID_MSAACDecMFT, IMFSample, IMFSourceReader, IMFSourceReaderEx, IMFTransform,
    MF_E_NOTACCEPTING, MF_E_TRANSFORM_NEED_MORE_INPUT, MF_MT_AAC_AUDIO_PROFILE_LEVEL_INDICATION,
    MF_MT_AAC_PAYLOAD_TYPE, MF_MT_AUDIO_BITS_PER_SAMPLE, MF_MT_AUDIO_NUM_CHANNELS,
    MF_MT_AUDIO_SAMPLES_PER_SECOND, MF_MT_FRAME_SIZE, MF_MT_MAJOR_TYPE,
    MF_MT_MINIMUM_DISPLAY_APERTURE, MF_MT_PIXEL_ASPECT_RATIO, MF_MT_SUBTYPE, MF_MT_USER_DATA,
    MF_XVP_DISABLE_FRC, MFAudioFormat_AAC, MFAudioFormat_Float, MFCreateMediaType,
    MFCreateMemoryBuffer, MFCreateSample, MFMediaType_Audio, MFMediaType_Video,
    MFT_CATEGORY_VIDEO_PROCESSOR, MFT_MESSAGE_COMMAND_FLUSH, MFT_MESSAGE_NOTIFY_BEGIN_STREAMING,
    MFT_OUTPUT_DATA_BUFFER, MFT_OUTPUT_STREAM_PROVIDES_SAMPLES, MFVideoArea, MFVideoFormat_ARGB32,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::core::{GUID, Interface};

/// Media Foundation's AAC decoder, raw AAC frames in, float out.
pub struct AacDecoder {
    transform: IMFTransform,
    channels: usize,
}

impl AacDecoder {
    /// A decoder for one track: its AudioSpecificConfig, rate and channels.
    pub fn new(config: &[u8], rate: u32, channels: u16) -> Result<Self, String> {
        let at =
            |step: &'static str| move |e: windows::core::Error| format!("AAC decoder, {step}: {e}");
        // SAFETY: the in-box decoder; its input type first, then one of the output
        // types it offers for that input.
        unsafe {
            let transform: IMFTransform =
                CoCreateInstance(&CLSID_MSAACDecMFT, None, CLSCTX_INPROC_SERVER)
                    .map_err(at("create"))?;
            let input = MFCreateMediaType().map_err(at("input type"))?;
            input
                .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)
                .map_err(at("input type"))?;
            input
                .SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_AAC)
                .map_err(at("input type"))?;
            input
                .SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, u32::from(channels))
                .map_err(at("input type"))?;
            input
                .SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, rate)
                .map_err(at("input type"))?;
            input
                .SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)
                .map_err(at("input type"))?;
            input
                .SetUINT32(&MF_MT_AAC_PAYLOAD_TYPE, 0)
                .map_err(at("input type"))?;
            input
                .SetUINT32(&MF_MT_AAC_AUDIO_PROFILE_LEVEL_INDICATION, 0x29)
                .map_err(at("input type"))?;
            // HEAACWAVEINFO past WAVEFORMATEX: raw payload, profile 0x29 (AAC-LC),
            // then the AudioSpecificConfig.
            let mut user = vec![0u8, 0, 0x29, 0, 0, 0, 0, 0, 0, 0, 0, 0];
            user.extend_from_slice(config);
            input
                .SetBlob(&MF_MT_USER_DATA, &user)
                .map_err(at("input type"))?;
            transform
                .SetInputType(0, &input, 0)
                .map_err(at("set input type"))?;
            let mut chosen = None;
            let mut i = 0;
            while let Ok(offered) = transform.GetOutputAvailableType(0, i) {
                if offered.GetGUID(&MF_MT_SUBTYPE).ok() == Some(MFAudioFormat_Float) {
                    chosen = Some(offered);
                    break;
                }
                i += 1;
            }
            let output = chosen.ok_or("AAC decoder: no float output")?;
            transform
                .SetOutputType(0, &output, 0)
                .map_err(at("set output type"))?;
            let channels = output
                .GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS)
                .map_or(usize::from(channels), |c| c as usize);
            transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)
                .map_err(at("begin"))?;
            Ok(Self {
                transform,
                channels: channels.max(1),
            })
        }
    }

    /// Forgets everything fed (a seek).
    pub fn flush(&self) {
        // SAFETY: a plain message to our own transform.
        let _ = unsafe { self.transform.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0) };
    }

    /// Decodes one AAC frame stamped `time` (100 ns); returns every block the
    /// decoder had ready, each with its time, as interleaved stereo.
    pub fn decode(
        &self,
        frame: &[u8],
        time: i64,
        duration: i64,
    ) -> windows::core::Result<Vec<(i64, Vec<f32>)>> {
        let mut out = Vec::new();
        // SAFETY: the buffer is sized for `frame`, filled while locked and unlocked
        // before the sample goes to the decoder.
        let sample = unsafe {
            let buffer = MFCreateMemoryBuffer(frame.len() as u32)?;
            let mut ptr = std::ptr::null_mut();
            buffer.Lock(&mut ptr, None, None)?;
            std::ptr::copy_nonoverlapping(frame.as_ptr(), ptr, frame.len());
            let _ = buffer.Unlock();
            buffer.SetCurrentLength(frame.len() as u32)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(time)?;
            sample.SetSampleDuration(duration)?;
            sample
        };
        loop {
            // SAFETY: hands our own sample to our own transform.
            match unsafe { self.transform.ProcessInput(0, &sample, 0) } {
                Ok(()) => break,
                Err(e) if e.code() == MF_E_NOTACCEPTING => out.extend(self.drain()?),
                Err(e) => return Err(e),
            }
        }
        out.extend(self.drain()?);
        Ok(out)
    }

    fn drain(&self) -> windows::core::Result<Vec<(i64, Vec<f32>)>> {
        let mut out = Vec::new();
        loop {
            // SAFETY: an output sample of the size the decoder asks for is provided
            // when it does not provide its own; the result is copied out while locked.
            let block = unsafe {
                let info = self.transform.GetOutputStreamInfo(0)?;
                let provides = info.dwFlags & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32) != 0;
                let given: Option<IMFSample> = if provides {
                    None
                } else {
                    let s = MFCreateSample()?;
                    s.AddBuffer(&MFCreateMemoryBuffer(info.cbSize.max(65_536))?)?;
                    Some(s)
                };
                let mut buffers = [MFT_OUTPUT_DATA_BUFFER {
                    dwStreamID: 0,
                    pSample: std::mem::ManuallyDrop::new(given),
                    dwStatus: 0,
                    pEvents: std::mem::ManuallyDrop::new(None),
                }];
                let mut status = 0u32;
                let result = self.transform.ProcessOutput(0, &mut buffers, &mut status);
                let sample = std::mem::ManuallyDrop::take(&mut buffers[0].pSample);
                let _ = std::mem::ManuallyDrop::take(&mut buffers[0].pEvents);
                match result {
                    Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => break,
                    Err(e) => return Err(e),
                    Ok(()) => {}
                }
                let Some(sample) = sample else {
                    break;
                };
                let time = sample.GetSampleTime().unwrap_or(0);
                let buffer = sample.ConvertToContiguousBuffer()?;
                let mut ptr = std::ptr::null_mut();
                let mut len = 0u32;
                buffer.Lock(&mut ptr, None, Some(&mut len))?;
                let floats =
                    std::slice::from_raw_parts(ptr.cast::<f32>(), len as usize / 4).to_vec();
                let _ = buffer.Unlock();
                (time, floats)
            };
            out.push((block.0, stereo(&block.1, self.channels)));
        }
        Ok(out)
    }
}

/// Interleaved `channels` to interleaved stereo: mono doubled, extra channels
/// dropped.
pub fn stereo(samples: &[f32], channels: usize) -> Vec<f32> {
    match channels {
        2 => samples.to_vec(),
        1 => samples.iter().flat_map(|s| [*s, *s]).collect(),
        n => samples
            .chunks(n)
            .flat_map(|f| [f[0], f.get(1).copied().unwrap_or(f[0])])
            .collect(),
    }
}

/// Asks `reader`'s video `stream` for BGRA pictures at the size the file shows
/// (its minimum display aperture), not the size it is coded at, and returns that
/// size.
///
/// Left to itself, the video processor keeps the coded size and centres the shown
/// picture in it between black bars: an 810-wide HEVC picture is coded 832 wide,
/// 1080p H.264 is coded 1088 tall. A copy from the texture's corner would then be
/// shifted by half the difference (11 px for a 9:16
/// export of a 16:9 clip). Asked for the shown size, it hands back exactly the shown picture.
pub fn bgra_at_display_size(
    reader: &IMFSourceReader,
    stream: u32,
) -> windows::core::Result<(u32, u32)> {
    bgra_at(reader, stream, None)
}

/// Asks `reader`'s video `stream` for BGRA pictures of `size`: the shown picture
/// stretched to fill it, for a share's smaller picture. The output's pixel
/// aspect is set so its picture has the shown picture's shape exactly; otherwise a
/// size a pixel off that shape would come with a bar. Returns the shown size.
pub fn bgra_scaled(
    reader: &IMFSourceReader,
    stream: u32,
    size: (u32, u32),
) -> windows::core::Result<(u32, u32)> {
    bgra_at(reader, stream, Some(size))
}

fn bgra_at(
    reader: &IMFSourceReader,
    stream: u32,
    size: Option<(u32, u32)>,
) -> windows::core::Result<(u32, u32)> {
    // SAFETY: plain media type queries and construction on a live reader. The
    // aperture blob is read into an `MFVideoArea`, exactly its size, which outlives
    // the call.
    let shown = unsafe {
        let native = reader.GetNativeMediaType(stream, 0)?;
        let coded = native.GetUINT64(&MF_MT_FRAME_SIZE)?;
        let mut shown = ((coded >> 32) as u32, coded as u32);
        let mut area = MFVideoArea::default();
        let blob = std::slice::from_raw_parts_mut(
            std::ptr::from_mut(&mut area).cast::<u8>(),
            size_of::<MFVideoArea>(),
        );
        if native
            .GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, blob, None)
            .is_ok()
            && area.Area.cx > 0
            && area.Area.cy > 0
        {
            shown = (area.Area.cx as u32, area.Area.cy as u32);
        }
        let media_type = MFCreateMediaType()?;
        media_type.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        media_type.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_ARGB32)?;
        let out = size.unwrap_or(shown);
        media_type.SetUINT64(
            &MF_MT_FRAME_SIZE,
            (u64::from(out.0) << 32) | u64::from(out.1),
        )?;
        if out != shown {
            // Pixel aspect = (shown w / shown h) / (out w / out h).
            let num = u64::from(shown.0) * u64::from(out.1);
            let den = u64::from(shown.1) * u64::from(out.0);
            let g = gcd(num, den).max(1);
            media_type.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, ((num / g) << 32) | (den / g))?;
        }
        reader.SetCurrentMediaType(stream, None, &media_type)?;
        shown
    };
    if let Err(error) = each_picture_as_it_is(reader, stream) {
        tracing::warn!(%error, "pictures may come at an even rate");
    }
    Ok(shown)
}

/// Has every picture of `reader`'s video `stream` come, at its own time. Windows'
/// video processor, which turns them to BGRA, evens their rate out by itself: of a clip
/// with frames missing, some pictures never came and the others had other times.
fn each_picture_as_it_is(reader: &IMFSourceReader, stream: u32) -> windows::core::Result<()> {
    let reader: IMFSourceReaderEx = reader.cast()?;
    for i in 0.. {
        let mut kind = GUID::zeroed();
        let mut transform = None;
        // SAFETY: both out parameters outlive the call; past the last transform it is an
        // error.
        let there =
            unsafe { reader.GetTransformForStream(stream, i, Some(&mut kind), &mut transform) };
        let Some(transform) = there.ok().and(transform) else {
            break;
        };
        if kind == MFT_CATEGORY_VIDEO_PROCESSOR {
            // SAFETY: a documented attribute of the video processor, a number.
            unsafe { transform.GetAttributes()?.SetUINT32(&MF_XVP_DISABLE_FRC, 1) }?;
        }
    }
    Ok(())
}

fn gcd(a: u64, b: u64) -> u64 {
    if b == 0 { a } else { gcd(b, a % b) }
}
