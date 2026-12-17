//! The mixer's level meters and faders. Pure: time and the
//! levels the service measured come in; what a meter shows leaves as bars.
//!
//! A strip has one decibel axis, from `look.meter_floor_db` (silence, at the far
//! left) to `look.meter_top_db`: the meter fills along it and the fader's knob rides
//! on it, so the knob sits under the level it lets through, as in OBS. 0 dB, the
//! source as recorded, is marked; a level past it clips and shows red.
//!
//! A level shows at once and falls `motion.meter.fall_db_per_beat` a beat, so a
//! short sound can still be read; the loudest moment is marked for
//! `motion.meter.hold_beats`, then falls the same way. A meter is an indicator, like
//! a progress bar, so it falls in a straight line (in dB), and reduced motion keeps
//! it: it is data, not decoration.

use std::time::Duration;

use glint_core::clock::Timestamp;
use glint_core::mixer::{self, GAIN_MAX, Level};
use glint_core::tokens::Tokens;

use crate::scene::{Ink, Rect};

/// A value in dB and when it was set.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Mark {
    db: f64,
    at: Timestamp,
}

impl Mark {
    const SILENT: Mark = Mark {
        db: f64::NEG_INFINITY,
        at: Timestamp::ZERO,
    };

    /// Its value at `now`, having fallen for whatever is past `hold`.
    fn at(self, now: Timestamp, hold: Duration, tokens: &Tokens) -> f64 {
        let past = now.saturating_since(self.at).saturating_sub(hold);
        let beats = past.as_secs_f64() / tokens.rhythm.seconds_per_beat();
        self.db - tokens.motion.meter.fall_db_per_beat * beats
    }
}

/// One side of a meter at a moment, dB (`-inf` for silence).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Side {
    /// Loudness (RMS).
    pub rms: f64,
    /// The loudest sample.
    pub peak: f64,
    /// The loudest moment lately, held.
    pub hold: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Kept {
    rms: Mark,
    peak: Mark,
    hold: Mark,
}

/// A strip's meter: what each side last measured, and when.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Needles {
    sides: [Kept; 2],
}

impl Default for Needles {
    fn default() -> Self {
        let silent = Kept {
            rms: Mark::SILENT,
            peak: Mark::SILENT,
            hold: Mark::SILENT,
        };
        Self { sides: [silent; 2] }
    }
}

impl Needles {
    /// Takes in what the service measured since it was last asked. A level above
    /// what the meter shows now shows at once; a lower one is left to the fall.
    pub fn take(&mut self, level: Level, now: Timestamp, tokens: &Tokens) {
        let hold = tokens.beats(tokens.motion.meter.hold_beats);
        for (side, kept) in self.sides.iter_mut().enumerate() {
            let rms = f64::from(mixer::db(level.rms[side]));
            let peak = f64::from(mixer::db(level.peak[side]));
            let rise = |mark: &mut Mark, value: f64, hold: Duration| {
                if value > f64::NEG_INFINITY && value >= mark.at(now, hold, tokens) {
                    *mark = Mark { db: value, at: now };
                }
            };
            rise(&mut kept.rms, rms, Duration::ZERO);
            rise(&mut kept.peak, peak, Duration::ZERO);
            rise(&mut kept.hold, peak, hold);
        }
    }

    /// What each side shows at `now`, left then right.
    pub fn sample(&self, now: Timestamp, tokens: &Tokens) -> [Side; 2] {
        let hold = tokens.beats(tokens.motion.meter.hold_beats);
        self.sides.map(|k| Side {
            rms: k.rms.at(now, Duration::ZERO, tokens),
            peak: k.peak.at(now, Duration::ZERO, tokens),
            hold: k.hold.at(now, hold, tokens),
        })
    }

    /// Whether anything still shows at `now`, so frames are still drawn.
    pub fn moving(&self, now: Timestamp, tokens: &Tokens) -> bool {
        let floor = tokens.look.meter_floor_db;
        self.sample(now, tokens)
            .iter()
            .any(|s| s.rms > floor || s.peak > floor || s.hold > floor)
    }
}

/// Where `db` sits along a strip's axis, 0 to 1; silence and below the floor at 0.
pub fn fraction(db: f64, tokens: &Tokens) -> f64 {
    let (floor, top) = (tokens.look.meter_floor_db, tokens.look.meter_top_db);
    if db.is_nan() {
        return 0.0;
    }
    ((db - floor) / (top - floor)).clamp(0.0, 1.0)
}

/// Where a fader with `gain` (linear) sits along the axis, 0 to 1.
pub fn fader_fraction(gain: f32, tokens: &Tokens) -> f64 {
    fraction(f64::from(mixer::db(gain)), tokens)
}

/// The gain (linear) of a fader at `at` along the axis: off at the far left, else
/// its decibels to a tenth, landing on 0 dB within `look.unity_snap_db`.
pub fn fader_gain(at: f64, tokens: &Tokens) -> f32 {
    let (floor, top) = (tokens.look.meter_floor_db, tokens.look.meter_top_db);
    if !at.is_finite() || at <= 0.0 {
        return 0.0;
    }
    let db = floor + at.min(1.0) * (top - floor);
    let db = (db * 10.0).round() / 10.0;
    if db.abs() <= tokens.look.unity_snap_db {
        return 1.0;
    }
    mixer::linear(db as f32).clamp(0.0, GAIN_MAX)
}

/// One flat shape of a meter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bar {
    /// Stable name.
    pub id: &'static str,
    /// Where.
    pub rect: Rect,
    /// Its corner, px.
    pub radius: f64,
    /// Color.
    pub ink: Ink,
    /// Strength, 0 to 1.
    pub opacity: f64,
}

/// A meter's shapes in `r` (the strip's axis, as tall as its two sides): each side's
/// track, its peaks, its loudness and its held peak, with what is past 0 dB in red,
/// and the 0 dB mark across both. `strength` dims the lot (a muted strip).
pub fn bars(r: Rect, sides: [Side; 2], strength: f64, tokens: &Tokens) -> Vec<Bar> {
    let (t, look) = (&tokens.layout, &tokens.look);
    let x = |db: f64| r.x + r.w * fraction(db, tokens);
    let zero = x(0.0);
    let radius = t.meter / 2.0;
    let mut out = Vec::new();
    let mut bar = |id, rect: Rect, ink, opacity: f64| {
        if rect.w > 0.0 {
            out.push(Bar {
                id,
                rect,
                radius,
                ink,
                opacity: opacity * strength,
            });
        }
    };
    for (i, side) in sides.iter().enumerate() {
        let y = r.y + i as f64 * (t.meter + t.hairline);
        let span = |from: f64, to: f64| Rect::new(from, y, (to - from).max(0.0), t.meter);
        bar("meter track", span(r.x, r.x + r.w), Ink::Fill, look.hover);
        for (id, over, db, opacity) in [
            ("meter peak", "meter peak over", side.peak, look.meter_peak),
            ("meter rms", "meter rms over", side.rms, 1.0),
        ] {
            let end = x(db);
            bar(id, span(r.x, end.min(zero)), Ink::Accent, opacity);
            bar(over, span(zero, end), Ink::Close, opacity);
        }
        if side.hold > look.meter_floor_db {
            let at = x(side.hold);
            // The sound's own ink, as its bars: the primary ink is left to the fader,
            // the hand's setting, so the two never read as one.
            let ink = if side.hold > 0.0 {
                Ink::Close
            } else {
                Ink::Accent
            };
            let w = t.focus;
            bar(
                "meter hold",
                Rect::new((at - w).max(r.x), y, w, t.meter),
                ink,
                1.0,
            );
        }
    }
    let h = 2.0 * t.meter + t.hairline;
    out.push(Bar {
        id: "meter zero",
        rect: Rect::new(zero, r.y, t.hairline, h),
        radius: 0.0,
        ink: Ink::Line,
        opacity: strength,
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn level(peak: f32, rms: f32) -> Level {
        Level {
            peak: [peak; 2],
            rms: [rms; 2],
        }
    }

    fn at(ms: u64) -> Timestamp {
        Timestamp::ZERO + Duration::from_millis(ms)
    }

    #[test]
    fn a_level_shows_at_once_then_falls_at_the_token_rate() {
        let tokens = Tokens::builtin();
        let mut n = Needles::default();
        n.take(level(0.5, 0.25), at(1000), &tokens);
        let now = n.sample(at(1000), &tokens)[0];
        assert!((now.peak - (-6.0206)).abs() < 1e-3, "{now:?}");
        assert!((now.rms - (-12.0412)).abs() < 1e-3);
        // A beat later each has fallen by the rate; the hold has not.
        let beat = tokens.beats(1.0).as_millis() as u64;
        let later = n.sample(at(1000 + beat), &tokens)[0];
        let fall = tokens.motion.meter.fall_db_per_beat;
        assert!((later.peak - (now.peak - fall)).abs() < 1e-6);
        assert!((later.hold - now.peak).abs() < 1e-6);
        // A quieter level meanwhile changes nothing; a louder one shows.
        n.take(level(0.1, 0.05), at(1000 + beat), &tokens);
        assert_eq!(n.sample(at(1000 + beat), &tokens)[0], later);
        n.take(level(1.0, 0.5), at(1000 + beat), &tokens);
        assert!(n.sample(at(1000 + beat), &tokens)[0].peak.abs() < 1e-6);
    }

    #[test]
    fn the_hold_waits_then_falls_and_silence_stops_the_frames() {
        let tokens = Tokens::builtin();
        let mut n = Needles::default();
        assert!(!n.moving(at(0), &tokens));
        n.take(level(1.0, 0.5), at(0), &tokens);
        let hold = tokens.beats(tokens.motion.meter.hold_beats);
        let beat = tokens.beats(1.0);
        let end = Timestamp::ZERO + hold + beat;
        let side = n.sample(end, &tokens)[0];
        assert!((side.hold - (-tokens.motion.meter.fall_db_per_beat)).abs() < 1e-6);
        assert!(n.moving(end, &tokens));
        assert!(!n.moving(at(60_000), &tokens));
        // Silence measured is no level at all, and starts nothing.
        let mut quiet = Needles::default();
        quiet.take(level(0.0, 0.0), at(0), &tokens);
        assert!(!quiet.moving(at(0), &tokens));
    }

    #[test]
    fn the_fader_is_off_at_the_left_lands_on_unity_and_stops_at_the_top() {
        let tokens = Tokens::builtin();
        assert_eq!(fader_gain(0.0, &tokens), 0.0);
        assert_eq!(fader_fraction(0.0, &tokens), 0.0);
        let unity = fader_fraction(1.0, &tokens);
        assert_eq!(fader_gain(unity, &tokens), 1.0);
        // Near unity lands on it; further does not.
        let span = tokens.look.meter_top_db - tokens.look.meter_floor_db;
        assert_eq!(fader_gain(unity + 0.4 / span, &tokens), 1.0);
        assert!(fader_gain(unity - 3.0 / span, &tokens) < 0.75);
        // The top is +12 dB: GAIN_MAX, to a tenth of a dB.
        let top = mixer::linear(tokens.look.meter_top_db as f32);
        assert!((fader_gain(1.0, &tokens) - top).abs() < 1e-6 && top <= GAIN_MAX);
        // A gain shown is the gain set, to a tenth of a dB.
        let g = fader_gain(0.5, &tokens);
        let back = fader_gain(fader_fraction(g, &tokens), &tokens);
        assert!((g - back).abs() < 1e-6);
    }

    #[test]
    fn past_full_scale_is_red_and_the_bars_stay_in_the_axis() {
        let tokens = Tokens::builtin();
        let r = Rect::new(10.0, 20.0, 300.0, 9.0);
        let loud = Side {
            rms: -3.0,
            peak: 3.0,
            hold: 3.0,
        };
        let bars = bars(r, [loud; 2], 1.0, &tokens);
        assert!(
            bars.iter()
                .any(|b| b.id == "meter peak over" && b.ink == Ink::Close)
        );
        assert!(!bars.iter().any(|b| b.id == "meter rms over"));
        for b in &bars {
            assert!(b.rect.x >= r.x - 1e-9 && b.rect.x + b.rect.w <= r.x + r.w + 1e-9);
            assert!(b.rect.y >= r.y && b.rect.y + b.rect.h <= r.y + r.h + 1e-9);
        }
    }
}
