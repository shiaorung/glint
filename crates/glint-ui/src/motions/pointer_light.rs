//! The pointer as a light: it enters at the left, crosses
//! three glass cards near their tops and leaves at the right. The edges nearest it
//! catch its light, most where they face it; the light is where the pointer is, and
//! only its strength comes and goes (constant tier). Silent: it follows the hand.
//! Reduced motion keeps it: nothing travels but the pointer itself.

use std::time::Duration;

use glint_core::tokens::Tokens;

use super::{CueMark, NamedMotion, TierName, at};
use crate::hand::Hand;
use crate::scene::{Item, Rect, Scene, Surface};

const STAGE: (f64, f64) = (420.0, 180.0);
/// Filmed over one beat; the pointer leaves three quarters of the way through.
const LENGTH_BEATS: f64 = 1.0;
const LEAVE: f64 = 0.75;

/// The pointer crossing three cards.
pub struct PointerLight;

/// The three cards.
pub(crate) fn cards(tokens: &Tokens) -> [Rect; 3] {
    let gap = tokens.space.lg;
    let w = (STAGE.0 - 4.0 * gap) / 3.0;
    let h = STAGE.1 - 2.0 * gap;
    std::array::from_fn(|i| Rect::new(gap + i as f64 * (w + gap), gap, w, h))
}

/// Where the pointer is `t` into the motion: on a straight line just under the
/// cards' tops, from the left edge to the right one.
pub(crate) fn path(tokens: &Tokens, t: Duration) -> (f64, f64) {
    let leave = tokens.beats(LENGTH_BEATS).as_secs_f64() * LEAVE;
    let k = (t.as_secs_f64() / leave).clamp(0.0, 1.0);
    (k * STAGE.0, tokens.space.lg + tokens.space.xl)
}

impl NamedMotion for PointerLight {
    fn name(&self) -> &'static str {
        "pointer-light"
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
        let mut hand = Hand::default();
        hand.enter(at(Duration::ZERO), tokens);
        let leave = tokens.beats(LENGTH_BEATS).mul_f64(LEAVE);
        if t >= leave {
            hand.leave(at(leave), tokens);
        }
        let items = cards(tokens)
            .into_iter()
            .map(|rect| Item::Glass {
                id: "card",
                rect,
                radius: tokens.shape.radius_md,
                surface: Surface::Card,
                opacity: 1.0,
                scale: 1.0,
                brightness: 1.0,
                glint: None,
            })
            .collect();
        Scene {
            pointer: hand.light(path(tokens, t), at(t), tokens),
            backdrop: Vec::new(),
            insets: Vec::new(),
            fades: Vec::new(),
            sky: crate::sky::Sky::default(),
            width: STAGE.0,
            height: STAGE.1,
            items,
        }
    }

    fn reduced(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::{NamedMotion, PointerLight, path};
    use glint_core::tokens::Tokens;

    #[test]
    fn the_light_is_where_the_pointer_is_and_comes_and_goes_with_it() {
        let tokens = Tokens::builtin();
        let motion = PointerLight;
        assert_eq!(motion.scene(&tokens, tokens.beats(0.0)).pointer, None);
        let mid = tokens.beats(0.4);
        let lit = motion.scene(&tokens, mid).pointer.expect("lit");
        assert_eq!((lit.x, lit.y), path(&tokens, mid));
        assert_eq!(lit.strength, 1.0);
        assert_eq!(motion.scene(&tokens, tokens.beats(1.0)).pointer, None);
    }
}
