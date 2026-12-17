//! Springs evaluated in closed form.
//!
//! A spring is a damped harmonic oscillator released from a known position and
//! velocity at a known time. Its value at any later time is computed exactly, never
//! integrated frame by frame. That gives two guarantees:
//! - the same timestamp gives the same value at 60, 144 or 360 Hz;
//! - a retarget keeps position and velocity exactly continuous.

use glint_core::clock::Timestamp;
use glint_core::tokens::SpringParams;

/// Below this displacement (in the animated unit) and speed (unit per second) a
/// spring counts as settled and reports its target exactly.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rest {
    /// Displacement threshold.
    pub position: f64,
    /// Speed threshold.
    pub velocity: f64,
}

impl Rest {
    /// For pixel values: a hundredth of a pixel.
    pub const PIXELS: Rest = Rest {
        position: 0.01,
        velocity: 0.1,
    };
    /// For values in 0..=1 such as opacity, scale or progress.
    pub const UNIT: Rest = Rest {
        position: 1e-4,
        velocity: 1e-3,
    };
}

/// One animated value driven by a spring.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spring {
    params: SpringParams,
    rest: Rest,
    origin: Timestamp,
    from: f64,
    velocity: f64,
    target: f64,
}

impl Spring {
    /// A spring resting at `value`.
    pub fn new(params: SpringParams, rest: Rest, value: f64) -> Self {
        Self {
            params,
            rest,
            origin: Timestamp::ZERO,
            from: value,
            velocity: 0.0,
            target: value,
        }
    }

    /// The value it is heading to.
    pub fn target(&self) -> f64 {
        self.target
    }

    /// Heads to `target` from wherever it is at `now`, keeping its velocity.
    pub fn retarget(&mut self, now: Timestamp, target: f64) {
        let (value, velocity) = self.sample(now);
        self.origin = now;
        self.from = value;
        self.velocity = velocity;
        self.target = target;
    }

    /// Adds `impulse` (unit per second) to the velocity at `now`. Used for settle kicks.
    pub fn kick(&mut self, now: Timestamp, impulse: f64) {
        let (value, velocity) = self.sample(now);
        self.origin = now;
        self.from = value;
        self.velocity = velocity + impulse;
    }

    /// Jumps to `value` at rest. For keyboard paths and reduced motion.
    pub fn snap(&mut self, now: Timestamp, value: f64) {
        self.origin = now;
        self.from = value;
        self.velocity = 0.0;
        self.target = value;
    }

    /// Changes the spring at `now` without a jump, for example after a tempo change.
    pub fn set_params(&mut self, now: Timestamp, params: SpringParams) {
        let (value, velocity) = self.sample(now);
        self.origin = now;
        self.from = value;
        self.velocity = velocity;
        self.params = params;
    }

    /// The value at `now`.
    pub fn value(&self, now: Timestamp) -> f64 {
        self.sample(now).0
    }

    /// The velocity at `now`, unit per second.
    pub fn velocity(&self, now: Timestamp) -> f64 {
        self.sample(now).1
    }

    /// Whether it has come to rest at its target by `now`.
    pub fn is_settled(&self, now: Timestamp) -> bool {
        let (value, velocity) = self.raw(now);
        (value - self.target).abs() <= self.rest.position && velocity.abs() <= self.rest.velocity
    }

    /// Value and velocity at `now`; exactly the target once settled.
    pub fn sample(&self, now: Timestamp) -> (f64, f64) {
        if self.is_settled(now) {
            (self.target, 0.0)
        } else {
            self.raw(now)
        }
    }

    fn raw(&self, now: Timestamp) -> (f64, f64) {
        let t = now.saturating_since(self.origin).as_secs_f64();
        let (d, v) = solve(self.params, self.from - self.target, self.velocity, t);
        (self.target + d, v)
    }
}

/// Displacement and velocity at time `t` of a spring released at displacement `d0`
/// with velocity `v0`.
pub fn solve(params: SpringParams, d0: f64, v0: f64, t: f64) -> (f64, f64) {
    const CRITICAL_BAND: f64 = 1e-6;
    if !params.is_valid() {
        return (0.0, 0.0);
    }
    let w0 = params.omega();
    let zeta = params.damping_ratio();

    if (zeta - 1.0).abs() < CRITICAL_BAND {
        let a = d0;
        let b = v0 + w0 * d0;
        let e = (-w0 * t).exp();
        ((a + b * t) * e, (b - w0 * (a + b * t)) * e)
    } else if zeta < 1.0 {
        let wd = w0 * (1.0 - zeta * zeta).sqrt();
        let a = d0;
        let b = (v0 + zeta * w0 * d0) / wd;
        let e = (-zeta * w0 * t).exp();
        let (s, c) = (wd * t).sin_cos();
        let d = e * (a * c + b * s);
        let v = e * ((-zeta * w0 * a + wd * b) * c + (-zeta * w0 * b - wd * a) * s);
        (d, v)
    } else {
        let root = (zeta * zeta - 1.0).sqrt();
        let r1 = -w0 * (zeta - root);
        let r2 = -w0 * (zeta + root);
        let c2 = (v0 - r1 * d0) / (r2 - r1);
        let c1 = d0 - c2;
        let (e1, e2) = ((r1 * t).exp(), (r2 * t).exp());
        (c1 * e1 + c2 * e2, c1 * r1 * e1 + c2 * r2 * e2)
    }
}

#[cfg(test)]
mod tests {
    use super::{Rest, Spring, solve};
    use glint_core::clock::Timestamp;
    use glint_core::tokens::{SpringName, SpringParams, Tokens};
    use std::time::Duration;

    fn at(ms: f64) -> Timestamp {
        Timestamp::from_nanos((ms * 1e6).round() as u64)
    }

    #[test]
    fn same_timestamps_same_values_at_any_refresh_rate() {
        let params = Tokens::builtin().spring(SpringName::Smooth);
        let mut spring = Spring::new(params, Rest::PIXELS, 0.0);
        spring.retarget(Timestamp::ZERO, 100.0);
        // Frames at 60 Hz and at 360 Hz share every 60 Hz timestamp.
        for frame in 0..30u32 {
            let t60 = Timestamp::from_nanos(u64::from(frame) * 1_000_000_000 / 60);
            let t360 = Timestamp::from_nanos(u64::from(frame * 6) * 1_000_000_000 / 360);
            assert_eq!(spring.value(t60), spring.value(t360));
        }
    }

    #[test]
    fn retarget_keeps_position_and_velocity() {
        let params = Tokens::builtin().spring(SpringName::Smooth);
        let mut spring = Spring::new(params, Rest::PIXELS, 0.0);
        spring.retarget(Timestamp::ZERO, 100.0);
        let now = at(80.0);
        let (x, v) = spring.sample(now);
        spring.retarget(now, -50.0);
        let (x2, v2) = spring.sample(now);
        assert!((x - x2).abs() < 1e-9 && (v - v2).abs() < 1e-9);
        assert!(v2 > 0.0, "still moving right just after the retarget");
    }

    #[test]
    fn settles_exactly_on_target_within_its_tier() {
        let tokens = Tokens::builtin();
        for (name, tier_max) in [
            (SpringName::Snappy, tokens.tiers.constant.max_beats),
            (SpringName::Smooth, tokens.tiers.common.max_beats),
            (SpringName::Firm, tokens.tiers.common.max_beats),
            (SpringName::Gentle, tokens.tiers.rare.max_beats),
        ] {
            let mut spring = Spring::new(tokens.spring(name), Rest::UNIT, 0.0);
            spring.retarget(Timestamp::ZERO, 1.0);
            // 2% band reached within the tier; exact target shortly after.
            let limit = Timestamp::ZERO + tokens.beats(tier_max);
            assert!((spring.value(limit) - 1.0).abs() <= 0.02, "{name:?}");
            assert_eq!(spring.value(Timestamp::ZERO + Duration::from_secs(3)), 1.0);
        }
    }

    #[test]
    fn overshoot_matches_the_token_math() {
        let params = Tokens::builtin().spring(SpringName::Gentle);
        let mut spring = Spring::new(params, Rest::UNIT, 0.0);
        spring.retarget(Timestamp::ZERO, 1.0);
        let peak = (0..2000)
            .map(|ms| spring.value(at(f64::from(ms))))
            .fold(f64::MIN, f64::max);
        assert!((peak - 1.0 - params.overshoot()).abs() < 1e-3, "{peak}");
    }

    #[test]
    fn critical_and_overdamped_branches_are_continuous() {
        for damping in [
            2.0 * 20.0 * 0.999_999_9,
            2.0 * 20.0,
            2.0 * 20.0 * 1.000_000_1,
            100.0,
        ] {
            let p = SpringParams {
                stiffness: 400.0,
                damping,
                mass: 1.0,
            };
            let (d, v) = solve(p, 1.0, 0.0, 0.0);
            assert!((d - 1.0).abs() < 1e-9 && v.abs() < 1e-9);
            let (d, _) = solve(p, 1.0, 0.0, 0.1);
            assert!(d > 0.0 && d < 1.0, "{damping}: {d}");
        }
    }
}
