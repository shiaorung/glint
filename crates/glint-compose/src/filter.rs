//! Resampling a layer's picture with the output's downscale filter.
//! The CPU compositor samples with this; `d3d11.hlsl` carries the same formulas,
//! constant for constant.
//!
//! Bilinear is the texture unit's own four-pixel blend, as the compositor always
//! drew. Bicubic and Lanczos widen their kernel by the footprint when a picture is
//! drawn smaller (an output pixel covering 1.33 source pixels reads a kernel 1.33
//! times as wide), so a downscale is filtered rather than skipped over. Area weighs
//! each source pixel by how much of it the output pixel covers. Every filter but
//! bilinear works on premultiplied color, so transparent pixels lend no color to
//! their neighbours, and is clamped back into range after its negative lobes.

use glint_core::config::ScaleFilter;
use glint_core::media::Bgra;

/// The most source pixels read on each axis for one output pixel: a footprint wider
/// than this allows is filtered as if it were the widest that fits, so a far
/// downscale costs at most `MAX_TAPS²` reads a pixel. The shader's loops share it.
pub const MAX_TAPS: u32 = 12;

/// How far from the sample point, in source pixels, `filter` reads at a footprint
/// of `scale` source pixels per output pixel (before the cap).
fn reach(filter: ScaleFilter, scale: f32) -> f32 {
    match filter {
        ScaleFilter::Bilinear => 1.0,
        ScaleFilter::Bicubic => 2.0 * scale.max(1.0),
        ScaleFilter::Lanczos => 3.0 * scale.max(1.0),
        ScaleFilter::Area => scale / 2.0 + 0.5,
    }
}

/// The footprint `filter` reads at, for `scale` source pixels per output pixel: the
/// scale itself, narrowed until the reads on an axis fit in [`MAX_TAPS`].
pub fn footprint(filter: ScaleFilter, scale: f32) -> f32 {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    // Reads span `2 * reach`, so at most `floor(2 * reach) + 1` pixel centers.
    let widest = (MAX_TAPS - 1) as f32 / 2.0;
    match filter {
        ScaleFilter::Bilinear => scale,
        ScaleFilter::Bicubic => scale.min(widest / 2.0),
        ScaleFilter::Lanczos => scale.min(widest / 3.0),
        ScaleFilter::Area => scale.min(2.0 * widest - 1.0),
    }
}

/// Catmull-Rom: the cubic through the neighbours' values with their slopes.
fn catmull_rom(x: f32) -> f32 {
    let x = x.abs();
    if x < 1.0 {
        (1.5 * x - 2.5) * x * x + 1.0
    } else if x < 2.0 {
        ((-0.5 * x + 2.5) * x - 4.0) * x + 2.0
    } else {
        0.0
    }
}

/// Lanczos with three lobes: `sinc(x) * sinc(x / 3)`.
fn lanczos3(x: f32) -> f32 {
    let x = x.abs();
    if x < 1e-5 {
        1.0
    } else if x < 3.0 {
        let px = std::f32::consts::PI * x;
        3.0 * px.sin() * (px / 3.0).sin() / (px * px)
    } else {
        0.0
    }
}

/// The weight of a source pixel whose center is `d` source pixels from the sample
/// point, at footprint `s` (from [`footprint`]). Not normalized.
pub fn weight(filter: ScaleFilter, d: f32, s: f32) -> f32 {
    match filter {
        ScaleFilter::Bilinear => (1.0 - d.abs()).max(0.0),
        ScaleFilter::Bicubic => catmull_rom(d / s.max(1.0)),
        ScaleFilter::Lanczos => lanczos3(d / s.max(1.0)),
        // The overlap of the output pixel's span with the source pixel's.
        ScaleFilter::Area => ((s / 2.0).min(d + 0.5) - (-s / 2.0).max(d - 0.5)).max(0.0),
    }
}

/// The source pixels (by index, first and last) whose centers lie within the
/// filter's reach of `x`, a coordinate in source pixels (centers at `.5`).
pub fn taps(filter: ScaleFilter, x: f32, s: f32) -> (i32, i32) {
    let r = reach(filter, s);
    let first = (x - r - 0.5).ceil() as i32;
    let last = (x + r - 0.5).floor() as i32;
    (first, last.min(first + MAX_TAPS as i32 - 1))
}

/// The pixel at `(x, y)` in source pixel coordinates (centers at `.5`), filtered
/// with `filter` at `scale` source pixels per output pixel on each axis, clamped to
/// the edge, as straight `[b, g, r, a]` floats from 0 to 1.
pub fn sample(image: &Bgra, filter: ScaleFilter, x: f32, y: f32, scale: (f32, f32)) -> [f32; 4] {
    if filter == ScaleFilter::Bilinear {
        return bilinear(image, x, y);
    }
    let (w, h) = (image.width.max(1) as i32, image.height.max(1) as i32);
    let (sx, sy) = (footprint(filter, scale.0), footprint(filter, scale.1));
    let (x0, x1) = taps(filter, x, sx);
    let (y0, y1) = taps(filter, y, sy);
    let at = |i: i32, j: i32| {
        let (i, j) = (i.clamp(0, w - 1), j.clamp(0, h - 1));
        let k = ((j * w + i) * 4) as usize;
        let p = image.data.get(k..k + 4).unwrap_or(&[0, 0, 0, 255]);
        [p[0], p[1], p[2], p[3]].map(|c| f32::from(c) / 255.0)
    };
    // Premultiplied sums, then back to straight color.
    let (mut sum, mut total) = ([0.0f32; 4], 0.0f32);
    for j in y0..=y1 {
        let wy = weight(filter, j as f32 + 0.5 - y, sy);
        if wy == 0.0 {
            continue;
        }
        for i in x0..=x1 {
            let wxy = weight(filter, i as f32 + 0.5 - x, sx) * wy;
            if wxy == 0.0 {
                continue;
            }
            let p = at(i, j);
            for c in 0..3 {
                sum[c] += wxy * p[c] * p[3];
            }
            sum[3] += wxy * p[3];
            total += wxy;
        }
    }
    straight(sum, total)
}

/// Normalized premultiplied sums as straight color, clamped into range.
fn straight(sum: [f32; 4], total: f32) -> [f32; 4] {
    if total.abs() < 1e-6 {
        return [0.0; 4];
    }
    let alpha = (sum[3] / total).clamp(0.0, 1.0);
    if alpha < 1e-6 {
        return [0.0; 4];
    }
    let mut out = [0.0, 0.0, 0.0, alpha];
    for c in 0..3 {
        out[c] = (sum[c] / sum[3]).clamp(0.0, 1.0);
    }
    out
}

/// The texture unit's bilinear blend of the four nearest pixels, clamped to the
/// edge, straight color, as the GPU's linear sampler.
pub fn bilinear(image: &Bgra, x: f32, y: f32) -> [f32; 4] {
    let (w, h) = (image.width.max(1), image.height.max(1));
    let fx = (x - 0.5).clamp(0.0, (w - 1) as f32);
    let fy = (y - 0.5).clamp(0.0, (h - 1) as f32);
    let (x0, y0) = (fx.floor() as u32, fy.floor() as u32);
    let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
    let (tx, ty) = (fx - x0 as f32, fy - y0 as f32);
    let at = |x: u32, y: u32| {
        let i = ((y * w + x) * 4) as usize;
        let p = image.data.get(i..i + 4).unwrap_or(&[0, 0, 0, 255]);
        [p[0], p[1], p[2], p[3]].map(|c| f32::from(c) / 255.0)
    };
    let (a, b, c, d) = (at(x0, y0), at(x1, y0), at(x0, y1), at(x1, y1));
    let mut out = [0.0; 4];
    for i in 0..4 {
        let top = a[i] + (b[i] - a[i]) * tx;
        let bottom = c[i] + (d[i] - c[i]) * tx;
        out[i] = top + (bottom - top) * ty;
    }
    out
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    const FILTERS: [ScaleFilter; 3] = [
        ScaleFilter::Bicubic,
        ScaleFilter::Lanczos,
        ScaleFilter::Area,
    ];

    fn image(w: u32, h: u32, px: impl Fn(u32, u32) -> [u8; 4]) -> Bgra {
        let mut data = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                data.extend_from_slice(&px(x, y));
            }
        }
        Bgra {
            width: w,
            height: h,
            data: Arc::from(data),
        }
    }

    fn gray(v: u8) -> [u8; 4] {
        [v, v, v, 255]
    }

    #[test]
    fn at_its_own_size_every_filter_gives_each_pixel_back() {
        let picture = image(9, 7, |x, y| gray((x * 25 + y * 3) as u8));
        for filter in ScaleFilter::ALL {
            for (x, y) in [(0, 0), (4, 3), (8, 6), (3, 6)] {
                let got = sample(&picture, filter, x as f32 + 0.5, y as f32 + 0.5, (1.0, 1.0));
                let want = f32::from((x * 25 + y * 3) as u8) / 255.0;
                assert!((got[0] - want).abs() < 1e-5, "{filter:?} {x},{y}: {got:?}");
                assert_eq!(got[3], 1.0);
            }
        }
    }

    #[test]
    fn a_flat_picture_stays_flat_at_any_scale() {
        let picture = image(16, 16, |_, _| gray(200));
        for filter in ScaleFilter::ALL {
            for scale in [0.5, 1.0, 1.333, 2.0, 3.0, 8.0] {
                let got = sample(&picture, filter, 7.3, 9.1, (scale, scale));
                assert!(
                    (got[0] - 200.0 / 255.0).abs() < 1e-4,
                    "{filter:?} at {scale}"
                );
            }
        }
    }

    #[test]
    fn halving_a_one_pixel_checkerboard_gives_gray_where_bilinear_shimmers() {
        // Output pixel centers fall on source pixel corners at 2:1, but shifted a
        // quarter pixel, bilinear reads mostly one color; the wide filters average.
        let board = image(16, 16, |x, y| gray(if (x + y) % 2 == 0 { 255 } else { 0 }));
        let half = 0.5;
        for filter in FILTERS {
            let got = sample(&board, filter, 8.0 + 0.25, 8.0 + 0.25, (2.0, 2.0));
            assert!((got[0] - half).abs() < 0.08, "{filter:?}: {got:?}");
        }
        let got = bilinear(&board, 8.25, 8.25);
        assert!((got[0] - half).abs() > 0.1, "{got:?}");
    }

    #[test]
    fn area_is_the_mean_of_what_it_covers() {
        // Two by two blocks of 0, 60, 120, 180 averaged at 2:1 from their middle.
        let picture = image(4, 4, |x, y| gray((60 * ((x / 2) + 2 * (y / 2))) as u8));
        let got = sample(&picture, ScaleFilter::Area, 1.0, 1.0, (2.0, 2.0));
        assert!((got[0] - 0.0).abs() < 1e-5, "{got:?}");
        // Straddling all four blocks equally.
        let got = sample(&picture, ScaleFilter::Area, 2.0, 2.0, (2.0, 2.0));
        assert!((got[0] - 90.0 / 255.0).abs() < 1e-4, "{got:?}");
    }

    #[test]
    fn transparent_pixels_lend_no_color() {
        // Red, opaque, beside green at no alpha: the edge fades, never greens.
        let picture = image(8, 1, |x, _| {
            if x < 4 {
                [0, 0, 255, 255]
            } else {
                [0, 255, 0, 0]
            }
        });
        for filter in FILTERS {
            let got = sample(&picture, filter, 4.0, 0.5, (2.0, 1.0));
            assert!(got[1] < 1e-4, "{filter:?}: {got:?}");
            assert!(got[3] > 0.2 && got[3] < 0.8, "{filter:?}: {got:?}");
        }
    }

    #[test]
    fn ringing_is_clamped_into_range() {
        let edge = image(12, 1, |x, _| gray(if x < 6 { 0 } else { 255 }));
        for filter in [ScaleFilter::Bicubic, ScaleFilter::Lanczos] {
            for x in 0..24 {
                let got = sample(&edge, filter, x as f32 * 0.5, 0.5, (1.0, 1.0));
                assert!(
                    got.iter().all(|c| (0.0..=1.0).contains(c)),
                    "{filter:?} {x}"
                );
            }
        }
    }

    #[test]
    fn a_far_downscale_reads_at_most_the_cap() {
        for filter in ScaleFilter::ALL {
            for scale in [1.0, 2.0, 4.0, 20.0] {
                let s = footprint(filter, scale);
                let (first, last) = taps(filter, 50.37, s);
                assert!(last - first < MAX_TAPS as i32, "{filter:?} at {scale}");
                assert!(s <= scale);
            }
        }
        // 1440p into 1080p is filtered at its true footprint by each.
        for filter in ScaleFilter::ALL {
            assert_eq!(footprint(filter, 4.0 / 3.0), 4.0 / 3.0, "{filter:?}");
        }
    }
}
