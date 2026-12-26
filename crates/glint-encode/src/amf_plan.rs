//! What Glint asks of AMD's encoder (AMF), as data: the
//! component for a codec and each property with its value. Pure and portable, so
//! every encoder option is checked on any OS; `amf` only applies the plan.
//!
//! Property names and enum values come from the AMF SDK headers
//! (`VideoEncoderVCE.h`, `VideoEncoderHEVC.h`, `VideoEncoderAV1.h`). They differ
//! between codecs: CBR is 1 for H.264 and 3 for HEVC and AV1; AV1's usage swaps low
//! and ultra-low latency; each codec numbers its presets its own way. Color profiles
//! come from `ColorSpace.h`: BT.709 is 1, full-range BT.709 is 7.

use glint_core::config::{Preset, Profile};
use glint_core::media::{Codec, RateControl};

use crate::Settings;

/// A property's value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Value {
    /// An integer or enum.
    Int(i64),
    /// A flag.
    Bool(bool),
    /// A frame size, px.
    Size(u32, u32),
    /// A frame rate, numerator and denominator.
    Rate(u32, u32),
}

/// When a property is set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum When {
    /// Once, before the encoder starts: AMF refuses it after.
    Before,
    /// Before it starts and again after: starting resets it to the usage's default.
    Always,
    /// Once, before the encoder starts, where the encoder knows it: a refusal is
    /// not an error.
    Try,
    /// As [`When::Always`], where the encoder knows it: a refusal is not an error.
    TryAlways,
}

/// What the encoder is fed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    /// BGRA pictures, which AMF converts to Y'CbCr itself.
    Bgra,
    /// NV12 pictures Glint converted in the stream's color: AMF codes
    /// them as they are, and needs to be told they are already in that color.
    Nv12,
}

/// One property to set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Property {
    /// Its name in the SDK.
    pub name: &'static str,
    /// Its value.
    pub value: Value,
    /// When it is set.
    pub when: When,
}

/// Everything an encoder is opened with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    /// The component's id.
    pub component: &'static str,
    /// The output property that says a packet's picture type.
    pub output_type: &'static str,
    /// The properties, in the order set.
    pub properties: Vec<Property>,
}

/// Names and per-codec values.
pub(crate) struct Names {
    pub(crate) component: &'static str,
    usage: (&'static str, i64),
    preset: &'static str,
    size: &'static str,
    rate: &'static str,
    rc: &'static str,
    rc_cqp: i64,
    rc_cbr: i64,
    rc_vbr: i64,
    rc_qvbr: i64,
    target: &'static str,
    peak: &'static str,
    qp: [&'static str; 2],
    quality: &'static str,
    filler: &'static str,
    /// How far, in bits, a stretch may run over the target before the rate control
    /// makes up for it.
    buffer: &'static str,
    /// Whether it may make up for it by writing frames that repeat the last.
    skip: &'static str,
    pub(crate) output_type: &'static str,
    gop: &'static [&'static str],
    fixed: &'static [(&'static str, i64)],
    /// The VUI's color: profile, transfer, primaries, full range.
    color: [&'static str; 4],
    /// The same for what the encoder is fed.
    input_color: [&'static str; 4],
    lookahead: &'static str,
    /// Adaptive quantization: a flag (VBAQ) for H.264 and HEVC, a mode for AV1.
    aq: (&'static str, bool),
    /// The profile property, where there is a choice (H.264).
    profile: Option<&'static str>,
    /// Forcing a keyframe, read by the Windows encoder alone.
    #[cfg_attr(not(windows), allow(dead_code, reason = "read by the Windows encoder"))]
    pub(crate) force_key: (&'static str, i64),
    /// Its parameter sets, likewise.
    #[cfg_attr(not(windows), allow(dead_code, reason = "read by the Windows encoder"))]
    pub(crate) force_headers: &'static [&'static str],
}

/// The H.264 encoder's property names.
const H264_NAMES: Names = Names {
    component: "AMFVideoEncoderVCE_AVC",
    usage: ("Usage", 2), // LOW_LATENCY
    preset: "QualityPreset",
    size: "FrameSize",
    rate: "FrameRate",
    rc: "RateControlMethod",
    rc_cqp: 0,
    rc_cbr: 1,
    rc_vbr: 2, // PEAK_CONSTRAINED_VBR
    rc_qvbr: 4,
    target: "TargetBitrate",
    peak: "PeakBitrate",
    qp: ["QPI", "QPP"],
    quality: "QvbrQualityLevel",
    filler: "FillerDataEnable",
    buffer: "VBVBufferSize",
    skip: "RateControlSkipFrameEnable",
    output_type: "OutputDataType",
    gop: &["IDRPeriod", "HeaderInsertionSpacing"],
    fixed: &[("BPicturesPattern", 0)],
    color: [
        "OutColorProfile",
        "OutColorTransferChar",
        "OutColorPrimaries",
        "FullRangeColor",
    ],
    input_color: [
        "InColorProfile",
        "InColorTransferChar",
        "InColorPrimaries",
        "InputFullRangeColor",
    ],
    lookahead: "EnablePreAnalysis",
    aq: ("EnableVBAQ", true),
    profile: Some("Profile"),
    // AMF ignores IDRPeriod in low-latency usage, so every
    // keyframe is forced, with its parameter sets.
    force_key: ("ForcePictureType", 2),
    force_headers: &["InsertSPS", "InsertPPS"],
};

/// The HEVC encoder's property names.
const HEVC_NAMES: Names = Names {
    component: "AMFVideoEncoderHW_HEVC",
    usage: ("HevcUsage", 2),
    preset: "HevcQualityPreset",
    size: "HevcFrameSize",
    rate: "HevcFrameRate",
    rc: "HevcRateControlMethod",
    rc_cqp: 0,
    rc_cbr: 3,
    rc_vbr: 2,
    rc_qvbr: 4,
    target: "HevcTargetBitrate",
    peak: "HevcPeakBitrate",
    qp: ["HevcQP_I", "HevcQP_P"],
    quality: "HevcQvbrQualityLevel",
    filler: "HevcFillerDataEnable",
    buffer: "HevcVBVBufferSize",
    skip: "HevcRateControlSkipFrameEnable",
    output_type: "HevcOutputDataType",
    gop: &["HevcGOPSize"],
    fixed: &[("HevcGOPSPerIDR", 1), ("HevcHeaderInsertionMode", 2)],
    color: [
        "HevcOutColorProfile",
        "HevcOutColorTransferChar",
        "HevcOutColorPrimaries",
        "HevcNominalRange",
    ],
    input_color: [
        "HevcInColorProfile",
        "HevcInColorTransferChar",
        "HevcInColorPrimaries",
        "HevcInputFullRangeColor",
    ],
    lookahead: "HevcEnablePreAnalysis",
    aq: ("HevcEnableVBAQ", true),
    profile: None,
    force_key: ("HevcForcePictureType", 2),
    force_headers: &["HevcInsertHeader"],
};

/// The AV1 encoder's property names.
const AV1_NAMES: Names = Names {
    component: "AMFVideoEncoderHW_AV1",
    usage: ("Av1Usage", 1), // LOW_LATENCY: 1 for AV1
    preset: "Av1QualityPreset",
    size: "Av1FrameSize",
    rate: "Av1FrameRate",
    rc: "Av1RateControlMethod",
    rc_cqp: 0,
    rc_cbr: 3,
    rc_vbr: 2,
    rc_qvbr: 4,
    target: "Av1TargetBitrate",
    peak: "Av1PeakBitrate",
    qp: ["Av1QIndex_Intra", "Av1QIndex_Inter"],
    quality: "Av1QvbrQualityLevel",
    filler: "Av1FillerData",
    buffer: "Av1VBVBufferSize",
    skip: "Av1RateControlSkipFrameEnable",
    output_type: "Av1OutputFrameType",
    gop: &["Av1GOPSize"],
    fixed: &[
        ("Av1HeaderInsertionMode", 2), // KEY_FRAME_ALIGNED
        ("Av1AlignmentMode", 3),       // NO_RESTRICTIONS
        ("Av1BPicturesPattern", 0),
    ],
    color: [
        "Av1OutputColorProfile",
        "Av1OutputColorTransferChar",
        "Av1OutputColorPrimaries",
        "Av1NominalRange",
    ],
    input_color: [
        "Av1InputColorProfile",
        "Av1InputColorTransferChar",
        "Av1InputColorPrimaries",
        "Av1InputFullRangeColor",
    ],
    lookahead: "Av1EnablePreAnalysis",
    aq: ("Av1AQMode", false),
    profile: None,
    force_key: ("Av1ForceFrameType", 1),
    force_headers: &[],
};

pub(crate) fn names(codec: Codec) -> Names {
    match codec {
        Codec::H264 => H264_NAMES,
        Codec::Hevc => HEVC_NAMES,
        Codec::Av1 => AV1_NAMES,
    }
}

/// A preset's value for `codec`.
#[expect(
    clippy::match_same_arms,
    reason = "a table of each codec's own values: equal ones are a coincidence"
)]
fn preset(codec: Codec, preset: Preset) -> i64 {
    match (codec, preset) {
        (Codec::H264, Preset::Balanced) => 0,
        (Codec::H264, Preset::Speed) => 1,
        (Codec::H264, Preset::Quality) => 2,
        (Codec::H264, Preset::HighQuality) => 3,
        (Codec::Hevc, Preset::Quality) => 0,
        (Codec::Hevc, Preset::Balanced) => 5,
        (Codec::Hevc, Preset::Speed) => 10,
        (Codec::Hevc, Preset::HighQuality) => 15,
        (Codec::Av1, Preset::HighQuality) => 0,
        (Codec::Av1, Preset::Quality) => 30,
        (Codec::Av1, Preset::Balanced) => 70,
        (Codec::Av1, Preset::Speed) => 100,
    }
}

/// An H.264 profile's `profile_idc`, as AMF takes it.
pub fn profile_idc(profile: Profile) -> i64 {
    match profile {
        Profile::Baseline => 66,
        Profile::Main => 77,
        Profile::High => 100,
    }
}

/// The plan for `s`, fed `input`.
pub fn plan(s: &Settings, input: Input) -> Plan {
    let n = names(s.codec);
    let mut out = Vec::new();
    let mut put = |name, value, when| out.push(Property { name, value, when });
    let depth = s.depth;
    put(n.usage.0, Value::Int(n.usage.1), When::Before);
    let p = depth.map_or(Preset::Balanced, |d| d.preset);
    put(n.preset, Value::Int(preset(s.codec, p)), When::Before);
    if let (Some(name), Some(d)) = (n.profile, depth) {
        put(name, Value::Int(profile_idc(d.profile)), When::Before);
    }
    put(n.size, Value::Size(s.width, s.height), When::Before);
    for (name, value) in n.fixed {
        put(name, Value::Int(*value), When::Before);
    }
    // The VUI: BT.709 primaries and matrix, the space's transfer, the range. AMF's
    // profile names the matrix and range together.
    let (primaries, transfer, _, full) = s.color.codes();
    let profile = if full { 7 } else { 1 };
    let color = [
        Value::Int(profile),
        Value::Int(i64::from(transfer)),
        Value::Int(i64::from(primaries)),
        Value::Bool(full),
    ];
    for (name, value) in n.color.into_iter().zip(color) {
        put(name, value, When::Before);
    }
    if input == Input::Nv12 {
        for (name, value) in n.input_color.into_iter().zip(color) {
            put(name, value, When::Try);
        }
    }
    if let Some(d) = depth {
        let variable = matches!(s.rate_control, RateControl::Vbr | RateControl::Qvbr);
        if d.lookahead && variable {
            put(n.lookahead, Value::Bool(true), When::Before);
        }
        if s.rate_control != RateControl::Cqp {
            let (name, flag) = n.aq;
            let value = if flag {
                Value::Bool(d.psycho_visual)
            } else {
                Value::Int(i64::from(d.psycho_visual))
            };
            put(name, value, When::Before);
        }
    }
    put(n.rate, Value::Rate(s.fps, 1), When::Always);
    let method = match s.rate_control {
        RateControl::Cbr => n.rc_cbr,
        RateControl::Vbr => n.rc_vbr,
        RateControl::Cqp => n.rc_cqp,
        RateControl::Qvbr => n.rc_qvbr,
    };
    put(n.rc, Value::Int(method), When::Always);
    let target = i64::try_from(s.bitrate).unwrap_or(i64::MAX);
    let peak = i64::try_from(s.peak).unwrap_or(i64::MAX).max(target);
    put(n.target, Value::Int(target), When::Always);
    put(n.peak, Value::Int(peak), When::Always);
    if s.rate_control == RateControl::Cqp {
        let q = if s.codec == Codec::Av1 {
            (i64::from(s.qp) * 5).clamp(1, 255)
        } else {
            i64::from(s.qp)
        };
        for name in n.qp {
            put(name, Value::Int(q), When::Always);
        }
    }
    if s.rate_control == RateControl::Qvbr {
        let q = depth.map_or(23, |d| d.quality);
        put(
            n.quality,
            Value::Int(i64::from(q.clamp(1, 51))),
            When::Always,
        );
    }
    put(n.filler, Value::Bool(false), When::Always);
    // Low latency's own buffer is 4 Mbit, less than one keyframe of a detailed game at
    // 1440p, and it may skip frames to win that back: whole seconds then show only
    // their keyframe. A second at the peak holds any keyframe, and a frame is never
    // skipped.
    put(n.buffer, Value::Int(peak), When::TryAlways);
    put(n.skip, Value::Bool(false), When::TryAlways);
    for name in n.gop {
        put(name, Value::Int(i64::from(s.gop_frames)), When::Always);
    }
    Plan {
        component: n.component,
        output_type: n.output_type,
        properties: out,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Depth;
    use glint_core::config::Encode;

    fn settings(codec: Codec, rate_control: RateControl) -> Settings {
        let encode = Encode {
            codec,
            rate_control,
            ..Encode::default()
        };
        Settings::asked(&encode, 1920, 1080, 60)
    }

    fn value(plan: &Plan, name: &str) -> Option<Value> {
        plan.properties
            .iter()
            .find(|p| p.name == name)
            .map(|p| p.value)
    }

    /// AMF refuses pre-analysis while fed BGRA, so a config asking QVBR or
    /// look-ahead runs VBR without it until the encoder takes NV12.
    #[test]
    fn qvbr_and_look_ahead_wait_for_the_encoder_to_read_ahead() {
        let encode = Encode {
            rate_control: RateControl::Qvbr,
            lookahead: true,
            ..Encode::default()
        };
        let s = Settings::from_config(&encode, 1920, 1080, 60);
        let asked = Settings::asked(&encode, 1920, 1080, 60);
        if glint_core::config::PRE_ANALYSIS {
            assert_eq!(s, asked);
        } else {
            assert_eq!(s.rate_control, RateControl::Vbr);
            assert!(!s.depth.expect("depth").lookahead);
            assert_eq!(s.peak, asked.peak);
            assert_eq!(
                Settings {
                    rate_control: RateControl::Qvbr,
                    depth: asked.depth,
                    ..s
                },
                asked
            );
        }
    }

    /// the VUI declares the stream's color, as `ColorSpace.h` numbers it;
    /// NV12 that Glint converted is said to be in that color already, where the
    /// encoder knows the property.
    #[test]
    fn the_stream_s_color_reaches_the_encoder() {
        use glint_core::media::{Color, ColorRange, ColorSpace};
        for codec in [Codec::H264, Codec::Hevc, Codec::Av1] {
            let n = super::names(codec);
            let at = |p: &Plan, name: &str| {
                p.properties
                    .iter()
                    .find(|x| x.name == name)
                    .map(|x| (x.value, x.when))
            };
            let limited = plan(&settings(codec, RateControl::Cbr), Input::Bgra);
            assert_eq!(
                at(&limited, n.color[0]),
                Some((Value::Int(1), When::Before))
            );
            assert_eq!(
                at(&limited, n.color[1]),
                Some((Value::Int(1), When::Before))
            );
            assert_eq!(
                at(&limited, n.color[3]),
                Some((Value::Bool(false), When::Before))
            );
            assert!(
                n.input_color
                    .iter()
                    .all(|name| at(&limited, name).is_none())
            );
            let s = Settings {
                color: Color {
                    space: ColorSpace::Srgb,
                    range: ColorRange::Full,
                },
                ..settings(codec, RateControl::Cbr)
            };
            let full = plan(&s, Input::Nv12);
            let want = [
                Value::Int(7),
                Value::Int(13),
                Value::Int(1),
                Value::Bool(true),
            ];
            for (i, value) in want.into_iter().enumerate() {
                assert_eq!(
                    at(&full, n.color[i]),
                    Some((value, When::Before)),
                    "{codec:?}"
                );
                assert_eq!(
                    at(&full, n.input_color[i]),
                    Some((value, When::Try)),
                    "{codec:?}"
                );
            }
        }
    }

    #[test]
    fn without_its_depth_the_plan_is_what_glint_always_asked_for() {
        for codec in [Codec::H264, Codec::Hevc, Codec::Av1] {
            let s = Settings {
                depth: None,
                ..settings(codec, RateControl::Cbr)
            };
            let names: Vec<&str> = plan(&s, Input::Bgra)
                .properties
                .iter()
                .map(|p| p.name)
                .collect();
            let n = super::names(codec);
            let mut before = vec![n.usage.0, n.preset, n.size];
            before.extend(n.fixed.iter().map(|(name, _)| *name));
            before.extend(n.color);
            before.extend([n.rate, n.rc, n.target, n.peak, n.filler, n.buffer, n.skip]);
            before.extend(n.gop);
            assert_eq!(names, before, "{codec:?}");
            let p = plan(&s, Input::Bgra);
            assert_eq!(
                value(&p, n.preset),
                Some(Value::Int(preset(codec, Preset::Balanced)))
            );
        }
    }

    #[test]
    fn every_rate_control_reaches_the_encoder_with_its_own_number() {
        let rc = |codec, rate| {
            let s = settings(codec, rate);
            value(&plan(&s, Input::Bgra), super::names(codec).rc)
        };
        assert_eq!(rc(Codec::H264, RateControl::Cbr), Some(Value::Int(1)));
        assert_eq!(rc(Codec::Hevc, RateControl::Cbr), Some(Value::Int(3)));
        assert_eq!(rc(Codec::Av1, RateControl::Cbr), Some(Value::Int(3)));
        for codec in [Codec::H264, Codec::Hevc, Codec::Av1] {
            assert_eq!(rc(codec, RateControl::Vbr), Some(Value::Int(2)));
            assert_eq!(rc(codec, RateControl::Cqp), Some(Value::Int(0)));
            assert_eq!(rc(codec, RateControl::Qvbr), Some(Value::Int(4)));
        }
    }

    #[test]
    fn the_peak_and_the_quality_reach_the_encoder() {
        let mut encode = Encode {
            codec: Codec::Hevc,
            rate_control: RateControl::Vbr,
            bitrate_kbps: 20_000,
            ..Encode::default()
        };
        let peak = |e: &Encode| {
            value(
                &plan(&Settings::asked(e, 1920, 1080, 60), Input::Bgra),
                "HevcPeakBitrate",
            )
        };
        assert_eq!(peak(&encode), Some(Value::Int(30_000_000)));
        encode.max_bitrate_kbps = 40_000;
        assert_eq!(peak(&encode), Some(Value::Int(40_000_000)));
        // Never under the target.
        encode.max_bitrate_kbps = 10_000;
        assert_eq!(peak(&encode), Some(Value::Int(20_000_000)));
        encode.rate_control = RateControl::Cbr;
        assert_eq!(peak(&encode), Some(Value::Int(20_000_000)));
        encode.rate_control = RateControl::Qvbr;
        encode.quality = 30;
        let p = plan(&Settings::asked(&encode, 1920, 1080, 60), Input::Bgra);
        assert_eq!(value(&p, "HevcQvbrQualityLevel"), Some(Value::Int(30)));
        let q = p
            .properties
            .iter()
            .find(|p| p.name == "HevcQvbrQualityLevel")
            .map(|p| p.when);
        assert_eq!(q, Some(When::Always));
    }

    /// Every rate control, and the plain settings an encoder that refuses the rest is
    /// opened with: a keyframe fits the buffer, and no frame is skipped to pay for it.
    #[test]
    fn a_large_keyframe_never_costs_the_frames_after_it() {
        for codec in [Codec::H264, Codec::Hevc, Codec::Av1] {
            for rate in [
                RateControl::Cbr,
                RateControl::Vbr,
                RateControl::Cqp,
                RateControl::Qvbr,
            ] {
                for s in [settings(codec, rate), settings(codec, rate).plain()] {
                    let n = super::names(codec);
                    let p = plan(&s, Input::Nv12);
                    let at = |name| {
                        let found = p.properties.iter().find(|p| p.name == name);
                        found.map(|p| (p.value, p.when))
                    };
                    assert_eq!(
                        at(n.skip),
                        Some((Value::Bool(false), When::TryAlways)),
                        "{codec:?} {rate:?}"
                    );
                    let Some((Value::Int(buffer), When::TryAlways)) = at(n.buffer) else {
                        panic!("{codec:?} {rate:?}: no buffer");
                    };
                    assert_eq!(value(&p, n.peak), Some(Value::Int(buffer)));
                    assert!(buffer >= i64::try_from(s.bitrate).unwrap());
                }
            }
        }
    }

    #[test]
    fn each_preset_has_its_codecs_number() {
        let at = |codec, preset| {
            let encode = Encode {
                codec,
                preset,
                ..Encode::default()
            };
            value(
                &plan(&Settings::asked(&encode, 1920, 1080, 60), Input::Bgra),
                super::names(codec).preset,
            )
        };
        let all = |codec| Preset::ALL.map(|p| at(codec, p));
        let ints = |v: [i64; 4]| v.map(|i| Some(Value::Int(i)));
        assert_eq!(all(Codec::H264), ints([1, 0, 2, 3]));
        assert_eq!(all(Codec::Hevc), ints([10, 5, 0, 15]));
        assert_eq!(all(Codec::Av1), ints([100, 70, 30, 0]));
    }

    #[test]
    fn the_profile_is_h264_s_alone() {
        for profile in Profile::ALL {
            let encode = Encode {
                codec: Codec::H264,
                profile,
                ..Encode::default()
            };
            let p = plan(&Settings::asked(&encode, 1920, 1080, 60), Input::Bgra);
            assert_eq!(value(&p, "Profile"), Some(Value::Int(profile_idc(profile))));
        }
        assert_eq!(profile_idc(Profile::High), 100);
        for codec in [Codec::Hevc, Codec::Av1] {
            let s = settings(codec, RateControl::Cbr);
            assert!(
                !plan(&s, Input::Bgra)
                    .properties
                    .iter()
                    .any(|p| p.name.ends_with("Profile") && !p.name.contains("Color"))
            );
        }
    }

    #[test]
    fn look_ahead_is_for_variable_rates_and_psycho_visual_is_not_for_cqp() {
        let with = |codec, rate_control, lookahead, psycho_visual| {
            let encode = Encode {
                codec,
                rate_control,
                lookahead,
                psycho_visual,
                ..Encode::default()
            };
            plan(&Settings::asked(&encode, 1920, 1080, 60), Input::Bgra)
        };
        let p = with(Codec::H264, RateControl::Vbr, true, true);
        assert_eq!(value(&p, "EnablePreAnalysis"), Some(Value::Bool(true)));
        assert_eq!(value(&p, "EnableVBAQ"), Some(Value::Bool(true)));
        let p = with(Codec::Hevc, RateControl::Qvbr, true, false);
        assert_eq!(value(&p, "HevcEnablePreAnalysis"), Some(Value::Bool(true)));
        assert_eq!(value(&p, "HevcEnableVBAQ"), Some(Value::Bool(false)));
        let p = with(Codec::Av1, RateControl::Cbr, true, true);
        assert_eq!(
            value(&p, "Av1EnablePreAnalysis"),
            None,
            "CBR has no look-ahead"
        );
        assert_eq!(value(&p, "Av1AQMode"), Some(Value::Int(1)));
        let p = with(Codec::Hevc, RateControl::Cqp, true, true);
        assert_eq!(
            value(&p, "HevcEnableVBAQ"),
            None,
            "CQP has no psycho-visual"
        );
        assert_eq!(value(&p, "HevcEnablePreAnalysis"), None);
        // Each is set before the encoder starts.
        let p = with(Codec::H264, RateControl::Vbr, true, true);
        for name in [
            "EnablePreAnalysis",
            "EnableVBAQ",
            "Profile",
            "QualityPreset",
        ] {
            let when = p.properties.iter().find(|p| p.name == name).map(|p| p.when);
            assert_eq!(when, Some(When::Before), "{name}");
        }
    }

    #[test]
    fn falling_back_drops_the_depth_qvbr_and_the_color() {
        use glint_core::media::{Color, ColorRange, ColorSpace};
        let encode = Encode {
            codec: Codec::Hevc,
            rate_control: RateControl::Qvbr,
            preset: Preset::HighQuality,
            lookahead: true,
            color_space: ColorSpace::Srgb,
            color_range: ColorRange::Full,
            ..Encode::default()
        };
        let s = Settings::asked(&encode, 1920, 1080, 60);
        let plain = s.plain();
        assert_eq!(plain.depth, None);
        assert_eq!(plain.color, Color::default());
        assert_eq!(plain.stream().color, Color::default(), "the stream says so");
        assert_eq!(plain.rate_control, RateControl::Vbr);
        assert_eq!(plain.peak, s.peak);
        assert_ne!(plain, s);
        assert_eq!(plain.plain(), plain);
        let _ = Depth::default();
    }
}
