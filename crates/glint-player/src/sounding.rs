//! Keeping a clip's sound with its picture. The app says what plays from where, and
//! since when; this says where the sound should be by now, and puts it there when the
//! output was slow to open, ran dry, went away or is no longer the one in use. The
//! output and the clip's tracks are behind traits.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::Duration;

use glint_core::clock::{Clock, Timestamp};

/// How often the output is looked at while it plays, and tried again while there is
/// none.
const LOOK: Duration = Duration::from_secs(1);
/// Sound this far behind its picture starts again where it should be. Less is hard to
/// notice, and starting again is heard.
const SLIP: Duration = Duration::from_millis(60);
/// An order this close to what plays already asks for nothing new.
const SAME: Duration = Duration::from_millis(20);

/// Playing asked for: from this media time, read `tape` times as fast (the pitch
/// moving), then stretched `stretch` times as fast (the pitch kept).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Play {
    pub from: Duration,
    pub tape: f64,
    pub stretch: f64,
    /// When it was asked.
    pub at: Timestamp,
}

impl Play {
    /// Where the sound should be at `now`.
    pub(crate) fn place(&self, now: Timestamp) -> Duration {
        let speed = (self.tape * self.stretch).max(0.0);
        self.from + now.saturating_since(self.at).mul_f64(speed)
    }

    /// Whether `next` asks for what this one plays by then anyway: a cut with
    /// nothing taken out, or two decoders trading places.
    pub(crate) fn goes_on(&self, next: &Self) -> bool {
        (self.tape, self.stretch) == (next.tape, next.stretch)
            && self.place(next.at).abs_diff(next.from) <= SAME
    }
}

/// What the sound's thread is told.
#[derive(Debug, PartialEq)]
pub(crate) enum Order {
    Play(Play),
    Stop,
    Gains(Vec<f32>),
}

/// An output device, open.
pub(crate) trait Output {
    /// Frames a second.
    fn rate(&self) -> u32;
    /// Frames its buffer holds.
    fn buffer(&self) -> usize;
    /// Frames written that have not played yet.
    fn queued(&self) -> Result<usize, String>;
    /// Writes interleaved stereo.
    fn write(&self, mixed: &[f32]) -> Result<(), String>;
    /// Plays what is written from here on.
    fn start(&self) -> Result<(), String>;
    /// Silent, with nothing written.
    fn silence(&self);
    /// Waits until it takes more, or a short while.
    fn wait(&self);
    /// Whether it is still the one sound should go to.
    fn current(&self) -> bool;
    /// How late sound is heard after it is written.
    fn latency(&self) -> Duration;
}

/// The clip's tracks, mixed.
pub(crate) trait Source {
    /// Each track's gain, in file order.
    fn gains(&mut self, gains: Vec<f32>);
    /// What comes next is from media time `to` on, at an output's `rate`.
    fn seek(&mut self, to: Duration, tape: f64, stretch: f64, rate: u32);
    /// The next `frames`, interleaved stereo.
    fn mix(&mut self, frames: usize) -> &[f32];
}

/// The most a sound is started ahead for an output that takes its first frames late.
/// Under [`LOOK`], so that whether it helped is seen at the next one.
const LEAD_MOST: Duration = Duration::from_millis(500);
/// Starts in a row that did not bring the sound to its picture, after which it is let
/// be: starting again each second would be worse.
const TRIES: u32 = 3;

/// Frames written since the output last started, and when their first one was due.
struct Begun {
    at: Timestamp,
    written: u64,
}

/// How the open output keeps time.
#[derive(Default)]
struct Pace {
    begun: Option<Begun>,
    /// When it was last looked at.
    looked: Timestamp,
    /// How long after a start it takes its first frames, where that is worth making up.
    lead: Duration,
    /// Starts in a row since it was last in time.
    tries: u32,
}

impl Pace {
    /// `queued` frames of those written have not played at `now`: whether the sound is
    /// with its picture. If not, it is to start again, ahead by what it is behind when
    /// that was so right after a start already: then the output itself starts late.
    fn in_time(&mut self, queued: usize, rate: u32, now: Timestamp) -> bool {
        let Some(b) = &self.begun else {
            return true;
        };
        let played = b.written.saturating_sub(queued as u64);
        let played = Duration::from_secs_f64(played as f64 / f64::from(rate.max(1)));
        let due = now.saturating_since(b.at);
        if played.abs_diff(due) <= SLIP {
            self.tries = 0;
            return true;
        }
        if self.tries == TRIES {
            return true;
        }
        self.lead = match self.tries {
            1 => (self.lead + due.saturating_sub(played)).min(LEAD_MOST),
            _ => Duration::ZERO,
        };
        self.tries += 1;
        false
    }
}

/// Plays `source` as `rx` says until its sender goes, on the output `open` gives.
/// One that fails is let go and another opened, the sound going on where it should be
/// by then. `latency` is the open output's, ns.
pub(crate) fn run<O: Output>(
    source: &mut impl Source,
    mut open: impl FnMut() -> Result<O, String>,
    rx: &Receiver<Order>,
    clock: &dyn Clock,
    latency: &AtomicU64,
) {
    let mut missing = false;
    let mut opened = |tried: &mut Timestamp| {
        *tried = clock.now();
        let out = open();
        let late = out.as_ref().map_or(Duration::ZERO, |out| out.latency());
        let late = u64::try_from(late.as_nanos()).unwrap_or(0);
        latency.store(late, Ordering::Relaxed);
        // Said once, not each second it is tried.
        if let Err(error) = &out
            && !missing
        {
            tracing::warn!(%error, "no output for the clip's sound");
        }
        missing = out.is_err();
        out.ok()
    };
    let mut tried = Timestamp::ZERO;
    let mut out = opened(&mut tried);
    let mut asked: Option<Play> = None;
    let mut pace = Pace {
        looked: tried,
        ..Pace::default()
    };
    loop {
        let order = match (&asked, &out) {
            (None, _) => match rx.recv() {
                Ok(order) => Some(order),
                Err(_) => return,
            },
            (Some(_), Some(_)) => match rx.try_recv() {
                Ok(order) => Some(order),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => return,
            },
            (Some(_), None) => {
                let since = clock.now().saturating_since(tried);
                match rx.recv_timeout(LOOK.saturating_sub(since)) {
                    Ok(order) => Some(order),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
        };
        let (order, gains) = newest(order.into_iter().chain(rx.try_iter()));
        if let Some(gains) = gains {
            source.gains(gains);
        }
        match order {
            Some(Order::Play(play)) => {
                asked = Some(play);
                (pace.begun, pace.tries) = (None, 0);
            }
            Some(Order::Stop) => {
                asked = None;
                pace.begun = None;
                if let Some(out) = &out {
                    out.silence();
                }
            }
            Some(Order::Gains(_)) | None => {}
        }
        let Some(play) = asked else {
            continue;
        };
        if out.is_none() {
            // Tried no more than once a second, however many orders come.
            if clock.now().saturating_since(tried) < LOOK {
                continue;
            }
            out = opened(&mut tried);
            pace = Pace {
                looked: tried,
                ..Pace::default()
            };
        }
        let Some(dev) = &out else {
            continue;
        };
        if let Err(error) = keep(dev, source, play, &mut pace, clock) {
            tracing::info!(%error, "the clip's sound moves to another output");
            out = None;
            latency.store(0, Ordering::Relaxed);
        }
    }
}

/// One turn of playing `play` on `out`: started where it should be by now, or kept
/// fed. `Err` when `out` failed or is not the one to use any more.
fn keep(
    out: &impl Output,
    source: &mut impl Source,
    play: Play,
    pace: &mut Pace,
    clock: &dyn Clock,
) -> Result<(), String> {
    let now = clock.now();
    if now.saturating_since(pace.looked) >= LOOK {
        pace.looked = now;
        if !out.current() {
            return Err("another output is in use".into());
        }
        // One that ran dry played silence meanwhile, and would stay behind.
        if !pace.in_time(out.queued()?, out.rate(), now) {
            pace.begun = None;
        }
    }
    let Some(b) = &mut pace.begun else {
        out.silence();
        let at = clock.now() + pace.lead;
        source.seek(play.place(at), play.tape, play.stretch, out.rate());
        let written = feed(out, source)?;
        out.start()?;
        pace.begun = Some(Begun { at, written });
        return Ok(());
    };
    out.wait();
    // Asked even when nothing woke it: a device that is gone never does, and says so
    // here.
    b.written += feed(out, source)?;
    Ok(())
}

/// Fills the output's free space with the mix. Returns the frames written.
fn feed(out: &impl Output, source: &mut impl Source) -> Result<u64, String> {
    let frames = out.buffer().saturating_sub(out.queued()?);
    if frames > 0 {
        out.write(source.mix(frames))?;
    }
    Ok(frames as u64)
}

/// What the orders waiting come to: the newest that moves the sound (a play or a
/// stop) and the newest gains. A playhead dragged while playing sends a play each
/// frame, and each restarts the device and seeks every track: one at a time,
/// they fall behind the hand and go on after it lets go. Only where it is now
/// matters.
fn newest(orders: impl Iterator<Item = Order>) -> (Option<Order>, Option<Vec<f32>>) {
    let mut sound = None;
    let mut gains = None;
    for order in orders {
        match order {
            Order::Gains(g) => gains = Some(g),
            moves @ (Order::Play(_) | Order::Stop) => sound = Some(moves),
        }
    }
    (sound, gains)
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;
    use std::sync::Mutex;

    use glint_core::clock::FakeClock;

    use super::*;

    const MS: fn(u64) -> Duration = Duration::from_millis;
    const RATE: u32 = 48_000;

    fn play(from: u64, at: u64) -> Play {
        Play {
            from: MS(from),
            tape: 1.0,
            stretch: 1.0,
            at: Timestamp::ZERO + MS(at),
        }
    }

    #[test]
    fn a_drag_s_plays_come_to_the_last() {
        let play = |ms| Order::Play(play(ms, 0));
        // A frame's worth of plays, gains changed between them.
        let queued = vec![play(10), Order::Gains(vec![0.5]), play(20), play(30)];
        assert_eq!(
            newest(queued.into_iter()),
            (Some(play(30)), Some(vec![0.5]))
        );
        // A stop after them stops; a play after a stop plays.
        assert_eq!(
            newest(vec![play(10), Order::Stop].into_iter()).0,
            Some(Order::Stop)
        );
        assert_eq!(
            newest(vec![Order::Stop, play(40)].into_iter()).0,
            Some(play(40))
        );
        assert_eq!(newest(std::iter::empty()), (None, None));
    }

    #[test]
    fn the_place_goes_on_at_the_speed_asked() {
        let mut p = play(2_000, 100);
        assert_eq!(p.place(Timestamp::ZERO + MS(220)), MS(2_120));
        (p.tape, p.stretch) = (0.5, 1.0);
        assert_eq!(p.place(Timestamp::ZERO + MS(300)), MS(2_100));
        (p.tape, p.stretch) = (2.0, 2.0);
        assert_eq!(p.place(Timestamp::ZERO + MS(200)), MS(2_400));
    }

    #[test]
    fn an_order_for_what_plays_already_changes_nothing() {
        let was = play(1_000, 0);
        // A razor's cut half a second on, the frame a few ms late.
        assert!(was.goes_on(&play(1_500, 505)));
        // A second taken out there; another speed.
        assert!(!was.goes_on(&play(2_500, 505)));
        let faster = Play {
            stretch: 1.5,
            ..play(1_500, 500)
        };
        assert!(!was.goes_on(&faster));
    }

    #[test]
    fn sound_more_than_a_little_off_its_picture_is_not_in_time() {
        let in_time = |played: u64| {
            let mut pace = Pace {
                begun: Some(Begun {
                    at: Timestamp::ZERO,
                    written: played + 480,
                }),
                ..Pace::default()
            };
            pace.in_time(480, RATE, Timestamp::ZERO + MS(1_000))
        };
        assert!(in_time(48_000));
        assert!(in_time(46_000), "40 ms behind");
        assert!(!in_time(43_200), "100 ms behind");
        assert!(!in_time(52_800), "100 ms ahead");
    }

    /// The tracks: remembers where it was told to start, and when.
    struct Tracks {
        clock: FakeClock,
        seeks: Rc<RefCell<Vec<(Timestamp, Duration)>>>,
        mixed: Vec<f32>,
    }

    impl Source for Tracks {
        fn gains(&mut self, _: Vec<f32>) {}
        fn seek(&mut self, to: Duration, _: f64, _: f64, _: u32) {
            self.seeks.borrow_mut().push((self.clock.now(), to));
        }
        fn mix(&mut self, frames: usize) -> &[f32] {
            self.mixed.resize(frames * 2, 0.0);
            &self.mixed
        }
    }

    /// A 30 ms output that plays by the fake clock, 10 ms a wait.
    struct Fake {
        clock: FakeClock,
        queued: Cell<usize>,
        /// Fails once this many ms were waited for.
        dies: Cell<Option<u64>>,
        /// Plays silence, taking nothing, from this wait on for so many ms.
        dry: Cell<(u64, u64)>,
        waits: Cell<u64>,
        current: Cell<bool>,
        /// Takes nothing for so many waits after each start; and how many are left.
        sleepy: Cell<u64>,
        asleep: Cell<u64>,
    }

    impl Fake {
        fn new(clock: &FakeClock) -> Self {
            Self {
                clock: clock.clone(),
                queued: Cell::new(0),
                dies: Cell::new(None),
                dry: Cell::new((u64::MAX, 0)),
                waits: Cell::new(0),
                current: Cell::new(true),
                sleepy: Cell::new(0),
                asleep: Cell::new(0),
            }
        }
    }

    impl Output for Fake {
        fn rate(&self) -> u32 {
            RATE
        }
        fn buffer(&self) -> usize {
            1_440
        }
        fn queued(&self) -> Result<usize, String> {
            match self.dies.get() {
                Some(ms) if self.waits.get() * 10 >= ms => Err("unplugged".into()),
                _ => Ok(self.queued.get()),
            }
        }
        fn write(&self, mixed: &[f32]) -> Result<(), String> {
            self.queued.set(self.queued.get() + mixed.len() / 2);
            Ok(())
        }
        fn start(&self) -> Result<(), String> {
            self.asleep.set(self.sleepy.get());
            Ok(())
        }
        fn silence(&self) {
            self.queued.set(0);
        }
        fn wait(&self) {
            self.waits.set(self.waits.get() + 1);
            let (from, stalled) = self.dry.get();
            if self.waits.get() == from {
                self.clock.advance(MS(stalled));
                self.queued.set(0);
            } else if self.asleep.get() > 0 {
                self.clock.advance(MS(10));
                self.asleep.set(self.asleep.get() - 1);
            } else {
                self.clock.advance(MS(10));
                self.queued.set(self.queued.get().saturating_sub(480));
            }
        }
        fn current(&self) -> bool {
            self.current.get()
        }
        fn latency(&self) -> Duration {
            MS(40)
        }
    }

    /// The fake clock, until a moment: then the orders' sender goes, and with it the
    /// sound's thread.
    struct Until {
        clock: FakeClock,
        end: Timestamp,
        orders: Mutex<Option<mpsc::Sender<Order>>>,
    }

    impl Clock for Until {
        fn now(&self) -> Timestamp {
            let now = self.clock.now();
            if now >= self.end {
                self.orders.lock().expect("one thread").take();
            }
            now
        }
    }

    /// Plays from 5 s for `ms`, on the outputs `open` gives (counted from 0). Where
    /// the tracks were started, ms since it was asked and ms in the clip.
    fn plays(ms: u64, open: impl Fn(u32, &FakeClock) -> Result<Fake, String>) -> Vec<(u128, u128)> {
        let clock = FakeClock::new();
        clock.advance(MS(10_000));
        let asked = clock.now();
        let (tx, rx) = mpsc::channel();
        tx.send(Order::Play(play(5_000, 10_000))).expect("sent");
        let seeks = Rc::new(RefCell::new(Vec::new()));
        let mut source = Tracks {
            clock: clock.clone(),
            seeks: Rc::clone(&seeks),
            mixed: Vec::new(),
        };
        let until = Until {
            clock: clock.clone(),
            end: asked + MS(ms),
            orders: Mutex::new(Some(tx)),
        };
        let mut opened = 0;
        let latency = AtomicU64::new(0);
        run(
            &mut source,
            || {
                opened += 1;
                open(opened - 1, &clock)
            },
            &rx,
            &until,
            &latency,
        );
        seeks
            .borrow()
            .iter()
            .map(|(at, to)| (at.saturating_since(asked).as_millis(), to.as_millis()))
            .collect()
    }

    #[test]
    fn a_steady_output_is_started_once() {
        assert_eq!(plays(10_000, |_, c| Ok(Fake::new(c))), [(0, 5_000)]);
    }

    /// Opening a clip, the picture runs from the start while the output opens: the
    /// sound joins it where it is by then.
    #[test]
    fn an_output_slow_to_open_starts_where_the_picture_is() {
        let seeks = plays(500, |_, c| {
            c.advance(MS(120));
            Ok(Fake::new(c))
        });
        assert_eq!(seeks, [(120, 5_120)]);
    }

    /// Headphones pulled out while a clip plays: the sound goes on, on the output
    /// there is then.
    #[test]
    fn an_output_that_goes_away_is_followed_by_the_next() {
        let seeks = plays(3_000, |n, c| {
            let out = Fake::new(c);
            out.dies.set((n == 0).then_some(1_500));
            Ok(out)
        });
        assert_eq!(seeks, [(0, 5_000), (1_500, 6_500)]);
    }

    /// No output when the clip opens: one plugged in later is used, once a second is
    /// tried.
    #[test]
    fn an_output_that_comes_later_is_used() {
        let seeks = plays(3_500, |n, c| {
            if n < 2 {
                c.advance(MS(1_000));
                return Err("none".into());
            }
            Ok(Fake::new(c))
        });
        assert_eq!(seeks, [(2_000, 7_000)]);
    }

    #[test]
    fn sound_moves_to_the_output_in_use() {
        let seeks = plays(1_500, |n, c| {
            let out = Fake::new(c);
            out.current.set(n > 0);
            Ok(out)
        });
        assert_eq!(seeks, [(0, 5_000), (1_000, 6_000)]);
    }

    /// The sound's thread held up beside a game for longer than the device's buffer:
    /// within a second the sound is back with the picture.
    #[test]
    fn sound_that_ran_dry_is_caught_up() {
        let seeks = plays(3_000, |_, c| {
            let out = Fake::new(c);
            out.dry.set((50, 200));
            Ok(out)
        });
        assert_eq!(seeks, [(0, 5_000), (1_000, 6_000)]);
    }

    /// An output that wakes 100 ms after each start (a television, a receiver): starting
    /// again finds it as late, so the sound goes that much ahead and then stays. It is
    /// not started again each second.
    #[test]
    fn an_output_that_always_starts_late_is_started_ahead() {
        let seeks = plays(10_000, |_, c| {
            let out = Fake::new(c);
            out.sleepy.set(10);
            Ok(out)
        });
        assert_eq!(seeks, [(0, 5_000), (1_000, 6_000), (2_000, 7_100)]);
    }

    /// One that never keeps up is left to play as it does after a few tries.
    #[test]
    fn an_output_that_never_keeps_up_is_let_be() {
        let clock_runs = |_, c: &FakeClock| {
            let out = Fake::new(c);
            out.sleepy.set(u64::MAX);
            Ok(out)
        };
        assert!(plays(20_000, clock_runs).len() <= 4);
    }
}
