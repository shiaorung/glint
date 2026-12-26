//! Video encode through Media Foundation: the GPU's own hardware
//! encoders as Windows lists them (NVIDIA's NVENC, Intel's Quick Sync, AMD's), and
//! Windows' software H.264 encoder.
//!
//! - **Hardware** encoders are asynchronous transforms on Glint's D3D11 device.
//!   Each frame is drawn into NV12 on the GPU (the converter AMF uses), copied into
//!   a small ring of textures, and handed over when the encoder asks for input. A
//!   ring slot is used again only once its frame has come out.
//! - **Software**: Windows' H.264 encoder is synchronous and reads system memory,
//!   so the NV12 picture is read back, two frames later (`download::ReadBack`).
//!
//! What it asks for comes from `mf_plan`; every keyframe carries its parameter
//! sets, so a clip can start at any of them.
//!
//! FFI module: `unsafe` is allowed here only. Each block states its invariant.
#![expect(unsafe_code, reason = "FFI: each unsafe block states its invariant")]

use std::collections::VecDeque;
use std::mem::ManuallyDrop;
use std::sync::Arc;
use std::time::{Duration, Instant};

use glint_core::clock::Timestamp;
use glint_core::media::{Codec, ColorRange, ColorSpace, Packet, StreamInfo};
use windows::Win32::Foundation::LUID;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_TEXTURE2D_DESC, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Media::MediaFoundation::{
    CLSID_MSH264EncoderMFT, CODECAPI_AVEncCommonMaxBitRate, CODECAPI_AVEncCommonMeanBitRate,
    CODECAPI_AVEncCommonQualityVsSpeed, CODECAPI_AVEncCommonRateControlMode,
    CODECAPI_AVEncMPVDefaultBPictureCount, CODECAPI_AVEncMPVGOPSize, CODECAPI_AVEncVideoEncodeQP,
    CODECAPI_AVEncVideoForceKeyFrame, CODECAPI_AVLowLatencyMode, ICodecAPI, IMF2DBuffer,
    IMFActivate, IMFDXGIDeviceManager, IMFMediaEventGenerator, IMFMediaType, IMFSample,
    IMFShutdown, IMFTransform, MEError, METransformDrainComplete, METransformHaveOutput,
    METransformNeedInput, MF_E_NO_EVENTS_AVAILABLE, MF_E_TRANSFORM_NEED_MORE_INPUT,
    MF_E_TRANSFORM_STREAM_CHANGE, MF_EVENT_FLAG_NO_WAIT, MF_EVENT_TYPE, MF_MT_AVG_BITRATE,
    MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE, MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE,
    MF_MT_MPEG_SEQUENCE_HEADER, MF_MT_MPEG2_PROFILE, MF_MT_PIXEL_ASPECT_RATIO, MF_MT_SUBTYPE,
    MF_MT_TRANSFER_FUNCTION, MF_MT_VIDEO_NOMINAL_RANGE, MF_MT_VIDEO_PRIMARIES, MF_MT_YUV_MATRIX,
    MF_TRANSFORM_ASYNC_UNLOCK, MFCreateAttributes, MFCreateDXGIDeviceManager,
    MFCreateDXGISurfaceBuffer, MFCreateMediaType, MFCreateMemoryBuffer, MFCreateSample,
    MFMediaType_Video, MFNominalRange_0_255, MFNominalRange_16_235, MFSampleExtension_CleanPoint,
    MFT_CATEGORY_VIDEO_ENCODER, MFT_ENUM_ADAPTER_LUID, MFT_ENUM_FLAG, MFT_ENUM_FLAG_HARDWARE,
    MFT_ENUM_FLAG_SORTANDFILTER, MFT_ENUM_HARDWARE_VENDOR_ID_Attribute,
    MFT_FRIENDLY_NAME_Attribute, MFT_MESSAGE_COMMAND_DRAIN, MFT_MESSAGE_NOTIFY_BEGIN_STREAMING,
    MFT_MESSAGE_NOTIFY_END_OF_STREAM, MFT_MESSAGE_NOTIFY_END_STREAMING,
    MFT_MESSAGE_NOTIFY_START_OF_STREAM, MFT_MESSAGE_SET_D3D_MANAGER, MFT_OUTPUT_DATA_BUFFER,
    MFT_OUTPUT_STREAM_PROVIDES_SAMPLES, MFT_REGISTER_TYPE_INFO, MFTEnum2, MFTEnumEx,
    MFVideoFormat_AV1, MFVideoFormat_H264, MFVideoFormat_HEVC, MFVideoFormat_NV12,
    MFVideoInterlace_Progressive, MFVideoPrimaries_BT709, MFVideoTransFunc_709,
    MFVideoTransFunc_sRGB, MFVideoTransferMatrix_BT709,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows::Win32::System::Variant::VARIANT;
use windows::core::{GUID, Interface, PWSTR};

use crate::amf::nv12::Nv12;
use crate::download::ReadBack;
use crate::fine_timer::FineTimer;
use crate::mf::startup;
use crate::mf_plan::{self, Asks, Control, Event, Keyframes, ParamSets, Stall, came_out};
use crate::{EncodeError, Encoder, Settings};

/// Frames a hardware encoder may hold at once: the ring of NV12 textures.
const RING: usize = 6;
/// How long a frame waits for room in the ring before it is dropped.
const ROOM_WAIT: Duration = Duration::from_millis(100);
/// How long a hardware encoder may go with no room for a frame before the encode
/// fails, so it is made again.
const STALL: Duration = Duration::from_secs(2);
/// How long a flush waits for the encoder to finish, in all: whoever stops a recording
/// waits for it. Where no frame may be lost, how long for each frame held.
const DRAIN_WAIT: Duration = Duration::from_secs(2);
/// Between looks at a busy encoder.
const POLL: Duration = Duration::from_micros(500);
/// 100 ns units a second: Media Foundation's time.
const HNS: i64 = 10_000_000;
const PROGRESSIVE: u32 = MFVideoInterlace_Progressive.0 as u32;
const BT709: u32 = MFVideoPrimaries_BT709.0 as u32;
const MATRIX_BT709: u32 = MFVideoTransferMatrix_BT709.0 as u32;
const TRANSFER_709: u32 = MFVideoTransFunc_709.0 as u32;
const TRANSFER_SRGB: u32 = MFVideoTransFunc_sRGB.0 as u32;
const RANGE_FULL: u32 = MFNominalRange_0_255.0 as u32;
const RANGE_LIMITED: u32 = MFNominalRange_16_235.0 as u32;

fn fail(what: &str, e: &windows::core::Error) -> EncodeError {
    EncodeError::Backend(format!("{what}: {e}"))
}

/// An encoder maker Windows offers: a GPU maker's hardware encoders, or Windows'
/// own software one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    /// The maker's PCI vendor as Windows names it (`VEN_10DE`); `None` for
    /// Windows' software encoder.
    pub vendor: Option<String>,
    /// Its first encoder's own name, as Windows lists it.
    pub name: String,
    /// The codecs it encodes, H.264 first.
    pub codecs: Vec<Codec>,
}

/// The subtype a codec's stream has.
fn subtype(codec: Codec) -> GUID {
    match codec {
        Codec::H264 => MFVideoFormat_H264,
        Codec::Hevc => MFVideoFormat_HEVC,
        Codec::Av1 => MFVideoFormat_AV1,
    }
}

/// The encoders Windows lists for `codec` from NV12, with `flags`: on the adapter
/// `on` alone, if given.
fn enumerate(codec: Codec, flags: MFT_ENUM_FLAG, on: Option<LUID>) -> Vec<IMFActivate> {
    let input = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: MFVideoFormat_NV12,
    };
    let output = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: subtype(codec),
    };
    let mut list: *mut Option<IMFActivate> = std::ptr::null_mut();
    let mut count = 0u32;
    // SAFETY: the type infos and the attribute store live through the call, and the
    // LUID is read as the 8 plain bytes it is; on success `list` holds `count`
    // activation objects allocated by COM, each taken out once and the array freed.
    unsafe {
        let listed = match on {
            // One adapter's: an attribute store holding its LUID's bytes.
            Some(luid) => {
                let mut attributes = None;
                let made = MFCreateAttributes(&mut attributes, 1).and_then(|()| {
                    let attributes = attributes.ok_or_else(windows::core::Error::empty)?;
                    let bytes = std::slice::from_raw_parts(
                        (&raw const luid).cast::<u8>(),
                        std::mem::size_of::<LUID>(),
                    );
                    attributes.SetBlob(&MFT_ENUM_ADAPTER_LUID, bytes)?;
                    Ok(attributes)
                });
                made.and_then(|attributes| {
                    MFTEnum2(
                        MFT_CATEGORY_VIDEO_ENCODER,
                        flags,
                        Some(&input),
                        Some(&output),
                        &attributes,
                        &mut list,
                        &mut count,
                    )
                })
            }
            None => MFTEnumEx(
                MFT_CATEGORY_VIDEO_ENCODER,
                flags,
                Some(&input),
                Some(&output),
                &mut list,
                &mut count,
            ),
        };
        if listed.is_err() || list.is_null() {
            return Vec::new();
        }
        let found = (0..count as usize)
            .filter_map(|i| (*list.add(i)).take())
            .collect();
        CoTaskMemFree(Some(list as *const _));
        found
    }
}

/// A string attribute of an activation object.
fn text(activate: &IMFActivate, key: &GUID) -> Option<String> {
    let mut value = PWSTR::null();
    let mut len = 0u32;
    // SAFETY: on success COM allocated `value`, read once and freed here.
    unsafe {
        activate
            .GetAllocatedString(key, &mut value, &mut len)
            .ok()?;
        let read = value.to_string().ok();
        CoTaskMemFree(Some(value.0 as *const _));
        read
    }
}

/// Every encoder maker Windows offers here: each GPU maker's hardware encoders
/// (one offer however many codecs), then Windows' software H.264 encoder.
pub fn offers() -> Vec<Offer> {
    if startup().is_err() {
        return Vec::new();
    }
    let mut out: Vec<Offer> = Vec::new();
    for codec in [Codec::H264, Codec::Hevc, Codec::Av1] {
        let hardware = MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER;
        for activate in enumerate(codec, hardware, None) {
            let vendor = text(&activate, &MFT_ENUM_HARDWARE_VENDOR_ID_Attribute);
            match out.iter_mut().find(|o| o.vendor == vendor) {
                Some(offer) if !offer.codecs.contains(&codec) => offer.codecs.push(codec),
                Some(_) => {}
                None => out.push(Offer {
                    vendor,
                    name: text(&activate, &MFT_FRIENDLY_NAME_Attribute).unwrap_or_default(),
                    codecs: vec![codec],
                }),
            }
        }
    }
    // SAFETY: creates and drops the in-box encoder, to see it is there.
    let software: windows::core::Result<IMFTransform> =
        unsafe { CoCreateInstance(&CLSID_MSH264EncoderMFT, None, CLSCTX_INPROC_SERVER) };
    if software.is_ok() {
        out.push(Offer {
            vendor: None,
            name: String::new(),
            codecs: vec![Codec::H264],
        });
    }
    out
}

/// An encoder Media Foundation made, shut down when this is dropped: when the encoder
/// is done with, and when it refuses part of its set-up on the way to opening.
struct Made {
    transform: IMFTransform,
    /// What a hardware encoder was activated through.
    activate: Option<IMFActivate>,
}

impl Drop for Made {
    fn drop(&mut self) {
        // SAFETY: the encoder is done with: streaming ends, and an encoder
        // Media Foundation activated is shut down through its activation object,
        // which frees its threads and the GPU's encode session.
        unsafe {
            let _ = self
                .transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
            if let Some(activate) = &self.activate {
                let _ = activate.ShutdownObject();
            } else if let Ok(shutdown) = self.transform.cast::<IMFShutdown>() {
                let _ = shutdown.Shutdown();
            }
        }
    }
}

/// A Media Foundation video encoder fed D3D11 textures.
pub struct MfEncoder {
    /// First, so it is shut down before anything it works on goes.
    _made: Made,
    settings: Settings,
    name: String,
    transform: IMFTransform,
    api: Option<ICodecAPI>,
    /// The hardware encoder's events; `None` for the software one.
    events: Option<IMFMediaEventGenerator>,
    context: ID3D11DeviceContext,
    nv12: Nv12,
    /// Hardware: the textures frames wait in until they have come out.
    ring: Vec<ID3D11Texture2D>,
    /// Software: the pictures on their way back into system memory.
    back: Option<ReadBack>,
    /// Kept so the hardware encoder's device stays bound.
    _manager: Option<IMFDXGIDeviceManager>,
    /// Hardware: frames made and not yet taken, with whether each is a keyframe.
    waiting: VecDeque<(IMFSample, bool)>,
    /// Hardware: what the encoder asked for and has not had.
    asks: Asks,
    /// Each frame's time in, by its sample time.
    times: VecDeque<(i64, Timestamp)>,
    base: Option<Timestamp>,
    fed: u64,
    out: u64,
    /// Hardware: whether it has stopped taking frames.
    stall: Stall,
    /// Hardware: the keyframes asked for.
    keyframes: Keyframes,
    sets: ParamSets,
    pending: VecDeque<Packet>,
    /// Hardware: how long a frame waits for room before it is dropped.
    wait: Duration,
    /// Hardware: held while it runs, as makers' encoders sleep between frames.
    _fine: Option<FineTimer>,
}

// SAFETY: Media Foundation transforms and D3D11 objects are free-threaded (the
// device is multithread protected); the encoder is used by one thread at a time,
// through `&mut self`.
unsafe impl Send for MfEncoder {}

/// `vendor`'s hardware encoder for `codec`, activated and unlocked, and its name.
fn hardware_encoder(
    codec: Codec,
    vendor: &str,
    device: &ID3D11Device,
) -> Result<(Made, String), EncodeError> {
    let hardware = MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER;
    let of_vendor = |a: &IMFActivate| {
        text(a, &MFT_ENUM_HARDWARE_VENDOR_ID_Attribute)
            .is_some_and(|v| v.eq_ignore_ascii_case(vendor))
    };
    // The encoder on the adapter Glint's device is on: a laptop's NVIDIA encoder
    // cannot read the integrated GPU's textures. Where Windows lists none for the
    // adapter (no list by adapter), any of the maker's.
    let here = adapter_of(device).map(|luid| enumerate(codec, hardware, Some(luid)));
    let activate = match here {
        Some(listed) if !listed.is_empty() => {
            listed.into_iter().find(of_vendor).ok_or_else(|| {
                EncodeError::Unsupported(format!("no {vendor} encoder for {codec:?} on this GPU"))
            })?
        }
        _ => enumerate(codec, hardware, None)
            .into_iter()
            .find(of_vendor)
            .ok_or_else(|| {
                EncodeError::Unsupported(format!("no {vendor} encoder for {codec:?}"))
            })?,
    };
    let name = text(&activate, &MFT_FRIENDLY_NAME_Attribute).unwrap_or_default();
    // SAFETY: activates the listed encoder; an asynchronous transform is unlocked
    // before any other call, as Media Foundation requires.
    let made = unsafe {
        let made = Made {
            transform: activate
                .ActivateObject()
                .map_err(|e| fail("activate", &e))?,
            activate: Some(activate),
        };
        let attributes = made
            .transform
            .GetAttributes()
            .map_err(|e| fail("attributes", &e))?;
        attributes
            .SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)
            .map_err(|e| fail("unlock", &e))?;
        made
    };
    Ok((made, name))
}

/// The LUID of the adapter `device` is on.
fn adapter_of(device: &ID3D11Device) -> Option<LUID> {
    // SAFETY: plain DXGI queries on our own device.
    unsafe {
        let dxgi: IDXGIDevice = device.cast().ok()?;
        let adapter = dxgi.GetAdapter().ok()?;
        Some(adapter.GetDesc().ok()?.AdapterLuid)
    }
}

/// Windows' in-box software encoder, which makes H.264 only, and its name.
fn software_encoder(codec: Codec) -> Result<(Made, String), EncodeError> {
    if codec != Codec::H264 {
        return Err(EncodeError::Unsupported(format!(
            "the software encoder makes H.264, not {codec:?}"
        )));
    }
    // SAFETY: creates the in-box encoder.
    let transform: IMFTransform =
        unsafe { CoCreateInstance(&CLSID_MSH264EncoderMFT, None, CLSCTX_INPROC_SERVER) }
            .map_err(|e| fail("software encoder", &e))?;
    let made = Made {
        transform,
        activate: None,
    };
    Ok((made, "Microsoft H.264".to_owned()))
}

/// The device's context, and the textures the encoder works in: a ring of NV12
/// textures a hardware encoder reads, or the way back into system memory for the
/// software encoder.
fn textures(
    device: &ID3D11Device,
    nv12: &Nv12,
    hardware: bool,
) -> Result<(ID3D11DeviceContext, Vec<ID3D11Texture2D>, Option<ReadBack>), EncodeError> {
    // SAFETY: plain descriptions; out parameters receive the textures.
    unsafe {
        let context = device
            .GetImmediateContext()
            .map_err(|e| fail("context", &e))?;
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        // The converter's own texture, described, for textures like it.
        nv12.texture().GetDesc(&mut desc);
        if !hardware {
            let back = ReadBack::new(device, nv12.texture(), (desc.Width, desc.Height))?;
            return Ok((context, Vec::new(), Some(back)));
        }
        let make = || -> Result<ID3D11Texture2D, EncodeError> {
            let mut texture = None;
            device
                .CreateTexture2D(&desc, None, Some(&mut texture))
                .map_err(|e| fail("texture", &e))?;
            texture.ok_or_else(|| EncodeError::Backend("no texture".into()))
        };
        let ring = (0..RING).map(|_| make()).collect::<Result<_, _>>()?;
        Ok((context, ring, None))
    }
}

/// Hands `device` to the hardware encoder, which reads Glint's textures; the manager
/// is kept as long as the encoder is.
fn hand_device(
    transform: &IMFTransform,
    device: &ID3D11Device,
) -> Result<IMFDXGIDeviceManager, EncodeError> {
    let mut token = 0u32;
    let mut manager = None;
    // SAFETY: out parameters; the manager holds the device, and is kept as long as
    // the encoder is.
    unsafe {
        MFCreateDXGIDeviceManager(&mut token, &mut manager)
            .map_err(|e| fail("device manager", &e))?;
        let manager = manager.ok_or_else(|| EncodeError::Backend("no device manager".into()))?;
        manager
            .ResetDevice(device, token)
            .map_err(|e| fail("device", &e))?;
        transform
            .ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, manager.as_raw() as usize)
            .map_err(|e| fail("set device", &e))?;
        Ok(manager)
    }
}

impl MfEncoder {
    /// Opens `vendor`'s hardware encoder for `settings`' codec, or Windows'
    /// software H.264 encoder for `None`, on `device`. A value the encoder refuses
    /// is left as it chose: the settings then report no depth.
    pub fn new(
        device: &ID3D11Device,
        vendor: Option<&str>,
        settings: Settings,
    ) -> Result<Self, EncodeError> {
        startup()?;
        let codec = settings.codec;
        let (w, h) = (settings.width, settings.height);
        let (made, name) = match vendor {
            Some(vendor) => hardware_encoder(codec, vendor, device)?,
            None => software_encoder(codec)?,
        };
        let transform = made.transform.clone();
        // The hardware encoder reads Glint's textures: it gets the device.
        let manager = match vendor {
            Some(_) => Some(hand_device(&transform, device)?),
            None => None,
        };
        let api: Option<ICodecAPI> = transform.cast().ok();
        // Rate control first: some encoders take it only before their types.
        let mut refused = Vec::new();
        for control in mf_plan::controls(&settings) {
            if !set(api.as_ref(), control) {
                refused.push(control);
            }
        }
        // SAFETY: types built here and handed over; output before input, as encoders
        // require.
        unsafe {
            let output = media_type(&settings, subtype(codec))?;
            output
                .SetUINT32(
                    &MF_MT_AVG_BITRATE,
                    settings.bitrate.min(u64::from(u32::MAX)) as u32,
                )
                .map_err(|e| fail("bitrate", &e))?;
            if let Some(profile) = mf_plan::profile_code(&settings) {
                let _ = output.SetUINT32(&MF_MT_MPEG2_PROFILE, profile);
            }
            transform
                .SetOutputType(0, &output, 0)
                .map_err(|e| fail("output type", &e))?;
            transform
                .SetInputType(0, &media_type(&settings, MFVideoFormat_NV12)?, 0)
                .map_err(|e| fail("input type", &e))?;
        }
        // Again after the types, for encoders that take them only then.
        for control in std::mem::take(&mut refused) {
            if !set(api.as_ref(), control) {
                refused.push(control);
            }
        }
        if !refused.is_empty() {
            tracing::warn!(?refused, %name, "the encoder refused part of the settings");
        }
        let mut sets = ParamSets::default();
        if let Some(header) = sequence_header(&transform) {
            sets.learn(codec, &header);
        }
        // SAFETY: the transform is set up; streaming starts.
        unsafe {
            transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)
                .map_err(|e| fail("begin streaming", &e))?;
            transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)
                .map_err(|e| fail("start of stream", &e))?;
        }
        let events = match vendor {
            Some(_) => Some(
                transform
                    .cast::<IMFMediaEventGenerator>()
                    .map_err(|e| fail("events", &e))?,
            ),
            None => None,
        };
        let nv12 = Nv12::new(device, (w, h), settings.color).map_err(EncodeError::Backend)?;
        let (context, ring, back) = textures(device, &nv12, vendor.is_some())?;
        let settings = if refused.is_empty() {
            settings
        } else {
            Settings {
                depth: None,
                ..settings
            }
        };
        Ok(Self {
            _made: made,
            settings,
            name,
            transform,
            api,
            events,
            context,
            nv12,
            ring,
            back,
            _manager: manager,
            waiting: VecDeque::new(),
            asks: Asks::default(),
            times: VecDeque::new(),
            base: None,
            fed: 0,
            out: 0,
            stall: Stall::default(),
            keyframes: Keyframes::default(),
            sets,
            pending: VecDeque::new(),
            wait: ROOM_WAIT,
            _fine: vendor.map(|_| FineTimer::hold()),
        })
    }

    /// For an export, which has time and must hold every frame: one waits for room
    /// as long as the encoder is given at all, and none is dropped.
    pub fn whole(mut self) -> Self {
        self.wait = STALL;
        self
    }

    /// One frame's length, 100 ns units.
    fn duration(&self) -> i64 {
        HNS / i64::from(self.settings.fps.max(1))
    }

    /// Asks for a keyframe on the next frame in.
    fn force_keyframe(&self) {
        if let Some(api) = &self.api {
            let one = VARIANT::from(1u32);
            // SAFETY: a value the encoder copies.
            let _ = unsafe { api.SetValue(&CODECAPI_AVEncVideoForceKeyFrame, &one) };
        }
    }

    /// Hardware: handles every event waiting, taking what the encoder made, then
    /// hands it the frames it asked for, whether the asks came before the frames
    /// or after. A failure it reports is the encode's error.
    fn pump(&mut self) -> Result<(), EncodeError> {
        let Some(events) = self.events.clone() else {
            return Ok(());
        };
        let next = || -> Result<Option<Event>, EncodeError> {
            // SAFETY: a non-blocking read of the transform's event queue.
            let event = match unsafe { events.GetEvent(MF_EVENT_FLAG_NO_WAIT) } {
                Ok(event) => event,
                Err(e) if e.code() == MF_E_NO_EVENTS_AVAILABLE => return Ok(None),
                Err(e) => return Err(fail("event", &e)),
            };
            // SAFETY: reads the event's type and status.
            let (kind, status) = unsafe { (event.GetType(), event.GetStatus()) };
            let kind = MF_EVENT_TYPE(kind.map_err(|e| fail("event type", &e))? as i32);
            let status = status.map_err(|e| fail("event status", &e))?;
            if kind == MEError || status.is_err() {
                return Err(fail("encoder", &windows::core::Error::from(status)));
            }
            Ok(Some(if kind == METransformNeedInput {
                Event::NeedInput
            } else if kind == METransformHaveOutput {
                Event::HaveOutput
            } else if kind == METransformDrainComplete {
                Event::Drained
            } else {
                Event::Other
            }))
        };
        let mut asks = self.asks;
        let owed = asks.pump(self.waiting.len(), next, || self.take());
        self.asks = asks;
        for _ in 0..owed? {
            let Some((sample, keyframe)) = self.waiting.pop_front() else {
                break;
            };
            if keyframe {
                self.force_keyframe();
            }
            // SAFETY: a sample the encoder asked for, on its device's texture.
            unsafe { self.transform.ProcessInput(0, &sample, 0) }
                .map_err(|e| fail("encode", &e))?;
        }
        Ok(())
    }

    /// Takes the encoded frames the transform has: one for a hardware encoder's
    /// event, every one for the software encoder.
    fn take(&mut self) -> Result<(), EncodeError> {
        loop {
            // SAFETY: an output sample of the size the encoder asks for is provided
            // when it does not provide its own; both are taken back out of the
            // buffer struct after the call, so each is released once.
            let sample = unsafe {
                let info = self
                    .transform
                    .GetOutputStreamInfo(0)
                    .map_err(|e| fail("output info", &e))?;
                let provides = info.dwFlags & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32) != 0;
                let given: Option<IMFSample> = if provides {
                    None
                } else {
                    let sample = MFCreateSample().map_err(|e| fail("sample", &e))?;
                    let buffer = MFCreateMemoryBuffer(info.cbSize.max(1 << 20))
                        .map_err(|e| fail("buffer", &e))?;
                    sample
                        .AddBuffer(&buffer)
                        .map_err(|e| fail("add buffer", &e))?;
                    Some(sample)
                };
                let mut buffers = [MFT_OUTPUT_DATA_BUFFER {
                    dwStreamID: 0,
                    pSample: ManuallyDrop::new(given),
                    dwStatus: 0,
                    pEvents: ManuallyDrop::new(None),
                }];
                let mut status = 0u32;
                let result = self.transform.ProcessOutput(0, &mut buffers, &mut status);
                let sample = ManuallyDrop::take(&mut buffers[0].pSample);
                let _ = ManuallyDrop::take(&mut buffers[0].pEvents);
                match result {
                    Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(()),
                    // The encoder changed its output: take what it offers now.
                    Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                        let offered = self
                            .transform
                            .GetOutputAvailableType(0, 0)
                            .map_err(|e| fail("output type", &e))?;
                        self.transform
                            .SetOutputType(0, &offered, 0)
                            .map_err(|e| fail("output type", &e))?;
                        continue;
                    }
                    Err(e) => return Err(fail("encode output", &e)),
                    Ok(()) => sample,
                }
            };
            if let Some(sample) = sample {
                self.collect(&sample)?;
            }
            if self.events.is_some() {
                return Ok(());
            }
        }
    }

    /// One encoded frame, kept as a packet at its frame's time.
    fn collect(&mut self, sample: &IMFSample) -> Result<(), EncodeError> {
        // SAFETY: the sample's buffer is read while locked and copied out.
        let (data, hns, clean) = unsafe {
            let hns = sample.GetSampleTime().unwrap_or(0);
            let clean = sample.GetUINT32(&MFSampleExtension_CleanPoint).unwrap_or(0) != 0;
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
            (data, hns, clean)
        };
        self.out += 1;
        let time = came_out(&mut self.times, hns);
        if data.is_empty() {
            return Ok(());
        }
        let time = time.unwrap_or_else(|| {
            let base = self.base.unwrap_or(Timestamp::from_nanos(0));
            base + Duration::from_nanos(u64::try_from(hns).unwrap_or(0) * 100)
        });
        let (data, keyframe) = self.sets.mend(self.settings.codec, &data, clean);
        self.pending.push_back(Packet {
            time,
            keyframe,
            data: Arc::from(data),
        });
        Ok(())
    }

    /// The frames given that have neither come out nor been left out: those before one
    /// that came out were.
    fn held(&self) -> u64 {
        let left = self.times.len() as u64;
        self.fed.saturating_sub(self.out).min(left)
    }

    /// Hardware: waits, briefly, until a ring slot's frame has come out.
    fn room(&mut self) -> Result<bool, EncodeError> {
        let until = Instant::now() + self.wait;
        loop {
            self.pump()?;
            if self.held() < RING as u64 {
                return Ok(true);
            }
            if Instant::now() >= until {
                return Ok(false);
            }
            std::thread::sleep(POLL);
        }
    }

    /// A frame's time in the encoder's own units, from its first frame.
    fn since_first(&self, time: Timestamp) -> i64 {
        let since = time.saturating_since(self.base.unwrap_or(time));
        i64::try_from(since.as_nanos() / 100).unwrap_or(i64::MAX)
    }

    /// Software: the picture read back in `slot`, as a sample.
    fn sample(&self, slot: usize) -> Result<IMFSample, EncodeError> {
        let back = self
            .back
            .as_ref()
            .ok_or_else(|| EncodeError::Backend("nothing to read back".into()))?;
        let size = back.len();
        // SAFETY: the buffer is `size` bytes and filled while locked, by rows that are
        // that many together.
        unsafe {
            let buffer = MFCreateMemoryBuffer(size as u32).map_err(|e| fail("buffer", &e))?;
            let mut ptr = std::ptr::null_mut();
            buffer
                .Lock(&mut ptr, None, None)
                .map_err(|e| fail("lock", &e))?;
            let mut at = 0;
            let read = back.read(slot, |row| {
                std::ptr::copy_nonoverlapping(row.as_ptr(), ptr.add(at), row.len());
                at += row.len();
            });
            let _ = buffer.Unlock();
            read?;
            buffer
                .SetCurrentLength(size as u32)
                .map_err(|e| fail("length", &e))?;
            let sample = MFCreateSample().map_err(|e| fail("sample", &e))?;
            sample
                .AddBuffer(&buffer)
                .map_err(|e| fail("add buffer", &e))?;
            Ok(sample)
        }
    }

    /// Software: gives the encoder the picture in `slot`, shown at `time`.
    fn feed(&mut self, slot: usize, time: Timestamp, keyframe: bool) -> Result<(), EncodeError> {
        let sample = self.sample(slot)?;
        // SAFETY: times on a sample built here.
        unsafe {
            let _ = sample.SetSampleTime(self.since_first(time));
            let _ = sample.SetSampleDuration(self.duration());
        }
        // What is ready first, so the encoder has room for the frame.
        self.take()?;
        if keyframe {
            self.force_keyframe();
        }
        // SAFETY: a system-memory NV12 sample of the encoder's input type.
        unsafe { self.transform.ProcessInput(0, &sample, 0) }.map_err(|e| fail("encode", &e))?;
        self.fed += 1;
        self.take()
    }
}

/// Sets one codec API value; whether the encoder took it.
fn set(api: Option<&ICodecAPI>, control: Control) -> bool {
    let Some(api) = api else {
        return false;
    };
    let (key, value) = match control {
        Control::RateMode(v) => (CODECAPI_AVEncCommonRateControlMode, VARIANT::from(v)),
        Control::MeanBitrate(v) => (CODECAPI_AVEncCommonMeanBitRate, VARIANT::from(v)),
        Control::MaxBitrate(v) => (CODECAPI_AVEncCommonMaxBitRate, VARIANT::from(v)),
        Control::Qp(v) => (CODECAPI_AVEncVideoEncodeQP, VARIANT::from(v)),
        Control::Gop(v) => (CODECAPI_AVEncMPVGOPSize, VARIANT::from(v)),
        Control::BFrames(v) => (CODECAPI_AVEncMPVDefaultBPictureCount, VARIANT::from(v)),
        Control::LowLatency(v) => (CODECAPI_AVLowLatencyMode, VARIANT::from(v)),
        Control::QualityVsSpeed(v) => (CODECAPI_AVEncCommonQualityVsSpeed, VARIANT::from(v)),
    };
    // SAFETY: a value the encoder copies.
    unsafe { api.SetValue(&key, &value) }.is_ok()
}

/// A video type for `settings` with `subtype`: its size, rate, progressive, square
/// pixels, and its color as Glint declares it.
fn media_type(settings: &Settings, subtype: GUID) -> Result<IMFMediaType, EncodeError> {
    let pair = |a: u32, b: u32| (u64::from(a) << 32) | u64::from(b);
    let transfer = match settings.color.space {
        ColorSpace::Srgb => TRANSFER_SRGB,
        ColorSpace::Rec709 => TRANSFER_709,
    };
    let range = match settings.color.range {
        ColorRange::Full => RANGE_FULL,
        ColorRange::Limited => RANGE_LIMITED,
    };
    // SAFETY: a new media type, filled with plain values.
    unsafe {
        let t = MFCreateMediaType().map_err(|e| fail("media type", &e))?;
        let ok = (|| -> windows::core::Result<()> {
            t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            t.SetGUID(&MF_MT_SUBTYPE, &subtype)?;
            t.SetUINT64(&MF_MT_FRAME_SIZE, pair(settings.width, settings.height))?;
            t.SetUINT64(&MF_MT_FRAME_RATE, pair(settings.fps.max(1), 1))?;
            t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1))?;
            t.SetUINT32(&MF_MT_INTERLACE_MODE, PROGRESSIVE)?;
            t.SetUINT32(&MF_MT_VIDEO_PRIMARIES, BT709)?;
            t.SetUINT32(&MF_MT_YUV_MATRIX, MATRIX_BT709)?;
            t.SetUINT32(&MF_MT_TRANSFER_FUNCTION, transfer)?;
            t.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, range)?;
            Ok(())
        })();
        ok.map_err(|e| fail("media type", &e))?;
        Ok(t)
    }
}

/// The parameter sets the encoder put on its output type, if any.
fn sequence_header(transform: &IMFTransform) -> Option<Vec<u8>> {
    // SAFETY: on success COM allocated the blob, copied out and freed here.
    unsafe {
        let current = transform.GetOutputCurrentType(0).ok()?;
        let mut ptr = std::ptr::null_mut();
        let mut len = 0u32;
        current
            .GetAllocatedBlob(&MF_MT_MPEG_SEQUENCE_HEADER, &mut ptr, &mut len)
            .ok()?;
        let header = std::slice::from_raw_parts(ptr, len as usize).to_vec();
        CoTaskMemFree(Some(ptr as *const _));
        Some(header)
    }
}

impl Encoder for MfEncoder {
    type Image = ID3D11Texture2D;

    fn stream(&self) -> StreamInfo {
        self.settings.stream()
    }

    fn backend(&self) -> String {
        format!("Media Foundation {}", self.name)
    }

    fn settings(&self) -> Settings {
        self.settings
    }

    fn on_the_card(&self) -> bool {
        self.events.is_some()
    }

    fn encode(
        &mut self,
        image: &ID3D11Texture2D,
        time: Timestamp,
        mut keyframe: bool,
    ) -> Result<(), EncodeError> {
        let (w, h) = (self.settings.width, self.settings.height);
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: fills a plain struct.
        unsafe { image.GetDesc(&mut desc) };
        if desc.Width < w || desc.Height < h {
            return Err(EncodeError::Size {
                got: (desc.Width, desc.Height),
                want: (w, h),
            });
        }
        if self.events.is_some() {
            let room = self.room()?;
            keyframe = self.keyframes.heard(keyframe, room);
            let waited = !room && self.wait >= STALL;
            if self.stall.heard(room, Instant::now(), STALL) || waited {
                return Err(EncodeError::Backend(format!(
                    "{}: no room for a frame in {STALL:?}",
                    self.name
                )));
            }
            if !room {
                tracing::warn!(encoder = %self.name, "the encoder is behind: a frame is dropped");
                return Ok(());
            }
        }
        self.base.get_or_insert(time);
        let hns = self.since_first(time);
        let nv12 = self
            .nv12
            .convert(image)
            .map_err(EncodeError::Backend)?
            .clone();
        self.times.push_back((hns, time));
        if self.events.is_some() {
            let slot = self.ring[(self.fed % RING as u64) as usize].clone();
            // SAFETY: two NV12 textures of one description on one device; the slot's
            // last frame has come out (`room`). The sample wraps the slot's surface.
            let sample = unsafe {
                self.context.CopyResource(&slot, &nv12);
                let buffer = MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, &slot, 0, false)
                    .map_err(|e| fail("surface buffer", &e))?;
                if let Ok(two_d) = buffer.cast::<IMF2DBuffer>()
                    && let Ok(len) = two_d.GetContiguousLength()
                {
                    let _ = buffer.SetCurrentLength(len);
                }
                let sample = MFCreateSample().map_err(|e| fail("sample", &e))?;
                sample
                    .AddBuffer(&buffer)
                    .map_err(|e| fail("add buffer", &e))?;
                let _ = sample.SetSampleTime(hns);
                let _ = sample.SetSampleDuration(self.duration());
                sample
            };
            self.waiting.push_back((sample, keyframe));
            self.fed += 1;
            return self.pump();
        }
        let ready = self
            .back
            .as_mut()
            .and_then(|back| back.turn(&nv12, (time, keyframe)));
        match ready {
            Some((slot, (time, keyframe))) => self.feed(slot, time, keyframe),
            None => Ok(()),
        }
    }

    fn receive(&mut self) -> Result<Option<Packet>, EncodeError> {
        if self.pending.is_empty() {
            if self.events.is_some() {
                self.pump()?;
            } else {
                self.take()?;
            }
        }
        Ok(self.pending.pop_front())
    }

    fn flush(&mut self) -> Result<Vec<Packet>, EncodeError> {
        // Told to finish, a hardware encoder asks for no more frames: those still
        // waiting for an ask go in first, or the stream ends without them.
        let held = u32::try_from(self.held()).unwrap_or(1);
        let frames = if self.wait >= STALL { held.max(1) } else { 1 };
        let given = DRAIN_WAIT * frames;
        let until = self.stall.flushed_by(Instant::now(), given);
        while !self.waiting.is_empty() && Instant::now() < until {
            self.pump()?;
            if !self.waiting.is_empty() {
                std::thread::sleep(POLL);
            }
        }
        while let Some((slot, (time, keyframe))) = self.back.as_mut().and_then(ReadBack::rest) {
            self.feed(slot, time, keyframe)?;
        }
        // SAFETY: the transform is streaming; these finish the frames it holds.
        unsafe {
            let _ = self
                .transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
            let _ = self.transform.ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0);
        }
        if self.events.is_some() {
            while !self.asks.drained() && Instant::now() < until {
                self.pump()?;
                std::thread::sleep(POLL);
            }
        } else {
            self.take()?;
        }
        Ok(self.pending.drain(..).collect())
    }
}
