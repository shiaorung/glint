//! Everything the service waits a while for, on one thread: a retry, an undo time
//! running out, the hourly clean-up. A thread each, asleep for up to an hour, added up
//! to dozens when captures came and went.

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

/// What waits, and when each is due.
pub(crate) struct Timers<T> {
    waits: Sender<(Instant, T)>,
}

impl<T: Send + 'static> Timers<T> {
    /// Gives each thing asked for to `due` when its time comes, on a thread that ends
    /// with this.
    pub(crate) fn start(due: impl Fn(T) + Send + 'static) -> Self {
        let (waits, asked) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("glint-timers".into())
            .spawn(move || run(&asked, &due));
        if let Err(error) = thread {
            tracing::error!(%error, "no timers: nothing is tried again or let go later");
        }
        Self { waits }
    }

    /// `what` is due `after` from now.
    pub(crate) fn after(&self, after: Duration, what: T) {
        let at = Instant::now() + after; // edge: the time a wait is measured from
        let _ = self.waits.send((at, what));
    }
}

fn run<T>(asked: &Receiver<(Instant, T)>, due: &dyn Fn(T)) {
    // Never more than a few dozen: the first due at the front.
    let mut waiting: Vec<(Instant, T)> = Vec::new();
    loop {
        let now = Instant::now(); // edge: what is due by now
        let come = waiting.partition_point(|(at, _)| *at <= now);
        for (_, what) in waiting.drain(..come) {
            due(what);
        }
        let more = match waiting.first() {
            Some((at, _)) => asked.recv_timeout(at.saturating_duration_since(now)),
            None => asked.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match more {
            Ok(wait) => {
                let place = waiting.partition_point(|(at, _)| *at <= wait.0);
                waiting.insert(place, wait);
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Timers;
    use std::sync::mpsc;
    use std::time::Duration;

    /// Each comes in its turn, whatever order they were asked for in; one far off
    /// holds nothing up, and none comes once the timers are gone.
    #[test]
    fn each_comes_when_it_is_due() {
        let (tell, told) = mpsc::channel();
        let timers = Timers::start(move |what| {
            let _ = tell.send(what);
        });
        let ms = Duration::from_millis;
        timers.after(ms(3_600_000), "in an hour");
        for (after, what) in [(120, "third"), (0, "first"), (60, "second")] {
            timers.after(ms(after), what);
        }
        for wanted in ["first", "second", "third"] {
            assert_eq!(told.recv_timeout(ms(5000)), Ok(wanted));
        }
        drop(timers);
        assert_eq!(
            told.recv_timeout(ms(5000)),
            Err(mpsc::RecvTimeoutError::Disconnected),
            "its thread ended"
        );
    }
}
