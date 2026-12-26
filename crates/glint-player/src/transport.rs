//! Where playback is, pure: a media position anchored to a moment of the
//! app's clock, moving at the speed while playing. Every change re-anchors, so the
//! position never jumps except where asked to (a seek, a frame step).

use std::time::Duration;

use glint_core::clock::Timestamp;
use glint_core::edits::Grid;

/// The speeds playback offers, slowest first. Sound plays at each, its pitch kept.
pub const SPEEDS: [f32; 7] = [0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 2.0];

/// Where recorded speed is in [`SPEEDS`].
const RECORDED: usize = 3;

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
    /// When its clock was stopped, while it is.
    pub(crate) held: Option<Timestamp>,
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
            held: None,
        }
    }

    /// Its own time at `now`: it stands while the transport is held.
    fn clock(&self, now: Timestamp) -> Timestamp {
        self.held.map_or(now, |held| held.min(now))
    }

    /// Stops its clock at `now`: nothing can show or sound the clip. Playing or
    /// paused stays what it is, and what is asked meanwhile (a seek, a pause)
    /// stands.
    pub fn hold(&mut self, now: Timestamp) {
        self.held.get_or_insert(now);
    }

    /// Its clock runs on from `now`, from the same place.
    pub fn let_go(&mut self, now: Timestamp) {
        let at = self.position(now);
        self.held = None;
        self.anchor_at(at, now);
    }

    /// The position at `now`, within the clip.
    pub fn position(&self, now: Timestamp) -> Duration {
        if !self.playing {
            return self.anchor.min(self.duration);
        }
        let ran = self
            .clock(now)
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
        self.since = self.clock(now);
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

    /// Pauses and moves by `frames` whole frames at `fps`, landing on a frame's own
    /// time.
    pub fn step(&mut self, frames: i64, fps: u32, now: Timestamp) {
        self.pause(now);
        let grid = Grid::new(fps);
        let frame = |t: Duration| grid.frame_at(u64::try_from(t.as_micros()).unwrap_or(u64::MAX));
        let last = frame(self.duration).saturating_sub(1);
        let target = frame(self.anchor).saturating_add_signed(frames).min(last);
        self.anchor = Duration::from_micros(grid.time_of(target));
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
        let at = SPEEDS
            .iter()
            .position(|s| *s == self.speed)
            .unwrap_or(RECORDED);
        let next = if faster {
            (at + 1).min(SPEEDS.len() - 1)
        } else {
            at.saturating_sub(1)
        };
        self.set_speed(SPEEDS[next], now);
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
    fn held_it_stands_still_and_does_what_it_is_told() {
        let mut t = Transport::new(Duration::from_secs(10));
        t.play(at(0));
        t.set_speed(2.0, at(1_000));
        t.hold(at(2_000));
        t.hold(at(5_000));
        t.tick(at(60_000));
        assert!(t.playing);
        assert_eq!(ms(t.position(at(60_000))), 3_000);
        t.toggle(at(61_000));
        t.toggle(at(62_000));
        t.seek(Duration::from_secs(4), at(63_000));
        assert_eq!(ms(t.position(at(64_000))), 4_000);
        t.let_go(at(65_000));
        assert_eq!(ms(t.position(at(66_000))), 6_000, "on from there");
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
        let frame = |n| Duration::from_micros(Grid::new(60).time_of(n));
        assert_eq!(t.position(at(5_000)), frame(61));
        t.step(-1_000, 60, at(5_000));
        assert_eq!(t.position(at(5_000)), Duration::ZERO);
        t.step(1_000, 60, at(5_000));
        assert_eq!(t.position(at(5_000)), frame(119), "the last frame");
    }

    /// A click on the timeline, a cut and a snap put the playhead on a frame's own
    /// time, rounded to the microsecond. From there an arrow moves one frame, and lands
    /// on that frame's own time: a microsecond short would be the piece before a cut.
    #[test]
    fn a_step_from_any_frame_is_one_frame() {
        for fps in [24, 30, 50, 60, 120, 144] {
            let grid = Grid::new(fps);
            let frame = |n| Duration::from_micros(grid.time_of(n));
            let mut t = Transport::new(frame(40_000));
            for n in (1..600).chain(39_000..39_600) {
                for (by, to) in [(1, n + 1), (-1, n - 1)] {
                    t.seek(frame(n), at(0));
                    t.step(by, fps, at(0));
                    assert_eq!(t.position(at(0)), frame(to), "{by} from {n} at {fps} fps");
                }
            }
        }
    }

    #[test]
    fn speed_re_anchors_snaps_and_stays_audible() {
        let mut t = Transport::new(Duration::from_secs(60));
        t.play(at(0));
        assert!(t.audible());
        assert_eq!(SPEEDS[RECORDED], 1.0);
        t.set_speed(0.4, at(2_000));
        assert_eq!(t.speed, 0.5);
        assert!(t.audible(), "its pitch kept");
        assert_eq!(
            ms(t.position(at(4_000))),
            3_000,
            "2 s at 1x, then 2 s at 0.5x"
        );
        t.shift_speed(true, at(4_000));
        assert_eq!(t.speed, 0.75, "the next step up");
        for _ in 0..SPEEDS.len() {
            t.shift_speed(true, at(4_000));
        }
        assert_eq!(t.speed, 2.0, "stops at the fastest");
        for _ in 0..SPEEDS.len() {
            t.shift_speed(false, at(4_000));
        }
        assert_eq!(t.speed, 0.25, "and at the slowest");
    }
}
