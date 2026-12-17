//! A panel's way in and out, and the Island's and the search's size: how
//! shown it is, 0 hidden to 1 shown, on a spring while it moves. Where it is going
//! is the setting's; this only holds the motion. Decisions only: the time comes
//! in as `now`.

use glint_core::clock::Timestamp;
use glint_core::tokens::{SpringName, Tokens};
use glint_ui::motion::{Rest, Spring};

/// How shown a panel is while it comes and goes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Reveal {
    /// From 0 hidden to 1 shown, on its spring; `None` at rest.
    motion: Option<Spring>,
}

impl Reveal {
    /// How shown it is at `now`, on its way to `shown`: a little past either end
    /// while its spring settles.
    pub fn value(&self, shown: bool, now: Timestamp) -> f64 {
        self.motion
            .map_or(f64::from(u8::from(shown)), |spring| spring.value(now))
    }

    /// It sets off toward `shown` at `now` on `spring`, from wherever it is, with
    /// its speed kept; with reduced motion it is there at once.
    pub fn go(
        &mut self,
        shown: bool,
        now: Timestamp,
        spring: SpringName,
        tokens: &Tokens,
        reduced: bool,
    ) {
        if reduced {
            self.motion = None;
            return;
        }
        let to = f64::from(u8::from(shown));
        let mut motion = self
            .motion
            .unwrap_or_else(|| Spring::new(tokens.spring(spring), Rest::UNIT, 1.0 - to));
        motion.retarget(now, to);
        self.motion = Some(motion);
    }

    /// Once a frame: a settled spring is let go.
    pub fn tick(&mut self, now: Timestamp) {
        if self.motion.is_some_and(|spring| spring.is_settled(now)) {
            self.motion = None;
        }
    }

    /// Whether it is still moving at `now`.
    pub fn moving(&self, now: Timestamp) -> bool {
        self.motion.is_some_and(|spring| !spring.is_settled(now))
    }
}

#[cfg(test)]
mod tests {
    use super::Reveal;
    use glint_core::clock::Timestamp;
    use glint_core::tokens::{SpringName, Tokens};

    fn ms(n: u64) -> Timestamp {
        Timestamp::from_nanos(n * 1_000_000)
    }

    #[test]
    fn it_springs_toward_where_it_goes_and_rests_there() {
        let tokens = Tokens::builtin();
        let mut reveal = Reveal::default();
        assert_eq!(reveal.value(false, ms(0)), 0.0);
        reveal.go(true, ms(0), SpringName::Smooth, &tokens, false);
        assert_eq!(reveal.value(true, ms(0)), 0.0, "it starts where it was");
        let mid = reveal.value(true, ms(60));
        assert!(mid > 0.0 && mid < 1.0, "{mid}");
        assert!(reveal.moving(ms(60)));
        reveal.tick(ms(2_000));
        assert!(!reveal.moving(ms(2_000)));
        assert_eq!(reveal.value(true, ms(2_000)), 1.0);
    }

    #[test]
    fn a_change_of_mind_turns_it_back_without_a_jump_and_reduced_motion_is_at_once() {
        let tokens = Tokens::builtin();
        let mut reveal = Reveal::default();
        reveal.go(true, ms(0), SpringName::Smooth, &tokens, false);
        let mid = reveal.value(true, ms(80));
        reveal.go(false, ms(80), SpringName::Smooth, &tokens, false);
        assert!((reveal.value(false, ms(80)) - mid).abs() < 1e-9);
        assert!(
            reveal.value(false, ms(100)) > 0.0,
            "its speed carries on a moment"
        );
        reveal.tick(ms(3_000));
        assert_eq!(reveal.value(false, ms(3_000)), 0.0);
        reveal.go(true, ms(3_000), SpringName::Smooth, &tokens, true);
        assert!(!reveal.moving(ms(3_000)));
        assert_eq!(reveal.value(true, ms(3_000)), 1.0);
    }
}
