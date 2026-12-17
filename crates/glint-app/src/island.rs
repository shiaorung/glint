//! The Island's state: open or idle, the pointer's intent, its
//! size on a spring and the comet. Decisions only: the time comes in as `now`.
//!
//! A press opens it to stay until a place is chosen, Escape, or a press elsewhere.
//! Set to open on hover, resting on it opens it after
//! `island.open_beats` and the pointer being away closes it after
//! `island.close_beats` (about 280 and 380 ms, on the beat grid).
//!
//! Its rim lights as the pointer comes near: none far off, rising
//! smoothly over `island.reach`, whole on it; on a spring, so leaving the window
//! fades it.

use glint_core::clock::Timestamp;
use glint_core::config::IslandOpens;
use glint_core::tokens::Tokens;
use glint_ui::motion::{Rest, Spring};
use glint_ui::rim::Comet;

use crate::reveal::Reveal;

/// Where the comet starts: the Island's left end, so it runs over the top left to
/// right first, the way the place's name inks in.
pub const COMET_FROM: f64 = 0.75;

/// What the pointer means to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Intent {
    /// Over the idle Island since then: it opens once it has rested long enough.
    Over(Timestamp),
    /// Away from the open Island since then: it closes once away long enough.
    Away(Timestamp),
}

/// The Island.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Island {
    /// Open: the places show.
    pub open: bool,
    /// Opened by a press: the pointer leaving does not close it.
    pub held: bool,
    /// What the pointer means to do, if anything.
    pub intent: Option<Intent>,
    /// How open it is, 0 idle to 1 open, on its spring.
    size: Reveal,
    /// The comet a navigation sends round its rim.
    pub comet: Comet,
    /// How near the pointer is, 0 far to 1 on it: what the rim's light goes to.
    pub near: f64,
    /// The rim's light on its way to `near`; `None` at rest there.
    glow: Option<Spring>,
}

impl Island {
    /// How open it is at `now`: 0 idle, 1 open, a little past either while its
    /// spring settles.
    pub fn openness(&self, now: Timestamp) -> f64 {
        self.size.value(self.open, now)
    }

    /// Opens or closes it at `now`, from wherever its size is; with reduced motion
    /// at once.
    pub fn set_open(&mut self, open: bool, now: Timestamp, tokens: &Tokens, reduced: bool) {
        self.intent = None;
        if !open {
            self.held = false;
        }
        if self.open == open {
            return;
        }
        self.open = open;
        self.size
            .go(open, now, tokens.island.spring, tokens, reduced);
    }

    /// The pointer is (or is not) over it at `now`: an intent starts, or ends. Set
    /// to open on a press, resting on it opens nothing.
    pub fn pointer(&mut self, over: bool, opens: IslandOpens, now: Timestamp) {
        let hover = opens == IslandOpens::Hover;
        self.intent = match (self.open, over, self.intent) {
            // Already on its way: the first moment counts.
            (false, true, Some(Intent::Over(at))) if hover => Some(Intent::Over(at)),
            (false, true, _) if hover => Some(Intent::Over(now)),
            (true, false, Some(Intent::Away(at))) => Some(Intent::Away(at)),
            (true, false, _) if !self.held => Some(Intent::Away(now)),
            _ => None,
        };
    }

    /// How near the pointer is at `now`, 0 far to 1 on it: the rim's light goes
    /// there on `island.glow_spring`; with reduced motion at once.
    pub fn nearness(&mut self, near: f64, now: Timestamp, tokens: &Tokens, reduced: bool) {
        let near = near.clamp(0.0, 1.0);
        if (near - self.near).abs() < f64::EPSILON {
            return;
        }
        if reduced {
            self.near = near;
            self.glow = None;
            return;
        }
        let params = tokens.spring(tokens.island.glow_spring);
        let mut spring = self
            .glow
            .unwrap_or_else(|| Spring::new(params, Rest::UNIT, self.near));
        spring.retarget(now, near);
        self.near = near;
        self.glow = Some(spring);
    }

    /// The rim's light at `now`, 0 to 1: the pointer's nearness, on its spring.
    pub fn glow(&self, now: Timestamp) -> f64 {
        self.glow
            .map_or(self.near, |s| s.value(now))
            .clamp(0.0, 1.0)
    }

    /// Once a frame: an intent that has lasted long enough is carried out, and a
    /// settled spring is let go.
    pub fn tick(&mut self, now: Timestamp, tokens: &Tokens, reduced: bool) {
        let k = &tokens.island;
        let lasted = |at: Timestamp, beats: f64| now.saturating_since(at) >= tokens.beats(beats);
        match self.intent {
            Some(Intent::Over(at)) if lasted(at, k.open_beats) => {
                self.set_open(true, now, tokens, reduced);
            }
            Some(Intent::Away(at)) if lasted(at, k.close_beats) => {
                self.set_open(false, now, tokens, reduced);
            }
            _ => {}
        }
        self.size.tick(now);
        if self.glow.is_some_and(|s| s.is_settled(now)) {
            self.glow = None;
        }
    }

    /// A place was chosen at `now`: the Island closes and, unless by the keyboard
    /// (whose paths skip animation), the comet runs round.
    pub fn navigated(&mut self, now: Timestamp, tokens: &Tokens, reduced: bool, keyboard: bool) {
        if !keyboard {
            self.comet.trigger(now, COMET_FROM, reduced);
        }
        self.set_open(false, now, tokens, reduced);
    }

    /// Whether anything about it is still changing at `now`.
    pub fn animating(&self, tokens: &Tokens, now: Timestamp) -> bool {
        self.intent.is_some()
            || self.size.moving(now)
            || self.glow.is_some_and(|s| !s.is_settled(now))
            || self.comet.is_active(tokens, now)
    }
}

#[cfg(test)]
mod tests {
    use super::{Intent, Island};
    use glint_core::clock::Timestamp;
    use glint_core::config::IslandOpens;
    use glint_core::tokens::Tokens;

    const HOVER: IslandOpens = IslandOpens::Hover;

    fn ms(n: u64) -> Timestamp {
        Timestamp::from_nanos(n * 1_000_000)
    }

    #[test]
    fn resting_on_it_opens_it_and_leaving_it_closes_it_after_their_beats() {
        let tokens = Tokens::builtin();
        let mut island = Island::default();
        island.pointer(true, HOVER, ms(0));
        island.pointer(true, HOVER, ms(100));
        island.tick(ms(200), &tokens, false);
        assert!(!island.open, "not yet");
        island.tick(ms(250), &tokens, false);
        assert!(island.open);
        // Its size springs open: under way, then settled at 1.
        assert!(island.openness(ms(300)) > 0.0 && island.openness(ms(300)) < 1.2);
        island.tick(ms(2_000), &tokens, false);
        assert_eq!(island.openness(ms(2_000)), 1.0);
        // Away, back before the close beats: it stays.
        island.pointer(false, HOVER, ms(2_100));
        island.pointer(true, HOVER, ms(2_300));
        island.tick(ms(2_600), &tokens, false);
        assert!(island.open && island.intent.is_none());
        island.pointer(false, HOVER, ms(3_000));
        island.tick(ms(3_374), &tokens, false);
        assert!(island.open);
        island.tick(ms(3_375), &tokens, false);
        assert!(!island.open);
    }

    #[test]
    fn opened_by_a_press_it_stays_until_a_place_is_chosen() {
        let tokens = Tokens::builtin();
        let mut island = Island::default();
        island.set_open(true, ms(0), &tokens, false);
        island.held = true;
        island.pointer(false, HOVER, ms(10));
        assert_eq!(island.intent, None);
        island.tick(ms(5_000), &tokens, false);
        assert!(island.open);
        island.navigated(ms(5_000), &tokens, false, false);
        assert!(!island.open && !island.held);
        assert!(island.comet.is_active(&tokens, ms(5_100)));
        assert!(island.animating(&tokens, ms(5_100)));
    }

    #[test]
    fn a_change_of_mind_retargets_its_size_without_a_jump_and_reduced_motion_snaps() {
        let tokens = Tokens::builtin();
        let mut island = Island::default();
        island.set_open(true, ms(0), &tokens, false);
        let mid = island.openness(ms(60));
        island.set_open(false, ms(60), &tokens, false);
        assert!((island.openness(ms(60)) - mid).abs() < 1e-9);
        assert!(island.openness(ms(80)) > 0.0);
        let mut reduced = Island::default();
        reduced.set_open(true, ms(0), &tokens, true);
        assert_eq!(reduced.openness(ms(0)), 1.0);
        assert!(matches!(
            {
                let mut i = Island::default();
                i.pointer(true, HOVER, ms(7));
                i.intent
            },
            Some(Intent::Over(_))
        ));
    }

    #[test]
    fn set_to_open_on_a_press_resting_on_it_opens_nothing() {
        let tokens = Tokens::builtin();
        let mut island = Island::default();
        island.pointer(true, IslandOpens::Click, ms(0));
        assert_eq!(island.intent, None);
        island.tick(ms(5_000), &tokens, false);
        assert!(!island.open);
        // A press still opens it, to stay.
        island.set_open(true, ms(5_000), &tokens, false);
        island.held = true;
        island.pointer(false, IslandOpens::Click, ms(5_100));
        island.tick(ms(9_000), &tokens, false);
        assert!(island.open);
    }

    #[test]
    fn its_light_follows_the_pointer_near_on_a_spring_and_reduced_motion_snaps() {
        let tokens = Tokens::builtin();
        let mut island = Island::default();
        assert_eq!(island.glow(ms(0)), 0.0, "dark with the pointer away");
        island.nearness(1.0, ms(0), &tokens, false);
        assert_eq!(island.glow(ms(0)), 0.0, "from where it was");
        let rising = island.glow(ms(40));
        assert!(rising > 0.0 && rising < 1.0, "{rising}");
        assert!(island.animating(&tokens, ms(40)));
        island.tick(ms(2_000), &tokens, false);
        assert!((island.glow(ms(2_000)) - 1.0).abs() < 1e-9);
        assert!(!island.animating(&tokens, ms(2_000)));
        // Turned back on its way: no jump.
        island.nearness(0.0, ms(2_000), &tokens, false);
        let at = island.glow(ms(2_030));
        island.nearness(0.5, ms(2_030), &tokens, false);
        assert!((island.glow(ms(2_030)) - at).abs() < 1e-9);
        let mut reduced = Island::default();
        reduced.nearness(0.6, ms(0), &tokens, true);
        assert_eq!(reduced.glow(ms(0)), 0.6);
    }
}
