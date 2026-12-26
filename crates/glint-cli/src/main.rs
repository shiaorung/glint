//! `glint`: control the service and diagnose the machine from a terminal.
//!
//! Exit codes match `cargo xtask`: 0 ok, 1 failed, 2 usage error, 3 not implemented yet.
//! Terminal output is this developer tool's interface; it is not part of the app's
//! text and does not live in `strings.rs`.

#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "a CLI reports to its terminal; that output is its interface, not logging"
)]

use std::process::ExitCode;

use glint_core::ipc::{Failure, Perf, Problem, Request, Response, Saved, State, Status};

/// Every subcommand with its arguments.
const COMMANDS: [(&str, &str); 7] = [
    ("save", "[seconds]"),
    ("status", ""),
    ("pause", ""),
    ("resume", ""),
    ("doctor", "[--self-test | --games]"),
    ("debug-event", "<name>"),
    ("preview-overlay", ""),
];

fn usage() -> String {
    let lines: Vec<String> = COMMANDS
        .iter()
        .map(|(name, args)| format!("  glint {name} {args}").trim_end().to_owned())
        .collect();
    format!("usage:\n{}", lines.join("\n"))
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let rest: Vec<&str> = args.iter().skip(1).map(String::as_str).collect();
    match (args.first().map(String::as_str), rest.as_slice()) {
        (Some("save"), []) => request(&Request::Save { seconds: 0 }),
        (Some("save"), [seconds]) => match seconds.parse::<u32>() {
            Ok(seconds) if seconds > 0 => request(&Request::Save { seconds }),
            _ => usage_error(&format!("`{seconds}` is not a number of seconds")),
        },
        (Some("status"), []) => request(&Request::Status { sources: true }),
        (Some("pause"), []) => request(&Request::Pause),
        (Some("resume"), []) => request(&Request::Resume),
        (Some("doctor"), []) => doctor::run(false),
        (Some("doctor"), ["--self-test"]) => doctor::run(true),
        (Some("doctor"), ["--games"]) => doctor::games(),
        (Some("debug-event"), [name]) if glint_core::events::NAMES.contains(name) => {
            request(&Request::DebugEvent((*name).to_owned()))
        }
        (Some("debug-event"), _) => {
            usage_error(&format!("events: {}", glint_core::events::NAMES.join(", ")))
        }
        (Some("preview-overlay"), []) => request(&Request::PreviewOverlay),
        (Some("help" | "-h" | "--help"), _) => {
            println!("{}", usage());
            ExitCode::SUCCESS
        }
        _ => usage_error(""),
    }
}

fn usage_error(why: &str) -> ExitCode {
    if !why.is_empty() {
        eprintln!("glint: {why}");
    }
    eprintln!("{}", usage());
    ExitCode::from(2)
}

/// Why a request has no answer.
#[derive(Debug)]
enum Unanswered {
    /// No service is there to answer.
    #[cfg_attr(
        not(windows),
        allow(dead_code, reason = "the service runs on Windows only")
    )]
    NotRunning,
    /// One is, or may be: what came in the way.
    Failed(String),
}

impl std::fmt::Display for Unanswered {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NotRunning => "the Glint service is not running",
            Self::Failed(why) => why,
        })
    }
}

#[cfg(windows)]
fn call(request: &Request) -> Result<Response, Unanswered> {
    use std::time::Duration;
    let failed = |e: &dyn std::fmt::Display| Unanswered::Failed(e.to_string());
    let name = glint_service::win::pipe::name(None).map_err(|e| failed(&e))?;
    let mut stream =
        glint_service::win::pipe::connect(&name, Duration::from_secs(1)).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                Unanswered::NotRunning
            } else {
                failed(&format!("cannot reach the service: {error}"))
            }
        })?;
    glint_core::ipc::call(&mut stream, request).map_err(|e| failed(&e))
}

#[cfg(not(windows))]
fn call(_request: &Request) -> Result<Response, Unanswered> {
    Err(Unanswered::Failed(
        "the Glint service runs on Windows only".to_owned(),
    ))
}

fn request(request: &Request) -> ExitCode {
    match call(request) {
        Ok(Response::Status(status)) => {
            print_status(&status);
            ExitCode::SUCCESS
        }
        Ok(Response::Saved(saved)) => {
            print_saved(&saved);
            ExitCode::SUCCESS
        }
        Ok(Response::Done) => ExitCode::SUCCESS,
        // The CLI never asks for these; they are the app's (Studio, Clips).
        Ok(
            Response::Profiles(_)
            | Response::Preview(_)
            | Response::Library(_)
            | Response::Levels(_),
        ) => {
            eprintln!("glint: unexpected answer");
            ExitCode::from(1)
        }
        Ok(Response::Failed(failure)) => {
            eprintln!("glint: {}", failure_text(&failure));
            ExitCode::from(1)
        }
        Err(error) => {
            eprintln!("glint: {error}");
            ExitCode::from(1)
        }
    }
}

fn failure_text(failure: &Failure) -> String {
    match failure {
        Failure::BufferEmpty => "nothing buffered yet".to_owned(),
        Failure::DiskFull => "disk full".to_owned(),
        Failure::Busy => "too many saves in progress".to_owned(),
        Failure::Io(why) => format!("not saved: {why}"),
        Failure::TooLong => "longer than the preset allows".to_owned(),
        Failure::WontFit => "does not fit the preset's size".to_owned(),
    }
}

fn mb(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1e6)
}

fn print_saved(saved: &Saved) {
    println!("{}", saved.path);
    println!(
        "  {:.2} s ({} asked), {} frames, {}",
        saved.duration_ms as f64 / 1000.0,
        saved.requested_ms / 1000,
        saved.frames,
        mb(saved.bytes)
    );
    let ack = if saved.ack_ms < 0.0 {
        "not measured".to_owned()
    } else {
        format!("{:.1} ms", saved.ack_ms)
    };
    println!(
        "  written {:.0} ms after the request; press cue audible at {ack}",
        saved.write_ms
    );
}

fn print_status(s: &Status) {
    let state = match s.state {
        State::Idle => "waiting for a game",
        State::Armed => "capturing",
        State::Recovering => "restarting capture",
        State::Paused => "paused",
    };
    println!("glint {} - {state}, up {} s", s.version, s.uptime_ms / 1000);
    if let Some(t) = &s.target {
        println!("  game     {} ({}, pid {})", t.name, t.exe, t.pid);
    }
    if let Some(e) = &s.encoder {
        println!(
            "  encoder  {} {:?} {}x{} {} fps {:?} {} kbit/s, {} frames",
            e.backend, e.codec, e.width, e.height, e.fps, e.rate_control, e.bitrate_kbps, e.frames
        );
    }
    let b = &s.buffer;
    println!(
        "  buffer   {:.1} s, {} in {} GOPs (caps {} s, {} MB)",
        b.span_ms as f64 / 1000.0,
        mb(b.bytes),
        b.gops,
        b.max_seconds,
        b.max_mb
    );
    for t in &s.audio {
        let state = match (t.live, t.silent) {
            (false, _) => "stopped",
            (true, true) => "silent",
            (true, false) => "recording",
        };
        println!(
            "  audio    {:?} {}: {state}, {:.1} s, gain {:.2}, {:?} {}, {:.1}% busy",
            t.role,
            t.name,
            t.buffered_ms as f64 / 1000.0,
            t.gain,
            t.codec,
            t.backend,
            f64::from(t.busy_permille) / 10.0
        );
    }
    if let Some(w) = &s.webcam {
        let state = if w.live { "recording" } else { "stopped" };
        println!(
            "  webcam   {}: {state}, {}x{} {} fps, {:.1} s, {}",
            w.device,
            w.width,
            w.height,
            w.fps,
            w.buffered_ms as f64 / 1000.0,
            w.backend
        );
    }
    for h in &s.hotkeys {
        let combo = if h.combo.is_empty() { "off" } else { &h.combo };
        let held = if h.registered || h.combo.is_empty() {
            ""
        } else {
            " (not registered)"
        };
        println!("  hotkey   {:?}: {combo}{held}", h.action);
    }
    println!("  cost     {}", cost(&s.perf));
    println!("  clips    {}", s.clips_root);
    if let Some(last) = &s.last_save {
        println!("  last     {}", last.path);
    }
    for p in &s.problems {
        println!("  problem  {}", problem_text(p));
    }
}

fn cost(p: &Perf) -> String {
    let load = p
        .encoder_percent
        .map_or(String::new(), |l| format!(", encoder {l}%"));
    format!(
        "picture {:.2} ms, encode {:.2} ms a frame{load}, {} dropped; service {:.1}% CPU, {} MB",
        f64::from(p.picture_us) / 1000.0,
        f64::from(p.encode_us) / 1000.0,
        p.dropped,
        f64::from(p.cpu_permille) / 10.0,
        p.memory_mb
    )
}

fn problem_text(problem: &Problem) -> String {
    match problem {
        Problem::ConfigInvalid(why) => format!("config.toml not applied: {why}"),
        Problem::HotkeyInvalid(action) => format!("{action:?} hotkey is not a valid key"),
        Problem::HotkeyTaken(action) => format!("{action:?} hotkey is taken by another app"),
        Problem::CaptureStalled => "no new frames for 3 s".to_owned(),
        Problem::PipelineFailed(why) => format!("capture stopped, retrying: {why}"),
        Problem::WrongTarget { focused_exe } => {
            format!("{focused_exe} is focused but not captured; retarget to switch")
        }
        Problem::SilentTrack { role, name } => {
            format!("{role:?} track {name} has been silent for 10 s")
        }
        Problem::AudioFailed { role, name, reason } => {
            format!("{role:?} track {name} is not recording: {reason}")
        }
        Problem::WebcamFailed(why) => format!("the camera is not recording: {why}"),
    }
}

mod doctor {
    //! `glint doctor` and `glint doctor --self-test`.

    use std::process::ExitCode;

    #[cfg(any(windows, test))]
    use glint_core::config::Config;
    #[cfg(windows)]
    use glint_core::ipc::Request;
    #[cfg(any(windows, test))]
    use glint_core::ipc::Response;

    #[cfg(any(windows, test))]
    use super::Unanswered;

    /// One line of the report.
    pub(crate) struct Line {
        pub ok: bool,
        pub what: &'static str,
        pub detail: String,
    }

    pub(crate) fn print(lines: &[Line]) {
        for line in lines {
            let mark = if line.ok { "ok  " } else { "FAIL" };
            println!("  {mark}  {:<14} {}", line.what, line.detail);
        }
    }

    pub(crate) fn run(self_test: bool) -> ExitCode {
        if self_test {
            return run_self_test();
        }
        println!("glint doctor {}", env!("CARGO_PKG_VERSION"));
        let lines = machine();
        print(&lines);
        if lines.iter().all(|l| l.ok) {
            ExitCode::SUCCESS
        } else {
            ExitCode::from(1)
        }
    }

    /// What game detection makes of every app with a window open now, judged as if
    /// it were in front: one line per process, its executable, the
    /// reason, and the 3D load of an app that needed it. Reads only: windows,
    /// processes, the registry, GPU counters. Titles are read to judge, never
    /// printed.
    #[cfg(windows)]
    pub(crate) fn games() -> ExitCode {
        use glint_core::games::{Verdict, classify};
        use glint_service::win::detect::{self, Detector};

        // As the service does: scaled, a full-screen window may read a pixel short.
        detect::see_physical_pixels();
        println!("glint doctor --games {}", env!("CARGO_PKG_VERSION"));
        let (config, read) = read_config();
        if !read.ok {
            print(&[read]);
        }
        let mut detector = Detector::default();
        let handles = detect::open_windows();
        // A first look starts the GPU counters' rate; the second, a second later,
        // has each unproven app's 3D load.
        for &handle in &handles {
            detector.window(handle);
        }
        std::thread::sleep(std::time::Duration::from_millis(1100));
        let mut seen: Vec<u32> = Vec::new();
        for handle in handles {
            let Some(window) = detector.window(handle) else {
                continue;
            };
            if seen.contains(&window.pid) {
                continue;
            }
            seen.push(window.pid);
            let (verdict, why) = classify(&window.facts, &config.games);
            let mark = if verdict == Verdict::Game {
                "game"
            } else {
                "app "
            };
            let gpu = window
                .facts
                .gpu
                .map(|load| format!(" (3D {load}%)"))
                .unwrap_or_default();
            println!("  {mark}  {:<40} {why:?}{gpu}", window.facts.exe);
        }
        // Windows' own game list, judged as each game would be in full screen: a
        // listed game that is not a game here is a name or folder rule to look at.
        // Also counted: how many are found by name or folder alone, without it.
        let listed = detect::windows_game_list();
        let alone = listed
            .iter()
            .filter(|path| {
                let exe = path.rsplit(['\\', '/']).next().unwrap_or(path);
                let facts = glint_core::games::Foreground {
                    exe: exe.to_owned(),
                    visible: true,
                    covers_monitor: true,
                    path: (*path).clone(),
                    ..glint_core::games::Foreground::default()
                };
                classify(&facts, &config.games).0 == Verdict::Game
            })
            .count();
        println!(
            "  Windows' game list: {} ({alone} found without it)",
            listed.len()
        );
        for path in &listed {
            let exe = path.rsplit(['\\', '/']).next().unwrap_or(path);
            let facts = glint_core::games::Foreground {
                exe: exe.to_owned(),
                visible: true,
                covers_monitor: true,
                large: true,
                path: path.clone(),
                listed: true,
                ..glint_core::games::Foreground::default()
            };
            let (verdict, why) = classify(&facts, &config.games);
            if verdict != Verdict::Game {
                println!("  app   {exe:<40} {why:?}");
            }
        }
        ExitCode::SUCCESS
    }

    #[cfg(not(windows))]
    pub(crate) fn games() -> ExitCode {
        println!("Glint detects games on Windows only");
        ExitCode::from(1)
    }

    fn run_self_test() -> ExitCode {
        println!("glint doctor --self-test {}", env!("CARGO_PKG_VERSION"));
        println!(
            "  synthetic capture -> software H.264 -> replay buffer -> save over {} -> parse",
            if cfg!(windows) {
                "the named pipe"
            } else {
                "an in-process pipe"
            }
        );
        let report = self_test_report();
        for check in &report.checks {
            let mark = if check.passed { "ok  " } else { "FAIL" };
            println!("  {mark}  {}: {}", check.name, check.detail);
        }
        println!("  numbers");
        for (name, value) in &report.numbers {
            println!("        {name}: {value}");
        }
        if report.passed() {
            println!("  self-test passed");
            ExitCode::SUCCESS
        } else {
            println!("  self-test FAILED");
            ExitCode::from(1)
        }
    }

    #[cfg(not(windows))]
    fn self_test_report() -> glint_service::selftest::Report {
        glint_service::selftest::run_in_memory(
            glint_service::selftest::Params::default(),
            std::sync::Arc::new(glint_core::calendar::UtcWallClock),
        )
    }

    #[cfg(windows)]
    fn self_test_report() -> glint_service::selftest::Report {
        use glint_service::selftest::{self, Params, Stream};
        use glint_service::win::{pipe, time::LocalWallClock};
        use std::sync::Arc;
        use std::time::Duration;

        let variant = format!("selftest-{}", std::process::id());
        let listener = pipe::name(Some(&variant))
            .and_then(|name| pipe::PipeListener::new(&name).map(|l| (name, l)));
        match listener {
            Ok((name, listener)) => selftest::run(
                Params::default(),
                listener,
                &move || {
                    pipe::connect(&name, Duration::from_secs(2))
                        .map(|f| Box::new(f) as Box<dyn Stream>)
                },
                Arc::new(LocalWallClock),
            ),
            Err(error) => {
                eprintln!("glint: named pipe: {error}; using an in-process pipe");
                selftest::run_in_memory(Params::default(), Arc::new(LocalWallClock))
            }
        }
    }

    #[cfg(not(windows))]
    fn machine() -> Vec<Line> {
        vec![Line {
            ok: false,
            what: "platform",
            detail: "Glint runs on Windows; only --self-test works here".into(),
        }]
    }

    #[cfg(windows)]
    fn machine() -> Vec<Line> {
        let (config, read) = read_config();
        let mut lines = vec![read];
        let mut line = |ok: bool, what: &'static str, detail: String| {
            lines.push(Line { ok, what, detail });
        };

        gpu(&config, &mut line);

        // Capture.
        let wgc = glint_capture::wgc::is_supported();
        line(
            wgc,
            "capture",
            if wgc {
                "Windows Graphics Capture available".into()
            } else {
                "Windows Graphics Capture unavailable".into()
            },
        );

        // Audio output for cues.
        match glint_audio::wasapi::probe() {
            Ok(detail) => line(true, "sound", detail),
            Err(error) => line(false, "sound", error),
        }

        // Video decoders: FFmpeg's take what Windows' cannot (HEVC without the
        // Store's extension, say). Only loaded here, nothing decoded.
        match glint_encode::ff::version() {
            Ok(version) => {
                let order = glint_encode::ff_plan::order(glint_encode::ff::first());
                line(true, "decoders", format!("{order:?}, FFmpeg {version}"));
            }
            // Glint works without them, as it did before them.
            Err(error) => line(true, "decoders", format!("Windows only: {error}")),
        }

        tracks(&config, &mut line);
        places(&config, &mut line);
        lines.push(service(&super::call(&Request::Status { sources: true })));
        lines
    }

    /// `config.toml` as it is now, and its line.
    #[cfg(windows)]
    fn read_config() -> (Config, Line) {
        let path = glint_core::paths::config_file();
        config(&path, std::fs::read_to_string(&path))
    }

    /// The settings the rest is judged by, and the line that says where they are from.
    #[cfg(any(windows, test))]
    fn config(path: &std::path::Path, read: std::io::Result<String>) -> (Config, Line) {
        let path = path.display();
        let line = |ok: bool, detail: String| Line {
            ok,
            what: "config",
            detail,
        };
        let text = match read {
            Ok(text) => text,
            Err(error) => {
                let unwritten = error.kind() == std::io::ErrorKind::NotFound;
                let detail = if unwritten {
                    format!("{path} (not yet written; defaults)")
                } else {
                    format!("{path}: {error}")
                };
                return (Config::default(), line(unwritten, detail));
            }
        };
        match glint_core::schema::load::<Config>(&text) {
            Ok(loaded) => {
                let unknown = if loaded.unknown_keys.is_empty() {
                    String::new()
                } else {
                    format!(", unknown keys ignored: {}", loaded.unknown_keys.join(", "))
                };
                let config = loaded.value.sanitized();
                (config, line(true, format!("{path}{unknown}")))
            }
            Err(error) => (Config::default(), line(false, format!("{path}: {error}"))),
        }
    }

    /// The service's line, from what it answered.
    #[cfg(any(windows, test))]
    fn service(answer: &Result<Response, Unanswered>) -> Line {
        let (ok, detail) = match answer {
            Ok(Response::Status(status)) => {
                let taken: Vec<&str> = status
                    .hotkeys
                    .iter()
                    .filter(|h| !h.registered && !h.combo.is_empty())
                    .map(|h| h.combo.as_str())
                    .collect();
                let running = format!("running {}, {:?}", status.version, status.state);
                if taken.is_empty() {
                    (true, running)
                } else {
                    let taken = taken.join(", ");
                    (false, format!("{running}, hotkeys taken: {taken}"))
                }
            }
            Ok(other) => (false, format!("unexpected answer {other:?}")),
            Err(error) => (matches!(error, Unanswered::NotRunning), error.to_string()),
        };
        Line {
            ok,
            what: "service",
            detail,
        }
    }

    /// The GPU, and a short encode on it.
    #[cfg(windows)]
    fn gpu(config: &glint_core::config::Config, line: &mut impl FnMut(bool, &'static str, String)) {
        use glint_encode::Settings;

        // GPU and encoder.
        match glint_capture::d3d::create_device() {
            Ok(device) => {
                line(true, "GPU", glint_capture::d3d::adapter_name(&device));
                // The encoders this machine offers, and the one Glint records with
                // (the choice, or the first that opens), tried for real.
                let offers = glint_encode::gpu::offers();
                line(
                    !offers.is_empty(),
                    "encoders",
                    if offers.is_empty() {
                        "none found".to_owned()
                    } else {
                        offers
                            .iter()
                            .map(|o| format!("{:?} {:?}", o.choice, o.codecs))
                            .collect::<Vec<_>>()
                            .join(", ")
                    },
                );
                if let Ok(version) = glint_encode::amf::runtime_version() {
                    line(true, "AMF", version);
                }
                let mut encode = config.encode.clone();
                encode.keyframe_seconds = 1.0;
                let settings = Settings::from_config(&encode, 1920, 1080, 60);
                match glint_encode::gpu::probe(&device, encode.encoder, settings, 120) {
                    Ok(p) => {
                        line(
                            p.packets == p.frames && p.keyframes == 2,
                            "encode",
                            format!(
                                "{} {:?} 1920x1080: {} frames in {:.0} ms ({:.0} fps), {} keyframes, {}",
                                p.backend,
                                p.settings.codec,
                                p.frames,
                                p.elapsed.as_secs_f64() * 1000.0,
                                f64::from(p.frames) / p.elapsed.as_secs_f64().max(1e-9),
                                p.keyframes,
                                super::mb(p.bytes as u64)
                            ),
                        );
                        // The encoder may refuse part of the depth and open
                        // without it, or another may have opened in its place:
                        // say so, the settings still claim it.
                        let asked = Settings {
                            codec: p.settings.codec,
                            ..settings
                        };
                        line(
                            p.settings == asked,
                            "encode settings",
                            if p.settings == asked {
                                "all taken".to_owned()
                            } else {
                                format!(
                                    "refused, opened without: {:?} {:?} {:?}",
                                    settings.rate_control, settings.depth, settings.color
                                )
                            },
                        );
                    }
                    Err(error) => line(false, "encode", error.to_string()),
                }
            }
            Err(error) => line(false, "GPU", error.to_string()),
        }
    }

    /// The audio tracks, the apps they follow, and the cameras.
    #[cfg(windows)]
    fn tracks(
        config: &glint_core::config::Config,
        line: &mut impl FnMut(bool, &'static str, String),
    ) {
        // Audio tracks: the AAC encoder, and the mic's name without opening
        // it. Process loopback needs Windows 10 2004 (build 19041) or later.
        {
            use glint_encode::audio::AudioEncoder;
            let bitrate = config.audio.bitrate_kbps * 1000;
            match glint_encode::mf::MfAac::new(bitrate) {
                Ok(mut aac) => {
                    let packets = aac.encode(&[0.0; 4096 * 2]).map(|p| p.len());
                    line(
                        packets.as_ref().is_ok_and(|n| *n > 0),
                        "AAC",
                        format!(
                            "{} at {} kbit/s: {:?} packets from 4096 frames",
                            aac.backend(),
                            config.audio.bitrate_kbps,
                            packets
                        ),
                    );
                }
                Err(error) => line(false, "AAC", error.to_string()),
            }
        }
        line(
            true,
            "audio tracks",
            format!(
                "game {}, mic {}, apps [{}]",
                if config.audio.game.enabled {
                    "on"
                } else {
                    "off"
                },
                if config.audio.mic.enabled {
                    "on"
                } else {
                    "off"
                },
                config
                    .audio
                    .apps
                    .iter()
                    .map(|a| a.exe.clone())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        );
        let apps: Vec<String> = config
            .audio
            .apps
            .iter()
            .map(|a| a.exe.trim().to_ascii_lowercase())
            .filter(|e| !e.is_empty())
            .collect();
        if !apps.is_empty() {
            let running = glint_service::win::detect::running_apps(&apps, &mut Default::default());
            line(
                true,
                "apps running",
                running
                    .iter()
                    .map(|a| format!("{} (pid {})", a.name, a.pid))
                    .collect::<Vec<_>>()
                    .join(", "),
            );
        }

        // Cameras, listed without turning one on.
        let cameras = glint_capture::camera::cameras();
        line(
            !config.webcam.enabled || !cameras.is_empty(),
            "cameras",
            format!(
                "{}; recording {}",
                if cameras.is_empty() {
                    "none".to_owned()
                } else {
                    cameras.join(", ")
                },
                if config.webcam.enabled { "on" } else { "off" }
            ),
        );

        // Mics, listed without opening one; one chosen by name should be among them.
        let inputs = glint_audio::capture::inputs();
        let chosen = config.audio.mic.device.trim();
        line(
            chosen.is_empty() || inputs.iter().any(|n| n.eq_ignore_ascii_case(chosen)),
            "mics",
            format!(
                "{}; recording {}",
                if inputs.is_empty() {
                    "none".to_owned()
                } else {
                    inputs.join(", ")
                },
                if chosen.is_empty() {
                    "the default"
                } else {
                    chosen
                }
            ),
        );
    }

    /// Where logs and clips go.
    #[cfg(windows)]
    fn places(
        config: &glint_core::config::Config,
        line: &mut impl FnMut(bool, &'static str, String),
    ) {
        use glint_core::paths;

        // Paths.
        let root = if config.clips.folder.trim().is_empty() {
            glint_service::win::platform::videos_root()
        } else {
            std::path::PathBuf::from(&config.clips.folder)
        };
        line(true, "logs", paths::log_dir().display().to_string());
        let writable = std::fs::create_dir_all(&root).and_then(|()| {
            let probe = root.join(format!(".glint-doctor.{}.tmp", std::process::id()));
            std::fs::write(&probe, b"")?;
            std::fs::remove_file(&probe)
        });
        let free = free_space(&root)
            .map(|b| format!(", {:.1} GB free", b as f64 / 1e9))
            .unwrap_or_default();
        match writable {
            Ok(()) => line(true, "clips", format!("{}{free}", root.display())),
            Err(error) => line(false, "clips", format!("{}: {error}", root.display())),
        }
    }

    #[cfg(windows)]
    fn free_space(path: &std::path::Path) -> Option<u64> {
        glint_service::win::disk::free_bytes(path)
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use glint_core::ipc::IpcError;

        /// What a service told of itself, or what kept it from it.
        fn says(answer: &Result<Response, Unanswered>) -> bool {
            service(answer).ok
        }

        /// A service that was not started is nothing wrong. One that is there and cannot
        /// be spoken to is what the doctor was asked about.
        #[test]
        fn a_service_that_cannot_be_spoken_to_fails() {
            assert!(says(&Ok(Response::Status(Box::default()))));
            assert!(says(&Err(Unanswered::NotRunning)));
            let old = IpcError::Version {
                ours: 38,
                theirs: 37,
            };
            assert!(!says(&Err(Unanswered::Failed(old.to_string()))));
            assert!(!says(&Ok(Response::Done)));
        }

        /// A file nobody wrote yet stands for the defaults. One that is there and is not
        /// read does not: an editor saved it as UTF-16, another program holds it.
        #[test]
        fn a_config_that_cannot_be_read_fails() {
            use std::io::{Error, ErrorKind, Read};
            let path = std::path::Path::new("config.toml");
            let ok = |read| config(path, read).1.ok;
            assert!(ok(Err(Error::from(ErrorKind::NotFound))));
            assert!(ok(Ok("version = 1".to_owned())));
            assert!(!ok(Ok("version = ".to_owned())));
            assert!(!ok(Err(Error::from(ErrorKind::PermissionDenied))));
            let utf16: Vec<u8> = "\u{feff}version = 1"
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect();
            let mut text = String::new();
            assert!(!ok((&utf16[..]).read_to_string(&mut text).map(|_| text)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cost_reads_as_one_line() {
        let perf = Perf {
            picture_us: 310,
            encode_us: 1_250,
            encoder_percent: Some(12),
            dropped: 3,
            cpu_permille: 14,
            memory_mb: 420,
        };
        assert_eq!(
            cost(&perf),
            "picture 0.31 ms, encode 1.25 ms a frame, encoder 12%, 3 dropped; service 1.4% CPU, 420 MB"
        );
    }
}
