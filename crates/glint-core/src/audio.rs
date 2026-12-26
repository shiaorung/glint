//! Audio before encoding: every track is brought onto the service clock in
//! one master format, so tracks stay in sync with each other and with video however
//! their devices' clocks wander. Pure: devices hand blocks in, samples come out.
//!
//! A device block says when its first frame was captured, on the service clock. The
//! [`Aligner`] keeps a continuous stream whose frame `k` belongs at
//! `origin + k / RATE`, and compares each block's time with where the stream says it
//! should land:
//! - more than [`GAP`] late: the missing time is filled with silence (the device went
//!   quiet, or delivered nothing while the endpoint idled);
//! - more than [`GAP`] early: the overlap is dropped;
//! - more than [`SLIP`] off: one frame is repeated or skipped, which corrects clock
//!   drift far faster than any real device drifts (up to 1 frame per block, about
//!   2,000 ppm at 10 ms blocks) without an audible gap. The first block is filled or
//!   trimmed instead: there is no sound before it to break.

use std::time::Duration;

use crate::clock::Timestamp;

/// Frames per second of every track before encoding.
pub const RATE: u32 = 48_000;
/// Channels of every track before encoding, interleaved.
pub const CHANNELS: usize = 2;
/// A block off by more than this is filled or trimmed at once.
pub const GAP: Duration = Duration::from_millis(40);
/// A block off by more than this slips one frame toward its true time.
pub const SLIP: Duration = Duration::from_millis(1);

/// What one [`Aligner::push`] did, for counters and tests.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pushed {
    /// Frames appended to the stream, silence included.
    pub frames: u64,
    /// Silent frames inserted for a gap.
    pub filled: u64,
    /// Frames of the block dropped as overlap or slip.
    pub dropped: u64,
    /// Frames repeated to slip forward.
    pub repeated: u64,
}

/// Places device blocks on the service clock. See the module docs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Aligner {
    origin: Option<Timestamp>,
    frames: u64,
}

impl Aligner {
    /// A stream that starts with its first block.
    pub fn new() -> Self {
        Self::default()
    }

    /// A stream whose frame 0 belongs at `origin`: a source that stays quiet at
    /// first is led by silence from there.
    pub fn starting_at(origin: Timestamp) -> Self {
        Self {
            origin: Some(origin),
            frames: 0,
        }
    }

    /// Appends silence to `out` so the stream reaches `time`, for a source that
    /// delivers nothing while idle. Returns the frames appended (0 when the stream
    /// already reaches `time`, or has not started).
    pub fn fill_to(&mut self, time: Timestamp, out: &mut Vec<f32>) -> u64 {
        let Some(end) = self.time_of(self.frames) else {
            return 0;
        };
        let gap = time.saturating_since(end);
        let frames = u64::try_from(gap.as_nanos() * u128::from(RATE) / 1_000_000_000).unwrap_or(0);
        out.extend(std::iter::repeat_n(0.0, frames as usize * CHANNELS));
        self.frames += frames;
        frames
    }

    /// How far the stream ends short of `time`: none when it reaches it, or has not
    /// started.
    pub fn short_of(&self, time: Timestamp) -> Duration {
        self.time_of(self.frames)
            .map_or(Duration::ZERO, |end| time.saturating_since(end))
    }

    /// When frame `frame` of the stream belongs, or `None` before the first block.
    pub fn time_of(&self, frame: u64) -> Option<Timestamp> {
        let nanos = u128::from(frame) * 1_000_000_000 / u128::from(RATE);
        self.origin
            .map(|o| o + Duration::from_nanos(u64::try_from(nanos).unwrap_or(u64::MAX)))
    }

    /// Frames in the stream so far.
    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// Appends `samples` (interleaved, [`CHANNELS`] wide), captured from `time`, to
    /// `out`, aligned as the module docs describe.
    pub fn push(&mut self, time: Timestamp, samples: &[f32], out: &mut Vec<f32>) -> Pushed {
        let block = samples.len() / CHANNELS;
        let samples = &samples[..block * CHANNELS];
        let mut pushed = Pushed::default();
        let Some(expected) = self.time_of(self.frames) else {
            self.origin = Some(time);
            out.extend_from_slice(samples);
            self.frames = block as u64;
            pushed.frames = block as u64;
            return pushed;
        };
        let error = i128::from(time.as_nanos()) - i128::from(expected.as_nanos());
        // The first block goes right where it belongs.
        let gap = if self.frames == 0 { SLIP } else { GAP };
        let gap = i128::try_from(gap.as_nanos()).unwrap_or(i128::MAX);
        let slip = i128::try_from(SLIP.as_nanos()).unwrap_or(i128::MAX);
        let to_frames = |nanos: i128| -> usize {
            usize::try_from((nanos.unsigned_abs() * u128::from(RATE) + 500_000_000) / 1_000_000_000)
                .unwrap_or(usize::MAX)
        };
        let (skip, fill, repeat) = if error > gap {
            (0, to_frames(error), false)
        } else if error < -gap {
            (to_frames(error).min(block), 0, false)
        } else if error > slip {
            (0, 0, block > 0)
        } else if error < -slip && block > 1 {
            (1, 0, false)
        } else {
            (0, 0, false)
        };
        out.extend(std::iter::repeat_n(0.0, fill * CHANNELS));
        if repeat {
            out.extend_from_slice(&samples[..CHANNELS]);
        }
        out.extend_from_slice(&samples[skip * CHANNELS..]);
        let added = fill + usize::from(repeat) + (block - skip);
        self.frames += added as u64;
        pushed.frames = added as u64;
        pushed.filled = fill as u64;
        pushed.dropped = skip as u64;
        pushed.repeated = u64::from(repeat);
        pushed
    }
}

/// Frames per waveform peak: 5.3 ms at 48 kHz, finer than a video frame.
pub const PEAK_FRAMES: usize = 256;

/// The loudest sample of each [`PEAK_FRAMES`] frames, across channels, as 0 to
/// 32767 (full scale and beyond clip to 32767). A short last bucket still counts.
pub fn peaks(samples: &[f32]) -> Vec<u16> {
    samples
        .chunks(PEAK_FRAMES * CHANNELS)
        .map(|bucket| {
            let max = bucket.iter().fold(0.0f32, |m, s| m.max(s.abs()));
            (max.min(1.0) * 32767.0).round() as u16
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{Aligner, CHANNELS, GAP, RATE, SLIP, peaks};
    use crate::clock::Timestamp;
    use std::time::Duration;

    /// Multiplies every sample by `gain` (0 mutes).
    fn apply_gain(samples: &mut [f32], gain: f32) {
        if (gain - 1.0).abs() < f32::EPSILON {
            return;
        }
        for s in samples {
            *s *= gain;
        }
    }

    const BLOCK: usize = 480; // 10 ms

    fn block(value: f32) -> Vec<f32> {
        vec![value; BLOCK * CHANNELS]
    }

    fn nanos(secs: f64) -> Timestamp {
        Timestamp::from_nanos((secs * 1e9).round() as u64)
    }

    #[test]
    fn an_exact_device_passes_through_untouched() {
        let mut a = Aligner::new();
        let mut out = Vec::new();
        for i in 0..1000u64 {
            let p = a.push(nanos(5.0 + i as f64 * 0.01), &block(0.5), &mut out);
            assert_eq!((p.filled, p.dropped, p.repeated), (0, 0, 0), "block {i}");
        }
        assert_eq!(out.len(), 1000 * BLOCK * CHANNELS);
        assert_eq!(a.time_of(48_000), Some(nanos(6.0)));
    }

    #[test]
    fn jitter_inside_the_slip_window_is_ignored() {
        let mut a = Aligner::new();
        let mut out = Vec::new();
        for i in 0..1000u64 {
            let jitter = if i % 2 == 0 { 0.0004 } else { -0.0004 };
            let p = a.push(nanos(1.0 + i as f64 * 0.01 + jitter), &block(0.1), &mut out);
            assert_eq!((p.dropped, p.repeated), (0, 0), "block {i}");
        }
    }

    /// Tracks stay in sync across a 10-minute buffer. A device
    /// 100 ppm fast and one 100 ppm slow both stay within the slip window of the
    /// service clock for all ten minutes.
    #[test]
    fn drifting_devices_stay_within_a_millisecond_over_ten_minutes() {
        for ppm in [100.0f64, -100.0] {
            let device_rate = f64::from(RATE) * (1.0 + ppm * 1e-6);
            let mut a = Aligner::new();
            let mut out = Vec::new();
            let blocks = 600 * 100; // ten minutes of 10 ms blocks
            let mut worst = 0.0f64;
            for i in 0..blocks {
                // The device says this block's first frame was captured at this time.
                let t = 1.0 + (i * BLOCK) as f64 / device_rate;
                a.push(nanos(t), &block(0.2), &mut out);
                // Where the stream put that frame versus when it happened.
                let placed = a.frames() - BLOCK as u64;
                let at = a.time_of(placed).unwrap().as_secs_f64();
                worst = worst.max((at - t).abs());
            }
            let window = SLIP.as_secs_f64() + 1.0 / f64::from(RATE);
            assert!(
                worst <= window,
                "{ppm} ppm: worst error {worst:.6} s > {window:.6} s"
            );
            // 60 ms of drift was corrected one frame at a time, never by a gap.
            let corrected = (a.frames() as i64 - (blocks * BLOCK) as i64).unsigned_abs();
            assert!((2700..3000).contains(&corrected), "{ppm} ppm: {corrected}");
        }
    }

    #[test]
    fn a_gap_is_filled_with_silence_and_an_overlap_is_dropped() {
        let mut a = Aligner::new();
        let mut out = Vec::new();
        a.push(nanos(1.0), &block(1.0), &mut out);
        // The next block arrives 500 ms late (the endpoint idled).
        let p = a.push(nanos(1.51), &block(1.0), &mut out);
        assert_eq!(p.filled, 24_000);
        assert_eq!(a.time_of(a.frames()), Some(nanos(1.52)));
        let silent = out[BLOCK * CHANNELS..(BLOCK + 24_000) * CHANNELS].iter();
        assert!(silent.into_iter().all(|s| *s == 0.0));
        // Then one that starts 100 ms before the stream's end: its overlap goes.
        let p = a.push(nanos(1.42), &block(1.0), &mut out);
        assert_eq!(p.dropped, BLOCK as u64, "the whole block overlaps");
        let p = a.push(
            nanos(1.52 - GAP.as_secs_f64() * 2.0),
            &vec![1.0; 9600 * 2],
            &mut out,
        );
        assert_eq!(p.dropped, 3840);
        assert_eq!(a.time_of(a.frames()), Some(nanos(1.52 + 0.12)));
    }

    #[test]
    fn a_quiet_source_is_led_and_kept_current_by_silence() {
        let mut a = Aligner::starting_at(nanos(10.0));
        let mut out = Vec::new();
        assert_eq!(a.fill_to(nanos(10.5), &mut out), 24_000);
        assert_eq!(a.fill_to(nanos(10.4), &mut out), 0, "never moves back");
        // Real audio arriving at 11.0 s continues after a filled gap.
        let p = a.push(nanos(11.0), &block(0.3), &mut out);
        assert_eq!(p.filled, 24_000);
        assert_eq!(a.time_of(a.frames()), Some(nanos(11.01)));
        assert_eq!(Aligner::new().fill_to(nanos(1.0), &mut out), 0);
    }

    /// A device's first block comes a little after the track started, and belongs there:
    /// not at the start, sliding into place over the next twenty seconds.
    #[test]
    fn the_first_block_lands_on_its_time_to_the_sample() {
        for late in [0.002, 0.030, -0.004] {
            let mut a = Aligner::starting_at(nanos(10.0));
            let mut out = Vec::new();
            a.push(nanos(10.0 + late), &block(1.0), &mut out);
            assert_eq!(a.time_of(a.frames()), Some(nanos(10.01 + late)), "{late}");
            for i in 1..100u32 {
                let time = nanos(10.0 + late + f64::from(i) * 0.01);
                let p = a.push(time, &block(1.0), &mut out);
                assert_eq!((p.filled, p.dropped, p.repeated), (0, 0, 0), "{late}: {i}");
            }
        }
    }

    #[test]
    fn a_stream_says_how_far_it_ends_short_of_a_time() {
        let mut a = Aligner::starting_at(nanos(10.0));
        a.push(nanos(10.0), &block(0.3), &mut Vec::new());
        let hours = 8.0 * 3600.0;
        assert_eq!(
            a.short_of(nanos(10.01 + hours)),
            Duration::from_secs(8 * 3600)
        );
        assert_eq!(a.short_of(nanos(10.0)), Duration::ZERO, "it reaches that");
        assert_eq!(Aligner::new().short_of(nanos(10.0)), Duration::ZERO);
    }

    #[test]
    fn gain_scales_and_zero_mutes() {
        let mut s = vec![0.5, -0.5];
        apply_gain(&mut s, 0.5);
        assert_eq!(s, [0.25, -0.25]);
        apply_gain(&mut s, 0.0);
        assert_eq!(s, [0.0, 0.0]);
    }

    #[test]
    fn peaks_take_the_loudest_sample_per_bucket() {
        let mut s = vec![0.0f32; 512 * CHANNELS + 10];
        s[3] = -0.5;
        s[600] = 2.0;
        assert_eq!(peaks(&s), [16384, 32767, 0]);
    }
}
