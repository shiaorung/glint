//! A source that takes long to open or to close, on threads of its own: a video file
//! waits for its first picture, and one on a share that is off for the network. The
//! pipeline asks its sources between two frames, so it never waits for one.

use std::sync::mpsc::{Receiver, TryRecvError, channel};

use crate::{CaptureError, CaptureSource, Frame, Reading};

/// A source opened and closed on threads of its own.
pub struct Apart<S: CaptureSource + 'static> {
    name: String,
    /// Where the source comes from, until it has.
    opening: Option<Receiver<Result<S, CaptureError>>>,
    source: Option<S>,
}

impl<S: CaptureSource + 'static> Apart<S> {
    /// Starts `open` and returns at once. The source has no frames until it is open;
    /// one that cannot be opened fails its next frame.
    pub fn open(
        name: &str,
        open: impl FnOnce() -> Result<S, CaptureError> + Send + 'static,
    ) -> Result<Self, CaptureError> {
        let (opened, opening) = channel();
        std::thread::Builder::new()
            .name("glint-opening".into())
            .spawn(move || {
                // Left while it opens, the source is closed here, once open.
                let _ = opened.send(open());
            })
            .map_err(|e| CaptureError::Failed(e.to_string()))?;
        Ok(Self {
            name: name.to_owned(),
            opening: Some(opening),
            source: None,
        })
    }
}

impl<S: CaptureSource + 'static> CaptureSource for Apart<S> {
    type Image = S::Image;

    fn describe(&self) -> String {
        self.name.clone()
    }

    fn latest(&mut self) -> Result<Option<Frame<S::Image>>, CaptureError> {
        if let Some(opening) = &self.opening {
            let opened = match opening.try_recv() {
                Ok(opened) => opened,
                Err(TryRecvError::Empty) => return Ok(None),
                Err(TryRecvError::Disconnected) => {
                    Err(CaptureError::Failed(format!("{} did not open", self.name)))
                }
            };
            self.opening = None;
            self.source = Some(opened?);
        }
        self.source
            .as_mut()
            .map_or(Err(CaptureError::Closed), CaptureSource::latest)
    }

    fn thumbnail(&mut self, image: &S::Image, least: (u32, u32)) -> Option<Reading> {
        self.source.as_mut()?.thumbnail(image, least)
    }
}

impl<S: CaptureSource + 'static> Drop for Apart<S> {
    fn drop(&mut self) {
        if let Some(source) = self.source.take() {
            let _ = std::thread::Builder::new()
                .name("glint-closing".into())
                .spawn(move || drop(source));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Apart;
    use crate::synthetic::Synthetic;
    use crate::{CaptureError, CaptureSource, Frame};
    use glint_core::clock::FakeClock;
    use glint_core::media::Bgra;
    use std::sync::Arc;
    use std::sync::mpsc::{Receiver, channel};
    use std::time::{Duration, Instant};

    /// Longer than anything here waits, so a wait shows and never hangs.
    const LONG: Duration = Duration::from_secs(3);

    /// A source that takes `word`, or [`LONG`], to close.
    struct Slow {
        inner: Synthetic,
        word: Receiver<()>,
    }

    impl Slow {
        fn new(word: Receiver<()>) -> Self {
            Self {
                inner: Synthetic::new(16, 16, Arc::new(FakeClock::new())),
                word,
            }
        }
    }

    impl CaptureSource for Slow {
        type Image = Bgra;
        fn describe(&self) -> String {
            "slow".into()
        }
        fn latest(&mut self) -> Result<Option<Frame<Bgra>>, CaptureError> {
            self.inner.latest()
        }
    }

    impl Drop for Slow {
        fn drop(&mut self) {
            let _ = self.word.recv_timeout(LONG);
        }
    }

    /// The first thing `source` says that is not "nothing yet".
    fn news(source: &mut Apart<Slow>) -> Result<Frame<Bgra>, CaptureError> {
        let late = Instant::now() + LONG * 2;
        loop {
            if let Some(frame) = source.latest()? {
                return Ok(frame);
            }
            assert!(Instant::now() < late, "it never opened");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn opening_and_closing_a_slow_source_wait_for_nothing() {
        let began = Instant::now();
        let (word, opens) = channel::<()>();
        let (_close, closes) = channel::<()>();
        let mut source = Apart::open("slow", move || {
            let _ = opens.recv_timeout(LONG);
            Ok(Slow::new(closes))
        })
        .expect("starts");
        assert!(source.latest().expect("no error").is_none(), "not open yet");
        assert!(began.elapsed() < LONG / 2, "opening is waited for");
        drop(word);
        assert_eq!(news(&mut source).expect("open").width, 16);
        let began = Instant::now();
        drop(source);
        assert!(began.elapsed() < LONG / 2, "closing is waited for");
    }

    #[test]
    fn a_source_that_cannot_open_says_so_at_its_next_frame() {
        let refused = Apart::<Slow>::open("gone", || Err(CaptureError::Failed("no file".into())));
        let error = news(&mut refused.expect("starts")).expect_err("not open");
        assert_eq!(error, CaptureError::Failed("no file".into()));
        let broken = Apart::<Slow>::open("bad", || panic!("a broken file"));
        assert!(news(&mut broken.expect("starts")).is_err());
    }
}
