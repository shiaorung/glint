//! Whose turn it is among the textures pictures are brought back from the graphics
//! card in. A picture is read two pictures after it was copied: the card, behind the
//! game's own work, has had that long to finish it, so reading does not wait.

use std::collections::VecDeque;

/// Textures in turn: one written, one the card may still be busy with, one read.
pub(crate) const SLOTS: usize = 3;

/// The pictures copied and not yet read, each with what is said of it.
pub(crate) struct Turns<T> {
    next: usize,
    waiting: VecDeque<(usize, T)>,
}

impl<T> Default for Turns<T> {
    fn default() -> Self {
        Self {
            next: 0,
            waiting: VecDeque::new(),
        }
    }
}

impl<T> Turns<T> {
    /// The texture a new picture goes into, and the one to read now with what was said
    /// of its picture: the one from two pictures ago, once there is one.
    pub(crate) fn turn(&mut self, picture: T) -> (usize, Option<(usize, T)>) {
        let into = self.next;
        self.next = (into + 1) % SLOTS;
        self.waiting.push_back((into, picture));
        let due = self.waiting.len() == SLOTS;
        (into, due.then(|| self.waiting.pop_front()).flatten())
    }

    /// The oldest still waiting, when no more pictures come.
    pub(crate) fn rest(&mut self) -> Option<(usize, T)> {
        self.waiting.pop_front()
    }
}

#[cfg(test)]
mod tests {
    use super::{SLOTS, Turns};

    #[test]
    fn a_picture_is_read_two_later_from_its_own_texture_and_none_is_lost() {
        let mut turns = Turns::default();
        let mut held = [None; SLOTS];
        let mut read = Vec::new();
        for n in 0..10 {
            let (into, ready) = turns.turn(n);
            assert_ne!(
                ready.map(|(from, _)| from),
                Some(into),
                "never the one written"
            );
            held[into] = Some(n);
            if let Some((from, picture)) = ready {
                assert_eq!(held[from], Some(picture), "not written over");
                assert_eq!(picture + 2, n);
                read.push(picture);
            }
        }
        while let Some((from, picture)) = turns.rest() {
            assert_eq!(held[from], Some(picture));
            read.push(picture);
        }
        assert_eq!(read, (0..10).collect::<Vec<_>>());
    }
}
