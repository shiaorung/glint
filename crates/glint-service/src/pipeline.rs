//! Capture, encode, buffer: the loop that runs while a game is
//! armed. Generic over the source and encoder, so the same code runs on Windows with
//! Graphics Capture and AMF, and anywhere with the synthetic source and the software
//! encoder.
//!
//! Frames are encoded at a constant rate. Each tick takes the newest captured frame,
//! or repeats the last one when the game drew nothing new, so the clip's timing is
//! always the wall clock's.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::task::Poll;
use std::thread::JoinHandle;
use std::time::Duration;

use glint_capture::{CaptureError, CaptureSource, Frame, Reading, THUMBNAIL, WHOLE, waited};
use glint_core::clock::{Clock, FakeClock, Timestamp};
use glint_core::media::{Bgra, Packet};
use glint_core::ring::RingBuffer;
use glint_core::sidecar::Game;
use glint_encode::{EncodeError, Encoder};

pub use crate::logic::news::{PipelineError, PipelineEvent, STALL_AFTER};

impl From<CaptureError> for PipelineError {
    fn from(error: CaptureError) -> Self {
        match error {
            CaptureError::Closed => PipelineError::TargetClosed,
            CaptureError::Failed(message) => PipelineError::Capture(message),
            // Not the window's fault: another way to capture it would fail too.
            CaptureError::Graphics(message) => PipelineError::Start(message),
        }
    }
}

impl From<EncodeError> for PipelineError {
    fn from(error: EncodeError) -> Self {
        PipelineError::Encode(error.to_string())
    }
}

/// One running capture-and-encode loop.
pub struct Pipeline<C, E>
where
    C: CaptureSource,
    E: Encoder<Image = C::Image>,
{
    capture: C,
    encoder: E,
    ring: Arc<Mutex<RingBuffer>>,
    /// The clock saves are pressed on: each packet's arrival in the buffer is stamped
    /// on it, so a save handled late still ends at its press.
    arrival: Arc<dyn Clock>,
    last: Option<Frame<C::Image>>,
    encoded: u64,
    /// Frames since the last keyframe asked for, that one included.
    in_group: u64,
    /// The time of the newest frame encoded.
    last_encoded: Option<Timestamp>,
    /// The time of the last tick.
    last_tick: Option<Timestamp>,
    /// The tick that took the newest new frame; before any, the first tick, so a
    /// source that never sends a frame that fits reads as stalled too.
    last_new_frame: Option<Timestamp>,
    stalled: bool,
    /// Thumbnails asked of the card and not here yet, with who wants each.
    readings: Vec<(Sender<Bgra>, Reading)>,
}

/// The most thumbnails on their way at once: a few asks' worth for a scene showing
/// several displays and windows.
const READINGS: usize = 32;

/// What one tick did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tick {
    /// A frame was encoded.
    pub encoded: bool,
    /// The frame was new since the last tick (not a repeat).
    pub fresh: bool,
    /// Stall state changed to this.
    pub stall_changed: Option<bool>,
}

impl<C, E> Pipeline<C, E>
where
    C: CaptureSource,
    E: Encoder<Image = C::Image>,
{
    /// Joins a source and an encoder and points the buffer at the encoder's stream,
    /// its packets marked as `game`'s and their arrival stamped on
    /// `arrival`, the clock saves are pressed on. Returns the pipeline and
    /// whether the buffer was cleared for a new stream.
    pub fn new(
        capture: C,
        encoder: E,
        ring: Arc<Mutex<RingBuffer>>,
        game: Game,
        arrival: Arc<dyn Clock>,
    ) -> (Self, bool) {
        let cleared = ring
            .lock()
            .map(|mut ring| {
                ring.from_game(game);
                ring.begin(encoder.stream())
            })
            .unwrap_or(false);
        (
            Self {
                capture,
                encoder,
                ring,
                arrival,
                last: None,
                encoded: 0,
                in_group: 0,
                last_encoded: None,
                last_tick: None,
                last_new_frame: None,
                stalled: false,
                readings: Vec::new(),
            },
            cleared,
        )
    }

    /// The encoder, for its description and settings.
    pub fn encoder(&self) -> &E {
        &self.encoder
    }

    /// The source, for its description.
    pub fn capture(&self) -> &C {
        &self.capture
    }

    /// Frames encoded so far.
    pub fn encoded(&self) -> u64 {
        self.encoded
    }

    /// One frame at `time`: take the newest capture (or repeat the last), encode it,
    /// move finished packets into the buffer. Every `gop_frames`-th frame is a
    /// keyframe, and so is the first after a break as long as a group.
    pub fn tick(&mut self, time: Timestamp) -> Result<Tick, PipelineError> {
        let mut tick = self.take(time)?;
        self.encode(time, &mut tick)?;
        Ok(tick)
    }

    /// The first half of a tick: takes the newest frame (composed) and judges a
    /// stall. Timed apart from [`Self::encode`] for the readout.
    pub fn take(&mut self, time: Timestamp) -> Result<Tick, PipelineError> {
        let mut tick = Tick::default();
        // The compositor draws every frame at the encoder's size, whatever the
        // window's. A frame of another size is never encoded and never
        // stops capture: the last one repeats, and a source sending only such
        // frames reads as stalled, from the first tick on.
        if let Some(frame) = self.capture.latest()?.filter(|f| self.fits(f)) {
            // A frame recomposited for the camera or a scene change carries the game
            // frame's own time: new to encode, but not new game content.
            let content = self.last.as_ref().is_none_or(|last| frame.time > last.time);
            self.last = Some(frame);
            if content {
                self.last_new_frame = Some(time);
                tick.fresh = true;
            }
        }
        // A break in the ticks themselves (the PC slept) says nothing of the source:
        // it has as long as ever to send a frame.
        let slept = self
            .last_tick
            .replace(time)
            .is_some_and(|last| time.saturating_since(last) >= STALL_AFTER);
        if slept && !self.stalled {
            self.last_new_frame = Some(time);
        }
        let since = *self.last_new_frame.get_or_insert(time);
        let stalled = time.saturating_since(since) >= STALL_AFTER;
        if stalled != self.stalled {
            self.stalled = stalled;
            tick.stall_changed = Some(stalled);
        }
        Ok(tick)
    }

    /// Whether `frame` is the size the encoder takes (an odd side is cut to even).
    fn fits(&self, frame: &Frame<C::Image>) -> bool {
        let settings = self.encoder.settings();
        (frame.width & !1, frame.height & !1) == (settings.width, settings.height)
    }

    /// The second half of a tick: encodes the frame taken (if any yet) at `time`.
    pub fn encode(&mut self, time: Timestamp, tick: &mut Tick) -> Result<(), PipelineError> {
        let Some(frame) = &self.last else {
            return Ok(()); // nothing captured yet
        };
        let settings = self.encoder.settings();
        let gop = u64::from(settings.gop_frames.max(1));
        // A group never holds a break of its own length (the PC slept, the GPU hung):
        // a clip starts on a keyframe, so it would start before the break.
        let length = Duration::from_secs(gop) / settings.fps.max(1);
        let broken = self
            .last_encoded
            .is_some_and(|last| time.saturating_since(last) > length);
        if broken || self.in_group == gop {
            self.in_group = 0;
        }
        let keyframe = self.in_group == 0;
        self.encoder.encode(&frame.image, time, keyframe)?;
        self.encoded += 1;
        self.in_group += 1;
        self.last_encoded = Some(time);
        tick.encoded = true;
        self.drain()
    }

    fn drain(&mut self) -> Result<(), PipelineError> {
        while let Some(packet) = self.encoder.receive()? {
            self.store([packet]);
        }
        Ok(())
    }

    /// Moves finished `packets` into the buffer, arrived now.
    fn store(&self, packets: impl IntoIterator<Item = Packet>) {
        let arrived = self.arrival.now();
        if let Ok(mut ring) = self.ring.lock() {
            for packet in packets {
                ring.push_at(packet, arrived);
            }
        }
    }

    /// Asks for the thumbnails wanted, of the newest frame, and answers with those
    /// that came since: a picture the card is still making is never waited for, as a
    /// frame may be due.
    fn serve_previews(&mut self, requests: &Receiver<(PreviewKind, Sender<Bgra>)>) {
        while let Ok((kind, reply)) = requests.try_recv() {
            let reading = match kind {
                PreviewKind::Output => self
                    .last
                    .as_ref()
                    .and_then(|frame| self.capture.thumbnail(&frame.image, THUMBNAIL)),
                PreviewKind::Game => self.capture.source_thumbnail(THUMBNAIL),
                PreviewKind::Whole => self.capture.source_thumbnail(WHOLE),
                PreviewKind::Capture(key) => self.capture.capture_thumbnail(&key),
            };
            self.readings.extend(reading.map(|r| (reply, r)));
        }
        // Whoever asked has long given up on the oldest of so many.
        let over = self.readings.len().saturating_sub(READINGS);
        self.readings.drain(..over);
        self.readings
            .retain_mut(|(reply, reading)| match reading() {
                Poll::Pending => true,
                Poll::Ready(image) => {
                    if let Some(image) = image {
                        let _ = reply.send(image);
                    }
                    false
                }
            });
    }

    /// Finishes the encoder so the last frames reach the buffer.
    pub fn finish(&mut self) -> Result<(), PipelineError> {
        let packets = self.encoder.flush()?;
        self.store(packets);
        Ok(())
    }
}

/// How a pipeline thread keeps time.
#[derive(Clone)]
pub enum Pace {
    /// One frame every `1/fps` on a real clock.
    RealTime(Arc<dyn Clock>),
    /// As fast as frames encode, on a fake clock moved one frame per tick, for
    /// `frames` frames. Used by the self-test to fill a buffer in seconds.
    Fast {
        /// The clock to advance.
        clock: FakeClock,
        /// How many frames to produce.
        frames: u64,
    },
}

/// Which picture a preview asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PreviewKind {
    /// The frame as encoded, the scene over the game: clip thumbnails.
    Output,
    /// The game alone, before the scene is drawn: Studio's background.
    Game,
    /// The game alone at its own size: a screenshot.
    Whole,
    /// A display or window the scene shows, by its capture key.
    Capture(String),
}

/// A running pipeline thread.
pub struct PipelineHandle {
    id: u64,
    stop: Arc<AtomicBool>,
    previews: Mutex<Sender<(PreviewKind, Sender<Bgra>)>>,
    /// A thumbnail of the last frame, kept when the pipeline ends.
    last: Arc<Mutex<Option<Bgra>>>,
    thread: Option<JoinHandle<()>>,
}

impl PipelineHandle {
    /// Which pipeline this is; events carry the same id, so a restarted pipeline's
    /// late events from its predecessor can be told apart.
    pub fn id(&self) -> u64 {
        self.id
    }

    /// A CPU copy of the newest frame: asked of the running pipeline (answered
    /// within a frame or two), or the one it kept when it ended.
    pub fn preview(&self) -> Option<Receiver<Bgra>> {
        if let Some(rx) = self.ask(PreviewKind::Output) {
            return Some(rx);
        }
        let kept = self.last.lock().ok().and_then(|l| l.clone())?;
        let (tx, rx) = mpsc::channel();
        let _ = tx.send(kept);
        Some(rx)
    }

    /// A CPU copy of the game's newest frame without the scene, from the running
    /// pipeline; `None` when it has stopped.
    pub fn game_preview(&self) -> Option<Receiver<Bgra>> {
        self.ask(PreviewKind::Game)
    }

    /// Like [`Self::game_preview`], at the game's own size.
    pub fn game_picture(&self) -> Option<Receiver<Bgra>> {
        self.ask(PreviewKind::Whole)
    }

    /// A CPU copy of a shown display's or window's newest frame, by its capture key,
    /// from the running pipeline; `None` when it has stopped.
    pub fn capture_preview(&self, key: &str) -> Option<Receiver<Bgra>> {
        self.ask(PreviewKind::Capture(key.to_owned()))
    }

    fn ask(&self, kind: PreviewKind) -> Option<Receiver<Bgra>> {
        let (tx, rx) = mpsc::channel();
        let running = self.thread.as_ref().is_some_and(|t| !t.is_finished());
        let asked = running
            && self
                .previews
                .lock()
                .ok()
                .is_some_and(|p| p.send((kind, tx)).is_ok());
        asked.then_some(rx)
    }

    /// Asks the thread to stop after the current frame, flush, and exit; waits for it.
    /// Returns the thumbnail of its last frame, if it kept one.
    pub fn stop(mut self) -> Option<Bgra> {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        self.last.lock().ok().and_then(|mut l| l.take())
    }
}

impl Drop for PipelineHandle {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

/// The tick to go on with when `behind` frame times have passed and `next` is due, and
/// how many frames were dropped on the way. Late by more than a frame, the missed ticks
/// are skipped instead of bursting to catch up, and count as dropped; but nobody missed
/// what a break as long as a stall held (the PC slept).
fn catch_up(next: u64, behind: u64, fps: u64) -> (u64, u64) {
    let missed = behind.saturating_sub(next + 1);
    if missed == 0 {
        return (next, 0);
    }
    let slept = missed >= fps * STALL_AFTER.as_secs();
    (behind, if slept { 0 } else { missed })
}

/// Runs a worker thread's `work`, a panic in it an error like any other, which `wrap`
/// makes of its message: the machine knows a thread only by its last word, so one that
/// ended without it would read as recording for good.
pub(crate) fn caught<T, E>(
    work: impl FnOnce() -> Result<T, E>,
    wrap: impl FnOnce(String) -> E,
) -> Result<T, E> {
    crate::worker::caught(work).unwrap_or_else(|why| Err(wrap(format!("panicked: {why}"))))
}

/// Starts a pipeline thread. `build` runs on the new thread (GPU and capture objects
/// are created where they are used); `events` receives `(id, event)`.
pub fn spawn<C, E, F>(
    id: u64,
    pace: Pace,
    build: F,
    events: impl Fn(u64, PipelineEvent) + Send + 'static,
) -> PipelineHandle
where
    C: CaptureSource + 'static,
    E: Encoder<Image = C::Image> + 'static,
    F: FnOnce() -> Result<(Pipeline<C, E>, bool), PipelineError> + Send + 'static,
{
    let stop = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&stop);
    let (previews, requests) = mpsc::channel::<(PreviewKind, Sender<Bgra>)>();
    let last = Arc::new(Mutex::new(None));
    let keep = Arc::clone(&last);
    let thread = std::thread::Builder::new()
        .name(format!("glint-pipeline-{id}"))
        .spawn(move || {
            let work = || {
                let (mut pipeline, cleared) = build()?;
                let encoder = pipeline.encoder();
                events(
                    id,
                    PipelineEvent::Started {
                        stream: encoder.stream(),
                        backend: encoder.backend(),
                        settings: encoder.settings(),
                        buffer_cleared: cleared,
                    },
                );
                let result = run(&mut pipeline, &pace, &flag, &requests, &|e| events(id, e));
                // Clips saved after the game closed still get a thumbnail.
                let image = pipeline
                    .last
                    .as_ref()
                    .and_then(|frame| pipeline.capture.thumbnail(&frame.image, THUMBNAIL))
                    .and_then(waited);
                if let Ok(mut slot) = keep.lock() {
                    *slot = image;
                }
                let finished = pipeline.finish();
                result.and(finished)
            };
            let result = caught(work, PipelineError::Start);
            events(id, PipelineEvent::Stopped(result));
        });
    let thread = match thread {
        Ok(thread) => Some(thread),
        Err(error) => {
            tracing::error!(%error, "pipeline thread did not start");
            None
        }
    };
    PipelineHandle {
        id,
        stop,
        previews: Mutex::new(previews),
        last,
        thread,
    }
}

fn run<C, E>(
    pipeline: &mut Pipeline<C, E>,
    pace: &Pace,
    stop: &AtomicBool,
    previews: &Receiver<(PreviewKind, Sender<Bgra>)>,
    events: &dyn Fn(PipelineEvent),
) -> Result<(), PipelineError>
where
    C: CaptureSource,
    E: Encoder<Image = C::Image>,
{
    let fps = u64::from(pipeline.encoder().settings().fps.max(1));
    let frame_time = |n: u64| Duration::from_nanos(n * 1_000_000_000 / fps);
    let progress_every = fps * 5;
    match pace {
        Pace::RealTime(clock) => {
            let start = clock.now();
            let mut n = 0u64;
            let mut dropped = 0u64;
            // Time taking and encoding frames over the last second's frames, for
            // the System tab.
            let (mut taking, mut encoding, mut busy_frames) =
                (Duration::ZERO, Duration::ZERO, 0u64);
            while !stop.load(Ordering::SeqCst) {
                let due = start + frame_time(n);
                let now = clock.now();
                if now < due {
                    std::thread::sleep(due - now);
                    continue;
                }
                let behind = u64::try_from(
                    (now.saturating_since(start).as_nanos() * u128::from(fps)) / 1_000_000_000,
                )
                .unwrap_or(n);
                let (next, missed) = catch_up(n, behind, fps);
                if next != n && missed == 0 {
                    tracing::info!(held = ?frame_time(next - n), "capture goes on after a break");
                }
                n = next;
                dropped += missed;
                let time = start + frame_time(n);
                let began = clock.now();
                let mut tick = pipeline.take(time)?;
                let taken = clock.now();
                pipeline.encode(time, &mut tick)?;
                taking += taken.saturating_since(began);
                encoding += clock.now().saturating_since(taken);
                busy_frames += 1;
                if busy_frames >= fps {
                    events(PipelineEvent::Cost {
                        take: taking,
                        encode: encoding,
                        frames: busy_frames,
                    });
                    (taking, encoding, busy_frames) = (Duration::ZERO, Duration::ZERO, 0);
                }
                report(pipeline, tick, progress_every, dropped, events);
                pipeline.serve_previews(previews);
                n += 1;
            }
        }
        Pace::Fast { clock, frames } => {
            let start = clock.now();
            for n in 0..*frames {
                if stop.load(Ordering::SeqCst) {
                    break;
                }
                let due = start + frame_time(n);
                clock.set(due);
                let tick = pipeline.tick(due)?;
                report(pipeline, tick, progress_every, 0, events);
                pipeline.serve_previews(previews);
            }
        }
    }
    Ok(())
}

fn report<C, E>(
    pipeline: &Pipeline<C, E>,
    tick: Tick,
    every: u64,
    dropped: u64,
    events: &dyn Fn(PipelineEvent),
) where
    C: CaptureSource,
    E: Encoder<Image = C::Image>,
{
    if let Some(stalled) = tick.stall_changed {
        events(PipelineEvent::Stalled(stalled));
    }
    if tick.encoded && pipeline.encoded().is_multiple_of(every.max(1)) {
        events(PipelineEvent::Progress {
            frames: pipeline.encoded(),
            dropped,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Pace, Pipeline, PipelineError, PipelineEvent, PreviewKind, READINGS, STALL_AFTER, catch_up,
        spawn,
    };
    use glint_capture::synthetic::{Resizing, Synthetic, moments};
    use glint_capture::{CaptureError, CaptureSource, Frame, Reading, THUMBNAIL, waited};
    use glint_compose::cpu::CpuCompositor;
    use glint_compose::{Composed, Stage};
    use glint_core::clock::{Clock, FakeClock, Timestamp};
    use glint_core::media::{Bgra, Codec, RateControl};
    use glint_core::ring::{Limits, RingBuffer};
    use glint_core::scene::Source;
    use glint_core::sidecar::Game;
    use glint_encode::Settings;
    use glint_encode::software::SoftwareH264;
    use std::sync::{Arc, Mutex, mpsc};
    use std::task::Poll;
    use std::time::Duration;

    /// A source whose thumbnails take `asks` looks to come, as a card that is busy.
    struct Busy {
        inner: Synthetic,
        asks: u32,
    }

    impl CaptureSource for Busy {
        type Image = Bgra;

        fn describe(&self) -> String {
            self.inner.describe()
        }

        fn latest(&mut self) -> Result<Option<Frame<Bgra>>, CaptureError> {
            self.inner.latest()
        }

        fn thumbnail(&mut self, image: &Bgra, _least: (u32, u32)) -> Option<Reading> {
            let (mut left, mut image) = (self.asks, Some(image.clone()));
            Some(Box::new(move || {
                left = left.saturating_sub(1);
                if left > 0 {
                    return Poll::Pending;
                }
                Poll::Ready(image.take())
            }))
        }
    }

    /// Studio's pictures come from the card a frame or two after they are asked for:
    /// the recording never waits for them, and none asked for in vain pile up.
    #[test]
    fn a_thumbnail_the_card_is_still_making_holds_nothing_up() {
        let clock = FakeClock::new();
        let (mut pipeline, _) = Pipeline::new(
            Busy {
                inner: Synthetic::new(64, 32, Arc::new(clock.clone())),
                asks: 3,
            },
            SoftwareH264::new(settings(64, 32)).unwrap(),
            ring(),
            Game::default(),
            Arc::new(clock),
        );
        pipeline.tick(Timestamp::ZERO).unwrap();
        let (ask, asked) = mpsc::channel();
        let (reply, came) = mpsc::channel();
        ask.send((PreviewKind::Output, reply.clone())).unwrap();
        for look in 1..=3 {
            assert!(came.try_recv().is_err(), "look {look}");
            pipeline.serve_previews(&asked);
        }
        assert_eq!(came.try_recv().unwrap().width, 64);
        assert!(pipeline.readings.is_empty());
        for _ in 0..2 * READINGS {
            ask.send((PreviewKind::Output, reply.clone())).unwrap();
        }
        pipeline.serve_previews(&asked);
        assert_eq!(pipeline.readings.len(), READINGS);
        // The last one, as capture ends, is worth a moment.
        let image = pipeline.last.as_ref().unwrap().image.clone();
        let last = pipeline
            .capture
            .thumbnail(&image, THUMBNAIL)
            .and_then(waited);
        assert_eq!(last.unwrap().width, 64);
    }

    fn settings(width: u32, height: u32) -> Settings {
        Settings {
            codec: Codec::H264,
            rate_control: RateControl::Cqp,
            bitrate: 0,
            peak: 0,
            depth: None,
            color: glint_core::media::Color::default(),
            qp: 0,
            fps: 10,
            gop_frames: 10,
            width,
            height,
        }
    }

    fn ring() -> Arc<Mutex<RingBuffer>> {
        Arc::new(Mutex::new(RingBuffer::new(Limits {
            max_age: Duration::from_secs(60),
            max_bytes: usize::MAX,
        })))
    }

    /// A source that produces `fresh` frames, then nothing.
    struct Finite {
        inner: Synthetic,
        fresh: u32,
    }

    impl CaptureSource for Finite {
        type Image = Bgra;
        fn describe(&self) -> String {
            "finite".into()
        }
        fn latest(&mut self) -> Result<Option<Frame<Bgra>>, CaptureError> {
            if self.fresh == 0 {
                return Ok(None);
            }
            self.fresh -= 1;
            self.inner.latest()
        }
    }

    #[test]
    fn repeats_frames_keeps_cadence_and_reports_stalls() {
        let clock = FakeClock::new();
        let source = Finite {
            inner: Synthetic::new(64, 32, Arc::new(clock.clone())),
            fresh: 5,
        };
        let ring = ring();
        let (mut pipeline, _) = Pipeline::new(
            source,
            SoftwareH264::new(settings(64, 32)).unwrap(),
            Arc::clone(&ring),
            Game::default(),
            Arc::new(clock.clone()),
        );
        let mut stalls = Vec::new();
        for n in 0..60u64 {
            // Frames are stamped when captured, as real ones are.
            let now = Timestamp::from_nanos(n * 100_000_000);
            clock.set(now);
            let tick = pipeline.tick(now).unwrap();
            assert!(tick.encoded, "every tick encodes, fresh or repeated");
            if let Some(s) = tick.stall_changed {
                stalls.push((n, s));
            }
        }
        pipeline.finish().unwrap();
        // Last fresh frame at tick 4 (0.4 s); stalled 3 s later.
        let first_stall = 4 + STALL_AFTER.as_millis() as u64 / 100;
        assert_eq!(stalls, [(first_stall, true)]);
        let stats = ring.lock().unwrap().stats();
        assert_eq!(stats.packets, 60);
        assert_eq!(stats.gops, 6);
        assert_eq!(stats.span, Duration::from_secs(6));
    }

    /// The clock counts time asleep, so waking is a jump in the ticks. What came
    /// before it shares no group with what came after, or a clip saved soon after
    /// waking would open with a frame held all night.
    #[test]
    fn a_clip_saved_after_the_pc_slept_starts_after_it_woke() {
        let clock = FakeClock::new();
        let ring = ring();
        let (mut pipeline, _) = Pipeline::new(
            Finite {
                inner: Synthetic::new(64, 32, Arc::new(clock.clone())),
                fresh: 15,
            },
            SoftwareH264::new(settings(64, 32)).unwrap(),
            Arc::clone(&ring),
            Game::default(),
            Arc::new(clock.clone()),
        );
        let at = |n: u64| Timestamp::from_nanos(n * 100_000_000);
        let woke = 8 * 3600 * 10;
        let mut stalls = Vec::new();
        for n in (0..15).chain(woke..woke + 40) {
            clock.set(at(n));
            let tick = pipeline.tick(at(n)).unwrap();
            assert!(tick.encoded);
            stalls.extend(tick.stall_changed.map(|s| (n, s)));
            if n == woke + 4 {
                let clip = ring
                    .lock()
                    .unwrap()
                    .snapshot(Duration::from_secs(3))
                    .unwrap();
                assert!(clip.packets[0].keyframe);
                assert_eq!(clip.packets[0].time, at(woke), "not before the sleep");
                assert_eq!(clip.span, Duration::from_millis(500));
            }
        }
        // The keyframes go on a group apart from there.
        let ring = ring.lock().unwrap();
        let clip = ring.snapshot(Duration::from_secs(4)).unwrap();
        let keys: Vec<Timestamp> = clip
            .packets
            .iter()
            .filter(|p| p.keyframe)
            .map(|p| p.time)
            .collect();
        assert_eq!(keys, [0, 10, 20, 30].map(|n| at(woke + n)));
        // Nor is the source stalled on waking: it has the usual time to send a frame.
        let wait = STALL_AFTER.as_millis() as u64 / 100;
        assert_eq!(stalls, [(woke + wait, true)]);
    }

    #[test]
    fn missed_ticks_are_dropped_frames_and_a_night_asleep_is_not() {
        assert_eq!(catch_up(10, 10, 60), (10, 0), "on time");
        assert_eq!(catch_up(10, 11, 60), (10, 0), "a frame late: caught up");
        assert_eq!(catch_up(10, 14, 60), (14, 3));
        assert_eq!(
            catch_up(10, 130, 60),
            (130, 119),
            "two seconds of a busy GPU"
        );
        let night = 8 * 3600 * 60;
        assert_eq!(catch_up(10, night, 60), (night, 0));
    }

    /// a frame the encoder cannot take is never encoded and never stops
    /// capture. Nothing else came, so the source reads as stalled, counted from the
    /// pipeline's first tick: no frame ever fitted.
    #[test]
    fn a_frame_of_another_size_is_skipped_and_capture_carries_on() {
        let clock = Arc::new(FakeClock::new());
        let (mut pipeline, _) = Pipeline::new(
            Synthetic::new(80, 32, clock.clone()),
            SoftwareH264::new(settings(64, 32)).unwrap(),
            ring(),
            Game::default(),
            clock,
        );
        let mut stalls = Vec::new();
        for n in 0..40u64 {
            let tick = pipeline
                .tick(Timestamp::from_nanos(n * 100_000_000))
                .expect("never an error for a size");
            assert!(!tick.encoded && !tick.fresh);
            if let Some(s) = tick.stall_changed {
                stalls.push((n, s));
            }
        }
        // First tick at 0 s; stalled 3 s later.
        let first_stall = STALL_AFTER.as_millis() as u64 / 100;
        assert_eq!(stalls, [(first_stall, true)]);
    }

    /// A source that sends nothing at all from the start reads as stalled too; its
    /// first frame ends the stall.
    #[test]
    fn a_source_silent_from_the_start_reads_as_stalled_until_its_first_frame() {
        let clock = FakeClock::new();
        let source = Late {
            inner: Synthetic::new(64, 32, Arc::new(clock.clone())),
            from: Timestamp::from_nanos(5_000_000_000),
            clock: clock.clone(),
        };
        let (mut pipeline, _) = Pipeline::new(
            source,
            SoftwareH264::new(settings(64, 32)).unwrap(),
            ring(),
            Game::default(),
            Arc::new(clock.clone()),
        );
        let mut stalls = Vec::new();
        for n in 10..60u64 {
            let now = Timestamp::from_nanos(n * 100_000_000);
            clock.set(now);
            let tick = pipeline.tick(now).unwrap();
            assert_eq!(tick.encoded, n >= 50, "tick {n}");
            if let Some(s) = tick.stall_changed {
                stalls.push((n, s));
            }
        }
        // First tick at 1 s; stalled 3 s later; the first frame at 5 s.
        let first_stall = 10 + STALL_AFTER.as_millis() as u64 / 100;
        assert_eq!(stalls, [(first_stall, true), (50, false)]);
    }

    /// A source that sends nothing before `from` on its clock.
    struct Late {
        inner: Synthetic,
        from: Timestamp,
        clock: FakeClock,
    }

    impl CaptureSource for Late {
        type Image = Bgra;
        fn describe(&self) -> String {
            "late".into()
        }
        fn latest(&mut self) -> Result<Option<Frame<Bgra>>, CaptureError> {
            if self.clock.now() < self.from {
                return Ok(None);
            }
            self.inner.latest()
        }
    }

    /// a window flapping between two sizes at random moments is fitted to
    /// the encoder's frame by the compositor; every tick encodes, and the buffer
    /// keeps every frame from the first.
    #[test]
    fn a_flapping_window_is_fitted_and_every_frame_reaches_the_buffer() {
        let fake = FakeClock::new();
        let clock: Arc<dyn Clock> = Arc::new(fake.clone());
        let frames = 300u64;
        let source = Composed::new(
            Resizing::new(
                &[(64, 32), (64, 31), (63, 32)],
                moments(11, 24, frames),
                &clock,
            ),
            CpuCompositor::default(),
            Arc::new(Stage::new(&[Source::game()])),
            (64, 32),
        );
        let ring = ring();
        let (mut pipeline, _) = Pipeline::new(
            source,
            SoftwareH264::new(settings(64, 32)).unwrap(),
            Arc::clone(&ring),
            Game::default(),
            clock,
        );
        for n in 0..frames {
            let now = Timestamp::from_nanos(n * 100_000_000);
            fake.set(now);
            let tick = pipeline.tick(now).expect("a size never stops capture");
            assert!(tick.encoded && tick.fresh, "frame {n}");
        }
        pipeline.finish().unwrap();
        let stats = ring.lock().unwrap().stats();
        assert_eq!(stats.packets, 300);
        assert_eq!(stats.span, Duration::from_secs(30));
    }

    /// A compositor or a graphics card that fails is not a window that cannot be
    /// captured: its display is offered for that alone.
    #[test]
    fn only_a_window_that_cannot_be_captured_is_a_capture_failure() {
        let drawing = glint_compose::ComposeError::Failed("lost device".into());
        assert!(matches!(
            PipelineError::from(CaptureError::from(drawing)),
            PipelineError::Start(why) if why.contains("lost device")
        ));
        assert!(matches!(
            PipelineError::from(CaptureError::Failed("access denied".into())),
            PipelineError::Capture(_)
        ));
    }

    /// Nothing but its last word tells the machine a pipeline ended: a panic has to
    /// say so too, or the tray reads as recording while nothing is.
    #[test]
    fn a_pipeline_that_panics_reports_that_it_stopped() {
        let (tx, rx) = std::sync::mpsc::channel();
        let tx = Mutex::new(tx);
        let handle = spawn(
            7,
            Pace::RealTime(Arc::new(FakeClock::new())),
            || -> Result<(Pipeline<Synthetic, SoftwareH264>, bool), PipelineError> {
                panic!("a view of nothing")
            },
            move |id, event| {
                let _ = tx.lock().unwrap().send((id, event));
            },
        );
        let (id, event) = rx
            .recv_timeout(Duration::from_secs(5))
            .expect("a last word");
        assert_eq!(id, 7);
        let PipelineEvent::Stopped(Err(PipelineError::Start(why))) = event else {
            panic!("{event:?}");
        };
        assert!(why.contains("a view of nothing"), "{why}");
        handle.stop();
    }
}
