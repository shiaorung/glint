//! The orbit: saved clips round the overlay's corner. The newest sits in
//! front; each older one is a place further back along a tilted orbit, smaller,
//! fainter and greyer. A place is a number, so a clip between two places (moving
//! back, or turned back on its way) is drawn exactly where it stands.
//!
//! The orbit is a circle seen from a little above: a clip `s` places back is `step`
//! degrees further round it, inward from the corner and away. Drawn for the corner
//! it hugs, mirrored to it.

use glint_core::tokens::Tokens;

use super::convergence::Anchor;

/// What a clip looks like `s` places back: its size, strength and colour, each a
/// share of the newest's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    /// Size.
    pub scale: f64,
    /// Strength.
    pub opacity: f64,
    /// Colour: 0 grey, 1 as it is.
    pub saturation: f64,
}

/// Places back at which a clip has left.
pub const GONE: f64 = 3.0;

/// Between the values at places 0 to 3, `s` places back.
fn along(s: f64, at: [f64; 4]) -> f64 {
    let s = s.clamp(0.0, GONE);
    let i = (s.floor() as usize).min(2);
    let f = s - i as f64;
    at[i] + (at[i + 1] - at[i]) * f
}

/// The look `s` places back: the tokens' second and third places, gone by the
/// fourth.
pub fn look(tokens: &Tokens, s: f64) -> Look {
    let o = &tokens.motion.orbit;
    Look {
        scale: along(s, [1.0, o.scale[0], o.scale[1], o.scale[1] * 0.75]),
        opacity: along(s, [1.0, o.opacity[0], o.opacity[1], 0.0]),
        saturation: along(
            s,
            [1.0, o.saturation[0], o.saturation[1], o.saturation[1] * 0.5],
        ),
    }
}

/// The angle round the orbit `s` places back, radians: the front at the bottom.
fn angle(tokens: &Tokens, s: f64) -> f64 {
    (90.0 + s * tokens.motion.orbit.step).to_radians()
}

/// A point on the orbit's unit circle, `a` radians round, put on screen about the
/// front clip's centre `front`.
fn on_screen(
    tokens: &Tokens,
    anchor: Anchor,
    front: (f64, f64),
    (cx, cy): (f64, f64),
) -> (f64, f64) {
    let o = &tokens.motion.orbit;
    let depth = o.radius * o.tilt;
    (
        front.0 + anchor.sx() * o.radius * cx,
        front.1 - anchor.sy() * depth + anchor.sy() * depth * cy,
    )
}

/// Where a clip `s` places back stands, its centre, about the front clip's centre.
pub fn place(tokens: &Tokens, anchor: Anchor, front: (f64, f64), s: f64) -> (f64, f64) {
    let a = angle(tokens, s);
    on_screen(tokens, anchor, front, (a.cos(), a.sin()))
}

/// How near a clip `s` places back is: 1 in front, -1 at the far side. Nearer
/// clips are drawn over farther ones.
pub fn depth(tokens: &Tokens, s: f64) -> f64 {
    angle(tokens, s).sin()
}

/// The orbit from `from` places back to `to` as a cubic Bézier: the trail a moving
/// clip leaves.
pub fn arc(
    tokens: &Tokens,
    anchor: Anchor,
    front: (f64, f64),
    from: f64,
    to: f64,
) -> [(f64, f64); 4] {
    let (a, b) = (angle(tokens, from), angle(tokens, to));
    // A circle's arc as a cubic; the orbit on screen is the circle under a linear
    // map, which keeps that exact.
    let k = 4.0 / 3.0 * ((b - a) / 4.0).tan();
    let unit = [
        (a.cos(), a.sin()),
        (a.cos() - k * a.sin(), a.sin() + k * a.cos()),
        (b.cos() + k * b.sin(), b.sin() - k * b.cos()),
        (b.cos(), b.sin()),
    ];
    unit.map(|p| on_screen(tokens, anchor, front, p))
}

/// The room the orbit takes about the front clip's centre: left, top, right and
/// bottom extents, px, for the bottom-right corner (mirror for others), with every
/// place a clip can stand while shown, round to where it leaves.
pub fn reach(tokens: &Tokens) -> (f64, f64, f64, f64) {
    let o = &tokens.motion.orbit;
    let corner = Anchor {
        right: true,
        bottom: true,
    };
    let (mut l, mut t, mut r, mut b) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
    for i in 0..=30 {
        let s = GONE * f64::from(i) / 30.0;
        let (x, y) = place(tokens, corner, (0.0, 0.0), s);
        let k = look(tokens, s).scale;
        let (hw, hh) = (o.card[0] * k / 2.0, o.card[1] * k / 2.0);
        l = l.min(x - hw);
        r = r.max(x + hw);
        t = t.min(y - hh);
        b = b.max(y + hh);
    }
    (-l, -t, r, b)
}

#[cfg(test)]
mod tests {
    use super::{Anchor, GONE, arc, depth, look, place, reach};
    use glint_core::tokens::Tokens;

    #[test]
    fn older_clips_recede_from_their_starting_values() {
        let tokens = Tokens::builtin();
        let second = look(&tokens, 1.0);
        let third = look(&tokens, 2.0);
        assert!((second.scale - 0.65).abs() < 1e-9 && (second.opacity - 0.35).abs() < 1e-9);
        assert!((third.scale - 0.45).abs() < 1e-9 && (third.opacity - 0.15).abs() < 1e-9);
        assert!(second.saturation < 1.0 && third.saturation < second.saturation);
        assert!(look(&tokens, GONE).opacity < 1e-9);
    }

    #[test]
    fn older_clips_stand_inward_and_behind_mirrored_to_the_corner() {
        let tokens = Tokens::builtin();
        for (right, bottom) in [(true, true), (false, true), (true, false), (false, false)] {
            let anchor = Anchor { right, bottom };
            let (x, y) = place(&tokens, anchor, (0.0, 0.0), 1.0);
            assert!(x * anchor.sx() < 0.0, "inward from the side edge");
            assert!(y * anchor.sy() < 0.0, "away from the top or bottom edge");
            let front = place(&tokens, anchor, (0.0, 0.0), 0.0);
            assert!(
                front.0.abs() < 1e-9 && front.1.abs() < 1e-9,
                "the newest in front"
            );
        }
        assert!(depth(&tokens, 0.0) > depth(&tokens, 1.0));
        assert!(depth(&tokens, 1.0) > depth(&tokens, 2.0));
    }

    #[test]
    fn the_trail_follows_the_orbit_and_the_room_stays_compact() {
        let tokens = Tokens::builtin();
        let anchor = Anchor {
            right: true,
            bottom: true,
        };
        let path = arc(&tokens, anchor, (0.0, 0.0), 0.0, 1.0);
        assert_eq!(path[0], place(&tokens, anchor, (0.0, 0.0), 0.0));
        let end = place(&tokens, anchor, (0.0, 0.0), 1.0);
        assert!((path[3].0 - end.0).abs() < 1e-9 && (path[3].1 - end.1).abs() < 1e-9);
        let (l, t, r, b) = reach(&tokens);
        let card = tokens.motion.orbit.card;
        assert!((r - card[0] / 2.0).abs() < 1e-9 && (b - card[1] / 2.0).abs() < 1e-9);
        assert!(l + r < card[0] * 1.5, "a compact footprint: {}", l + r);
        assert!(t + b < card[1] * 1.4, "{}", t + b);
    }
}
