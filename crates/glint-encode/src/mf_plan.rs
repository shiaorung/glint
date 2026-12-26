//! What Glint asks a Media Foundation video encoder for, pure, so
//! it is tested on any OS: the codec API's values for the settings, the profile
//! code, the parameter sets every keyframe must carry, and what an asynchronous
//! (hardware) encoder is owed as its events come.
//!
//! The Windows side is `mf_encode`: it opens the encoder and applies these.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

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

/// An asynchronous encoder's event, as far as feeding it goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// It wants a frame (`METransformNeedInput`).
    NeedInput,
    /// It has an encoded frame to take (`METransformHaveOutput`).
    HaveOutput,
    /// It has finished every frame it held (`METransformDrainComplete`).
    Drained,
    /// Anything else.
    Other,
}

/// What an asynchronous encoder asked for and has not had. Media Foundation's
/// hardware encoders ask for each frame with an event, and the ask may come
/// before the frame exists (the first comes as streaming starts). A frame that
/// comes after its ask is owed at once: no other event will come, the encoder
/// waiting for it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Asks {
    asked: u32,
    drained: bool,
}

impl Asks {
    /// `event` came: true when it brought an encoded frame to take.
    fn heard(&mut self, event: Event) -> bool {
        match event {
            Event::NeedInput => self.asked += 1,
            Event::Drained => self.drained = true,
            Event::HaveOutput => return true,
            Event::Other => {}
        }
        false
    }

    /// How many of the `waiting` frames to hand over now, the asks they answer
    /// counted off.
    fn owed(&mut self, waiting: usize) -> usize {
        let n = waiting.min(self.asked as usize);
        self.asked -= n as u32;
        n
    }

    /// Whether it has finished every frame it held.
    pub fn drained(&self) -> bool {
        self.drained
    }

    /// Hears every event `next` has, calling `take` for each that brought an
    /// encoded frame, and says how many of the `waiting` frames to hand over now.
    pub fn pump<E>(
        &mut self,
        waiting: usize,
        mut next: impl FnMut() -> Result<Option<Event>, E>,
        mut take: impl FnMut() -> Result<(), E>,
    ) -> Result<usize, E> {
        while let Some(event) = next()? {
            if self.heard(event) {
                take()?;
            }
        }
        Ok(self.owed(waiting))
    }
}

/// Whether a hardware encoder has stopped taking frames: every frame since
/// some moment found its slots full. One that hung, or that drops frames of its
/// own and so never gives their slots back, would otherwise drop every frame
/// from then on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stall {
    full_since: Option<Instant>,
}

impl Stall {
    /// A frame found room at `now`, or none: whether the encoder has had no room
    /// for `after` or more.
    pub fn heard(&mut self, room: bool, now: Instant, after: Duration) -> bool {
        if room {
            self.full_since = None;
            return false;
        }
        let since = *self.full_since.get_or_insert(now);
        now.duration_since(since) >= after
    }

    /// Until when a flush at `now` waits for the frames held: for `after`, counted from
    /// when the encoder last had room. One given up for having none is not waited for
    /// again.
    pub fn flushed_by(&self, now: Instant, after: Duration) -> Instant {
        self.full_since.unwrap_or(now) + after
    }
}

/// How far from its time a frame may come out, 100 ns: an encoder that counts in units
/// of its own rounds it, to a millisecond at most.
const ROUNDED: i64 = 10_000;

/// Takes from `times`, those of the frames put in, in the encoder's units and Glint's
/// own, the frame that came out at `hns`, and any before it, which the encoder left out:
/// frames come out in order (no B-frames).
pub fn came_out<T: Copy>(times: &mut VecDeque<(i64, T)>, hns: i64) -> Option<T> {
    let mut found = None;
    while let Some(&(at, time)) = times.front() {
        let off = at.saturating_sub(hns).saturating_abs();
        let nearer = found.is_none_or(|(least, _)| off < least);
        if at > hns && !(nearer && off <= ROUNDED) {
            break;
        }
        times.pop_front();
        found = Some((off, time));
    }
    found.map(|(_, time)| time)
}

/// The keyframes asked of a hardware encoder. One asked of a frame that found no room
/// is owed to the next that does: whoever asked goes on as if it were made, and what
/// follows would belong to the group before.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Keyframes {
    owed: bool,
}

impl Keyframes {
    /// A frame found room, or none, and was to be a keyframe or not: whether it goes
    /// in as one.
    pub fn heard(&mut self, asked: bool, room: bool) -> bool {
        let due = asked || self.owed;
        self.owed = due && !room;
        due && room
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Asks, Control, Event, ParamSets, RATE_CBR, RATE_QUALITY, RATE_VBR, Stall, came_out,
        controls, profile_code,
    };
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

    /// The frames that come out at `out`, of five put in 1/60 s apart.
    fn frames_out(out: [i64; 3]) -> [Option<i64>; 3] {
        let mut times = (0..5).map(|n| (n * 10_000_000 / 60, n)).collect();
        out.map(|hns| came_out(&mut times, hns))
    }

    /// An encoder that counts in units of its own (1/90,000 s, a millisecond) gives a
    /// frame's time back a little off: it is that frame's all the same, not the one
    /// before it.
    #[test]
    fn a_frame_comes_out_at_its_time_or_near_it() {
        let whole = [Some(0), Some(1), Some(2)];
        assert_eq!(frames_out([0, 166_666, 333_333]), whole);
        assert_eq!(frames_out([0, 166_555, 333_222]), whole, "1/90,000 s");
        assert_eq!(frames_out([0, 160_000, 330_000]), whole, "down to a ms");
        assert_eq!(
            frames_out([0, 170_000, 330_000]),
            whole,
            "to the nearest ms"
        );
        // Two left out, rounded or not.
        assert_eq!(
            frames_out([0, 500_000, 666_666]),
            [Some(0), Some(3), Some(4)]
        );
        assert_eq!(
            frames_out([0, 499_888, 666_555]),
            [Some(0), Some(3), Some(4)]
        );
        // Frames closer than that keep their own times.
        let mut close = [(0, 0), (4_000, 1), (8_000, 2)].into();
        assert_eq!(
            [0, 4_000, 8_000].map(|hns| came_out(&mut close, hns)),
            whole
        );
        assert_eq!(came_out(&mut close, 9_000), None, "none left");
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

    #[test]
    fn a_frame_after_its_ask_is_owed_with_no_event_after_it() {
        // Events as an encoder sends them, and how many frames were taken.
        fn pump(asks: &mut Asks, waiting: usize, events: &[Event]) -> (usize, usize) {
            let mut events = events.iter().copied();
            let mut taken = 0;
            let fed = asks
                .pump::<()>(
                    waiting,
                    || Ok(events.next()),
                    || {
                        taken += 1;
                        Ok(())
                    },
                )
                .unwrap_or_default();
            (fed, taken)
        }
        let mut asks = Asks::default();
        // Streaming starts: the encoder asks before any frame exists.
        assert_eq!(pump(&mut asks, 0, &[Event::NeedInput]), (0, 0));
        // The first frame comes with no event after it: it is owed now, or the
        // encoder, waiting for it, never asks again.
        assert_eq!(pump(&mut asks, 1, &[]), (1, 0), "the frame was asked for");
        assert_eq!(pump(&mut asks, 1, &[]), (0, 0), "one ask, one frame");
        // Asks pile up; frames go as they come, never more than asked.
        let three = [Event::NeedInput; 3];
        assert_eq!(pump(&mut asks, 2, &three), (2, 0));
        assert_eq!(pump(&mut asks, 5, &[]), (1, 0));
        assert_eq!(pump(&mut asks, 5, &[Event::Other]), (0, 0));
        // Output is taken as it is announced; the drain is remembered.
        let out = [Event::HaveOutput, Event::NeedInput, Event::HaveOutput];
        assert_eq!(pump(&mut asks, 1, &out), (1, 2));
        assert!(!asks.drained());
        pump(&mut asks, 0, &[Event::Drained]);
        assert!(asks.drained());
    }

    #[test]
    fn an_encoder_with_no_room_for_long_enough_has_stalled() {
        use std::time::{Duration, Instant};
        let after = Duration::from_secs(2);
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut stall = Stall::default();
        assert!(!stall.heard(false, at(0), after));
        assert!(!stall.heard(false, at(1_999), after));
        assert!(stall.heard(false, at(2_000), after));
        // Room again starts the count over.
        assert!(!stall.heard(true, at(2_100), after));
        assert!(!stall.heard(false, at(2_200), after));
        assert!(!stall.heard(false, at(4_100), after));
        assert!(stall.heard(false, at(4_200), after));
    }

    #[test]
    fn a_keyframe_asked_of_a_dropped_frame_is_owed_to_the_next() {
        let mut keys = super::Keyframes::default();
        assert!(keys.heard(true, true));
        assert!(!keys.heard(false, true), "one only");
        assert!(!keys.heard(true, false), "dropped");
        assert!(!keys.heard(false, false), "and the one after it");
        assert!(keys.heard(false, true), "owed");
        assert!(!keys.heard(false, true), "and paid");
    }

    #[test]
    fn a_flush_does_not_wait_again_for_an_encoder_that_was_given_up() {
        use std::time::{Duration, Instant};
        let after = Duration::from_secs(2);
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut stall = Stall::default();
        assert_eq!(stall.flushed_by(at(0), after), at(2_000));
        // Stopped while it is behind, it has what is left of its time.
        stall.heard(false, at(100), after);
        assert_eq!(stall.flushed_by(at(600), after), at(2_100));
        assert!(stall.heard(false, at(2_100), after));
        assert_eq!(stall.flushed_by(at(2_200), after), at(2_100));
        stall.heard(true, at(3_000), after);
        assert_eq!(stall.flushed_by(at(3_000), after), at(5_000));
    }
}
