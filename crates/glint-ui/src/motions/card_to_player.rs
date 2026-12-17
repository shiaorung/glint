//! Open clip: the card expands into the player, then the timeline grows from the
//! player (a shared-element transition).

use std::time::Duration;

use glint_core::tokens::{EasingName, SpringName, Tokens};

use super::{CueMark, NamedMotion, TierName, at, cue_impact, first_time};
use crate::motion::{Rest, Spring, Tween};
use crate::scene::{Item, Rect, Scene, Surface};

/// How the clip was opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenVia {
    /// Click: shared element on a spring.
    Pointer,
    /// Enter key: faster, no overshoot.
    Keyboard,
    /// Reduced motion: fades in place.
    Reduced,
}

/// The card-to-player shared-element transition.
pub struct CardToPlayer {
    via: OpenVia,
}

const STAGE: (f64, f64) = (640.0, 400.0);
const CARD_W: f64 = 140.0;
const CARD_H: f64 = 78.75;
const CARD_Y: f64 = 40.0;
const GAP: f64 = 16.0;
const CARDS: usize = 4;
const OPENED: usize = 1;
const PLAYER: Rect = Rect::new(16.0, 16.0, 592.0, 333.0);
const TIMELINE_GAP: f64 = 8.0;
const TIMELINE_H: f64 = 32.0;
/// The rest of the library steps back while the player is open.
const OTHERS_OPACITY: f64 = 0.25;
const OTHERS_SCALE: f64 = 0.97;
/// The card counts as landed within half a pixel of the player's width.
const LANDED_PX: f64 = 0.5;

/// How far the timeline has grown from the player's bottom edge `t` after the open
/// began, as a share of its height (a spring: it may pass 1 a little), and its
/// opacity. The app grows its timeline with this too.
pub fn timeline_growth(tokens: &Tokens, via: OpenVia, t: Duration) -> (f64, f64) {
    let ctp = &tokens.motion.card_to_player;
    let now = at(t);
    let standard = tokens.ease(EasingName::Standard);
    match via {
        OpenVia::Pointer => {
            let delay = tokens.beats(ctp.timeline_delay_beats);
            let mut h = Spring::new(tokens.spring(ctp.timeline_spring), Rest::UNIT, 0.0);
            let mut o = Tween::rest(0.0, standard);
            if t >= delay {
                h.retarget(at(delay), 1.0);
                o.go(at(delay), 1.0, tokens.beats(0.25), standard);
            }
            (h.value(now).max(0.0), o.value(now))
        }
        OpenVia::Keyboard => {
            let mut o = Tween::rest(0.0, standard);
            o.go(
                at(Duration::ZERO),
                1.0,
                tokens.beats(ctp.keyboard_beats),
                standard,
            );
            (o.value(now), o.value(now))
        }
        OpenVia::Reduced => {
            let mut o = Tween::rest(0.0, standard);
            o.go(
                at(Duration::ZERO),
                1.0,
                tokens.beats(tokens.motion.reduced.fade_beats),
                standard,
            );
            (1.0, o.value(now))
        }
    }
}

fn card_rect(index: usize) -> Rect {
    Rect::new(GAP + index as f64 * (CARD_W + GAP), CARD_Y, CARD_W, CARD_H)
}

impl CardToPlayer {
    /// An open via `via`.
    pub fn new(via: OpenVia) -> Self {
        Self { via }
    }

    /// The player rectangle at `t`.
    fn player_rect(&self, tokens: &Tokens, t: Duration) -> Rect {
        let from = card_rect(OPENED);
        match self.via {
            OpenVia::Pointer => {
                let params = tokens.spring(tokens.motion.card_to_player.spring);
                let spring = |a: f64, b: f64| {
                    let mut s = Spring::new(params, Rest::PIXELS, a);
                    s.retarget(at(Duration::ZERO), b);
                    s.value(at(t))
                };
                Rect::new(
                    spring(from.x, PLAYER.x),
                    spring(from.y, PLAYER.y),
                    spring(from.w, PLAYER.w),
                    spring(from.h, PLAYER.h),
                )
            }
            OpenVia::Keyboard => {
                let curve = tokens.ease(EasingName::Standard);
                let mut p = Tween::rest(0.0, curve);
                p.go(
                    at(Duration::ZERO),
                    1.0,
                    tokens.beats(tokens.motion.card_to_player.keyboard_beats),
                    curve,
                );
                from.lerp(&PLAYER, p.value(at(t)))
            }
            OpenVia::Reduced => PLAYER,
        }
    }

    /// When the player lands: the cue's key frame.
    fn landed_at(&self, tokens: &Tokens) -> Duration {
        match self.via {
            OpenVia::Pointer => first_time(tokens.beats(2.0), |t| {
                self.player_rect(tokens, t).w >= PLAYER.w - LANDED_PX
            }),
            OpenVia::Keyboard => tokens.beats(tokens.motion.card_to_player.keyboard_beats),
            OpenVia::Reduced => tokens.beats(tokens.motion.reduced.fade_beats),
        }
    }
}

impl NamedMotion for CardToPlayer {
    fn name(&self) -> &'static str {
        match self.via {
            OpenVia::Pointer => "card-to-player",
            OpenVia::Keyboard => "card-to-player-keyboard",
            OpenVia::Reduced => "card-to-player-reduced",
        }
    }

    fn tier(&self) -> TierName {
        match self.via {
            OpenVia::Keyboard => TierName::Constant,
            OpenVia::Pointer | OpenVia::Reduced => TierName::Common,
        }
    }

    fn stage(&self) -> (f64, f64) {
        STAGE
    }

    fn length(&self, tokens: &Tokens) -> Duration {
        match self.via {
            OpenVia::Pointer => tokens.beats(1.25),
            OpenVia::Keyboard | OpenVia::Reduced => tokens.beats(0.5),
        }
    }

    fn cues(&self, tokens: &Tokens) -> Vec<CueMark> {
        let keyframe = self.landed_at(tokens);
        vec![CueMark {
            cue: "confirm",
            start: keyframe.saturating_sub(cue_impact(tokens, "confirm")),
            keyframe,
        }]
    }

    fn scene(&self, tokens: &Tokens, t: Duration) -> Scene {
        let now = at(t);
        let standard = tokens.ease(EasingName::Standard);
        let fade = tokens.beats(tokens.motion.reduced.fade_beats);

        // The rest of the library steps back (constant tier: snappy, no flourish).
        let mut others_opacity = Tween::rest(1.0, standard);
        let mut others_scale = Spring::new(tokens.spring(SpringName::Snappy), Rest::UNIT, 1.0);
        others_opacity.go(
            at(Duration::ZERO),
            OTHERS_OPACITY,
            tokens.beats(0.25),
            standard,
        );
        if self.via == OpenVia::Reduced {
            others_scale.snap(at(Duration::ZERO), 1.0);
        } else {
            others_scale.retarget(at(Duration::ZERO), OTHERS_SCALE);
        }

        let player = self.player_rect(tokens, t);
        let (player_opacity, card_opacity) = match self.via {
            OpenVia::Reduced => {
                let mut tween = Tween::rest(0.0, standard);
                tween.go(at(Duration::ZERO), 1.0, fade, standard);
                let v = tween.value(now);
                (v, 1.0 - v)
            }
            OpenVia::Pointer | OpenVia::Keyboard => (1.0, 0.0),
        };

        // The timeline grows from the player's bottom edge.
        let (grown, timeline_opacity) = timeline_growth(tokens, self.via, t);
        let timeline_h = TIMELINE_H * grown;

        let mut items = Vec::new();
        for index in (0..CARDS).filter(|i| *i != OPENED) {
            let rect = card_rect(index);
            items.push(Item::Thumb {
                id: ["card-0", "card-1", "card-2", "card-3"][index],
                rect,
                radius: tokens.shape.radius_sm,
                blur: 0.0,
                opacity: others_opacity.value(now),
                scale: others_scale.value(now),
            });
        }
        if card_opacity > 0.0 {
            items.push(Item::Thumb {
                id: "card-1",
                rect: card_rect(OPENED),
                radius: tokens.shape.radius_sm,
                blur: 0.0,
                opacity: card_opacity,
                scale: 1.0,
            });
        }
        items.push(Item::Glass {
            id: "player",
            rect: player,
            radius: tokens.shape.radius_lg,
            surface: Surface::Card,
            opacity: player_opacity,
            scale: 1.0,
            brightness: 1.0,
            glint: None,
        });
        items.push(Item::Thumb {
            id: "video",
            rect: player,
            radius: tokens.shape.radius_lg,
            blur: 0.0,
            opacity: player_opacity,
            scale: 1.0,
        });
        items.push(Item::Glass {
            id: "timeline",
            rect: Rect::new(
                PLAYER.x,
                PLAYER.y + PLAYER.h + TIMELINE_GAP,
                PLAYER.w,
                timeline_h,
            ),
            radius: tokens.shape.radius_sm,
            surface: Surface::Chrome,
            opacity: timeline_opacity,
            scale: 1.0,
            brightness: 1.0,
            glint: None,
        });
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
        self.via == OpenVia::Reduced
    }
}

#[cfg(test)]
mod tests {
    use super::{CardToPlayer, NamedMotion, OpenVia, PLAYER};
    use glint_core::tokens::Tokens;

    #[test]
    fn keyboard_lands_faster_than_pointer_and_without_overshoot() {
        let tokens = Tokens::builtin();
        let pointer = CardToPlayer::new(OpenVia::Pointer).landed_at(&tokens);
        let keyboard = CardToPlayer::new(OpenVia::Keyboard);
        assert!(keyboard.landed_at(&tokens) < pointer);
        let widest = (0..300)
            .map(|ms| {
                keyboard
                    .player_rect(&tokens, std::time::Duration::from_millis(ms))
                    .w
            })
            .fold(0.0, f64::max);
        assert!(widest <= PLAYER.w + 1e-9);
    }

    #[test]
    fn pointer_lands_within_the_common_tier() {
        let tokens = Tokens::builtin();
        let landed = CardToPlayer::new(OpenVia::Pointer).landed_at(&tokens);
        assert!(
            landed <= tokens.beats(tokens.tiers.common.max_beats),
            "{landed:?}"
        );
        let _ = CardToPlayer::new(OpenVia::Reduced).name();
    }
}
