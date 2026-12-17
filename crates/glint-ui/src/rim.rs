//! The Island's rim: two lights, warm and
//! cool, opposite each other along a lens's edge and turning on the ambient clock;
//! and a comet that runs once round it on each navigation (the glint pass along the
//! Island's edge).
//!
//! Places along the edge are measured by length, clockwise from the top center, so
//! the lights and the comet keep an even pace round a capsule as round a circle.
//! The CPU raster draws with these functions; the GPU shader (`glass.wgsl`, kind 9)
//! mirrors them.

use std::f64::consts::{FRAC_PI_2, TAU};
use std::time::Duration;

use glint_core::clock::Timestamp;
use glint_core::tokens::Tokens;

use crate::motion::tween::bell;

/// A lens's outline: half its size and its corner radius.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Outline {
    /// Half the width and half the height, px.
    pub half: (f64, f64),
    /// Corner radius, px, at most half the shorter side.
    pub radius: f64,
}

impl Outline {
    /// The outline of a `w` by `h` lens with corners of `radius`.
    pub fn new(w: f64, h: f64, radius: f64) -> Self {
        let half = (w.max(0.0) / 2.0, h.max(0.0) / 2.0);
        Self {
            half,
            radius: radius.clamp(0.0, half.0.min(half.1)),
        }
    }

    /// A quarter of the way round: from the top center to the right middle, px.
    fn quarter(&self) -> f64 {
        let (hx, hy) = self.half;
        let r = self.radius;
        (hx - r) + FRAC_PI_2 * r + (hy - r)
    }

    /// The whole way round, px.
    pub fn length(&self) -> f64 {
        4.0 * self.quarter()
    }

    /// The point `turn` of the way round (0 at the top center, clockwise; y down),
    /// from the center.
    pub fn point(&self, turn: f64) -> (f64, f64) {
        let q = self.quarter();
        if q <= 0.0 {
            return (0.0, 0.0);
        }
        let s = turn.rem_euclid(1.0) * 4.0 * q;
        let (x, y) = self.in_quarter(match s {
            s if s <= q => s,
            s if s <= 2.0 * q => 2.0 * q - s,
            s if s <= 3.0 * q => s - 2.0 * q,
            s => 4.0 * q - s,
        });
        match s {
            s if s <= q => (x, y),
            s if s <= 2.0 * q => (x, -y),
            s if s <= 3.0 * q => (-x, -y),
            _ => (-x, y),
        }
    }

    /// The point `s` px along the top-right quarter from the top center.
    fn in_quarter(&self, s: f64) -> (f64, f64) {
        let (hx, hy) = self.half;
        let r = self.radius;
        let (cx, cy) = (hx - r, hy - r);
        let arc = FRAC_PI_2 * r;
        if s <= cx {
            (s, -hy)
        } else if s <= cx + arc && r > 0.0 {
            let a = (s - cx) / r;
            (cx + r * a.sin(), -(cy + r * a.cos()))
        } else {
            (hx, -(cy - (s - cx - arc)).max(0.0))
        }
    }

    /// How far round the point `p` (from the center) lies: the inverse of
    /// [`Outline::point`] on the outline, and the nearest place on it near it.
    pub fn turn_of(&self, p: (f64, f64)) -> f64 {
        let q = self.quarter();
        if q <= 0.0 {
            return 0.0;
        }
        let (hx, hy) = self.half;
        let r = self.radius;
        let (cx, cy) = (hx - r, hy - r);
        let arc = FRAC_PI_2 * r;
        let (ax, up) = (p.0.abs(), p.1.abs());
        let (dx, dy) = (ax - cx, up - cy);
        let side = cx + arc + (cy - up);
        let s = if dx > 0.0 && dy >= 0.0 {
            cx + r * dx.atan2(dy)
        } else if dx > 0.0 {
            side
        } else if dy >= 0.0 || hy - up <= hx - ax {
            ax
        } else {
            side
        };
        let s = match (p.0 >= 0.0, p.1 <= 0.0) {
            (true, true) => s,
            (true, false) => 2.0 * q - s,
            (false, false) => 2.0 * q + s,
            (false, true) => 4.0 * q - s,
        };
        (s / (4.0 * q)).rem_euclid(1.0)
    }
}

/// The two lights at `at` (turns round) when the warm one is centered on `turn`: each
/// weight 0 to 1, the cool one brightest opposite the warm.
pub fn lights(at: f64, turn: f64) -> (f64, f64) {
    let a = 0.5 + 0.5 * (TAU * (at - turn)).cos();
    (a * a, (1.0 - a) * (1.0 - a))
}

/// The comet's light at `at` when its head is at `head`: brightest at the head,
/// fading along `tail` behind it (it runs clockwise), and gone a sliver ahead, a
/// thirty-second of its tail, so its front is soft at any size.
pub fn comet(at: f64, head: f64, tail: f64) -> f64 {
    if tail <= 0.0 {
        return 0.0;
    }
    let behind = (head - at).rem_euclid(1.0);
    let ahead = (at - head).rem_euclid(1.0);
    let lead = tail / 32.0;
    if ahead < lead {
        1.0 - ahead / lead
    } else if behind < tail {
        let k = 1.0 - behind / tail;
        k * k
    } else {
        0.0
    }
}

/// The comet at one instant.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub struct CometSample {
    /// Its head, turns round from the top center.
    pub head: f64,
    /// Its light, 0 to the `island.comet` token.
    pub intensity: f64,
    /// With reduced motion, the rim's own light rises instead: added to it, 0 to 1.
    pub swell: f64,
}

/// The Island's comet slot: one run at a time; a new navigation replaces the one
/// running, as the newest change is the one worth pointing at.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Comet {
    run: Option<Run>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Run {
    start: Timestamp,
    from: f64,
    reduced: bool,
}

impl Comet {
    /// Sends a comet once round from `from` (turns) at `now`.
    pub fn trigger(&mut self, now: Timestamp, from: f64, reduced: bool) {
        self.run = Some(Run {
            start: now,
            from,
            reduced,
        });
    }

    /// How long a run lasts: once round in the common tier, or the glint pass's
    /// reduced fade.
    pub fn duration(tokens: &Tokens, reduced: bool) -> Duration {
        let beats = if reduced {
            tokens.motion.glint_pass.reduced_beats
        } else {
            tokens.island.comet_beats
        };
        tokens.beats(beats)
    }

    /// Whether it is still running at `now`.
    pub fn is_active(&self, tokens: &Tokens, now: Timestamp) -> bool {
        self.sample(tokens, now).is_some()
    }

    /// Where it is and how bright at `now`, or `None` when none runs.
    pub fn sample(&self, tokens: &Tokens, now: Timestamp) -> Option<CometSample> {
        let run = self.run?;
        let duration = Self::duration(tokens, run.reduced);
        let elapsed = now.saturating_since(run.start);
        if now < run.start || elapsed >= duration || duration.is_zero() {
            return None;
        }
        let p = elapsed.as_secs_f64() / duration.as_secs_f64();
        if run.reduced {
            // No travel: the rim's light rises and settles in place.
            return Some(CometSample {
                head: run.from,
                intensity: 0.0,
                swell: bell(p),
            });
        }
        // Once round on the glint pass's easing; light follows travel.
        let eased = tokens.ease(tokens.motion.glint_pass.easing).ease(p);
        Some(CometSample {
            head: (run.from + eased).rem_euclid(1.0),
            intensity: tokens.island.comet * bell(eased),
            swell: 0.0,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{Comet, Outline, comet, lights};
    use glint_core::clock::Timestamp;
    use glint_core::tokens::Tokens;

    #[test]
    fn the_way_round_starts_at_the_top_center_and_goes_clockwise() {
        let o = Outline::new(400.0, 40.0, 20.0);
        let (x, y) = o.point(0.0);
        assert!(x.abs() < 1e-9 && (y + 20.0).abs() < 1e-9);
        // A quarter round is the right end's middle; a half, the bottom center.
        let (x, y) = o.point(0.25);
        assert!((x - 200.0).abs() < 1e-9 && y.abs() < 1e-9, "{x} {y}");
        let (x, y) = o.point(0.5);
        assert!(x.abs() < 1e-9 && (y - 20.0).abs() < 1e-9);
        let (x, _) = o.point(0.75);
        assert!((x + 200.0).abs() < 1e-9);
        // Even pace: a tenth of the way is a tenth of the length along the top.
        let along = o.point(0.1).0;
        assert!((along - 0.1 * o.length()).abs() < 1e-9);
    }

    #[test]
    fn a_point_on_the_outline_is_found_where_it_lies() {
        for (w, h, r) in [
            (400.0, 40.0, 20.0),
            (300.0, 200.0, 26.0),
            (120.0, 80.0, 0.0),
        ] {
            let o = Outline::new(w, h, r);
            for i in 0..100 {
                let turn = f64::from(i) / 100.0;
                let back = o.turn_of(o.point(turn));
                let d = (back - turn).abs().min(1.0 - (back - turn).abs());
                assert!(d < 1e-9, "{w}x{h} r{r}: {turn} came back {back}");
            }
        }
    }

    #[test]
    fn the_lights_are_opposite_and_the_comet_trails_behind_its_head() {
        let (warm, cool) = lights(0.3, 0.3);
        assert!((warm - 1.0).abs() < 1e-9 && cool.abs() < 1e-9);
        let (warm, cool) = lights(0.8, 0.3);
        assert!(warm.abs() < 1e-9 && (cool - 1.0).abs() < 1e-9);
        assert!((comet(0.5, 0.5, 0.2) - 1.0).abs() < 1e-9);
        assert!(comet(0.45, 0.5, 0.2) > comet(0.35, 0.5, 0.2));
        assert!(comet(0.35, 0.5, 0.2) > 0.0);
        assert_eq!(comet(0.55, 0.5, 0.2), 0.0, "nothing ahead");
        assert_eq!(comet(0.25, 0.5, 0.2), 0.0, "nothing past the tail");
    }

    #[test]
    fn a_comet_runs_once_round_in_its_beats_and_with_reduced_motion_stays() {
        let tokens = Tokens::builtin();
        let mut c = Comet::default();
        c.trigger(Timestamp::ZERO, 0.0, false);
        let beat = tokens.beats(tokens.island.comet_beats);
        let early = c
            .sample(&tokens, Timestamp::ZERO + beat / 10)
            .expect("running");
        let mid = c
            .sample(&tokens, Timestamp::ZERO + beat / 2)
            .expect("running");
        // On the glint pass's easing: most of the way early, lit while it travels.
        assert!(early.head > 0.0 && mid.head > early.head && early.intensity > 0.0);
        assert!(c.sample(&tokens, Timestamp::ZERO + beat).is_none(), "once");
        c.trigger(Timestamp::ZERO, 0.25, true);
        let s = c
            .sample(&tokens, Timestamp::ZERO + beat / 8)
            .expect("fading");
        assert!(s.head == 0.25 && s.intensity == 0.0 && s.swell > 0.0);
    }
}
