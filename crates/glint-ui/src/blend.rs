//! How the window and its snapshots blend.
//!
//! The window blends in linear light; the snapshots (`sheet::raster`, tiny-skia) in
//! sRGB. Where a soft edge or a faint ink lies on a ground both know, the window lays
//! it down at the coverage that reads as the snapshots' ([`cover`]). Where what lies
//! under is unknown (a picture), both renderers blend as the window does, with the
//! same numbers, so they agree whatever is under.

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
}
