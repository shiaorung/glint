//! The Island's motions, filmed on a strip as wide as it may
//! open: its size springing open (the press that opens it, with its cue; resting the
//! pointer on it opens it the same way, silently, as hover never sounds), and the
//! comet a navigation sends once round its rim (the glint pass along the Island's
//! edge, which goes with the tab switch's own cue).

use std::time::Duration;

use glint_core::tokens::Tokens;

use super::{CueMark, NamedMotion, TierName, at, cue_impact};
use crate::motion::{Rest, Spring};
use crate::rim::Comet;
use crate::scene::{Item, Rect, Scene, Surface};

/// The strip filmed: as wide as the Island opens.
const STAGE: (f64, f64) = (560.0, 56.0);

/// The Island at `width`, its rim with the comet `comet` (head, light) and the rim's
/// light raised by `swell`.
fn island(tokens: &Tokens, width: f64, comet: (f64, f64), swell: f64) -> Scene {
    let k = &tokens.island;
    let rect = Rect::new((STAGE.0 - width) / 2.0, k.top, width, k.height);
    let radius = k.height / 2.0;
    Scene {
        pointer: None,
        backdrop: Vec::new(),
        fades: Vec::new(),
        sky: crate::sky::Sky::default(),
        width: STAGE.0,
        height: STAGE.1,
        items: vec![
            Item::Glass {
                id: "island",
                rect,
                radius,
                surface: Surface::Chrome,
                opacity: 1.0,
                scale: 1.0,
                brightness: 1.0,
                glint: None,
            },
            Item::Rim {
                id: "island rim",
                rect,
                radius,
                turn: 0.0,
                strength: k.strength * (1.0 + swell),
                comet: comet.0,
                comet_intensity: comet.1,
                opacity: 1.0,
            },
        ],
    }
}

/// The Island opening on its spring (common tier).
pub struct IslandOpen;

impl NamedMotion for IslandOpen {
    fn name(&self) -> &'static str {
        "island-open"
    }

    fn tier(&self) -> TierName {
        TierName::Common
    }

    fn stage(&self) -> (f64, f64) {
        STAGE
    }

    fn length(&self, tokens: &Tokens) -> Duration {
        tokens.beats(tokens.tiers.common.max_beats)
    }

    fn cues(&self, tokens: &Tokens) -> Vec<CueMark> {
        vec![CueMark {
            cue: "select",
            start: Duration::ZERO,
            keyframe: cue_impact(tokens, "select"),
        }]
    }

    fn scene(&self, tokens: &Tokens, t: Duration) -> Scene {
        let (idle, open) = tokens.island_widths();
        let mut spring = Spring::new(tokens.spring(tokens.island.spring), Rest::UNIT, 0.0);
        spring.retarget(at(Duration::ZERO), 1.0);
        let o = spring.value(at(t));
        island(tokens, idle + (open - idle) * o, (0.0, 0.0), 0.0)
    }

    fn reduced(&self) -> bool {
        false
    }
}

/// The comet once round the idle Island after a navigation, or with reduced motion
/// the rim's light swelling in place.
pub struct IslandComet {
    reduced: bool,
}

impl IslandComet {
    /// The comet.
    pub fn new() -> Self {
        Self { reduced: false }
    }

    /// Reduced motion: no travel.
    pub fn reduced() -> Self {
        Self { reduced: true }
    }
}

impl Default for IslandComet {
    fn default() -> Self {
        Self::new()
    }
}

impl NamedMotion for IslandComet {
    fn name(&self) -> &'static str {
        if self.reduced {
            "glint-pass-island-reduced"
        } else {
            "glint-pass-island"
        }
    }

    fn tier(&self) -> TierName {
        TierName::Common
    }

    fn stage(&self) -> (f64, f64) {
        STAGE
    }

    fn length(&self, tokens: &Tokens) -> Duration {
        Comet::duration(tokens, self.reduced) + tokens.beats(0.125)
    }

    fn cues(&self, _tokens: &Tokens) -> Vec<CueMark> {
        // It goes with the tab switch's cue; it has none of its own.
        Vec::new()
    }

    fn scene(&self, tokens: &Tokens, t: Duration) -> Scene {
        let mut comet = Comet::default();
        comet.trigger(at(Duration::ZERO), 0.75, self.reduced);
        let s = comet.sample(tokens, at(t));
        let (head, light, swell) = s.map_or((0.0, 0.0, 0.0), |s| (s.head, s.intensity, s.swell));
        island(tokens, tokens.island_widths().0, (head, light), swell)
    }

    fn reduced(&self) -> bool {
        self.reduced
    }
}
