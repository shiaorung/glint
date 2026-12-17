//! The export panel opening from its button and closing into it:
//! one spring, common tier. The button's glass grows into the panel; once it is
//! nearly there, the panel's content comes in, riding with the glass and settling
//! down into place. Closing is the same in reverse, from wherever it is: the
//! content goes first, then the glass shrinks into the button. A press opens it
//! with the select cue; with reduced motion it is there at once.

use std::time::Duration;

use glint_core::tokens::Tokens;

use super::{CueMark, NamedMotion, TierName, at, cue_impact};
use crate::motion::{Rest, Spring};
use crate::scene::{Ink, Item, Rect, Scene, Surface};

/// The panel at one moment of its way in or out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Opening {
    /// Where its glass is.
    pub glass: Rect,
    /// Its glass's corner radius: the button's pill turning into a panel's.
    pub radius: f64,
    /// Its glass's strength: it takes over from the button's as it leaves it.
    pub glass_opacity: f64,
    /// Its content's strength.
    pub content: f64,
    /// How far the content is from its place, px: it rides with the glass's
    /// middle and top, a little above, and settles down into place.
    pub shift: (f64, f64),
}

/// The panel at openness `k`: 0 closed into `button`, 1 open at `rest`, a little
/// past either end while its spring settles.
pub fn opening(tokens: &Tokens, button: Rect, rest: Rect, k: f64) -> Opening {
    let m = &tokens.motion.export;
    // Its size never turns inside out on the spring's way past closed.
    let g = k.max(0.0);
    let lerp = |a: f64, b: f64| a + (b - a) * g;
    let glass = Rect::new(
        lerp(button.x, rest.x),
        lerp(button.y, rest.y),
        lerp(button.w, rest.w),
        lerp(button.h, rest.h),
    );
    let pill = button.h.min(button.w) / 2.0;
    let radius = lerp(pill, tokens.shape.radius_lens).min(glass.h.min(glass.w) / 2.0);
    let from = m.panel_content_from.clamp(0.0, 0.99);
    let lift = (1.0 - k.clamp(0.0, 1.0)) * tokens.space.sm;
    Opening {
        glass,
        radius,
        glass_opacity: (g / (1.0 - from).max(0.01)).min(1.0),
        content: ((k - from) / (1.0 - from)).clamp(0.0, 1.0),
        shift: (glass.center().0 - rest.center().0, glass.y - rest.y - lift),
    }
}

/// A failed export's ember on its button: its edge in the
/// warm gold and the halo round it, each 0 to 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ember {
    /// The warm edge.
    pub edge: f64,
    /// The halo.
    pub glow: f64,
}

/// The ember `since` the export failed: over `ember_beats` (rare) the edge warms
/// and the halo flares, brightest at `ember_flare` of the way, then settles to
/// `ember_rest`, where both stay. With reduced motion the halo does not flare: it
/// and the edge fade in together.
pub fn ember(tokens: &Tokens, since: Duration, reduced: bool) -> Ember {
    let m = &tokens.motion.export;
    let length = tokens.beats(m.ember_beats).as_secs_f64().max(1e-6);
    let t = (since.as_secs_f64() / length).clamp(0.0, 1.0);
    let edge = 1.0 - (1.0 - t) * (1.0 - t);
    let rest = m.ember_rest.clamp(0.0, 1.0);
    if reduced {
        return Ember {
            edge,
            glow: rest * edge,
        };
    }
    let flare = m.ember_flare.clamp(0.01, 0.99);
    let glow = if t < flare {
        t / flare
    } else {
        let u = (t - flare) / (1.0 - flare);
        let smooth = u * u * (3.0 - 2.0 * u);
        1.0 - (1.0 - rest) * smooth
    };
    Ember { edge, glow }
}

/// The stage filmed: the head row's export button and the panel under it.
const STAGE: (f64, f64) = (480.0, 360.0);
/// The button, at the stage's top right.
const BUTTON: Rect = Rect {
    x: 368.0,
    y: 16.0,
    w: 96.0,
    h: 32.0,
};
/// The panel at rest under it, its right edge on the button's.
const PANEL: Rect = Rect {
    x: 160.0,
    y: 56.0,
    w: 304.0,
    h: 288.0,
};
/// Script: it opens at the start and is closed again after this many beats.
const CLOSE_BEATS: f64 = 1.0;

/// The export panel opening and then closing (pointer), or its reduced variant.
pub struct ExportPanel {
    reduced: bool,
}

impl ExportPanel {
    /// Opened with the pointer.
    pub fn new() -> Self {
        Self { reduced: false }
    }

    /// With reduced motion: there at once, gone at once.
    pub fn reduced() -> Self {
        Self { reduced: true }
    }

    /// How open it is `t` after the press.
    fn openness(&self, tokens: &Tokens, t: Duration) -> f64 {
        let close = tokens.beats(CLOSE_BEATS);
        if self.reduced {
            return f64::from(u8::from(t < close));
        }
        let mut spring = Spring::new(
            tokens.spring(tokens.motion.export.panel_spring),
            Rest::UNIT,
            0.0,
        );
        spring.retarget(at(Duration::ZERO), 1.0);
        if t >= close {
            spring.retarget(at(close), 0.0);
        }
        spring.value(at(t))
    }
}

impl Default for ExportPanel {
    fn default() -> Self {
        Self::new()
    }
}

fn fill(id: &'static str, rect: Rect, radius: f64, ink: Ink, opacity: f64) -> Item {
    Item::Fill {
        id,
        rect,
        radius,
        ink,
        opacity,
        stroke: 0.0,
        turn: None,
    }
}

impl NamedMotion for ExportPanel {
    fn name(&self) -> &'static str {
        if self.reduced {
            "export-panel-reduced"
        } else {
            "export-panel"
        }
    }

    fn tier(&self) -> TierName {
        TierName::Common
    }

    fn stage(&self) -> (f64, f64) {
        STAGE
    }

    fn length(&self, tokens: &Tokens) -> Duration {
        tokens.beats(CLOSE_BEATS + tokens.tiers.common.max_beats)
    }

    fn cues(&self, tokens: &Tokens) -> Vec<CueMark> {
        vec![CueMark {
            cue: "select",
            start: Duration::ZERO,
            keyframe: cue_impact(tokens, "select"),
        }]
    }

    fn scene(&self, tokens: &Tokens, t: Duration) -> Scene {
        let k = self.openness(tokens, t);
        let o = opening(tokens, BUTTON, PANEL, k);
        let (s, row) = (&tokens.space, tokens.layout.row);
        let mut items = vec![
            Item::Glass {
                id: "export button",
                rect: BUTTON,
                radius: BUTTON.h / 2.0,
                surface: Surface::Popover,
                opacity: 1.0,
                scale: 1.0,
                brightness: 1.0,
                glint: None,
            },
            fill(
                "export button lit",
                BUTTON,
                BUTTON.h / 2.0,
                Ink::Accent,
                tokens.look.chosen,
            ),
        ];
        if o.glass_opacity > 0.0 {
            items.push(Item::Glass {
                id: "export panel",
                rect: o.glass,
                radius: o.radius,
                surface: Surface::Popover,
                opacity: o.glass_opacity,
                scale: 1.0,
                brightness: 1.0,
                glint: None,
            });
        }
        if o.content > 0.0 {
            // The panel's rows as blocks: the destinations, the shapes, and export.
            let inset = tokens.layout.inset;
            let x = PANEL.x + inset + o.shift.0;
            let w = PANEL.w - 2.0 * inset;
            let mut y = PANEL.y + inset + o.shift.1;
            let tile = row * 1.5;
            for i in 0..5 {
                let r = Rect::new(x + f64::from(i) * (tile + s.sm), y, tile, tile);
                let ink = if i == 0 { Ink::Accent } else { Ink::Fill };
                let strength = if i == 0 { tokens.look.chosen } else { 1.0 };
                items.push(fill(
                    "destination",
                    r,
                    tokens.shape.radius_md,
                    ink,
                    strength * o.content,
                ));
            }
            y += tile + s.xs + tokens.type_.label * tokens.type_.line + s.lg;
            items.push(fill(
                "shapes",
                Rect::new(x, y, w, row),
                tokens.shape.radius_sm,
                Ink::Fill,
                o.content,
            ));
            y += row + s.lg;
            items.push(fill(
                "export",
                Rect::new(x, y, w, row + s.sm),
                (row + s.sm) / 2.0,
                Ink::Accent,
                o.content,
            ));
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
mod tests {
    use super::{BUTTON, Ember, ExportPanel, PANEL, ember, opening};
    use crate::motions::NamedMotion;
    use glint_core::tokens::Tokens;

    #[test]
    fn closed_it_is_the_button_and_open_it_is_the_panel_its_content_last() {
        let tokens = Tokens::builtin();
        let shut = opening(&tokens, BUTTON, PANEL, 0.0);
        assert_eq!(shut.glass, BUTTON);
        assert_eq!(shut.glass_opacity, 0.0);
        assert_eq!(shut.content, 0.0);
        let open = opening(&tokens, BUTTON, PANEL, 1.0);
        assert_eq!(open.glass, PANEL);
        assert_eq!(open.content, 1.0);
        assert_eq!(open.shift, (0.0, 0.0));
        assert_eq!(open.radius, tokens.shape.radius_lens);
        let half = opening(&tokens, BUTTON, PANEL, 0.5);
        assert!(
            half.glass_opacity > 0.5,
            "the glass is there before its content"
        );
        assert_eq!(half.content, 0.0);
        // Coming in, the content stays within the glass, give or take its inset.
        for k in [0.85, 0.9, 0.95] {
            let o = opening(&tokens, BUTTON, PANEL, k);
            if o.content > 0.0 {
                let left = PANEL.x + tokens.layout.inset + o.shift.0;
                let right = PANEL.x + PANEL.w - tokens.layout.inset + o.shift.0;
                assert!(left >= o.glass.x - 1.0, "{k}: {left} < {}", o.glass.x);
                assert!(right <= o.glass.x + o.glass.w + 1.0, "{k}");
            }
        }
        let past = opening(&tokens, BUTTON, PANEL, -0.05);
        assert!(past.glass.w >= BUTTON.w && past.glass.h >= BUTTON.h);
    }

    #[test]
    fn it_springs_open_within_its_tier_and_turns_back_from_wherever_it_is() {
        let tokens = Tokens::builtin();
        let m = ExportPanel::new();
        let common = tokens.beats(tokens.tiers.common.max_beats);
        let open = m.openness(&tokens, common);
        assert!((open - 1.0).abs() < 0.03, "{open}");
        let close = tokens.beats(super::CLOSE_BEATS);
        let before = m.openness(&tokens, close);
        let after = m.openness(&tokens, close + std::time::Duration::from_millis(8));
        assert!((after - before).abs() < 0.05, "no jump on the turn");
        assert!(m.openness(&tokens, close + common) < 0.03);
        let r = ExportPanel::reduced();
        assert_eq!(r.openness(&tokens, std::time::Duration::ZERO), 1.0);
        assert_eq!(r.openness(&tokens, close), 0.0);
        assert!(r.reduced() && !m.reduced());
    }

    #[test]
    fn an_ember_warms_flares_and_rests_warm() {
        let tokens = Tokens::builtin();
        let m = &tokens.motion.export;
        let length = tokens.beats(m.ember_beats);
        let at = |k: f64| ember(&tokens, length.mul_f64(k), false);
        assert_eq!(
            at(0.0),
            Ember {
                edge: 0.0,
                glow: 0.0
            }
        );
        assert!(
            (at(m.ember_flare).glow - 1.0).abs() < 1e-9,
            "brightest at the flare"
        );
        let end = at(1.0);
        assert!((end.edge - 1.0).abs() < 1e-9);
        assert!((end.glow - m.ember_rest).abs() < 1e-9);
        assert_eq!(at(3.0), end, "it stays");
        // Reduced: no flare, the two together.
        let half = ember(&tokens, length / 2, true);
        assert!(half.glow <= m.ember_rest + 1e-9);
        assert!((half.glow - m.ember_rest * half.edge).abs() < 1e-9);
    }
}
