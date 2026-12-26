//! The video encoders on this machine, opened by the user's choice:
//! AMD's own (AMF), the GPUs' through Media Foundation, Windows' software
//! H.264, or the x264 the user installed, each fed D3D11 textures. The
//! order is [`crate::pick::order`].

use std::sync::OnceLock;

use glint_core::config::EncoderChoice;
use glint_core::ipc::EncoderOffer;
use glint_core::media::Codec;
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11Texture2D};

use crate::amf::AmfEncoder;
use crate::download::Download;
use crate::mf_encode::{self, MfEncoder};
use crate::x264::{self, X264Encoder};
use crate::{EncodeError, Encoder, Settings, pick};

static OFFERS: OnceLock<Vec<EncoderOffer>> = OnceLock::new();
static BUILT_IN: OnceLock<Vec<EncoderOffer>> = OnceLock::new();

/// The encoders this machine has, in Glint's order, then x264 if the user
/// installed it. Lists them the first time: [`built_in`], and a test of each x264 on
/// the PATH, up to seconds; call it where a wait is fine.
pub fn offers() -> &'static [EncoderOffer] {
    OFFERS.get_or_init(|| {
        let x264 = x264::found().map(|_| EncoderOffer {
            choice: EncoderChoice::X264,
            codecs: vec![Codec::H264],
        });
        built_in().iter().cloned().chain(x264).collect()
    })
}

/// The encoders this machine has but an x264, which runs only when chosen: a recording
/// with another does not wait for the search. Lists them the first time: Media
/// Foundation's lists and AMF's runtime, some milliseconds.
pub fn built_in() -> &'static [EncoderOffer] {
    BUILT_IN.get_or_init(list)
}

/// What an encoder of `choice` is picked from.
fn offers_to(choice: EncoderChoice) -> &'static [EncoderOffer] {
    if choice == EncoderChoice::X264 {
        offers()
    } else {
        built_in()
    }
}

/// The encoders as listed so far: empty until [`built_in`] has run once, without an
/// x264 until [`offers`] has. Never waits.
pub fn listed() -> &'static [EncoderOffer] {
    let listed = OFFERS.get().or_else(|| BUILT_IN.get());
    listed.map_or(&[], Vec::as_slice)
}

/// Each maker's encoders by its choice. AMD's counts when AMF's runtime loads even
/// where Media Foundation lists none; it then offers every codec and the encoder
/// says what it refuses.
fn list() -> Vec<EncoderOffer> {
    let mf = mf_encode::offers();
    let amf = crate::amf::runtime_version().is_ok();
    EncoderChoice::ORDER
        .into_iter()
        .filter_map(|choice| {
            let listed = mf
                .iter()
                .find(|o| match choice {
                    EncoderChoice::Software => o.vendor.is_none(),
                    EncoderChoice::Auto
                    | EncoderChoice::Amd
                    | EncoderChoice::Nvidia
                    | EncoderChoice::Intel
                    | EncoderChoice::X264 => {
                        o.vendor.as_deref().and_then(EncoderChoice::of_vendor) == Some(choice)
                    }
                })
                .map(|o| o.codecs.clone());
            let codecs = match (choice, listed) {
                (EncoderChoice::Amd, None) if amf => vec![Codec::H264, Codec::Hevc, Codec::Av1],
                (_, listed) => listed?,
            };
            (!codecs.is_empty()).then_some(EncoderOffer { choice, codecs })
        })
        .collect()
}

/// One of the machine's encoders, opened: AMD's through its own runtime, a GPU's
/// or Windows' software one through Media Foundation, or the user's x264 with its
/// pictures read back from the GPU.
pub type GpuEncoder = Box<dyn Encoder<Image = ID3D11Texture2D>>;

/// Opens the first encoder of `choice`'s order that opens on `device` with
/// `settings`, in the codec the order asks it for: the settings' codec where it
/// can, else H.264. For recording: the stream says its codec, and its size where that
/// is smaller than asked ([`pick::fit`]). Each refusal is logged; the last is the error
/// when none opens.
pub fn open(
    device: &ID3D11Device,
    choice: EncoderChoice,
    settings: Settings,
) -> Result<GpuEncoder, EncodeError> {
    let ways = pick::order(choice, settings.codec, offers_to(choice));
    open_first(device, choice, settings, ways, false)
}

/// As [`open`], in the settings' codec only: for an export, whose re-encoded
/// pieces join the clip's own packets and must be in its codec.
pub fn open_in_codec(
    device: &ID3D11Device,
    choice: EncoderChoice,
    settings: Settings,
) -> Result<GpuEncoder, EncodeError> {
    let ways = pick::order(choice, settings.codec, offers_to(choice))
        .into_iter()
        .filter(|(_, codec)| *codec == settings.codec)
        .collect();
    open_first(device, choice, settings, ways, true)
}

/// `whole`: every frame is kept, at the size asked, however long the encoder takes to
/// have room.
fn open_first(
    device: &ID3D11Device,
    choice: EncoderChoice,
    settings: Settings,
    ways: Vec<(EncoderChoice, Codec)>,
    whole: bool,
) -> Result<GpuEncoder, EncodeError> {
    let foundation = |who: EncoderChoice, asked| {
        MfEncoder::new(device, who.vendor(), asked)
            .map(|e| Box::new(if whole { e.whole() } else { e }) as GpuEncoder)
    };
    let mut last = None;
    for (who, codec) in ways {
        let size = (settings.width, settings.height);
        let (width, height) = if whole {
            size
        } else {
            pick::fit(who, codec, size)
        };
        let asked = Settings {
            codec,
            width,
            height,
            ..settings
        };
        let opened = match who {
            EncoderChoice::Amd => AmfEncoder::new(device, asked)
                .map(|e| Box::new(e) as GpuEncoder)
                .or_else(|amf| {
                    tracing::warn!(%amf, "AMF did not open; AMD's encoder through Media Foundation");
                    foundation(who, asked)
                }),
            EncoderChoice::X264 => x264::found()
                .ok_or_else(|| EncodeError::Unsupported("no x264 on the PATH".into()))
                .and_then(|found| X264Encoder::new(found, asked))
                .map(|e| if whole { e.whole() } else { e })
                .and_then(|e| Download::new(device, e))
                .map(|e| Box::new(e) as GpuEncoder),
            EncoderChoice::Auto
            | EncoderChoice::Nvidia
            | EncoderChoice::Intel
            | EncoderChoice::Software => foundation(who, asked),
        };
        match opened {
            Ok(encoder) => {
                if (who, codec, (width, height)) != (choice, settings.codec, size) {
                    tracing::info!(
                        ?choice,
                        ?who,
                        ?codec,
                        width,
                        height,
                        "the encoder Glint opened"
                    );
                }
                return Ok(encoder);
            }
            Err(e) => {
                tracing::warn!(?who, ?codec, %e, "the encoder did not open");
                last = Some(e);
            }
        }
    }
    Err(last.unwrap_or_else(|| EncodeError::Unsupported("no video encoder".into())))
}

/// A short encode on the GPU, for `glint doctor`.
#[derive(Clone, Debug, PartialEq)]
pub struct Probe {
    /// Backend and version.
    pub backend: String,
    /// Frames submitted.
    pub frames: u32,
    /// Packets out.
    pub packets: u32,
    /// Keyframes out.
    pub keyframes: u32,
    /// Bytes out.
    pub bytes: usize,
    /// Wall time for all frames, flush included.
    pub elapsed: std::time::Duration,
    /// The settings the encoder opened with: those asked for (in the codec it was
    /// opened in), or [`Settings::plain`] where it refused part of them.
    pub settings: Settings,
    /// The first keyframe's bitstream, with its parameter sets.
    pub keyframe: Vec<u8>,
}

/// Opens the encoder Glint would record with for `choice` and `settings`, as
/// [`open`] does, and encodes `frames` copies of a gradient as fast as it takes
/// them. Proves the encoder opens, encodes and honors keyframes.
pub fn probe(
    device: &ID3D11Device,
    choice: EncoderChoice,
    settings: Settings,
    frames: u32,
) -> Result<Probe, EncodeError> {
    let texture = crate::upload::gradient(device, settings.width, settings.height)?;
    let mut encoder = open(device, choice, settings)?;
    measure(&mut *encoder, &texture, settings, frames)
}

/// Encodes `frames` copies of `texture` through `encoder`, a keyframe each GOP,
/// and says what came out.
pub(crate) fn measure<E: Encoder<Image = ID3D11Texture2D> + ?Sized>(
    encoder: &mut E,
    texture: &ID3D11Texture2D,
    settings: Settings,
    frames: u32,
) -> Result<Probe, EncodeError> {
    let start = std::time::Instant::now();
    let mut packets = Vec::new();
    let gop = settings.gop_frames.max(1);
    let frame = 1_000_000_000 / u64::from(settings.fps.max(1));
    for i in 0..frames {
        encoder.encode(
            texture,
            glint_core::clock::Timestamp::from_nanos(u64::from(i) * frame),
            i % gop == 0,
        )?;
        while let Some(p) = encoder.receive()? {
            packets.push(p);
        }
    }
    packets.extend(encoder.flush()?);
    Ok(Probe {
        backend: encoder.backend(),
        frames,
        packets: packets.len() as u32,
        keyframes: packets.iter().filter(|p| p.keyframe).count() as u32,
        bytes: packets.iter().map(|p| p.data.len()).sum(),
        elapsed: start.elapsed(),
        settings: encoder.settings(),
        keyframe: packets
            .iter()
            .find(|p| p.keyframe)
            .map(|p| p.data.to_vec())
            .unwrap_or_default(),
    })
}
