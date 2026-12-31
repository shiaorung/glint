//! The intro's drawing: the mark written by a streak of light, the
//! greeting written in Great Vibes, its last stroke carried on to the Island, the
//! Island's outline, and the ground they lie on.
//!
//! Geometry is laid out per window ([`Stage`]); the greeting's letters and the lines'
//! paths become fields once per size ([`fields`]); and each pixel's light is a
//! function of them here ([`ground`], [`mark`], [`line`], [`greeting`], [`outline`],
//! [`light`]), which the CPU raster calls and `glass.wgsl` (kinds 12 to 17) repeats,
//! so the two match.
//!
//! The greeting is drawn from the face's outlines at plain advances, as the approved
//! preview set it. Its last letter's last stroke is traced from the letters
//! themselves (the centre of its ink, row by row), so the line that carries it on
//! leaves on its heading and its curve, at its width, wherever the letters fall.

use std::cell::RefCell;
use std::f64::consts::{FRAC_PI_2, TAU};
use std::sync::{Arc, OnceLock};

use glint_core::tokens::{Color, IntroMotion};
use serde::Serialize;
use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, Transform};

use crate::identity;
use crate::scene::{Field, Rect};

/// Great Vibes (SIL OFL 1.1, `fonts/OFL-GreatVibes.txt`): the greeting's script.
const FONT: &[u8] = include_bytes!("../fonts/GreatVibes-Regular.ttf");

/// The size the letters are measured at, px per em: the size the greeting was
/// approved at, so its last stroke is traced as the preview traced it.
const REF: f64 = 100.0;

/// The mark's point that sits on the window's middle, a share of its side: its
/// middle to the eye (the glint weighs on its upper right).
const MIDDLE: (f64, f64) = (0.48, 0.5);

/// The greeting's baseline sits this far (px at [`REF`]) below where it would centre
/// its capitals on the window's middle: script's capitals swash above them.
const DROP: f64 = 6.0;

/// The streak leaves its source this share of the way across toward the ring, and
/// arrives along the ring's own way over this share of the distance: it turns the
/// ring's way all along, winding into it rather than bending against it.
const STREAK_PULL: (f64, f64, f64) = (0.55, 0.05, 0.45);

/// It runs this far (px) on into the ring, so their soft edges overlap rather than
/// leave a seam across the stroke where they meet.
const STREAK_INTO: f64 = 2.0;

/// The last stroke carried on past the letter, px at [`REF`]: its curve eases
/// straight over the first of these, and it runs on for the second.
const CARRY: (f64, usize) = (60.0, 90);

/// How far past the carried part the stroke is followed to find where it is clear
/// of the word, px.
const BESIDE_REACH: u32 = 300;

/// Then it bends up to the Island's left end, arriving from this far (px) below it,
/// leaving on its own heading over this share of the distance.
const ARRIVE: (f64, f64) = (230.0, 0.35);

/// The struck light's band: the slanted line it lies along runs this far (px)
/// across over the mark's side and the margins above and below, on the mark and on
/// the greeting.
const BAND_LEAN: (f64, f64) = (120.0, 100.0);

/// The band's half widths (px, a Gaussian's `1/e` reach) on the mark and on the
/// greeting, and the soft blur over both.
const BAND_WIDTH: (f64, f64, f64) = (10.0, 12.0, 3.0);

/// How far a box filter spreads an edge, as a Gaussian's standard deviation (px):
/// a sharp edge's anti-aliasing.
pub const EDGE: f64 = 0.4;

/// The ground's lights fall off as `exp(-FALL d²)` toward their edge, where they
/// reach none.
const FALL: f64 = 3.2;

/// The ground's vignette reaches its darkest this far out, in half the window's
/// width and height each way: past its corners, so they are dark but not black.
const VIGNETTE_SPAN: f64 = 1.69;

// ---- the letters --------------------------------------------------------------

/// The greeting's letters as measured once at [`REF`] px: where their ink lies, the
/// pen's height along them, and the last letter's last stroke. Px at `REF` from the
/// greeting's anchor (the middle of its advance, on the baseline), y down.
#[derive(Debug)]
pub struct Letters {
    outline: tiny_skia::Path,
    /// The capitals' height above the baseline.
    cap: f64,
    /// The ink's box: left, top, right, bottom.
    ink: (f64, f64, f64, f64),
    /// Per column from the ink's left: the pen's height, from the baseline.
    pen_y: Vec<f64>,
    /// The last stroke's centreline, the letter's own part first (its tip last of
    /// it), then carried on.
    stroke: Vec<(f64, f64)>,
    /// How many of `stroke`'s points are the letter's own.
    own: usize,
    /// Where the pen comes to rest: in the last letter's last stroke.
    pen_end: (f64, f64),
    /// Its heading where the carried part ends, radians.
    heading: f64,
    /// Its ink across where it ends, px.
    width: f64,
    /// Past the tip, px: how far it runs beside the word, and where it is clear of it.
    beside: f64,
    clear: f64,
}

/// The greeting measured (once).
pub fn letters() -> &'static Letters {
    static LETTERS: OnceLock<Letters> = OnceLock::new();
    LETTERS.get_or_init(|| measure(crate::strings::WELCOME_BACK))
}

/// The face, parsed.
fn face() -> ttf_parser::Face<'static> {
    // The face is embedded and known good: a failure here is a broken build.
    ttf_parser::Face::parse(FONT, 0).unwrap_or_else(|e| panic!("Great Vibes: {e}"))
}

/// A glyph's outline, into a path.
struct Outline<'a> {
    path: &'a mut PathBuilder,
    k: f32,
    x: f32,
}

impl ttf_parser::OutlineBuilder for Outline<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        self.path.move_to(self.x + x * self.k, -y * self.k);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.path.line_to(self.x + x * self.k, -y * self.k);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let k = self.k;
        self.path
            .quad_to(self.x + x1 * k, -y1 * k, self.x + x * k, -y * k);
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let k = self.k;
        self.path.cubic_to(
            self.x + x1 * k,
            -y1 * k,
            self.x + x2 * k,
            -y2 * k,
            self.x + x * k,
            -y * k,
        );
    }
    fn close(&mut self) {
        self.path.close();
    }
}

/// `text` set at [`REF`] px at plain advances, its anchor at the origin, and its
/// capitals' height.
fn set(text: &str) -> (tiny_skia::Path, f64) {
    let face = face();
    let k = (REF / f64::from(face.units_per_em())) as f32;
    let glyphs: Vec<_> = text.chars().filter_map(|c| face.glyph_index(c)).collect();
    let advance: f32 = glyphs
        .iter()
        .map(|g| f32::from(face.glyph_hor_advance(*g).unwrap_or(0)) * k)
        .sum();
    let mut path = PathBuilder::new();
    let mut x = -advance / 2.0;
    for g in &glyphs {
        face.outline_glyph(
            *g,
            &mut Outline {
                path: &mut path,
                k,
                x,
            },
        );
        x += f32::from(face.glyph_hor_advance(*g).unwrap_or(0)) * k;
    }
    let cap = face
        .glyph_index('W')
        .and_then(|g| face.glyph_bounding_box(g))
        .map_or(REF * 0.7, |b| f64::from(b.y_max) * f64::from(k));
    let path = path
        .finish()
        .unwrap_or_else(|| panic!("the greeting has no outline"));
    (path, cap)
}

/// `path` filled at `transform` into a `w` by `h` cover, 0 to 255 per pixel.
fn cover_of(path: &tiny_skia::Path, (w, h): (u32, u32), transform: Transform) -> Vec<u8> {
    let Some(mut pixmap) = Pixmap::new(w.max(1), h.max(1)) else {
        return vec![0; (w.max(1) * h.max(1)) as usize];
    };
    let mut paint = Paint::default();
    paint.set_color_rgba8(255, 255, 255, 255);
    paint.anti_alias = true;
    pixmap.fill_path(path, &paint, FillRule::Winding, transform, None);
    pixmap
        .data()
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| p[3])
        .collect()
}

/// A cover image: its pixels and size.
struct Cover {
    px: Vec<u8>,
    w: usize,
    h: usize,
}

impl Cover {
    fn at(&self, x: i64, y: i64) -> f64 {
        if x < 0 || y < 0 || x as usize >= self.w || y as usize >= self.h {
            return 0.0;
        }
        f64::from(self.px[y as usize * self.w + x as usize])
    }

    /// Mixed from the four nearest pixels (pixel `i` spans `i` to `i + 1`).
    fn sample(&self, x: f64, y: f64) -> f64 {
        let (x0, y0) = (x.floor(), y.floor());
        let (fx, fy) = (x - x0, y - y0);
        let (x0, y0) = (x0 as i64, y0 as i64);
        self.at(x0, y0) * (1.0 - fx) * (1.0 - fy)
            + self.at(x0 + 1, y0) * fx * (1.0 - fy)
            + self.at(x0, y0 + 1) * (1.0 - fx) * fy
            + self.at(x0 + 1, y0 + 1) * fx * fy
    }

    /// Ink across a stroke at `p`, along the normal `n`: its cover summed, px.
    fn across(&self, p: (f64, f64), n: (f64, f64)) -> f64 {
        (-80..=80)
            .map(|k| {
                let t = f64::from(k) / 10.0;
                self.sample(p.0 + n.0 * t, p.1 + n.1 * t) / 255.0 * 0.1
            })
            .sum()
    }
}

/// Measures `text`: its ink, the pen's height along it, and its last stroke.
fn measure(text: &str) -> Letters {
    let (outline, cap) = set(text);
    let b = outline.bounds();
    let pad = 4.0;
    let origin = (pad - f64::from(b.left()), pad - f64::from(b.top()));
    let (w, h) = (
        (f64::from(b.width()) + 2.0 * pad).ceil() as usize,
        (f64::from(b.height()) + 2.0 * pad).ceil() as usize,
    );
    let c = Cover {
        px: cover_of(
            &outline,
            (w as u32, h as u32),
            Transform::from_translate(origin.0 as f32, origin.1 as f32),
        ),
        w,
        h,
    };
    // Where the ink is in each column, so the pen rides along the strokes.
    let mean: Vec<Option<f64>> = (0..w)
        .map(|x| {
            let (mut tot, mut ys) = (0.0, 0.0);
            for y in 0..h {
                let v = c.at(x as i64, y as i64);
                tot += v;
                ys += (y as f64 + 0.5) * v;
            }
            (tot > 0.0).then(|| ys / tot)
        })
        .collect();
    let first = mean.iter().position(Option::is_some).unwrap_or(0);
    let last = mean.iter().rposition(Option::is_some).unwrap_or(w - 1);
    let ink_y = |x: usize| {
        let (mut sum, mut weights) = (0.0, 0.0);
        for (k, m) in mean
            .iter()
            .enumerate()
            .take((x + 11).min(w))
            .skip(x.saturating_sub(10))
        {
            if let Some(m) = m {
                let wgt = 1.0 / (1.0 + (k as f64 - x as f64).abs());
                sum += m * wgt;
                weights += wgt;
            }
        }
        if weights > 0.0 {
            sum / weights
        } else {
            origin.1 - cap * 0.3
        }
    };
    let pen_y = (first..=last).map(|x| ink_y(x) - origin.1).collect();
    // The last letter's last stroke ends in its last column but one.
    let end = ((last - 1) as f64, ink_y(last - 1));
    let flick = flick(&c, end);
    let (stroke, heading) = carried(&flick);
    let own = flick.len();
    let width = tip_width(&c, &flick);
    let (beside, clear) = beside(&c, end, &stroke, own, heading);
    let shift = |p: &(f64, f64)| (p.0 - origin.0, p.1 - origin.1);
    Letters {
        outline,
        cap,
        ink: (
            first as f64 - origin.0,
            f64::from(b.top()),
            (last + 1) as f64 - origin.0,
            f64::from(b.bottom()),
        ),
        pen_y,
        stroke: stroke.iter().map(shift).collect(),
        own,
        pen_end: shift(&end),
        heading,
        width,
        beside,
        clear,
    }
}

/// The last stroke's centreline, tip last: per row, the centre of its run of ink,
/// from just above `end` down to where it joins the letter's body.
fn flick(c: &Cover, end: (f64, f64)) -> Vec<(f64, f64)> {
    let (ex, ey) = (end.0 as i64, end.1 as i64);
    let mut pts: Vec<(f64, f64)> = Vec::new();
    for y in ey - 2..ey + 16 {
        let xs: Vec<(i64, f64)> = (ex - 14..ex + 4)
            .map(|x| (x, c.at(x, y)))
            .filter(|(_, v)| *v > 20.0)
            .collect();
        let Some(&last) = xs.last() else { continue };
        let mut run = vec![last];
        for &(x, v) in xs.iter().rev().skip(1) {
            if x != run[run.len() - 1].0 - 1 {
                break;
            }
            run.push((x, v));
        }
        // The body's foot: the stroke ends there.
        if run.len() > 5 {
            break;
        }
        let tot: f64 = run.iter().map(|(_, v)| v).sum();
        // The faint tip itself.
        if tot < 200.0 {
            continue;
        }
        let centre = run.iter().map(|(x, v)| (*x as f64 + 0.5) * v).sum::<f64>() / tot;
        // Only the stroke itself: each row's centre within reach of the last.
        let from = pts.last().map_or(end.0, |p| p.0);
        if (centre - from).abs() > 2.5 {
            continue;
        }
        pts.push((centre, y as f64 + 0.5));
    }
    pts.reverse();
    if pts.len() < 5 {
        // Too short to trace: a stub rising from the end.
        pts = (0..5)
            .map(|k| (end.0, end.1 + 4.0 - f64::from(k)))
            .collect();
    }
    pts
}

fn heading(p: (f64, f64), q: (f64, f64)) -> f64 {
    (q.1 - p.1).atan2(q.0 - p.0)
}

fn dist(a: (f64, f64), b: (f64, f64)) -> f64 {
    (b.0 - a.0).hypot(b.1 - a.1)
}

/// The stroke carried on past its tip: on its heading and its curve (from a fit over
/// its last stretch), the curve easing straight. Returns the whole, and its heading
/// at the end.
fn carried(flick: &[(f64, f64)]) -> (Vec<(f64, f64)>, f64) {
    let n = flick.len();
    let tip = heading(flick[n - 4], flick[n - 1]);
    let low = heading(flick[0], flick[3]);
    let length: f64 = flick.windows(2).map(|w| dist(w[0], w[1])).sum();
    let kappa = (tip - low) / (length - 3.0).max(1.0);
    let mut pts = flick.to_vec();
    let (mut x, mut y) = flick[n - 1];
    let mut h = tip;
    for i in 0..CARRY.1 {
        h += kappa * (1.0 - smoothstep(0.0, CARRY.0, i as f64));
        x += h.cos();
        y += h.sin();
        pts.push((x, y));
    }
    (pts, h)
}

/// The stroke's ink across where it ends: the mean over 2 to 6 px back from its
/// tip (the last pixel is its rounded end).
fn tip_width(c: &Cover, flick: &[(f64, f64)]) -> f64 {
    let line = Polyline::new(flick.to_vec());
    let total = line.length();
    (2..=6)
        .map(|k| {
            let (p, t) = line.at(total - f64::from(k));
            c.across(p, (-t.1, t.0))
        })
        .sum::<f64>()
        / 5.0
}

/// How far past the tip the carried stroke runs beside the word (within 10 px of
/// its other ink), and where it is clear of it (40 px). Past its carried part it
/// goes on, as it leaves for the Island, on its heading.
fn beside(
    c: &Cover,
    end: (f64, f64),
    stroke: &[(f64, f64)],
    own: usize,
    heading: f64,
) -> (f64, f64) {
    let last = stroke[stroke.len() - 1];
    let on: Vec<(f64, f64)> = stroke
        .iter()
        .copied()
        .chain((1..=BESIDE_REACH).map(|k| {
            let k = f64::from(k);
            (last.0 + heading.cos() * k, last.1 + heading.sin() * k)
        }))
        .collect();
    let stroke = &on[..];
    let ink: Vec<(f64, f64)> = (0..c.h)
        .flat_map(|y| (0..c.w).map(move |x| (x, y)))
        .filter(|&(x, y)| c.px[y * c.w + x] > 30)
        .map(|(x, y)| (x as f64 + 0.5, y as f64 + 0.5))
        .filter(|q| dist(*q, end) > 6.0)
        .collect();
    let line = Polyline::new(stroke.to_vec());
    let tip = line.cum[own - 1];
    let reach = line.length() - tip;
    let (mut near, mut clear) = (0.0, None);
    let mut k = 1.0;
    while k <= reach {
        let (p, _) = line.at(tip + k);
        let d = ink
            .iter()
            .map(|q| dist(p, *q))
            .fold(f64::INFINITY, f64::min);
        if d < 10.0 {
            near = k;
            clear = None;
        } else if d >= 40.0 && clear.is_none() {
            clear = Some(k);
        }
        k += 1.0;
    }
    (near, clear.unwrap_or(reach).max(near + 1.0))
}

// ---- paths --------------------------------------------------------------------

/// A path as points, and how far along each lies.
#[derive(Clone, Debug, PartialEq)]
pub struct Polyline {
    pts: Vec<(f64, f64)>,
    cum: Vec<f64>,
}

impl Polyline {
    fn new(pts: Vec<(f64, f64)>) -> Self {
        let mut cum = Vec::with_capacity(pts.len());
        let mut d = 0.0;
        for (i, p) in pts.iter().enumerate() {
            if i > 0 {
                d += dist(pts[i - 1], *p);
            }
            cum.push(d);
        }
        Self { pts, cum }
    }

    /// Its length, px.
    pub fn length(&self) -> f64 {
        self.cum.last().copied().unwrap_or(0.0)
    }

    /// The point `s` px along it (clamped to it), and its direction there.
    pub fn at(&self, s: f64) -> ((f64, f64), (f64, f64)) {
        let n = self.pts.len();
        if n < 2 {
            return (self.pts.first().copied().unwrap_or((0.0, 0.0)), (1.0, 0.0));
        }
        let s = s.clamp(0.0, self.length());
        let hi = self.cum.partition_point(|c| *c <= s).clamp(1, n - 1);
        let (a, b) = (self.pts[hi - 1], self.pts[hi]);
        let seg = self.cum[hi] - self.cum[hi - 1];
        let f = if seg > 0.0 {
            (s - self.cum[hi - 1]) / seg
        } else {
            0.0
        };
        let len = dist(a, b).max(1e-9);
        (
            (a.0 + (b.0 - a.0) * f, a.1 + (b.1 - a.1) * f),
            ((b.0 - a.0) / len, (b.1 - a.1) / len),
        )
    }

    /// Its bounds, grown by `pad` each way.
    fn bounds(&self, pad: f64) -> Rect {
        let (mut x0, mut y0, mut x1, mut y1) = (
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        );
        for p in &self.pts {
            x0 = x0.min(p.0);
            y0 = y0.min(p.1);
            x1 = x1.max(p.0);
            y1 = y1.max(p.1);
        }
        Rect::new(x0 - pad, y0 - pad, x1 - x0 + 2.0 * pad, y1 - y0 + 2.0 * pad)
    }
}

/// The cubic from `p0` to `p3` pulled by `p1` and `p2`, as `n` steps.
fn cubic(
    p0: (f64, f64),
    p1: (f64, f64),
    p2: (f64, f64),
    p3: (f64, f64),
    n: usize,
) -> Vec<(f64, f64)> {
    (0..=n)
        .map(|k| {
            let u = k as f64 / n as f64;
            let v = 1.0 - u;
            let (a, b, c, d) = (v * v * v, 3.0 * v * v * u, 3.0 * v * u * u, u * u * u);
            (
                a * p0.0 + b * p1.0 + c * p2.0 + d * p3.0,
                a * p0.1 + b * p1.1 + c * p2.1 + d * p3.1,
            )
        })
        .collect()
}

// ---- the stage ----------------------------------------------------------------

/// The mark laid out: the ring and the glint, px.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Mark {
    /// The ring's centre.
    pub center: (f64, f64),
    /// Its radius.
    pub radius: f64,
    /// Its band's width.
    pub width: f64,
    /// Where it starts after the glint's gap, turns from 12 o'clock clockwise.
    pub start: f64,
    /// How far round it goes, turns.
    pub sweep: f64,
    /// The glint's centre.
    pub glint: (f64, f64),
    /// The glint's half width and half height.
    pub arms: (f64, f64),
    /// How far its sides pull toward its centre.
    pub pinch: f64,
    /// The mark's side.
    pub side: f64,
    /// The window's middle, which the mark is centred on to the eye.
    pub middle: (f64, f64),
}

impl Mark {
    /// The intro's, in a window `size`.
    pub fn intro(i: &IntroMotion, size: (f64, f64)) -> Self {
        let middle = (size.0 / 2.0, size.1 / 2.0);
        Self::centred(i.side * scale(i, size), middle)
    }

    /// The mark `side` px across, centred to the eye on `middle`.
    pub fn centred(side: f64, middle: (f64, f64)) -> Self {
        let origin = (middle.0 - MIDDLE.0 * side, middle.1 - MIDDLE.1 * side);
        let ((cx, cy), radius, width, start, sweep) = identity::ring();
        let ((gx, gy), (ash, al)) = identity::glint_box();
        let at = |x: f64, y: f64| (origin.0 + x * side, origin.1 + y * side);
        Self {
            center: at(cx, cy),
            radius: radius * side,
            width: width * side,
            start,
            sweep,
            glint: at(gx, gy),
            arms: (ash * side, al * side),
            pinch: identity::glint_pinch(),
            side,
            middle,
        }
    }

    /// The point on the ring's centreline `turn` round.
    pub fn on_ring(&self, turn: f64) -> (f64, f64) {
        let a = turn * TAU - FRAC_PI_2;
        (
            self.center.0 + self.radius * a.cos(),
            self.center.1 + self.radius * a.sin(),
        )
    }
}

/// A ring's direction of travel `turn` round, from twelve, clockwise on screen.
fn ring_along(turn: f64) -> (f64, f64) {
    let a = turn * TAU - FRAC_PI_2;
    (-a.sin(), a.cos())
}

/// The intro laid out in a window, logical px.
#[derive(Clone, Debug, PartialEq)]
pub struct Stage {
    /// The window.
    pub size: (f64, f64),
    /// Px here per px of the default window: 1, less where the window is small.
    pub k: f64,
    /// The mark.
    pub mark: Mark,
    /// The streak's path, from beyond the window into the ring.
    pub streak: Polyline,
    /// The greeting's anchor: the middle of its advance, on its baseline.
    pub anchor: (f64, f64),
    /// The greeting's size, px per em.
    pub em: f64,
    /// The last stroke: the letter's own part, carried on, then up to the Island.
    pub lift: Polyline,
    /// Where along `lift` the letter's own part ends (its tip), px.
    pub tip: f64,
    /// The Island.
    pub island: Rect,
}

impl Stage {
    /// The intro laid out in a window `size` with the Island at `island`.
    pub fn new(i: &IntroMotion, size: (f64, f64), island: Rect) -> Self {
        let l = letters();
        let k = scale(i, size);
        let middle = (size.0 / 2.0, size.1 / 2.0);
        let mark = Mark::intro(i, size);
        let streak = streak(i, size, &mark, k);
        let em = i.greeting * k;
        let anchor = (middle.0, middle.1 + (l.cap / 2.0 + DROP) * em / REF);
        let (lift, tip) = lift(l, anchor, em, island, k);
        Self {
            size,
            k,
            mark,
            streak,
            anchor,
            em,
            lift,
            tip,
            island,
        }
    }

    /// A point of the greeting (px at [`REF`] from its anchor) in the window.
    fn place(&self, p: (f64, f64)) -> (f64, f64) {
        let s = self.em / REF;
        (self.anchor.0 + p.0 * s, self.anchor.1 + p.1 * s)
    }

    /// The greeting's ink box across: its left and width.
    pub fn ink_across(&self) -> (f64, f64) {
        let l = letters();
        let s = self.em / REF;
        (self.anchor.0 + l.ink.0 * s, (l.ink.2 - l.ink.0) * s)
    }

    /// The greeting's ink box, down: its top and bottom.
    pub fn ink_down(&self) -> (f64, f64) {
        let l = letters();
        let s = self.em / REF;
        (self.anchor.1 + l.ink.1 * s, self.anchor.1 + l.ink.3 * s)
    }

    /// The baseline.
    pub fn base(&self) -> f64 {
        self.anchor.1
    }

    /// Where the pen is when the writing's front is at `x`: on the ink in that
    /// column, kept within the line, never past its last stroke's end.
    pub fn pen(&self, x: f64) -> (f64, f64) {
        let l = letters();
        let s = self.em / REF;
        let (left, _) = self.ink_across();
        let end = self.place(l.pen_end);
        if x >= end.0 {
            return end;
        }
        let x = x.max(left);
        // Between the columns' heights, so it glides rather than steps.
        let at = ((x - left) / s).max(0.0);
        let n = l.pen_y.len().saturating_sub(1);
        let i = (at.floor() as usize).min(n);
        let f = at - at.floor();
        let y0 = l.pen_y.get(i).copied().unwrap_or(0.0);
        let y1 = l.pen_y.get((i + 1).min(n)).copied().unwrap_or(y0);
        (x, self.anchor.1 + (y0 + (y1 - y0) * f) * s)
    }

    /// Where the pen comes to rest, in the last letter's last stroke.
    pub fn rest(&self) -> (f64, f64) {
        self.place(letters().pen_end)
    }

    /// The last stroke's tip.
    pub fn end(&self) -> (f64, f64) {
        self.lift.at(self.tip).0
    }

    /// The last stroke's ink across, px.
    pub fn stroke_width(&self) -> f64 {
        letters().width * self.em / REF
    }

    /// Past the tip, px: how far the line runs beside the word, and where it is
    /// clear of it.
    pub fn beside(&self) -> (f64, f64) {
        let l = letters();
        let s = self.em / REF;
        (l.beside * s, l.clear * s)
    }

    /// The letter's own share of the greeting's ink across, where its last stroke
    /// ends: its ink's color there.
    pub fn end_across(&self) -> f64 {
        let (left, w) = self.ink_across();
        ((self.place(letters().pen_end).0 - left) / w.max(1e-9)).clamp(0.0, 1.0)
    }

    /// Where the line ends: the Island's left end.
    pub fn island_left(&self) -> (f64, f64) {
        (self.island.x, self.island.y + self.island.h / 2.0)
    }

    /// The greeting's outline in the window, px.
    fn outline_at(&self, scale: f64) -> Transform {
        let s = (self.em / REF * scale) as f32;
        Transform::from_row(
            s,
            0.0,
            0.0,
            s,
            (self.anchor.0 * scale) as f32,
            (self.anchor.1 * scale) as f32,
        )
    }

    /// What tells this stage's fields from another's.
    fn key(&self, scale: f64) -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for v in [
            self.size.0,
            self.size.1,
            self.island.x,
            self.island.y,
            self.island.w,
            self.island.h,
            self.em,
            self.mark.side,
            scale,
        ] {
            for b in v.to_bits().to_le_bytes() {
                h ^= u64::from(b);
                h = h.wrapping_mul(0x0100_0000_01b3);
            }
        }
        h
    }
}

/// Px here per px of the default window, for a window `size`: 1, less where the
/// greeting would take more than its share of the width, or the mark of the height.
pub fn scale(i: &IntroMotion, size: (f64, f64)) -> f64 {
    let l = letters();
    let ink_w = (l.ink.2 - l.ink.0) * i.greeting / REF;
    1.0_f64
        .min(size.0 * i.width / ink_w.max(1.0))
        .min(size.1 * i.height / i.side.max(1.0))
        .max(0.05)
}

/// The streak: from its source beyond the window, over the ring, turning the ring's
/// way all along, into where the ring starts, then on into it.
fn streak(i: &IntroMotion, size: (f64, f64), mark: &Mark, k: f64) -> Polyline {
    let land = mark.on_ring(mark.start);
    let dir = ring_along(mark.start);
    let src = (size.0 * i.streak_from[0], size.1 * i.streak_from[1]);
    let d = dist(src, land);
    let mut pts = cubic(
        src,
        (src.0 + d * STREAK_PULL.0, src.1 + d * STREAK_PULL.1),
        (
            land.0 - dir.0 * d * STREAK_PULL.2,
            land.1 - dir.1 * d * STREAK_PULL.2,
        ),
        land,
        300,
    );
    pts.push((
        land.0 + dir.0 * STREAK_INTO * k,
        land.1 + dir.1 * STREAK_INTO * k,
    ));
    Polyline::new(pts)
}

/// The last stroke laid out: its own part and carried part from the letters, then
/// up to the Island's left end. Returns it and where its tip lies along it.
fn lift(l: &Letters, anchor: (f64, f64), em: f64, island: Rect, k: f64) -> (Polyline, f64) {
    let s = em / REF;
    let place = |p: &(f64, f64)| (anchor.0 + p.0 * s, anchor.1 + p.1 * s);
    let mut pts: Vec<(f64, f64)> = l.stroke.iter().map(place).collect();
    let end = pts[pts.len() - 1];
    let left = (island.x, island.y + island.h / 2.0);
    let d = dist(end, left);
    let rest = cubic(
        end,
        (
            end.0 + l.heading.cos() * d * ARRIVE.1,
            end.1 + l.heading.sin() * d * ARRIVE.1,
        ),
        (left.0, left.1 + ARRIVE.0 * k),
        left,
        300,
    );
    pts.extend(rest.into_iter().skip(1));
    let line = Polyline::new(pts);
    let tip = line.cum[l.own - 1];
    (line, tip)
}

// ---- fields -------------------------------------------------------------------

/// The intro's fields at one size: the greeting's letters with the last stroke's
/// path, and the streak's path. Each pixel holds `[cover, along (high), along (low),
/// across]`: the letters' cover, how far along the path its nearest point lies (a
/// share of the path, 16 bits) and how far it is from it (a share of `reach`; 255
/// for beyond).
#[derive(Clone, Debug, PartialEq)]
pub struct Fields {
    /// The greeting and its last stroke.
    pub greeting: Field,
    /// Where it lies, logical px (on whole physical px).
    pub greeting_rect: Rect,
    /// The streak.
    pub streak: Field,
    /// Where it lies.
    pub streak_rect: Rect,
    /// How far from each path its field reaches, logical px: the last stroke's, the
    /// streak's.
    pub reach: (f64, f64),
}

/// How far a pixel's distance to a path is kept, beyond the path's half width.
const REACH: f64 = 2.0;

/// The fields for `stage` at `scale` physical px per logical px, built once per size
/// and kept (the two latest).
pub fn fields(stage: &Stage, scale: f64) -> Arc<Fields> {
    type Kept = Vec<(u64, Arc<Fields>)>;
    thread_local! {
        static KEPT: RefCell<Kept> = const { RefCell::new(Vec::new()) };
    }
    let key = stage.key(scale);
    if let Some(f) = KEPT.with(|k| {
        k.borrow()
            .iter()
            .find(|(kk, _)| *kk == key)
            .map(|(_, f)| f.clone())
    }) {
        return f;
    }
    let built = Arc::new(build(stage, scale, key));
    KEPT.with(|k| {
        let mut k = k.borrow_mut();
        k.insert(0, (key, built.clone()));
        k.truncate(2);
    });
    built
}

/// A rect on whole physical px: its logical rect, and its physical origin and size.
fn snapped(r: Rect, scale: f64) -> (Rect, (i64, i64), (usize, usize)) {
    let (x0, y0) = ((r.x * scale).floor(), (r.y * scale).floor());
    let (x1, y1) = (((r.x + r.w) * scale).ceil(), ((r.y + r.h) * scale).ceil());
    let (w, h) = ((x1 - x0).max(1.0), (y1 - y0).max(1.0));
    (
        Rect::new(x0 / scale, y0 / scale, w / scale, h / scale),
        (x0 as i64, y0 as i64),
        (w as usize, h as usize),
    )
}

fn build(stage: &Stage, scale: f64, key: u64) -> Fields {
    let l = letters();
    let trail_reach = stage.stroke_width() / 2.0 + REACH;
    let (left, width) = stage.ink_across();
    let (top, bottom) = stage.ink_down();
    let letters_box = Rect::new(left - 2.0, top - 2.0, width + 4.0, bottom - top + 4.0);
    let lift_box = stage.lift.bounds(trail_reach);
    let (rect, origin, (w, h)) = snapped(union(letters_box, lift_box), scale);
    let cover = cover_of(
        &l.outline,
        (w as u32, h as u32),
        stage
            .outline_at(scale)
            .post_translate(-origin.0 as f32, -origin.1 as f32),
    );
    let mut greeting = vec![0u8; w * h * 4];
    for (i, c) in cover.iter().enumerate() {
        greeting[i * 4] = *c;
    }
    lay(
        &mut greeting,
        (origin, (w, h)),
        &stage.lift,
        trail_reach,
        scale,
    );
    let streak_reach = stage.mark.width / 2.0 + REACH;
    let screen = Rect::new(0.0, 0.0, stage.size.0, stage.size.1);
    let streak_box = intersect(stage.streak.bounds(streak_reach), screen);
    let (srect, sorigin, (sw, sh)) = snapped(streak_box, scale);
    let mut streak = vec![0u8; sw * sh * 4];
    lay(
        &mut streak,
        (sorigin, (sw, sh)),
        &stage.streak,
        streak_reach,
        scale,
    );
    Fields {
        greeting: Field {
            key: key ^ 0x9e37_79b9_7f4a_7c15,
            width: w as u32,
            height: h as u32,
            rgba: greeting.into(),
        },
        greeting_rect: rect,
        streak: Field {
            key: key ^ 0x6a09_e667_f3bc_c908,
            width: sw as u32,
            height: sh as u32,
            rgba: streak.into(),
        },
        streak_rect: srect,
        reach: (trail_reach, streak_reach),
    }
}

fn union(a: Rect, b: Rect) -> Rect {
    let (x0, y0) = (a.x.min(b.x), a.y.min(b.y));
    let (x1, y1) = ((a.x + a.w).max(b.x + b.w), (a.y + a.h).max(b.y + b.h));
    Rect::new(x0, y0, x1 - x0, y1 - y0)
}

fn intersect(a: Rect, b: Rect) -> Rect {
    let (x0, y0) = (a.x.max(b.x), a.y.max(b.y));
    let (x1, y1) = ((a.x + a.w).min(b.x + b.w), (a.y + a.h).min(b.y + b.h));
    Rect::new(x0, y0, (x1 - x0).max(1.0), (y1 - y0).max(1.0))
}

/// Lays `path`'s field into `rgba` (physical px from `origin`, `w` by `h`): for each
/// pixel within `reach` (logical px), how far along its nearest point lies and how
/// far it is.
fn lay(
    rgba: &mut [u8],
    (origin, (w, h)): ((i64, i64), (usize, usize)),
    path: &Polyline,
    reach: f64,
    scale: f64,
) {
    let total = path.length().max(1e-9);
    let r = reach * scale;
    let mut best = vec![f64::INFINITY; w * h];
    let mut along = vec![0.0f64; w * h];
    for (i, seg) in path.pts.windows(2).enumerate() {
        let a = (seg[0].0 * scale, seg[0].1 * scale);
        let b = (seg[1].0 * scale, seg[1].1 * scale);
        let ab = (b.0 - a.0, b.1 - a.1);
        let len2 = ab.0 * ab.0 + ab.1 * ab.1;
        let x0 = ((a.0.min(b.0) - r).floor() as i64 - origin.0).max(0);
        let x1 = ((a.0.max(b.0) + r).ceil() as i64 - origin.0).min(w as i64);
        let y0 = ((a.1.min(b.1) - r).floor() as i64 - origin.1).max(0);
        let y1 = ((a.1.max(b.1) + r).ceil() as i64 - origin.1).min(h as i64);
        for y in y0..y1 {
            for x in x0..x1 {
                let p = ((x + origin.0) as f64 + 0.5, (y + origin.1) as f64 + 0.5);
                let t = if len2 > 0.0 {
                    (((p.0 - a.0) * ab.0 + (p.1 - a.1) * ab.1) / len2).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let d = (p.0 - (a.0 + ab.0 * t)).hypot(p.1 - (a.1 + ab.1 * t));
                let j = y as usize * w + x as usize;
                if d < best[j] {
                    best[j] = d;
                    along[j] = path.cum[i] + (path.cum[i + 1] - path.cum[i]) * t;
                }
            }
        }
    }
    for j in 0..w * h {
        let (s, d) = (along[j] / total, best[j] / r);
        let bits = (s.clamp(0.0, 1.0) * 65535.0).round() as u16;
        rgba[j * 4 + 1] = (bits >> 8) as u8;
        rgba[j * 4 + 2] = (bits & 0xff) as u8;
        rgba[j * 4 + 3] = if d < 1.0 {
            (d * 254.0).round() as u8
        } else {
            255
        };
    }
}

/// A field's pixel as a path's: how far along (logical px) and how far from it
/// (logical px), if within its reach.
pub fn path_texel([_, hi, lo, a]: [u8; 4], total: f64, reach: f64) -> Option<(f64, f64)> {
    (a < 255).then(|| {
        (
            f64::from(u16::from(hi) << 8 | u16::from(lo)) / 65535.0 * total,
            f64::from(a) / 254.0 * reach,
        )
    })
}

// ---- looks --------------------------------------------------------------------

/// Moves a look: points by `f`, lengths times `k`.
pub trait Mapped {
    /// Moved.
    fn mapped(&self, f: &impl Fn((f64, f64)) -> (f64, f64), k: f64) -> Self;
}

/// Where the ink runs down the window: its top and its height. Moved as the window is.
fn down_mapped(d: (f64, f64), f: &impl Fn((f64, f64)) -> (f64, f64), k: f64) -> (f64, f64) {
    (f((0.0, d.0)).1, d.1 * k)
}

/// A band of light along a slanted line: where the line crosses `y`, it is at
/// `x + lean * (y - top)`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Band {
    /// Where its line is at `top`.
    pub x: f64,
    /// Where it is measured from, down.
    pub top: f64,
    /// Across per down.
    pub lean: f64,
    /// Its half width (a Gaussian's `1/e` reach), px.
    pub width: f64,
    /// Its strength at its line.
    pub strength: f64,
}

impl Band {
    /// No light anywhere.
    pub const NONE: Band = Band {
        x: 0.0,
        top: 0.0,
        lean: 0.0,
        width: 1.0,
        strength: 0.0,
    };

    /// Its light at `p`.
    pub fn at(&self, p: (f64, f64)) -> f64 {
        let off = (p.0 - (self.x + self.lean * (p.1 - self.top))) / self.width.max(1e-6);
        self.strength * (-off * off).exp()
    }
}

impl Mapped for Band {
    fn mapped(&self, f: &impl Fn((f64, f64)) -> (f64, f64), k: f64) -> Self {
        let (x, top) = f((self.x, self.top));
        Self {
            x,
            top,
            width: self.width * k,
            ..*self
        }
    }
}

/// The ground at one instant: the night with its drifting lights, over a flat night
/// that lifts as the app comes up.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct GroundLook {
    /// The window it covers: its lights are laid out over it.
    pub window: Rect,
    /// Seconds in: the lights drift with it.
    pub time: f64,
    /// The ground's strength, 0 to 1.
    pub strength: f64,
    /// The flat night under it, over the app, 0 to 1.
    pub night: f64,
}

impl Mapped for GroundLook {
    fn mapped(&self, f: &impl Fn((f64, f64)) -> (f64, f64), k: f64) -> Self {
        let (x, y) = f((self.window.x, self.window.y));
        Self {
            window: Rect::new(x, y, self.window.w * k, self.window.h * k),
            ..*self
        }
    }
}

/// The mark at one instant: the ring as far as written, the glint as struck, the
/// band of light, and how far it has gone.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct MarkLook {
    /// Its geometry.
    pub mark: Mark,
    /// How far round the ring is written, 0 to 1.
    pub written: f64,
    /// The glint's size, a share of its own (0: not struck).
    pub size: f64,
    /// As it goes: how much it has grown (1: none).
    pub grow: f64,
    /// Its blur, a standard deviation, px.
    pub blur: f64,
    /// Its strength, 0 to 1.
    pub keep: f64,
    /// The band of light crossing it.
    pub sheen: Option<Band>,
    /// Where its ink runs down the window: top, height.
    pub down: (f64, f64),
}

impl Mapped for MarkLook {
    fn mapped(&self, f: &impl Fn((f64, f64)) -> (f64, f64), k: f64) -> Self {
        let m = self.mark;
        Self {
            mark: Mark {
                center: f(m.center),
                radius: m.radius * k,
                width: m.width * k,
                glint: f(m.glint),
                arms: (m.arms.0 * k, m.arms.1 * k),
                side: m.side * k,
                middle: f(m.middle),
                ..m
            },
            blur: self.blur * k,
            sheen: self.sheen.map(|b| b.mapped(f, k)),
            down: down_mapped(self.down, f, k),
            ..*self
        }
    }
}

/// How a line along a path is drawn: the stretch that shows, its width and taper,
/// and its light along it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct LineLook {
    /// The path's length, px: the field's `along` spans it.
    pub total: f64,
    /// How far from the path the field reaches, px.
    pub reach: f64,
    /// Its tail and its head, px along.
    pub span: (f64, f64),
    /// Its width, px.
    pub width: f64,
    /// Its tail's thinning: how much (0 none, 1 to a point) and over what share of
    /// it from the tail.
    pub taper: (f64, f64),
    /// As faint as the word beside it, its own clear of it.
    pub fade: Fade,
    /// The letters' strength under it: over them it adds only what they lack.
    pub under: f64,
    /// Its ink.
    pub ink: LineInk,
}

impl Mapped for LineLook {
    fn mapped(&self, f: &impl Fn((f64, f64)) -> (f64, f64), k: f64) -> Self {
        Self {
            total: self.total * k,
            reach: self.reach * k,
            span: (self.span.0 * k, self.span.1 * k),
            width: self.width * k,
            fade: Fade {
                from: self.fade.from * k,
                to: self.fade.to * k,
                ..self.fade
            },
            ink: self.ink.mapped(f, k),
            ..*self
        }
    }
}

/// A line's light along it: as faint as `keep` until `from` px along, its own by
/// `to`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Fade {
    /// Its strength near the start.
    pub keep: f64,
    /// Px along: until here it is `keep`.
    pub from: f64,
    /// Px along: from here it is whole.
    pub to: f64,
}

impl Fade {
    /// Whole all along.
    pub const NONE: Fade = Fade {
        keep: 1.0,
        from: 0.0,
        to: 0.0,
    };

    fn at(&self, s: f64) -> f64 {
        if self.keep >= 1.0 {
            1.0
        } else {
            self.keep + (1.0 - self.keep) * smoothstep(self.from, self.to, s)
        }
    }
}

/// A line's ink.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub enum LineInk {
    /// The ink running down the window: its top and height.
    Down((f64, f64)),
    /// The letter's ink where the line leaves it, turning to the ink down the window
    /// as it rises.
    Thread {
        /// Where the letter's ink is taken across the greeting, 0 to 1.
        across: f64,
        /// Where it rises from and to, down.
        rise: (f64, f64),
        /// Where the ink runs down the window: top, height.
        down: (f64, f64),
    },
}

impl Mapped for LineInk {
    fn mapped(&self, f: &impl Fn((f64, f64)) -> (f64, f64), k: f64) -> Self {
        match *self {
            LineInk::Down(d) => LineInk::Down(down_mapped(d, f, k)),
            LineInk::Thread { across, rise, down } => LineInk::Thread {
                across,
                rise: (f((0.0, rise.0)).1, f((0.0, rise.1)).1),
                down: down_mapped(down, f, k),
            },
        }
    }
}

/// The greeting at one instant.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct GreetingLook {
    /// Where the writing's front is across, at the baseline.
    pub front: f64,
    /// The wet edge behind it, px.
    pub feather: f64,
    /// The front's lean, across per down.
    pub slant: f64,
    /// The baseline.
    pub base: f64,
    /// Its strength, 0 to 1.
    pub keep: f64,
    /// Its ink's span across: left and width.
    pub ink: (f64, f64),
    /// The band of light crossing it.
    pub sheen: Option<Band>,
}

impl Mapped for GreetingLook {
    fn mapped(&self, f: &impl Fn((f64, f64)) -> (f64, f64), k: f64) -> Self {
        let (front, base) = f((self.front, self.base));
        let (left, _) = f((self.ink.0, self.base));
        Self {
            front,
            base,
            feather: self.feather * k,
            ink: (left, self.ink.1 * k),
            sheen: self.sheen.map(|b| b.mapped(f, k)),
            ..*self
        }
    }
}

/// The Island's outline at one instant.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct OutlineLook {
    /// The Island.
    pub island: Rect,
    /// How far round it is drawn from its left end, clockwise, 0 to 1.
    pub drawn: f64,
    /// Its width, px.
    pub width: f64,
    /// Its strength, 0 to 1.
    pub strength: f64,
    /// Where its ink runs down the window: top, height.
    pub down: (f64, f64),
}

impl Mapped for OutlineLook {
    fn mapped(&self, f: &impl Fn((f64, f64)) -> (f64, f64), k: f64) -> Self {
        let (x, y) = f((self.island.x, self.island.y));
        Self {
            island: Rect::new(x, y, self.island.w * k, self.island.h * k),
            width: self.width * k,
            down: down_mapped(self.down, f, k),
            ..*self
        }
    }
}

/// A soft light laid on: the pen, a moving head, the pool, the halo, the flash.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct LightLook {
    /// Its centre.
    pub at: (f64, f64),
    /// How far it reaches, px.
    pub radius: f64,
    /// Its color, sRGB 0 to 1.
    pub color: [f64; 3],
    /// Its strength at its centre.
    pub strength: f64,
}

impl Mapped for LightLook {
    fn mapped(&self, f: &impl Fn((f64, f64)) -> (f64, f64), k: f64) -> Self {
        Self {
            at: f(self.at),
            radius: self.radius * k,
            ..*self
        }
    }
}

// ---- light, pixel by pixel ----------------------------------------------------

/// Smoothstep: 0 at `a`, 1 at `b`.
pub fn smoothstep(a: f64, b: f64, x: f64) -> f64 {
    if b <= a {
        return if x >= b { 1.0 } else { 0.0 };
    }
    let u = ((x - a) / (b - a)).clamp(0.0, 1.0);
    u * u * (3.0 - 2.0 * u)
}

/// Φ: the share of a unit Gaussian below `x` (a close fit `glass.wgsl` repeats).
fn phi(x: f64) -> f64 {
    // Whole by ±8. Clamped as the shader must clamp it: there, tanh of the cube deep
    // inside a shape overflows to NaN on some drivers, and the shape vanishes.
    let x = x.clamp(-PHI_WHOLE, PHI_WHOLE);
    0.5 * (1.0 + (0.797_884_560_8 * (x + 0.044_715 * x * x * x)).tanh())
}

/// How far out Φ is taken as whole: 0 or 1 to well past f32's precision.
const PHI_WHOLE: f64 = 8.0;

/// How much of a pixel (1 px across) a band `half` px each side of its centreline
/// covers, the pixel's centre `d` px from it.
fn across(d: f64, half: f64) -> f64 {
    ((d + 0.5).min(half) - (d - 0.5).max(-half)).clamp(0.0, 1.0)
}

/// The ground at `p` (logical px), sRGB 0 to 1: the night, its lights drifting over
/// it, darker toward the corners.
pub fn ground(p: (f64, f64), look: &GroundLook, i: &IntroMotion, night: Color) -> [f64; 3] {
    let w = &look.window;
    let mut c = srgb(night);
    for (l, col) in i.lights.iter().zip(&i.light_colors) {
        let x = (l[0] + i.drift[0] * l[3] * (look.time * i.drift[2] + l[4]).sin()) * w.w + w.x;
        let y = (l[1] + i.drift[1] * l[3] * (look.time * i.drift[3] + l[4]).cos()) * w.h + w.y;
        let d = (p.0 - x).hypot(p.1 - y) / (l[2] * w.w).max(1e-9);
        if d < 1.0 {
            let floor = (-FALL).exp();
            let v = (((-FALL * d * d).exp() - floor) / (1.0 - floor)) * i.light_alpha;
            let col = srgb(*col);
            for ch in 0..3 {
                c[ch] += (col[ch] - c[ch]) * v;
            }
        }
    }
    let u = ((p.0 - w.x) / w.w.max(1e-9) - 0.5) * 2.0 / VIGNETTE_SPAN;
    let v = ((p.1 - w.y) / w.h.max(1e-9) - 0.5) * 2.0 / VIGNETTE_SPAN;
    let dark = i.vignette[0] * smoothstep(i.vignette[1], 1.0, u.hypot(v).min(1.0));
    c.map(|ch| ch * (1.0 - dark))
}

/// The mark at `p` (logical px), `scale` physical px per logical px: its cover, and
/// the band of light's over it, 0 to 1.
pub fn mark(p: (f64, f64), look: &MarkLook, scale: f64) -> (f64, f64) {
    let m = &look.mark;
    let g = look.grow.max(1e-6);
    let q = (
        m.middle.0 + (p.0 - m.middle.0) / g,
        m.middle.1 + (p.1 - m.middle.1) / g,
    );
    // In physical px: a sharp edge's anti-aliasing, and the blur.
    let sigma = ((look.blur * scale).powi(2) + EDGE * EDGE).sqrt();
    let k = g * scale;
    let ring = if look.written > 0.0 {
        let (dx, dy) = (q.0 - m.center.0, q.1 - m.center.1);
        let rho = dx.hypot(dy);
        let dr = (rho - m.radius) * k;
        let half = m.width / 2.0 * k;
        let band = (phi((half - dr) / sigma) + phi((half + dr) / sigma) - 1.0).max(0.0);
        let turn = ((dy.atan2(dx) + FRAC_PI_2) / TAU).rem_euclid(1.0);
        let len = m.sweep * look.written;
        let rel = (turn - m.start).rem_euclid(1.0);
        let rel = if rel > (1.0 + len) / 2.0 {
            rel - 1.0
        } else {
            rel
        };
        let along = rel.min(len - rel) * TAU * rho * k;
        band * phi(along / sigma)
    } else {
        0.0
    };
    let glint = if look.size > 0.0 {
        let arms = (m.arms.0 * look.size, m.arms.1 * look.size);
        phi(-glint_distance(q, m.glint, arms, m.pinch) * k / sigma)
    } else {
        0.0
    };
    let cover = ring.max(glint) * look.keep;
    (cover, look.sheen.map_or(0.0, |b| b.at(p)) * cover)
}

/// How far `p` is outside the glint centred on `c` with half width and height
/// `arms` (negative inside): its sides are quadratic curves from tip to tip, pulled
/// `pinch` of the way toward its centre.
pub fn glint_distance(p: (f64, f64), c: (f64, f64), arms: (f64, f64), pinch: f64) -> f64 {
    // A quarter of it: the curve from its top tip to its right one.
    let q = ((p.0 - c.0).abs(), (p.1 - c.1).abs());
    let (w, h) = (arms.0.max(1e-9), arms.1.max(1e-9));
    let a = (0.0, h);
    let b = ((1.0 - pinch) * w / 2.0, (1.0 - pinch) * h / 2.0);
    let e = (w, 0.0);
    let d = bezier_distance(q, a, b, e);
    // Inside below the curve: find where it is at q's x.
    let inside = q.0 <= w && {
        let (qa, qb) = (w - 2.0 * b.0, 2.0 * b.0);
        let t = if qa.abs() > 1e-12 {
            (-qb + (qb * qb + 4.0 * qa * q.0).max(0.0).sqrt()) / (2.0 * qa)
        } else {
            q.0 / qb.max(1e-12)
        };
        let v = 1.0 - t;
        q.1 <= v * v * h + 2.0 * v * t * b.1
    };
    if inside { -d } else { d }
}

/// The distance from `p` to the quadratic curve from `a` to `c` pulled by `b`
/// (Inigo Quilez's closed form).
fn bezier_distance(p: (f64, f64), a: (f64, f64), b: (f64, f64), c: (f64, f64)) -> f64 {
    let dot = |u: (f64, f64), v: (f64, f64)| u.0 * v.0 + u.1 * v.1;
    let av = (b.0 - a.0, b.1 - a.1);
    let bv = (a.0 - 2.0 * b.0 + c.0, a.1 - 2.0 * b.1 + c.1);
    let cv = (av.0 * 2.0, av.1 * 2.0);
    let dv = (a.0 - p.0, a.1 - p.1);
    let kk = 1.0 / dot(bv, bv).max(1e-12);
    let kx = kk * dot(av, bv);
    let ky = kk * (2.0 * dot(av, av) + dot(dv, bv)) / 3.0;
    let kz = kk * dot(dv, av);
    let pp = ky - kx * kx;
    let q = kx * (2.0 * kx * kx - 3.0 * ky) + kz;
    let h = q * q + 4.0 * pp * pp * pp;
    let at = |t: f64| {
        let t = t.clamp(0.0, 1.0);
        let v = (dv.0 + (cv.0 + bv.0 * t) * t, dv.1 + (cv.1 + bv.1 * t) * t);
        dot(v, v)
    };
    if h >= 0.0 {
        let h = h.sqrt();
        let x = ((h - q) / 2.0, (-h - q) / 2.0);
        let uv = (
            x.0.signum() * x.0.abs().cbrt(),
            x.1.signum() * x.1.abs().cbrt(),
        );
        at(uv.0 + uv.1 - kx).sqrt()
    } else {
        let z = (-pp).sqrt();
        let v = (q / (pp * z * 2.0)).clamp(-1.0, 1.0).acos() / 3.0;
        let (m, n) = (v.cos(), v.sin() * 3f64.sqrt());
        at((m + m) * z - kx).min(at((-n - m) * z - kx)).sqrt()
    }
}

/// A line at a pixel whose field reads `texel` (how far along its path and how far
/// from it, logical px), `scale` physical px per logical px: its cover, 0 to 1.
pub fn line(texel: Option<(f64, f64)>, look: &LineLook, scale: f64) -> f64 {
    let Some((s, d)) = texel else { return 0.0 };
    let (tail, head) = look.span;
    if head <= tail || s < tail - 1.0 / scale || s > head + 1.0 / scale {
        return 0.0;
    }
    let x = ((s - tail) / (head - tail)).clamp(0.0, 1.0);
    let env = (1.0 - look.taper.0) + look.taper.0 * smoothstep(0.0, look.taper.1, x);
    let half = look.width * env / 2.0 * scale;
    let ends =
        ((s - tail) * scale + 0.5).clamp(0.0, 1.0) * ((head - s) * scale + 0.5).clamp(0.0, 1.0);
    across(d * scale, half) * ends * look.fade.at(s)
}

/// Where a line lies over the letters (their cover `under`, 0 to 1), what it adds
/// over them: the two together are as strong as the stronger.
pub fn over_letters(a: f64, under: f64) -> f64 {
    if a <= under || under >= 1.0 {
        0.0
    } else {
        (a - under) / (1.0 - under)
    }
}

/// The greeting at `p` (logical px) where its letters cover `cover` (0 to 1): its
/// cover as written so far, and the band of light's over it.
pub fn greeting(cover: f64, p: (f64, f64), look: &GreetingLook) -> (f64, f64) {
    let order = p.0 + (look.base - p.1) * look.slant;
    let wet = ((look.front - order) / look.feather.max(1e-6)).clamp(0.0, 1.0);
    let a = cover * wet;
    (a * look.keep, look.sheen.map_or(0.0, |b| b.at(p)) * a)
}

/// The point `drawn` of the way round the Island's outline from its left end,
/// clockwise.
pub fn outline_point(r: &Rect, drawn: f64) -> (f64, f64) {
    let rad = r.h / 2.0;
    let (cl, cr, cy) = (r.x + rad, r.x + r.w - rad, r.y + rad);
    let straight = (r.w - 2.0 * rad).max(0.0);
    let quarter = rad * FRAC_PI_2;
    let total = 2.0 * straight + 4.0 * quarter;
    let s = drawn.clamp(0.0, 1.0) * total;
    let round = |c: f64, a: f64| (c + rad * a.cos(), cy + rad * a.sin());
    if s < quarter {
        round(cl, std::f64::consts::PI + s / rad)
    } else if s < quarter + straight {
        (cl + s - quarter, r.y)
    } else if s < 3.0 * quarter + straight {
        round(cr, -FRAC_PI_2 + (s - quarter - straight) / rad)
    } else if s < 3.0 * quarter + 2.0 * straight {
        (cr - (s - 3.0 * quarter - straight), r.y + r.h)
    } else {
        round(cl, FRAC_PI_2 + (s - 3.0 * quarter - 2.0 * straight) / rad)
    }
}

/// The Island's outline at `p` (logical px), `scale` physical px per logical px: its
/// cover, 0 to 1.
pub fn outline(p: (f64, f64), look: &OutlineLook, scale: f64) -> f64 {
    let r = &look.island;
    let rad = r.h / 2.0;
    let (cl, cr, cy) = (r.x + rad, r.x + r.w - rad, r.y + rad);
    let straight = (r.w - 2.0 * rad).max(0.0);
    let quarter = rad * FRAC_PI_2;
    let total = 2.0 * straight + 2.0 * std::f64::consts::PI * rad;
    // Its nearest point: how far round from the left end, clockwise, and how far.
    let (pos, d) = if p.0 < cl {
        let th = (p.1 - cy).atan2(p.0 - cl);
        let pos = if th < 0.0 {
            (th + std::f64::consts::PI) * rad
        } else {
            total - (std::f64::consts::PI - th) * rad
        };
        (pos, ((p.0 - cl).hypot(p.1 - cy) - rad).abs())
    } else if p.0 > cr {
        let th = (p.1 - cy).atan2(p.0 - cr);
        (
            quarter + straight + (th + FRAC_PI_2) * rad,
            ((p.0 - cr).hypot(p.1 - cy) - rad).abs(),
        )
    } else if p.1 < cy {
        (quarter + (p.0 - cl), (p.1 - r.y).abs())
    } else {
        (
            quarter + straight + 2.0 * quarter + (cr - p.0),
            (p.1 - (r.y + r.h)).abs(),
        )
    };
    let drawn = look.drawn * total;
    across(d * scale, look.width / 2.0 * scale)
        * ((drawn - pos) * scale + 0.5).clamp(0.0, 1.0)
        * look.strength
}

/// A soft light of radius `radius` centred on `at`, at `p`: 0 to 1.
pub fn light(p: (f64, f64), at: (f64, f64), radius: f64) -> f64 {
    let d = (p.0 - at.0).hypot(p.1 - at.1) / radius.max(1e-6);
    if d < 1.0 { (1.0 - d) * (1.0 - d) } else { 0.0 }
}

// ---- color --------------------------------------------------------------------

/// A token color as sRGB, 0 to 1.
pub fn srgb(c: Color) -> [f64; 3] {
    [c.r, c.g, c.b].map(|v| f64::from(v) / 255.0)
}

/// The intro's ink stops, sRGB: the Island's warm light, the night's text, the
/// Island's cool light, the halo.
pub fn ink_colors(tokens: &glint_core::tokens::Tokens) -> [[f64; 3]; 4] {
    let p = tokens.palette(glint_core::tokens::Theme::Dark);
    let island = tokens.island_theme(glint_core::tokens::Theme::Dark);
    [island.warm, p.text_primary, island.cool, p.halo].map(srgb)
}

/// The ink `u` of the way along its stops (down the window, or across the
/// greeting), sRGB.
pub fn ink_at(u: f64, stops: &[f64; 4], colors: &[[f64; 3]; 4]) -> [f64; 3] {
    let u = u.clamp(0.0, 1.0);
    for k in 0..3 {
        if u <= stops[k + 1] || k == 2 {
            let t = ((u - stops[k]) / (stops[k + 1] - stops[k]).max(1e-9)).clamp(0.0, 1.0);
            return std::array::from_fn(|ch| {
                colors[k][ch] + (colors[k + 1][ch] - colors[k][ch]) * t
            });
        }
    }
    colors[3]
}

/// The ink `u` down its span (`top`, `height`), sRGB.
pub fn ink_down(y: f64, down: (f64, f64), stops: &[f64; 4], colors: &[[f64; 3]; 4]) -> [f64; 3] {
    ink_at((y - down.0) / down.1.max(1.0), stops, colors)
}

/// A line's ink at `p`, sRGB.
pub fn line_ink(
    p: (f64, f64),
    ink: &LineInk,
    thread: &[f64; 2],
    stops: &[f64; 4],
    colors: &[[f64; 3]; 4],
) -> [f64; 3] {
    match *ink {
        LineInk::Down(down) => ink_down(p.1, down, stops, colors),
        LineInk::Thread { across, rise, down } => {
            let letter = ink_at(across, stops, colors);
            let lit = ink_down(p.1, down, stops, colors);
            let u = ((rise.0 - p.1) / (rise.0 - rise.1).max(1e-9)).clamp(0.0, 1.0);
            mix(letter, lit, smoothstep(thread[0], thread[1], u))
        }
    }
}

/// `a` toward `b` by `t`.
pub fn mix(a: [f64; 3], b: [f64; 3], t: f64) -> [f64; 3] {
    std::array::from_fn(|ch| a[ch] + (b[ch] - a[ch]) * t)
}

/// The band of light on the mark: its line leaning across over the mark's side and
/// margins, at `x` along its top.
pub fn mark_band(mark: &Mark, x: f64, strength: f64, k: f64) -> Band {
    let top = mark.middle.1 - MIDDLE.1 * mark.side - 20.0 * k;
    let tall = mark.side + 40.0 * k;
    band(
        x + BAND_LEAN.0 / 2.0 * k,
        top,
        -BAND_LEAN.0 * k / tall,
        BAND_WIDTH.0 * k,
        strength,
        k,
    )
}

/// The band of light on the greeting: its line leaning across over the greeting's
/// height and margins, at `x` along its top.
pub fn greeting_band(stage: &Stage, x: f64, strength: f64) -> Band {
    let k = stage.k;
    let (top, bottom) = stage.ink_down();
    let top = top - 10.0 * k;
    let tall = bottom - top + 10.0 * k;
    band(
        x + BAND_LEAN.1 / 2.0 * k,
        top,
        -BAND_LEAN.1 * k / tall,
        BAND_WIDTH.1 * k,
        strength,
        k,
    )
}

/// A band whose drawn line's half width is `w`, softened by the blur: wider and
/// fainter as a Gaussian is.
fn band(x: f64, top: f64, lean: f64, w: f64, strength: f64, k: f64) -> Band {
    let blur = BAND_WIDTH.2 * k;
    let wide = (w * w + 2.0 * blur * blur).sqrt();
    Band {
        x,
        top,
        lean,
        width: wide,
        strength: strength * w / wide,
    }
}

/// Where the band crosses its span: from a margin before the mark (or greeting) to
/// one past it, `u` of the way.
pub fn band_x(left: f64, width: f64, margin: f64, u: f64) -> f64 {
    left - margin + (width + 2.0 * margin) * u
}

/// The mark's left edge, and how its band's margin reaches.
pub fn mark_span(mark: &Mark) -> (f64, f64) {
    (mark.middle.0 - MIDDLE.0 * mark.side, mark.side)
}

#[cfg(test)]
mod tests {
    use super::*;
    use glint_core::tokens::Tokens;

    fn stage() -> Stage {
        let island = Rect::new(589.0, 8.0, 166.0, 39.0);
        Stage::new(&Tokens::builtin().motion.intro, (1344.0, 840.0), island)
    }

    #[test]
    fn a_smaller_window_holds_the_same_picture_smaller() {
        let i = &Tokens::builtin().motion.intro;
        let big = stage();
        let small = Stage::new(i, (672.0, 420.0), Rect::new(294.5, 4.0, 83.0, 19.5));
        assert!(
            (big.k - 1.0).abs() < 1e-9,
            "the default window is the preview's"
        );
        let shares = |s: &Stage| (s.mark.side / s.size.1, s.ink_across().1 / s.size.0);
        let (a, b) = (shares(&big), shares(&small));
        assert!(
            (a.0 - b.0).abs() < 0.01 * a.0,
            "the mark's share: {a:?} {b:?}"
        );
        assert!(
            (a.1 - b.1).abs() < 0.01 * a.1,
            "the greeting's share: {a:?} {b:?}"
        );
        let (left, width) = small.ink_across();
        assert!(left > 0.0 && left + width < small.size.0);
        let end = small.lift.at(small.lift.length()).0;
        let island = small.island_left();
        assert!(
            dist(end, island) < 0.5,
            "the last stroke ends at the Island: {end:?}"
        );
    }

    #[test]
    fn the_last_stroke_is_traced_from_the_k_and_leaves_from_its_tip() {
        let l = letters();
        assert!(l.own >= 8, "the flick is traced over its rows: {}", l.own);
        // The k's hairline: a little under 2 px at 100 px.
        assert!((1.3..2.2).contains(&l.width), "{}", l.width);
        // It rises up and to the right where it ends.
        let n = l.own;
        let tip = heading(l.stroke[n - 4], l.stroke[n - 1]);
        assert!((-1.6..-0.6).contains(&tip), "{tip}");
        // It runs beside the k for a while and is clear of it later.
        assert!(
            l.beside > 20.0 && l.clear > l.beside,
            "{} {}",
            l.beside,
            l.clear
        );
        let s = stage();
        // It ends at the Island's left end.
        let end = s.lift.at(s.lift.length()).0;
        let left = s.island_left();
        assert!(dist(end, left) < 1e-6);
        // Its tip is the letters' last ink.
        let (ink_left, w) = s.ink_across();
        assert!((s.end().0 - (ink_left + w)).abs() < 3.0, "{:?}", s.end());
    }

    #[test]
    fn the_glint_s_distance_is_signed_and_matches_its_tips() {
        let (c, arms, pinch) = ((0.0, 0.0), (15.0, 24.0), 0.78);
        assert!(glint_distance((0.0, 0.0), c, arms, pinch) < -2.0);
        for tip in [(0.0, 24.0), (15.0, 0.0), (0.0, -24.0), (-15.0, 0.0)] {
            assert!(glint_distance(tip, c, arms, pinch).abs() < 1e-6);
        }
        assert!(glint_distance((0.0, 30.0), c, arms, pinch) > 5.9);
        // Between the tips the sides pull in: the diagonal's midpoint is outside.
        assert!(glint_distance((7.5, 12.0), c, arms, pinch) > 0.0);
        assert!(glint_distance((1.5, 2.0), c, arms, pinch) < 0.0);
    }

    #[test]
    fn a_line_covers_its_width_and_fades_beside_the_word() {
        let look = LineLook {
            total: 100.0,
            reach: 3.0,
            span: (0.0, 100.0),
            width: 1.6,
            taper: (0.0, 0.5),
            fade: Fade {
                keep: 0.4,
                from: 20.0,
                to: 40.0,
            },
            under: 0.0,
            ink: LineInk::Down((0.0, 840.0)),
        };
        // Across it, its cover sums to its width.
        let sum: f64 = (-30..=30)
            .map(|k| line(Some((60.0, f64::from(k).abs() / 10.0)), &look, 1.0) * 0.1)
            .sum();
        assert!((sum - 1.6).abs() < 0.05, "{sum}");
        // Beside the word it is as faint as the word; clear of it, its own.
        assert!((line(Some((10.0, 0.0)), &look, 1.0) - 0.4 * 1.0).abs() < 0.25);
        assert!(line(Some((10.0, 0.0)), &look, 1.0) < line(Some((60.0, 0.0)), &look, 1.0));
        // Over the letters it adds only what they lack.
        assert_eq!(over_letters(0.5, 0.5), 0.0);
        assert!((over_letters(1.0, 0.5) - 1.0).abs() < 1e-9);
    }

    #[test]
    fn the_outline_is_drawn_round_from_the_island_s_left_end() {
        let island = Rect::new(100.0, 10.0, 166.0, 39.0);
        let look = |drawn| OutlineLook {
            island,
            drawn,
            width: 2.0,
            strength: 1.0,
            down: (0.0, 840.0),
        };
        let top = (180.0, 10.0);
        let bottom = (180.0, 49.0);
        assert_eq!(outline(top, &look(0.0), 1.0), 0.0);
        assert!(outline(top, &look(0.5), 1.0) > 0.9);
        assert_eq!(outline(bottom, &look(0.5), 1.0), 0.0);
        assert!(outline(bottom, &look(1.0), 1.0) > 0.9);
    }

    #[test]
    fn fields_hold_the_letters_and_the_paths() {
        let s = stage();
        let f = fields(&s, 1.0);
        assert!(
            f.greeting
                .rgba
                .as_chunks::<4>()
                .0
                .iter()
                .any(|p| p[0] == 255)
        );
        // On the last stroke past the tip, the field reads near its path.
        let (end, _) = s.lift.at(s.tip + 30.0);
        let r = f.greeting_rect;
        let (x, y) = ((end.0 - r.x) as i64, (end.1 - r.y) as i64);
        let t = path_texel(f.greeting.texel(x, y), s.lift.length(), f.reach.0);
        let (along, d) = t.expect("near the path");
        assert!(
            (along - (s.tip + 30.0)).abs() < 2.0 && d < 1.0,
            "{along} {d}"
        );
    }
}
