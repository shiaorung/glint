//! A mixer strip's meter taking a burst of sound, a quieter
//! moment that changes nothing, a burst past full scale, then silence: each level
//! shows at once, falls at the token rate, and the loudest moment holds, then falls.

use std::time::Duration;

use glint_core::mixer::Level;
use glint_core::tokens::Tokens;

use super::{CueMark, NamedMotion, TierName, at};
use crate::meter::{Needles, bars};
use crate::scene::{Item, Rect, Scene, Surface};

const STAGE: (f64, f64) = (480.0, 64.0);

/// The script: when, in beats, and each side's peak and RMS (linear).
const TAKES: [(f64, [f32; 2], [f32; 2]); 3] = [
    (0.0, [0.9, 0.6], [0.35, 0.2]),
    (0.5, [0.2, 0.2], [0.05, 0.05]),
    (1.0, [1.4, 0.7], [0.5, 0.3]),
];

/// Filmed until everything but the hold has nearly fallen away.
const LENGTH_BEATS: f64 = 5.0;

/// The meter on its strip (constant tier: it moves whenever sound plays).
pub struct MeterFall;

impl NamedMotion for MeterFall {
    fn name(&self) -> &'static str {
        "meter"
    }

    fn tier(&self) -> TierName {
        TierName::Constant
    }

    fn stage(&self) -> (f64, f64) {
        STAGE
    }

    fn length(&self, tokens: &Tokens) -> Duration {
        tokens.beats(LENGTH_BEATS)
    }

    fn cues(&self, _tokens: &Tokens) -> Vec<CueMark> {
        Vec::new()
    }

    fn scene(&self, tokens: &Tokens, t: Duration) -> Scene {
        let (s, l) = (&tokens.space, &tokens.layout);
        let mut needles = Needles::default();
        for (beats, peak, rms) in TAKES {
            let when = tokens.beats(beats);
            if when <= t {
                needles.take(Level { peak, rms }, at(when), tokens);
            }
        }
        let panel = Rect::new(s.lg, s.lg, STAGE.0 - 2.0 * s.lg, STAGE.1 - 2.0 * s.lg);
        let h = 2.0 * l.meter + l.hairline;
        let axis = Rect::new(
            panel.x + s.md,
            panel.y + (panel.h - h) / 2.0,
            panel.w - 2.0 * s.md,
            h,
        );
        let mut items = vec![Item::Glass {
            id: "strip",
            rect: panel,
            radius: tokens.shape.radius_sm,
            surface: Surface::Card,
            opacity: 1.0,
            scale: 1.0,
            brightness: 1.0,
            glint: None,
        }];
        for b in bars(axis, needles.sample(at(t), tokens), 1.0, tokens) {
            items.push(Item::Fill {
                id: b.id,
                rect: b.rect,
                radius: b.radius,
                ink: b.ink,
                opacity: b.opacity,
                stroke: 0.0,
                turn: None,
            });
        }
        Scene::new(STAGE.0, STAGE.1, items)
    }

    fn reduced(&self) -> bool {
        false
    }
}

#[cfg(test)]
#[expect(
    clippy::wildcard_enum_match_arm,
    reason = "a test picks one item out of a scene"
)]
mod tests {
    use super::{MeterFall, NamedMotion};
    use crate::scene::Item;
    use glint_core::tokens::Tokens;

    fn width(tokens: &Tokens, beats: f64, id: &str) -> f64 {
        MeterFall
            .scene(tokens, tokens.beats(beats))
            .items
            .iter()
            .find_map(|i| match i {
                Item::Fill { id: name, rect, .. } if *name == id => Some(rect.w),
                _ => None,
            })
            .unwrap_or(0.0)
    }

    #[test]
    fn the_quiet_take_changes_nothing_and_the_loud_one_goes_red() {
        let tokens = Tokens::builtin();
        // Falling steadily between takes, the quiet one included.
        let (a, b, c) = (
            width(&tokens, 0.25, "meter rms"),
            width(&tokens, 0.5, "meter rms"),
            width(&tokens, 0.75, "meter rms"),
        );
        assert!(a > b && b > c && ((a - b) - (b - c)).abs() < 1e-6);
        assert_eq!(width(&tokens, 0.75, "meter peak over"), 0.0);
        assert!(width(&tokens, 1.0, "meter peak over") > 0.0);
    }
}
