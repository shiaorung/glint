//! Mask and border coverage, as signed distances. The CPU compositor calls this per
//! pixel; the D3D11 shader carries the same formulas (`d3d11.hlsl`), and the two are
//! checked against each other by pixel tests.

use glint_core::scene::Shape;

/// Signed distance from `p` (relative to the shape's center, y down) to the edge of a
/// `shape` with half-size `half` and corner `radius`: negative inside, in pixels.
pub fn distance(shape: Shape, p: (f32, f32), half: (f32, f32), radius: f32) -> f32 {
    let (px, py) = (p.0.abs(), p.1.abs());
    let boxed = |r: f32| {
        let qx = px - half.0 + r;
        let qy = py - half.1 + r;
        let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
        outside + qx.max(qy).min(0.0) - r
    };
    match shape {
        Shape::Rect => boxed(0.0),
        Shape::Rounded => boxed(radius.min(half.0).min(half.1)),
        Shape::Circle => (p.0 * p.0 + p.1 * p.1).sqrt() - half.0.min(half.1),
        Shape::Chamfer => {
            // Top-left and bottom-right corners cut by `radius` along each edge.
            let cut = radius.min(half.0).min(half.1);
            let diag = std::f32::consts::FRAC_1_SQRT_2;
            let top_left = (cut - (p.0 + half.0) - (p.1 + half.1)) * diag;
            let bottom_right = (cut - (half.0 - p.0) - (half.1 - p.1)) * diag;
            boxed(0.0).max(top_left).max(bottom_right)
        }
    }
}

/// How much of a pixel at signed distance `d` is covered: one pixel of antialiasing.
pub fn coverage(d: f32) -> f32 {
    (0.5 - d).clamp(0.0, 1.0)
}

/// How much of a pixel at signed distance `d` is border, for a border `width` px
/// drawn inside the edge.
pub fn border(d: f32, width: f32) -> f32 {
    if width <= 0.0 {
        0.0
    } else {
        (0.5 + d + width).clamp(0.0, 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HALF: (f32, f32) = (100.0, 50.0);

    #[test]
    fn rect_distances() {
        assert_eq!(distance(Shape::Rect, (0.0, 0.0), HALF, 0.0), -50.0);
        assert_eq!(distance(Shape::Rect, (100.0, 0.0), HALF, 0.0), 0.0);
        assert_eq!(distance(Shape::Rect, (110.0, 0.0), HALF, 0.0), 10.0);
        assert!((distance(Shape::Rect, (103.0, 54.0), HALF, 0.0) - 5.0).abs() < 1e-4);
    }

    #[test]
    fn rounded_corners_and_circles() {
        // The corner point is outside a rounded rect by r * (sqrt 2 - 1).
        let d = distance(Shape::Rounded, (100.0, 50.0), HALF, 20.0);
        assert!((d - 20.0 * (2f32.sqrt() - 1.0)).abs() < 1e-3, "{d}");
        assert_eq!(distance(Shape::Rounded, (0.0, 0.0), HALF, 20.0), -50.0);
        assert_eq!(distance(Shape::Circle, (50.0, 0.0), HALF, 0.0), 0.0);
        assert_eq!(distance(Shape::Circle, (0.0, 0.0), HALF, 0.0), -50.0);
    }

    #[test]
    fn chamfer_cuts_two_opposite_corners() {
        let cut = 30.0;
        // Top-left and bottom-right corners are cut away; the other two are not.
        assert!(distance(Shape::Chamfer, (-99.0, -49.0), HALF, cut) > 0.0);
        assert!(distance(Shape::Chamfer, (99.0, 49.0), HALF, cut) > 0.0);
        assert!(distance(Shape::Chamfer, (99.0, -49.0), HALF, cut) < 0.0);
        assert!(distance(Shape::Chamfer, (-99.0, 49.0), HALF, cut) < 0.0);
        // On the cut line.
        let d = distance(Shape::Chamfer, (-100.0 + 15.0, -50.0 + 15.0), HALF, cut);
        assert!(d.abs() < 1e-4, "{d}");
    }

    #[test]
    fn coverage_and_border_bands() {
        assert_eq!(coverage(-3.0), 1.0);
        assert_eq!(coverage(3.0), 0.0);
        assert_eq!(coverage(0.0), 0.5);
        assert_eq!(border(-10.0, 4.0), 0.0);
        assert_eq!(border(-2.0, 4.0), 1.0);
        assert_eq!(border(-2.0, 0.0), 0.0);
    }
}
