//! How the window and its snapshots blend.
//!
//! The window blends in linear light; the snapshots (`sheet::raster`, tiny-skia) in
//! sRGB. Where a soft edge or a faint ink lies on a ground both know, the window lays
//! it down at the coverage that reads as the snapshots' ([`cover`]). Where what lies
//! under is unknown (a picture), both renderers blend as the window does, with the
//! same numbers, so they agree whatever is under.

/// What light of luminance `lum` behind glass is dimmed by, so none shows through
/// brighter than `most`: nothing up to half of that, then ever more, with no edge where
/// it starts. `most` 0 dims nothing.
pub fn held_back(lum: f32, most: f32) -> f32 {
    let knee = 0.5 * most;
    if most <= 0.0 || lum <= knee {
        return 1.0;
    }
    (knee + knee * (1.0 - (-(lum - knee) / knee).exp())) / lum
}

/// A color's luminance in linear light.
pub fn luminance(c: glint_core::tokens::Color) -> f64 {
    let [r, g, b] = c.to_linear();
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// The coverage that, blended in linear light (the window), gives what coverage
/// `a` gives blended in sRGB (the snapshots, and most text): for ink and ground of
/// linear luminance `ink` and `ground`. Linear light alone makes a glyph's soft
/// edge read heavy on dark and thin on light. The GPU's shader mirrors
/// this (`glyph_cover`).
pub fn cover(a: f64, ink: f64, ground: f64) -> f64 {
    let (t, g) = (encode(ink), encode(ground));
    if (t - g).abs() < 1e-3 {
        return a;
    }
    ((glint_core::srgb::decode(g + a * (t - g)) - ground) / (ink - ground)).clamp(0.0, 1.0)
}

/// Linear light to sRGB, 0 to 1.
pub(crate) fn encode(c: f64) -> f64 {
    glint_core::srgb::encode(c.clamp(0.0, 1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The worst difference (of 255) between a glyph edge blended in sRGB, and
    /// blended in linear light at the coverage `fix` gives, for ink over each ground.
    fn worst(
        ink: glint_core::tokens::Color,
        grounds: &[glint_core::tokens::Color],
        fix: impl Fn(f64) -> f64,
    ) -> f64 {
        let ink_l = ink.to_linear();
        let ink_s = [ink.r, ink.g, ink.b].map(f64::from);
        let mut worst = 0.0f64;
        for g in grounds {
            let (g_l, g_s) = (g.to_linear(), [g.r, g.g, g.b].map(f64::from));
            for i in 0..=100 {
                let a = f64::from(i) / 100.0;
                let c = fix(a);
                for ch in 0..3 {
                    let want = ink_s[ch] * a + g_s[ch] * (1.0 - a);
                    let got = encode(ink_l[ch] * c + g_l[ch] * (1.0 - c)) * 255.0;
                    worst = worst.max((got - want).abs());
                }
            }
        }
        worst
    }

    #[test]
    fn a_glyph_edge_blended_in_linear_light_reads_as_in_srgb() {
        use glint_core::tokens::{Color, Theme, Tokens};
        let tokens = Tokens::builtin();
        let near = |c: Color, by: i16| {
            let m = |v: u8| (i16::from(v) + by).clamp(0, 255) as u8;
            Color {
                r: m(c.r),
                g: m(c.g),
                b: m(c.b),
            }
        };
        for theme in [Theme::Dark, Theme::Light] {
            let p = tokens.palette(theme);
            // Text stands on glass a little lighter or darker than the ground.
            let grounds: Vec<Color> = [-16, -8, 0, 8, 16, 24]
                .iter()
                .map(|by| near(p.ground, *by))
                .collect();
            for ink in [p.text_primary, p.text_secondary] {
                let raw = worst(ink, &grounds, |a| a);
                let fixed = worst(ink, &grounds, |a| {
                    cover(a, luminance(ink), luminance(p.ground))
                });
                assert!(raw > 30.0, "{theme:?}: uncorrected is far off ({raw})");
                assert!(fixed < 14.0, "{theme:?} {ink:?}: {fixed} (was {raw})");
            }
            // Text on the accent stands on it exactly.
            let accent = tokens.accent(theme);
            let on = worst(p.on_accent, &[accent], |a| {
                cover(a, luminance(p.on_accent), luminance(accent))
            });
            assert!(on < 21.0, "{theme:?} on accent: {on}");
        }
        // No ground to speak of: coverage as it was.
        assert_eq!(cover(0.4, 0.2, 0.2), 0.4);
        assert_eq!(cover(0.0, 0.9, 0.01), 0.0);
        assert!((cover(1.0, 0.9, 0.01) - 1.0).abs() < 1e-12);
    }

    /// Over a white game as over a black one, what is on the lightest glass reads: its
    /// text, and the quieter ink of its icons.
    #[test]
    fn ink_on_glass_reads_over_any_picture() {
        use glint_core::tokens::{Color, Theme, Tokens};
        let tokens = Tokens::builtin();
        let clearest = tokens.glass.surface.chrome.alpha;
        for theme in [Theme::Dark, Theme::Light] {
            let (glass, p) = (tokens.glass_theme(theme), tokens.palette(theme));
            for picture in [0.0, 0.05, 0.2, 0.5, 1.0] {
                let held = f64::from(held_back(picture as f32, glass.behind as f32));
                let behind = picture * held;
                let ground = behind + (luminance(glass.tint) - behind) * clearest;
                let reads = |ink: Color| {
                    let (a, b) = (luminance(ink) + 0.05, ground + 0.05);
                    a.max(b) / a.min(b)
                };
                let (text, icon) = (reads(p.text_primary), reads(p.text_secondary));
                assert!(text >= 4.5, "{theme:?} over {picture}: {text:.1}");
                assert!(icon >= 3.0, "{theme:?} over {picture}: {icon:.1}");
            }
        }
        // Dark pictures are as they were, and brighter is never darker.
        assert_eq!(held_back(0.07, 0.16), 1.0);
        let shown = |lum: f32| lum * held_back(lum, 0.16);
        for i in 0..100 {
            assert!(shown(i as f32 / 100.0) < shown((i + 1) as f32 / 100.0) + 1e-6);
        }
    }
}
