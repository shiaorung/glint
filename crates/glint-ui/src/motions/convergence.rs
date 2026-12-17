//! Convergence: the save's signature over a game.
//!
//! Two thin streaks of light set off at the press from the edges of the overlay's
//! corner, on short paths that bow toward it, and meet a little apart in time. Where
//! they meet, Glint's four-pointed star forms: small, its light restrained. It waits
//! there, still, until the file is written; then it unfolds into the clip's picture.
//! When the stay is over, the whole contracts back into a faint glint and goes.
//!
//! Each phase is a pure curve of time, so a sequence can be read at any moment and an
//! interrupted one carries on from where it stands. The streaks arrive gathering speed
//! and the star forms easing out of it, so their momentum carries from one into the
//! next. These are the pieces; [`super::moment`] puts them together.

use std::time::Duration;

use glint_core::tokens::{EasingName, Tokens};

use crate::scene::{Item, Light, Tone};

/// Which corner the overlay hugs: everything mirrors to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Anchor {
    /// A right corner.
    pub right: bool,
    /// A bottom corner.
    pub bottom: bool,
}

impl Anchor {
    /// Toward the corner's side edge: 1 right, -1 left.
    pub fn sx(self) -> f64 {
        if self.right { 1.0 } else { -1.0 }
    }

    /// Toward the corner's top or bottom edge: 1 down, -1 up.
    pub fn sy(self) -> f64 {
        if self.bottom { 1.0 } else { -1.0 }
    }
}

/// Where the streaks meet and the star forms, and the room from there to the
/// window's edges past the corner (side, then top or bottom), px.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Meeting {
    /// The star's point.
    pub at: (f64, f64),
    /// Room toward the side edge and toward the top or bottom edge.
    pub room: (f64, f64),
    /// The corner.
    pub anchor: Anchor,
}

/// 0 to 1 as `t` runs over `length`.
pub(crate) fn ramp(t: Duration, length: Duration) -> f64 {
    if length.is_zero() {
        return 1.0;
    }
    (t.as_secs_f64() / length.as_secs_f64()).clamp(0.0, 1.0)
}

/// 0 below `from`, 1 above `to`, smooth between.
pub(crate) fn smooth(x: f64, from: f64, to: f64) -> f64 {
    let u = ((x - from) / (to - from)).clamp(0.0, 1.0);
    u * u * (3.0 - 2.0 * u)
}

/// When the second streak has arrived: the streaks are in.
pub fn arrived(tokens: &Tokens) -> Duration {
    let c = &tokens.motion.convergence;
    tokens.beats(c.stagger_beats + c.travel_beats)
}

/// When the star has formed, from the press.
pub fn formed(tokens: &Tokens) -> Duration {
    arrived(tokens) + tokens.beats(tokens.motion.convergence.form_beats)
}

/// The two streaks' paths, the side edge's first: each sets off toward its edge, at
/// most `reach` from the star, and bows toward the corner on its way in.
pub fn paths(tokens: &Tokens, m: &Meeting) -> [[(f64, f64); 4]; 2] {
    let c = &tokens.motion.convergence;
    let (sx, sy) = (m.anchor.sx(), m.anchor.sy());
    let (ax, ay) = m.at;
    let side = c.reach.min(m.room.0).max(1.0);
    let edge = c.reach.min(m.room.1).max(1.0);
    // Each starts a little toward the other edge too, so the two come in at a slant.
    let starts = [
        ((ax + sx * side, ay + sy * 0.25 * edge), (0.0, sy)),
        ((ax + sx * 0.25 * side, ay + sy * edge), (sx, 0.0)),
    ];
    starts.map(|(from, bow)| {
        let (dx, dy) = (ax - from.0, ay - from.1);
        let push = c.bend * dx.hypot(dy);
        [
            from,
            (
                from.0 + dx / 3.0 + bow.0 * push,
                from.1 + dy / 3.0 + bow.1 * push,
            ),
            (
                from.0 + 2.0 * dx / 3.0 + bow.0 * push * 0.5,
                from.1 + 2.0 * dy / 3.0 + bow.1 * push * 0.5,
            ),
            (ax, ay),
        ]
    })
}

/// The streaks `t` after the press: each flies in gathering speed, its light
/// growing from a point behind it, and once in, drains into the star.
pub fn streaks(tokens: &Tokens, m: &Meeting, t: Duration) -> Vec<Item> {
    let c = &tokens.motion.convergence;
    let travel = tokens.beats(c.travel_beats);
    let drain = tokens.beats(c.form_beats);
    let curve = tokens.ease(c.travel_easing);
    let ease_out = tokens.ease(EasingName::EaseOut);
    let mut items = Vec::new();
    for (i, path) in paths(tokens, m).into_iter().enumerate() {
        let set_off = tokens.beats(c.stagger_beats * i as f64);
        let Some(since) = t.checked_sub(set_off) else {
            continue;
        };
        let head = curve.ease(ramp(since, travel));
        let grown = c.tail * smooth(head, 0.0, 0.4);
        let gone = since
            .checked_sub(travel)
            .map_or(0.0, |after| ease_out.ease(ramp(after, drain)));
        let tail = (head - grown * (1.0 - gone)).max(0.0);
        if head - tail < 1e-3 {
            continue;
        }
        items.push(Item::Light {
            id: "streak",
            light: Light::Streak {
                path,
                span: (tail, head),
                width: c.width,
                under: c.under,
            },
            opacity: 1.0,
        });
    }
    items
}

/// How formed the star is `t` after the press, 0 to 1: a point of light where the
/// first streak lands, the whole star easing out of the second's arrival.
pub fn star_size(tokens: &Tokens, t: Duration) -> f64 {
    let c = &tokens.motion.convergence;
    let first = tokens.beats(c.travel_beats);
    let point = t
        .checked_sub(first)
        .map_or(0.0, |s| 0.3 * ramp(s, tokens.beats(c.stagger_beats)));
    let whole = t.checked_sub(arrived(tokens)).map_or(0.0, |s| {
        tokens
            .ease(EasingName::EaseOut)
            .ease(ramp(s, tokens.beats(c.form_beats)))
    });
    point.max(whole)
}

/// The star at `at`, `size` of its full size (and `stretch` times wider and taller
/// as it unfolds), in `tone`.
pub fn star(tokens: &Tokens, at: (f64, f64), size: f64, stretch: (f64, f64), tone: Tone) -> Light {
    let c = &tokens.motion.convergence;
    let (short, long) = crate::identity::glint_box().1;
    let half = c.star * size;
    Light::Star {
        cx: at.0,
        cy: at.1,
        arms: (half * short / long * stretch.0, half * stretch.1),
        bloom: c.bloom,
        under: c.under,
        tone,
    }
}

/// The star unfolding into a picture, `u` of the way (0 to 1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Unfold {
    /// The picture's size, a share of its own.
    pub scale: f64,
    /// Its strength.
    pub opacity: f64,
    /// The blur it comes out of, px.
    pub blur: f64,
    /// The star's stretch across and down, as it opens into the picture.
    pub stretch: (f64, f64),
    /// The star's strength.
    pub star: f64,
    /// The words on the picture.
    pub words: f64,
}

/// The unfolding `since` it began, into a picture `size` px. Reduced motion: the
/// picture fades in over the star, at its size.
pub fn unfold(tokens: &Tokens, since: Duration, size: (f64, f64), reduced: bool) -> Unfold {
    let c = &tokens.motion.convergence;
    if reduced {
        let u = tokens
            .ease(EasingName::Standard)
            .ease(ramp(since, tokens.beats(tokens.motion.reduced.fade_beats)));
        return Unfold {
            scale: 1.0,
            opacity: u,
            blur: 0.0,
            stretch: (1.0, 1.0),
            star: 1.0 - u,
            words: u,
        };
    }
    let u = ramp(since, tokens.beats(c.materialize_beats));
    let grow = tokens.ease(EasingName::EaseOut).ease(u);
    // The star opens a little toward the picture as the picture takes its place,
    // and is gone before the picture has grown, leaving no mark on it.
    let open = grow.min(0.5) * 2.0;
    let half = c.star.max(1e-6);
    let stretch = (
        1.0 + open * (0.5 * size.0 / half - 1.0) * 0.2,
        1.0 + open * (0.5 * size.1 / half - 1.0) * 0.2,
    );
    Unfold {
        scale: c.from_scale + (1.0 - c.from_scale) * grow,
        opacity: smooth(u, 0.0, 0.35),
        blur: tokens.motion.catch.blur * (1.0 - grow),
        stretch,
        star: 1.0 - smooth(u, 0.05, 0.3),
        words: smooth(u, 0.6, 1.0),
    }
}

/// How the composition stands at `presence` (1 out, 0 gathered into its point).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gathered {
    /// Its size, a share of its own, about the star's point.
    pub scale: f64,
    /// Its strength.
    pub opacity: f64,
    /// The glint it goes into, while it goes: its size and strength.
    pub glint: (f64, f64),
}

/// The composition at `presence`: it contracts toward the star's point and fades as
/// presence falls, and, while it `goes`, a faint glint rises where it gathers and is
/// gone by the end. A function of presence alone, so one turned back on its way
/// grows back from exactly where it stood. Reduced motion: it fades, in place.
pub fn gathered(tokens: &Tokens, presence: f64, goes: bool, reduced: bool) -> Gathered {
    let c = &tokens.motion.convergence;
    let p = presence.clamp(0.0, 1.0);
    if reduced {
        return Gathered {
            scale: 1.0,
            opacity: p,
            glint: (0.0, 0.0),
        };
    }
    let glint = if goes {
        0.55 * crate::motion::bell(smooth(1.0 - p, 0.25, 1.0))
    } else {
        0.0
    };
    Gathered {
        scale: c.from_scale + (1.0 - c.from_scale) * p,
        opacity: smooth(p, 0.2, 0.85),
        glint: (0.75, glint),
    }
}

/// Presence `since` the composition began to go, from `from`: it falls gathering
/// speed and is gone after `dissipate_beats` (reduced: `fade_beats`).
pub fn going(tokens: &Tokens, since: Duration, from: f64, reduced: bool) -> f64 {
    let (beats, curve) = if reduced {
        (tokens.motion.reduced.fade_beats, EasingName::Standard)
    } else {
        (tokens.motion.convergence.dissipate_beats, EasingName::Exit)
    };
    from * (1.0 - tokens.ease(curve).ease(ramp(since, tokens.beats(beats))))
}

#[cfg(test)]
#[expect(
    clippy::wildcard_enum_match_arm,
    reason = "a test picks one kind of light out of the streaks"
)]
mod tests {
    use super::{
        Anchor, Meeting, arrived, formed, gathered, going, paths, star_size, streaks, unfold,
    };
    use crate::scene::{Item, Light};
    use glint_core::tokens::Tokens;
    use std::time::Duration;

    fn meeting(right: bool, bottom: bool) -> Meeting {
        Meeting {
            at: (100.0, 80.0),
            room: (90.0, 40.0),
            anchor: Anchor { right, bottom },
        }
    }

    #[test]
    fn a_streak_is_seen_at_once_and_both_are_in_by_a_quarter_beat() {
        let tokens = Tokens::builtin();
        let m = meeting(true, true);
        assert_eq!(streaks(&tokens, &m, Duration::from_millis(20)).len(), 1);
        assert!(arrived(&tokens) <= tokens.beats(0.25) + Duration::from_micros(1));
        let in_by = formed(&tokens);
        assert!(star_size(&tokens, in_by) > 0.999);
        assert!(star_size(&tokens, Duration::from_millis(20)) < 1e-9);
    }

    #[test]
    fn the_streaks_come_from_the_corners_edges_and_meet_at_the_star() {
        let tokens = Tokens::builtin();
        for (right, bottom) in [(true, true), (false, true), (true, false), (false, false)] {
            let m = meeting(right, bottom);
            let [side, edge] = paths(&tokens, &m);
            let (sx, sy) = (m.anchor.sx(), m.anchor.sy());
            assert!(
                (side[0].0 - m.at.0) * sx > 0.0,
                "the side streak from the side edge"
            );
            assert!(
                (edge[0].1 - m.at.1) * sy > 0.0,
                "the other from the top or bottom"
            );
            assert!(
                (side[0].0 - m.at.0).abs() <= m.room.0 + 1e-9,
                "within the room"
            );
            assert!((edge[0].1 - m.at.1).abs() <= m.room.1 + 1e-9);
            assert_eq!(side[3], m.at);
            assert_eq!(edge[3], m.at);
        }
    }

    #[test]
    fn the_streaks_drain_into_the_star_and_are_gone_once_it_has_formed() {
        let tokens = Tokens::builtin();
        let m = meeting(true, true);
        let head = |t| {
            streaks(&tokens, &m, t)
                .iter()
                .filter_map(|i| match i {
                    Item::Light {
                        light: Light::Streak { span, .. },
                        ..
                    } => Some(span.1),
                    _ => None,
                })
                .fold(0.0, f64::max)
        };
        assert!(head(Duration::from_millis(60)) < 1.0, "still flying");
        assert!(streaks(&tokens, &m, formed(&tokens)).is_empty());
    }

    #[test]
    fn the_unfold_grows_out_of_the_star_and_the_contraction_back_into_a_glint() {
        let tokens = Tokens::builtin();
        let c = &tokens.motion.convergence;
        let start = unfold(&tokens, Duration::ZERO, (224.0, 126.0), false);
        assert!((start.scale - c.from_scale).abs() < 1e-9 && start.opacity < 1e-9);
        let end = unfold(
            &tokens,
            tokens.beats(c.materialize_beats),
            (224.0, 126.0),
            false,
        );
        assert!((end.scale - 1.0).abs() < 1e-9 && end.star < 1e-9 && end.words > 0.999);
        let end = going(&tokens, tokens.beats(c.dissipate_beats), 1.0, false);
        let gone = gathered(&tokens, end, true, false);
        assert!(gone.opacity < 1e-9 && gone.glint.1 < 1e-6);
        let mid = going(&tokens, tokens.beats(c.dissipate_beats * 0.7), 1.0, false);
        let mid = gathered(&tokens, mid, true, false);
        assert!(
            mid.glint.1 > 0.1 && mid.glint.1 < 0.6,
            "a faint glint, no flash"
        );
        assert!(mid.scale < 1.0, "it contracts as it goes");
        let reduced = unfold(&tokens, Duration::ZERO, (224.0, 126.0), true);
        assert!(
            (reduced.scale - 1.0).abs() < 1e-9,
            "nothing grows with reduced motion"
        );
    }
}
