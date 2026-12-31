//! Springs by key: the one shape under four motions, each card, switch,
//! row or slider with its own spring, from wherever it is.
//!
//! - The cards lift toward the hand: the card under it grows a little on
//!   a snappy spring and the one it left settles back ([`lift`]). With reduced
//!   motion nothing lifts (the light under the card still says where
//!   the hand is).
//! - One card is lit: its light comes and goes on a spring of its own, slower than
//!   the lift, and turns down on the card it leaves as it turns up on the next
//!   ([`glow`]).
//! - Switches glide: a thumb travels to its new side on a heavy spring
//!   however its setting turned (a press, a key, the service), and its track's
//!   accent with it; while pressed it stretches toward where it will go ([`flip`]).
//! - The export panel grows to a row it gains and shrinks from one it loses:
//!   the glass follows the row on the panel's own spring, what is under
//!   it slides with it, and it fades in where it lands ([`Grows`]).
//! - A slider's bar grows to the hand and again as it is held: from
//!   `slider.bar` at rest to `bar_hover` under the hand and `bar_held` while
//!   dragged, on the touch spring ([`grip`]).
//! - Clips' chosen card has its lens and edge: they come on the mark
//!   spring, at once from the keys, and the card left lets go of them the same way
//!   ([`choose`]).
//! - Studio's snap guides fade in as a snap takes and out as it lets go or the drag
//!   ends, on the mark spring ([`guides`]).
//!
//! Pure: what each key wants and the time come in; where each spring is goes out.

use glint_core::clock::Timestamp;
use glint_core::studio::Guide;
use glint_core::tokens::{SpringParams, Tokens};
use glint_ui::motion::{Rest, Spring};

use crate::view::Target;

/// What a spring is kept by.
pub trait Key: Clone {
    /// Whether `self` names the same thing as `other`.
    fn is(&self, other: &Self) -> bool;
}

impl Key for Target {
    /// A slider is the same control whatever value rides in it.
    fn is(&self, other: &Self) -> bool {
        self.same(*other)
    }
}

impl Key for String {
    fn is(&self, other: &Self) -> bool {
        self == other
    }
}

impl Key for Guide {
    fn is(&self, other: &Self) -> bool {
        self == other
    }
}

/// Each key seen, with its spring.
#[derive(Clone, Debug, PartialEq)]
pub struct Springs<K> {
    all: Vec<(K, Spring)>,
}

impl<K> Default for Springs<K> {
    fn default() -> Self {
        Self { all: Vec::new() }
    }
}

/// `spring` heads for `want` from where it is at `now`, or is there at once.
fn aim(spring: &mut Spring, want: f64, now: Timestamp, at_once: bool) {
    if spring.target() != want {
        if at_once {
            spring.snap(now, want);
        } else {
            spring.retarget(now, want);
        }
    }
}

impl<K: Key> Springs<K> {
    /// Where `key`'s spring is at `now` (a little past its end on its way): `None`
    /// for a key not seen, or forgotten at rest.
    pub fn at(&self, key: &K, now: Timestamp) -> Option<f64> {
        self.all
            .iter()
            .find(|(k, _)| k.is(key))
            .map(|(_, s)| s.value(now))
    }

    /// Whether a spring is still moving at `now`.
    pub fn moving(&self, now: Timestamp) -> bool {
        self.all.iter().any(|(_, s)| !s.is_settled(now))
    }

    /// Every key kept, and where its spring is at `now`.
    pub fn each(&self, now: Timestamp) -> impl Iterator<Item = (&K, f64)> {
        self.all.iter().map(move |(k, s)| (k, s.value(now)))
    }

    /// `key` wants to be at `want` at `now`: seen for the first time it rests there;
    /// otherwise it heads there from where it is, or with `at_once` is there.
    fn watch(&mut self, key: &K, want: f64, now: Timestamp, params: SpringParams, at_once: bool) {
        match self.all.iter_mut().find(|(k, _)| k.is(key)) {
            Some((_, s)) => aim(s, want, now, at_once),
            None => self
                .all
                .push((key.clone(), Spring::new(params, Rest::UNIT, want))),
        }
    }

    /// Each key in `levels` heads for its level at `now` (the highest, if named
    /// twice), seen for the first time from 0; every other heads back to 0 and is
    /// forgotten there.
    fn hold(&mut self, levels: &[(K, f64)], now: Timestamp, params: SpringParams, at_once: bool) {
        for (key, _) in levels {
            if !self.all.iter().any(|(k, _)| k.is(key)) {
                self.all
                    .push((key.clone(), Spring::new(params, Rest::UNIT, 0.0)));
            }
        }
        for (k, s) in &mut self.all {
            let want = levels
                .iter()
                .filter(|(key, _)| key.is(k))
                .fold(0.0, |m, (_, level)| f64::max(m, *level));
            aim(s, want, now, at_once);
        }
        self.all
            .retain(|(_, s)| s.target() != 0.0 || !s.is_settled(now));
    }
}

/// The hand is on the card of clip `on`, or on none, at `now`: that card lifts (0 at
/// rest to 1 lifted) and every other settles back. With reduced motion nothing
/// lifts.
pub fn lift(
    cards: &mut Springs<String>,
    on: Option<&str>,
    now: Timestamp,
    tokens: &Tokens,
    reduced: bool,
) {
    if reduced {
        cards.all.clear();
        return;
    }
    let levels: Vec<(String, f64)> = on.map(|id| (id.to_owned(), 1.0)).into_iter().collect();
    let params = tokens.spring(tokens.motion.library.lift_spring);
    cards.hold(&levels, now, params, false);
}

/// The card of clip `on` is the one lit, or none, at `now`: its light comes, 0 to 1,
/// and every other's goes, each from wherever it is. Light does not travel, so
/// reduced motion keeps it.
pub fn glow(cards: &mut Springs<String>, on: Option<&str>, now: Timestamp, tokens: &Tokens) {
    let levels: Vec<(String, f64)> = on.map(|id| (id.to_owned(), 1.0)).into_iter().collect();
    let params = tokens.spring(tokens.motion.library.glow_spring);
    cards.hold(&levels, now, params, false);
}

/// The cards of the clips `on` are those chosen, or none, at `now`: their lens
/// and edge come (0 to 1) on `motion.presence.mark_spring`, at once when the keys
/// chose them, and every other card lets go of them the same way and
/// is forgotten at 0. With reduced motion, at once.
pub fn choose(
    cards: &mut Springs<String>,
    on: &[&str],
    now: Timestamp,
    tokens: &Tokens,
    keys: bool,
    reduced: bool,
) {
    let params = tokens.spring(tokens.motion.presence.mark_spring);
    for id in on {
        if !cards.all.iter().any(|(k, _)| k == id) {
            let comes = Spring::new(params, Rest::UNIT, 0.0);
            cards.all.push(((*id).to_owned(), comes));
        }
    }
    for (k, s) in &mut cards.all {
        let want = f64::from(u8::from(on.contains(&k.as_str())));
        aim(s, want, now, reduced || keys && want == 1.0);
    }
    cards
        .all
        .retain(|(_, s)| s.target() != 0.0 || !s.is_settled(now));
}

/// The line `on` of the open menu is the one lit at `now`, the last the hand or the
/// keys came to: the hand's light comes and goes on `motion.touch.spring`, as every
/// wash does; the keys' is there at once. With no menu, none is kept, so the next
/// one opens with its line lit.
pub fn line(
    lines: &mut Springs<Target>,
    on: Option<Target>,
    now: Timestamp,
    tokens: &Tokens,
    keys: bool,
) {
    let Some(on) = on else {
        lines.all.clear();
        return;
    };
    let params = tokens.spring(tokens.motion.touch.spring);
    if lines.all.is_empty() {
        lines.watch(&on, 1.0, now, params, true);
    } else {
        lines.hold(&[(on, 1.0)], now, params, keys);
    }
}

/// The snap guides `shown` at `now`: each comes (0 to 1) on
/// `motion.presence.mark_spring` as its snap takes, from wherever it is, and every
/// other goes the same way and is forgotten at 0. With reduced motion, at once.
pub fn guides(
    lines: &mut Springs<Guide>,
    shown: &[Guide],
    now: Timestamp,
    tokens: &Tokens,
    reduced: bool,
) {
    let params = tokens.spring(tokens.motion.presence.mark_spring);
    let levels: Vec<(Guide, f64)> = shown.iter().map(|g| (*g, 1.0)).collect();
    lines.hold(&levels, now, params, reduced);
}

/// `target`'s setting is `on` at `now`: its switch's thumb (0 off, 1 on) rests there
/// when first seen and glides when it turns; with reduced motion it is there at
/// once (the track's color still says it changed).
pub fn flip(
    switches: &mut Springs<Target>,
    target: Target,
    on: bool,
    now: Timestamp,
    tokens: &Tokens,
    reduced: bool,
) {
    let params = tokens.spring(tokens.motion.touch.flip_spring);
    switches.watch(&target, f64::from(u8::from(on)), now, params, reduced);
}

/// The hand is on `hover` and `pressed` is held at `now`: each slider's bar, and
/// each trim handle on the timeline, (0 at rest, 1 under the hand, 2
/// held) grows or settles toward its level; those back at rest are forgotten. With reduced motion it is there at once (the size still
/// says it).
pub fn grip(
    sliders: &mut Springs<Target>,
    hover: Target,
    pressed: Option<Target>,
    now: Timestamp,
    tokens: &Tokens,
    reduced: bool,
) {
    let levels: Vec<(Target, f64)> = [Some((hover, 1.0)), pressed.map(|p| (p, 2.0))]
        .into_iter()
        .flatten()
        .filter(|(t, _)| t.is_slider() || matches!(t, Target::Trim(_)))
        .collect();
    let params = tokens.spring(tokens.motion.touch.spring);
    sliders.hold(&levels, now, params, reduced);
}

/// A row of the export panel that comes and goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    /// The chosen place's size caps.
    Caps,
    /// Copy, Reveal and Share, under a finished render.
    Made,
    /// The export page's settings of how the picture is encoded, as many as matter.
    Outs,
}

impl Key for Row {
    fn is(&self, other: &Self) -> bool {
        self == other
    }
}

/// The export panel's rows that come and go, each 0 gone to 1 shown.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Grows {
    rows: Springs<Row>,
    /// The preset whose caps showed last, so a caps row that goes can still be
    /// drawn while it fades.
    pub caps_of: Option<usize>,
}

impl Grows {
    /// `row` is `shown` at `now`: a row seen for the first time rests there; one
    /// that came or went grows or shrinks from where it is. `at_once` (reduced
    /// motion, or the panel closed) puts it there without travel, even mid-way.
    pub fn watch(&mut self, row: Row, shown: bool, now: Timestamp, tokens: &Tokens, at_once: bool) {
        self.go(row, f64::from(u8::from(shown)), now, tokens, at_once);
    }

    /// The export page shows `count` of the settings [`Row::Outs`] stands for.
    pub fn watch_outs(&mut self, count: usize, now: Timestamp, tokens: &Tokens, at_once: bool) {
        self.go(Row::Outs, count as f64, now, tokens, at_once);
    }

    /// How many of those settings show at `now`, in part while one comes or goes;
    /// `count` before they are first seen.
    pub fn outs(&self, count: usize, now: Timestamp) -> f64 {
        self.at(Row::Outs, now).unwrap_or(count as f64)
    }

    fn go(&mut self, row: Row, want: f64, now: Timestamp, tokens: &Tokens, at_once: bool) {
        let params = tokens.spring(tokens.motion.export.panel_spring);
        self.rows.watch(&row, want, now, params, at_once);
        if at_once {
            for (_, s) in self.rows.all.iter_mut().filter(|(r, _)| *r == row) {
                if !s.is_settled(now) {
                    s.snap(now, want);
                }
            }
        }
    }

    /// How much of `row` shows at `now`, 0 to 1 (a spring, so a little past either
    /// end on its way): `None` for a row not yet seen.
    pub fn at(&self, row: Row, now: Timestamp) -> Option<f64> {
        self.rows.at(&row, now)
    }

    /// Whether a row is still growing or shrinking at `now`.
    pub fn moving(&self, now: Timestamp) -> bool {
        self.rows.moving(now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Timestamp {
        Timestamp::from_nanos(n * 1_000_000)
    }

    #[test]
    fn the_card_under_the_hand_lifts_and_the_one_it_left_settles_back() {
        let tokens = Tokens::builtin();
        let mut l = Springs::<String>::default();
        let value = |l: &Springs<String>, id: &str, t| l.at(&id.to_owned(), t).unwrap_or(0.0);
        lift(&mut l, Some("a"), ms(0), &tokens, false);
        assert!(l.moving(ms(10)));
        let early = value(&l, "a", ms(30));
        assert!(early > 0.0 && early < 1.0, "{early}");
        // Within the constant tier it has lifted.
        let tier = tokens.beats(tokens.tiers.constant.max_beats).as_millis() as u64;
        assert!((value(&l, "a", ms(tier * 2)) - 1.0).abs() < 0.05);
        // The hand moves on mid-way: "a" turns back from where it is, "b" lifts.
        lift(&mut l, Some("b"), ms(500), &tokens, false);
        lift(&mut l, Some("a"), ms(530), &tokens, false);
        let back = value(&l, "a", ms(530));
        assert!(back > 0.5 && back < 1.0, "no jump: {back}");
        lift(&mut l, None, ms(2000), &tokens, false);
        assert!(!l.moving(ms(4000)));
        assert_eq!(value(&l, "a", ms(4000)), 0.0);
        assert_eq!(value(&l, "b", ms(4000)), 0.0);
        // Settled cards are forgotten.
        lift(&mut l, None, ms(4000), &tokens, false);
        assert!(l.all.is_empty());
        // With reduced motion nothing lifts.
        lift(&mut l, Some("a"), ms(5000), &tokens, true);
        assert_eq!(value(&l, "a", ms(5100)), 0.0);
    }

    #[test]
    fn a_switch_rests_where_it_is_first_seen_and_glides_when_it_turns() {
        let tokens = Tokens::builtin();
        let mut f = Springs::<Target>::default();
        flip(&mut f, Target::Cursor, true, ms(0), &tokens, false);
        assert_eq!(f.at(&Target::Cursor, ms(0)), Some(1.0));
        assert!(!f.moving(ms(0)));
        flip(&mut f, Target::Cursor, false, ms(100), &tokens, false);
        let mid = f.at(&Target::Cursor, ms(140)).expect("seen");
        assert!(mid > 0.0 && mid < 1.0, "{mid}");
        assert!(f.moving(ms(140)));
        let tier = tokens.beats(tokens.tiers.common.max_beats).as_millis() as u64;
        assert!(
            f.at(&Target::Cursor, ms(100 + tier * 2))
                .expect("seen")
                .abs()
                < 0.01
        );
        // Reduced motion: at once.
        flip(&mut f, Target::Cursor, true, ms(5000), &tokens, true);
        assert_eq!(f.at(&Target::Cursor, ms(5000)), Some(1.0));
        assert_eq!(f.at(&Target::Desktop, ms(5000)), None);
    }

    #[test]
    fn a_row_rests_where_first_seen_and_grows_and_shrinks_on_the_panel_spring() {
        let tokens = Tokens::builtin();
        let mut g = Grows::default();
        assert_eq!(g.at(Row::Caps, ms(0)), None);
        g.watch(Row::Caps, false, ms(0), &tokens, false);
        assert_eq!(g.at(Row::Caps, ms(0)), Some(0.0));
        g.watch(Row::Caps, true, ms(100), &tokens, false);
        let mid = g.at(Row::Caps, ms(160)).expect("seen");
        assert!(mid > 0.0 && mid < 1.0, "{mid}");
        assert!(g.moving(ms(160)));
        let tier = tokens.beats(tokens.tiers.common.max_beats).as_millis() as u64;
        let end = g.at(Row::Caps, ms(100 + tier * 2)).expect("seen");
        assert!((end - 1.0).abs() < 0.01, "{end}");
        // Back, interrupted on its way: from where it is.
        g.watch(Row::Caps, false, ms(1000), &tokens, false);
        let going = g.at(Row::Caps, ms(1040)).expect("seen");
        g.watch(Row::Caps, true, ms(1040), &tokens, false);
        assert_eq!(g.at(Row::Caps, ms(1040)), Some(going));
        // At once: no travel, even mid-way.
        g.watch(Row::Caps, false, ms(1060), &tokens, true);
        assert_eq!(g.at(Row::Caps, ms(1060)), Some(0.0));
        assert!(!g.moving(ms(1060)));
        // Rows are their own.
        g.watch(Row::Made, true, ms(1060), &tokens, false);
        assert_eq!(g.at(Row::Made, ms(1060)), Some(1.0));
    }

    #[test]
    fn a_bar_grows_to_the_hand_and_again_when_held_then_settles() {
        let tokens = Tokens::builtin();
        let mut g = Springs::<Target>::default();
        let at = |g: &Springs<Target>, t: Target, n| g.at(&t, n).unwrap_or(0.0);
        let gain = Target::Volume(1, 0.4);
        let tier = tokens.beats(tokens.tiers.constant.max_beats).as_millis() as u64;
        grip(&mut g, gain, None, ms(0), &tokens, false);
        let mid = at(&g, Target::Volume(1, 0.0), ms(tier / 3));
        assert!(mid > 0.0 && mid < 1.0, "{mid}");
        assert!((at(&g, gain, ms(tier * 3)) - 1.0).abs() < 0.02);
        // Held, wherever the value has gone.
        let moved = Target::Volume(1, 0.9);
        grip(&mut g, moved, Some(moved), ms(1000), &tokens, false);
        assert!((at(&g, gain, ms(1000 + tier * 3)) - 2.0).abs() < 0.02);
        // Let go and left: back to rest, then forgotten.
        grip(&mut g, Target::None, None, ms(2000), &tokens, false);
        assert!(g.moving(ms(2000 + tier / 3)));
        grip(&mut g, Target::None, None, ms(4000), &tokens, false);
        assert_eq!(at(&g, gain, ms(4000)), 0.0);
        assert!(!g.moving(ms(4000)));
        assert_eq!(g, Springs::default());
        // Reduced: at once.
        grip(&mut g, gain, Some(gain), ms(5000), &tokens, true);
        assert_eq!(at(&g, gain, ms(5000)), 2.0);
        // Not a slider: nothing.
        let mut h = Springs::<Target>::default();
        grip(
            &mut h,
            Target::Close,
            Some(Target::Close),
            ms(0),
            &tokens,
            false,
        );
        assert_eq!(h, Springs::default());
    }
}
