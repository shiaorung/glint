//! sRGB and linear light: the one pair of transfer functions the renderers, the sky,
//! the tokens' contrast checks and the recording's slide fade share.
//!
//! Neither clamps: a caller that wants 0 to 1 clamps first, so a color science step
//! that strays a little outside keeps its sign.

/// An sRGB component (0 to 1) in linear light.
pub fn decode(c: f64) -> f64 {
    if c <= 0.040_45 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// A component in linear light (0 to 1) as sRGB.
pub fn encode(c: f64) -> f64 {
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_byte_comes_back_through_linear_light() {
        for i in 0..=255u8 {
            let v = f64::from(i) / 255.0;
            assert!((encode(decode(v)) - v).abs() < 1e-9, "{i}");
        }
        assert_eq!((decode(0.0), decode(1.0)), (0.0, 1.0));
        assert!((encode(0.5) * 255.0 - 187.5).abs() < 0.1, "half the light");
    }
}
