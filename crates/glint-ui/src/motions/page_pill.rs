//! System's pages: the list's bead, a drop of the cards'
//! glass on the sky, glides to the page shown. The pointer chooses the
//! fifth page; mid-glide Up steps back one, and the bead turns there on the faster
//! spring, keeping its speed. Reduced: it fades across.

use std::time::Duration;

use glint_core::tokens::Tokens;

use super::{CueMark, NamedMotion, TierName, at, cue_impact};
use crate::pill::{Pill, along, liquid};
use crate::scene::{Item, Rect, Scene, Surface};

const STAGE: (f64, f64) = (240.0, 320.0);

/// How many pages the list holds here.
const PAGES: usize = 6;
/// When Up steps back, in beats from the start.
const STEP_BEATS: f64 = 0.25;
/// Filmed until the faster spring has settled.
const LENGTH_BEATS: f64 = 1.25;

/// The bead over six pages.
pub struct PagePill {
    reduced: bool,
}

impl PagePill {
    /// With motion.
    pub fn new() -> Self {
        Self { reduced: false }
    }

    /// With reduced motion.
    pub fn reduced() -> Self {
        Self { reduced: true }
    }
}

impl Default for PagePill {
    fn default() -> Self {
        Self::new()
    }
}

/// The pages' rows, as System lays them out on the sky: no panel round them.
fn places(tokens: &Tokens) -> Vec<Rect> {
    let (t, s) = (&tokens.layout, &tokens.space);
    let x = (STAGE.0 - t.sidebar) / 2.0;
    (0..PAGES)
        .map(|i| Rect::new(x, s.md + i as f64 * (t.row + s.xs), t.sidebar, t.row))
        .collect()
}

impl NamedMotion for PagePill {
    fn name(&self) -> &'static str {
        if self.reduced {
            "page-pill-reduced"
        } else {
            "page-pill"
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
        let motion = &tokens.motion.pages;
        let mut pill = Pill::default();
        pill.go(
            0.0,
            4.0,
            at(Duration::ZERO),
            motion.spring,
            tokens,
            self.reduced,
        );
        let step = tokens.beats(STEP_BEATS);
        let to = if t >= step {
            pill.go(4.0, 3.0, at(step), motion.keyboard, tokens, self.reduced);
            3.0
        } else {
            4.0
        };
        let now = at(t);
        let rows = places(tokens);
        let radius = tokens.shape.radius_sm;
        let mut items = Vec::new();
        let mut chosen = |r: Rect, k: f64| {
            items.push(Item::Glass {
                id: "pill",
                rect: r,
                radius,
                surface: Surface::Card,
                opacity: k,
                scale: 1.0,
                brightness: 1.0,
                glint: None,
            });
        };
        match pill.fading(tokens, now) {
            Some((from, k)) => {
                if let Some(r) = along(&rows, from) {
                    chosen(r, 1.0 - k);
                }
                if let Some(r) = along(&rows, to) {
                    chosen(r, k);
                }
            }
            None => {
                if let Some(r) = liquid(&rows, pill.span(to, now, tokens), tokens) {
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
    use super::{NamedMotion, PagePill};
    use crate::scene::Item;
    use glint_core::tokens::Tokens;

    /// The bead's top edge at `beats`, and its strength.
    fn pill(motion: &PagePill, tokens: &Tokens, beats: f64) -> Vec<(f64, f64)> {
        motion
            .scene(tokens, tokens.beats(beats))
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Glass {
                    id: "pill",
                    rect,
                    opacity,
                    ..
                } => Some((rect.y, *opacity)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_light_turns_back_with_its_speed_and_rests_on_the_page_stepped_to() {
        let tokens = Tokens::builtin();
        let motion = PagePill::new();
        let start = pill(&motion, &tokens, 0.0)[0].0;
        let turned = pill(&motion, &tokens, 0.25)[0].0;
        let after = pill(&motion, &tokens, 0.26)[0].0;
        assert!(turned > start);
        assert!(
            after > turned,
            "its back carries on a moment before it turns"
        );
        let rest = pill(&motion, &tokens, 1.25)[0].0;
        let rows = super::places(&tokens);
        assert!((rest - rows[3].y).abs() < 0.5, "{rest}");
    }

    #[test]
    fn reduced_it_fades_from_one_page_to_the_next_without_travel() {
        let tokens = Tokens::builtin();
        let motion = PagePill::reduced();
        let rows = super::places(&tokens);
        let ys: Vec<f64> = pill(&motion, &tokens, 0.1).iter().map(|p| p.0).collect();
        assert_eq!(ys, [rows[0].y, rows[4].y]);
        let rest = pill(&motion, &tokens, 1.25);
        assert_eq!(rest.len(), 1);
        assert_eq!(rest[0].0, rows[3].y);
    }
}
