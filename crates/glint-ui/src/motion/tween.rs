//! Timed keyframe tweens for values that do not travel: opacity, blur, highlight
//! progress. Spatial movement uses springs.

use std::time::Duration;

use glint_core::clock::Timestamp;
use glint_core::tokens::CubicBezier;

/// A value moving from `from` to `to` over `duration` with an easing curve.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tween {
    from: f64,
    to: f64,
    start: Timestamp,
    duration: Duration,
    curve: CubicBezier,
}

impl Tween {
    /// A tween at rest on `value`.
    pub fn rest(value: f64, curve: CubicBezier) -> Self {
        Self {
            from: value,
            to: value,
            start: Timestamp::ZERO,
            duration: Duration::ZERO,
            curve,
        }
    }

    /// Starts toward `to` at `now`, from wherever it is at `now`.
    pub fn go(&mut self, now: Timestamp, to: f64, duration: Duration, curve: CubicBezier) {
        self.from = self.value(now);
        self.to = to;
        self.start = now;
        self.duration = duration;
        self.curve = curve;
    }

    /// Linear progress 0..=1 at `now`.
    pub fn progress(&self, now: Timestamp) -> f64 {
        if self.duration.is_zero() {
            return 1.0;
        }
        (now.saturating_since(self.start).as_secs_f64() / self.duration.as_secs_f64()).min(1.0)
    }

    /// The value at `now`; exactly `to` once finished.
    pub fn value(&self, now: Timestamp) -> f64 {
        let p = self.progress(now);
        if p >= 1.0 {
            self.to
        } else {
            self.from + (self.to - self.from) * self.curve.ease(p)
        }
    }

    /// Whether it has finished by `now`.
    pub fn is_done(&self, now: Timestamp) -> bool {
        self.progress(now) >= 1.0
    }

    /// When it set off and for how long it moves; `None` where it goes nowhere.
    pub fn run(&self) -> Option<(Timestamp, Duration)> {
        (self.from.to_bits() != self.to.to_bits()).then_some((self.start, self.duration))
    }

    /// Where it ends.
    pub fn target(&self) -> f64 {
        self.to
    }
}

/// A smooth hump: 0 at both ends, 1 in the middle of 0..=1.
pub fn bell(p: f64) -> f64 {
    let p = p.clamp(0.0, 1.0);
    (std::f64::consts::PI * p).sin().powi(2)
}

#[cfg(test)]
mod tests {
    use super::{Tween, bell};
    use glint_core::clock::Timestamp;
    use glint_core::tokens::{EasingName, Tokens};
    use std::time::Duration;

    #[test]
    fn ends_exactly_and_retargets_from_current_value() {
        let curve = Tokens::builtin().ease(EasingName::Standard);
        let mut tween = Tween::rest(0.0, curve);
        tween.go(Timestamp::ZERO, 1.0, Duration::from_millis(200), curve);
        let mid = Timestamp::from_nanos(100_000_000);
        let value = tween.value(mid);
        assert!(value > 0.5 && value < 1.0);
        tween.go(mid, 0.0, Duration::from_millis(100), curve);
        assert_eq!(tween.value(mid), value);
        assert_eq!(tween.value(Timestamp::from_nanos(200_000_000)), 0.0);
    }

    #[test]
    fn bell_is_zero_at_the_edges() {
        assert_eq!(bell(0.0), 0.0);
        assert!(bell(1.0) < 1e-12);
        assert!((bell(0.5) - 1.0).abs() < 1e-12);
    }
}
