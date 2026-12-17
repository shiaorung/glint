//! What Glint asks a Media Foundation video encoder for, pure, so
//! it is tested on any OS: the codec API's values for the settings, the profile
//! code, and the parameter sets every keyframe must carry.
//!
//! The Windows side is `mf_encode`: it opens the encoder and applies these.

use glint_core::config::{Preset, Profile};
use glint_core::media::{Codec, RateControl};
use glint_mux::nal::{self, Kind};

use crate::Settings;

/// One codec API value (`ICodecAPI::SetValue`), named for what it asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    /// `CODECAPI_AVEncCommonRateControlMode`: 0 CBR, 1 peak-constrained VBR,
    /// 3 constant quality.
    RateMode(u32),
    /// `CODECAPI_AVEncCommonMeanBitRate`, bit/s.
    MeanBitrate(u32),
    /// `CODECAPI_AVEncCommonMaxBitRate`, bit/s.
    MaxBitrate(u32),
    /// `CODECAPI_AVEncVideoEncodeQP`: the quantizer every frame type uses.
    Qp(u64),
    /// `CODECAPI_AVEncMPVGOPSize`: frames from one keyframe to the next.
    Gop(u32),
    /// `CODECAPI_AVEncMPVDefaultBPictureCount`: always 0 (the buffer cuts
    /// on keyframes and needs no reordering).
    BFrames(u32),
    /// `CODECAPI_AVLowLatencyMode`: each frame out before the next goes in.
    LowLatency(bool),
    /// `CODECAPI_AVEncCommonQualityVsSpeed`, 0 fastest to 100 best.
    QualityVsSpeed(u32),
}

/// The codec API's rate control modes Glint uses.
pub const RATE_CBR: u32 = 0;
/// Peak-constrained VBR.
pub const RATE_VBR: u32 = 1;
/// Constant quality: with a QP, constant QP.
pub const RATE_QUALITY: u32 = 3;

/// Every value `settings` asks for, in the order they are set: the rate mode
/// before its numbers. QVBR is VBR under the same peak, as Media Foundation has no
/// QVBR.
pub fn controls(settings: &Settings) -> Vec<Control> {
    let bits = |b: u64| u32::try_from(b).unwrap_or(u32::MAX);
    let mut out = match settings.rate_control {
        RateControl::Cbr => vec![
            Control::RateMode(RATE_CBR),
            Control::MeanBitrate(bits(settings.bitrate)),
        ],
        RateControl::Vbr | RateControl::Qvbr => vec![
            Control::RateMode(RATE_VBR),
            Control::MeanBitrate(bits(settings.bitrate)),
            Control::MaxBitrate(bits(settings.peak.max(settings.bitrate))),
        ],
        RateControl::Cqp => vec![
            Control::RateMode(RATE_QUALITY),
            Control::Qp(u64::from(settings.qp.min(51))),
        ],
    };
    out.extend([
        Control::Gop(settings.gop_frames.max(1)),
        Control::BFrames(0),
        Control::LowLatency(true),
    ]);
    if let Some(depth) = settings.depth {
        out.push(Control::QualityVsSpeed(match depth.preset {
            Preset::Speed => 0,
            Preset::Balanced => 50,
            Preset::Quality => 75,
            Preset::HighQuality => 100,
        }));
    }
    out
}

/// `MF_MT_MPEG2_PROFILE` for the settings: H.264's profile (`eAVEncH264VProfile`),
/// HEVC's Main (`eAVEncH265VProfile_Main_420_8`); none for AV1.
pub fn profile_code(settings: &Settings) -> Option<u32> {
    match settings.codec {
        Codec::H264 => Some(
            match settings.depth.map(|d| d.profile).unwrap_or_default() {
                Profile::Baseline => 66,
                Profile::Main => 77,
                Profile::High => 100,
            },
        ),
        Codec::Hevc => Some(1),
        Codec::Av1 => None,
    }
}

/// The last parameter sets an encoder sent, put back in front of any keyframe that
/// comes without them: a clip may start at any keyframe, and its file needs them
/// there. Media Foundation's encoders may send them once, at the start.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ParamSets {
    vps: Option<Vec<u8>>,
    sps: Option<Vec<u8>>,
    pps: Option<Vec<u8>>,
}

impl ParamSets {
    /// Remembers the parameter sets in `data` (Annex B), like the encoder's
    /// sequence header.
    pub fn learn(&mut self, codec: Codec, data: &[u8]) {
        for unit in nal::split_annex_b(data) {
            match nal::kind(codec, unit) {
                Kind::Vps => self.vps = Some(unit.to_vec()),
                Kind::Sps => self.sps = Some(unit.to_vec()),
                Kind::Pps => self.pps = Some(unit.to_vec()),
                Kind::Framing | Kind::KeySlice | Kind::Other => {}
            }
        }
    }

    /// One encoded picture (Annex B) as it should be kept, and whether it is a
    /// keyframe: a keyframe without its sequence parameter set gets the sets
    /// remembered so far in front. AV1 has none and passes as it is, a keyframe
    /// where `clean` says so.
    pub fn mend(&mut self, codec: Codec, data: &[u8], clean: bool) -> (Vec<u8>, bool) {
        if codec == Codec::Av1 {
            return (data.to_vec(), clean);
        }
        self.learn(codec, data);
        let units = nal::split_annex_b(data);
        let keyframe = units.iter().any(|u| nal::kind(codec, u) == Kind::KeySlice);
        let has_sps = units.iter().any(|u| nal::kind(codec, u) == Kind::Sps);
        if !keyframe || has_sps || self.sps.is_none() {
            return (data.to_vec(), keyframe);
        }
        let sets = [&self.vps, &self.sps, &self.pps]
            .into_iter()
            .flatten()
            .map(Vec::as_slice);
        (nal::join_annex_b(sets.chain(units)), true)
    }
}

#[cfg(test)]
mod tests {
    use super::{Control, ParamSets, RATE_CBR, RATE_QUALITY, RATE_VBR, controls, profile_code};
    use crate::Settings;
    use glint_core::config::{Encode, Profile};
    use glint_core::media::{Codec, RateControl};
    use glint_mux::nal::join_annex_b;

    fn settings(rate: RateControl) -> Settings {
        let encode = Encode {
            rate_control: rate,
            codec: Codec::H264,
            profile: Profile::High,
            bitrate_kbps: 20_000,
            max_bitrate_kbps: 30_000,
            qp: 60,
            ..Encode::default()
        };
        Settings::asked(&encode, 1920, 1080, 60)
    }

    #[test]
    fn each_rate_control_asks_for_its_mode_then_its_numbers() {
        let cbr = controls(&settings(RateControl::Cbr));
        assert_eq!(
            cbr[..2],
            [
                Control::RateMode(RATE_CBR),
                Control::MeanBitrate(20_000_000)
            ]
        );
        let vbr = controls(&settings(RateControl::Vbr));
        assert_eq!(
            vbr[..3],
            [
                Control::RateMode(RATE_VBR),
                Control::MeanBitrate(20_000_000),
                Control::MaxBitrate(30_000_000)
            ]
        );
        // No QVBR here: VBR under the same peak.
        assert_eq!(controls(&settings(RateControl::Qvbr))[..3], vbr[..3]);
        // CQP's quantizer is held to H.264's 51.
        let cqp = controls(&settings(RateControl::Cqp));
        assert_eq!(cqp[..2], [Control::RateMode(RATE_QUALITY), Control::Qp(51)]);
        // Always: keyframes as asked, no B-frames, low latency.
        for all in [cbr, vbr, cqp] {
            assert!(all.contains(&Control::BFrames(0)));
            assert!(all.contains(&Control::LowLatency(true)));
            assert!(all.iter().any(|c| matches!(c, Control::Gop(g) if *g > 1)));
        }
        assert_eq!(profile_code(&settings(RateControl::Cbr)), Some(100));
    }

    #[test]
    fn a_keyframe_without_parameter_sets_gets_the_last_ones() {
        let (sps, pps) = ([0x67u8, 1, 2], [0x68u8, 3]);
        let (idr, slice) = ([0x65u8, 9, 9], [0x41u8, 8]);
        let mut sets = ParamSets::default();
        // The first keyframe carries them: kept as it is.
        let first = join_annex_b([&sps[..], &pps[..], &idr[..]]);
        assert_eq!(sets.mend(Codec::H264, &first, false), (first.clone(), true));
        // A later one without them gets them in front; other frames pass as they are.
        let plain = join_annex_b([&slice[..]]);
        assert_eq!(
            sets.mend(Codec::H264, &plain, false),
            (plain.clone(), false)
        );
        let bare = join_annex_b([&idr[..]]);
        assert_eq!(sets.mend(Codec::H264, &bare, false), (first, true));
        // Before any are known, nothing is made up; AV1 passes, keyed by `clean`.
        let mut fresh = ParamSets::default();
        assert_eq!(fresh.mend(Codec::H264, &bare, false), (bare.clone(), true));
        assert_eq!(fresh.mend(Codec::Av1, &[1, 2], true), (vec![1, 2], true));
    }
}
