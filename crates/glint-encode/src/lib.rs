//! Video encode behind the [`Encoder`] trait.
//!
//! - [`software::SoftwareH264`]: pure Rust, any OS. Lossless macroblocks where the
//!   picture changed, skipped ones elsewhere. Slow and large, but a real, playable
//!   H.264 stream, so tests and `glint doctor --self-test` exercise the whole
//!   pipeline without a GPU.
//! - `amf::AmfEncoder` (Windows): AMD's hardware encoder fed D3D11 textures, the
//!   first path chosen.
//! - `mf_encode::MfEncoder` (Windows): the GPU's hardware encoders through Media
//!   Foundation (NVENC, Quick Sync, AMD's) and Windows' software H.264,
//!   asked for what [`mf_plan`] says.
//! - `x264::X264Encoder`: the x264 the user installed (`x264.exe`, or ffmpeg's
//!   libx264), run as its own program and fed NV12 on a pipe, as
//!   [`x264_plan`] says.
//! - `gpu` (Windows): the machine's encoders, opened by the user's choice in
//!   [`pick`]'s order; `upload::Upload` feeds one CPU frames and
//!   `download::Download` feeds x264 GPU ones.

pub mod amf_plan;
pub mod audio;
pub mod ff_plan;
pub mod mf_plan;
pub mod pick;
pub mod software;
pub mod x264;
pub mod x264_plan;

#[cfg(windows)]
pub mod amf;
#[cfg(windows)]
mod class;
#[cfg(windows)]
pub mod download;
#[cfg(windows)]
pub mod ff;
#[cfg(windows)]
pub mod fine_timer;
#[cfg(windows)]
pub mod gpu;
#[cfg(windows)]
pub mod mf;
#[cfg(windows)]
pub mod mf_decode;
#[cfg(windows)]
pub mod mf_encode;
#[cfg(windows)]
pub mod mf_video;
#[cfg(any(windows, test))]
mod turns;
#[cfg(windows)]
pub mod upload;

use glint_core::clock::Timestamp;
use glint_core::config::{Encode, Preset, Profile};
use glint_core::media::{Codec, Color, Packet, RateControl, StreamInfo};

/// The encoder's depth: what OBS calls its advanced settings.
/// An encoder that refuses any of it is opened without it ([`Settings::plain`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Depth {
    /// How hard the encoder works on each frame.
    pub preset: Preset,
    /// The H.264 profile.
    pub profile: Profile,
    /// Look-ahead (VBR and QVBR).
    pub lookahead: bool,
    /// Psycho-visual tuning (not CQP).
    pub psycho_visual: bool,
    /// QVBR's quality level.
    pub quality: u8,
}

/// Everything an encoder is opened with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    /// Codec.
    pub codec: Codec,
    /// Rate control.
    pub rate_control: RateControl,
    /// Target bitrate, bit/s (CBR, VBR and QVBR).
    pub bitrate: u64,
    /// The highest bitrate, bit/s: the target for CBR, above it for VBR and QVBR.
    pub peak: u64,
    /// The depth asked for; `None` is what Glint always asked for.
    pub depth: Option<Depth>,
    /// How the pictures' color is coded and declared.
    pub color: Color,
    /// Quantizer, 0 to 51 (CQP).
    pub qp: u8,
    /// Frames per second.
    pub fps: u32,
    /// Frames from one keyframe to the next.
    pub gop_frames: u32,
    /// Coded width, even.
    pub width: u32,
    /// Coded height, even.
    pub height: u32,
}

impl Settings {
    /// Settings for a `width` by `height` source under `encode`, at `fps`. Odd sizes
    /// round down to even, as 4:2:0 needs. QVBR and look-ahead are held back while
    /// the encoder cannot read ahead (`config::PRE_ANALYSIS`).
    pub fn from_config(encode: &Encode, width: u32, height: u32, fps: u32) -> Self {
        let asked = Self::asked(encode, width, height, fps);
        Self {
            rate_control: encode.rate(),
            depth: asked.depth.map(|d| Depth {
                lookahead: encode.reads_ahead(),
                ..d
            }),
            ..asked
        }
    }

    /// Exactly what `encode` names, QVBR and look-ahead included whether or not the
    /// encoder can read ahead: for the plan's tests and `examples/amf_depth`.
    pub fn asked(encode: &Encode, width: u32, height: u32, fps: u32) -> Self {
        let (width, height) = (width & !1, height & !1);
        let bitrate = encode.bitrate(width, height, fps);
        Self {
            codec: encode.codec,
            rate_control: encode.rate_control,
            bitrate,
            peak: encode.peak(bitrate),
            color: encode.color(),
            depth: Some(Depth {
                preset: encode.preset,
                profile: encode.profile,
                lookahead: encode.lookahead,
                psycho_visual: encode.psycho_visual,
                quality: encode.quality,
            }),
            qp: encode.qp,
            fps,
            gop_frames: encode.gop_frames(fps),
            width,
            height,
        }
    }

    /// What Glint always asked for, for an encoder that refuses part of the
    /// settings: no depth, VBR for QVBR under the same peak, BT.709 limited.
    pub fn plain(&self) -> Self {
        Self {
            depth: None,
            color: glint_core::media::Color::default(),
            rate_control: match self.rate_control {
                RateControl::Qvbr => RateControl::Vbr,
                other @ (RateControl::Cbr | RateControl::Vbr | RateControl::Cqp) => other,
            },
            ..*self
        }
    }

    /// The stream these settings produce.
    pub fn stream(&self) -> StreamInfo {
        StreamInfo {
            codec: self.codec,
            width: self.width,
            height: self.height,
            fps: self.fps,
            color: self.color,
        }
    }
}

/// Why encoding failed.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum EncodeError {
    /// This encoder cannot do what was asked (codec, size, input).
    #[error("unsupported: {0}")]
    Unsupported(String),
    /// The encoder or its runtime failed.
    #[error("encoder: {0}")]
    Backend(String),
    /// The input frame does not match the encoder's size.
    #[error("frame is {got:?}, encoder expects {want:?}")]
    Size {
        /// The frame's size.
        got: (u32, u32),
        /// The encoder's size.
        want: (u32, u32),
    },
}

/// A video encoder. `Image` is what it reads frames from: CPU pixels for the
/// software encoder, GPU textures for hardware ones. The pipeline pairs it with a
/// capture source producing the same type.
pub trait Encoder: Send {
    /// The frame type it encodes.
    type Image;

    /// The stream it produces.
    fn stream(&self) -> StreamInfo;

    /// Backend name and version, like `AMF 1.5.2` or `software`.
    fn backend(&self) -> String;

    /// The settings it was opened with.
    fn settings(&self) -> Settings;

    /// Whether the graphics card does the work, so that encoding takes next to nothing
    /// of the thread that asks for it.
    fn on_the_card(&self) -> bool {
        false
    }

    /// Encodes one frame captured at `time`. `keyframe` forces a random-access point.
    /// Output arrives through [`Encoder::receive`], possibly a few frames later.
    fn encode(
        &mut self,
        image: &Self::Image,
        time: Timestamp,
        keyframe: bool,
    ) -> Result<(), EncodeError>;

    /// The next finished packet, if any. Never blocks.
    fn receive(&mut self) -> Result<Option<Packet>, EncodeError>;

    /// Finishes every frame in flight and returns their packets.
    fn flush(&mut self) -> Result<Vec<Packet>, EncodeError>;
}

/// A boxed encoder encodes as the one inside: how [`gpu::GpuEncoder`] holds
/// whichever of the machine's encoders opened.
impl<E: Encoder + ?Sized> Encoder for Box<E> {
    type Image = E::Image;

    fn stream(&self) -> StreamInfo {
        (**self).stream()
    }

    fn backend(&self) -> String {
        (**self).backend()
    }

    fn settings(&self) -> Settings {
        (**self).settings()
    }

    fn on_the_card(&self) -> bool {
        (**self).on_the_card()
    }

    fn encode(
        &mut self,
        image: &E::Image,
        time: Timestamp,
        keyframe: bool,
    ) -> Result<(), EncodeError> {
        (**self).encode(image, time, keyframe)
    }

    fn receive(&mut self) -> Result<Option<Packet>, EncodeError> {
        (**self).receive()
    }

    fn flush(&mut self) -> Result<Vec<Packet>, EncodeError> {
        (**self).flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An encoder that makes nothing, on the card or not.
    struct Stub(bool);

    impl Encoder for Stub {
        type Image = ();

        fn stream(&self) -> StreamInfo {
            self.settings().stream()
        }

        fn backend(&self) -> String {
            String::new()
        }

        fn settings(&self) -> Settings {
            Settings::from_config(&glint_core::config::Encode::default(), 64, 64, 60)
        }

        fn on_the_card(&self) -> bool {
            self.0
        }

        fn encode(&mut self, (): &(), _: Timestamp, _: bool) -> Result<(), EncodeError> {
            Ok(())
        }

        fn receive(&mut self) -> Result<Option<Packet>, EncodeError> {
            Ok(None)
        }

        fn flush(&mut self) -> Result<Vec<Packet>, EncodeError> {
            Ok(Vec::new())
        }
    }

    #[test]
    fn a_boxed_encoder_works_where_the_one_inside_does() {
        for card in [true, false] {
            let boxed: Box<dyn Encoder<Image = ()>> = Box::new(Stub(card));
            assert_eq!(boxed.on_the_card(), card);
            // Boxed again, as a recording holds it.
            assert_eq!(Encoder::on_the_card(&Box::new(boxed)), card);
        }
    }
}
