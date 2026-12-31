//! The intro's parts, lit pixel by pixel as [`welcome`] lights them:
//! `glass.wgsl` kinds 12 to 17 do the same sums. Always the night's colors.

use glint_core::tokens::{Theme, Tokens};
use tiny_skia::{Pixmap, Transform};

use super::{blend, each_pixel, to_linear_lut, to_srgb_lut, to_srgb_u8};
use crate::blend::cover;
use crate::scene::{Field, IntroPart, Rect};
use crate::welcome::{self, LineLook};

/// How many pixels apart the northern lights are lit.
const AURORA_STEP: i64 = 3;

/// Draws `part` at `opacity`.
pub(super) fn draw(
    pixmap: &mut Pixmap,
    tokens: &Tokens,
    transform: Transform,
    part: &IntroPart,
    opacity: f64,
) {
    if opacity <= 0.0 {
        return;
    }
    let i = &tokens.motion.intro;
    let night = tokens.palette(Theme::Dark).bg;
    let lit = Lit {
        night: welcome::srgb(night),
        ground: crate::blend::luminance(night),
        colors: welcome::ink_colors(tokens),
        stops: i.ink_stops,
        thread: i.thread,
        transform,
        scale: f64::from(transform.sx.abs().max(1e-3)),
        size: (i64::from(pixmap.width()), i64::from(pixmap.height())),
    };
    let (xs, ys) = lit.span(&lit.device(&part.bounds()));
    match part {
        IntroPart::Aurora(look) => aurora(pixmap, look, (xs, ys), opacity),
        IntroPart::Ground(look) => {
            let flat = linear(lit.night);
            each_pixel(pixmap, xs, ys, |at, px| {
                // Laid down as one, so a fade takes it with all that is over it.
                let (s, n) = (look.strength, look.night * (1.0 - look.strength));
                let c = linear(welcome::ground(lit.logical(at), look, i, night));
                let share = (s / (s + n).max(1e-9)) as f32;
                let whole = [0, 1, 2].map(|k| flat[k] + (c[k] - flat[k]) * share);
                blend(px, whole, ((s + n) * opacity) as f32);
            });
        }
        IntroPart::Mark(look) => each_pixel(pixmap, xs, ys, |at, px| {
            let p = lit.logical(at);
            let (a, band) = welcome::mark(p, look, lit.scale);
            if a > 0.0 {
                let ink = welcome::ink_down(p.1, look.down, &lit.stops, &lit.colors);
                lit.over(px, ink, a * opacity);
            }
            if band > 0.0 {
                lit.over(px, [1.0; 3], band * opacity);
            }
        }),
        IntroPart::Line { rect, field, look } => each_pixel(pixmap, xs, ys, |at, px| {
            let p = lit.logical(at);
            let Some(texel) = texel(field, rect, p) else {
                return;
            };
            let a = line(texel, look, lit.scale);
            if a > 0.0 {
                let ink = welcome::line_ink(p, &look.ink, &lit.thread, &lit.stops, &lit.colors);
                lit.over(px, ink, a * opacity);
            }
        }),
        IntroPart::Greeting { rect, field, look } => each_pixel(pixmap, xs, ys, |at, px| {
            let p = lit.logical(at);
            let Some([c, ..]) = texel(field, rect, p) else {
                return;
            };
            let (a, band) = welcome::greeting(f64::from(c) / 255.0, p, look);
            if a > 0.0 {
                let across = (p.0 - look.ink.0) / look.ink.1.max(1e-9);
                let ink = welcome::ink_at(across, &lit.stops, &lit.colors);
                lit.over(px, ink, a * opacity);
            }
            if band > 0.0 {
                lit.over(px, [1.0; 3], band * opacity);
            }
        }),
        IntroPart::Outline(look) => each_pixel(pixmap, xs, ys, |at, px| {
            let p = lit.logical(at);
            let a = welcome::outline(p, look, lit.scale);
            if a > 0.0 {
                let ink = welcome::ink_down(p.1, look.down, &lit.stops, &lit.colors);
                lit.over(px, ink, a * opacity);
            }
        }),
        IntroPart::Light(l) => each_pixel(pixmap, xs, ys, |at, px| {
            let v = welcome::light(lit.logical(at), l.at, l.radius) * l.strength * opacity;
            if v > 0.0 {
                add(px, l.color, v, lit.night);
            }
        }),
    }
}

/// The northern lights over the pixels `xs` by `ys`.
fn aurora(
    pixmap: &mut Pixmap,
    look: &crate::aurora::Aurora,
    (xs, ys): ((i64, i64), (i64, i64)),
    opacity: f64,
) {
    // Its veils have no fine detail but their rays: lit once every few pixels
    // and spread smoothly, which keeps goldens quick.
    let (w, h) = (xs.1 - xs.0, ys.1 - ys.0);
    let (cols, rows) = (w / AURORA_STEP + 2, h / AURORA_STEP + 2);
    let sky = look.lit();
    let mut seen = vec![[0.0_f32; 3]; (cols * rows).max(0) as usize];
    let n = cols.max(1) as usize;
    super::par_rows(&mut seen, n, n * rows.max(0) as usize * 512, |y, line| {
        for (x, c) in line.iter_mut().enumerate() {
            let at = |i: usize, all: i64| (i as i64 * AURORA_STEP) as f32 / all.max(1) as f32;
            *c = sky.at(at(x, w), at(y, h));
        }
    });
    each_pixel(pixmap, xs, ys, |(px, py), out| {
        let step = AURORA_STEP as f64;
        let (x, y) = ((px - xs.0 as f64) / step, (py - ys.0 as f64) / step);
        let (i, j) = (x.floor() as usize, y.floor() as usize);
        let (fx, fy) = (x.fract() as f32, y.fract() as f32);
        let of = |x: usize, y: usize| seen.get(y * n + x).copied().unwrap_or_default();
        let mix = |a: [f32; 3], b: [f32; 3], t: f32| [0, 1, 2].map(|k| a[k] + (b[k] - a[k]) * t);
        let top = mix(of(i, j), of(i + 1, j), fx);
        let bottom = mix(of(i, j + 1), of(i + 1, j + 1), fx);
        blend(out, mix(top, bottom, fy), opacity as f32);
    });
}

/// A line's cover where its field reads `texel`: over the letters it adds only what
/// they lack.
fn line(texel: [u8; 4], look: &LineLook, scale: f64) -> f64 {
    let a = welcome::line(
        welcome::path_texel(texel, look.total, look.reach),
        look,
        scale,
    );
    welcome::over_letters(a, f64::from(texel[0]) / 255.0 * look.under)
}

/// The field's pixel under `p` (logical px), if `p` is over it.
fn texel(field: &Field, rect: &Rect, p: (f64, f64)) -> Option<[u8; 4]> {
    let (u, v) = ((p.0 - rect.x) / rect.w, (p.1 - rect.y) / rect.h);
    ((0.0..1.0).contains(&u) && (0.0..1.0).contains(&v)).then(|| {
        field.texel(
            (u * f64::from(field.width)) as i64,
            (v * f64::from(field.height)) as i64,
        )
    })
}

/// What the intro's parts are lit with, and how stage px map to the pixmap's.
struct Lit {
    night: [f64; 3],
    /// What its light lies on: faint light is laid down to read as in sRGB, as the
    /// preview laid it.
    ground: f64,
    colors: [[f64; 3]; 4],
    stops: [f64; 4],
    thread: [f64; 2],
    transform: Transform,
    scale: f64,
    size: (i64, i64),
}

impl Lit {
    /// `c` (sRGB) over `px` at `a`, laid down to read as in sRGB.
    fn over(&self, px: &mut [u8; 4], c: [f64; 3], a: f64) {
        let lin = linear(c);
        let luma =
            0.2126 * f64::from(lin[0]) + 0.7152 * f64::from(lin[1]) + 0.0722 * f64::from(lin[2]);
        blend(px, lin, cover(a.clamp(0.0, 1.0), luma, self.ground) as f32);
    }

    fn point(&self, p: (f64, f64)) -> (f64, f64) {
        let t = self.transform;
        (
            p.0 * f64::from(t.sx) + f64::from(t.tx),
            p.1 * f64::from(t.sy) + f64::from(t.ty),
        )
    }

    /// A device pixel's centre in stage px.
    fn logical(&self, (fx, fy): (f64, f64)) -> (f64, f64) {
        let t = self.transform;
        (
            (fx - f64::from(t.tx)) / f64::from(t.sx),
            (fy - f64::from(t.ty)) / f64::from(t.sy),
        )
    }

    fn device(&self, r: &Rect) -> Rect {
        let (x, y) = self.point((r.x, r.y));
        Rect::new(x, y, r.w * self.scale, r.h * self.scale)
    }

    /// The pixmap's pixels `r` (device px) covers, across and down.
    fn span(&self, r: &Rect) -> ((i64, i64), (i64, i64)) {
        let (pw, ph) = self.size;
        (
            (
                (r.x.floor() as i64).clamp(0, pw),
                ((r.x + r.w).ceil() as i64).clamp(0, pw),
            ),
            (
                (r.y.floor() as i64).clamp(0, ph),
                ((r.y + r.h).ceil() as i64).clamp(0, ph),
            ),
        )
    }
}

/// An sRGB color (0 to 1) in linear light.
fn linear(c: [f64; 3]) -> [f32; 3] {
    c.map(|v| glint_core::srgb::decode(v) as f32)
}

/// Light `c` (sRGB) laid on at `v`: as much light as it adds to the `night` in sRGB,
/// whatever it lies on, as the window adds it.
fn add(px: &mut [u8; 4], c: [f64; 3], v: f64, night: [f64; 3]) {
    let lit = linear([0, 1, 2].map(|k| (night[k] + c[k] * v).min(1.0)));
    let (night, under) = (linear(night), to_linear_lut());
    for ch in 0..3 {
        let sum = under[usize::from(px[ch])] + lit[ch] - night[ch];
        px[ch] = to_srgb_u8(to_srgb_lut(), sum.min(1.0));
    }
}
