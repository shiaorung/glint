//! A segmented control's choice as a drop of glass: the
//! first of four parts is chosen, then the fourth. The accent's front leads, its back
//! follows, so it stretches across, thinner, and settles on the fourth. A selection:
//! constant tier, silent. Reduced: it fades across.

use std::time::Duration;

use glint_core::tokens::Tokens;

use super::{CueMark, NamedMotion, TierName, at};
use crate::pill::{Pill, liquid};
use crate::scene::{Ink, Item, Rect, Scene};

const STAGE: (f64, f64) = (360.0, 64.0);

/// How many parts the control has.
const PARTS: usize = 4;
/// Filmed until the control's spring has settled.
const LENGTH_BEATS: f64 = 0.5;

/// The drop across four parts.
pub struct SegmentDrop {
    reduced: bool,
}

impl SegmentDrop {
    /// With motion.
    pub fn new() -> Self {
        Self { reduced: false }
    }

    /// With reduced motion.
    pub fn reduced() -> Self {
        Self { reduced: true }
    }
}

impl Default for SegmentDrop {
    fn default() -> Self {
        Self::new()
    }
}

/// The control's ground and its parts' inner places, as System draws them.
pub(crate) fn places(tokens: &Tokens) -> (Rect, Vec<Rect>) {
    let (t, s) = (&tokens.layout, &tokens.space);
    let w = STAGE.0 - 2.0 * s.lg;
    let ground = Rect::new(s.lg, (STAGE.1 - t.row) / 2.0, w, t.row);
    let part = w / PARTS as f64;
    let inner = (0..PARTS)
        .map(|i| {
            Rect::new(
                ground.x + i as f64 * part + s.xs / 2.0,
                ground.y + s.xs / 2.0,
                part - s.xs,
                ground.h - s.xs,
            )
        })
        .collect();
    (ground, inner)
}

impl NamedMotion for SegmentDrop {
    fn name(&self) -> &'static str {
        if self.reduced {
            "segment-drop-reduced"
        } else {
            "segment-drop"
        }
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
        let to = (PARTS - 1) as f64;
        let mut pill = Pill::default();
        pill.go(
            0.0,
            to,
            at(Duration::ZERO),
            tokens.motion.liquid.segment,
            tokens,
            self.reduced,
        );
        let now = at(t);
        let (ground, parts) = places(tokens);
        let small = tokens.shape.radius_xs;
        let mut items = vec![
            Item::Fill {
                id: "segments",
                rect: ground,
                radius: tokens.shape.radius_sm,
                ink: Ink::Well,
                opacity: 1.0,
                stroke: 0.0,
                turn: None,
            },
            Item::Fill {
                id: "segments edge",
                rect: ground,
                radius: tokens.shape.radius_sm,
                ink: Ink::Line,
                opacity: 1.0,
                stroke: tokens.layout.hairline,
                turn: None,
            },
        ];
        let mut on = |r: Rect, k: f64| {
            items.push(Item::Fill {
                id: "segment on",
                rect: r,
                radius: small,
                ink: Ink::Accent,
                opacity: k,
                stroke: 0.0,
                turn: None,
            });
        };
        match pill.fading(tokens, now) {
            Some((from, k)) => {
                on(parts[from.round() as usize], 1.0 - k);
                on(parts[PARTS - 1], k);
            }
            None => {
                if let Some(r) = liquid(&parts, pill.span(to, now, tokens), tokens) {
                    on(r, 1.0);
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
    use super::{NamedMotion, SegmentDrop, places};
    use crate::scene::{Item, Rect};
    use glint_core::tokens::Tokens;

    /// The accent's rects at `beats`.
    fn on(motion: &SegmentDrop, tokens: &Tokens, beats: f64) -> Vec<(Rect, f64)> {
        motion
            .scene(tokens, tokens.beats(beats))
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Fill {
                    id: "segment on",
                    rect,
                    opacity,
                    ..
                } => Some((*rect, *opacity)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn it_stretches_across_thinner_and_rests_on_the_last_part() {
        let tokens = Tokens::builtin();
        let motion = SegmentDrop::new();
        let (_, parts) = places(&tokens);
        let start = on(&motion, &tokens, 0.0);
        assert_eq!(start, [(parts[0], 1.0)]);
        let mid = on(&motion, &tokens, 0.06)[0].0;
        assert!(mid.w > parts[0].w * 1.5, "stretched: {}", mid.w);
        assert!(mid.h < parts[0].h, "thinner across: {}", mid.h);
        let rest = on(&motion, &tokens, 0.5)[0].0;
        assert!((rest.x - parts[3].x).abs() < 0.5 && (rest.w - parts[3].w).abs() < 0.5);
    }

    #[test]
    fn reduced_it_fades_across_without_travel() {
        let tokens = Tokens::builtin();
        let motion = SegmentDrop::reduced();
        let (_, parts) = places(&tokens);
        let mid = on(&motion, &tokens, 0.1);
        assert_eq!(mid.len(), 2);
        assert_eq!((mid[0].0, mid[1].0), (parts[0], parts[3]));
    }
}
