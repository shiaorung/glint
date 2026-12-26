//! Property tests for the design system's pure math: springs, tweens and
//! easing curves, whole-pixel edges and glyph
//! coverage in linear light. Seeds are fixed; time is a number.

use std::time::Duration;

use glint_core::clock::Timestamp;
use glint_core::tokens::{CubicBezier, SpringParams, Tokens};
use glint_ui::blend::cover;
use glint_ui::motion::{Rest, Spring, Tween};
use glint_ui::pixel::Grid;
use glint_ui::scene::Rect;
use proptest::prelude::*;
use proptest::test_runner::{Config as ProptestConfig, RngSeed};

fn config(cases: u32) -> ProptestConfig {
    ProptestConfig {
        cases,
        rng_seed: RngSeed::Fixed(0x6C69_6E74),
        failure_persistence: None,
        ..ProptestConfig::default()
    }
}

fn ms(t: u64) -> Timestamp {
    Timestamp::from_nanos(t * 1_000_000)
}

/// The token springs, and any others a designer could write in range.
fn params() -> impl Strategy<Value = SpringParams> {
    let t = Tokens::builtin();
    prop_oneof![
        Just(t.springs.snappy),
        Just(t.springs.smooth),
        Just(t.springs.firm),
        Just(t.springs.gentle),
        (10.0f64..2000.0, 1.0f64..120.0, 0.2f64..4.0).prop_map(|(stiffness, damping, mass)| {
            SpringParams {
                stiffness,
                damping,
                mass,
            }
        }),
    ]
}

fn curves() -> Vec<CubicBezier> {
    let e = Tokens::builtin().easing;
    vec![e.standard, e.exit, e.ease_out, e.linear]
}

proptest! {
    #![proptest_config(config(512))]

    /// a spring is finite everywhere, and a retarget or a
    /// tempo change at any moment keeps its value and velocity exactly where they
    /// were: interruptible without a jump.
    #[test]
    fn a_spring_is_finite_and_continuous_across_every_change(
        p in params(),
        q in params(),
        from in -2000.0f64..2000.0,
        to in -2000.0f64..2000.0,
        again in -2000.0f64..2000.0,
        at in 0u64..5000,
        probes in prop::collection::vec(0u64..10_000, 8),
    ) {
        let mut s = Spring::new(p, Rest::PIXELS, from);
        s.retarget(ms(0), to);
        let (v0, d0) = s.sample(ms(at));
        let mut r = s;
        r.retarget(ms(at), again);
        let (v1, d1) = r.sample(ms(at));
        prop_assert!((v0 - v1).abs() < 1e-9 && (d0 - d1).abs() < 1e-6, "{} {} / {} {}", v0, d0, v1, d1);
        let mut t = s;
        t.set_params(ms(at), q);
        let (v2, d2) = t.sample(ms(at));
        prop_assert!((v0 - v2).abs() < 1e-9 && (d0 - d2).abs() < 1e-6);
        for probe in probes {
            for spring in [s, r, t] {
                let (v, d) = spring.sample(ms(probe));
                prop_assert!(v.is_finite() && d.is_finite());
            }
        }
    }

    /// Every token spring settles a step of any size, exactly at its target by
    /// twenty times its 2 % settle time, and once at rest it never shows further
    /// from its target than twice its rest threshold: no visible step back.
    ///
    /// Counterexample to the stronger rule "once at rest it stays at rest":
    /// the gentle spring (stiffness 150, damping 13.7, mass 1; damping ratio
    /// 0.56, ringing at 10.2 rad/s) stepping 456 px comes to rest at 1.5 s by
    /// position and speed, then leaves rest again as it swings back, because a
    /// spring ringing about as slowly as the rest thresholds' ratio (0.1 / 0.01 =
    /// 10 rad/s) can pass under both at a zero crossing. What it shows then moves
    /// 0.0101 px off its target (the threshold is 0.01 px), so nothing is seen.
    #[test]
    fn a_token_spring_settles_and_never_steps_back_visibly(
        which in 0usize..3,
        unit in any::<bool>(),
        step in 0.001f64..1.0,
    ) {
        let s = Tokens::builtin().springs;
        let p = [s.snappy, s.smooth, s.gentle][which];
        let (rest, size) = if unit { (Rest::UNIT, step) } else { (Rest::PIXELS, step * 2000.0) };
        let mut spring = Spring::new(p, rest, 0.0);
        spring.retarget(ms(0), size);
        let end = (p.settle_secs() * 20_000.0) as u64;
        prop_assert!(spring.is_settled(ms(end)), "{:?} not settled by {} ms", p, end);
        let mut settled = false;
        for t in (0..=end).step_by(2) {
            let now = spring.is_settled(ms(t));
            settled |= now;
            let off = (spring.value(ms(t)) - size).abs();
            if now {
                prop_assert!(off == 0.0);
            } else if settled {
                prop_assert!(off <= 2.0 * rest.position, "{:?} {} off at {} ms after rest", p, off, t);
            }
        }
    }

    /// A tween is interruptible: a new `go` starts from exactly where it was, and
    /// it ends exactly on its target whatever its curve and length.
    #[test]
    fn a_tween_restarts_where_it_was_and_ends_on_its_target(
        curve in 0usize..4,
        from in -10.0f64..10.0,
        to in -10.0f64..10.0,
        again in -10.0f64..10.0,
        length in 0u64..2000,
        at in 0u64..3000,
    ) {
        let c = curves()[curve];
        let mut tween = Tween::rest(from, c);
        tween.go(ms(0), to, Duration::from_millis(length), c);
        let before = tween.value(ms(at));
        prop_assert!(before.is_finite());
        let mut next = tween;
        next.go(ms(at), again, Duration::from_millis(length), c);
        // One of no length is there at once.
        let begins = if length == 0 { again } else { before };
        prop_assert!((next.value(ms(at)) - begins).abs() < 1e-12);
        prop_assert!(tween.value(ms(length)) == to);
        prop_assert!(next.value(ms(at + length)) == again);
    }

    /// 462ee3d: hard edges land on whole pixels. At any scale and origin a
    /// snapped side a pixel or longer has whole-pixel edges, each within half a
    /// device pixel of where it was; snapping again changes nothing; a hairline
    /// thinner than a pixel keeps its place and length.
    #[test]
    fn hard_edges_land_on_whole_pixels_at_any_scale(
        scale in 0.25f64..4.0,
        origin in (-50.0f64..50.0, -50.0f64..50.0),
        r in (-500.0f64..2000.0, -500.0f64..2000.0, 0.0f64..800.0, 0.0f64..800.0),
    ) {
        let g = Grid::new(origin, (scale, scale));
        let rect = Rect { x: r.0, y: r.1, w: r.2, h: r.3 };
        let s = g.snap(rect);
        let device = |at: f64, o: f64| o + at * scale;
        for (a, b, len, o) in [(s.x, rect.x, rect.w, origin.0), (s.y, rect.y, rect.h, origin.1)] {
            if len * scale >= 1.0 {
                let e = device(a, o);
                prop_assert!((e - e.round()).abs() < 1e-6, "edge at {}", e);
                prop_assert!((e - device(b, o)).abs() <= 0.5 + 1e-6);
            } else {
                prop_assert!(a == b);
            }
        }
        for (a, b, len, at, o) in [(s.w, rect.w, rect.w, s.x, origin.0), (s.h, rect.h, rect.h, s.y, origin.1)] {
            if len * scale >= 1.0 {
                let far = device(at + a, o);
                prop_assert!((far - far.round()).abs() < 1e-6, "far edge at {}", far);
            } else {
                prop_assert!(a == b);
            }
        }
        let twice = g.snap(s);
        prop_assert!((twice.x - s.x).abs() < 1e-9 && (twice.w - s.w).abs() < 1e-9);
        prop_assert!((twice.y - s.y).abs() < 1e-9 && (twice.h - s.h).abs() < 1e-9);
    }

    /// 53c352f: text in the window reads as in its snapshots. The coverage
    /// blended in linear light gives the sRGB blend of the original coverage, stays
    /// in 0..=1, keeps 0 and 1, and never runs backwards.
    #[test]
    fn glyph_coverage_in_linear_light_matches_srgb(
        a in 0.0f64..=1.0,
        b in 0.0f64..=1.0,
        ink in 0.0f64..=1.0,
        ground in 0.0f64..=1.0,
    ) {
        let (lo, hi) = (a.min(b), a.max(b));
        let c = cover(lo, ink, ground);
        prop_assert!((0.0..=1.0).contains(&c));
        prop_assert!(cover(hi, ink, ground) + 1e-9 >= c, "runs backwards");
        prop_assert!(cover(0.0, ink, ground).abs() < 1e-9);
        let encode = glint_core::srgb::encode;
        let (t, g) = (encode(ink), encode(ground));
        if (t - g).abs() >= 1e-3 {
            prop_assert!((cover(1.0, ink, ground) - 1.0).abs() < 1e-9);
            let shown = encode(ground + c * (ink - ground));
            prop_assert!((shown - (g + lo * (t - g))).abs() < 1e-6, "{} vs {}", shown, g + lo * (t - g));
        }
    }
}

/// Every token easing starts at 0, ends at 1 and never runs backwards. Exhaustive
/// over every curve and 10,001 evenly spaced points.
#[test]
fn every_token_curve_runs_forward_from_0_to_1() {
    for c in curves() {
        assert!(
            c.ease(0.0).abs() < 1e-9 && (c.ease(1.0) - 1.0).abs() < 1e-9,
            "{c:?}"
        );
        let mut last = 0.0;
        for i in 0..=10_000 {
            let y = c.ease(f64::from(i) / 10_000.0);
            assert!(y + 1e-9 >= last, "{c:?} at {i}");
            last = y;
        }
    }
}
