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

use glint_core::ipc::{Failure, Problem, Request, Response, Saved, State, Status};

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

#[cfg(windows)]
fn call(request: &Request) -> Result<Response, String> {
    use std::time::Duration;
    let name = glint_service::win::pipe::name(None).map_err(|e| e.to_string())?;
    let mut stream =
        glint_service::win::pipe::connect(&name, Duration::from_secs(1)).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                "the Glint service is not running".to_owned()
            } else {
                format!("cannot reach the service: {error}")
            }
        })?;
    glint_core::ipc::call(&mut stream, request).map_err(|e| e.to_string())
}

#[cfg(not(windows))]
fn call(_request: &Request) -> Result<Response, String> {
    Err("the Glint service runs on Windows only".to_owned())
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
    let p = &s.perf;
    let load = p
        .encoder_percent
        .map_or(String::new(), |l| format!(", encoder {l}%"));
    println!(
        "  cost     picture {:.2} ms, encode {:.2} ms a frame{load}, {} dropped;          service {:.1}% CPU, {} MB",
        f64::from(p.picture_us) / 1000.0,
        f64::from(p.encode_us) / 1000.0,
        p.dropped,
        f64::from(p.cpu_permille) / 10.0,
        p.memory_mb
    );
    println!("  clips    {}", s.clips_root);
    if let Some(last) = &s.last_save {
        println!("  last     {}", last.path);
    }
    for p in &s.problems {
        println!("  problem  {}", problem_text(p));
    }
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
        use glint_core::config::Config;
        use glint_core::games::{Verdict, classify};
        use glint_core::paths;
        use glint_core::schema::load;
        use glint_service::win::detect::{self, Detector};

        println!("glint doctor --games {}", env!("CARGO_PKG_VERSION"));
        let config = std::fs::read_to_string(paths::data_dir().join("config.toml"))
            .ok()
            .and_then(|text| load::<Config>(&text).ok())
            .map(|loaded| loaded.value)
            .unwrap_or_default();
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
    pub fn games() -> ExitCode {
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
        use glint_core::config::Config;
        use glint_core::paths;
        use glint_core::schema::load;

        let mut lines = Vec::new();
        let mut line = |ok: bool, what: &'static str, detail: String| {
            lines.push(Line { ok, what, detail });
        };

        // Config.
        let config_path = paths::data_dir().join("config.toml");
        let config = if let Ok(text) = std::fs::read_to_string(&config_path) {
            match load::<Config>(&text) {
                Ok(loaded) => {
                    let unknown = if loaded.unknown_keys.is_empty() {
                        String::new()
                    } else {
                        format!(", unknown keys ignored: {}", loaded.unknown_keys.join(", "))
                    };
                    line(
                        true,
                        "config",
                        format!("{}{unknown}", config_path.display()),
                    );
                    loaded.value.sanitized()
                }
                Err(error) => {
                    line(
                        false,
                        "config",
                        format!("{}: {error}", config_path.display()),
                    );
                    Config::default()
                }
            }
        } else {
            line(
                true,
                "config",
                format!("{} (not yet written; defaults)", config_path.display()),
            );
            Config::default()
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

        tracks(&config, &mut line);
        places(&config, &mut line);
        lines
    }

    /// The GPU, and a short encode on it.
    #[cfg(windows)]
    fn gpu(config: &glint_core::config::Config, line: &mut impl FnMut(bool, &'static str, String)) {
        use glint_encode::Settings;

        // GPU and encoder.
        match glint_capture::d3d::create_device() {
            Ok(device) => {
                line(true, "GPU", glint_capture::d3d::adapter_name(&device));
                match glint_encode::amf::runtime_version() {
                    Ok(version) => {
                        line(true, "AMF", version);
                        let mut encode = config.encode.clone();
                        encode.keyframe_seconds = 1.0;
                        let settings = Settings::from_config(&encode, 1920, 1080, 60);
                        match glint_encode::amf::probe(&device, settings, 120) {
                            Ok(p) => {
                                line(
                                    p.packets == p.frames && p.keyframes == 2,
                                    "encode",
                                    format!(
                                        "{:?} 1920x1080: {} frames in {:.0} ms ({:.0} fps), {} keyframes, {}",
                                        settings.codec,
                                        p.frames,
                                        p.elapsed.as_secs_f64() * 1000.0,
                                        f64::from(p.frames) / p.elapsed.as_secs_f64().max(1e-9),
                                        p.keyframes,
                                        super::mb(p.bytes as u64)
                                    ),
                                );
                                // The encoder may refuse part of the depth and open
                                // without it: say so, the settings still
                                // claim it.
                                line(
                                    p.settings == settings,
                                    "encode settings",
                                    if p.settings == settings {
                                        format!("all taken, {:?} in", p.input)
                                    } else {
                                        format!(
                                            "refused, opened without: {:?} {:?} {:?}, {:?} in",
                                            settings.rate_control,
                                            settings.depth,
                                            settings.color,
                                            p.input
                                        )
                                    },
                                );
                            }
                            Err(error) => line(false, "encode", error.to_string()),
                        }
                    }
                    Err(error) => line(
                        false,
                        "AMF",
                        format!("{error} (Glint needs an AMD GPU for now)"),
                    ),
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
            let running = glint_service::win::detect::running_apps(&apps);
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
    }

    /// Where logs and clips go, and the service.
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

        // Service.
        match super::call(&glint_core::ipc::Request::Status { sources: true }) {
            Ok(glint_core::ipc::Response::Status(status)) => {
                let taken: Vec<String> = status
                    .hotkeys
                    .iter()
                    .filter(|h| !h.registered && !h.combo.is_empty())
                    .map(|h| h.combo.clone())
                    .collect();
                line(
                    taken.is_empty(),
                    "service",
                    format!(
                        "running {}, {:?}{}",
                        status.version,
                        status.state,
                        if taken.is_empty() {
                            String::new()
                        } else {
                            format!(", hotkeys taken: {}", taken.join(", "))
                        }
                    ),
                );
            }
            Ok(other) => line(false, "service", format!("unexpected answer {other:?}")),
            Err(error) => line(true, "service", error),
        }
    }

    #[cfg(windows)]
    fn free_space(path: &std::path::Path) -> Option<u64> {
        glint_service::win::disk::free_bytes(path)
    }
}
