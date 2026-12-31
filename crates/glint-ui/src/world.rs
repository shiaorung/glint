//! The made-up games the guide is tried on: a glider flying through rings of light at
//! night, drawn here pixel by pixel, so the guide has clips to show without a file.
//! Every frame is a pure function of its game and its time.

use std::f32::consts::TAU;
use std::sync::Arc;

use crate::scene::Picture;

/// Frames a second one is drawn at.
pub const FPS: f64 = 30.0;
/// Seconds between two rings.
pub const RING: f64 = 2.4;

type Rgb = [f32; 3];

/// One of the games.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Game {
    /// Teal and violet, over soft hills.
    Skylark,
    /// Coral and gold, over crags.
    Emberline,
    /// Deep blue, over dunes.
    Deepglass,
}

/// How a game looks: sRGB, 0 to 255.
struct Look {
    high: Rgb,
    low: Rgb,
    moon: Rgb,
    far: Rgb,
    near: Rgb,
    light: Rgb,
    /// How sharp its hills are, 0 to 1.
    rough: f32,
    /// Where its moon hangs: across from the middle, down, its radius, in heights.
    hangs: [f32; 3],
}

impl Game {
    /// Every game.
    pub const ALL: [Game; 3] = [Self::Skylark, Self::Emberline, Self::Deepglass];

    /// Its name.
    pub fn name(self) -> &'static str {
        match self {
            Self::Skylark => "Skylark",
            Self::Emberline => "Emberline",
            Self::Deepglass => "Deepglass",
        }
    }

    fn look(self) -> Look {
        match self {
            Self::Skylark => Look {
                high: [16.0, 14.0, 52.0],
                low: [58.0, 150.0, 170.0],
                moon: [214.0, 236.0, 255.0],
                far: [52.0, 92.0, 140.0],
                near: [6.0, 12.0, 30.0],
                light: [150.0, 255.0, 222.0],
                rough: 0.25,
                hangs: [0.38, 0.3, 0.13],
            },
            Self::Emberline => Look {
                high: [38.0, 10.0, 46.0],
                low: [246.0, 126.0, 92.0],
                moon: [255.0, 226.0, 176.0],
                far: [142.0, 52.0, 92.0],
                near: [22.0, 6.0, 24.0],
                light: [255.0, 206.0, 128.0],
                rough: 0.9,
                hangs: [0.2, 0.44, 0.22],
            },
            Self::Deepglass => Look {
                high: [6.0, 12.0, 44.0],
                low: [70.0, 108.0, 224.0],
                moon: [240.0, 214.0, 255.0],
                far: [44.0, 58.0, 150.0],
                near: [6.0, 8.0, 34.0],
                light: [206.0, 176.0, 255.0],
                rough: 0.08,
                hangs: [-0.32, 0.26, 0.09],
            },
        }
    }
}

/// How far the glider flies in a second, heights.
const SPEED: f32 = 0.46;
/// The glider, across from the middle, heights.
const GLIDER: f32 = -0.3;

fn hash(n: f32) -> f32 {
    ((n * 127.1 + 311.7).sin() * 43_758.547).rem_euclid(1.0)
}

/// Hills from a line of random heights: smooth, or sharp.
fn hills(x: f32, rough: f32) -> f32 {
    let (i, f) = (x.floor(), x - x.floor());
    let soft = f * f * (3.0 - 2.0 * f);
    let u = soft + (f - soft) * rough;
    hash(i) + (hash(i + 1.0) - hash(i)) * u
}

/// How high the glider flies `x` heights along, from the top.
fn path(x: f32) -> f32 {
    0.42 + 0.12 * (x * 1.9).sin() + 0.06 * (x * 4.3 + 1.0).sin()
}

/// How loud the game is at `t` seconds, 0 to 1: it rings as a ring is flown through.
pub fn loudness(t: f64) -> f64 {
    let since = t.rem_euclid(RING);
    0.12 + 0.05 * (t * 9.0).sin().abs() + 0.8 * (-since * 3.2).exp()
}

/// A part of a frame drawn on: some of its rows, from the `top`th, and the whole
/// frame's size.
struct Canvas {
    px: Vec<Rgb>,
    w: usize,
    h: usize,
    top: usize,
}

impl Canvas {
    /// Paints the pixels within `reach` heights of `(cx, cy)`: `paint` has each one's
    /// place from there, heights, and its color.
    fn near(
        &mut self,
        (cx, cy): (f32, f32),
        reach: (f32, f32),
        paint: impl Fn(f32, f32, &mut Rgb),
    ) {
        let h = self.h as f32;
        let (mx, my) = (cx * h + self.w as f32 / 2.0, cy * h);
        let span = |m: f32, r: f32, from: usize, to: usize| {
            let within = |v: f32| v.clamp(from as f32, to as f32) as usize;
            within((m - r * h).floor())..within((m + r * h).ceil())
        };
        let across = span(mx, reach.0, 0, self.w);
        let end = self.top + self.px.len() / self.w;
        for y in span(my, reach.1, self.top, end) {
            let row = &mut self.px[(y - self.top) * self.w..][across.clone()];
            let dy = (y as f32 + 0.5 - my) / h;
            for (x, px) in across.clone().zip(row) {
                paint((x as f32 + 0.5 - mx) / h, dy, px);
            }
        }
    }
}

/// How far `(x, y)` is from the middle. The standard one minds numbers this never
/// meets, for ten times the time.
fn far(x: f32, y: f32) -> f32 {
    (x * x + y * y).sqrt()
}

fn mix(a: Rgb, b: Rgb, k: f32) -> Rgb {
    [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * k)
}

/// Light `l` over `c`: it never passes white.
fn light(c: &mut Rgb, l: Rgb, k: f32) {
    let k = k.clamp(0.0, 1.0);
    for (c, l) in c.iter_mut().zip(l) {
        *c += (255.0 - *c) * (l / 255.0) * k;
    }
}

/// The key of `game`'s frame at `t` seconds, `height` lines high.
pub fn key(game: Game, t: f64, height: u32) -> u64 {
    let n = (t.max(0.0) * FPS).floor() as u64;
    KEYS + (game as u64) * 10_000_000 + u64::from(height) * 10_000_000_000 + n
}

/// `game` at `t` seconds, `height` lines high and as wide as a display is.
pub fn frame(game: Game, t: f64, height: u32) -> Picture {
    let n = (t.max(0.0) * FPS).floor();
    let t = (n / FPS) as f32;
    let look = game.look();
    let h = height.max(2) as usize;
    let w = h * 16 / 9;
    let lines = lines(&look, (w, h), t, game as u8);
    let mut bgra = vec![255; w * h * 4];
    // In parts, side by side: a window that shows it never waits for the whole.
    let rows = h.div_ceil(if h > SMALL { PARTS } else { 1 });
    let part = |i: usize, bgra: &mut [u8]| part(&look, &lines, (w, h), t, i * rows, bgra);
    std::thread::scope(|scope| {
        let mut parts = bgra.chunks_mut(rows * w * 4).enumerate();
        let first = parts.next();
        for (i, bgra) in parts {
            // edge: the parts are joined before this returns, and are the same each time.
            scope.spawn(move || part(i, bgra));
        }
        if let Some((i, bgra)) = first {
            part(i, bgra);
        }
    });
    Picture {
        key: key(game, n / FPS + 0.5 / FPS, height),
        width: w as u32,
        height: h as u32,
        bgra: Arc::from(bgra),
    }
}

/// A frame of more lines than this is drawn in so many parts.
const SMALL: usize = 120;
const PARTS: usize = 4;

/// The rows of a frame from the `top`th on, as many as `bgra` holds.
fn part(
    look: &Look,
    lines: &[[f32; 3]],
    (w, h): (usize, usize),
    t: f32,
    top: usize,
    bgra: &mut [u8],
) {
    let mut c = Canvas {
        px: vec![[0.0; 3]; bgra.len() / 4],
        w,
        h,
        top,
    };
    ground(&mut c, look, lines);
    let gone = t * SPEED;
    // The light it leaves behind.
    c.near((GLIDER - 0.45, 0.42), (0.45, 0.3), |dx, dy, px| {
        let x = dx - 0.45;
        let y = dy + 0.42 - path(gone + x);
        let along = (1.0 + x / 0.9).clamp(0.0, 1.0);
        let thin = 0.004 + 0.012 * (1.0 - along);
        light(
            px,
            look.light,
            along * along / (1.0 + (y / thin) * (y / thin)),
        );
    });
    rings(&mut c, look, gone, false);
    glider(&mut c, look, gone);
    rings(&mut c, look, gone, true);
    // What rushes by before the eye.
    for i in 0..14_u8 {
        let f = f32::from(i);
        let far = 0.6 + hash(f) * 1.6;
        let x = 1.1 - (hash(f + 40.0) * 2.6 + gone * far * 2.2).rem_euclid(2.4);
        c.near((x, hash(f + 80.0)), (0.05 * far, 0.006), |dx, dy, px| {
            let k = (1.0 - (dx / (0.05 * far)).abs()).max(0.0);
            light(
                px,
                look.light,
                0.4 * k * (1.0 - (dy / 0.0035).powi(2)).max(0.0),
            );
        });
    }
    let rows = c.px.chunks(w).zip(bgra.chunks_mut(w * 4));
    for (row, (from, to)) in rows.enumerate() {
        let v = (top + row) as f32 / h as f32 - 0.5;
        for (x, (px, to)) in from.iter().zip(to.chunks_mut(4)).enumerate() {
            let u = x as f32 / w as f32 - 0.5;
            let dark = 1.0 - 0.55 * (u * u + v * v);
            let [r, g, b] = px.map(|v| (v * dark + 0.5) as u8);
            to[..3].copy_from_slice(&[b, g, r]);
        }
    }
}

/// Whoever plays them, as a camera sees one: someone in a headset, lit by a screen,
/// breathing.
pub fn player(t: f64) -> Picture {
    let n = (t.max(0.0) * CAMERA_FPS).floor();
    let sway = (n / CAMERA_FPS * 1.1).sin() as f32;
    let (w, h) = (CAMERA.0 as usize, CAMERA.1 as usize);
    let mut bgra = Vec::with_capacity(w * h * 4);
    let edge = |d: f32| (0.5 - d * h as f32).clamp(0.0, 1.0);
    for i in 0..w * h {
        let x = ((i % w) as f32 + 0.5 - w as f32 / 2.0) / h as f32 - 0.012 * sway;
        let y = ((i / w) as f32 + 0.5) / h as f32 - 0.006 * sway;
        // The wall behind, lit from two sides.
        let mut c = mix([44.0, 26.0, 74.0], [16.0, 62.0, 84.0], (x + 0.8) / 1.6);
        light(
            &mut c,
            [196.0, 120.0, 255.0],
            0.5 / (1.0 + (far(x + 0.75, y - 0.2) * 2.6).powi(2)),
        );
        light(
            &mut c,
            [96.0, 230.0, 220.0],
            0.4 / (1.0 + (far(x - 0.8, y - 0.3) * 2.6).powi(2)),
        );
        let rim = |d: f32| (1.0 + d * 34.0).clamp(0.0, 1.0);
        // Shoulders, neck, head, the headset's band and its cups, a mic.
        let body = ((x / 0.44).powi(2) + ((y - 1.06) / 0.36).powi(2)).sqrt() - 1.0;
        let neck = (x.abs() - 0.075).max((y - 0.68).abs() - 0.12);
        let head = ((x / 0.158).powi(2) + ((y - 0.43) / 0.205).powi(2)).sqrt() - 1.0;
        let band = (far(x, (y - 0.4) * 0.92) - 0.212).abs() - 0.016;
        let band = band.max(y - 0.42);
        let cup = ((x.abs() - 0.185) / 0.042).hypot((y - 0.45) / 0.078) - 1.0;
        let arm = ((x + 0.12).hypot(y - 0.5) - 0.1)
            .abs()
            .max(0.5 - y)
            .max(x + 0.09)
            - 0.007;
        let paint = |c: &mut Rgb, d: f32, ink: Rgb, lit: f32| {
            let shine = rim(d) * lit;
            let side = if x < 0.0 {
                [196.0, 120.0, 255.0]
            } else {
                [96.0, 230.0, 220.0]
            };
            let mut ink = ink;
            light(&mut ink, side, shine);
            *c = mix(*c, ink, edge(d));
        };
        paint(&mut c, body * 0.36, [30.0, 30.0, 54.0], 0.55);
        paint(&mut c, neck, [150.0, 104.0, 98.0], 0.0);
        paint(&mut c, head * 0.18, [204.0, 150.0, 134.0], 0.5);
        let hair = (head * 0.18).max(y - 0.36 - 0.05 * (x * 14.0).sin());
        paint(&mut c, hair, [34.0, 24.0, 44.0], 0.4);
        paint(&mut c, band, [22.0, 24.0, 36.0], 0.35);
        paint(&mut c, cup * 0.05, [28.0, 30.0, 46.0], 0.7);
        paint(&mut c, arm, [22.0, 24.0, 36.0], 0.2);
        let [r, g, b] = c.map(|v| v as u8);
        bgra.extend_from_slice(&[b, g, r, 255]);
    }
    Picture {
        key: KEYS / 2 + n as u64,
        width: CAMERA.0,
        height: CAMERA.1,
        bgra: Arc::from(bgra),
    }
}

/// The camera's picture, and how often it is drawn a second.
const CAMERA: (u32, u32) = (320, 180);
const CAMERA_FPS: f64 = 10.0;

/// Where the frames' keys begin: apart from files' and the preview's.
const KEYS: u64 = 0x6A00_0000_0000_0000;

/// Each hill's line: how high it is at each column.
fn lines(look: &Look, (w, h): (usize, usize), t: f32, game: u8) -> Vec<[f32; 3]> {
    let gone = t * SPEED;
    let column = |x: usize| {
        let x = (x as f32 - w as f32 / 2.0) / h as f32;
        [0.0_f32, 1.0, 2.0].map(|i| {
            let (deep, wide) = (0.12 + 0.3 * i * i, 1.6 - 0.35 * i);
            let along = (x + gone * deep) * wide + 40.0 * (i + 1.0) + 7.0 * f32::from(game);
            let line =
                0.7 * hills(along * 1.7, look.rough) + 0.3 * hills(along * 5.1 + 9.0, look.rough);
            0.56 + 0.15 * i + 0.2 * (0.5 - line) * (1.0 - 0.1 * i)
        })
    };
    (0..w).map(column).collect()
}

/// Its sky, its moon and its hills.
fn ground(c: &mut Canvas, look: &Look, lines: &[[f32; 3]]) {
    let (w, h) = (c.w, c.h as f32);
    let [mx, my, mr] = look.hangs;
    for (row, px) in c.px.chunks_mut(w).enumerate() {
        let y = (c.top + row) as f32 / h;
        let k = (y / 0.72).clamp(0.0, 1.0);
        let sky = mix(look.high, look.low, k * k * (1.6 - 0.6 * k));
        for ((x, px), lines) in px.iter_mut().enumerate().zip(lines) {
            // The nearest hill that hides all behind it: nothing there is drawn.
            let over = lines.map(|line| (y - line) * h);
            let hides = (0..over.len()).rev().find(|n| over[*n] >= 1.0);
            if hides.is_none() {
                *px = sky;
                let d = far((x as f32 - w as f32 / 2.0) / h - mx, y - my) - mr;
                light(px, look.moon, (0.5 - d * h * 0.5).clamp(0.0, 0.92));
                light(px, look.moon, 0.34 / (1.0 + (d.max(0.0) * 9.0).powi(2)));
            }
            for (n, over) in over.into_iter().enumerate().skip(hides.unwrap_or(0)) {
                if over <= 0.0 {
                    continue;
                }
                let n = n as f32 / 2.0;
                // Mist lies at each one's foot, and light on its edge.
                let foot = (over / h / 0.3).min(1.0) * (1.0 - n);
                let body = mix(mix(look.far, look.near, n), look.low, 0.55 * foot);
                *px = mix(*px, body, over.min(1.0));
                if over < 3.0 {
                    light(px, look.light, 0.3 * (1.0 - over / 3.0) * (0.3 + 0.7 * n));
                }
            }
        }
    }
}

/// The rings: the half of each beyond the glider, or the half before it.
fn rings(c: &mut Canvas, look: &Look, gone: f32, near: bool) {
    let gap = RING as f32 * SPEED;
    let first = ((gone - 0.7) / gap).floor();
    for i in 0..3_u8 {
        let at = (first + f32::from(i)) * gap;
        let x = GLIDER + at - gone;
        // Flown through, one opens and fades.
        let past = ((gone - at) / (0.34 * gap)).max(0.0);
        let k = 1.0 / (1.0 + past * past * 14.0);
        let (rx, ry) = (0.05 + 0.13 * past, 0.13 + 0.12 * past);
        let lit = if past > 0.0 { 1.0 } else { 0.62 };
        c.near((x, path(at)), (rx + 0.12, ry + 0.12), |dx, dy, px| {
            if (dx > 0.0) == near {
                return;
            }
            let r = far(dx / rx, dy / ry);
            let d = (r - 1.0) * rx.min(ry) * (0.6 + 0.8 * (dy / ry).abs().min(1.0));
            let line = 1.0 / (1.0 + (d / 0.0045).powi(4));
            let glow = 0.35 / (1.0 + (d / 0.022).powi(2));
            let edge = (1.0 - ((r - 1.0) / 2.0).max(0.0)).max(0.0);
            light(px, look.light, (line + glow * edge) * k * lit);
        });
        if past > 0.0 && near {
            c.near((GLIDER, path(at)), (0.5, 0.5), |dx, dy, px| {
                let d = far(dx, dy);
                let fall = (1.0 - d / 0.5).max(0.0);
                light(px, look.light, fall * fall * k * 0.75);
            });
        }
    }
}

/// The glider, its nose along its path.
fn glider(c: &mut Canvas, look: &Look, gone: f32) {
    let rise = (path(gone + 0.02) - path(gone - 0.02)) / 0.04;
    let (sin, cos) = rise.atan().sin_cos();
    let flap = 0.8 + 0.2 * (gone * TAU).sin();
    let aa = c.h as f32;
    c.near((GLIDER, path(gone)), (0.16, 0.16), |dx, dy, px| {
        let (u, v) = (dx * cos + dy * sin, dy * cos - dx * sin);
        let halo = 1.0 / (1.0 + (far(dx, dy) / 0.022).powi(2));
        light(
            px,
            look.light,
            0.5 * halo * (1.0 - far(dx, dy) / 0.16).max(0.0),
        );
        // Along it from its tail, 0 to 1: a dart, and a wing swept back from it.
        let along = (u + 0.05) / 0.1;
        let body = 0.011 * (1.0 - along).max(0.0) * (along * 5.0).min(1.0);
        let wing = ((0.75 - along).max(0.0) * (along * 3.0).clamp(0.0, 1.0)) * 0.07 * flap;
        let d = (v.abs() - body).min((v + 0.004).abs().max(-v - wing).max(v - 0.004));
        let inside = (0.0..=1.0).contains(&along);
        if inside {
            let k = (0.5 - d * aa).clamp(0.0, 1.0);
            *px = mix(*px, [250.0, 252.0, 255.0], k);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A frame is as big as it says, the same each time, and another a moment later.
    #[test]
    fn a_frame_is_its_time_and_nothing_else() {
        for game in Game::ALL {
            let a = frame(game, 3.0, 90);
            assert_eq!((a.width, a.height), (160, 90));
            assert_eq!(a.bgra.len(), 160 * 90 * 4);
            assert_eq!(a, frame(game, 3.0, 90));
            // In parts it is the same picture: no seam where they meet.
            let whole = frame(game, 3.0, 180);
            let mut one = vec![255; whole.bgra.len()];
            let lines = lines(&game.look(), (320, 180), 3.0, game as u8);
            part(&game.look(), &lines, (320, 180), 3.0, 0, &mut one);
            assert!(whole.bgra[..] == one[..]);
            let b = frame(game, 3.2, 90);
            assert!(a.key != b.key && a.bgra != b.bgra);
        }
    }

    /// It is loudest as a ring is flown through.
    #[test]
    fn a_ring_is_heard() {
        assert!(loudness(RING + 0.01) > 3.0 * loudness(RING - 0.1));
    }
}
