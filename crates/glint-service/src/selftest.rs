//! `glint doctor --self-test`: the whole service on synthetic sources, end to
//! end, in a temporary folder. A real control loop, saver and IPC server; synthetic
//! capture and the software encoder instead of the GPU. It checks what the
//! service promises and reports numbers. Nothing outside its temporary folder is touched.

use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use glint_audio::RecordingPlayer;
use glint_core::calendar::WallClock;
use glint_core::clock::{Clock, SystemClock};
use glint_core::config::Config;
use glint_core::games::Foreground;
use glint_core::ipc::{self, Failure, Request, Response, Status};
use glint_core::media::{Codec, RateControl};
use glint_core::ring::Stats;
use glint_core::schema::load;
use glint_core::sidecar::Sidecar;
use glint_mux::mp4;
use glint_mux::nal::nal_type;

use crate::ipc_server::{self, Listener};
use crate::service::{Deps, Event, Service, TrackKey, Window, cue};
use crate::synthetic::SyntheticPlatform;

/// What the self-test simulates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Params {
    /// Synthetic frame size.
    pub size: (u32, u32),
    /// Frames per second.
    pub fps: u32,
    /// Seconds of synthetic gameplay to buffer.
    pub buffered_s: u32,
    /// Seconds to save.
    pub save_s: u32,
    /// Length of the second run: a buffer this long with drifting audio devices and
    /// the camera on, saved whole and checked for sync (0 skips it).
    pub long_s: u32,
}

impl Default for Params {
    /// The doctor's run: a 30 s clip from a 36 s buffer at 60 fps, as is asked of a
    /// real game, at a size the software encoder handles quickly; then a
    /// 10-minute buffer, for audio sync.
    fn default() -> Self {
        Self {
            size: (640, 360),
            fps: 60,
            buffered_s: 36,
            save_s: 30,
            long_s: 600,
        }
    }
}

/// The long run's audio devices are this far off: the game's fast, the mic's slow.
pub const DRIFT_PPM: f64 = 100.0;

/// A byte stream to the service.
pub trait Stream: Read + Write {}
impl<T: Read + Write> Stream for T {}

/// One verified property.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Check {
    /// What was checked.
    pub name: &'static str,
    /// Whether it held.
    pub passed: bool,
    /// What was seen.
    pub detail: String,
}

/// The self-test's findings.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    /// Every check, in order.
    pub checks: Vec<Check>,
    /// Measurements, name and value with unit.
    pub numbers: Vec<(&'static str, String)>,
}

impl Report {
    /// Whether every check passed.
    pub fn passed(&self) -> bool {
        !self.checks.is_empty() && self.checks.iter().all(|c| c.passed)
    }

    fn check(&mut self, name: &'static str, passed: bool, detail: impl Into<String>) {
        self.checks.push(Check {
            name,
            passed,
            detail: detail.into(),
        });
    }

    fn number(&mut self, name: &'static str, value: impl Into<String>) {
        self.numbers.push((name, value.into()));
    }
}

/// Runs the self-test. `listener` and `connect` are the IPC transport under test (a
/// named pipe on Windows); `wall` names the clip file.
pub fn run<L: Listener>(
    params: Params,
    listener: L,
    connect: &dyn Fn() -> io::Result<Box<dyn Stream>>,
    wall: Arc<dyn WallClock>,
) -> Report {
    let mut report = Report::default();
    let dir = std::env::temp_dir().join(format!(
        "glint-selftest-{}-{}",
        std::process::id(),
        wall.now().unix_ms
    ));
    if let Err(error) = std::fs::create_dir_all(&dir) {
        report.check("temporary folder", false, error.to_string());
        return report;
    }
    run_in(
        params,
        &dir,
        listener,
        connect,
        Arc::clone(&wall),
        &mut report,
    );
    if params.long_s > 0 {
        long_run(params.long_s, &dir.join("long"), wall, &mut report);
    }
    if let Err(error) = std::fs::remove_dir_all(&dir) {
        report.check("cleanup", false, format!("{}: {error}", dir.display()));
    }
    report
}

fn run_in<L: Listener>(
    p: Params,
    dir: &Path,
    listener: L,
    connect: &dyn Fn() -> io::Result<Box<dyn Stream>>,
    wall: Arc<dyn WallClock>,
    report: &mut Report,
) {
    let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
    let cues = Arc::new(RecordingPlayer::new(Arc::clone(&clock)));
    let mut platform = SyntheticPlatform::new(dir.to_path_buf(), Arc::clone(&clock));
    platform.size = p.size;
    platform.fast_frames = Some(u64::from(p.buffered_s * p.fps));
    let mut config = Config::default();
    config.encode.codec = Codec::H264;
    config.encode.rate_control = RateControl::Cqp;
    config.encode.fps = p.fps;
    config.save.seconds = p.save_s;

    let (tx, rx) = mpsc::channel();
    let deps = Deps {
        clock: Arc::clone(&clock),
        wall,
        cues: cues.clone(),
    };
    let service = Service::new(config, platform, deps, tx.clone());
    let ring = Arc::clone(service.ring());
    let control = std::thread::spawn(move || service.run(&rx));
    let stop = Arc::new(AtomicBool::new(false));
    let server = ipc_server::start(listener, tx.clone(), Arc::clone(&stop));

    let call = |request: Request| -> Result<Response, String> {
        let mut stream = connect().map_err(|e| e.to_string())?;
        ipc::call(&mut stream, &request).map_err(|e| e.to_string())
    };

    // 1. An empty buffer refuses to save, with the failure cue.
    let empty = call(Request::Save { seconds: p.save_s });
    report.check(
        "save with an empty buffer is refused",
        matches!(empty, Ok(Response::Failed(Failure::BufferEmpty))),
        format!("{empty:?}"),
    );

    // 2. A fullscreen game arms capture; the synthetic game plays 36 s, fast.
    let started = Instant::now();
    let _ = tx.send(Event::Foreground(Some(game(
        "SelfTest.exe",
        "Self Test",
        1,
    ))));
    // A millisecond of slack: frame times are whole nanoseconds.
    let want = Duration::from_secs(u64::from(p.buffered_s)) - Duration::from_millis(1);
    let deadline = Instant::now() + Duration::from_secs(300);
    let mut last_status: Option<Status> = None;
    loop {
        let span = ring.lock().map(|r| r.stats().span).unwrap_or_default();
        let status = match call(Request::Status { sources: true }) {
            Ok(Response::Status(status)) => Some(*status),
            _ => None,
        };
        let done = span >= want && status.as_ref().is_some_and(|s| s.state == ipc::State::Idle);
        last_status = status.or(last_status);
        if done || Instant::now() > deadline {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let fill = started.elapsed();
    let stats = ring.lock().map(|r| r.stats()).unwrap_or_default();
    report.check(
        "status over IPC",
        last_status.is_some(),
        format!("{:?}", last_status.as_ref().map(|s| s.state)),
    );
    report.check(
        "buffer filled to the synthetic length",
        stats.span >= want,
        format!("{:.2} s in {} GOPs", stats.span.as_secs_f64(), stats.gops),
    );
    report_buffer(&p, fill, &stats, report);

    // 3. Save 30 s over IPC.
    check_saved(call(Request::Save { seconds: p.save_s }), p.save_s, report);

    // 4. Cues: failed for the empty save, armed, then press and saved.
    let played: Vec<String> = cues.played().into_iter().map(|(name, _)| name).collect();
    let expected = [cue::PRESS, cue::FAILED, cue::ARMED, cue::PRESS, cue::SAVED];
    report.check("cues in order", played == expected, played.join(", "));

    // 5. Pause and resume answer.
    let paused = call(Request::Pause);
    let resumed = call(Request::Resume);
    report.check(
        "pause and resume over IPC",
        matches!(paused, Ok(Response::Done)) && matches!(resumed, Ok(Response::Done)),
        format!("{paused:?} / {resumed:?}"),
    );

    // 6. A client speaking another protocol is refused with both versions named.
    check_mismatch(connect, report);

    let _ = tx.send(Event::Quit);
    let _ = control.join();
    stop.store(true, Ordering::SeqCst);
    let _ = connect(); // wakes the listener so it sees `stop`
    if let Ok(server) = server {
        let _ = server.join();
    }
    let leftovers = leftover_temp_files(dir);
    report.check(
        "no temporary files left",
        leftovers.is_empty(),
        leftovers.join(", "),
    );
}

/// How fast the buffer filled, and what it holds.
fn report_buffer(p: &Params, fill: Duration, stats: &Stats, report: &mut Report) {
    report.number(
        "encode (software H.264)",
        format!(
            "{:.0} fps at {}x{}",
            f64::from(p.buffered_s * p.fps) / fill.as_secs_f64().max(1e-9),
            p.size.0,
            p.size.1
        ),
    );
    report.number(
        "buffer",
        format!(
            "{:.2} s, {:.1} MB, {} GOPs",
            stats.span.as_secs_f64(),
            stats.bytes as f64 / 1e6,
            stats.gops
        ),
    );
}

/// A game in exclusive full screen.
fn game(exe: &str, name: &str, id: u8) -> Window {
    Window {
        facts: Foreground {
            exe: exe.into(),
            visible: true,
            covers_monitor: true,
            exclusive: true,
            ..Foreground::default()
        },
        name: name.into(),
        pid: id.into(),
        handle: id.into(),
        monitor: 1,
    }
}

/// The save's answer, and the clip it wrote.
fn check_saved(saved: Result<Response, String>, save_s: u32, report: &mut Report) {
    match saved {
        Ok(Response::Saved(saved)) => {
            report.number("save to file final", format!("{:.1} ms", saved.write_ms));
            report.number(
                "press cue queued (recording player)",
                format!("{:.2} ms", saved.ack_ms),
            );
            report.number(
                "clip",
                format!(
                    "{:.2} s, {} frames, {:.1} MB",
                    saved.duration_ms as f64 / 1000.0,
                    saved.frames,
                    saved.bytes as f64 / 1e6
                ),
            );
            report.check(
                "clip written in under 1 s",
                saved.write_ms < 1000.0,
                format!("{:.1} ms", saved.write_ms),
            );
            verify_clip(&PathBuf::from(&saved.path), save_s, report);
        }
        other => report.check("save over IPC", false, format!("{other:?}")),
    }
}

/// A client speaking another protocol is answered with both versions named.
fn check_mismatch(connect: &dyn Fn() -> io::Result<Box<dyn Stream>>, report: &mut Report) {
    let mismatch = connect().map_err(|e| e.to_string()).and_then(|mut stream| {
        let mut hello = Vec::from(ipc::MAGIC);
        hello.extend_from_slice(&(ipc::PROTOCOL + 1).to_le_bytes());
        stream.write_all(&hello).map_err(|e| e.to_string())?;
        ipc::read_handshake(&mut stream).map_err(|e| e.to_string())
    });
    report.check(
        "protocol mismatch is answered, not misread",
        mismatch.is_ok(),
        format!("{mismatch:?}"),
    );
}

fn verify_clip(path: &Path, save_s: u32, report: &mut Report) {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) => {
            report.check("clip file exists", false, error.to_string());
            return;
        }
    };
    let name_ok = path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.len() == "YYYY-MM-DD_HH-MM-SS.mp4".len() && n.ends_with(".mp4"));
    let in_game_folder = path
        .parent()
        .and_then(Path::file_name)
        .is_some_and(|n| n == "Self Test");
    report.check(
        "file name and folder follow the layout",
        name_ok && in_game_folder,
        path.display().to_string(),
    );
    let file = match mp4::read(&bytes) {
        Ok(file) => file,
        Err(error) => {
            report.check("clip parses as fragmented MP4", false, error.to_string());
            return;
        }
    };
    report.check(
        "clip parses as fragmented MP4",
        true,
        format!("{} fragments", file.fragments),
    );
    let first = file.samples.first();
    let starts_on_idr = first.is_some_and(|s| {
        let data = file.sample_data(&bytes, s);
        s.sync && data.len() > 4 && nal_type(Codec::H264, &data[4..]) == 5
    });
    report.check(
        "clip starts on a keyframe (IDR)",
        starts_on_idr,
        format!("first sample sync: {:?}", first.map(|s| s.sync)),
    );
    let seconds = file.duration_seconds();
    report.check(
        "clip covers the request, to one keyframe interval",
        (f64::from(save_s) - 0.001..f64::from(save_s) + 1.001).contains(&seconds),
        format!("{seconds:.3} s"),
    );
    let keyframes = file.samples.iter().filter(|s| s.sync).count();
    report.check(
        "one keyframe per second",
        keyframes == seconds.round() as usize,
        format!("{keyframes} keyframes"),
    );
    let sidecar_path = path.with_extension("").with_extension("glint.json");
    let sidecar = std::fs::read_to_string(&sidecar_path)
        .map_err(|e| e.to_string())
        .and_then(|text| load::<Sidecar>(&text).map_err(|e| e.to_string()));
    report.check(
        "sidecar loads with the current schema",
        sidecar
            .as_ref()
            .is_ok_and(|s| s.value.video.frames as usize == file.samples.len()),
        match &sidecar {
            Ok(s) => format!(
                "{} frames, {} ms",
                s.value.video.frames, s.value.duration_ms
            ),
            Err(e) => e.clone(),
        },
    );
}

fn leftover_temp_files(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(folder) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|e| e == "tmp") {
                out.push(path.display().to_string());
            }
        }
    }
    out
}

/// The self-test over the in-process pipe, for systems without the named pipe.
pub fn run_in_memory(params: Params, wall: Arc<dyn WallClock>) -> Report {
    let (listener, connector) = crate::memory_pipe::memory_pipe();
    let connector = Mutex::new(connector);
    run(
        params,
        listener,
        &move || {
            let conn = connector
                .lock()
                .map_err(|_| io::Error::other("poisoned"))?
                .connect()?;
            Ok(Box::new(conn) as Box<dyn Stream>)
        },
        wall,
    )
}

/// Audio sync on synthetic sources: a buffer of `seconds` with the game's audio
/// device [`DRIFT_PPM`] fast, the mic's as slow and the camera on, saved whole. Every
/// click (one per second of the shared clock, where the video's keyframes are) must
/// land within a millisecond of its second, first to last, and every camera frame on
/// a video frame time.
fn long_run(seconds: u32, dir: &Path, wall: Arc<dyn WallClock>, report: &mut Report) {
    let fps = 30;
    let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
    let cues = Arc::new(RecordingPlayer::new(Arc::clone(&clock)));
    let mut platform = SyntheticPlatform::new(dir.to_path_buf(), Arc::clone(&clock));
    platform.size = (160, 90);
    platform.fast_frames = Some(u64::from(seconds * fps));
    platform.audio_ppm = DRIFT_PPM;
    let config = long_config(seconds, fps);
    let (tx, rx) = mpsc::channel();
    let deps = Deps {
        clock: Arc::clone(&clock),
        wall,
        cues,
    };
    let mut service = Service::new(config, platform, deps, tx);
    let started = Instant::now();
    service.handle(Event::Foreground(Some(game("LongRun.exe", "Long Run", 2))));
    let want = Duration::from_secs(u64::from(seconds)) - Duration::from_millis(1);
    // The fake clock stops at the last frame's start, and audio is held in whole
    // packets, so audio ends up to a frame and a packet before the video does.
    let packet = Duration::from_nanos(
        u64::from(glint_core::media::AudioInfo::PACKET_FRAMES) * 1_000_000_000
            / u64::from(glint_core::audio::RATE),
    );
    let audio_want = want - Duration::from_secs(1) / fps - packet;
    let filled = |s: &Service<SyntheticPlatform>| {
        let video = s.ring().lock().map(|r| r.stats().span).unwrap_or_default();
        let audio = [TrackKey::Game, TrackKey::Mic, TrackKey::Mix(1)]
            .iter()
            .all(|k| {
                s.audio_ring(k)
                    .and_then(|r| r.lock().ok().map(|r| r.stats().0))
                    .is_some_and(|span| span >= audio_want)
            });
        let camera = s
            .webcam_ring()
            .lock()
            .map(|r| r.stats().span)
            .unwrap_or_default();
        video >= want && audio && camera >= audio_want && s.status().state == ipc::State::Idle
    };
    let deadline = Instant::now() + Duration::from_secs(600);
    while !filled(&service) && Instant::now() < deadline {
        if let Ok(event) = rx.recv_timeout(Duration::from_millis(10)) {
            service.handle(event);
        }
    }
    let fill = started.elapsed();
    report.check(
        "long buffer filled: video, the mix and two sources, camera",
        filled(&service),
        format!("{seconds} s in {:.1} s", fill.as_secs_f64()),
    );
    let (reply, answer) = mpsc::channel();
    service.handle(Event::Request(Request::Save { seconds }, reply));
    let saved = loop {
        if let Ok(response) = answer.try_recv() {
            break response;
        }
        if Instant::now() > deadline {
            break Response::Failed(Failure::Io("no answer".into()));
        }
        if let Ok(event) = rx.recv_timeout(Duration::from_millis(10)) {
            service.handle(event);
        }
    };
    service.handle(Event::Quit);
    service.shutdown(); // the buffers go before the file is read back
    let Response::Saved(saved) = saved else {
        report.check("long clip saved", false, format!("{saved:?}"));
        return;
    };
    report.number(
        "long clip",
        format!(
            "{:.1} s, {:.1} MB, written in {:.0} ms",
            saved.duration_ms as f64 / 1000.0,
            saved.bytes as f64 / 1e6,
            saved.write_ms
        ),
    );
    long_sync(&PathBuf::from(&saved.path), seconds, fps, report);
}

/// The long run's config: H.264 at `fps`, a buffer and a save of `seconds`, the camera
/// on.
fn long_config(seconds: u32, fps: u32) -> Config {
    let mut config = Config::default();
    config.encode.codec = Codec::H264;
    config.encode.rate_control = RateControl::Cqp;
    config.encode.fps = fps;
    config.buffer.seconds = seconds + 10;
    config.buffer.max_mb = 4096;
    config.save.seconds = seconds;
    config.webcam.enabled = true;
    config.webcam.width = 160;
    config.webcam.height = 90;
    config.webcam.fps = fps;
    config
}

/// Checks the long clip's audio clicks and camera frames against its video.
fn long_sync(path: &Path, seconds: u32, fps: u32, report: &mut Report) {
    let Ok(bytes) = std::fs::read(path) else {
        report.check("long clip readable", false, path.display().to_string());
        return;
    };
    let file = match mp4::read(&bytes) {
        Ok(file) => file,
        Err(error) => {
            report.check("long clip parses", false, error.to_string());
            return;
        }
    };
    report.check(
        "long clip has the mix, then the game and mic tracks",
        file.audio.len() == 3 && file.audio[0].enabled,
        file.audio
            .iter()
            .map(|a| format!("{} ({}, default {})", a.name, a.rate, a.enabled))
            .collect::<Vec<_>>()
            .join(", "),
    );
    for (track, label) in
        file.audio
            .iter()
            .zip(["mix, both devices", "game, device fast", "mic, device slow"])
    {
        // Click k belongs at clip frame k * 48000. In the mix both devices' clicks
        // land on the same second, within the slip bound: one click there.
        let rate = u64::from(track.rate.max(1));
        let mut clicks: Vec<u64> = Vec::new();
        let mut frame = 0u64;
        for sample in &track.samples {
            for f in file.sample_data(&bytes, sample).as_chunks::<4>().0 {
                if i16::from_le_bytes([f[0], f[1]]) > 10_000
                    && let Some(at) = frame.checked_sub(track.skip)
                    && clicks.last().is_none_or(|last| at - last > rate / 10)
                {
                    clicks.push(at);
                }
                frame += 1;
            }
        }
        // Each click against its nearest second: a click that is missing reads as
        // missing, not as every later one a second off.
        let nearest = |at: u64| (at + rate / 2) / rate;
        let worst = clicks
            .iter()
            .map(|at| at.abs_diff(nearest(*at) * rate))
            .max()
            .unwrap_or(u64::MAX);
        let missing: Vec<u64> = (0..u64::from(seconds))
            .filter(|s| !clicks.iter().any(|at| nearest(*at) == *s))
            .collect();
        let worst_ms = worst as f64 * 1000.0 / rate as f64;
        // The aligner's bound: the slip threshold plus the frame a slip moves.
        let bound_ms = glint_core::audio::SLIP.as_secs_f64() * 1000.0 + 1000.0 / rate as f64;
        report.check(
            if label.starts_with("game") {
                "game track in sync across the buffer (slip bound)"
            } else if label.starts_with("mic") {
                "mic track in sync across the buffer (slip bound)"
            } else {
                "mix track in sync across the buffer (slip bound)"
            },
            missing.is_empty() && worst_ms <= bound_ms,
            format!(
                "{label} {DRIFT_PPM} ppm: {} clicks, missing seconds {missing:?}, worst {worst_ms:.3} ms",
                clicks.len()
            ),
        );
        report.number(
            if label.starts_with("game") {
                "game drift corrected"
            } else if label.starts_with("mic") {
                "mic drift corrected"
            } else {
                "mix drift corrected"
            },
            format!("worst {worst_ms:.3} ms over {seconds} s"),
        );
    }

    camera_sync(path, fps, report);
}

/// Checks that each frame of the long clip's camera file plays at a video frame time.
fn camera_sync(path: &Path, fps: u32, report: &mut Report) {
    // The camera file: each frame plays at a video frame time of the clip.
    let webcam = path.with_extension("").with_extension("webcam.mp4");
    let camera = std::fs::read(&webcam)
        .map_err(|e| e.to_string())
        .and_then(|b| mp4::read(&b).map_err(|e| e.to_string()));
    match camera {
        Ok(cam) => {
            let scale = f64::from(cam.track.timescale.max(1));
            let frame = 1.0 / f64::from(fps);
            let worst = cam
                .samples
                .iter()
                .map(|s| {
                    let plays = (s.time as f64 - cam.track.skip as f64) / scale
                        + cam.track.delay_ms as f64 / 1000.0;
                    let nearest = (plays / frame).round() * frame;
                    (plays - nearest).abs()
                })
                .fold(0.0f64, f64::max);
            let first = cam
                .samples
                .iter()
                .map(|s| (s.time as f64 - cam.track.skip as f64) / scale)
                .find(|t| *t >= -1e-9)
                .unwrap_or(f64::MAX);
            report.check(
                "camera file lines up with the clip within one frame",
                worst * 1000.0 < frame * 1000.0 && first < frame,
                format!(
                    "{} frames, worst {:.3} ms off a video frame, first at {:.3} ms",
                    cam.samples.len(),
                    worst * 1000.0,
                    first * 1000.0
                ),
            );
        }
        Err(error) => report.check("camera file", false, error),
    }
}
