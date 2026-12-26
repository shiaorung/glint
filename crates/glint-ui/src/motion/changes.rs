//! When a picture changes on its own, so what draws it can rest while it stands still.

use std::time::Duration;

use glint_core::clock::Timestamp;

use super::{Spring, Tween};

/// Everything that moves in a picture, by when it does: outside all of it the picture
/// stands still.
#[derive(Clone, Debug, Default)]
pub struct Changes {
    stretches: Vec<(Timestamp, Timestamp)>,
    springs: Vec<Spring>,
}

impl Changes {
    /// Something moves from `from` for `length`, and turns at once where that is zero.
    pub fn over(&mut self, from: Timestamp, length: Duration) {
        self.stretches.push((from, from + length));
    }

    /// Something follows `tween`.
    pub fn tween(&mut self, tween: &Tween) {
        if let Some((from, length)) = tween.run() {
            self.over(from, length);
        }
    }

    /// Something follows `spring`.
    pub fn spring(&mut self, spring: &Spring) {
        self.springs.push(*spring);
    }

    /// Whether the picture at `now` is another than the one at `seen`.
    pub fn between(&self, seen: Timestamp, now: Timestamp) -> bool {
        self.stretches
            .iter()
            .any(|&(from, to)| seen < to && (now > from || now >= to))
            || self
                .springs
                .iter()
                .any(|s| !s.is_settled(seen) || !s.is_settled(now))
    }

    /// When the picture at `seen` is next another one: `seen` itself while something
    /// moves, else when the next thing begins to, if anything will.
    pub fn next(&self, seen: Timestamp) -> Option<Timestamp> {
        if self.springs.iter().any(|s| !s.is_settled(seen)) {
            return Some(seen);
        }
        self.stretches
            .iter()
            .filter(|(_, to)| seen < *to)
            .map(|(from, _)| seen.max(*from))
            .min()
    }
}

#[cfg(test)]
mod tests {
    use super::Changes;
    use crate::motion::{Rest, Spring, Tween};
    use glint_core::clock::Timestamp;
    use glint_core::tokens::{EasingName, SpringName, Tokens};
    use std::time::Duration;

    fn at(ms: u64) -> Timestamp {
        Timestamp::from_nanos(ms * 1_000_000)
    }

    #[test]
    fn a_picture_changes_through_each_stretch_and_stands_between_them() {
        let mut c = Changes::default();
        assert_eq!(c.next(at(0)), None);
        c.over(at(100), Duration::from_millis(50));
        c.over(at(300), Duration::from_millis(50));
        assert_eq!(c.next(at(0)), Some(at(100)));
        assert_eq!(c.next(at(120)), Some(at(120)));
        assert_eq!(c.next(at(150)), Some(at(300)));
        assert_eq!(c.next(at(350)), None);
        assert!(!c.between(at(0), at(100)), "it has only begun");
        assert!(c.between(at(0), at(101)));
        assert!(
            c.between(at(140), at(200)),
            "its end was not in the last one"
        );
        assert!(!c.between(at(150), at(300)));
        assert!(c.between(at(150), at(900)), "slept through, still seen");
        // At once: the picture at that moment is the new one.
        let mut c = Changes::default();
        c.over(at(100), Duration::ZERO);
        assert_eq!(c.next(at(0)), Some(at(100)));
        assert_eq!(c.next(at(100)), None);
        assert!(!c.between(at(0), at(99)) && c.between(at(0), at(100)));
        assert!(!c.between(at(100), at(200)));
    }

    #[test]
    fn a_tween_that_goes_nowhere_and_a_settled_spring_change_nothing() {
        let tokens = Tokens::builtin();
        let curve = tokens.ease(EasingName::Standard);
        let mut tween = Tween::rest(1.0, curve);
        tween.go(at(100), 1.0, Duration::from_millis(50), curve);
        let mut spring = Spring::new(tokens.spring(SpringName::Smooth), Rest::UNIT, 0.0);
        let mut c = Changes::default();
        c.tween(&tween);
        c.spring(&spring);
        assert_eq!(c.next(at(0)), None);
        tween.go(at(200), 0.0, Duration::from_millis(50), curve);
        c.tween(&tween);
        assert_eq!(c.next(at(0)), Some(at(200)));
        spring.retarget(at(300), 1.0);
        c.spring(&spring);
        assert_eq!(c.next(at(310)), Some(at(310)));
        assert!(c.between(at(310), at(5000)) && !c.between(at(5000), at(6000)));
        assert_eq!(c.next(at(5000)), None);
    }
}
