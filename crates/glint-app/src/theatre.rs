//! A clip full screen: its picture alone on black, and the controls over its foot
//! while they are wanted. They come as the pointer moves or a key is pressed, and go,
//! the pointer with them, once neither has for `motion.theatre.idle_beats`; under the
//! hand, or with a menu open, they stay.
//!
//! Pure: what the hand does and the time come in; how far they show goes out.

use glint_core::clock::Timestamp;
use glint_core::tokens::Tokens;

use crate::reveal::Reveal;

/// The controls over a clip full screen.
#[derive(Clone, Copy, Debug, Default)]
pub struct Controls {
    on: bool,
    /// When they were last wanted; none before the first step.
    wanted: Option<Timestamp>,
    motion: Reveal,
}

impl Controls {
    /// There as full screen begins, so what can be done is seen.
    pub fn entering() -> Self {
        Self {
            on: true,
            ..Self::default()
        }
    }

    /// The pointer moved or a key was pressed at `now`: they come, or stay.
    pub fn wake(&mut self, now: Timestamp, tokens: &Tokens) {
        self.wanted = Some(now);
        self.go(true, now, tokens);
    }

    /// The pointer left the window: they go.
    pub fn leave(&mut self, now: Timestamp, tokens: &Tokens) {
        self.go(false, now, tokens);
    }

    /// Once a frame; `held` while the hand is on them.
    pub fn step(&mut self, held: bool, now: Timestamp, tokens: &Tokens) {
        self.motion.tick(now);
        if held {
            self.wanted = Some(now);
        }
        let since = now.saturating_since(*self.wanted.get_or_insert(now));
        if since >= tokens.beats(tokens.motion.theatre.idle_beats) {
            self.go(false, now, tokens);
        }
    }

    /// Light comes and goes; nothing travels, so reduced motion keeps it.
    fn go(&mut self, on: bool, now: Timestamp, tokens: &Tokens) {
        if self.on != on {
            self.on = on;
            let spring = tokens.motion.theatre.spring;
            self.motion.go(on, now, spring, tokens, false);
        }
    }

    /// Whether they are there, or coming.
    pub fn on(&self) -> bool {
        self.on
    }

    /// How far they show at `now`, 0 to 1.
    pub fn shown(&self, now: Timestamp) -> f64 {
        self.motion.value(self.on, now).clamp(0.0, 1.0)
    }

    /// Whether they are on their way in or out.
    pub fn moving(&self, now: Timestamp) -> bool {
        self.motion.moving(now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn they_come_with_the_hand_and_go_once_it_rests() {
        let tokens = Tokens::builtin();
        let at = |ms: u64| Timestamp::from_nanos(ms * 1_000_000);
        let idle = tokens.beats(tokens.motion.theatre.idle_beats);
        let mut c = Controls::entering();
        c.step(false, at(1_000), &tokens);
        assert_eq!(c.shown(at(1_000)), 1.0, "there from the start");
        c.step(false, at(1_000) + idle, &tokens);
        assert!(!c.on() && c.moving(at(1_010) + idle));
        let gone = at(3_000) + idle;
        c.step(false, gone, &tokens);
        assert_eq!(c.shown(gone), 0.0);
        // A move brings them, gradually, and turns them back mid-way.
        c.wake(gone, &tokens);
        let part = gone + Duration::from_millis(60);
        let before = c.shown(part);
        assert!(before > 0.0 && before < 1.0, "{before}");
        c.leave(part, &tokens);
        assert!((c.shown(part) - before).abs() < 1e-6, "no jump");
        // Under the hand they stay as long as it likes.
        c.wake(part, &tokens);
        for n in 1..10 {
            c.step(true, part + idle * n, &tokens);
        }
        assert!(c.on());
    }
}
