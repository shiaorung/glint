//! Whether a redraw reaches the GPU, and what follows when it cannot.
//!
//! The shell keeps the scene it presented last. A redraw whose scene equals it, with
//! nothing animating, changes nothing on screen and is not drawn. A video frame is
//! the exception: the player hands each new frame under the same picture key, so a
//! scene that names it stays equal while its pixels are new.
//!
//! A GPU can go while the window is open: its driver is updated or reset, or it is
//! switched off or unplugged. What was made on it is let go and made again on the
//! next one, at the pace [`Retries`] keeps.

use std::time::{Duration, Instant};

use glint_core::clock::Timestamp;
use glint_ui::scene::Scene;

/// Whether the frame presented last, `shown`, still stands for `scene`: the two are
/// equal, nothing is animating, and no new video frame was handed under a picture
/// key since (`new_video`).
pub fn stands(shown: Option<&Scene>, scene: &Scene, animating: bool, new_video: bool) -> bool {
    !animating && !new_video && shown == Some(scene)
}

/// What the window's next texture came to, and so what the window does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    /// Draw into it.
    Draw,
    /// Set the surface up again and draw anew.
    Configure,
    /// None came in time: draw a little later.
    Later,
    /// None will come: let the GPU go and open it again.
    Reopen,
}

/// What follows `texture`. Each answer leads to a frame, now or soon: one that led
/// to nothing would leave the last picture on screen for good.
pub fn after(texture: &wgpu::CurrentSurfaceTexture) -> Next {
    use wgpu::CurrentSurfaceTexture as Texture;
    match texture {
        Texture::Success(_) | Texture::Suboptimal(_) => Next::Draw,
        Texture::Outdated => Next::Configure,
        Texture::Timeout | Texture::Occluded => Next::Later,
        // A GPU that is gone answers `Validation`, never `Lost`.
        Texture::Lost | Texture::Validation => Next::Reopen,
    }
}

/// Whether a frame due at `tick` is on its way at `now`, so nothing need ask for one.
/// One whose time is past without it will not come by itself: while the window is
/// moved or sized Windows runs a loop of its own, and the window's timers stand still.
pub fn on_its_way(tick: Option<Instant>, now: Instant) -> bool {
    tick.is_some_and(|due| due > now)
}

/// Paces the frames nothing a hand started asks for: the meters', the sky's.
#[derive(Clone, Copy, Debug, Default)]
pub struct Beat {
    due: Option<Instant>,
}

impl Beat {
    /// When the next frame is due, after one drawn or found standing at `now`: `fps`
    /// a second, on a display that draws every `interval`. They come whole refreshes
    /// apart, always as many, so what moves moves evenly; and they keep their beat
    /// whatever a frame takes, and whatever else is drawn between two. `None`: at the
    /// very next refresh, where the present that was just made waited for the display
    /// (`paced`): that keeps step with it better than any timer.
    pub fn next(
        &mut self,
        fps: f64,
        interval: Duration,
        paced: bool,
        now: Instant,
    ) -> Option<Instant> {
        let refreshes = (1.0 / (fps * interval.as_secs_f64())).round().max(1.0) as u32;
        let every = interval * refreshes;
        self.due = match self.due {
            _ if refreshes == 1 && paced => None,
            // Drawn for something else: the next is still to come.
            Some(due) if due > now => Some(due.min(now + every)),
            Some(due) if due + every > now => Some(due + every),
            _ => Some(now + every),
        };
        self.due
    }
}

/// Sooner after the present before than this, or than half the display's interval, a
/// present waited for no display: none draws five hundred times a second.
const QUICK: Duration = Duration::from_millis(2);
/// So many in a row are no catching up after a late frame, which is one or two.
const QUICK_FRAMES: u32 = 8;

/// Notices presents that do not wait for the display. Each waits as a rule, and so
/// paces what moves; with the PC locked or the display off Windows takes them at
/// once, and a clip left playing was drawn as fast as a core can.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Paced {
    quick: u32,
    /// The window itself waited before the last frame.
    waited: bool,
}

impl Paced {
    /// A frame was presented, `since` after the one before, on a display that draws
    /// every `interval`. True when the window waits that long itself before the
    /// next. The frame after such a wait is drawn at once, to see whether presents
    /// wait again.
    pub fn presented(&mut self, since: Duration, interval: Duration) -> bool {
        let quick = since < QUICK.min(interval / 2);
        if quick {
            self.quick = (self.quick + 1).min(QUICK_FRAMES);
        } else if !self.waited {
            self.quick = 0;
        }
        self.waited = quick && self.quick == QUICK_FRAMES;
        self.waited
    }
}

/// The wait after the first try that failed; each after it waits twice as long.
const FIRST_WAIT: Duration = Duration::from_secs(1);
/// The longest wait between two tries: a driver's update takes a minute or so, and
/// the window is back soon after it.
const LONGEST_WAIT: Duration = Duration::from_secs(8);
/// A GPU that has drawn this long was well again: when it goes, that is a new loss.
const WELL: Duration = Duration::from_secs(60);
/// How long only a drawing program (no GPU) is turned down while a GPU is waited
/// for: while a driver is being replaced, Windows offers nothing else.
const SOFTWARE_AFTER: Duration = Duration::from_secs(30);

/// When the GPU is opened again after it failed: at once, then after waits that
/// grow, so one that fails each time is not opened over and over.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Retries {
    /// The last try, and how many there were in a row.
    last: Option<(Timestamp, u32)>,
    /// When this run of tries began.
    since: Timestamp,
    /// What drew last is a drawing program: there was no GPU.
    software: bool,
}

impl Retries {
    /// None yet: the window draws on a GPU, or on a drawing program.
    pub fn drawing_on(software: bool) -> Self {
        Self {
            software,
            ..Self::default()
        }
    }

    /// It failed, or could not be opened, at `now`: how long until the next try.
    pub fn wait(&self, now: Timestamp) -> Duration {
        match self.last {
            Some((at, tries)) if now.saturating_since(at) < WELL => {
                let wait = FIRST_WAIT * 2u32.saturating_pow(tries.saturating_sub(1).min(8));
                (at + wait.min(LONGEST_WAIT)).saturating_since(now)
            }
            _ => Duration::ZERO,
        }
    }

    /// It is tried at `now`. True for the first try of a run.
    pub fn tried(&mut self, now: Timestamp) -> bool {
        let tries = match self.last {
            Some((at, tries)) if now.saturating_since(at) < WELL => tries + 1,
            _ => 1,
        };
        if tries == 1 {
            self.since = now;
        }
        self.last = Some((now, tries));
        tries == 1
    }

    /// Whether what was opened at `now` is drawn with from here on: a GPU always, a
    /// drawing program (`software`) when that is what drew before, or once a GPU was
    /// waited for long enough.
    pub fn takes(&mut self, software: bool, now: Timestamp) -> bool {
        let waited = now.saturating_since(self.since) >= SOFTWARE_AFTER;
        let taken = !software || self.software || waited;
        if taken {
            self.software = software;
        }
        taken
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(ms: u64) -> Timestamp {
        Timestamp::from_nanos(ms * 1_000_000)
    }

    /// The window froze for good on an answer that led to nothing.
    #[test]
    fn every_answer_of_the_surface_leads_to_a_frame() {
        use wgpu::CurrentSurfaceTexture as Texture;
        assert_eq!(after(&Texture::Outdated), Next::Configure);
        assert_eq!(after(&Texture::Timeout), Next::Later);
        assert_eq!(after(&Texture::Occluded), Next::Later);
        assert_eq!(after(&Texture::Lost), Next::Reopen);
        assert_eq!(after(&Texture::Validation), Next::Reopen);
    }

    /// The meters' next frame was due while the window is dragged: the level that comes
    /// then asks for it.
    #[test]
    fn a_frame_whose_time_is_past_is_not_on_its_way() {
        let now = Instant::now();
        let soon = Duration::from_millis(5);
        assert!(on_its_way(Some(now + soon), now));
        assert!(!on_its_way(Some(now), now + soon));
        assert!(!on_its_way(None, now));
    }

    /// Studio's meters at 60 frames a second, for a second, with nothing else moving:
    /// the refreshes each frame showed at, where a frame takes 2 ms and a timer is a
    /// little late.
    fn quiet(hz: u32) -> Vec<u32> {
        let interval = Duration::from_secs(1) / hz;
        let start = Instant::now();
        let (mut beat, mut now, mut shown) = (Beat::default(), start, Vec::new());
        loop {
            let done = now + Duration::from_millis(2);
            let refresh = (done - start).div_duration_f64(interval) as u32 + 1;
            if refresh > hz {
                return shown;
            }
            shown.push(refresh);
            now = match beat.next(60.0, interval, true, done) {
                None => start + interval * refresh,
                Some(due) => due.max(done) + Duration::from_micros(150),
            };
        }
    }

    #[test]
    fn the_meters_move_evenly_on_every_display() {
        assert_eq!(quiet(60), Vec::from_iter(1..=60), "every refresh");
        for (hz, apart) in [(75, 1), (120, 2), (144, 2), (165, 3), (240, 4), (360, 6)] {
            let shown = quiet(hz);
            let uneven = shown.windows(2).filter(|w| w[1] - w[0] != apart).count();
            // The timer's own lateness slips a refresh now and then, no more.
            assert!(uneven <= 3, "{hz} Hz: {uneven} of {}", shown.len());
        }
    }

    /// A status four times a second, or a preview, draws between two of them: their
    /// beat stays. Locked, or with nothing new to show, no present waits: the timer
    /// paces them at a display of 60 Hz too.
    #[test]
    fn what_is_drawn_between_two_beats_moves_neither() {
        let interval = Duration::from_secs(1) / 240;
        let now = Instant::now();
        let mut beat = Beat::default();
        let due = beat.next(60.0, interval, true, now).expect("a timer");
        let between = now + interval;
        assert_eq!(beat.next(60.0, interval, true, between), Some(due));
        let after = beat.next(60.0, interval, true, due + interval / 8);
        assert_eq!(after, Some(due + interval * 4));
        // Slower things waited on, the meters begin: at their own pace at once.
        let mut sky = Beat::default();
        sky.next(4.0, interval, true, now);
        assert_eq!(
            sky.next(60.0, interval, true, now),
            Some(now + interval * 4)
        );
        // Held up for long, it starts anew rather than catch up.
        let late = now + Duration::from_secs(3);
        assert_eq!(
            beat.next(60.0, interval, true, late),
            Some(late + interval * 4)
        );
        let slow = Duration::from_secs(1) / 60;
        assert_eq!(beat.next(60.0, slow, true, late), None);
        assert_eq!(beat.next(60.0, slow, false, late), Some(late + slow));
    }

    /// How many frames a second of motion draws when each takes `draw` and is
    /// presented as `present` says, given when it is.
    fn drawn(paced: &mut Paced, hz: u32, present: impl Fn(Duration) -> Duration) -> u32 {
        let interval = Duration::from_secs(1) / hz;
        let (mut now, mut before, mut frames) = (Duration::ZERO, Duration::ZERO, 0);
        while now < Duration::from_secs(1) {
            now = present(now + Duration::from_micros(400));
            frames += 1;
            if paced.presented(now - before, interval) {
                before = now;
                now += interval;
            } else {
                before = now;
            }
        }
        frames
    }

    /// Locked, or its display off, Windows takes each present at once.
    #[test]
    fn a_window_whose_presents_do_not_wait_paces_itself() {
        let mut paced = Paced::default();
        for hz in [60, 144, 360] {
            let frames = drawn(&mut paced, hz, |at| at);
            assert!(frames <= 2 * hz + 20, "{frames} frames at {hz} Hz");
        }
    }

    #[test]
    fn a_window_whose_presents_wait_is_left_to_them() {
        for hz in [60u32, 144, 360] {
            let interval = Duration::from_secs(1) / hz;
            let next_refresh = |at: Duration| interval * (at.div_duration_f64(interval) as u32 + 1);
            let mut paced = Paced::default();
            let frames = drawn(&mut paced, hz, next_refresh);
            assert!(frames >= hz - 1, "{frames} frames at {hz} Hz");
            // A late frame is caught up with, not waited after.
            assert!(!paced.presented(interval * 5, interval));
            assert!(!paced.presented(Duration::from_micros(300), interval));
            assert!(!paced.presented(interval, interval));
            // Unlocked again: every refresh is drawn from the second frame on.
            drawn(&mut paced, hz, |at| at);
            let frames = drawn(&mut paced, hz, next_refresh);
            assert!(frames >= hz - 3, "{frames} frames at {hz} Hz, back");
        }
    }

    #[test]
    fn a_lost_gpu_is_opened_at_once_then_at_longer_and_longer_waits() {
        let mut retries = Retries::default();
        let mut now = at(90_000);
        let mut waits = Vec::new();
        for _ in 0..6 {
            let wait = retries.wait(now);
            waits.push(wait.as_secs());
            now = now + wait;
            retries.tried(now);
        }
        assert_eq!(waits, [0, 1, 2, 4, 8, 8]);
        // Back, and well for a minute: the next loss is a new one.
        now = now + WELL;
        assert_eq!(retries.wait(now), Duration::ZERO);
        assert!(retries.tried(now));
        // Opened, and gone again at once: not opened in a loop.
        now = now + Duration::from_millis(5);
        assert_eq!(retries.wait(now).as_millis(), 995);
        assert!(!retries.tried(now + retries.wait(now)));
    }

    /// While a driver is replaced Windows offers only its drawing program: the
    /// window waits for the GPU rather than stay on it.
    #[test]
    fn a_window_that_drew_on_a_gpu_waits_for_one() {
        let mut retries = Retries::drawing_on(false);
        retries.tried(at(5_000));
        assert!(!retries.takes(true, at(5_000)));
        assert!(!retries.takes(true, at(20_000)));
        assert!(retries.takes(false, at(21_000)), "a GPU");
        assert!(!retries.takes(true, at(34_000)));
        assert!(retries.takes(true, at(35_000)), "there is none");
        let mut never = Retries::drawing_on(true);
        never.tried(at(5_000));
        assert!(never.takes(true, at(5_000)), "there never was one");
    }
}
