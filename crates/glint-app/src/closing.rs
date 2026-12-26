//! A window that was closed: hidden at once, while its process stays until the service
//! has written the last edits, and until what is on its way to the webhook has come to an
//! end. Pure.

use std::time::Duration;

use glint_core::clock::Timestamp;

/// The longest the process stays for edits: a service that is started again, or a disk
/// that has spun down, takes its seconds.
const WAIT: Duration = Duration::from_secs(30);

/// How long a cue is given to be heard: it is under half a second long, and the output
/// may have to be opened for it first.
const CUE: Duration = Duration::from_secs(1);

/// What the process of a closed window stays for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Waiting {
    /// Edits to be written beside their clips.
    pub edits: bool,
    /// A render on its way to the webhook: it goes on for as long as it moves, and is
    /// given up on by itself.
    pub sends: bool,
}

/// What the process of a window does next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    /// The window is open.
    Open,
    /// It stays, hidden, for this long at most (`None`: until what it stays for ends).
    Wait(Option<Duration>),
    /// It ends.
    End,
    /// It ends, with edits that could not be written.
    GiveUp,
}

/// Whether the window was closed, and since when.
#[derive(Clone, Copy, Debug, Default)]
pub struct Closing {
    since: Option<Timestamp>,
    /// When the last cue since then began.
    cue: Option<Timestamp>,
}

impl Closing {
    /// The window is closed at `now`, or was before.
    pub fn close(&mut self, now: Timestamp) {
        self.since.get_or_insert(now);
    }

    /// Glint is started again while the process stays: its window is wanted. Whether it
    /// was closed.
    pub fn open(&mut self) -> bool {
        std::mem::take(self).closed()
    }

    /// Whether it was closed.
    pub fn closed(&self) -> bool {
        self.since.is_some()
    }

    /// A cue begins at `now`. With the window closed it alone says how a send went, so
    /// the process stays until it was heard.
    pub fn cue(&mut self, now: Timestamp) {
        self.cue = self.since.map(|_| now);
    }

    /// What follows at `now`, with this still `waiting`.
    pub fn next(&self, waiting: Waiting, now: Timestamp) -> Next {
        let Some(since) = self.since else {
            return Next::Open;
        };
        if waiting.sends {
            return Next::Wait(None);
        }
        let left = |from: Timestamp, wait: Duration| {
            let left = wait.saturating_sub(now.saturating_since(from));
            (!left.is_zero()).then_some(left)
        };
        let edits = waiting.edits.then_some(since).and_then(|at| left(at, WAIT));
        let cue = self.cue.and_then(|at| left(at, CUE));
        match edits.max(cue) {
            Some(left) => Next::Wait(Some(left)),
            None if waiting.edits => Next::GiveUp,
            None => Next::End,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: u64) -> Timestamp {
        Timestamp::from_nanos(s * 1_000_000_000)
    }

    const NOTHING: Waiting = Waiting {
        edits: false,
        sends: false,
    };
    const EDITS: Waiting = Waiting {
        edits: true,
        sends: false,
    };
    const SENDS: Waiting = Waiting {
        edits: false,
        sends: true,
    };
    const BOTH: Waiting = Waiting {
        edits: true,
        sends: true,
    };

    #[test]
    fn a_closed_window_s_process_stays_for_its_edits_and_no_longer() {
        let mut closing = Closing::default();
        assert_eq!(closing.next(EDITS, at(5)), Next::Open);
        closing.close(at(10));
        assert_eq!(closing.next(NOTHING, at(10)), Next::End);
        assert_eq!(closing.next(EDITS, at(10)), Next::Wait(Some(WAIT)));
        // Closed once more, as the service quits: the time runs on.
        closing.close(at(20));
        assert_eq!(
            closing.next(EDITS, at(39)),
            Next::Wait(Some(Duration::from_secs(1)))
        );
        assert_eq!(closing.next(EDITS, at(40)), Next::GiveUp);
        assert_eq!(closing.next(NOTHING, at(41)), Next::End);
        // Started again meanwhile: the window is back, and closes anew.
        assert!(closing.open() && !closing.open());
        assert_eq!(closing.next(EDITS, at(42)), Next::Open);
        closing.close(at(50));
        assert_eq!(
            closing.next(EDITS, at(60)),
            Next::Wait(Some(Duration::from_secs(20)))
        );
    }

    /// A send takes as long as its line makes it, and its own limit ends it. How it went
    /// is then heard, though no window shows it.
    #[test]
    fn a_closed_window_s_process_stays_for_a_send_and_for_the_cue_that_ends_it() {
        let mut closing = Closing::default();
        // A cue with the window open keeps nothing.
        closing.cue(at(9));
        closing.close(at(9));
        assert_eq!(closing.next(NOTHING, at(9)), Next::End);
        assert_eq!(closing.next(SENDS, at(10)), Next::Wait(None));
        assert_eq!(closing.next(SENDS, at(4_000)), Next::Wait(None));
        closing.cue(at(4_001));
        assert_eq!(closing.next(NOTHING, at(4_001)), Next::Wait(Some(CUE)));
        assert_eq!(closing.next(NOTHING, at(4_002)), Next::End);
        // Edits past their own time wait on with a send, and no longer.
        assert_eq!(closing.next(BOTH, at(4_003)), Next::Wait(None));
        assert_eq!(closing.next(EDITS, at(4_003)), Next::GiveUp);
        // Started again meanwhile: the window is back.
        closing.cue(at(4_004));
        assert!(closing.open());
        assert_eq!(closing.next(SENDS, at(4_004)), Next::Open);
        closing.close(at(4_004));
        assert_eq!(closing.next(NOTHING, at(4_004)), Next::End);
    }
}
