//! The library's arrangement, chosen: the one control in
//! the Clips tab's upper right opens a small popover of glass listing the choices,
//! the chosen ones marked; a choice applies at once and the popover stays, so both
//! orders can be set in one visit; Escape, a press elsewhere, a scroll or the control
//! again closes it. Pure: the time comes in as `now`, the arrangement comes in and
//! goes out as data.
//!
//! It comes and goes on one timed fade of `motion.library.arrange_beats`, growing
//! from `arrange_from` of its size as it fades in, from wherever it is when turned
//! (reduced motion: the same fade, no growth).

use glint_core::clock::Timestamp;
use glint_core::config::{ClipOrder, GameOrder, Library};
use glint_core::tokens::{EasingName, Tokens};
use glint_ui::motion::Tween;

/// One line of the popover.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    /// A section per game, or one grid.
    ByGame,
    /// The games' order.
    Games(GameOrder),
    /// The clips' order.
    Clips(ClipOrder),
}

/// The games' orders, as listed.
pub const GAME_ORDERS: [GameOrder; 5] = [
    GameOrder::Recent,
    GameOrder::AToZ,
    GameOrder::ZToA,
    GameOrder::MostClips,
    GameOrder::LeastClips,
];

/// The clips' orders, as listed.
pub const CLIP_ORDERS: [ClipOrder; 5] = [
    ClipOrder::Newest,
    ClipOrder::Oldest,
    ClipOrder::Viewed,
    ClipOrder::Longest,
    ClipOrder::Shortest,
];

/// The lines listed for `prefs`, in order: the grouping, then the games' orders
/// (only while grouped by game: one grid has no games to order), then the clips'.
pub fn choices(prefs: &Library) -> Vec<Choice> {
    let mut out = vec![Choice::ByGame];
    if prefs.by_game {
        out.extend(GAME_ORDERS.map(Choice::Games));
    }
    out.extend(CLIP_ORDERS.map(Choice::Clips));
    out
}

/// Whether `choice` is what `prefs` holds (the grouping: whether it is on).
pub fn chosen(prefs: &Library, choice: Choice) -> bool {
    match choice {
        Choice::ByGame => prefs.by_game,
        Choice::Games(order) => prefs.games == order,
        Choice::Clips(order) => prefs.clips == order,
    }
}

/// `prefs` with `choice` taken: an order is set, the grouping turned. `None` when
/// nothing changes (an order already chosen).
pub fn take(prefs: &Library, choice: Choice) -> Option<Library> {
    let mut next = *prefs;
    match choice {
        Choice::ByGame => next.by_game = !next.by_game,
        Choice::Games(order) => next.games = order,
        Choice::Clips(order) => next.clips = order,
    }
    (next != *prefs).then_some(next)
}

/// The popover's state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Arranger {
    /// Open: it takes the keys and presses.
    pub open: bool,
    /// The keyboard's line, among [`choices`].
    pub at: usize,
    /// How far in it is, 0 gone to 1 whole, on its timed fade.
    fade: Tween,
}

impl Default for Arranger {
    fn default() -> Self {
        Self {
            open: false,
            at: 0,
            // At rest its curve is never read.
            fade: Tween::rest(0.0, glint_core::tokens::CubicBezier([0.0, 0.0, 1.0, 1.0])),
        }
    }
}

impl Arranger {
    /// Opens or closes it at `now`, from wherever its fade is. Opening puts the
    /// keyboard on the first chosen line after the grouping (the clips' order when
    /// not grouped), so Enter there changes nothing by surprise.
    pub fn set_open(&mut self, open: bool, prefs: &Library, now: Timestamp, tokens: &Tokens) {
        if self.open == open {
            return;
        }
        self.open = open;
        if open {
            let list = choices(prefs);
            self.at = list
                .iter()
                .skip(1)
                .position(|c| chosen(prefs, *c))
                .map_or(0, |i| i + 1);
        }
        let curve = tokens.ease(if open {
            EasingName::Standard
        } else {
            EasingName::Exit
        });
        let length = tokens.beats(tokens.motion.library.arrange_beats);
        self.fade.go(now, f64::from(u8::from(open)), length, curve);
    }

    /// How far in it is at `now`, 0 to 1.
    pub fn shown(&self, now: Timestamp) -> f64 {
        self.fade.value(now).clamp(0.0, 1.0)
    }

    /// How big it is at `now`, a share of its size: from `arrange_from` as it fades
    /// in to whole; with reduced motion always whole.
    pub fn scale(&self, now: Timestamp, tokens: &Tokens, reduced: bool) -> f64 {
        if reduced {
            return 1.0;
        }
        let from = tokens.motion.library.arrange_from;
        from + (1.0 - from) * self.shown(now)
    }

    /// The keyboard a line down (or up) of `count`; it stops at the ends.
    pub fn step(&mut self, down: bool, count: usize) {
        self.at = if down {
            (self.at + 1).min(count.saturating_sub(1))
        } else {
            self.at.saturating_sub(1)
        };
    }

    /// Whether its fade is still under way at `now`.
    pub fn moving(&self, now: Timestamp) -> bool {
        !self.fade.is_done(now)
    }
}

#[cfg(test)]
mod tests {
    use super::{Arranger, Choice, choices, chosen, take};
    use glint_core::clock::Timestamp;
    use glint_core::config::{ClipOrder, GameOrder, Library};
    use glint_core::tokens::Tokens;

    fn ms(n: u64) -> Timestamp {
        Timestamp::from_nanos(n * 1_000_000)
    }

    #[test]
    fn the_games_orders_are_listed_only_while_grouped_by_game() {
        let grouped = Library::default();
        assert_eq!(choices(&grouped).len(), 11);
        let flat = Library {
            by_game: false,
            ..grouped
        };
        let list = choices(&flat);
        assert_eq!(list.len(), 6);
        assert!(!list.iter().any(|c| matches!(c, Choice::Games(_))));
        assert!(chosen(&grouped, Choice::ByGame) && !chosen(&flat, Choice::ByGame));
        assert!(chosen(&grouped, Choice::Games(GameOrder::Recent)));
        assert!(chosen(&grouped, Choice::Clips(ClipOrder::Newest)));
    }

    #[test]
    fn a_choice_takes_at_once_and_one_already_chosen_changes_nothing() {
        let prefs = Library::default();
        let next = take(&prefs, Choice::Clips(ClipOrder::Viewed)).expect("changed");
        assert_eq!(next.clips, ClipOrder::Viewed);
        assert_eq!(take(&prefs, Choice::Games(GameOrder::Recent)), None);
        let flat = take(&prefs, Choice::ByGame).expect("turned");
        assert!(!flat.by_game);
        assert!(take(&flat, Choice::ByGame).expect("back").by_game);
    }

    #[test]
    fn it_fades_in_and_out_in_its_time_from_wherever_it_is() {
        let tokens = Tokens::builtin();
        let length = tokens.beats(tokens.motion.library.arrange_beats);
        assert!((140..=180).contains(&length.as_millis()), "{length:?}");
        let mut a = Arranger::default();
        let prefs = Library::default();
        a.set_open(true, &prefs, ms(0), &tokens);
        assert_eq!(a.at, 1, "on the games' chosen order");
        assert_eq!(a.shown(ms(0)), 0.0);
        let mid = a.shown(ms(80));
        assert!(mid > 0.0 && mid < 1.0);
        assert!(a.scale(ms(80), &tokens, false) < 1.0);
        assert_eq!(a.scale(ms(80), &tokens, true), 1.0, "reduced: no growth");
        // Turned back on its way: from where it was, no jump.
        a.set_open(false, &prefs, ms(80), &tokens);
        assert!((a.shown(ms(80)) - mid).abs() < 1e-9);
        assert!(a.moving(ms(100)));
        assert_eq!(a.shown(ms(81 + length.as_millis() as u64)), 0.0);
        assert!(!a.moving(ms(1_000)));
    }

    #[test]
    fn the_keyboard_walks_the_lines_and_stops_at_the_ends() {
        let mut a = Arranger::default();
        a.step(false, 11);
        assert_eq!(a.at, 0);
        for _ in 0..20 {
            a.step(true, 11);
        }
        assert_eq!(a.at, 10);
    }
}
