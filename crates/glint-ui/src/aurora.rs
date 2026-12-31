//! Northern lights over still water: the ground the welcome plays on. Three veils of
//! light hang over a horizon, a few stars breathe above them, and the water under it
//! gives them back, bent by its ripples.
//!
//! Each pixel's light is a function of it here ([`Aurora::light`]), which the CPU
//! raster calls and `glass.wgsl` (kind 19) repeats in the same single-precision sums,
//! so the two match. Always the night's colors: it is a stage, whatever the theme.

use glint_core::tokens::Color;
use serde::Serialize;

use crate::scene::Rect;
use crate::welcome::Mapped;

/// The colors of one sky, sRGB, from the night above it to its brightest light.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Hues {
    /// High above.
    pub void: [f64; 3],
    /// Low down, near the horizon.
    pub deep: [f64; 3],
    /// The veils' tops, and the mist.
    pub glow: [f64; 3],
    /// The veils' middles.
    pub veil: [f64; 3],
    /// Their hems, the stars and the light on the water.
    pub crest: [f64; 3],
}

impl Hues {
    /// The hues of five colors, in the order of the fields.
    pub fn of(colors: [Color; 5]) -> Self {
        let [void, deep, glow, veil, crest] = colors.map(crate::sky::rgb);
        Self {
            void,
            deep,
            glow,
            veil,
            crest,
        }
    }

    /// `k` of the way to `other`, each color through light rather than through grey.
    #[must_use]
    pub fn toward(&self, other: &Self, k: f64) -> Self {
        let mix = |a: [f64; 3], b: [f64; 3]| {
            let (a, b) = (crate::sky::oklab(a), crate::sky::oklab(b));
            crate::sky::srgb([0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * k))
        };
        if k <= 0.0 {
            return *self;
        }
        if k >= 1.0 {
            return *other;
        }
        Self {
            void: mix(self.void, other.void),
            deep: mix(self.deep, other.deep),
            glow: mix(self.glow, other.glow),
            veil: mix(self.veil, other.veil),
            crest: mix(self.crest, other.crest),
        }
    }
}

/// The lights at one instant.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Aurora {
    /// What it fills.
    pub window: Rect,
    /// Seconds on its clock.
    pub time: f64,
    /// Where the water starts, a share of the height from the top.
    pub horizon: f64,
    /// How strong the veils are, 1 as at rest.
    pub strength: f64,
    /// How far the view has moved across, in heights.
    pub across: f64,
    /// Its colors.
    pub hues: Hues,
}

impl Mapped for Aurora {
    fn mapped(&self, f: &impl Fn((f64, f64)) -> (f64, f64), k: f64) -> Self {
        let (x, y) = f((self.window.x, self.window.y));
        Self {
            window: Rect::new(x, y, self.window.w * k, self.window.h * k),
            ..*self
        }
    }
}

type Rgb = [f32; 3];

fn hash(p: [f32; 2]) -> f32 {
    let q = [p[0], p[1], p[0]].map(|v| (v * 0.1031).rem_euclid(1.0));
    let d = q[0] * (q[1] + 33.33) + q[1] * (q[2] + 33.33) + q[2] * (q[0] + 33.33);
    let q = q.map(|v| v + d);
    ((q[0] + q[1]) * q[2]).rem_euclid(1.0)
}

fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Smooth noise, 0 to 1, one lattice step a unit.
fn noise(p: [f32; 2]) -> f32 {
    let i = p.map(f32::floor);
    let u = [p[0] - i[0], p[1] - i[1]].map(|f| f * f * f * (f * (f * 6.0 - 15.0) + 10.0));
    let at = |x: f32, y: f32| hash([i[0] + x, i[1] + y]);
    mix(
        mix(at(0.0, 0.0), at(1.0, 0.0), u[0]),
        mix(at(0.0, 1.0), at(1.0, 1.0), u[0]),
        u[1],
    )
}

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn blend(a: Rgb, b: Rgb, t: f32) -> Rgb {
    [0, 1, 2].map(|i| mix(a[i], b[i], t))
}

fn add(c: &mut Rgb, light: Rgb, k: f32) {
    for (c, l) in c.iter_mut().zip(light) {
        *c += l * k;
    }
}

/// An [`Aurora`] ready to light pixels: its colors in linear light.
#[derive(Clone, Copy, Debug)]
pub struct Lit {
    pub(crate) time: f32,
    pub(crate) strength: f32,
    pub(crate) horizon: f32,
    pub(crate) across: f32,
    pub(crate) aspect: f32,
    pub(crate) void: Rgb,
    pub(crate) deep: Rgb,
    pub(crate) glow: Rgb,
    pub(crate) veil: Rgb,
    pub(crate) crest: Rgb,
}

impl Aurora {
    /// It, ready to light pixels.
    pub fn lit(&self) -> Lit {
        let linear = |c: [f64; 3]| c.map(|v| glint_core::srgb::decode(v) as f32);
        let h = &self.hues;
        Lit {
            time: self.time as f32,
            strength: self.strength as f32,
            horizon: self.horizon as f32,
            across: self.across as f32,
            aspect: (self.window.w / self.window.h.max(1e-6)) as f32,
            void: linear(h.void),
            deep: linear(h.deep),
            glow: linear(h.glow),
            veil: linear(h.veil),
            crest: linear(h.crest),
        }
    }
}

impl Lit {
    /// The sky `x` across and `e` over the horizon, both in heights; `fine` is how
    /// much of its stars and hems shows.
    fn sky(&self, x: f32, e: f32, fine: f32) -> Rgb {
        let t = self.time;
        let mut c = blend(
            self.deep.map(|v| v * 0.62),
            self.void,
            smoothstep(0.0, 0.75, e),
        );
        add(&mut c, self.glow, 0.16 * (-e * 5.0).exp());
        if fine > 0.0 {
            // A few stars, breathing.
            let p = [x * 46.0, e * 46.0];
            let cell = p.map(f32::floor);
            let h = hash([cell[0] + 3.1, cell[1] + 3.1]);
            if h > 0.9 {
                let at = [7.7, 19.3].map(|o| hash([cell[0] + o, cell[1] + o]) * 0.7 + 0.15);
                let d = [p[0] - cell[0] - at[0], p[1] - cell[1] - at[1]];
                let d = d[0] * d[0] + d[1] * d[1];
                let beat = 0.55 + 0.45 * (t * (1.1 + 2.0 * hash(cell)) + h * 90.0).sin();
                let k = (-d * 420.0).exp() * beat * fine * (h - 0.9) * 9.0;
                add(&mut c, self.crest, k * smoothstep(0.02, 0.25, e));
            }
        }
        for i in 0..3_u8 {
            let f = f32::from(i);
            let s = 1.7 + f * 2.37;
            let k = 1.0 + 0.22 * f;
            let slow = t * (0.05 + 0.014 * f);
            let u = x + (noise([x * 1.1 * k + s * 3.0, slow * 1.6]) - 0.5) * 0.42;
            // A hem that wanders, and rays that climb from it, leaning together.
            let hem = 0.13
                + 0.105 * f
                + 0.095 * (u * 1.75 * k + s * 1.9 + slow * 2.2).sin()
                + 0.04 * (u * 4.3 * k - s - slow * 3.4).sin();
            let d = e - hem;
            let lean = u + d * 0.1 * (s * 4.0).sin();
            let ray = 0.55 * noise([lean * 13.0 + s * 9.0, slow * 3.0])
                + 0.45 * noise([lean * 37.0 + 60.0 - s * 5.0, slow * 5.5 + 4.0]);
            let up = (-d.max(0.0) / (0.13 + 0.3 * ray * ray)).exp();
            let below = (d.min(0.0) * 17.0).exp() * 0.2;
            // Where a veil turns to the eye it gathers.
            let turn = 0.5 + 0.5 * (u * 2.3 + s * 5.1 + slow * 1.7).sin();
            let lit = (0.16 + 0.84 * turn * turn) * (0.5 + 0.8 * ray);
            let hue = (d / 0.42).clamp(0.0, 1.0);
            let v = blend(
                self.crest.map(|v| v * 0.8),
                self.veil,
                smoothstep(0.0, 0.22, hue),
            );
            let v = blend(v, self.glow, smoothstep(0.18, 0.95, hue));
            let k = (up * smoothstep(-0.03, 0.012, d) + below) * lit * self.strength;
            add(&mut c, v, k * (0.44 - 0.055 * f));
            let thread = d / 0.0055;
            let k = (-thread * thread).exp() * lit * lit * self.strength;
            add(&mut c, self.crest, k * 0.1 * fine);
        }
        c
    }

    /// The light at `(u, v)`, shares of the window across and down: linear.
    pub fn at(&self, u: f32, v: f32) -> Rgb {
        let t = self.time;
        let e = self.horizon - v;
        let x = (u - 0.5) * self.aspect + self.across;
        let mut c = if e >= 0.0 {
            self.sky(x, e, 1.0)
        } else {
            // The water, nearer the eye the further down: its ripples bend what it
            // gives back.
            let down = -e;
            let near = (down * 5.0).clamp(0.0, 1.0);
            let z = 0.5 / down.max(0.0006);
            let w = [(u - 0.5) * self.aspect * z * 1.6 + 200.0, z * 1.6 + 200.0];
            let n = |ax: f32, ay: f32, o: [f32; 2]| {
                noise([w[0] * ax + o[0] + 40.0, w[1] * ay + o[1] + 40.0]) - 0.5
            };
            let nx =
                n(4.6, 3.2, [t * 0.22, t * 0.1]) + 0.45 * near * n(15.0, 10.0, [-t * 0.5, t * 0.4]);
            let ny = n(3.8, 5.0, [9.0 - t * 0.12, t * 0.26])
                + 0.45 * near * n(12.0, 16.5, [t * 0.4, 3.0 + t * 0.6]);
            let e = down * (1.0 - 0.15 * near) + ny.abs() * (0.05 + 0.16 * near);
            let hit = self.sky(x + nx * (0.05 + 0.1 * near), e, 0.0);
            let shine = mix(0.42, 0.9, (-down * 8.3).exp());
            [hit[0] * shine * 0.86, hit[1] * shine * 0.95, hit[2] * shine]
        };
        // The far shore is only mist.
        let mist = (-e.abs() * 21.0).exp() * 0.2 * self.strength;
        add(&mut c, blend(self.glow, self.veil, 0.5), mist);
        c
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look() -> Aurora {
        Aurora {
            window: Rect::new(0.0, 0.0, 1600.0, 900.0),
            time: 3.0,
            horizon: 0.7,
            strength: 1.0,
            across: 0.0,
            hues: Hues {
                void: [0.0, 0.03, 0.08],
                deep: [0.03, 0.13, 0.21],
                glow: [0.05, 0.42, 0.47],
                veil: [0.18, 0.79, 0.65],
                crest: [0.64, 0.89, 0.8],
            },
        }
    }

    /// The sky is lit over the horizon, dark high above it, and its water gives back
    /// less than it is given.
    #[test]
    fn the_lights_hang_over_the_horizon_and_the_water_gives_them_back() {
        let lit = look().lit();
        let row = |v: f32| {
            let sum: f32 = (0..64)
                .map(|i| lit.at((i as f32 + 0.5) / 64.0, v).iter().sum::<f32>())
                .sum();
            sum / 64.0
        };
        assert!(row(0.55) > 1.5 * row(0.02), "{} {}", row(0.55), row(0.02));
        assert!(row(0.85) < row(0.55) && row(0.85) > 0.0);
    }

    /// It moves with its clock without a jump, and every light is a real one.
    #[test]
    fn the_lights_move_without_a_jump() {
        let (a, mut later) = (look(), look());
        later.time += 1.0 / 30.0;
        let (a, b) = (a.lit(), later.lit());
        for i in 0..400_u16 {
            let (u, v) = (f32::from(i % 20) / 20.0, f32::from(i / 20) / 20.0);
            let (a, b) = (a.at(u, v), b.at(u, v));
            for c in 0..3 {
                assert!(a[c].is_finite() && a[c] >= 0.0);
                assert!((a[c] - b[c]).abs() < 0.12, "{u} {v}: {a:?} {b:?}");
            }
        }
    }
}
