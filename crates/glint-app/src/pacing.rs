//! How evenly the window draws while something moves, summed every few hundred
//! frames for the log: the intervals, what the frames carried (pointer moves, new
//! video pictures, player commands) and where the slowest frame's time went. The
//! window measures; this only sums.

use std::collections::VecDeque;
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

/// Frames summed in one run.
const FRAMES: usize = 240;

/// Of runs with nothing late in them, one in so many is told: every ten seconds or so
/// at 360 Hz. Each told, a clip left playing would fill megabytes of log an hour.
const TOLD: u32 = 16;
/// The GPU's times kept by frame: each comes back a few frames after its own.
const RECENT: usize = 16;

/// The strips of pictures begun so far and those whose reading ended, each read on a
/// thread of its own.
#[derive(Debug, Default)]
pub struct Strips {
    begun: AtomicU32,
    ended: AtomicU32,
}

impl Strips {
    /// One more begins: which it is, and what counts its end once dropped, also
    /// where its reading panics.
    pub fn begin(self: &Arc<Self>) -> (u32, StripRead) {
        let strip = self.begun.fetch_add(1, Ordering::Relaxed) + 1;
        (strip, StripRead(Arc::clone(self)))
    }

    /// How many have begun, and how many ended.
    pub fn counted(&self) -> (u32, u32) {
        let ended = self.ended.load(Ordering::Relaxed);
        (self.begun.load(Ordering::Relaxed), ended)
    }
}

/// A strip being read.
#[derive(Debug)]
pub struct StripRead(Arc<Strips>);

impl Drop for StripRead {
    fn drop(&mut self) {
        self.0.ended.fetch_add(1, Ordering::Relaxed);
    }
}

/// Where one frame's time went, in milliseconds: what came before its draw, then
/// each step of the draw up to its present.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Parts {
    /// From the present before to this draw.
    pub between: f64,
    /// Of that, the draw before's work after its present.
    pub tail: f64,
    /// Of that, window messages.
    pub messages: f64,
    /// Pointer moves among them.
    pub moves: u32,
    /// The app's step and the commands it gave.
    pub step: f64,
    /// The clip player handing over its picture.
    pub video: f64,
    /// Laying out and building the scene.
    pub scene: f64,
    /// Waiting for the swap chain's next texture.
    pub acquire: f64,
    /// Recording the frame's GPU work.
    pub render: f64,
    /// Submitting and presenting.
    pub present: f64,
    /// Which of the frames the GPU timed it was; 0 for none.
    pub timed: u64,
    /// What it took the GPU, once that is known.
    pub gpu: Option<f64>,
    /// What the frame before took it: a wait in `acquire` is for that one.
    pub gpu_before: Option<f64>,
    /// Strips of a clip's pictures being read, each with a decoder of its own, at
    /// any time since the present before.
    pub strips: u32,
}

/// What a run of frames came to.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Summary {
    /// Frames in the run.
    pub frames: usize,
    /// The intervals between them: mean, median, 99th percentile and longest.
    pub mean_ms: f64,
    /// See `mean_ms`.
    pub p50_ms: f64,
    /// See `mean_ms`.
    pub p99_ms: f64,
    /// See `mean_ms`.
    pub max_ms: f64,
    /// What the frames took the GPU: the 99th percentile and the longest.
    pub gpu_p99_ms: f64,
    /// See `gpu_p99_ms`.
    pub gpu_max_ms: f64,
    /// Pointer moves heard.
    pub moves: u32,
    /// New pictures of the clip shown.
    pub videos: u32,
    /// Commands to the clip player.
    pub players: u32,
    /// The slowest frame's interval and its parts.
    pub slowest: Option<(f64, Parts)>,
    /// The slowest window message, by name.
    pub message: Option<(f64, String)>,
    /// The slowest command, by name.
    pub command: Option<(f64, String)>,
}

impl Summary {
    /// The slowest frame, when it missed a refresh of a display drawing every
    /// `display_ms`.
    pub fn late(&self, display_ms: f64) -> Option<(f64, Parts)> {
        self.slowest
            .filter(|(ms, _)| display_ms > 0.0 && *ms > 2.0 * display_ms)
    }
}

/// The run being summed.
#[derive(Debug, Default)]
pub struct Pacing {
    intervals: Vec<f64>,
    /// The GPU's times in this run, and the newest by frame.
    gpu: Vec<f64>,
    recent: VecDeque<(u64, f64)>,
    /// Strips whose reading had ended by the frame before.
    strips_done: u32,
    /// Since the last draw began.
    messages: f64,
    moves: u32,
    run: Summary,
    /// Runs with nothing late yet to pass before one is told.
    untold: u32,
}

impl Pacing {
    /// Whether `run` goes in the log: any with a late frame, and now and then one
    /// without, to compare it with.
    pub fn tells(&mut self, run: &Summary, display_ms: f64) -> bool {
        let told = run.late(display_ms).is_some() || self.untold == 0;
        self.untold = if told { TOLD - 1 } else { self.untold - 1 };
        told
    }

    /// A pointer move was heard.
    pub fn moved(&mut self) {
        self.moves += 1;
        self.run.moves += 1;
    }

    /// The window message `name` took `ms`.
    pub fn message(&mut self, ms: f64, name: &str) {
        self.messages += ms;
        keep_slowest(&mut self.run.message, ms, name);
    }

    /// The command `name` took `ms`; `player` when it went to the clip player.
    pub fn command(&mut self, ms: f64, name: &str, player: bool) {
        self.run.players += u32::from(player);
        keep_slowest(&mut self.run.command, ms, name);
    }

    /// A draw begins `between` after the present before, whose draw spent `tail`
    /// of it after presenting: the parts so far, with the messages since.
    pub fn begin(&mut self, between: f64, tail: f64) -> Parts {
        Parts {
            between,
            tail,
            messages: std::mem::take(&mut self.messages),
            moves: std::mem::take(&mut self.moves),
            ..Parts::default()
        }
    }

    /// Of `begun` strips so far, the reading of `done` ended: how many were being
    /// read at any time since this was last asked. Asked once a frame.
    pub fn strips(&mut self, (begun, done): (u32, u32)) -> u32 {
        begun.saturating_sub(std::mem::replace(&mut self.strips_done, done))
    }

    /// The GPU took `ms` over the frame it timed as number `frame`.
    pub fn gpu(&mut self, frame: u64, ms: f64) {
        if self.gpu.len() < 2 * FRAMES {
            self.gpu.push(ms);
        }
        self.recent.push_back((frame, ms));
        if self.recent.len() > RECENT {
            self.recent.pop_front();
        }
        self.weigh_slowest();
    }

    /// Fills in what the slowest frame and the one before it took the GPU, as far as
    /// that has come back.
    fn weigh_slowest(&mut self) {
        let of = |frame: u64| self.recent.iter().find(|(f, _)| *f == frame);
        if let Some((_, parts)) = self.run.slowest.as_mut().filter(|(_, p)| p.timed > 0) {
            parts.gpu = parts.gpu.or(of(parts.timed).map(|t| t.1));
            parts.gpu_before = parts.gpu_before.or(of(parts.timed - 1).map(|t| t.1));
        }
    }

    /// A frame was presented `interval` after the one before, both while
    /// animating (none otherwise), its time spent as `parts`; `video` when it
    /// showed a new picture of the clip. Every [`FRAMES`] such frames, the run.
    pub fn frame(&mut self, interval: Option<f64>, parts: Parts, video: bool) -> Option<Summary> {
        let interval = interval?;
        self.intervals.push(interval);
        self.run.videos += u32::from(video);
        if self.run.slowest.is_none_or(|(ms, _)| interval > ms) {
            self.run.slowest = Some((interval, parts));
            self.weigh_slowest();
        }
        if self.intervals.len() < FRAMES {
            return None;
        }
        let mut run = std::mem::take(&mut self.run);
        let sorted = &mut self.intervals;
        sorted.sort_by(f64::total_cmp);
        let pick = |p: f64| sorted[((sorted.len() - 1) as f64 * p) as usize];
        run.frames = sorted.len();
        run.mean_ms = sorted.iter().sum::<f64>() / sorted.len() as f64;
        run.p50_ms = pick(0.5);
        run.p99_ms = pick(0.99);
        run.max_ms = pick(1.0);
        sorted.clear();
        let gpu = &mut self.gpu;
        gpu.sort_by(f64::total_cmp);
        let last = gpu.len().saturating_sub(1);
        run.gpu_p99_ms = gpu.get((last as f64 * 0.99) as usize).map_or(0.0, |ms| *ms);
        run.gpu_max_ms = gpu.last().map_or(0.0, |ms| *ms);
        gpu.clear();
        Some(run)
    }
}

fn keep_slowest(slot: &mut Option<(f64, String)>, ms: f64, name: &str) {
    if slot.as_ref().is_none_or(|(was, _)| ms > *was) {
        *slot = Some((ms, name.to_owned()));
    }
}

/// The name a derived `Debug` starts with: an enum value's variant, for a log.
/// Formatting stops there, so a value carrying much costs no more than one
/// carrying nothing.
pub fn variant(value: &dyn fmt::Debug) -> String {
    struct Name(String);
    impl fmt::Write for Name {
        fn write_str(&mut self, s: &str) -> fmt::Result {
            let end = s.find(['(', ' ', '{']).unwrap_or(s.len());
            self.0.push_str(&s[..end]);
            if end < s.len() {
                Err(fmt::Error)
            } else {
                Ok(())
            }
        }
    }
    let mut name = Name(String::new());
    let _ = fmt::write(&mut name, format_args!("{value:?}"));
    name.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parts(step: f64) -> Parts {
        Parts {
            step,
            ..Parts::default()
        }
    }

    /// A smooth hour leaves a line every few seconds, a late frame one at once.
    #[test]
    fn smooth_runs_are_told_now_and_then_and_late_ones_always() {
        let mut pacing = Pacing::default();
        let smooth = Summary::default();
        let late = Summary {
            slowest: Some((30.0, Parts::default())),
            ..Summary::default()
        };
        let told: Vec<usize> = (0..40).filter(|_| pacing.tells(&smooth, 2.8)).collect();
        assert_eq!(told, [0, 16, 32]);
        assert!(pacing.tells(&late, 2.8) && pacing.tells(&late, 2.8));
        assert_eq!((0..20).filter(|_| pacing.tells(&smooth, 2.8)).count(), 1);
    }

    #[test]
    fn a_run_sums_its_frames_and_keeps_the_slowest() {
        let mut pacing = Pacing::default();
        pacing.moved();
        pacing.moved();
        pacing.message(0.5, "CursorMoved");
        pacing.message(4.0, "Focused");
        pacing.command(1.0, "Player::Sync", true);
        pacing.command(0.2, "Cue", false);
        let first = pacing.begin(3.0, 0.1);
        assert_eq!((first.messages, first.moves), (4.5, 2));
        assert_eq!(pacing.begin(0.0, 0.0).moves, 0, "taken by the draw");
        let mut run = None;
        for i in 0..FRAMES {
            let (interval, p) = if i == 7 {
                (40.0, parts(35.0))
            } else {
                (2.78, parts(0.1))
            };
            assert!(run.is_none());
            run = pacing.frame(Some(interval), p, i % 6 == 0);
        }
        let run = run.expect("a run every 240 frames");
        assert_eq!(run.frames, FRAMES);
        assert_eq!((run.p50_ms, run.max_ms), (2.78, 40.0));
        assert_eq!((run.moves, run.videos, run.players), (2, 40, 1));
        assert_eq!(run.slowest, Some((40.0, parts(35.0))));
        assert_eq!(run.message, Some((4.0, "Focused".to_owned())));
        assert_eq!(run.command, Some((1.0, "Player::Sync".to_owned())));
        assert_eq!(run.late(2.78), run.slowest);
        assert_eq!(run.late(25.0), None, "on time at 40 Hz");
        // The next run starts empty.
        for _ in 0..FRAMES - 1 {
            assert!(pacing.frame(Some(2.78), parts(0.1), false).is_none());
        }
        let next = pacing.frame(Some(2.78), parts(0.1), false).expect("a run");
        assert_eq!((next.moves, next.players, &next.message), (0, 0, &None));
        assert_eq!(next.late(2.78), None);
    }

    /// The GPU's times come back a few frames late, each under its frame's number:
    /// the slowest frame gets its own and that of the frame it waited for.
    #[test]
    fn the_slowest_frame_says_how_long_the_gpu_took() {
        let mut pacing = Pacing::default();
        let gpu = |frame: u64| match frame {
            99 => 31.0,
            100 => 0.5,
            _ => 0.25,
        };
        let mut run = None;
        for frame in 1..=FRAMES as u64 {
            let timed = Parts {
                timed: frame,
                ..Parts::default()
            };
            let interval = if frame == 100 { 35.0 } else { 2.78 };
            run = pacing.frame(Some(interval), timed, false);
            if let Some(back) = frame.checked_sub(3).filter(|back| *back > 0) {
                pacing.gpu(back, gpu(back));
            }
        }
        let run = run.expect("a run");
        assert_eq!((run.gpu_p99_ms, run.gpu_max_ms), (0.25, 31.0));
        let (_, slowest) = run.slowest.expect("one");
        assert_eq!((slowest.gpu_before, slowest.gpu), (Some(31.0), Some(0.5)));
        // One never timed says nothing, and neither does a run without any.
        for _ in 0..FRAMES - 1 {
            pacing.frame(Some(2.78), parts(1.0), false);
        }
        let run = pacing.frame(Some(9.0), parts(1.0), false).expect("a run");
        let (_, slowest) = run.slowest.expect("one");
        assert_eq!((slowest.gpu_before, slowest.gpu), (None, None));
    }

    /// One begun and done between two frames counts in the frame it held up.
    #[test]
    fn a_strip_counts_in_each_frame_it_was_read_in() {
        let mut pacing = Pacing::default();
        let frames = [
            (0, 0),
            (1, 0),
            (1, 0),
            (2, 1),
            (2, 2),
            (2, 2),
            (4, 3),
            (4, 4),
        ];
        let under_way = frames.map(|counted| pacing.strips(counted));
        assert_eq!(under_way, [0, 1, 1, 2, 1, 0, 2, 1]);
    }

    /// A decoder that panics ends its strip all the same, or every late frame after
    /// it would be laid beside a strip that is not there.
    #[test]
    fn a_strip_whose_reading_panics_has_ended() {
        let strips = Arc::new(Strips::default());
        let counts = Arc::clone(&strips);
        let read = std::thread::spawn(move || {
            let (strip, _reading) = counts.begin();
            assert_eq!(counts.counted(), (1, 0));
            assert!(strip > 1, "the decoder's");
        });
        assert!(read.join().is_err());
        assert_eq!(strips.counted(), (1, 1));
        drop(strips.begin());
        assert_eq!(strips.counted(), (2, 2));
    }

    #[test]
    fn frames_not_animating_are_not_summed() {
        let mut pacing = Pacing::default();
        for _ in 0..FRAMES * 2 {
            assert!(pacing.frame(None, parts(1.0), true).is_none());
        }
    }

    #[test]
    fn a_variant_is_named_without_what_it_carries() {
        #[derive(Debug)]
        #[expect(dead_code, reason = "only formatted")]
        enum Kind {
            Unit,
            Tuple(Vec<u8>),
            Fields { long: String },
        }
        assert_eq!(variant(&Kind::Unit), "Unit");
        assert_eq!(variant(&Kind::Tuple(vec![1; 1000])), "Tuple");
        assert_eq!(
            variant(&Kind::Fields {
                long: "x".repeat(1000)
            }),
            "Fields"
        );
    }
}
