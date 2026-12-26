//! The sky: a vertical gradient lit by three soft fields of light:
//! a cool light high on the right, a warm light low on
//! the left and a faint pearl bloom between them, breathing slowly on the ambient
//! clock. Pure math. The CPU raster draws it with [`color`]; the GPU's backdrop
//! (`gpu/glass.wgsl`, `fs_backdrop`) evaluates the same formula on the [`Light`]s
//! [`lights`] gives it, so the goldens show the window's sky.
//!
//! A light is a Gaussian field over an ellipse: full at its center, about an eighth of
//! that at its edge (its `size`), mixed over the sky in order. No edges, no rays:
//! only gradients, so it reads as light, not as a shape.
//!
//! In Studio the lights take their hues from the canvas: [`hue`] is the
//! hue a seen color lends, and [`lend`] gives it to a light, which keeps its own
//! lightness, so text on the sky reads whatever the canvas shows.

use std::f64::consts::TAU;

use glint_core::tokens::{Color, Theme, Tokens};
use serde::Serialize;

/// How fast a light falls off: `exp(-FALLOFF * r²)`, `r` 1 at its size.
pub const FALLOFF: f64 = 2.0;

/// The sky at one instant: where the lights' drift is, and the colors the canvas
/// lends its lights.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct Sky {
    /// Seconds on the ambient clock.
    pub time: f64,
    /// The lights' colors (sRGB, 0 to 1) where Studio's canvas lends them hues;
    /// the palette's while it does not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub colors: Option<[[f64; 3]; 3]>,
}

/// The lights' colors under `sky`: what the canvas lends, else the palette's.
pub fn colors(tokens: &Tokens, theme: Theme, sky: &Sky) -> [[f64; 3]; 3] {
    sky.colors
        .unwrap_or_else(|| tokens.palette(theme).lights.map(rgb))
}

/// One light at one instant, already drifted, so both renderers evaluate
/// [`color`] the same way.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Light {
    /// Its center: fractions of the width and height.
    pub at: (f64, f64),
    /// Where it has fallen to about an eighth: fractions of the width and height.
    pub size: (f64, f64),
    /// Its strength, times its color's alpha.
    pub strength: f64,
}

/// Where light `i` stands at rest in `theme`: the palette's place for it, else
/// `sky.lights`' own.
pub fn place(tokens: &Tokens, theme: Theme, i: usize) -> [f64; 2] {
    let own = tokens.sky.lights.get(i).map_or([0.5, 0.5], |l| l.at);
    tokens
        .palette(theme)
        .places
        .and_then(|at| at.get(i).copied())
        .unwrap_or(own)
}

/// The lights of `theme` `t` seconds into the drift. Each breathes
/// out and back once per drift, from its own phase: it moves by `sky.drift` and
/// grows by `sky.breathe`, so the sky never stands still and never visibly moves.
pub fn lights(tokens: &Tokens, theme: Theme, t: f64) -> Vec<Light> {
    let k = &tokens.sky;
    k.lights
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let phase = (TAU * t / k.drift_seconds + l.phase).rem_euclid(TAU);
            // -1 to 1 and back, smoothly: out and back once per drift.
            let swing = -phase.cos();
            let grow = 1.0 + k.breathe * (0.5 + 0.5 * swing);
            let base = place(tokens, theme, i);
            let at = (base[0] + k.drift[0] * swing, base[1] + k.drift[1] * swing);
            Light {
                at,
                size: (l.size[0] * grow, l.size[1] * grow),
                strength: 1.0,
            }
        })
        .collect()
}

fn smoothstep(e0: f64, e1: f64, x: f64) -> f64 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn mix(a: [f64; 3], b: [f64; 3], t: f64) -> [f64; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

/// A color as 0 to 1 channels.
pub fn rgb(c: Color) -> [f64; 3] {
    [
        f64::from(c.r) / 255.0,
        f64::from(c.g) / 255.0,
        f64::from(c.b) / 255.0,
    ]
}

/// How much `light` lights the point `(u, v)` (fractions of the width and height):
/// 1 at its center, about an eighth at its size.
pub fn field(light: &Light, u: f64, v: f64) -> f64 {
    let dx = (u - light.at.0) / light.size.0.max(1e-6);
    let dy = (v - light.at.1) / light.size.1.max(1e-6);
    (-FALLOFF * (dx * dx + dy * dy)).exp()
}

/// The sky's color at `(u, v)`, fractions of the window (v down), with `lights` over
/// it in the palette's colors: 0 to 1 sRGB channels.
pub fn color(tokens: &Tokens, theme: Theme, lights: &[Light], u: f64, v: f64) -> [f64; 3] {
    let colors = tokens.palette(theme).lights.map(rgb);
    color_lit(tokens, theme, &colors, lights, u, v)
}

/// The sky's color at `(u, v)` with `lights` over it in `colors`: the gradient first;
/// then, at dawn, the warm light's haze over the lower part; then each light in order.
pub fn color_lit(
    tokens: &Tokens,
    theme: Theme,
    colors: &[[f64; 3]; 3],
    lights: &[Light],
    u: f64,
    v: f64,
) -> [f64; 3] {
    let ground = gradient(tokens, theme, colors, v);
    light_over(tokens, theme, colors, lights, ground, u, v)
}

/// The sky's gradient `v` down (a fraction of the height), with the dawn's haze over
/// its lower part: what its lights fall on, the same all along a row.
pub fn gradient(tokens: &Tokens, theme: Theme, colors: &[[f64; 3]; 3], v: f64) -> [f64; 3] {
    let p = tokens.palette(theme);
    let sky = p.sky.map(rgb);
    let c = mix(sky[0], sky[1], smoothstep(0.0, 0.55, v));
    let c = mix(c, sky[2], smoothstep(0.55, 1.0, v));
    mix(
        c,
        colors[1],
        (p.haze * p.light_alpha[1] * smoothstep(0.55, 1.0, v)).clamp(0.0, 1.0),
    )
}

/// `ground` (the [`gradient`] at `v`) with each of `lights` over it at `(u, v)`, in
/// order, in `colors`.
pub fn light_over(
    tokens: &Tokens,
    theme: Theme,
    colors: &[[f64; 3]; 3],
    lights: &[Light],
    ground: [f64; 3],
    u: f64,
    v: f64,
) -> [f64; 3] {
    let p = tokens.palette(theme);
    let mut c = ground;
    for (i, light) in lights.iter().enumerate().take(3) {
        let a = p.light_alpha[i] * light.strength * field(light, u, v);
        c = mix(c, colors[i], a.clamp(0.0, 1.0));
    }
    c
}

// ---- lent hues --------------------------------------------------------------------
// OKLab (Björn Ottosson, 2020): a lightness and two opponent axes, a and b, in which
// equal steps look equal. The matrices are the space's definition, not tuning.

use glint_core::srgb::{decode as to_linear, encode as to_gamma};

/// An sRGB color (0 to 1) in OKLab: lightness, a, b.
pub fn oklab(c: [f64; 3]) -> [f64; 3] {
    let [r, g, b] = c.map(to_linear);
    let l = (0.412_221_470_8 * r + 0.536_332_536_3 * g + 0.051_445_992_9 * b).cbrt();
    let m = (0.211_903_498_2 * r + 0.680_699_545_1 * g + 0.107_396_956_6 * b).cbrt();
    let s = (0.088_302_461_9 * r + 0.281_718_837_6 * g + 0.629_978_700_5 * b).cbrt();
    [
        0.210_454_255_3 * l + 0.793_617_785_0 * m - 0.004_072_046_8 * s,
        1.977_998_495_1 * l - 2.428_592_205_0 * m + 0.450_593_709_9 * s,
        0.025_904_037_1 * l + 0.782_771_766_2 * m - 0.808_675_766_0 * s,
    ]
}

/// An OKLab color in linear sRGB, which may fall outside 0 to 1.
fn linear_of(lab: [f64; 3]) -> [f64; 3] {
    let [l0, a, b] = lab;
    let l = (l0 + 0.396_337_777_4 * a + 0.215_803_757_3 * b).powi(3);
    let m = (l0 - 0.105_561_345_8 * a - 0.063_854_172_8 * b).powi(3);
    let s = (l0 - 0.089_484_177_5 * a - 1.291_485_548_0 * b).powi(3);
    [
        4.076_741_662_1 * l - 3.307_711_591_3 * m + 0.230_969_929_2 * s,
        -1.268_438_004_6 * l + 2.609_757_401_1 * m - 0.341_319_396_5 * s,
        -0.004_196_086_3 * l - 0.703_418_614_7 * m + 1.707_614_701_0 * s,
    ]
}

/// An OKLab color in sRGB (0 to 1). One the screen cannot show keeps its lightness
/// and hue and loses chroma until it can.
pub fn srgb(lab: [f64; 3]) -> [f64; 3] {
    let shows = |c: &[f64; 3]| c.iter().all(|v| (-1e-9..=1.0 + 1e-9).contains(v));
    let at = |k: f64| linear_of([lab[0], lab[1] * k, lab[2] * k]);
    let mut c = at(1.0);
    if !shows(&c) {
        let (mut lo, mut hi) = (0.0, 1.0);
        for _ in 0..24 {
            let mid = (lo + hi) / 2.0;
            if shows(&at(mid)) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        c = at(lo);
    }
    c.map(|v| to_gamma(v.clamp(0.0, 1.0)))
}

/// The hue a seen color lends a light: its OKLab a and b, times `gain`,
/// held to `chroma`. A grey lends none.
pub fn hue(seen: [f64; 3], gain: f64, chroma: f64) -> [f64; 2] {
    let [_, a, b] = oklab(seen);
    let (a, b) = (a * gain, b * gain);
    let c = a.hypot(b);
    let k = if c > chroma {
        chroma / c.max(1e-12)
    } else {
        1.0
    };
    [a * k, b * k]
}

/// A light's `own` color lent a hue: `glow` is the hue's a and b already times its
/// share, then that share, 0 to 1, of the light's color it takes. The light keeps its
/// own lightness. Linear in `glow`, so mixing two glows mixes what they lend.
pub fn lend(own: [f64; 3], glow: [f64; 3]) -> [f64; 3] {
    let [l, a, b] = oklab(own);
    let w = glow[2].clamp(0.0, 1.0);
    srgb([l, a * (1.0 - w) + glow[0], b * (1.0 - w) + glow[1]])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rest(tokens: &Tokens, theme: Theme, t: f64) -> Vec<Light> {
        lights(tokens, theme, t)
    }

    #[test]
    fn cool_light_is_high_on_the_right_and_warm_low_on_the_left() {
        let tokens = Tokens::builtin();
        let lit = |theme: Theme, u: f64, v: f64| {
            let c = color(&tokens, theme, &rest(&tokens, theme, 0.0), u, v);
            let base = color(&tokens, theme, &[], u, v);
            (0..3).map(|i| (c[i] - base[i]).abs()).sum::<f64>()
        };
        // At dawn: the cool light high on the right, the warm one low on the left,
        // bluer and redder than they are anything else.
        let dawn = Theme::Light;
        assert!(
            lit(dawn, 0.8, 0.1) > lit(dawn, 0.2, 0.1),
            "cool light on the right"
        );
        assert!(
            lit(dawn, 0.15, 0.9) > lit(dawn, 0.85, 0.9),
            "warm light on the left"
        );
        let now = rest(&tokens, dawn, 0.0);
        let c = color(&tokens, dawn, &now, 0.8, 0.1);
        assert!(c[2] > c[0], "{c:?}");
        let w = color(&tokens, dawn, &now, 0.12, 0.92);
        let base = color(&tokens, dawn, &[], 0.12, 0.92);
        assert!(w[0] - base[0] > w[2] - base[2], "{w:?}");
        // At night: indigo high on the right, near #191D36 where it is
        // strongest, and a violet-blue glow low on the right; the left stays the
        // midnight base.
        let night = Theme::Dark;
        assert!(
            lit(night, 0.85, 0.05) > lit(night, 0.15, 0.05),
            "indigo on the right"
        );
        assert!(
            lit(night, 0.9, 0.95) > lit(night, 0.1, 0.95),
            "the glow on the right"
        );
        let now = rest(&tokens, night, 0.0);
        let corner = color(&tokens, night, &now, 0.88, 0.02).map(|x| (x * 255.0).round());
        let indigo = [25.0, 29.0, 54.0];
        assert!(
            (0..3).all(|i| (corner[i] - indigo[i]).abs() <= 6.0),
            "{corner:?}"
        );
        let g = color(&tokens, night, &now, 0.96, 0.98);
        let base = color(&tokens, night, &[], 0.96, 0.98);
        assert!(g[2] - base[2] > g[1] - base[1], "violet-blue: {g:?}");
        let plain = color(&tokens, night, &[], 0.5, 0.5);
        assert!(plain.iter().all(|x| (0.0..=1.0).contains(x)));
    }

    #[test]
    fn the_drift_is_continuous_and_repeats_after_a_whole_breath() {
        let tokens = Tokens::builtin();
        let at = |t: f64| {
            color(
                &tokens,
                Theme::Dark,
                &rest(&tokens, Theme::Dark, t),
                0.8,
                0.15,
            )
        };
        let a = at(10.0);
        let b = at(10.0 + 1.0 / 30.0);
        let step = (0..3).map(|i| (a[i] - b[i]).abs()).fold(0.0, f64::max);
        assert!(step < 0.002, "one ambient frame moves the sky {step}");
        let later = at(10.0 + 7.0 * tokens.sky.drift_seconds);
        let same = (0..3).map(|i| (a[i] - later[i]).abs()).fold(0.0, f64::max);
        assert!(same < 1e-6, "{same}");
        // It does move over a breath.
        let half = at(10.0 + tokens.sky.drift_seconds / 2.0);
        let moved = (0..3).map(|i| (a[i] - half[i]).abs()).fold(0.0, f64::max);
        assert!(moved > 1e-3, "{moved}");
    }

    fn luminance(c: [f64; 3]) -> f64 {
        let ch = glint_core::srgb::decode;
        0.2126 * ch(c[0]) + 0.7152 * ch(c[1]) + 0.0722 * ch(c[2])
    }

    fn contrast(a: [f64; 3], b: [f64; 3]) -> f64 {
        let (x, y) = (luminance(a), luminance(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    /// Every point of the sky over a whole breath, in a grid.
    fn every_point(tokens: &Tokens, theme: Theme) -> Vec<[f64; 3]> {
        every_point_lit(tokens, theme, &tokens.palette(theme).lights.map(rgb))
    }

    /// Every point of the sky over a whole breath, its lights in `colors`.
    fn every_point_lit(tokens: &Tokens, theme: Theme, colors: &[[f64; 3]; 3]) -> Vec<[f64; 3]> {
        let (cols, rows, steps) = (32, 20, 24);
        let mut out = Vec::new();
        for step in 0..steps {
            let t = tokens.sky.drift_seconds * f64::from(step) / f64::from(steps);
            let now = rest(tokens, theme, t);
            for y in 0..rows {
                for x in 0..cols {
                    let (u, v) = (
                        (f64::from(x) + 0.5) / f64::from(cols),
                        (f64::from(y) + 0.5) / f64::from(rows),
                    );
                    out.push(color_lit(tokens, theme, colors, &now, u, v));
                }
            }
        }
        out
    }

    #[test]
    fn primary_text_reads_on_the_sky_at_every_moment_of_the_drift() {
        let tokens = Tokens::builtin();
        for theme in [Theme::Dark, Theme::Light] {
            let text = rgb(tokens.palette(theme).text_primary);
            let worst = every_point(&tokens, theme)
                .into_iter()
                .map(|c| contrast(text, c))
                .fold(f64::MAX, f64::min);
            assert!(worst >= 4.5, "{theme:?}: {worst:.2}");
        }
    }

    #[test]
    fn text_on_glass_reads_over_the_brightest_sky() {
        // Glass is clear, so the worst case is its tint over the sky's
        // brightest (dark) or darkest (light) point, blur aside. Mixed in sRGB, the
        // stricter of the two mixes (light shows through more than it does in linear).
        let tokens = Tokens::builtin();
        for theme in [Theme::Dark, Theme::Light] {
            let p = tokens.palette(theme);
            let tint = rgb(tokens.glass_theme(theme).tint);
            let points = every_point(&tokens, theme);
            let s = &tokens.glass.surface;
            for (name, alpha) in [
                ("chrome", s.chrome.alpha),
                ("card", s.card.alpha),
                ("popover", s.popover.alpha),
            ] {
                for (ink, need) in [(p.text_primary, 7.0), (p.text_secondary, 4.5)] {
                    let ink = rgb(ink);
                    let worst = points
                        .iter()
                        .map(|c| contrast(ink, mix(*c, tint, alpha)))
                        .fold(f64::MAX, f64::min);
                    assert!(worst >= need, "{theme:?} {name}: {worst:.2} < {need}");
                }
            }
        }
    }

    #[test]
    fn a_swatch_like_the_glass_still_shows_its_ring() {
        // A white text's swatch on light glass, a black color's on dark: 3 to 1 is
        // what a control's edge needs to be seen.
        let tokens = Tokens::builtin();
        for (theme, color) in [(Theme::Dark, [0.0; 3]), (Theme::Light, [1.0; 3])] {
            let ink = rgb(tokens.palette(theme).text_secondary);
            let rim = mix(color, ink, tokens.look.swatch_rim);
            let glass = rgb(tokens.glass_theme(theme).tint);
            for (name, beside) in [("color", color), ("glass", glass)] {
                let seen = contrast(rim, beside);
                assert!(seen >= 3.0, "{theme:?} on the {name}: {seen:.2}");
            }
        }
    }

    #[test]
    fn the_sky_has_its_gradient_where_no_light_reaches() {
        let tokens = Tokens::builtin();
        for theme in [Theme::Dark, Theme::Light] {
            let top = color(&tokens, theme, &[], 0.5, 0.0);
            assert_eq!(top, rgb(tokens.palette(theme).sky[0]));
        }
    }

    /// What a canvas of `seen` everywhere lends each light, wholly.
    fn lent(tokens: &Tokens, theme: Theme, seen: [f64; 3]) -> [[f64; 3]; 3] {
        let k = &tokens.sky.ambient;
        let own = tokens.palette(theme).lights.map(rgb);
        let [a, b] = hue(seen, k.gain, k.chroma);
        own.map(|c| lend(c, [a, b, 1.0]))
    }

    const SEEN: [[f64; 3]; 10] = [
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, 1.0, 0.0],
        [0.0, 1.0, 1.0],
        [1.0, 0.0, 1.0],
        [1.0, 0.5, 0.1],
        [1.0, 1.0, 1.0],
        [0.0, 0.0, 0.0],
        [0.5, 0.5, 0.5],
    ];

    #[test]
    fn oklab_goes_there_and_back() {
        for c in SEEN.into_iter().chain([[0.2, 0.4, 0.6], [0.9, 0.7, 0.85]]) {
            let back = srgb(oklab(c));
            let off = (0..3).map(|i| (back[i] - c[i]).abs()).fold(0.0, f64::max);
            // Well under one step of 255: the published matrices' own precision.
            assert!(off < 1e-4, "{c:?} {back:?}");
        }
        // White is all lightness, no hue.
        let [l, a, b] = oklab([1.0, 1.0, 1.0]);
        assert!((l - 1.0).abs() < 1e-6 && a.abs() < 1e-6 && b.abs() < 1e-6);
    }

    #[test]
    fn a_lent_hue_keeps_the_light_s_lightness_and_takes_the_canvas_s_hue() {
        let tokens = Tokens::builtin();
        for theme in [Theme::Dark, Theme::Light] {
            let own = tokens.palette(theme).lights.map(rgb);
            let lit = lent(&tokens, theme, [1.0, 0.4, 0.0]);
            for (o, c) in own.iter().zip(&lit) {
                let (lo, lc) = (oklab(*o)[0], oklab(*c)[0]);
                assert!((lo - lc).abs() < 1e-3, "{theme:?}: {lo} {lc}");
            }
            // The cool light turns warm (where its lightness leaves room for a hue).
            let [_, a, b] = oklab(lit[0]);
            assert!(a > 0.0 && b > 0.0, "{theme:?}: {:?}", lit[0]);
        }
        // A grey lends no hue: the light goes grey at its own lightness.
        let k = &tokens.sky.ambient;
        assert_eq!(
            hue([0.5, 0.5, 0.5], k.gain, k.chroma).map(|v| v.abs() < 1e-6),
            [true; 2]
        );
        // Lending nothing changes nothing.
        let own = tokens.palette(Theme::Dark).lights.map(rgb);
        let same = lend(own[0], [0.0; 3]);
        assert!((0..3).all(|i| (same[i] - own[0][i]).abs() < 1e-6));
    }

    #[test]
    fn text_reads_on_the_sky_whatever_the_canvas_lends_it() {
        let tokens = Tokens::builtin();
        for theme in [Theme::Dark, Theme::Light] {
            let p = tokens.palette(theme);
            let tint = rgb(tokens.glass_theme(theme).tint);
            let alpha = tokens
                .glass
                .surface
                .chrome
                .alpha
                .min(tokens.glass.surface.card.alpha);
            for seen in SEEN {
                let points = every_point_lit(&tokens, theme, &lent(&tokens, theme, seen));
                let text = rgb(p.text_primary);
                let worst = points
                    .iter()
                    .map(|c| contrast(text, *c))
                    .fold(f64::MAX, f64::min);
                assert!(worst >= 4.5, "{theme:?} {seen:?}: {worst:.2}");
                for (ink, need) in [(p.text_primary, 7.0), (p.text_secondary, 4.5)] {
                    let ink = rgb(ink);
                    let worst = points
                        .iter()
                        .map(|c| contrast(ink, mix(*c, tint, alpha)))
                        .fold(f64::MAX, f64::min);
                    assert!(
                        worst >= need,
                        "{theme:?} {seen:?} glass: {worst:.2} < {need}"
                    );
                }
            }
        }
    }
}
