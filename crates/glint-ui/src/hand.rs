//! The pointer as a light: the edges of the glass near the pointer catch
//! its light, so what is near the hand shows itself without a hover box. The light
//! follows the pointer exactly (it is where the pointer is, never behind it); only
//! its strength moves, coming as the pointer enters the window and going as it
//! leaves, over `glass.pointer.fade_beats` (constant tier). Pure: the time comes in
//! as `now`.

use glint_core::clock::Timestamp;
use glint_core::tokens::{EasingName, Tokens};

use crate::scene::Pointer;

/// The light's strength as the pointer comes and goes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Hand {
    /// The strength it set off from.
    from: f64,
    /// Where it goes: 1 in the window, 0 out of it.
    to: f64,
    /// When it set off; `None` at rest.
    at: Option<Timestamp>,
}

impl Hand {
    /// The pointer is in the window at `now`: the light comes, from wherever it is.
    pub fn enter(&mut self, now: Timestamp, tokens: &Tokens) {
        self.go(1.0, now, tokens);
    }

    /// The pointer left the window at `now`: the light goes, from wherever it is.
    pub fn leave(&mut self, now: Timestamp, tokens: &Tokens) {
        self.go(0.0, now, tokens);
    }

    /// Whether the pointer is in the window, as last told.
    pub fn inside(&self) -> bool {
        self.to > 0.0
    }

    fn go(&mut self, to: f64, now: Timestamp, tokens: &Tokens) {
        if self.to == to {
            return;
        }
        self.from = self.strength(now, tokens);
        self.to = to;
        // Already there (it came and went in the same instant): at rest.
        self.at = (self.from != to).then_some(now);
    }

    /// How far through its fade it is at `now`, 0 to 1; `None` at rest.
    fn raw(&self, now: Timestamp, tokens: &Tokens) -> Option<f64> {
        let at = self.at?;
        let length = tokens.beats(tokens.glass.pointer.fade_beats).as_secs_f64();
        if length <= 0.0 {
            return None;
        }
        let k = now.saturating_since(at).as_secs_f64() / length;
        (k < 1.0).then_some(k)
    }

    /// Its strength at `now`, 0 to 1: eased in as it comes, out as it goes.
    pub fn strength(&self, now: Timestamp, tokens: &Tokens) -> f64 {
        match self.raw(now, tokens) {
            Some(k) => {
                let ease = if self.to > self.from {
                    EasingName::Standard
                } else {
                    EasingName::Exit
                };
                self.from + (self.to - self.from) * tokens.ease(ease).ease(k)
            }
            None => self.to,
        }
    }

    /// Whether its strength moves at `now`.
    pub fn moving(&self, now: Timestamp, tokens: &Tokens) -> bool {
        self.raw(now, tokens).is_some()
    }

    /// The light at `(x, y)` (stage px) at `now`; `None` while it is out.
    pub fn light(&self, (x, y): (f64, f64), now: Timestamp, tokens: &Tokens) -> Option<Pointer> {
        let strength = self.strength(now, tokens);
        (strength > 0.0).then_some(Pointer { x, y, strength })
    }
}

#[cfg(test)]
mod tests {
    use super::Hand;
    use glint_core::clock::Timestamp;
    use glint_core::tokens::Tokens;

    fn ms(n: u64) -> Timestamp {
        Timestamp::from_nanos(n * 1_000_000)
    }

    #[test]
    fn it_comes_with_the_pointer_and_goes_with_it_from_wherever_it_is() {
        let tokens = Tokens::builtin();
        let fade = tokens.beats(tokens.glass.pointer.fade_beats);
        let mut hand = Hand::default();
        assert_eq!(
            hand.light((10.0, 20.0), ms(0), &tokens),
            None,
            "out at first"
        );
        hand.enter(ms(100), &tokens);
        assert_eq!(hand.strength(ms(100), &tokens), 0.0);
        assert!(hand.moving(ms(101), &tokens));
        let end = ms(100) + fade;
        assert_eq!(hand.strength(end, &tokens), 1.0);
        assert!(!hand.moving(end, &tokens));
        let lit = hand.light((10.0, 20.0), end, &tokens).expect("lit");
        assert_eq!((lit.x, lit.y, lit.strength), (10.0, 20.0, 1.0));
        // Moving within the window changes nothing: it is already there.
        hand.enter(end, &tokens);
        assert!(!hand.moving(end, &tokens));
        // Leaving halfway in sets off from where it was: no jump.
        let mut half = Hand::default();
        half.enter(ms(0), &tokens);
        let mid = ms(0) + fade / 2;
        let was = half.strength(mid, &tokens);
        assert!(was > 0.0 && was < 1.0);
        half.leave(mid, &tokens);
        assert!((half.strength(mid, &tokens) - was).abs() < 1e-9);
        assert_eq!(half.strength(mid + fade, &tokens), 0.0);
        assert_eq!(half.light((0.0, 0.0), mid + fade, &tokens), None);
        // In and out in one instant: nothing moves.
        let mut blink = Hand::default();
        blink.enter(ms(5), &tokens);
        blink.leave(ms(5), &tokens);
        assert!(!blink.moving(ms(5), &tokens));
    }
}
