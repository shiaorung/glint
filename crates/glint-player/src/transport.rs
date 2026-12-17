//! Where playback is, pure: a media position anchored to a moment of the
//! app's clock, moving at the speed while playing. Every change re-anchors, so the
//! position never jumps except where asked to (a seek, a frame step).

use std::time::Duration;

use glint_core::clock::Timestamp;

/// The speeds playback offers, slowest first. Sound plays at each, its pitch kept.
pub const SPEEDS: [f32; 4] = [0.25, 0.5, 1.0, 2.0];

/// Play, pause, seek and speed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transport {
    /// The clip's length.
    pub duration: Duration,
    /// Playing (or paused).
    pub playing: bool,
    /// Media time per clock time (one of [`SPEEDS`]).
    pub speed: f32,
    anchor: Duration,
    since: Timestamp,
}

impl Default for Transport {
    fn default() -> Self {
        Self::new(Duration::ZERO)
    }
}

impl Transport {
    /// Paused at the start of a clip of `duration`.
    pub fn new(duration: Duration) -> Self {
        Self {
            duration,
            playing: false,
            speed: 1.0,
            anchor: Duration::ZERO,
            since: Timestamp::ZERO,
        }
    }

    /// The position at `now`, within the clip.
    pub fn position(&self, now: Timestamp) -> Duration {
        if !self.playing {
            return self.anchor.min(self.duration);
        }
        let ran = now
            .saturating_since(self.since)
            .mul_f64(f64::from(self.speed));
        (self.anchor + ran).min(self.duration)
    }

    /// Whether playback has reached the end at `now`.
    pub fn ended(&self, now: Timestamp) -> bool {
        self.position(now) >= self.duration
    }

    fn anchor_at(&mut self, position: Duration, now: Timestamp) {
        self.anchor = position.min(self.duration);
        self.since = now;
    }

    /// Plays from where it is; from the start when it had ended.
    pub fn play(&mut self, now: Timestamp) {
        let from = if self.ended(now) {
            Duration::ZERO
        } else {
            self.position(now)
        };
        self.anchor_at(from, now);
        self.playing = true;
    }

    /// Pauses where it is.
    pub fn pause(&mut self, now: Timestamp) {
        let at = self.position(now);
        self.anchor_at(at, now);
        self.playing = false;
    }

    /// Plays or pauses.
    pub fn toggle(&mut self, now: Timestamp) {
        if self.playing {
            self.pause(now);
        } else {
            self.play(now);
        }
    }

    /// Goes to `to` (within the clip), playing on if it was.
    pub fn seek(&mut self, to: Duration, now: Timestamp) {
        self.anchor_at(to, now);
    }

    /// Pauses and moves by `frames` whole frames at `fps`, landing on a frame.
    pub fn step(&mut self, frames: i64, fps: u32, now: Timestamp) {
        self.pause(now);
        let fps = u64::from(fps.max(1));
        let frame_ns = 1_000_000_000 / fps;
        let current = u64::try_from(self.anchor.as_nanos()).unwrap_or(u64::MAX) / frame_ns.max(1);
        let target = (current as i64 + frames).max(0) as u64;
        let last = u64::try_from(self.duration.as_nanos()).unwrap_or(u64::MAX) / frame_ns.max(1);
        self.anchor = Duration::from_nanos(target.min(last.saturating_sub(1)) * frame_ns);
    }

    /// Plays at `speed` from now on (snapped to one of [`SPEEDS`]).
    pub fn set_speed(&mut self, speed: f32, now: Timestamp) {
        let at = self.position(now);
        self.anchor_at(at, now);
        self.speed = SPEEDS
            .iter()
            .copied()
            .min_by(|a, b| (a - speed).abs().total_cmp(&(b - speed).abs()))
            .unwrap_or(1.0);
    }

    /// The next speed up (`faster`) or down, stopping at the ends.
    pub fn shift_speed(&mut self, faster: bool, now: Timestamp) {
        let at = SPEEDS.iter().position(|s| *s == self.speed).unwrap_or(2);
        let next = if faster {
            (at + 1).min(SPEEDS.len() - 1)
        } else {
            at.saturating_sub(1)
        };
        self.set_speed(SPEEDS[next], now);
    }

    /// The speeds in turn, back to the slowest after the fastest (a click).
    pub fn cycle_speed(&mut self, now: Timestamp) {
        let at = SPEEDS.iter().position(|s| *s == self.speed).unwrap_or(2);
        self.set_speed(SPEEDS[(at + 1) % SPEEDS.len()], now);
    }

    /// At the end while playing: stops there. Call once a frame.
    pub fn tick(&mut self, now: Timestamp) {
        if self.playing && self.ended(now) {
            self.anchor_at(self.duration, now);
            self.playing = false;
        }
    }

    /// Whether the clip's sound plays now: while playing, at any speed.
    pub fn audible(&self) -> bool {
        self.playing
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(ms: u64) -> Timestamp {
        Timestamp::from_nanos(ms * 1_000_000)
    }

    fn ms(d: Duration) -> u128 {
        d.as_millis()
    }

    #[test]
    fn plays_pauses_and_stops_at_the_end() {
        let mut t = Transport::new(Duration::from_secs(10));
        t.play(at(1_000));
        assert_eq!(ms(t.position(at(3_500))), 2_500);
        t.pause(at(3_500));
        assert_eq!(ms(t.position(at(9_000))), 2_500, "paused stays put");
        t.play(at(9_000));
        t.tick(at(30_000));
        assert!(!t.playing && t.ended(at(30_000)));
        assert_eq!(ms(t.position(at(40_000))), 10_000);
        // Play again from the end starts over.
        t.play(at(40_000));
        assert_eq!(ms(t.position(at(40_500))), 500);
    }

    #[test]
    fn seek_keeps_playing_and_stays_inside_the_clip() {
        let mut t = Transport::new(Duration::from_secs(10));
        t.play(at(0));
        t.seek(Duration::from_secs(7), at(1_000));
        assert_eq!(ms(t.position(at(2_000))), 8_000);
        t.seek(Duration::from_secs(99), at(2_000));
        assert_eq!(ms(t.position(at(2_000))), 10_000);
    }

    #[test]
    fn a_frame_step_pauses_on_a_frame_and_never_leaves_the_clip() {
        let mut t = Transport::new(Duration::from_secs(2));
        t.play(at(0));
        t.step(1, 60, at(1_010));
        assert!(!t.playing);
        // 1.010 s is inside frame 60; one on is frame 61.
        assert_eq!(t.position(at(5_000)).as_nanos(), 61 * (1_000_000_000 / 60));
        t.step(-1_000, 60, at(5_000));
        assert_eq!(t.position(at(5_000)), Duration::ZERO);
        t.step(1_000, 60, at(5_000));
        assert_eq!(
            t.position(at(5_000)).as_nanos(),
            119 * (1_000_000_000 / 60),
            "the last frame"
        );
    }

    #[test]
    fn speed_re_anchors_snaps_and_stays_audible() {
        let mut t = Transport::new(Duration::from_secs(60));
        t.play(at(0));
        assert!(t.audible());
        t.set_speed(0.4, at(2_000));
        assert_eq!(t.speed, 0.5);
        assert!(t.audible(), "its pitch kept");
        assert_eq!(
            ms(t.position(at(4_000))),
            3_000,
            "2 s at 1x, then 2 s at 0.5x"
        );
        t.shift_speed(true, at(4_000));
        t.shift_speed(true, at(4_000));
        t.shift_speed(true, at(4_000));
        assert_eq!(t.speed, 2.0, "stops at the fastest");
        t.cycle_speed(at(4_000));
        assert_eq!(t.speed, 0.25, "a click comes round");
    }
}
