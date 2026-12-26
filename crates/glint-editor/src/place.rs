//! How long each re-encoded packet shows, by the time it carries. An encoder that holds
//! a low bitrate may leave a frame out: the one before it shows for longer then, so
//! every other keeps its time, and the picture its sound.

use glint_core::media::Packet;
use glint_encode::EncodeError;

/// How far a packet's time may be from its frame's, a part of a frame: encoders count in
/// units of their own.
const ROUNDED: u64 = 4;

/// A packet, and how long it shows.
#[derive(Debug, PartialEq)]
pub(crate) struct Shown {
    pub packet: Packet,
    /// Ticks.
    pub lasts: u32,
    /// The frames it stands for: its own, and any left out after it.
    pub frames: u64,
}

/// A re-encoded stretch's packets as they come, each held until the next tells how long
/// it shows.
pub(crate) struct Placed {
    /// How long each frame put in lasts, ticks.
    lengths: Vec<u32>,
    /// From one frame's time to the next's, ns; the first is at 0.
    frame_ns: u64,
    /// The last packet, and its frame.
    held: Option<(usize, Packet)>,
}

impl Placed {
    pub(crate) fn new(lengths: Vec<u32>, frame_ns: u64) -> Self {
        Self {
            lengths,
            frame_ns: frame_ns.max(1),
            held: None,
        }
    }

    /// The next packet the encoder gave: the one before it, which it ends.
    pub(crate) fn next(&mut self, packet: Packet) -> Result<Option<Shown>, EncodeError> {
        let at = self.frame_of(&packet)?;
        let before = self.held.replace((at, packet));
        Ok(before.map(|(from, packet)| self.shown(from, at, packet)))
    }

    /// The encoder has given all it had: its last packet, which shows to the end.
    pub(crate) fn last(&mut self) -> Result<Option<Shown>, EncodeError> {
        let end = self.lengths.len();
        match self.held.take() {
            Some((from, packet)) => Ok(Some(self.shown(from, end, packet))),
            None if end == 0 => Ok(None),
            None => Err(EncodeError::Backend(format!("no packet of {end} frames"))),
        }
    }

    /// The frame `packet` is of: the first for the first packet, a later one for each
    /// after it.
    fn frame_of(&self, packet: &Packet) -> Result<usize, EncodeError> {
        let ns = packet.time.as_nanos();
        let at = ns.saturating_add(self.frame_ns / 2) / self.frame_ns;
        let near = ns.abs_diff(at.saturating_mul(self.frame_ns)) <= self.frame_ns / ROUNDED;
        let frame = usize::try_from(at).unwrap_or(usize::MAX);
        let (due, in_turn) = match &self.held {
            None => (0, frame == 0),
            Some((last, _)) => (last + 1, frame > *last),
        };
        if near && in_turn && frame < self.lengths.len() {
            return Ok(frame);
        }
        Err(EncodeError::Backend(format!(
            "a packet at {ns} ns, not frame {due} of {} or one after it",
            self.lengths.len()
        )))
    }

    /// `packet`, of frame `from`, showing until frame `to` does.
    fn shown(&self, from: usize, to: usize, packet: Packet) -> Shown {
        Shown {
            packet,
            lasts: self.lengths[from..to].iter().sum(),
            frames: (to - from) as u64,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Placed;
    use glint_core::clock::Timestamp;
    use glint_core::media::Packet;

    const FRAME: u64 = 16_666_666;

    fn packet(ns: u64) -> Packet {
        Packet {
            time: Timestamp::from_nanos(ns),
            keyframe: ns == 0,
            data: Vec::new().into(),
        }
    }

    /// How long the packets at `times` show, of four frames that last 10, 20, 30 and 40
    /// ticks, and how many frames each stands for.
    fn shown(times: &[u64]) -> Result<Vec<(u32, u64)>, glint_encode::EncodeError> {
        let mut placed = Placed::new(vec![10, 20, 30, 40], FRAME);
        let mut out = Vec::new();
        for ns in times {
            out.extend(placed.next(packet(*ns))?);
        }
        out.extend(placed.last()?);
        Ok(out.iter().map(|s| (s.lasts, s.frames)).collect())
    }

    #[test]
    fn a_frame_left_out_lengthens_the_one_before_it() {
        let at = |n: u64| n * FRAME;
        let whole = [(10, 1), (20, 1), (30, 1), (40, 1)];
        assert_eq!(shown(&[0, at(1), at(2), at(3)]), Ok(whole.to_vec()));
        assert_eq!(shown(&[0, at(3)]), Ok(vec![(60, 3), (40, 1)]));
        assert_eq!(shown(&[0, at(1)]), Ok(vec![(10, 1), (90, 3)]), "the last");
        // An encoder that counts in units of its own gives the times back rounded.
        let rounded = [0, 16_655_555, 33_340_000, 49_999_900];
        assert_eq!(shown(&rounded), Ok(whole.to_vec()));
    }

    #[test]
    fn packets_whose_frames_cannot_be_told_fail() {
        let at = |n: u64| n * FRAME;
        for times in [
            &[][..],                          // none at all
            &[at(1), at(2)],                  // the first is missing
            &[0, at(2), at(1)],               // back
            &[0, at(1), at(1)],               // the same again
            &[0, at(1) + FRAME / 2],          // between two
            &[0, at(1), at(2), at(3), at(4)], // more than there were
            &[0, u64::MAX],
        ] {
            assert!(shown(times).is_err(), "{times:?}");
        }
        assert_eq!(Placed::new(Vec::new(), FRAME).last(), Ok(None));
    }
}
