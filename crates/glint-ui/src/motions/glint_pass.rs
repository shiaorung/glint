//! The glint pass on a single card.

use std::time::Duration;

use glint_core::tokens::Tokens;

use super::{CueMark, NamedMotion, TierName, at};
use crate::motion::{Glint, GlintKind};
use crate::scene::{Item, Rect, Scene, Surface};

/// A card with one glint pass started at t = 0.
pub struct GlintPassMotion {
    name: &'static str,
    kind: GlintKind,
    reduced: bool,
}

impl GlintPassMotion {
    /// Apply, new item, save, export.
    pub fn full() -> Self {
        Self {
            name: "glint-pass",
            kind: GlintKind::Full,
            reduced: false,
        }
    }

    /// Selection change: the shortest variant.
    pub fn selection() -> Self {
        Self {
            name: "glint-pass-selection",
            kind: GlintKind::Selection,
            reduced: false,
        }
    }

    /// Reduced motion: light fades in place.
    pub fn reduced() -> Self {
        Self {
            name: "glint-pass-reduced",
            kind: GlintKind::Full,
            reduced: true,
        }
    }
}

impl NamedMotion for GlintPassMotion {
    fn name(&self) -> &'static str {
        self.name
    }

    fn tier(&self) -> TierName {
        match (self.reduced, self.kind) {
            (true, _) => TierName::Common,
            (false, GlintKind::Full) => TierName::Rare,
            (false, GlintKind::Selection) => TierName::Constant,
        }
    }

    fn stage(&self) -> (f64, f64) {
        (400.0, 260.0)
    }

    fn length(&self, tokens: &Tokens) -> Duration {
        Glint::duration(tokens, self.kind, self.reduced) + tokens.beats(0.125)
    }

    fn cues(&self, _tokens: &Tokens) -> Vec<CueMark> {
        // The pass accompanies another event's cue; it has none of its own.
        Vec::new()
    }

    fn scene(&self, tokens: &Tokens, t: Duration) -> Scene {
        let mut glint = Glint::default();
        glint.trigger(at(Duration::ZERO), self.kind, self.reduced);
        Scene {
            pointer: None,
            backdrop: Vec::new(),
            fades: Vec::new(),
            sky: crate::sky::Sky::default(),
            width: 400.0,
            height: 260.0,
            items: vec![Item::Glass {
                id: "card",
                rect: Rect::new(60.0, 50.0, 280.0, 160.0),
                radius: tokens.shape.radius_md,
                surface: Surface::Card,
                opacity: 1.0,
                scale: 1.0,
                brightness: 1.0,
                glint: glint.sample(tokens, at(t)),
            }],
        }
    }

    fn reduced(&self) -> bool {
        self.reduced
    }
}
