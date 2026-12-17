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

/// The encoders this machine has, in Glint's order, then x264 if the user
/// installed it. Lists them the first time: Media Foundation's lists and AMF's
/// runtime, some milliseconds, and a test of each x264 on the PATH, some tenths of
/// a second; call it where a wait is fine.
pub fn offers() -> &'static [EncoderOffer] {
    OFFERS.get_or_init(list)
}

/// The encoders as listed so far: empty until [`offers`] has run once. Never waits.
pub fn listed() -> &'static [EncoderOffer] {
    OFFERS.get().map_or(&[], Vec::as_slice)
}

/// Each maker's encoders by its choice. AMD's counts when AMF's runtime loads even
/// where Media Foundation lists none; it then offers every codec and the encoder
/// says what it refuses.
fn list() -> Vec<EncoderOffer> {
    let mf = mf_encode::offers();
    let amf = crate::amf::runtime_version().is_ok();
    let x264 = x264::found().map(|_| EncoderOffer {
        choice: EncoderChoice::X264,
        codecs: vec![Codec::H264],
    });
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
        .chain(x264)
        .collect()
}

/// One of the machine's encoders, opened: AMD's through its own runtime, a GPU's
/// or Windows' software one through Media Foundation, or the user's x264 with its
/// pictures read back from the GPU.
pub type GpuEncoder = Box<dyn Encoder<Image = ID3D11Texture2D>>;

/// Opens the first encoder of `choice`'s order that opens on `device` with
/// `settings`, in the codec the order asks it for: the settings' codec where it
/// can, else H.264. For recording: the stream says its codec. Each
/// refusal is logged; the last is the error when none opens.
pub fn open(
    device: &ID3D11Device,
    choice: EncoderChoice,
    settings: Settings,
) -> Result<GpuEncoder, EncodeError> {
    let ways = pick::order(choice, settings.codec, offers());
    open_first(device, choice, settings, ways)
}

/// As [`open`], in the settings' codec only: for an export, whose re-encoded
/// pieces join the clip's own packets and must be in its codec.
pub fn open_in_codec(
    device: &ID3D11Device,
    choice: EncoderChoice,
    settings: Settings,
) -> Result<GpuEncoder, EncodeError> {
    let ways = pick::order(choice, settings.codec, offers())
        .into_iter()
        .filter(|(_, codec)| *codec == settings.codec)
        .collect();
    open_first(device, choice, settings, ways)
}

fn open_first(
    device: &ID3D11Device,
    choice: EncoderChoice,
    settings: Settings,
    ways: Vec<(EncoderChoice, Codec)>,
) -> Result<GpuEncoder, EncodeError> {
    let mut last = None;
    for (who, codec) in ways {
        let asked = Settings { codec, ..settings };
        let opened = match who {
            EncoderChoice::Amd => AmfEncoder::new(device, asked)
                .map(|e| Box::new(e) as GpuEncoder)
                .or_else(|amf| {
                    tracing::warn!(%amf, "AMF did not open; AMD's encoder through Media Foundation");
                    MfEncoder::new(device, who.vendor(), asked).map(|e| Box::new(e) as GpuEncoder)
                }),
            EncoderChoice::X264 => x264::found()
                .ok_or_else(|| EncodeError::Unsupported("no x264 on the PATH".into()))
                .and_then(|found| X264Encoder::new(found, asked))
                .and_then(|e| Download::new(device, e))
                .map(|e| Box::new(e) as GpuEncoder),
            EncoderChoice::Auto
            | EncoderChoice::Nvidia
            | EncoderChoice::Intel
            | EncoderChoice::Software => {
                MfEncoder::new(device, who.vendor(), asked).map(|e| Box::new(e) as GpuEncoder)
            }
        };
        match opened {
            Ok(encoder) => {
                if (who, codec) != (choice, settings.codec) {
                    tracing::info!(?choice, ?who, ?codec, "the encoder Glint opened");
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
