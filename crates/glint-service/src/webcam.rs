//! The raw camera recording: every camera frame is encoded as it arrives,
//! stamped with its own capture time, into the camera's buffer. Unlike the game's
//! constant-rate pipeline, nothing is repeated or paced: the file keeps the camera's
//! real timing, which is what lines it up with the clip to within a frame.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use glint_capture::{CaptureError, CaptureSource};
use glint_compose::{Stage, Stamped};
use glint_core::clock::{Clock, Timestamp};
use glint_core::media::{Bgra, Packet};
use glint_core::ring::RingBuffer;
use glint_encode::Encoder;

use crate::logic::news::WebcamNews;
use crate::pipeline::caught;

/// How often the camera is asked for a new frame. Frames carry their capture time,
/// so this only adds latency, never timing error.
const POLL: Duration = Duration::from_millis(4);

/// How long a stop waits for the recording to end: a frame at the lowest rate
/// (200 ms), the camera's own close and its last packets. A capture card without a
/// signal may never answer a read, and everything waits on the thread that stops it.
const LET_GO: Duration = Duration::from_millis(500);

/// How long a start waits for the same camera, let go by a stop, to close.
const CLOSING: Duration = Duration::from_secs(3);

/// How often a start that waits looks whether it was stopped.
const LOOK: Duration = Duration::from_millis(25);

/// What a recording shares with the rest: its buffer, and the stage it shows on. Cut
/// when it ends or is let go, so a camera that answers long after its stop touches
/// nothing of the one started since.
struct Link {
    ring: Arc<Mutex<RingBuffer>>,
    stage: Arc<Stage>,
    /// Held while anything shared is touched.
    whole: Mutex<bool>,
    /// The camera it opens, once it is known.
    camera: Mutex<Option<String>>,
}

impl Link {
    /// Runs `change` unless the link is cut.
    fn with(&self, change: impl FnOnce(&Stage, &Mutex<RingBuffer>)) {
        if let Ok(whole) = self.whole.lock()
            && *whole
        {
            change(&self.stage, &self.ring);
        }
    }

    /// The camera leaves the composite, and a device source naming it opens it again.
    fn cut(&self) {
        if let Ok(mut whole) = self.whole.lock()
            && std::mem::replace(&mut *whole, false)
        {
            self.stage.set_webcam(None);
            self.stage.set_webcam_camera(None);
        }
    }

    fn push(&self, packets: impl IntoIterator<Item = Packet>) {
        self.with(|_, ring| {
            if let Ok(mut ring) = ring.lock() {
                for packet in packets {
                    ring.push(packet);
                }
            }
        });
    }
}

/// A camera that was let go and may not have closed yet.
pub struct Leaving {
    camera: Option<String>,
    /// Closes when it has.
    ended: Receiver<()>,
}

impl Leaving {
    /// Waits for it to close where it is `camera`, or may be: Windows gives a camera to
    /// one at a time. Not once the start that waits is stopped itself.
    fn wait_for(&self, camera: Option<&str>, stop: &AtomicBool) {
        let other = self.camera.is_some() && self.camera.as_deref() != camera;
        if other {
            return;
        }
        let mut waited = Duration::ZERO;
        while waited < CLOSING && !stop.load(Ordering::SeqCst) {
            if self.ended.recv_timeout(LOOK) != Err(RecvTimeoutError::Timeout) {
                return;
            }
            waited += LOOK;
        }
        if waited >= CLOSING {
            tracing::warn!("the camera let go has not closed");
        }
    }

    /// Whether it has not closed yet.
    fn closing(&self) -> bool {
        self.ended.try_recv() == Err(TryRecvError::Empty)
    }
}

/// A running camera recording.
pub struct WebcamHandle {
    id: u64,
    stop: Arc<AtomicBool>,
    link: Arc<Link>,
    /// Closes when the thread ends.
    ended: Option<Receiver<()>>,
    /// Gives back the camera let go before it, where that has not closed yet.
    thread: Option<JoinHandle<Option<Leaving>>>,
}

impl WebcamHandle {
    /// Which recording this is; its news carries the same id.
    pub fn id(&self) -> u64 {
        self.id
    }

    /// Stops the recording and waits for it, but no longer than [`LET_GO`]: a camera
    /// that does not answer is let go, its thread left to end when it does. Returns the
    /// camera that has not closed yet for the next start to wait for, this one or one
    /// let go before it.
    pub fn stop(mut self) -> Option<Leaving> {
        self.stop.store(true, Ordering::SeqCst);
        let (thread, ended) = (self.thread.take()?, self.ended.take()?);
        match ended.recv_timeout(LET_GO) {
            Ok(()) | Err(RecvTimeoutError::Disconnected) => thread.join().ok().flatten(),
            Err(RecvTimeoutError::Timeout) => {
                self.link.cut();
                tracing::warn!("the camera does not answer: let go");
                let camera = self.link.camera.lock().ok().and_then(|c| c.clone());
                Some(Leaving { camera, ended })
            }
        }
    }
}

impl Drop for WebcamHandle {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

/// What a camera recording runs on.
pub struct Camera<C, E> {
    /// The camera.
    pub source: C,
    /// Its encoder, sized to the camera's frames; none where it only shows in the
    /// clip and has no file of its own.
    pub encoder: Option<E>,
    /// The camera's name.
    pub device: String,
    /// Seconds between keyframes.
    pub keyframe: Duration,
    /// The service clock, to tell frames captured before a stop from after.
    pub clock: Arc<dyn Clock>,
}

/// Told the camera about to be opened.
type Opening<'a> = dyn Fn(Option<String>) -> Result<(), String> + 'a;

/// Starts a recording thread; `build` runs on it, and says which camera it is about to
/// open, so a device source holding that camera lets go of it and shows the webcam's
/// frames instead. Where that is the camera let go before, `after`, it is opened once
/// it has closed; an error from the call means that this one was stopped meanwhile, and
/// must not open. Each frame also goes to `stage` for the compositor (both the
/// composite and the raw file). News goes to `events`.
pub fn spawn<C, E, F>(
    id: u64,
    ring: Arc<Mutex<RingBuffer>>,
    stage: Arc<Stage>,
    after: Option<Leaving>,
    build: F,
    events: impl Fn(u64, WebcamNews) + Send + 'static,
) -> WebcamHandle
where
    C: CaptureSource<Image = Bgra> + 'static,
    E: Encoder<Image = Bgra> + 'static,
    F: FnOnce(&Opening<'_>) -> Result<Camera<C, E>, String> + Send + 'static,
{
    let stop = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&stop);
    let link = Arc::new(Link {
        ring,
        stage,
        whole: Mutex::new(true),
        camera: Mutex::default(),
    });
    let shared = Arc::clone(&link);
    let (ends, ended) = channel::<()>();
    let thread = std::thread::Builder::new()
        .name(format!("glint-webcam-{id}"))
        .spawn(move || {
            let _ends = ends;
            let opening = |camera: Option<String>| {
                if let Ok(mut opened) = shared.camera.lock() {
                    opened.clone_from(&camera);
                }
                shared.with(|stage, _| stage.set_webcam_camera(camera.clone()));
                if let Some(after) = &after {
                    after.wait_for(camera.as_deref(), &flag);
                }
                if flag.load(Ordering::SeqCst) {
                    return Err("stopped before it opened".to_owned());
                }
                Ok(())
            };
            let work = || {
                let camera = build(&opening)?;
                let stream = camera.encoder.as_ref().map(Encoder::stream);
                if let Some(stream) = stream {
                    shared.with(|_, ring| {
                        if let Ok(mut ring) = ring.lock() {
                            ring.begin(stream);
                        }
                    });
                }
                events(
                    id,
                    WebcamNews::Started {
                        backend: camera.encoder.as_ref().map_or_else(String::new, E::backend),
                        stream,
                        device: camera.device.clone(),
                    },
                );
                record(camera, &shared, &flag)
            };
            let result = caught(work, std::convert::identity);
            shared.cut();
            events(id, WebcamNews::Stopped(result));
            after.filter(Leaving::closing)
        });
    let thread = match thread {
        Ok(thread) => Some(thread),
        Err(error) => {
            tracing::error!(%error, "camera thread did not start");
            None
        }
    };
    WebcamHandle {
        id,
        stop,
        link,
        ended: Some(ended),
        thread,
    }
}

fn record<C, E>(mut camera: Camera<C, E>, link: &Link, stop: &AtomicBool) -> Result<(), String>
where
    C: CaptureSource<Image = Bgra>,
    E: Encoder<Image = Bgra>,
{
    let size = camera
        .encoder
        .as_ref()
        .map(|e| (e.settings().width, e.settings().height));
    let mut last_key: Option<Timestamp> = None;
    let mut last_time: Option<Timestamp> = None;
    // Frames captured before a stop still belong in the buffer.
    let mut until: Option<Timestamp> = None;
    loop {
        if until.is_none() && stop.load(Ordering::SeqCst) {
            until = Some(camera.clock.now());
        }
        let frame = match camera.source.latest() {
            Ok(Some(frame)) => frame,
            Ok(None) if until.is_some() => break,
            Ok(None) => {
                std::thread::sleep(POLL);
                continue;
            }
            Err(CaptureError::Closed) => return Err("the camera closed".into()),
            Err(CaptureError::Failed(e) | CaptureError::Graphics(e)) => return Err(e),
        };
        if until.is_some_and(|u| frame.time > u) {
            break;
        }
        if size.is_some_and(|size| (frame.width & !1, frame.height & !1) != size) {
            return Err(format!(
                "the camera now sends {}x{}",
                frame.width, frame.height
            ));
        }
        // Time on one stream only moves forward.
        if last_time.is_some_and(|t| frame.time <= t) {
            continue;
        }
        let keyframe = last_key.is_none_or(|k| frame.time.saturating_since(k) >= camera.keyframe);
        if keyframe {
            last_key = Some(frame.time);
        }
        last_time = Some(frame.time);
        if until.is_none() {
            link.with(|stage, _| {
                stage.set_webcam(Some(Stamped {
                    time: frame.time,
                    value: frame.image.clone(),
                }));
            });
        }
        let Some(encoder) = &mut camera.encoder else {
            continue;
        };
        encoder
            .encode(&frame.image, frame.time, keyframe)
            .map_err(|e| e.to_string())?;
        while let Some(packet) = encoder.receive().map_err(|e| e.to_string())? {
            link.push([packet]);
        }
    }
    if let Some(encoder) = &mut camera.encoder {
        link.push(encoder.flush().map_err(|e| e.to_string())?);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Camera, LET_GO, Leaving, WebcamHandle, spawn};
    use crate::logic::news::WebcamNews;
    use glint_capture::synthetic::SyntheticCamera;
    use glint_capture::{CaptureError, CaptureSource, Frame};
    use glint_compose::Stage;
    use glint_core::clock::{Clock, SystemClock};
    use glint_core::media::{Bgra, Codec, RateControl};
    use glint_core::ring::{Limits, RingBuffer};
    use glint_encode::Settings;
    use glint_encode::software::SoftwareH264;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{Receiver, Sender, channel};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    /// A camera whose read waits for word, as a real one's waits for a frame.
    struct Silent {
        word: Receiver<()>,
        inner: SyntheticCamera,
    }

    impl CaptureSource for Silent {
        type Image = Bgra;
        fn describe(&self) -> String {
            "silent".into()
        }
        fn latest(&mut self) -> Result<Option<Frame<Bgra>>, CaptureError> {
            let _ = self.word.recv();
            self.inner.latest()
        }
    }

    struct Bench {
        clock: Arc<dyn Clock>,
        ring: Arc<Mutex<RingBuffer>>,
        stage: Arc<Stage>,
        news: Sender<(u64, WebcamNews)>,
        heard: Receiver<(u64, WebcamNews)>,
        separate: bool,
    }

    impl Bench {
        fn new() -> Self {
            let (news, heard) = channel();
            Self {
                clock: Arc::new(SystemClock::new()),
                ring: Arc::new(Mutex::new(RingBuffer::new(Limits {
                    max_age: Duration::from_secs(60),
                    max_bytes: usize::MAX,
                }))),
                stage: Arc::new(Stage::default()),
                news,
                heard,
                separate: true,
            }
        }

        fn camera(&self) -> SyntheticCamera {
            SyntheticCamera::new(32, 32, 30, self.clock.now(), Arc::clone(&self.clock))
        }

        fn record<C>(&self, id: u64, name: &'static str, source: C) -> WebcamHandle
        where
            C: CaptureSource<Image = Bgra> + 'static,
        {
            self.record_after(id, name, None, || Ok(source))
        }

        fn record_after<C>(
            &self,
            id: u64,
            name: &'static str,
            after: Option<Leaving>,
            open: impl FnOnce() -> Result<C, String> + Send + 'static,
        ) -> WebcamHandle
        where
            C: CaptureSource<Image = Bgra> + 'static,
        {
            let clock = Arc::clone(&self.clock);
            let news = Mutex::new(self.news.clone());
            let separate = self.separate;
            spawn(
                id,
                Arc::clone(&self.ring),
                Arc::clone(&self.stage),
                after,
                move |opening| {
                    opening(Some(name.to_owned()))?;
                    Ok(Camera {
                        source: open()?,
                        encoder: separate
                            .then(|| {
                                SoftwareH264::new(Settings {
                                    codec: Codec::H264,
                                    rate_control: RateControl::Cqp,
                                    bitrate: 0,
                                    peak: 0,
                                    depth: None,
                                    color: glint_core::media::Color::default(),
                                    qp: 0,
                                    fps: 30,
                                    gop_frames: 30,
                                    width: 32,
                                    height: 32,
                                })
                            })
                            .transpose()
                            .map_err(|e| e.to_string())?,
                        device: name.to_owned(),
                        keyframe: Duration::from_secs(1),
                        clock,
                    })
                },
                move |id, event| {
                    let _ = news.lock().unwrap().send((id, event));
                },
            )
        }

        /// Waits for `id`'s next news.
        fn next(&self, id: u64) -> WebcamNews {
            loop {
                let (from, news) = self
                    .heard
                    .recv_timeout(Duration::from_secs(5))
                    .expect("news");
                if from == id {
                    return news;
                }
            }
        }
    }

    /// Stops `handle` off this thread and says whether it came back in time.
    fn stops(handle: WebcamHandle) -> bool {
        let (done, back) = channel();
        std::thread::spawn(move || {
            handle.stop();
            let _ = done.send(());
        });
        back.recv_timeout(Duration::from_secs(1)).is_ok()
    }

    /// With no file of its own the camera still reaches the clip, and nothing is kept.
    #[test]
    fn a_camera_without_a_file_of_its_own_only_shows() {
        let mut bench = Bench::new();
        bench.separate = false;
        let handle = bench.record(1, "webcam", bench.camera());
        let news = bench.next(1);
        assert!(
            matches!(news, WebcamNews::Started { stream: None, .. }),
            "{news:?}"
        );
        let began = Instant::now();
        while bench.stage.webcam().is_none() {
            assert!(began.elapsed() < Duration::from_secs(5), "no picture came");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(stops(handle));
        assert!(bench.ring.lock().unwrap().info().is_none());
    }

    /// A camera whose driver takes the thread down with it is a camera that stopped.
    #[test]
    fn a_camera_that_panics_reports_that_it_stopped() {
        struct Broken;
        impl CaptureSource for Broken {
            type Image = Bgra;
            fn describe(&self) -> String {
                "broken".into()
            }
            fn latest(&mut self) -> Result<Option<Frame<Bgra>>, CaptureError> {
                panic!("a short row");
            }
        }
        let bench = Bench::new();
        let handle = bench.record(1, "webcam", Broken);
        assert!(matches!(bench.next(1), WebcamNews::Started { .. }));
        let WebcamNews::Stopped(Err(why)) = bench.next(1) else {
            panic!("it ended well");
        };
        assert!(why.contains("a short row"), "{why}");
        assert_eq!(bench.stage.webcam_camera(), None, "it left the scene");
        assert!(stops(handle));
    }

    /// A camera that takes a second and a half to close, `held` until it has.
    struct Closes {
        inner: SyntheticCamera,
        held: Arc<AtomicBool>,
    }

    impl Closes {
        /// Opens it, refused while it is held.
        fn opener(
            bench: &Bench,
            held: &Arc<AtomicBool>,
        ) -> impl FnOnce() -> Result<Self, String> + Send + use<> {
            let (inner, held) = (bench.camera(), Arc::clone(held));
            move || {
                if held.swap(true, Ordering::SeqCst) {
                    return Err("taken".to_owned());
                }
                Ok(Self { inner, held })
            }
        }
    }

    impl CaptureSource for Closes {
        type Image = Bgra;
        fn describe(&self) -> String {
            "webcam".into()
        }
        fn latest(&mut self) -> Result<Option<Frame<Bgra>>, CaptureError> {
            self.inner.latest()
        }
    }

    impl Drop for Closes {
        fn drop(&mut self) {
            std::thread::sleep(Duration::from_millis(1500));
            self.held.store(false, Ordering::SeqCst);
        }
    }

    /// A camera turned off while its start waits for the last one to close never opens,
    /// so its light stays off, and nothing waits for it. The next start waits for the
    /// one that is still closing.
    #[test]
    fn a_camera_stopped_while_it_waits_to_open_is_never_opened() {
        let bench = Bench::new();
        let held = Arc::new(AtomicBool::new(false));
        let first = bench.record_after(1, "webcam", None, Closes::opener(&bench, &held));
        assert!(matches!(bench.next(1), WebcamNews::Started { .. }));
        let opened = Arc::new(AtomicBool::new(false));
        let second = bench.record_after(2, "webcam", first.stop(), {
            let (opened, camera) = (Arc::clone(&opened), bench.camera());
            move || {
                opened.store(true, Ordering::SeqCst);
                Ok(camera)
            }
        });
        let asked = Instant::now();
        while bench.stage.webcam_camera().is_none() {
            assert!(asked.elapsed() < Duration::from_secs(5), "it never waited");
            std::thread::sleep(Duration::from_millis(1));
        }
        let asked = Instant::now();
        let leaving = second.stop();
        assert!(asked.elapsed() < LET_GO, "{:?}", asked.elapsed());
        let third = bench.record_after(3, "webcam", leaving, Closes::opener(&bench, &held));
        let news = bench.next(3);
        assert!(matches!(news, WebcamNews::Started { .. }), "{news:?}");
        assert!(!opened.load(Ordering::SeqCst), "turned off, then opened");
        third.stop();
    }

    /// A camera that takes a while to close is still taken: opened again at once, for a
    /// setting, it would be refused, and tried again only much later. Another camera has
    /// nothing to wait for.
    #[test]
    fn the_same_camera_is_opened_once_the_one_let_go_has_closed() {
        let bench = Bench::new();
        let held = Arc::new(AtomicBool::new(false));
        let open = || Closes::opener(&bench, &held);
        let first = bench.record_after(1, "webcam", None, open());
        assert!(matches!(bench.next(1), WebcamNews::Started { .. }));
        let leaving = first.stop();
        assert!(leaving.is_some(), "it takes longer than a stop waits");
        let second = bench.record_after(2, "webcam", leaving, open());
        let news = bench.next(2);
        assert!(matches!(news, WebcamNews::Started { .. }), "{news:?}");

        let leaving = second.stop();
        assert!(leaving.is_some());
        let other = bench.record_after(3, "card", leaving, {
            let camera = bench.camera();
            || Ok(camera)
        });
        assert!(matches!(bench.next(3), WebcamNews::Started { .. }));
        assert!(held.load(Ordering::SeqCst), "the first is still closing");
        assert!(stops(other));
    }

    /// The control thread stops the camera, and everything waits on that thread: a
    /// capture card without a signal must not hold it. When the card answers at last,
    /// the camera started since is not touched.
    #[test]
    fn a_camera_that_stops_answering_is_let_go_and_leaves_the_next_one_alone() {
        let bench = Bench::new();
        let (word, silent) = channel();
        let stuck = bench.record(
            1,
            "card",
            Silent {
                word: silent,
                inner: bench.camera(),
            },
        );
        assert!(matches!(bench.next(1), WebcamNews::Started { .. }));
        assert_eq!(bench.stage.webcam_camera().as_deref(), Some("card"));
        assert!(
            stops(stuck),
            "stopping waits for a camera that never answers"
        );
        assert_eq!(bench.stage.webcam_camera(), None, "it left the scene");

        let next = bench.record(2, "webcam", bench.camera());
        assert!(matches!(bench.next(2), WebcamNews::Started { .. }));
        let late = Instant::now() + Duration::from_secs(5);
        while bench.stage.webcam().is_none() {
            assert!(Instant::now() < late, "the next camera never showed");
            std::thread::sleep(Duration::from_millis(5));
        }
        drop(word);
        assert!(matches!(bench.next(1), WebcamNews::Stopped(_)));
        assert!(
            bench.stage.webcam().is_some(),
            "the next camera still shows"
        );
        assert_eq!(bench.stage.webcam_camera().as_deref(), Some("webcam"));
        assert!(stops(next));
        assert!(bench.stage.webcam().is_none());
    }
}
