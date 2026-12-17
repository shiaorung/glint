//! The keyboard's ring glides: when Tab or an arrow moves the focus, the
//! accent ring travels from the control it was round to the one it comes to, on
//! the touch spring (constant tier), from wherever it is, rather than vanishing
//! from one and appearing at the other. Where the ring first appears, or with
//! reduced motion, it is there at once.
//!
//! Pure: the focus, where each control is drawn and the time come in; the rings drawn go
//! out moved.

use glint_core::clock::Timestamp;
use glint_core::tokens::Tokens;
use glint_ui::motion::{Rest, Spring};
use glint_ui::scene::{Fade, Item, Rect};

use crate::view::Target;

/// The ring's way from one control to the next.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ring {
    /// The control the ring is round.
    target: Option<Target>,
    /// Where it set off from, and its spring from 0 there to 1 arrived.
    travel: Option<(Rect, Spring)>,
}

/// The ring round a control at `r`: `space.xs` out, as every focus ring is drawn.
fn round(r: Rect, tokens: &Tokens) -> Rect {
    let s = tokens.space.xs;
    Rect::new(r.x - s, r.y - s, r.w + 2.0 * s, r.h + 2.0 * s)
}

impl Ring {
    /// The focus is `focus` at `now`, each control drawn as `drawn` says (`None`
    /// for one not laid out): a move sets the ring off from where it is drawn now
    /// toward the new control.
    pub fn watch(
        &mut self,
        focus: Option<Target>,
        drawn: impl Fn(Target) -> Option<Rect>,
        now: Timestamp,
        tokens: &Tokens,
        reduced: bool,
    ) {
        let same = match (focus, self.target) {
            (Some(a), Some(b)) => a.same(b),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        let ring_of = |t: Target| drawn(t).map(|r| round(r, tokens));
        let was = self.target.and_then(ring_of);
        let at = match (&self.travel, was) {
            (Some((from, glide)), Some(w)) => Some(from.lerp(&w, glide.value(now))),
            (_, w) => w,
        };
        self.target = focus;
        self.travel = match (at, focus.and_then(ring_of)) {
            (Some(d), Some(_)) if !reduced => {
                let params = tokens.spring(tokens.motion.touch.spring);
                let mut glide = Spring::new(params, Rest::UNIT, 0.0);
                glide.retarget(now, 1.0);
                Some((d, glide))
            }
            _ => None,
        };
    }

    /// Moves the rings drawn (`focus`) to where the glide has them at `now`, and
    /// over everything while they travel, so the controls they cross on the way
    /// (cards drawn after the one they go to) do not cover them. The runs of items
    /// that fade (`fades`) keep their own items as the rings leave from among them.
    pub fn apply(&self, items: &mut Vec<Item>, fades: &mut [Fade], now: Timestamp) {
        let Some((from, glide)) = &self.travel else {
            return;
        };
        if glide.is_settled(now) {
            return;
        }
        let k = glide.value(now);
        let ring = |i: &Item| matches!(i, Item::Fill { id: "focus", .. });
        let gone: Vec<usize> = (0..items.len()).filter(|&n| ring(&items[n])).collect();
        let before = |at: usize| gone.iter().take_while(|&&n| n < at).count();
        for fade in fades.iter_mut() {
            fade.from -= before(fade.from);
            fade.to -= before(fade.to);
        }
        let (mut rings, rest): (Vec<Item>, Vec<Item>) =
            std::mem::take(items).into_iter().partition(ring);
        for ring in &mut rings {
            if let Item::Fill { rect, .. } = ring {
                *rect = from.lerp(rect, k);
            }
        }
        *items = rest;
        items.extend(rings);
    }

    /// Whether the ring is still on its way at `now`.
    pub fn moving(&self, now: Timestamp) -> bool {
        self.travel
            .as_ref()
            .is_some_and(|(_, g)| !g.is_settled(now))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glint_ui::scene::Ink;

    fn ms(n: u64) -> Timestamp {
        Timestamp::from_nanos(n * 1_000_000)
    }

    fn ring(r: Rect) -> Item {
        Item::Fill {
            id: "focus",
            rect: r,
            radius: 4.0,
            ink: Ink::Accent,
            opacity: 1.0,
            stroke: 2.0,
            turn: None,
        }
    }

    fn rect(items: &[Item]) -> Rect {
        items[0].bounds()
    }

    #[test]
    fn the_ring_glides_from_the_control_it_left_and_appears_at_once_the_first_time() {
        let tokens = Tokens::builtin();
        let a = Rect::new(0.0, 0.0, 40.0, 20.0);
        let b = Rect::new(200.0, 0.0, 40.0, 20.0);
        let controls = [(a, Target::Close), (b, Target::Minimize)];
        let drawn = |t: Target| controls.iter().find(|(_, c)| c.same(t)).map(|(r, _)| *r);
        let mut r = Ring::default();
        // First shown: at once.
        r.watch(Some(Target::Close), drawn, ms(0), &tokens, false);
        assert!(!r.moving(ms(0)));
        let mut items = vec![ring(round(a, &tokens))];
        r.apply(&mut items, &mut [], ms(0));
        assert_eq!(rect(&items), round(a, &tokens));
        // To the next: it sets off from the first.
        r.watch(Some(Target::Minimize), drawn, ms(100), &tokens, false);
        let mut items = vec![ring(round(b, &tokens))];
        r.apply(&mut items, &mut [], ms(100));
        assert_eq!(rect(&items), round(a, &tokens));
        let mut items = vec![ring(round(b, &tokens))];
        r.apply(&mut items, &mut [], ms(130));
        let x = rect(&items).x;
        assert!(x > round(a, &tokens).x && x < round(b, &tokens).x, "{x}");
        assert!(r.moving(ms(130)));
        let tier = tokens.beats(tokens.tiers.constant.max_beats).as_millis() as u64;
        let mut items = vec![ring(round(b, &tokens))];
        r.apply(&mut items, &mut [], ms(100 + tier * 4));
        assert_eq!(rect(&items), round(b, &tokens));
        // Back again mid-way: from where it is.
        r.watch(Some(Target::Close), drawn, ms(1000), &tokens, false);
        r.watch(Some(Target::Minimize), drawn, ms(1030), &tokens, false);
        let mut items = vec![ring(round(b, &tokens))];
        r.apply(&mut items, &mut [], ms(1030));
        let x = rect(&items).x;
        assert!(x > round(a, &tokens).x && x < round(b, &tokens).x, "{x}");
        // Gone, then back: at once. Reduced: at once.
        r.watch(None, drawn, ms(2000), &tokens, false);
        r.watch(Some(Target::Close), drawn, ms(2010), &tokens, false);
        assert!(!r.moving(ms(2010)));
        r.watch(Some(Target::Minimize), drawn, ms(3000), &tokens, true);
        assert!(!r.moving(ms(3000)));
    }

    /// a ring travelling is drawn over everything, and the runs that
    /// fade keep their own items as it leaves from among them.
    #[test]
    fn a_travelling_ring_leaves_every_fading_run_its_own_items() {
        use glint_ui::scene::Edge;
        let tokens = Tokens::builtin();
        let a = Rect::new(0.0, 0.0, 40.0, 20.0);
        let b = Rect::new(200.0, 0.0, 40.0, 20.0);
        let controls = [(a, Target::Close), (b, Target::Minimize)];
        let drawn = |t: Target| controls.iter().find(|(_, c)| c.same(t)).map(|(r, _)| *r);
        let mut r = Ring::default();
        r.watch(Some(Target::Close), drawn, ms(0), &tokens, false);
        r.watch(Some(Target::Minimize), drawn, ms(100), &tokens, false);
        let card = |x: f64| Item::Fill {
            id: "card",
            rect: Rect::new(x, 0.0, 10.0, 10.0),
            radius: 0.0,
            ink: Ink::Fill,
            opacity: 1.0,
            stroke: 0.0,
            turn: None,
        };
        // A card, the ring, then a run of two cards that fades.
        let mut items = vec![card(0.0), ring(round(b, &tokens)), card(1.0), card(2.0)];
        let edge = Edge::default();
        let mut fades = [Fade {
            from: 2,
            to: 4,
            edge,
        }];
        r.apply(&mut items, &mut fades, ms(130));
        assert_eq!(items.last().map(Item::id), Some("focus"), "over everything");
        let run: Vec<f64> = items[fades[0].from..fades[0].to]
            .iter()
            .map(|i| i.bounds().x)
            .collect();
        assert_eq!(run, [1.0, 2.0], "the run's own cards");
    }
}
