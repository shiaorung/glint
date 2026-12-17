//! Hard edges on whole device pixels.
//!
//! Layout works in logical px and line heights are fractional (13 × 1.3 = 16.9),
//! so a panel stacked under text lands between pixels: one edge crisp, the other
//! smeared over two at half strength, and its text (always on whole pixels) a
//! fraction off it. Both renderers put every hard edge through [`Grid::snap`]
//! instead, so the window and its snapshots agree. Round things (rings, arcs) are
//! left where they are: a curve gains nothing from it.

use crate::scene::Rect;

/// How logical px land on a device's: `device = origin + logical × scale`, per axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grid {
    /// Device px of the logical origin.
    pub origin: (f64, f64),
    /// Device px per logical px.
    pub scale: (f64, f64),
}

impl Grid {
    /// A grid `scale` device px per logical px, from `origin`.
    pub fn new(origin: (f64, f64), scale: (f64, f64)) -> Self {
        Self { origin, scale }
    }

    /// `r` with each edge moved to the nearest whole device pixel. A side less than
    /// a device pixel long keeps its place and length: a hairline thinner than a
    /// pixel would otherwise vanish or double.
    pub fn snap(self, r: Rect) -> Rect {
        let (x, w) = edges(r.x, r.w, self.origin.0, self.scale.0);
        let (y, h) = edges(r.y, r.h, self.origin.1, self.scale.1);
        Rect::new(x, y, w, h)
    }

    /// `r` grown `k` times about its middle, then snapped: a scaled card's edges are
    /// as crisp as a still one's.
    pub fn snap_scaled(self, r: Rect, k: f64) -> Rect {
        let (cx, cy) = r.center();
        self.snap(Rect::centered(cx, cy, r.w * k, r.h * k))
    }
}

fn edges(at: f64, len: f64, origin: f64, scale: f64) -> (f64, f64) {
    if scale.is_nan() || len.is_nan() || scale <= 0.0 || len * scale < 1.0 {
        return (at, len);
    }
    let a = (origin + at * scale).round();
    let b = (origin + (at + len) * scale).round();
    ((a - origin) / scale, (b - a) / scale)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(g: Grid, r: Rect) -> [f64; 4] {
        [
            g.origin.0 + r.x * g.scale.0,
            g.origin.1 + r.y * g.scale.1,
            g.origin.0 + (r.x + r.w) * g.scale.0,
            g.origin.1 + (r.y + r.h) * g.scale.1,
        ]
    }

    #[test]
    fn every_edge_lands_on_a_whole_device_pixel_at_any_scale() {
        for scale in [1.0, 1.25, 1.5, 1.75, 2.0, 0.25] {
            let g = Grid::new((0.0, 0.0), (scale, scale));
            let r = Rect::new(438.0, 96.6, 680.0, 200.0);
            let s = g.snap(r);
            for e in device(g, s) {
                assert!((e - e.round()).abs() < 1e-9, "{scale}: {e}");
            }
            // Never further than half a device pixel from where it was.
            for (a, b) in device(g, s).iter().zip(device(g, r)) {
                assert!((a - b).abs() <= 0.5 + 1e-9, "{scale}: {a} {b}");
            }
        }
    }

    #[test]
    fn an_offset_origin_is_honoured() {
        let g = Grid::new((10.3, 4.6), (2.0, 2.0));
        let s = g.snap(Rect::new(5.0, 5.0, 10.0, 10.0));
        for e in device(g, s) {
            assert!((e - e.round()).abs() < 1e-9, "{e}");
        }
    }

    #[test]
    fn a_hairline_stays_one_pixel_and_a_thinner_one_is_left_alone() {
        let g = Grid::new((0.0, 0.0), (1.0, 1.0));
        // A 1 px divider centred at 150.6.
        let s = g.snap(Rect::new(20.0, 150.1, 300.0, 1.0));
        assert_eq!((s.y, s.h), (150.0, 1.0));
        let thin = Rect::new(20.0, 150.1, 300.0, 0.5);
        assert_eq!(g.snap(thin), Rect::new(20.0, 150.1, 300.0, 0.5));
    }

    #[test]
    fn a_scaled_card_is_snapped_after_its_scale() {
        let g = Grid::new((0.0, 0.0), (1.0, 1.0));
        let s = g.snap_scaled(Rect::new(286.0, 160.0, 248.0, 140.0), 1.03);
        for e in device(g, s) {
            assert!((e - e.round()).abs() < 1e-9, "{e}");
        }
        assert!((s.w - 248.0 * 1.03).abs() <= 1.0);
    }
}
