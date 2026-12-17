//! The glass panel on a spring, interrupted mid-flight and pressed.

use std::time::Duration;

use glint_core::tokens::{SpringName, Tokens};

use super::{CueMark, NamedMotion, TierName, at};
use crate::motion::{Rest, Spring};
use crate::scene::{Item, Rect, Scene, Surface};

/// The panel moves right, is retargeted back mid-flight (velocity carries through),
/// then is pressed and released.
pub struct PanelSpring;

const START_X: f64 = 40.0;
const FIRST_TARGET_X: f64 = 280.0;
const SECOND_TARGET_X: f64 = 160.0;

/// Script, in beats from the start.
const RETARGET_BEATS: f64 = 0.25;
const PRESS_BEATS: f64 = 1.0;
const RELEASE_BEATS: f64 = 1.25;

impl NamedMotion for PanelSpring {
    fn name(&self) -> &'static str {
        "panel-spring"
    }

    fn tier(&self) -> TierName {
        TierName::Common
    }

    fn stage(&self) -> (f64, f64) {
        (480.0, 280.0)
    }

    fn length(&self, tokens: &Tokens) -> Duration {
        tokens.beats(RELEASE_BEATS + 0.5)
    }

    fn cues(&self, _tokens: &Tokens) -> Vec<CueMark> {
        Vec::new()
    }

    fn scene(&self, tokens: &Tokens, t: Duration) -> Scene {
        let move_spring = tokens.spring(tokens.motion.panel.spring);
        let press_spring = tokens.spring(SpringName::Snappy);
        let mut x = Spring::new(move_spring, Rest::PIXELS, START_X);
        let mut scale = Spring::new(press_spring, Rest::UNIT, 1.0);

        x.retarget(at(Duration::ZERO), FIRST_TARGET_X);
        let retarget = tokens.beats(RETARGET_BEATS);
        if t >= retarget {
            x.retarget(at(retarget), SECOND_TARGET_X);
        }
        let press = tokens.beats(PRESS_BEATS);
        if t >= press {
            scale.retarget(at(press), tokens.motion.panel.press_scale);
        }
        let release = tokens.beats(RELEASE_BEATS);
        if t >= release {
            scale.retarget(at(release), 1.0);
        }

        Scene {
            pointer: None,
            backdrop: Vec::new(),
            fades: Vec::new(),
            sky: crate::sky::Sky::default(),
            width: 480.0,
            height: 280.0,
            items: vec![Item::Glass {
                id: "panel",
                rect: Rect::new(x.value(at(t)), 90.0, 160.0, 100.0),
                radius: tokens.shape.radius_md,
                surface: Surface::Card,
                opacity: 1.0,
                scale: scale.value(at(t)),
                brightness: 1.0,
                glint: None,
            }],
        }
    }

    fn reduced(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::{NamedMotion, PanelSpring};
    use crate::scene::Item;
    use glint_core::tokens::Tokens;

    fn x_at(tokens: &Tokens, beats: f64) -> f64 {
        let Item::Glass { rect, .. } = &PanelSpring.scene(tokens, tokens.beats(beats)).items[0]
        else {
            unreachable!()
        };
        rect.x
    }

    #[test]
    fn retarget_carries_velocity_instead_of_reversing_instantly() {
        let tokens = Tokens::builtin();
        let at_retarget = x_at(&tokens, 0.25);
        let just_after = x_at(&tokens, 0.27);
        assert!(just_after > at_retarget, "keeps moving right for a moment");
        assert!((x_at(&tokens, 1.0) - 160.0).abs() < 0.5);
    }
}
