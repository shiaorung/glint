//! The raw camera recording: every camera frame is encoded as it arrives,
//! stamped with its own capture time, into the camera's buffer. Unlike the game's
//! constant-rate pipeline, nothing is repeated or paced: the file keeps the camera's
//! real timing, which is what lines it up with the clip to within a frame.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use glint_capture::{CaptureError, CaptureSource};
use glint_compose::{Stage, Stamped};
use glint_core::clock::{Clock, Timestamp};
use glint_core::media::Bgra;
use glint_core::ring::RingBuffer;
use glint_encode::Encoder;

use crate::logic::news::WebcamNews;

/// How often the camera is asked for a new frame. Frames carry their capture time,
/// so this only adds latency, never timing error.
const POLL: Duration = Duration::from_millis(4);

/// A running camera recording.
pub struct WebcamHandle {
    id: u64,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl WebcamHandle {
    /// Which recording this is; its news carries the same id.
    pub fn id(&self) -> u64 {
        self.id
    }

    /// Stops the recording and waits for it.
    pub fn stop(mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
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
    /// Its encoder, sized to the camera's frames.
    pub encoder: E,
    /// The camera's name.
    pub device: String,
    /// Seconds between keyframes.
    pub keyframe: Duration,
    /// The service clock, to tell frames captured before a stop from after.
    pub clock: Arc<dyn Clock>,
}

/// Starts a recording thread; `build` runs on it. Each frame also goes to `stage`
/// for the compositor (both the composite and the raw file). News goes to
/// `events`.
pub fn spawn<C, E, F>(
    id: u64,
    ring: Arc<Mutex<RingBuffer>>,
    stage: Arc<Stage>,
    build: F,
    events: impl Fn(u64, WebcamNews) + Send + 'static,
) -> WebcamHandle
where
    C: CaptureSource<Image = Bgra> + 'static,
    E: Encoder<Image = Bgra> + 'static,
    F: FnOnce() -> Result<Camera<C, E>, String> + Send + 'static,
{
    let stop = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&stop);
    let thread = std::thread::Builder::new()
        .name(format!("glint-webcam-{id}"))
        .spawn(move || {
            let result = build().and_then(|camera| {
                if let Ok(mut ring) = ring.lock() {
                    ring.begin(camera.encoder.stream());
                }
                events(
                    id,
                    WebcamNews::Started {
                        backend: camera.encoder.backend(),
                        stream: camera.encoder.stream(),
                        device: camera.device.clone(),
                    },
                );
                record(camera, &ring, &stage, &flag)
            });
            // The camera leaves the composite with the recording, and a device
            // source naming it opens it again.
            stage.set_webcam(None);
            stage.set_webcam_camera(None);
            events(id, WebcamNews::Stopped(result));
        });
    let thread = match thread {
        Ok(thread) => Some(thread),
        Err(error) => {
            tracing::error!(%error, "camera thread did not start");
            None
        }
    };
    WebcamHandle { id, stop, thread }
}

fn record<C, E>(
    mut camera: Camera<C, E>,
    ring: &Mutex<RingBuffer>,
    stage: &Stage,
    stop: &AtomicBool,
) -> Result<(), String>
where
    C: CaptureSource<Image = Bgra>,
    E: Encoder<Image = Bgra>,
{
    let size = (
        camera.encoder.settings().width,
        camera.encoder.settings().height,
    );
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
            Err(CaptureError::Failed(e)) => return Err(e),
        };
        if until.is_some_and(|u| frame.time > u) {
            break;
        }
        if (frame.width & !1, frame.height & !1) != size {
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
            stage.set_webcam(Some(Stamped {
                time: frame.time,
                value: frame.image.clone(),
            }));
        }
        camera
            .encoder
            .encode(&frame.image, frame.time, keyframe)
            .map_err(|e| e.to_string())?;
        while let Some(packet) = camera.encoder.receive().map_err(|e| e.to_string())? {
            if let Ok(mut ring) = ring.lock() {
                ring.push(packet);
            }
        }
    }
    let packets = camera.encoder.flush().map_err(|e| e.to_string())?;
    if let Ok(mut ring) = ring.lock() {
        for packet in packets {
            ring.push(packet);
        }
    }
    Ok(())
}
