//! Export complete (rare tier): the signature settle. The
//! progress ring is full; the saved cue sounds, and on its impact the export button
//! is kicked and lands on the rare tier's spring while the glint pass crosses the
//! panel and the ring lets go. Reduced motion keeps the cue and the glint's fade,
//! without the kick.
//!
//! [`settle`] is the motion; the app draws its export button from it, so the lab,
//! the motion sheet and the window show the same curve.

use std::time::Duration;

use glint_core::tokens::{EasingName, Tokens};

use super::{CueMark, NamedMotion, TierName, at, cue_impact};
use crate::motion::{Glint, GlintKind, Rest, Spring, Tween, spring::solve};
use crate::scene::{Item, Rect, Scene, Surface};

/// The cue it plays.
pub const EXPORT_CUE: &str = "saved";

/// The export button at one instant of its settle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settle {
    /// Its size, times its rest size.
    pub scale: f64,
    /// The progress ring's strength, 1 when the file is written, 0 once let go.
    pub ring: f64,
}

/// When the kick lands: the cue's impact (sound and motion share the
/// key frame).
pub fn keyframe(tokens: &Tokens) -> Duration {
    cue_impact(tokens, EXPORT_CUE)
}

/// How long the settle lasts: the rare tier's longest.
pub fn length(tokens: &Tokens) -> Duration {
    tokens.beats(tokens.tiers.rare.max_beats)
}

/// The kick (unit per second) that takes the button to `pulse_scale` at its peak.
fn impulse(tokens: &Tokens) -> f64 {
    let params = tokens.spring(tokens.motion.export.settle_spring);
    let peak = (0..=1000)
        .map(|ms| solve(params, 0.0, 1.0, f64::from(ms) / 1000.0).0)
        .fold(0.0, f64::max);
    (tokens.motion.export.pulse_scale - 1.0) / peak.max(1e-9)
}

/// The button `t` after the export was seen to finish.
pub fn settle(tokens: &Tokens, t: Duration, reduced: bool) -> Settle {
    let kick = keyframe(tokens);
    let mut scale = Spring::new(
        tokens.spring(tokens.motion.export.settle_spring),
        Rest::UNIT,
        1.0,
    );
    if !reduced && t >= kick {
        scale.kick(at(kick), impulse(tokens));
    }
    let standard = tokens.ease(EasingName::Standard);
    let mut ring = Tween::rest(1.0, standard);
    ring.go(
        at(kick),
        0.0,
        tokens.beats(tokens.tiers.common.max_beats),
        standard,
    );
    Settle {
        scale: scale.value(at(t)),
        ring: if t >= kick { ring.value(at(t)) } else { 1.0 },
    }
}

/// The settle, filmed: a panel with its export button.
pub struct ExportSettle {
    reduced: bool,
}

const STAGE: (f64, f64) = (400.0, 260.0);
const PANEL: Rect = Rect::new(60.0, 30.0, 280.0, 200.0);
const BUTTON: Rect = Rect::new(268.0, 168.0, 40.0, 40.0);
const RING_GAP: f64 = 4.0;

impl ExportSettle {
    /// The full settle.
    pub fn new() -> Self {
        Self { reduced: false }
    }

    /// Reduced motion.
    pub fn reduced() -> Self {
        Self { reduced: true }
    }
}

impl Default for ExportSettle {
    fn default() -> Self {
        Self::new()
    }
}

impl NamedMotion for ExportSettle {
    fn name(&self) -> &'static str {
        if self.reduced {
            "export-settle-reduced"
        } else {
            "export-settle"
        }
    }

    fn tier(&self) -> TierName {
        TierName::Rare
    }

    fn stage(&self) -> (f64, f64) {
        STAGE
    }

    fn length(&self, tokens: &Tokens) -> Duration {
        length(tokens)
    }

    fn cues(&self, tokens: &Tokens) -> Vec<CueMark> {
        vec![CueMark {
            cue: EXPORT_CUE,
            start: Duration::ZERO,
            keyframe: keyframe(tokens),
        }]
    }

    fn scene(&self, tokens: &Tokens, t: Duration) -> Scene {
        let s = settle(tokens, t, self.reduced);
        let mut glint = Glint::default();
        if t >= keyframe(tokens) {
            glint.trigger(at(keyframe(tokens)), GlintKind::Full, self.reduced);
        }
        let center = BUTTON.center();
        let radius = BUTTON.w / 2.0 + RING_GAP;
        Scene {
            pointer: None,
            backdrop: Vec::new(),
            fades: Vec::new(),
            sky: crate::sky::Sky::default(),
            width: STAGE.0,
            height: STAGE.1,
            items: vec![
                Item::Glass {
                    id: "panel",
                    rect: PANEL,
                    radius: tokens.shape.radius_lens,
                    surface: Surface::Card,
                    opacity: 1.0,
                    scale: 1.0,
                    brightness: 1.0,
                    glint: glint.sample(tokens, at(t)),
                },
                Item::Glass {
                    id: "export",
                    rect: BUTTON,
                    radius: tokens.shape.radius_sm,
                    surface: Surface::Chrome,
                    opacity: 1.0,
                    scale: s.scale,
                    brightness: 1.0,
                    glint: None,
                },
                Item::Arc {
                    id: "progress",
                    cx: center.0,
                    cy: center.1,
                    radius: radius * s.scale,
                    width: tokens.motion.export.ring_width,
                    start_turn: 0.0,
                    sweep_turn: 1.0,
                    opacity: s.ring,
                },
            ],
        }
    }

    fn reduced(&self) -> bool {
        self.reduced
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_kick_peaks_at_the_pulse_scale_and_lands_within_the_rare_tier() {
        let tokens = Tokens::builtin();
        let peak = (0..750)
            .map(|ms| settle(&tokens, Duration::from_millis(ms), false).scale)
            .fold(0.0, f64::max);
        assert!(
            (peak - tokens.motion.export.pulse_scale).abs() < 0.002,
            "{peak}"
        );
        let end = settle(&tokens, length(&tokens), false);
        assert!((end.scale - 1.0).abs() < 0.005, "{end:?}");
        assert!(end.ring < 1e-9);
        assert_eq!(settle(&tokens, Duration::ZERO, false).scale, 1.0, "no jump");
    }

    #[test]
    fn reduced_motion_keeps_the_size_and_lets_the_ring_go() {
        let tokens = Tokens::builtin();
        for ms in [0, 50, 200, 400, 749] {
            let s = settle(&tokens, Duration::from_millis(ms), true);
            assert_eq!(s.scale, 1.0);
        }
        assert!(settle(&tokens, length(&tokens), true).ring < 1e-9);
    }
}
