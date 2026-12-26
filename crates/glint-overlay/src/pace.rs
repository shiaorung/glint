//! How often the overlay's thread looks at its board, pure. While the interact keys
//! are held the window takes the pointer, and a mouse may report it thousands of times
//! a second: those reports are heard, and looked at together once a frame.

use std::time::Duration;

use glint_core::clock::Timestamp;

/// Time from one look, and so one picture, to the next: at most 60 a second (the
/// overlay is paced to the game's display or lower).
pub(crate) const FRAME: Duration = Duration::from_micros(16_667);

/// Time from a picture that Windows did not take to the next try.
const AGAIN: Duration = Duration::from_secs(1);

/// When the thread last looked, and whether it owes another look.
#[derive(Debug, Default)]
pub(crate) struct Pace {
    /// When the last look ended.
    last: Option<Timestamp>,
    /// Something was heard since, too soon to be looked at.
    heard: bool,
    /// A picture was not taken: when to try it again.
    again: Option<Timestamp>,
}

impl Pace {
    /// Whether the turn at `now` looks at the board: not within a frame of the last
    /// look. What it heard is then looked at with the next.
    pub(crate) fn looks(&mut self, now: Timestamp) -> bool {
        self.heard = now < self.soonest();
        if !self.heard {
            self.last = Some(now);
            self.again = None;
        }
        !self.heard
    }

    /// The picture of the look at `now` was not taken: it is tried again after a while,
    /// though the board stand still.
    pub(crate) fn failed(&mut self, now: Timestamp) {
        self.again = Some(now + AGAIN);
    }

    /// The look drew a picture, done at `now`: the frame starts there.
    pub(crate) fn drew(&mut self, now: Timestamp) {
        self.last = Some(now);
    }

    /// When the thread wakes if it hears nothing more: for the next frame if it owes a
    /// look or the keys are `watched`, else for the board's `change` or a picture to be
    /// tried again, no sooner than that. `None`: not until it hears something.
    pub(crate) fn wakes(&self, watched: bool, change: Option<Timestamp>) -> Option<Timestamp> {
        let soonest = self.soonest();
        if self.heard || watched {
            return Some(soonest);
        }
        let next = [change, self.again].into_iter().flatten().min();
        next.map(|at| at.max(soonest))
    }

    fn soonest(&self) -> Timestamp {
        self.last.map_or(Timestamp::ZERO, |last| last + FRAME)
    }
}

#[cfg(test)]
mod tests {
    use super::{FRAME, Pace};
    use glint_core::clock::Timestamp;
    use std::time::Duration;

    const SECOND: u64 = 1_000_000_000;

    fn at(ns: u64) -> Timestamp {
        Timestamp::from_nanos(5 * SECOND + ns)
    }

    /// The looks of a thread that hears the mouse at each of `reports`, each drawing for
    /// `draws`, and wakes when its pace says so until `end`.
    fn run(
        reports: &[Timestamp],
        draws: Duration,
        watched: bool,
        end: Timestamp,
    ) -> Vec<Timestamp> {
        let mut pace = Pace::default();
        let mut reports = reports.iter().copied().peekable();
        let (mut looks, mut now) = (Vec::new(), at(0));
        loop {
            let woken = pace.wakes(watched, None).filter(|_| !looks.is_empty());
            let next = match (reports.peek().copied(), woken) {
                (Some(report), Some(woken)) => report.min(woken),
                (Some(only), None) | (None, Some(only)) => only,
                (None, None) => return looks,
            };
            now = now.max(next);
            if now > end {
                return looks;
            }
            while reports.next_if(|report| *report <= now).is_some() {}
            if pace.looks(now) {
                looks.push(now);
                now = now + draws;
                pace.drew(now);
            }
        }
    }

    fn mouse(hz: u64) -> Vec<Timestamp> {
        (0..hz).map(|i| at(i * SECOND / hz)).collect()
    }

    #[test]
    fn a_fast_mouse_draws_no_more_than_a_frame_does() {
        for hz in [125, 1000, 8000] {
            for draws in [Duration::ZERO, Duration::from_millis(3)] {
                let looks = run(&mouse(hz), draws, true, at(SECOND));
                assert!(looks.len() <= 61, "{} looks at {hz} Hz", looks.len());
                assert!(looks.len() >= 50, "and no fewer: {}", looks.len());
                assert!(looks.windows(2).all(|w| w[1] - w[0] >= FRAME));
            }
        }
    }

    #[test]
    fn what_was_heard_last_is_always_looked_at_and_then_the_thread_rests() {
        for hz in [90, 1000, 8000] {
            let reports = mouse(hz);
            let last = *reports.last().expect("a report");
            let looks = run(&reports, Duration::from_millis(1), false, at(9 * SECOND));
            let end = *looks.last().expect("a look");
            assert!(
                end >= last && end <= last + FRAME * 2,
                "{end:?} after {last:?}"
            );
        }
    }

    /// Windows may refuse a picture, and the board stand still for hours after it.
    #[test]
    fn a_picture_that_was_not_taken_is_tried_again() {
        let mut pace = Pace::default();
        assert!(pace.looks(at(0)));
        pace.failed(at(0));
        assert_eq!(pace.wakes(false, None), Some(at(SECOND)));
        assert_eq!(
            pace.wakes(false, Some(at(0))),
            Some(at(0) + FRAME),
            "it moves"
        );
        assert!(pace.looks(at(SECOND)));
        assert_eq!(pace.wakes(false, None), None, "taken: nothing is owed");
    }

    #[test]
    fn a_first_event_is_looked_at_at_once_and_a_still_board_is_left_alone() {
        let mut pace = Pace::default();
        assert_eq!(pace.wakes(false, None), None, "no timer while idle");
        assert!(pace.looks(at(0)));
        assert_eq!(pace.wakes(false, None), None);
        assert_eq!(pace.wakes(false, Some(at(SECOND))), Some(at(SECOND)));
        assert_eq!(pace.wakes(false, Some(at(0))), Some(at(0) + FRAME));
        assert_eq!(pace.wakes(true, Some(at(SECOND))), Some(at(0) + FRAME));
        assert!(pace.looks(at(SECOND)), "after a rest nothing waits");
    }
}
