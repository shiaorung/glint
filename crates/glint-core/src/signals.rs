//! Detectors for the conditions the overlay reports: capture stalled and a
//! silent game track. Pure state machines: feed observations with their times, get
//! a change when the condition starts or ends. The service raises them as signals;
//! the overlay shows them.

use std::time::Duration;

use crate::clock::Timestamp;

/// No new frame for this long counts as stalled.
pub const STALL_AFTER: Duration = Duration::from_secs(3);
/// A stall clears only after new frames keep coming this long, so a window that
/// repaints now and then does not flap between stalled and live.
pub const STALL_RECOVER: Duration = Duration::from_secs(1);
/// New frames closer together than this count as one run.
pub const RUN_GAP: Duration = Duration::from_millis(500);

/// Capture stall, with hysteresis.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stall {
    last_fresh: Option<Timestamp>,
    run_start: Option<Timestamp>,
    stalled: bool,
}

impl Stall {
    /// Nothing seen yet; not stalled.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether capture counts as stalled now.
    pub fn stalled(&self) -> bool {
        self.stalled
    }

    /// One frame tick at `time`; `fresh` when capture delivered a new frame. Returns
    /// the new state when it changes.
    pub fn update(&mut self, time: Timestamp, fresh: bool) -> Option<bool> {
        if fresh {
            let new_run = self
                .last_fresh
                .is_none_or(|last| time.saturating_since(last) > RUN_GAP);
            if new_run {
                self.run_start = Some(time);
            }
            self.last_fresh = Some(time);
        }
        if self.stalled {
            let steady = fresh
                && self
                    .run_start
                    .is_some_and(|start| time.saturating_since(start) >= STALL_RECOVER);
            if steady {
                self.stalled = false;
                return Some(false);
            }
        } else if self
            .last_fresh
            .is_some_and(|last| time.saturating_since(last) >= STALL_AFTER)
        {
            self.stalled = true;
            return Some(true);
        }
        None
    }
}

/// Below this level (about -60 dBFS) a track counts as silent.
pub const SILENCE_LEVEL: f32 = 0.001;
/// Silent this long counts as a silent track.
pub const SILENT_AFTER: Duration = Duration::from_secs(10);

/// A track that stays silent, for example capturing the wrong process.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Silence {
    quiet_since: Option<Timestamp>,
    silent: bool,
}

impl Silence {
    /// Nothing heard yet; not silent.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether the track counts as silent now.
    pub fn silent(&self) -> bool {
        self.silent
    }

    /// One packet at `time` whose loudest sample is `peak` (0 to 1). Returns the new
    /// state when it changes. Any sound ends silence at once.
    pub fn update(&mut self, time: Timestamp, peak: f32) -> Option<bool> {
        if peak >= SILENCE_LEVEL {
            self.quiet_since = None;
            if self.silent {
                self.silent = false;
                return Some(false);
            }
            return None;
        }
        let since = *self.quiet_since.get_or_insert(time);
        if !self.silent && time.saturating_since(since) >= SILENT_AFTER {
            self.silent = true;
            return Some(true);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::{STALL_AFTER, Silence, Stall};
    use crate::clock::Timestamp;

    fn ms(ms: u64) -> Timestamp {
        Timestamp::from_nanos(ms * 1_000_000)
    }

    /// Ticks at 60 Hz from `from` to `to` ms; `fresh` decides per tick.
    fn run(stall: &mut Stall, from: u64, to: u64, fresh: impl Fn(u64) -> bool) -> Vec<(u64, bool)> {
        let mut changes = Vec::new();
        let mut t = from;
        while t < to {
            if let Some(s) = stall.update(ms(t), fresh(t)) {
                changes.push((t, s));
            }
            t += 16;
        }
        changes
    }

    #[test]
    fn a_game_that_stops_drawing_stalls_after_three_seconds_and_recovers_after_one() {
        let mut s = Stall::new();
        assert!(run(&mut s, 0, 2000, |_| true).is_empty());
        let stalled = run(&mut s, 2000, 8000, |_| false);
        assert_eq!(stalled.len(), 1);
        let (at, state) = stalled[0];
        assert!(state && at >= 1984 + STALL_AFTER.as_millis() as u64);
        let recovered = run(&mut s, 8000, 10_000, |_| true);
        assert_eq!(recovered.len(), 1);
        assert!(!recovered[0].1 && recovered[0].0 >= 9000);
    }

    /// Seen live: a mostly static app window repainting every few
    /// seconds flapped stalled/live 70 times in 7 minutes. Single repaints no longer
    /// clear a stall.
    #[test]
    fn an_occasional_repaint_does_not_clear_a_stall() {
        let mut s = Stall::new();
        run(&mut s, 0, 100, |_| true);
        let changes = run(&mut s, 100, 60_000, |t| t % 4000 < 16);
        assert_eq!(changes.len(), 1, "{changes:?}");
        assert!(changes[0].1);
    }

    #[test]
    fn silence_needs_ten_quiet_seconds_and_any_sound_ends_it() {
        let mut s = Silence::new();
        let mut changes = Vec::new();
        for i in 0..1500u64 {
            // 21 ms packets for 31.5 s: quiet, one loud packet at 15 s, quiet again.
            let t = i * 21;
            let peak = if t == 15_015 { 0.5 } else { 0.0001 };
            if let Some(c) = s.update(ms(t), peak) {
                changes.push((t, c));
            }
        }
        assert_eq!(changes.len(), 3, "{changes:?}");
        assert!(changes[0].1 && (10_000..10_030).contains(&changes[0].0));
        assert_eq!(changes[1], (15_015, false));
        assert!(changes[2].1, "quiet again for ten seconds");
    }
}
