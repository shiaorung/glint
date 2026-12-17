//! The one animation scheduler. It turns real frame times into
//! animation time and decides whether another frame is needed at all.
//!
//! Animation time can run slower than real time (the motion lab's 0.1x) or pause
//! for frame-by-frame scrubbing. Because every animation is evaluated from a
//! timestamp rather than stepped, the refresh rate never changes what is drawn.

use std::time::Duration;

use glint_core::clock::{Clock, Timestamp};

/// Converts real time into animation time and tracks pending work.
#[derive(Debug)]
pub struct Scheduler {
    last_real: Option<Timestamp>,
    now: Timestamp,
    speed: f64,
    paused: bool,
    busy_until: Timestamp,
}

/// One frame's view of time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame {
    /// Animation time to evaluate every animation at.
    pub now: Timestamp,
    /// Animation time since the previous frame.
    pub dt: Duration,
}

impl Default for Scheduler {
    fn default() -> Self {
        Self::new()
    }
}

impl Scheduler {
    /// A scheduler at animation time zero, running at normal speed.
    pub fn new() -> Self {
        Self {
            last_real: None,
            now: Timestamp::ZERO,
            speed: 1.0,
            paused: false,
            busy_until: Timestamp::ZERO,
        }
    }

    /// Advances animation time to match the clock and returns the frame time.
    pub fn frame(&mut self, clock: &dyn Clock) -> Frame {
        let real = clock.now();
        let real_dt = self
            .last_real
            .map_or(Duration::ZERO, |last| real.saturating_since(last));
        self.last_real = Some(real);
        let dt = if self.paused {
            Duration::ZERO
        } else {
            real_dt.mul_f64(self.speed)
        };
        self.now = self.now + dt;
        Frame { now: self.now, dt }
    }

    /// Current animation time, without advancing.
    pub fn now(&self) -> Timestamp {
        self.now
    }

    /// Plays animation time at `speed` times real time (0.1 for the lab's slow motion).
    pub fn set_speed(&mut self, speed: f64) {
        self.speed = speed.clamp(0.0, 4.0);
    }

    /// Current speed.
    pub fn speed(&self) -> f64 {
        self.speed
    }

    /// Freezes or resumes animation time.
    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
    }

    /// Whether animation time is frozen.
    pub fn is_paused(&self) -> bool {
        self.paused
    }

    /// Moves animation time by `delta` while paused (scrubbing). Never goes back past zero.
    pub fn step(&mut self, delta: Duration, forward: bool) {
        self.now = if forward {
            self.now + delta
        } else {
            Timestamp::from_nanos(
                self.now
                    .as_nanos()
                    .saturating_sub(u64::try_from(delta.as_nanos()).unwrap_or(u64::MAX)),
            )
        };
    }

    /// Restarts animation time at zero (motion lab replay).
    pub fn rewind(&mut self) {
        self.now = Timestamp::ZERO;
        self.busy_until = Timestamp::ZERO;
    }

    /// Keeps frames coming until `until` (animation time).
    pub fn keep_awake_until(&mut self, until: Timestamp) {
        self.busy_until = self.busy_until.max(until);
    }

    /// Whether a frame is needed: something is animating and time is moving. When
    /// this is false the caller stops drawing (zero idle cost).
    pub fn needs_frame(&self) -> bool {
        !self.paused && self.now < self.busy_until
    }
}

#[cfg(test)]
mod tests {
    use super::Scheduler;
    use glint_core::clock::{FakeClock, Timestamp};
    use std::time::Duration;

    #[test]
    fn follows_the_clock_scaled_by_speed() {
        let clock = FakeClock::new();
        let mut s = Scheduler::new();
        s.frame(&clock);
        clock.advance(Duration::from_millis(100));
        assert_eq!(s.frame(&clock).now, Timestamp::from_nanos(100_000_000));
        s.set_speed(0.1);
        clock.advance(Duration::from_millis(100));
        assert_eq!(s.frame(&clock).dt, Duration::from_millis(10));
    }

    #[test]
    fn pauses_steps_and_sleeps_when_idle() {
        let clock = FakeClock::new();
        let mut s = Scheduler::new();
        s.frame(&clock);
        s.keep_awake_until(Timestamp::from_nanos(50_000_000));
        assert!(s.needs_frame());
        s.set_paused(true);
        clock.advance(Duration::from_millis(100));
        assert_eq!(s.frame(&clock).dt, Duration::ZERO);
        assert!(!s.needs_frame(), "paused: no frames needed");
        s.step(Duration::from_millis(60), true);
        s.set_paused(false);
        assert!(!s.needs_frame(), "past the busy deadline: idle");
    }
}
