//! Property tests over the service's pure state machine: random scripts of
//! what happens (games and apps focused, windows vanishing, pipelines starting and
//! stopping, saves, buffers, the tray) checked against the rules each fixed bug
//! broke. Seeds are fixed and time comes from the script, never the clock.

use std::path::PathBuf;
use std::time::Duration;

use glint_core::clock::Timestamp;
use glint_core::config::Config;
use glint_core::games::Foreground;
use glint_core::ipc::{HotkeyAction, Request, State};
use glint_core::media::{Codec, RateControl, StreamInfo};
use glint_encode::Settings;
use glint_service::logic::machine::{
    Effect, Env, FOLLOW_AFTER, Facts, Input, Machine, Signal, TrayCommand, Window,
};
use glint_service::logic::news::{PipelineError, PipelineEvent};
use proptest::prelude::*;
use proptest::test_runner::{Config as ProptestConfig, RngSeed};

fn config(cases: u32) -> ProptestConfig {
    ProptestConfig {
        cases,
        rng_seed: RngSeed::Fixed(0x6C69_6E74),
        failure_persistence: None,
        ..ProptestConfig::default()
    }
}

/// The windows a script focuses: three games (one installed in a library, two
/// by name), and two apps that are never games.
const EXES: [&str; 5] = [
    "One.exe",
    "Two.exe",
    "Three.exe",
    "chrome.exe",
    "Discord.exe",
];

fn window(exe: usize, handle: isize) -> Window {
    let exe = EXES[exe % EXES.len()];
    Window {
        facts: Foreground {
            exe: exe.into(),
            visible: true,
            covers_monitor: true,
            path: format!(r"D:\SteamLibrary\steamapps\common\{exe}"),
            ..Foreground::default()
        },
        name: exe.trim_end_matches(".exe").into(),
        pid: u32::try_from(exe.len()).unwrap_or(0) + 100,
        handle,
        monitor: 1,
    }
}

fn started() -> PipelineEvent {
    PipelineEvent::Started {
        stream: StreamInfo {
            codec: Codec::Hevc,
            width: 1920,
            height: 1080,
            fps: 60,
            color: glint_core::media::Color::default(),
        },
        backend: "test".into(),
        settings: Settings {
            codec: Codec::Hevc,
            rate_control: RateControl::Cbr,
            bitrate: 20_000_000,
            peak: 20_000_000,
            depth: None,
            color: glint_core::media::Color::default(),
            qp: 23,
            fps: 60,
            gop_frames: 60,
            width: 1920,
            height: 1080,
        },
        buffer_cleared: false,
    }
}

/// One thing that happens, before it is tied to the machine's pipeline ids.
#[derive(Clone, Debug)]
enum Event {
    /// A window is in front (or nothing), the captured one alive or not.
    Focus {
        exe: Option<usize>,
        handle: isize,
        alive: bool,
    },
    /// The newest pipeline reports it started.
    Started,
    /// The newest pipeline stopped: its window closed, or it failed.
    Stopped { closed: bool },
    /// A save hotkey, or a CLI save of some length.
    Save { secondary: bool, cli: Option<u32> },
    /// The buffer holds this many seconds.
    Buffered(u64),
    /// A config with another buffer length arrives.
    Buffer(u32),
    /// Pause or resume from the tray.
    Pause(bool),
}

fn event() -> impl Strategy<Value = Event> {
    prop_oneof![
        6 => (prop::option::of(0usize..5), 1isize..4, prop::bool::weighted(0.8))
            .prop_map(|(exe, handle, alive)| Event::Focus { exe, handle, alive }),
        3 => Just(Event::Started),
        1 => any::<bool>().prop_map(|closed| Event::Stopped { closed }),
        2 => (any::<bool>(), prop::option::of(0u32..2000))
            .prop_map(|(secondary, cli)| Event::Save { secondary, cli }),
        1 => (0u64..2000).prop_map(Event::Buffered),
        1 => (0u32..2000).prop_map(Event::Buffer),
        1 => any::<bool>().prop_map(Event::Pause),
    ]
}

/// One step of a script: what the machine captured before it, the input, the
/// facts and the effects.
type Step = (Option<Window>, Input, Facts, Vec<Effect>);

/// What a script did, step by step.
struct Run {
    steps: Vec<Step>,
    /// The machine's state before each step.
    modes: Vec<State>,
}

/// Plays `events` into a fresh machine (`desktop`: capture the desktop when no
/// game runs), returning every step and the effects it gave.
fn play(desktop: bool, buffer: u32, events: &[Event]) -> (Machine, Run) {
    let mut config = Config::default();
    config.audio.game.enabled = false;
    config.audio.mic.enabled = false;
    config.capture.desktop = desktop;
    config.buffer.seconds = buffer;
    let env = Env {
        default_clips_root: PathBuf::from("clips"),
        undo: Duration::from_secs(6),
        reference_dir: PathBuf::from("reference"),
        pace: glint_overlay::preview::Pace::of(&glint_core::tokens::Tokens::builtin()),
    };
    let (mut m, _) = Machine::new(config, env, Timestamp::ZERO);
    let mut steps = Vec::new();
    let mut modes = Vec::new();
    let mut newest = None;
    let mut ms = 1000u64;
    let mut request = 0;
    for e in events {
        ms += 250;
        let now = Timestamp::from_nanos(ms * 1_000_000);
        let (input, alive) = match e {
            Event::Focus { exe, handle, alive } => {
                (Input::Foreground(exe.map(|x| window(x, *handle))), *alive)
            }
            Event::Started => match newest {
                Some(id) => (Input::Pipeline(id, started()), true),
                None => continue,
            },
            Event::Stopped { closed } => match newest {
                Some(id) => {
                    let why = if *closed {
                        PipelineError::TargetClosed
                    } else {
                        PipelineError::Encode("test".into())
                    };
                    (Input::Pipeline(id, PipelineEvent::Stopped(Err(why))), true)
                }
                None => continue,
            },
            Event::Save { secondary, cli } => {
                let action = if *secondary {
                    HotkeyAction::SaveSecondary
                } else {
                    HotkeyAction::Save
                };
                let hotkey = Input::Hotkey {
                    action,
                    at: now,
                    focused: None,
                };
                request += 1;
                let input = cli.map_or(hotkey, |seconds| {
                    Input::Request(request, Request::Save { seconds })
                });
                (input, true)
            }
            Event::Buffered(s) => (Input::Buffered(Duration::from_secs(*s)), true),
            Event::Buffer(s) => {
                let mut c = m.config().clone();
                c.buffer.seconds = *s;
                (Input::Config(Ok(Box::new(c))), true)
            }
            Event::Pause(pause) => {
                let command = if *pause {
                    TrayCommand::Pause
                } else {
                    TrayCommand::Resume
                };
                (Input::Tray(command), true)
            }
        };
        let facts = Facts {
            now,
            target_alive: alive,
        };
        let before = m.target().cloned();
        modes.push(m.mode());
        let fx = m.step(input.clone(), facts);
        for f in &fx {
            if let Effect::StartPipeline { id, .. } = f {
                newest = Some(*id);
            }
        }
        steps.push((before, input, facts, fx));
    }
    (m, Run { steps, modes })
}

fn starts(fx: &[Effect]) -> Vec<(u64, &Window)> {
    fx.iter()
        .filter_map(|e| {
            if let Effect::StartPipeline { id, target, .. } = e {
                Some((*id, target.as_ref()))
            } else {
                None
            }
        })
        .collect()
}

proptest! {
    #![proptest_config(config(256))]

    /// d22819d: a second game is flagged once per capture, not on every switch.
    /// Between two arms, each focused app is warned about at most once.
    #[test]
    fn a_second_game_is_flagged_once_per_capture(events in prop::collection::vec(event(), 1..80)) {
        let (_, run) = play(false, 120, &events);
        let mut flagged: Vec<String> = Vec::new();
        for (_, _, _, fx) in &run.steps {
            if !starts(fx).is_empty() {
                flagged.clear();
            }
            for f in fx {
                if let Effect::Signal(Signal::WrongTarget { focused, .. }) = f {
                    prop_assert!(!flagged.contains(focused), "{} flagged twice", focused);
                    flagged.push(focused.clone());
                }
            }
        }
    }

    /// capture leaves a game that is still there for another only once
    /// the other has stayed in front: the reports since one at least FOLLOW_AFTER
    /// ago all named it. A glance in between starts its wait over.
    #[test]
    fn capture_follows_only_a_game_that_stayed_in_front(events in prop::collection::vec(event(), 1..80)) {
        let (_, run) = play(false, 120, &events);
        let mut reports: Vec<(Timestamp, Option<u32>)> = Vec::new();
        for (before, input, facts, fx) in &run.steps {
            let Input::Foreground(window) = input else { continue };
            reports.push((facts.now, window.as_ref().map(|w| w.pid)));
            let Some(before) = before.as_ref().filter(|b| !b.is_desktop()) else { continue };
            if !facts.target_alive {
                continue; // gone: the next game is taken at once
            }
            for (_, t) in starts(fx) {
                if t.pid == before.pid {
                    continue;
                }
                let run_start = reports
                    .iter()
                    .rposition(|(_, pid)| *pid != Some(t.pid))
                    .map_or(0, |i| i + 1);
                let since = reports[run_start].0;
                prop_assert!(
                    facts.now - since >= FOLLOW_AFTER,
                    "followed {} after {:?} in front", t.name, facts.now - since
                );
            }
        }
    }

    /// 13a1db0: a vanished game window does not flick capture to the desktop and
    /// back. On the tick its window is found gone, the desktop is not started.
    #[test]
    fn a_vanished_window_does_not_flick_to_the_desktop(events in prop::collection::vec(event(), 1..80)) {
        let (_, run) = play(true, 120, &events);
        for (before, input, facts, fx) in &run.steps {
            let lost = before.as_ref().is_some_and(|t| !t.is_desktop())
                && !facts.target_alive
                && matches!(input, Input::Foreground(None));
            for (_, t) in starts(fx) {
                prop_assert!(!(lost && t.is_desktop()), "flicked to the desktop from {:?}", before);
            }
        }
    }

    /// 009fc22: a captured window that is gone is dropped on the tick it is found
    /// gone: after that tick the machine no longer holds it as its target. While
    /// paused the target is kept on purpose; resume checks it.
    #[test]
    fn a_captured_window_that_is_gone_is_dropped(
        desktop in any::<bool>(),
        events in prop::collection::vec(event(), 1..80),
    ) {
        let (_, run) = play(desktop, 120, &events);
        for (pair, mode) in run.steps.windows(2).zip(&run.modes) {
            let (before, input, facts, fx) = &pair[0];
            let after = &pair[1].0;
            let Some(gone) = before.as_ref().filter(|t| !t.is_desktop()) else { continue };
            if *mode != State::Paused && !facts.target_alive && matches!(input, Input::Foreground(_)) {
                let kept = after.as_ref().is_some_and(|t| t == gone) && starts(fx).is_empty();
                prop_assert!(!kept, "{} kept after its window went: {:?}", gone.name, fx);
            }
        }
    }

    /// a21591c: a game's render load is its own busiest 3D engine. Another
    /// process never counts, even one whose id starts with the game's (pid 12
    /// against 123); engines are not summed; a reading that is not a number
    /// counts as idle; the load is a percentage.
    #[test]
    fn a_load_is_the_processs_own_busiest_engine(
        pid in 1u32..200,
        engines in prop::collection::vec(
            (0u32..4, 0usize..6, prop_oneof![8 => -50.0f64..250.0, 1 => Just(f64::NAN), 1 => Just(f64::INFINITY)]),
            0..12,
        ),
    ) {
        use glint_service::logic::gpu::{render_load, video_encode_load};
        const KINDS: [&str; 6] = ["3D", "Graphics_1", "VideoEncode", "VideoCodec", "Copy", "VideoDecode"];
        // The game's own id, one that starts with it, one it starts with, another.
        let pids = [pid, pid * 10 + 3, pid / 10, pid + 1];
        let instances: Vec<(String, f64)> = engines
            .iter()
            .map(|&(who, kind, load)| {
                (format!("pid_{}_luid_0x0_0xD1A5_phys_0_eng_{who}_engtype_{}", pids[who as usize], KINDS[kind]), load)
            })
            .collect();
        let expect = |kinds: &[usize]| {
            engines
                .iter()
                .filter(|&&(who, kind, _)| pids[who as usize] == pid && kinds.contains(&kind))
                .map(|&(_, _, load)| if load.is_finite() { load.clamp(0.0, 100.0) } else { 0.0 })
                .fold(None, |best: Option<f64>, v| Some(best.map_or(v, |b| b.max(v))))
                .map(|v| v as f32)
        };
        prop_assert_eq!(render_load(pid, &instances), expect(&[0, 1]));
        prop_assert_eq!(video_encode_load(pid, &instances), expect(&[2, 3]));
    }

    /// 47893db: a save never asks for more than the buffer holds by its length,
    /// whatever lengths the buffer passed through; a hotkey longer than the buffer
    /// asks for the whole buffer.
    #[test]
    fn a_save_never_outlasts_the_buffer(
        buffer in 5u32..1800,
        events in prop::collection::vec(event(), 1..80),
    ) {
        let (_, run) = play(false, buffer, &events);
        let mut most = buffer;
        for (_, input, _, fx) in &run.steps {
            if let Input::Config(Ok(c)) = input {
                most = c.buffer.seconds.clamp(5, 1800);
            }
            for f in fx {
                if let Effect::Save(order) = f {
                    prop_assert!(order.seconds >= 1 && order.seconds <= most, "{} > {}", order.seconds, most);
                }
            }
        }
    }

    /// Pipeline ids only go up, and a new pipeline starts only after the one
    /// before it was told to stop or had stopped on its own: never two at once.
    #[test]
    fn one_pipeline_at_a_time_with_rising_ids(
        desktop in any::<bool>(),
        events in prop::collection::vec(event(), 1..80),
    ) {
        let (_, run) = play(desktop, 120, &events);
        let mut running: Option<u64> = None;
        let mut last = 0;
        for (_, input, _, fx) in &run.steps {
            if let (Input::Pipeline(id, PipelineEvent::Stopped(_)), Some(r)) = (input, running)
                && *id == r
            {
                running = None;
            }
            for f in fx {
                if let Effect::StopPipeline(id) = f
                    && Some(*id) == running
                {
                    running = None;
                }
                if let Effect::StartPipeline { id, .. } = f {
                    prop_assert!(*id > last, "id {} after {}", id, last);
                    prop_assert!(running.is_none(), "{} started while {:?} runs", id, running);
                    last = *id;
                    running = Some(*id);
                }
            }
        }
    }

    /// The machine is a function: the same script gives the same effects.
    #[test]
    fn the_same_script_gives_the_same_effects(events in prop::collection::vec(event(), 1..60)) {
        let (a, ra) = play(true, 60, &events);
        let (b, rb) = play(true, 60, &events);
        prop_assert_eq!(a.mode(), b.mode());
        for ((_, _, _, x), (_, _, _, y)) in ra.steps.iter().zip(&rb.steps) {
            prop_assert_eq!(x, y);
        }
    }

    /// 8237855: quitting from the tray closes the app, and only then, before the
    /// service shuts down; any other way of stopping leaves the app alone.
    #[test]
    fn only_the_trays_quit_closes_the_app(
        events in prop::collection::vec(event(), 0..40),
        tray in any::<bool>(),
    ) {
        let (mut m, run) = play(false, 120, &events);
        for (_, _, _, fx) in &run.steps {
            prop_assert!(!fx.contains(&Effect::CloseApp));
        }
        let input = if tray { Input::Tray(TrayCommand::Quit) } else { Input::Quit };
        let fx = m.step(input, Facts { now: Timestamp::from_nanos(u64::MAX / 2), target_alive: true });
        let close = fx.iter().position(|e| *e == Effect::CloseApp);
        let shut = fx.iter().position(|e| *e == Effect::Shutdown);
        prop_assert!(shut.is_some());
        if tray {
            prop_assert!(close.is_some() && close < shut, "{:?}", fx);
        } else {
            prop_assert!(close.is_none());
        }
    }
}

/// Pausing and resuming from any state is exhaustive over every short script of
/// the tray's two commands and a game arriving (3^6 = 729 scripts): a paused
/// machine starts no pipeline, and resuming leaves pause.
#[test]
fn pause_holds_until_resume() {
    let alphabet = 3usize;
    for code in 0..alphabet.pow(6) {
        let mut events = Vec::new();
        let mut c = code;
        for _ in 0..6 {
            events.push(match c % alphabet {
                0 => Event::Pause(true),
                1 => Event::Pause(false),
                _ => Event::Focus {
                    exe: Some(0),
                    handle: 1,
                    alive: true,
                },
            });
            c /= alphabet;
        }
        let (m, run) = play(false, 120, &events);
        let mut paused = false;
        for (_, input, _, fx) in &run.steps {
            if let Input::Tray(command) = input {
                paused = match command {
                    TrayCommand::Pause => true,
                    TrayCommand::Resume => false,
                    TrayCommand::Opened
                    | TrayCommand::Show(_)
                    | TrayCommand::OpenClips
                    | TrayCommand::Quit => paused,
                };
            }
            if paused {
                assert!(starts(fx).is_empty(), "{code}: started while paused");
            }
        }
        assert_eq!(m.mode() == State::Paused, paused, "{code}");
    }
}
