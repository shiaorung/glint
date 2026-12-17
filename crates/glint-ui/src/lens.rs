//! Liquid glass: how a lens bends and catches light. Pure math.
//! The CPU raster draws glass with these functions; the GPU shader (`glass.wgsl`,
//! kind 1) mirrors them.
//!
//! A lens is a slab of glass whose edge is rounded over like a pebble's. Across its
//! flat middle the backdrop shows straight through, blurred. Along its edge (the
//! `bezel`) the surface curves away, so it bends light: each point there shows the
//! backdrop from a little further out, most at the very edge, which pulls what lies
//! beyond the lens in around its rim. Red bends a little more than blue, a faint
//! prism. The curved edge also catches the light: brightest where it faces the light,
//! with a weaker reflection on the far side.

/// A point's place on a lens: the outward normal of its outline there, and how far in
/// from the edge it lies (negative outside).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Edge {
    /// Outward normal, unit length.
    pub normal: (f64, f64),
    /// Distance in from the outline, px.
    pub inset: f64,
}

/// Where `p` (from the lens's center) lies on a lens of half size `half` with corners
/// of `radius`: the gradient of its signed distance, and that distance negated.
pub fn edge(p: (f64, f64), half: (f64, f64), radius: f64) -> Edge {
    let r = radius.clamp(0.0, half.0.min(half.1));
    let (sx, sy) = (sign(p.0), sign(p.1));
    let q = (p.0.abs() - half.0 + r, p.1.abs() - half.1 + r);
    let (normal, d) = if q.0 > 0.0 && q.1 > 0.0 {
        let l = q.0.hypot(q.1);
        ((q.0 / l * sx, q.1 / l * sy), l - r)
    } else if q.0 > q.1 {
        ((sx, 0.0), q.0 - r)
    } else {
        ((0.0, sy), q.1 - r)
    };
    Edge { normal, inset: -d }
}

fn sign(v: f64) -> f64 {
    if v < 0.0 { -1.0 } else { 1.0 }
}

/// How much the edge bends light `inset` px in, over a bezel `bezel` wide: 1 at the
/// edge, falling as a square to 0 where the glass turns flat.
pub fn bend(inset: f64, bezel: f64) -> f64 {
    if bezel <= 0.0 {
        return 0.0;
    }
    let x = (1.0 - inset / bezel).clamp(0.0, 1.0);
    x * x
}

/// A lens's bezel and how far it bends, scaled down for a lens too small for them: at
/// most half of its shorter half, so its middle always shows straight through.
pub fn fit(half: (f64, f64), bezel: f64, refraction: f64) -> (f64, f64) {
    let room = 0.5 * half.0.min(half.1);
    if bezel <= room || bezel <= 0.0 {
        return (bezel, refraction);
    }
    (room, refraction * room / bezel)
}

/// Where the backdrop is read for the point at `e`: this far from it, px, along its
/// normal, outward (a convex edge shows what lies beyond it).
pub fn offset(e: Edge, bezel: f64, refraction: f64) -> (f64, f64) {
    let k = refraction * bend(e.inset, bezel);
    (e.normal.0 * k, e.normal.1 * k)
}

/// The light the curved edge gathers at `e`: `strength` across the bezel, most at the
/// very edge, brighter on the side facing `light` (a unit vector toward the light) and
/// a quarter of that on the far side. It gives a lens its thickness.
pub fn sheen(e: Edge, bezel: f64, light: (f64, f64), strength: f64) -> f64 {
    let facing = e.normal.0 * light.0 + e.normal.1 * light.1;
    strength * bend(e.inset, bezel) * (0.625 + 0.375 * facing)
}

/// The light the edge catches at `e`: `strength` where its normal faces `light` (a
/// unit vector toward the light), `back` where it faces away, along a line `width` px
/// in from the edge, fading inward.
pub fn highlight(e: Edge, light: (f64, f64), width: f64, strength: f64, back: f64) -> f64 {
    if width <= 0.0 || e.inset < 0.0 {
        return 0.0;
    }
    let along = (1.0 - e.inset / width).clamp(0.0, 1.0);
    let facing = e.normal.0 * light.0 + e.normal.1 * light.1;
    let lit = strength * facing.max(0.0).powi(2) + back * (-facing).max(0.0).powi(2);
    lit * along * along
}

/// The pointer's light at a point `e` of a lens, `to` px from it to the
/// pointer: within `radius` (a Gaussian's width) the edge's line, `width` px in from
/// the outline, turns `edge` of the way to its light, the nearest stretch most (the
/// light hangs over the glass, so an edge catches it from either side) and a little
/// more where it faces the pointer; the glass under it turns a faint `glow` of
/// the way. Returns both weights (the light is mixed in, not added, so it shows on
/// white glass too); nothing outside the lens.
pub fn pointer(
    e: Edge,
    to: (f64, f64),
    radius: f64,
    width: f64,
    edge: f64,
    glow: f64,
) -> (f64, f64) {
    if radius <= 0.0 || e.inset < 0.0 {
        return (0.0, 0.0);
    }
    let dist = to.0.hypot(to.1);
    let near = (-(dist / radius).powi(2)).exp();
    let facing = if dist > 1e-9 {
        (e.normal.0 * to.0 + e.normal.1 * to.1) / dist
    } else {
        0.0
    };
    let along = if width > 0.0 {
        (1.0 - e.inset / width).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (
        edge * near * along * along * (0.75 + 0.25 * facing),
        glow * near,
    )
}

/// How much of what lies under a lens it hides while it is shown `opacity` (fading in
/// or out with what it holds): ahead of it, so its words never sit over the
/// words beneath it. Whole and none stay whole and none.
pub fn body(opacity: f64) -> f64 {
    let o = opacity.clamp(0.0, 1.0);
    1.0 - (1.0 - o) * (1.0 - o)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fading_lens_hides_what_is_under_it_ahead_of_what_it_holds() {
        assert!(body(0.0).abs() < 1e-12 && (body(1.0) - 1.0).abs() < 1e-12);
        let mut last = 0.0;
        for i in 1..100 {
            let o = f64::from(i) / 100.0;
            let b = body(o);
            // Ahead of its words, and never steps back as it comes.
            assert!(b > o && b > last, "{o}: {b}");
            last = b;
        }
        // With its words at 70 %, what is under it shows through a tenth at most.
        assert!(1.0 - body(0.7) <= 0.1);
    }

    #[test]
    fn the_edge_near_the_pointer_catches_its_light_and_far_edges_do_not() {
        let half = (100.0, 40.0);
        // The pointer just above the top edge's middle.
        let at = (0.0, -60.0);
        let light = |p: (f64, f64)| {
            let e = edge(p, half, 12.0);
            pointer(e, (at.0 - p.0, at.1 - p.1), 140.0, 2.5, 0.5, 0.02)
        };
        let near = light((0.0, -39.5));
        let side = light((99.5, 0.0));
        let far = light((0.0, 39.5));
        assert!(
            near.0 > side.0 && near.0 > far.0,
            "{near:?} {side:?} {far:?}"
        );
        assert!(near.0 > 0.25, "{near:?}");
        // The pointer just inside the top edge lights it too, half as much as from
        // outside at the same distance: the light hangs over the glass, so an edge
        // catches it from either side, a little more facing it.
        let e = edge((0.0, -39.5), half, 12.0);
        let outside = pointer(e, (0.0, -10.0), 140.0, 2.5, 0.5, 0.02).0;
        let within = pointer(e, (0.0, 10.0), 140.0, 2.5, 0.5, 0.02).0;
        assert!(
            outside > within && (within - 0.5 * outside).abs() < 1e-9,
            "{outside} {within}"
        );
        // Inside, off the edge's line: only the faint glow.
        let inside = light((0.0, -20.0));
        assert_eq!(inside.0, 0.0);
        assert!(inside.1 > 0.0 && inside.1 <= 0.02);
        // Outside the lens: nothing.
        assert_eq!(
            pointer(
                edge((0.0, -45.0), half, 12.0),
                (0.0, -15.0),
                140.0,
                2.5,
                0.5,
                0.02
            ),
            (0.0, 0.0)
        );
    }

    #[test]
    fn the_normal_points_out_through_the_nearest_side_and_round_the_corners() {
        let half = (100.0, 40.0);
        let top = edge((10.0, -39.0), half, 12.0);
        assert_eq!(top.normal, (0.0, -1.0));
        assert!((top.inset - 1.0).abs() < 1e-9);
        let right = edge((99.0, 0.0), half, 12.0);
        assert_eq!(right.normal, (1.0, 0.0));
        // In a corner, the normal is diagonal and the inset is from the arc.
        let corner = edge((95.0, 35.0), half, 12.0);
        assert!(corner.normal.0 > 0.0 && corner.normal.1 > 0.0);
        let l = corner.normal.0.hypot(corner.normal.1);
        assert!((l - 1.0).abs() < 1e-9);
        // Outside, the inset is negative.
        assert!(edge((0.0, -45.0), half, 12.0).inset < 0.0);
    }

    #[test]
    fn the_bezel_bends_most_at_the_edge_and_not_at_all_in_the_middle() {
        assert_eq!(bend(0.0, 16.0), 1.0);
        assert!(bend(4.0, 16.0) > bend(8.0, 16.0));
        assert_eq!(bend(16.0, 16.0), 0.0);
        assert_eq!(bend(40.0, 16.0), 0.0);
        let e = edge((0.0, -39.0), (100.0, 40.0), 12.0);
        let (dx, dy) = offset(e, 16.0, 10.0);
        assert!(
            dx.abs() < 1e-9 && dy < -8.0,
            "reads from above the top edge"
        );
        // A small lens keeps a straight middle.
        assert_eq!(fit((20.0, 10.0), 16.0, 12.0), (5.0, 3.75));
        assert_eq!(fit((200.0, 100.0), 16.0, 12.0), (16.0, 12.0));
    }

    #[test]
    fn the_edge_facing_the_light_catches_it_and_the_far_edge_reflects_a_little() {
        let half = (100.0, 40.0);
        let light = (-0.6, -0.8);
        let near = highlight(edge((0.0, -39.5), half, 12.0), light, 2.0, 0.6, 0.2);
        let far = highlight(edge((0.0, 39.5), half, 12.0), light, 2.0, 0.6, 0.2);
        let inside = highlight(edge((0.0, -30.0), half, 12.0), light, 2.0, 0.6, 0.2);
        assert!(near > far && far > 0.0, "{near} {far}");
        assert_eq!(inside, 0.0);
        // The sheen is across the bezel, brighter facing the light, none in the middle.
        let top = sheen(edge((0.0, -38.0), half, 12.0), 16.0, light, 0.1);
        let bottom = sheen(edge((0.0, 38.0), half, 12.0), 16.0, light, 0.1);
        let middle = sheen(edge((0.0, 0.0), half, 12.0), 16.0, light, 0.1);
        assert!(
            top > bottom && bottom > 0.0 && middle == 0.0,
            "{top} {bottom}"
        );
    }
}
