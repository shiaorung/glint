//! Clips' hover scrub (things show themselves). A card the pointer
//! rests on reads a strip of the clip's moments; then the pointer's place across
//! the card picks the moment shown, the way a hand runs along a reel. A click opens
//! the clip at the moment shown. Decisions only: the time comes in as `now`, and
//! the strip is read by the shell ([`crate::app::Cmd::LoadMoments`]).

use glint_core::clock::Timestamp;
use glint_core::library::ClipId;
use glint_core::tokens::Tokens;
use glint_ui::scene::Picture;

/// The most moments a strip holds: enough that a hand's sweep looks continuous,
/// few enough that a long clip reads in a moment.
pub const MOMENTS: usize = 24;

/// Strips kept: the card under the pointer and the last few it left, so going
/// back to one shows it at once.
pub const STRIPS: usize = 3;

/// One clip's moments, read or being read.
#[derive(Clone, Debug)]
struct Strip {
    id: ClipId,
    /// Each moment's time in the clip (µs) and its picture, in time order.
    frames: Vec<(u64, Picture)>,
}

/// The card the pointer rests on and the strips read.
#[derive(Clone, Debug, Default)]
pub struct Scrub {
    /// The card the pointer rests on, its picture's size (logical px) and since
    /// when.
    on: Option<(ClipId, (f64, f64), Timestamp)>,
    /// The newest last.
    strips: Vec<Strip>,
}

impl Scrub {
    /// The pointer rests on the card of `card` (its picture `size` px), or on none,
    /// at `now`. Staying on the same card keeps when it came.
    pub fn rest(&mut self, card: Option<(&str, (f64, f64))>, now: Timestamp) {
        match (card, &self.on) {
            (Some((id, _)), Some((on, _, _))) if on == id => {}
            (Some((id, size)), _) => self.on = Some((id.to_owned(), size, now)),
            (None, _) => self.on = None,
        }
    }

    /// Once the pointer has rested on a card for `motion.library.scrub_dwell_beats`
    /// and its strip is not read: that clip and its picture's size, to read now. A
    /// sweep across many cards reads none of them.
    pub fn due(&mut self, now: Timestamp, tokens: &Tokens) -> Option<(ClipId, (f64, f64))> {
        let (id, size, since) = self.on.clone()?;
        if self.strips.iter().any(|s| s.id == id) {
            return None;
        }
        if now.saturating_since(since) < tokens.beats(tokens.motion.library.scrub_dwell_beats) {
            return None;
        }
        if self.strips.len() >= STRIPS {
            self.strips.remove(0);
        }
        self.strips.push(Strip {
            id: id.clone(),
            frames: Vec::new(),
        });
        Some((id, size))
    }

    /// Whether frames must keep coming for [`Scrub::due`] to fire: the pointer
    /// rests on a card whose strip is not asked for yet.
    pub fn waiting(&self) -> bool {
        self.on
            .as_ref()
            .is_some_and(|(id, _, _)| !self.strips.iter().any(|s| &s.id == id))
    }

    /// A moment of `id` at `at_us` in it was read. A strip no longer kept drops it.
    pub fn take(&mut self, id: &str, at_us: u64, picture: Picture) {
        let Some(strip) = self.strips.iter_mut().find(|s| s.id == id) else {
            return;
        };
        let i = strip.frames.partition_point(|(t, _)| *t < at_us);
        match strip.frames.get_mut(i) {
            Some((t, p)) if *t == at_us => *p = picture,
            _ => strip.frames.insert(i, (at_us, picture)),
        }
    }

    /// The moment of `id` to show at `at_us` in it: the last read at or before it,
    /// else the first; `None` before any is read.
    pub fn moment(&self, id: &str, at_us: u64) -> Option<&(u64, Picture)> {
        let frames = &self.strips.iter().find(|s| s.id == id)?.frames;
        let i = frames.partition_point(|(t, _)| *t <= at_us);
        frames.get(i.saturating_sub(1))
    }
}

/// Where across a card `x` is, 0 at its left edge to 1 at its right, as a time
/// in a clip `duration_ms` long (µs).
pub fn along(x: f64, left: f64, width: f64, duration_ms: u64) -> (f64, u64) {
    let k = ((x - left) / width.max(1e-6)).clamp(0.0, 1.0);
    (k, (k * duration_ms as f64 * 1000.0) as u64)
}

#[cfg(test)]
mod tests {
    use super::{STRIPS, Scrub, along};
    use glint_core::clock::Timestamp;
    use glint_core::tokens::Tokens;
    use glint_ui::scene::Picture;

    fn ms(n: u64) -> Timestamp {
        Timestamp::from_nanos(n * 1_000_000)
    }

    fn picture(key: u64) -> Picture {
        Picture {
            key,
            width: 1,
            height: 1,
            bgra: std::sync::Arc::from(vec![0u8; 4]),
        }
    }

    #[test]
    fn a_card_rested_on_reads_its_moments_once_and_a_sweep_reads_none() {
        let tokens = Tokens::builtin();
        let dwell = tokens.beats(tokens.motion.library.scrub_dwell_beats);
        let size = (320.0, 180.0);
        let mut s = Scrub::default();
        // A sweep: each card for less than the dwell.
        for (i, id) in ["a", "b", "c"].iter().enumerate() {
            let t = ms(i as u64 * 40);
            s.rest(Some((id, size)), t);
            assert!(s.waiting());
            assert_eq!(s.due(t + dwell / 2, &tokens), None);
        }
        // Resting: moving on the same card keeps when it came.
        s.rest(Some(("d", size)), ms(1000));
        s.rest(Some(("d", size)), ms(1000) + dwell / 2);
        assert_eq!(s.due(ms(1000) + dwell, &tokens), Some(("d".into(), size)));
        assert!(!s.waiting(), "asked");
        assert_eq!(s.due(ms(5000), &tokens), None, "once");
        s.rest(None, ms(5000));
        assert!(!s.waiting());
    }

    #[test]
    fn the_moment_shown_is_the_last_read_at_or_before_the_hand() {
        let tokens = Tokens::builtin();
        let dwell = tokens.beats(tokens.motion.library.scrub_dwell_beats);
        let mut s = Scrub::default();
        s.rest(Some(("a", (1.0, 1.0))), ms(0));
        assert!(s.due(ms(0) + dwell, &tokens).is_some());
        assert!(s.moment("a", 0).is_none(), "none read yet");
        // Moments arrive in any order.
        s.take("a", 2_000_000, picture(2));
        s.take("a", 0, picture(0));
        s.take("a", 1_000_000, picture(1));
        s.take("elsewhere", 0, picture(9));
        assert_eq!(s.moment("a", 0).map(|m| m.1.key), Some(0));
        assert_eq!(s.moment("a", 1_500_000).map(|m| m.1.key), Some(1));
        assert_eq!(s.moment("a", 9_000_000).map(|m| m.1.key), Some(2));
        assert!(s.moment("elsewhere", 0).is_none(), "never asked");
        // Across a 10 s clip's card.
        assert_eq!(along(150.0, 100.0, 200.0, 10_000), (0.25, 2_500_000));
        assert_eq!(along(0.0, 100.0, 200.0, 10_000).0, 0.0);
        assert_eq!(along(900.0, 100.0, 200.0, 10_000).0, 1.0);
    }

    #[test]
    fn only_the_last_few_strips_are_kept() {
        let tokens = Tokens::builtin();
        let dwell = tokens.beats(tokens.motion.library.scrub_dwell_beats);
        let mut s = Scrub::default();
        for i in 0..=STRIPS as u64 {
            let id = format!("clip{i}");
            let t = ms(i * 1000);
            s.rest(Some((&id, (1.0, 1.0))), t);
            assert!(s.due(t + dwell, &tokens).is_some());
            s.take(&id, 0, picture(i));
        }
        assert!(s.moment("clip0", 0).is_none(), "the oldest is dropped");
        assert!(s.moment(&format!("clip{STRIPS}"), 0).is_some());
        // Back on a kept one: nothing to read.
        s.rest(Some(("clip1", (1.0, 1.0))), ms(9000));
        assert!(!s.waiting());
    }
}
