//! A selection gliding along a row of places: Studio's scenes' pill. Where
//! it is, as a place's index or between two, on a spring that keeps its speed when
//! another place is chosen mid-glide; with reduced motion it fades
//! across instead, in the same time. Decisions only: the time comes in
//! as `now`.
//!
//! It is a drop of glass: its front leads on a faster spring and its back
//! follows on the glide's own, so it stretches toward where it goes, thinner across,
//! and settles as one. The whole still settles in the glide's time.

use glint_core::clock::Timestamp;
use glint_core::tokens::{SpringName, Tokens};

use crate::motion::{Rest, Spring};
use crate::scene::Rect;

/// The pill over a row of places.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pill {
    /// Its front's place along the row, on its spring; `None` at rest.
    motion: Option<Spring>,
    /// Its back's place, on the glide's own spring; `None` at rest.
    back: Option<Spring>,
    /// With reduced motion: the place it fades from, and when.
    fade: Option<(f64, Timestamp)>,
}

impl Pill {
    /// Where its front is at `now` on its way to place `to`: a place's index, or
    /// between two (a little past either while its spring settles).
    pub fn place(&self, to: f64, now: Timestamp) -> f64 {
        self.motion.map_or(to, |spring| spring.value(now))
    }

    /// Where its back and its front are at `now` on the way to place `to`: the back
    /// never more than `motion.liquid.reach` places behind.
    pub fn span(&self, to: f64, now: Timestamp, tokens: &Tokens) -> (f64, f64) {
        let front = self.place(to, now);
        let back = self.back.map_or(front, |spring| spring.value(now));
        let reach = tokens.motion.liquid.reach;
        (back.clamp(front - reach, front + reach), front)
    }

    /// With reduced motion, while it fades across: the place it fades from, and how
    /// far it has come, 0 to 1.
    pub fn fading(&self, tokens: &Tokens, now: Timestamp) -> Option<(f64, f64)> {
        let (from, at) = self.fade?;
        let length = fade_length(tokens).as_secs_f64().max(1e-6);
        let k = now.saturating_since(at).as_secs_f64() / length;
        (k < 1.0).then_some((from, k))
    }

    /// It sets off at `now` from where it shows on its way to place `was`, toward
    /// place `to`, on `spring`, keeping its speed (an interrupted glide changes to
    /// `spring` without a jump). With reduced motion it fades across.
    pub fn go(
        &mut self,
        was: f64,
        to: f64,
        now: Timestamp,
        spring: SpringName,
        tokens: &Tokens,
        reduced: bool,
    ) {
        if reduced {
            let from = match self.fading(tokens, now) {
                Some((from, k)) if k < 0.5 => from,
                _ => was,
            };
            self.motion = None;
            self.back = None;
            self.fade = Some((from, now));
            return;
        }
        self.fade = None;
        let params = tokens.spring(spring);
        let lead = params.at_tempo(tokens.motion.liquid.lead);
        for (slot, params) in [(&mut self.motion, lead), (&mut self.back, params)] {
            let mut spring = slot.unwrap_or_else(|| Spring::new(params, Rest::UNIT, was));
            spring.set_params(now, params);
            spring.retarget(now, to);
            *slot = Some(spring);
        }
    }

    /// At once at its place, as when the places themselves change.
    pub fn stop(&mut self) {
        *self = Self::default();
    }

    /// Once a frame: a settled spring or a finished fade is let go.
    pub fn tick(&mut self, tokens: &Tokens, now: Timestamp) {
        let settled = |s: Option<Spring>| s.is_none_or(|spring| spring.is_settled(now));
        if settled(self.motion) && settled(self.back) {
            self.motion = None;
            self.back = None;
        }
        if self.fade.is_some() && self.fading(tokens, now).is_none() {
            self.fade = None;
        }
    }

    /// Whether it is still moving at `now`.
    pub fn moving(&self, tokens: &Tokens, now: Timestamp) -> bool {
        self.motion.is_some_and(|spring| !spring.is_settled(now))
            || self.back.is_some_and(|spring| !spring.is_settled(now))
            || self.fading(tokens, now).is_some()
    }
}

/// How long the reduced-motion fade takes: a common action's shortest.
pub fn fade_length(tokens: &Tokens) -> std::time::Duration {
    tokens.beats(tokens.tiers.common.min_beats)
}

/// The drop over `places` for a `span` (its back's place, its front's).
/// `None` for no places.
pub fn liquid(places: &[Rect], span: (f64, f64), tokens: &Tokens) -> Option<Rect> {
    let front = along(places, span.1)?;
    let back = along(places, span.0)?;
    Some(stretch(front, back, tokens.motion.liquid.squash))
}

/// `front` stretched back over `back`, as a drop is: their hull along the way they
/// lie, thinner across by up to `squash` as it reaches one place's length more.
pub fn stretch(front: Rect, back: Rect, squash: f64) -> Rect {
    let (x0, x1) = (
        front.x.min(back.x),
        (front.x + front.w).max(back.x + back.w),
    );
    let (y0, y1) = (
        front.y.min(back.y),
        (front.y + front.h).max(back.y + back.h),
    );
    let ((fx, fy), (bx, by)) = (front.center(), back.center());
    let thin = |long: f64, own: f64| 1.0 - squash * (long / own.max(1e-6) - 1.0).clamp(0.0, 1.0);
    if (fx - bx).abs() >= (fy - by).abs() {
        let h = (y1 - y0) * thin(x1 - x0, front.w);
        Rect::new(x0, (y0 + y1 - h) / 2.0, x1 - x0, h)
    } else {
        let w = (x1 - x0) * thin(y1 - y0, front.h);
        Rect::new((x0 + x1 - w) / 2.0, y0, w, y1 - y0)
    }
}

/// The pill's rect at place `p` along `places`: a place's own, or between two (kept
/// to the row's ends). `None` for no places.
pub fn along(places: &[Rect], p: f64) -> Option<Rect> {
    let last = places.len().checked_sub(1)?;
    let p = p.clamp(0.0, last as f64);
    let i = p.floor() as usize;
    let j = (i + 1).min(last);
    let (a, b, f) = (places[i], places[j], p - i as f64);
    let mix = |x: f64, y: f64| x + (y - x) * f;
    Some(Rect::new(
        mix(a.x, b.x),
        mix(a.y, b.y),
        mix(a.w, b.w),
        mix(a.h, b.h),
    ))
}

#[cfg(test)]
mod tests {
    use super::{Pill, along, fade_length, liquid, stretch};
    use crate::scene::Rect;
    use glint_core::clock::Timestamp;
    use glint_core::tokens::{SpringName, Tokens};

    fn ms(n: u64) -> Timestamp {
        Timestamp::from_nanos(n * 1_000_000)
    }

    #[test]
    fn it_glides_to_the_place_chosen_and_keeps_its_speed_when_turned() {
        let tokens = Tokens::builtin();
        let mut pill = Pill::default();
        assert_eq!(pill.place(2.0, ms(0)), 2.0, "at rest it is where it goes");
        pill.go(0.0, 3.0, ms(0), SpringName::Smooth, &tokens, false);
        assert_eq!(pill.place(3.0, ms(0)), 0.0, "it starts where it was");
        let mid = pill.place(3.0, ms(60));
        assert!(mid > 0.0 && mid < 3.0, "{mid}");
        // Turned back toward 1 mid-glide: it carries on a moment before it turns.
        pill.go(3.0, 1.0, ms(60), SpringName::Snappy, &tokens, false);
        assert!(pill.place(1.0, ms(64)) > mid, "its speed is kept");
        assert!(pill.moving(&tokens, ms(64)));
        pill.tick(&tokens, ms(3_000));
        assert!(!pill.moving(&tokens, ms(3_000)));
        assert_eq!(pill.place(1.0, ms(3_000)), 1.0);
    }

    /// the front leads, so the drop stretches toward where it goes, never
    /// past its reach, thinner across; it settles as one, in its glide's time.
    #[test]
    fn it_stretches_toward_where_it_goes_and_settles_as_one() {
        let tokens = Tokens::builtin();
        let rows: Vec<Rect> = (0..6)
            .map(|i| Rect::new(0.0, f64::from(i) * 40.0, 200.0, 36.0))
            .collect();
        let mut pill = Pill::default();
        assert_eq!(
            pill.span(4.0, ms(0), &tokens),
            (4.0, 4.0),
            "at rest, one place"
        );
        pill.go(0.0, 4.0, ms(0), SpringName::Smooth, &tokens, false);
        let mut widest = 0.0f64;
        for t in (10..400).step_by(10) {
            let (back, front) = pill.span(4.0, ms(t), &tokens);
            // On the way the front leads; at the end both may wobble about the place.
            if front < 3.5 {
                assert!(front >= back - 1e-9, "the front leads at {t} ms");
            }
            assert!(
                front - back <= tokens.motion.liquid.reach + 1e-9,
                "within reach"
            );
            let r = liquid(&rows, (back, front), &tokens).unwrap();
            widest = widest.max(r.h);
            assert!(
                r.w <= 200.0 + 1e-9 && r.w >= 200.0 * (1.0 - tokens.motion.liquid.squash) - 1e-9
            );
        }
        assert!(widest > 36.0 * 1.5, "it stretched: {widest}");
        // Settled when the glide's own spring alone would be: the front is faster.
        let mut own = crate::motion::Spring::new(
            tokens.spring(SpringName::Smooth),
            crate::motion::Rest::UNIT,
            0.0,
        );
        own.retarget(ms(0), 4.0);
        let end = (0..5_000)
            .map(ms)
            .find(|t| own.is_settled(*t))
            .expect("it settles");
        pill.tick(&tokens, end);
        assert!(!pill.moving(&tokens, end));
        assert_eq!(pill.span(4.0, end, &tokens), (4.0, 4.0));
    }

    #[test]
    fn a_drop_stretched_is_thinner_across_and_at_rest_is_its_place() {
        let a = Rect::new(0.0, 0.0, 40.0, 20.0);
        assert_eq!(stretch(a, a, 0.2), a);
        let b = Rect::new(40.0, 0.0, 40.0, 20.0);
        let s = stretch(b, a, 0.2);
        assert_eq!((s.x, s.w), (0.0, 80.0));
        assert!((s.h - 16.0).abs() < 1e-9, "{}", s.h);
        assert!((s.y - 2.0).abs() < 1e-9, "kept centered");
        // Down a list, it is narrower instead.
        let c = Rect::new(0.0, 30.0, 40.0, 20.0);
        let v = stretch(c, a, 0.2);
        assert_eq!((v.y, v.h), (0.0, 50.0));
        assert!(v.w < 40.0);
    }

    #[test]
    fn with_reduced_motion_it_fades_across_in_a_short_common_time() {
        let tokens = Tokens::builtin();
        let mut pill = Pill::default();
        pill.go(0.0, 2.0, ms(0), SpringName::Smooth, &tokens, true);
        assert_eq!(pill.place(2.0, ms(0)), 2.0, "no travel");
        assert_eq!(pill.fading(&tokens, ms(0)), Some((0.0, 0.0)));
        let length = fade_length(&tokens);
        assert!(pill.moving(&tokens, ms(1)));
        let after = Timestamp::ZERO + length;
        assert_eq!(pill.fading(&tokens, after), None);
        pill.tick(&tokens, after);
        assert!(!pill.moving(&tokens, after));
    }

    #[test]
    fn between_two_places_it_takes_some_of_each() {
        let places = [
            Rect::new(0.0, 0.0, 32.0, 32.0),
            Rect::new(32.0, 0.0, 72.0, 32.0),
        ];
        assert_eq!(along(&places, 0.5), Some(Rect::new(16.0, 0.0, 52.0, 32.0)));
        assert_eq!(along(&places, 1.2), Some(places[1]), "kept to the row");
        assert_eq!(along(&places, -0.1), Some(places[0]));
        assert_eq!(along(&[], 0.0), None);
    }
}
