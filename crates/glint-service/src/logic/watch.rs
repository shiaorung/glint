//! When a settings file is read again, and what counts as news of it. The shell looks
//! at each file's change time once a second and reads the ones that are [`Watch::due`].
//! A look can fall while a program saves the file: held open, or emptied and not
//! written yet. That look is doubtful, and the next one decides.

use std::io::{ErrorKind, Result as Read};
use std::time::SystemTime;

/// A settings file as last looked at.
#[derive(Clone, Copy, Debug)]
pub struct Watch {
    /// Its change time when what it holds was last taken; `None`: no file, or none
    /// taken yet.
    taken: Option<SystemTime>,
    /// It need not be there: gone, it says nothing.
    optional: bool,
    /// The last look, if it was doubtful: the next comes whatever the time says.
    doubt: Option<Doubt>,
}

/// A look that found the file empty, or could not read it.
#[derive(Clone, Copy, Debug)]
struct Doubt {
    /// The file's change time when it was found empty.
    empty: Option<SystemTime>,
    /// Why it cannot be read was told.
    told: bool,
}

impl Watch {
    /// A file taken as it stood at `taken`; `None` when it could not be used then, so
    /// the first look reads it again.
    pub fn new(taken: Option<SystemTime>, optional: bool) -> Self {
        Self {
            taken,
            optional,
            doubt: None,
        }
    }

    /// Whether the file, last changed at `stamp`, should be read now.
    pub fn due(&self, stamp: Option<SystemTime>) -> bool {
        stamp != self.taken || self.doubt.is_some()
    }

    /// What reading the file, last changed at `stamp`, says: the text to use, why
    /// there is none (once), or nothing yet.
    pub fn look(
        &mut self,
        stamp: Option<SystemTime>,
        read: Read<String>,
    ) -> Option<Result<String, String>> {
        let before = self.doubt.take();
        let stays_empty = before.is_some_and(|d| d.empty.is_some() && d.empty == stamp);
        let told = before.is_some_and(|d| d.told);
        match read {
            Ok(text) if stays_empty || !text.trim().is_empty() => {
                self.taken = stamp;
                Some(Ok(text))
            }
            Ok(_) => {
                self.doubt = Some(Doubt { empty: stamp, told });
                None
            }
            Err(error) if self.optional && error.kind() == ErrorKind::NotFound => {
                self.taken = stamp;
                None
            }
            Err(error) => {
                self.doubt = Some(Doubt {
                    empty: None,
                    told: before.is_some(),
                });
                (before.is_some() && !told).then(|| Err(error.to_string()))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Error;
    use std::time::Duration;

    fn at(s: u64) -> Option<SystemTime> {
        Some(SystemTime::UNIX_EPOCH + Duration::from_secs(s))
    }

    fn held() -> Read<String> {
        Err(ErrorKind::PermissionDenied.into())
    }

    fn text(text: &str) -> Read<String> {
        Ok(text.to_owned())
    }

    #[test]
    fn a_change_is_read_once() {
        let mut w = Watch::new(at(1), false);
        assert!(!w.due(at(1)));
        assert!(w.due(at(2)));
        assert_eq!(w.look(at(2), text("a = 1")), Some(Ok("a = 1".into())));
        assert!(!w.due(at(2)));
    }

    /// Saved by a program that holds the file a moment: the edit is read once it lets
    /// go, though the file's time stays the same.
    #[test]
    fn a_file_held_open_is_read_when_it_lets_go() {
        let mut w = Watch::new(at(1), false);
        assert_eq!(w.look(at(2), held()), None);
        assert!(w.due(at(2)));
        assert_eq!(w.look(at(2), text("a = 1")), Some(Ok("a = 1".into())));
        assert!(!w.due(at(2)));
        // Held for long, it is told once, and tried on.
        assert_eq!(w.look(at(3), held()), None);
        assert!(matches!(w.look(at(3), held()), Some(Err(_))));
        assert_eq!(w.look(at(3), held()), None);
        assert!(w.due(at(3)));
        assert_eq!(w.look(at(3), text("a = 2")), Some(Ok("a = 2".into())));
    }

    /// An editor empties the file, then writes it: the emptiness between is not the
    /// user asking for every default. A file that stays empty is.
    #[test]
    fn an_empty_file_counts_once_it_stays_so() {
        let mut w = Watch::new(at(1), false);
        assert_eq!(w.look(at(2), text("\r\n")), None);
        assert!(w.due(at(2)));
        assert_eq!(w.look(at(3), text("a = 1")), Some(Ok("a = 1".into())));
        assert_eq!(w.look(at(4), text("")), None);
        assert_eq!(w.look(at(5), text("")), None, "saved again since");
        assert_eq!(w.look(at(5), text("")), Some(Ok(String::new())));
        assert!(!w.due(at(5)));
    }

    #[test]
    fn a_file_not_read_at_the_start_is_read_at_the_first_look() {
        assert!(Watch::new(None, false).due(at(1)));
    }

    /// A file that went is told when it has to be there; back as it was, it counts
    /// again, though its time is the one last taken.
    #[test]
    fn a_file_that_went_and_came_back_is_read() {
        let gone = || Err(Error::from(ErrorKind::NotFound));
        let mut w = Watch::new(at(1), false);
        assert_eq!(w.look(None, gone()), None);
        assert!(matches!(w.look(None, gone()), Some(Err(_))));
        assert!(w.due(at(1)));
        assert_eq!(w.look(at(1), text("a = 1")), Some(Ok("a = 1".into())));
        let mut w = Watch::new(at(1), true);
        assert_eq!(w.look(None, gone()), None);
        assert!(!w.due(None), "it need not be there");
        assert!(w.due(at(1)));
    }
}
