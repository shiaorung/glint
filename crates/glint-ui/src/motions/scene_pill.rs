//! Studio's scenes' pill in the sources' handle: the
//! pointer chooses the last scene; mid-glide a hotkey steps back one, and the pill
//! turns there on the faster spring, keeping its speed. Reduced: it fades across.

use std::time::Duration;

use glint_core::tokens::Tokens;

use super::{CueMark, NamedMotion, TierName, at, cue_impact};
use crate::pill::{Pill, along, liquid};
use crate::scene::{Ink, Item, Rect, Scene, Surface};

const STAGE: (f64, f64) = (480.0, 96.0);

/// When the hotkey steps back, in beats from the start.
const STEP_BEATS: f64 = 0.25;
/// Filmed until the faster spring has settled.
const LENGTH_BEATS: f64 = 1.25;

/// The pill over four scenes: two numbered, two named.
pub struct ScenePill {
    reduced: bool,
}

impl ScenePill {
    /// With motion.
    pub fn new() -> Self {
        Self { reduced: false }
    }

    /// With reduced motion.
    pub fn reduced() -> Self {
        Self { reduced: true }
    }
}

impl Default for ScenePill {
    fn default() -> Self {
        Self::new()
    }
}

/// The handle and its four scenes' segments, centered on the stage.
fn places(tokens: &Tokens) -> (Rect, Vec<Rect>) {
    let (t, row) = (&tokens.studio, tokens.layout.row);
    let widths = [row, t.scene, t.scene, row];
    let inner: f64 = widths.iter().sum();
    let pad = tokens.space.xs;
    let handle = Rect::new(
        (STAGE.0 - inner - 2.0 * pad) / 2.0,
        (STAGE.1 - row) / 2.0,
        inner + 2.0 * pad,
        row,
    );
    let mut x = handle.x + pad;
    let segments = widths
        .iter()
        .map(|w| {
            let r = Rect::new(x, handle.y, *w, row);
            x += w;
            r
        })
        .collect();
    (handle, segments)
}

impl NamedMotion for ScenePill {
    fn name(&self) -> &'static str {
        if self.reduced {
            "scene-pill-reduced"
        } else {
            "scene-pill"
        }
    }

    fn tier(&self) -> TierName {
        TierName::Common
    }

    fn stage(&self) -> (f64, f64) {
        STAGE
    }

    fn length(&self, tokens: &Tokens) -> Duration {
        tokens.beats(LENGTH_BEATS)
    }

    fn cues(&self, tokens: &Tokens) -> Vec<CueMark> {
        vec![CueMark {
            cue: "select",
            start: Duration::ZERO,
            keyframe: cue_impact(tokens, "select"),
        }]
    }

    fn scene(&self, tokens: &Tokens, t: Duration) -> Scene {
        let motion = &tokens.motion.scenes;
        let mut pill = Pill::default();
        pill.go(
            0.0,
            3.0,
            at(Duration::ZERO),
            motion.spring,
            tokens,
            self.reduced,
        );
        let step = tokens.beats(STEP_BEATS);
        let to = if t >= step {
            pill.go(3.0, 2.0, at(step), motion.keyboard, tokens, self.reduced);
            2.0
        } else {
            3.0
        };
        let now = at(t);
        let (handle, segments) = places(tokens);
        let (look, hairline) = (&tokens.look, tokens.layout.hairline);
        let radius = tokens.shape.radius_sm;
        let mut items = vec![Item::Glass {
            id: "handle",
            rect: handle,
            radius,
            surface: Surface::Card,
            opacity: 1.0,
            scale: 1.0,
            brightness: 1.0,
            glint: None,
        }];
        for r in &segments {
            items.push(Item::Fill {
                id: "segment",
                rect: *r,
                radius,
                ink: Ink::Line,
                opacity: 1.0,
                stroke: hairline,
                turn: None,
            });
        }
        let mut chosen = |r: Rect, k: f64| {
            items.push(Item::Fill {
                id: "pill",
                rect: r,
                radius,
                ink: Ink::Accent,
                opacity: look.chosen * k,
                stroke: 0.0,
                turn: None,
            });
            items.push(Item::Fill {
                id: "pill edge",
                rect: r,
                radius,
                ink: Ink::Accent,
                opacity: look.chosen_edge * k,
                stroke: hairline,
                turn: None,
            });
        };
        match pill.fading(tokens, now) {
            Some((from, k)) => {
                if let Some(r) = along(&segments, from) {
                    chosen(r, 1.0 - k);
                }
                if let Some(r) = along(&segments, to) {
                    chosen(r, k);
                }
            }
            None => {
                if let Some(r) = liquid(&segments, pill.span(to, now, tokens), tokens) {
                    chosen(r, 1.0);
                }
            }
        }
        Scene {
            pointer: None,
            backdrop: Vec::new(),
            fades: Vec::new(),
            sky: crate::sky::Sky::default(),
            width: STAGE.0,
            height: STAGE.1,
            items,
        }
    }

    fn reduced(&self) -> bool {
        self.reduced
    }
}

#[cfg(test)]
#[expect(
    clippy::wildcard_enum_match_arm,
    reason = "a test picks one item out of a scene"
)]
mod tests {
    use super::{NamedMotion, ScenePill};
    use crate::scene::Item;
    use glint_core::tokens::Tokens;

    /// The pill's left edge at `beats`, and its strength.
    fn pill(motion: &ScenePill, tokens: &Tokens, beats: f64) -> Vec<(f64, f64)> {
        motion
            .scene(tokens, tokens.beats(beats))
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Fill {
                    id: "pill",
                    rect,
                    opacity,
                    ..
                } => Some((rect.x, *opacity)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_pill_turns_back_with_its_speed_and_rests_on_the_scene_stepped_to() {
        let tokens = Tokens::builtin();
        let motion = ScenePill::new();
        let start = pill(&motion, &tokens, 0.0)[0].0;
        let turned = pill(&motion, &tokens, 0.25)[0].0;
        let after = pill(&motion, &tokens, 0.26)[0].0;
        assert!(turned > start);
        assert!(
            after > turned,
            "its back carries on a moment before it turns"
        );
        let rest = pill(&motion, &tokens, 1.25)[0].0;
        let (_, segments) = super::places(&tokens);
        assert!((rest - segments[2].x).abs() < 0.5, "{rest}");
    }

    #[test]
    fn reduced_it_fades_from_one_scene_to_the_next_without_travel() {
        let tokens = Tokens::builtin();
        let motion = ScenePill::reduced();
        let (_, segments) = super::places(&tokens);
        let xs: Vec<f64> = pill(&motion, &tokens, 0.1).iter().map(|p| p.0).collect();
        assert_eq!(xs, [segments[0].x, segments[3].x]);
        let rest = pill(&motion, &tokens, 1.25);
        assert_eq!(rest.len(), 1);
        assert_eq!(rest[0].0, segments[2].x);
    }
}
