//! The service's decisions, pure: inputs in, effects out. No threads, clocks, files
//! or pipelines; each test reads as a script of what happened and what Glint did.

use std::path::{Path, PathBuf};
use std::time::Duration;

use glint_core::clock::Timestamp;
use glint_core::config::TrackRole;
use glint_core::config::{Config, Priority, Volume};
use glint_core::events::{Hud, OverlayEvent};
use glint_core::games::{Foreground, Reason};
use glint_core::ipc::{Failure, HotkeyAction, Problem, Request, Response, Saved, Show, State};
use glint_core::library::{ClipEdit, Index};
use glint_core::media::{AudioCodec, AudioInfo, Codec, RateControl, StreamInfo};
use glint_core::ring::Stats;
use glint_core::sidecar::Game;
use glint_core::tokens::Tokens;
use glint_encode::Settings;
use glint_overlay::preview::Pace;
use glint_service::logic::library::{RECYCLE_AGAIN, Recycled};
use glint_service::logic::machine::{
    AudioTarget, DROPPED_MIN, Effect, Env, FOLLOW_AFTER, Facts, HOTKEY_RETRY, Input, LOW_DISK,
    LOW_DISK_CLEAR, Machine, MainDisplay, RETRY, RunningApp, SOURCE_RETRY, Signal, StatusFacts,
    Timer, TrackKey, TrayCommand, TrayState, Window, cue,
};
use glint_service::logic::news::{
    AudioNews, PipelineError, PipelineEvent, STALL_AFTER, WebcamNews,
};

const T0: Timestamp = Timestamp::ZERO;
/// How long a delete can be taken back in these tests.
const UNDO: Duration = Duration::from_secs(6);

fn at(ms: u64) -> Timestamp {
    Timestamp::from_nanos(ms * 1_000_000)
}

fn status_at(now: Timestamp) -> StatusFacts {
    StatusFacts {
        now,
        ..StatusFacts::default()
    }
}

fn facts(alive: bool) -> Facts {
    Facts {
        now: at(1000),
        target_alive: alive,
    }
}

fn game(exe: &str, pid: u32) -> Window {
    Window {
        facts: Foreground {
            exe: exe.into(),
            visible: true,
            covers_monitor: true,
            // Installed in a game library: a game by its folder.
            path: format!(r"D:\SteamLibrary\steamapps\common\{exe}"),
            ..Foreground::default()
        },
        name: exe.trim_end_matches(".exe").into(),
        pid,
        handle: pid as isize,
        monitor: 1,
    }
}

/// The machine's lasting facts: clips in `clips`, reference frames in `reference`,
/// and the tokens' pace for the overlay's preview.
fn env() -> Env {
    Env {
        default_clips_root: PathBuf::from("clips"),
        last_clips_root: PathBuf::from("last"),
        undo: UNDO,
        reference_dir: PathBuf::from("reference"),
        pace: Pace::of(&Tokens::builtin()),
    }
}

/// A machine with the config `edit` leaves. Audio tracks are off unless `edit`
/// turns them on, so the capture tests see only capture's effects.
fn machine_with(edit: impl FnOnce(&mut Config)) -> Machine {
    let mut config = Config::default();
    config.save.seconds = 30;
    config.audio.game.enabled = false;
    config.audio.mic.enabled = false;
    edit(&mut config);
    let env = env();
    let (mut machine, startup) = Machine::new(config, env, T0);
    assert!(
        startup
            .iter()
            .any(|e| matches!(e, Effect::RegisterHotkeys(k) if k.len() == 5))
    );
    assert!(startup.contains(&Effect::Tray(TrayState::Idle)));
    machine.step(Input::HotkeysGranted(vec![true; 5]), facts(true));
    machine
}

fn machine() -> Machine {
    machine_with(|_| {})
}

/// A machine recording the game and the mic, as by default.
fn machine_with_audio(edit: impl FnOnce(&mut Config)) -> Machine {
    machine_with(|c| {
        c.audio.game.enabled = true;
        c.audio.mic.enabled = true;
        edit(c);
    })
}

fn audio_starts(effects: &[Effect]) -> Vec<(u64, TrackKey, AudioTarget)> {
    effects
        .iter()
        .filter_map(|e| {
            if let Effect::StartAudio { id, spec } = e {
                Some((*id, spec.key.clone(), spec.target.clone()))
            } else {
                None
            }
        })
        .collect()
}

fn audio_started(name: &str) -> AudioNews {
    AudioNews::Started {
        backend: "PCM (test)".into(),
        info: AudioInfo {
            codec: AudioCodec::Pcm,
            rate: 48_000,
            channels: 2,
            bitrate: 0,
        },
        source: name.into(),
    }
}

fn started() -> PipelineEvent {
    PipelineEvent::Started {
        stream: StreamInfo {
            codec: Codec::Hevc,
            width: 2560,
            height: 1440,
            fps: 60,
            color: glint_core::media::Color::default(),
        },
        backend: "AMF test".into(),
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
            width: 2560,
            height: 1440,
        },
        buffer_cleared: false,
    }
}

fn started_ids(effects: &[Effect]) -> Vec<(u64, u32)> {
    effects
        .iter()
        .filter_map(|e| {
            if let Effect::StartPipeline { id, target, .. } = e {
                Some((*id, target.pid))
            } else {
                None
            }
        })
        .collect()
}

fn overlay(effects: &[Effect]) -> Vec<OverlayEvent> {
    effects
        .iter()
        .filter_map(|e| {
            if let Effect::Overlay(event) = e {
                Some(event.clone())
            } else {
                None
            }
        })
        .collect()
}

fn cues(effects: &[Effect]) -> Vec<&'static str> {
    effects
        .iter()
        .filter_map(|e| {
            if let Effect::Cue(name) = e {
                Some(*name)
            } else {
                None
            }
        })
        .collect()
}

/// Arms on `exe` and reports the pipeline started.
fn armed_on(machine: &mut Machine, exe: &str, pid: u32) {
    let fx = machine.step(Input::Foreground(Some(game(exe, pid))), facts(true));
    let (id, _) = started_ids(&fx)[0];
    machine.step(Input::Pipeline(id, started()), facts(true));
}

#[test]
fn a_fullscreen_game_arms_and_the_armed_cue_waits_for_the_encoder() {
    let mut m = machine();
    let fx = m.step(Input::Foreground(Some(game("Aniimo.exe", 7))), facts(true));
    assert!(fx.contains(&Effect::Tray(TrayState::Armed)));
    assert_eq!(started_ids(&fx), [(1, 7)]);
    assert!(cues(&fx).is_empty(), "no cue until the encoder runs");
    assert_eq!(m.mode(), State::Armed);

    let fx = m.step(Input::Pipeline(1, started()), facts(true));
    assert_eq!(cues(&fx), [cue::ARMED]);
    // The same tick again changes nothing.
    let fx = m.step(Input::Foreground(Some(game("Aniimo.exe", 7))), facts(true));
    assert!(fx.is_empty(), "{fx:?}");
}

#[test]
fn a_save_plays_the_press_cue_first_then_orders_the_clip() {
    let mut m = machine();
    armed_on(&mut m, "Aniimo.exe", 7);
    let fx = m.step(
        Input::Hotkey {
            action: HotkeyAction::Save,
            at: at(500),
            focused: None,
        },
        facts(true),
    );
    assert_eq!(fx[0], Effect::Cue(cue::PRESS), "press cue before anything");
    // Catch the moment starts with the press: what was asked, what is held.
    assert_eq!(
        fx[1],
        Effect::Overlay(OverlayEvent::SavePressed {
            requested_ms: 30_000,
            held_ms: 0,
        })
    );
    let Effect::Save(order) = &fx[2] else {
        panic!("{fx:?}");
    };
    assert_eq!(order.seconds, 30);
    assert_eq!(order.pressed, at(500));
    assert_eq!(order.root, PathBuf::from("clips"));
    assert_eq!(order.request, None);

    let saved = Saved {
        path: "clips/x.mp4".into(),
        duration_ms: 30_000,
        requested_ms: 30_000,
        bytes: 1,
        frames: 1800,
        ack_ms: 1.0,
        write_ms: 100.0,
    };
    let fx = m.step(
        Input::SaveDone {
            request: None,
            game: filed("Aniimo"),
            result: Ok(saved.clone()),
        },
        facts(true),
    );
    assert_eq!(cues(&fx), [cue::SAVED]);
    assert_eq!(
        overlay(&fx),
        [OverlayEvent::Saved {
            duration_ms: 30_000,
            requested_ms: 30_000,
            thumbnail: PathBuf::from("clips")
                .join("x.thumb.png")
                .display()
                .to_string(),
            clip: saved.path.clone(),
            game: "Aniimo".into(),
        }]
    );
    assert_eq!(m.status(&status_at(at(2000))).last_save, Some(saved));
}

/// `action` pressed at `ms`, handled then.
fn pressed(m: &mut Machine, action: HotkeyAction, ms: u64) -> Vec<Effect> {
    let hotkey = Input::Hotkey {
        action,
        at: at(ms),
        focused: None,
    };
    m.step(hotkey, facts_at(ms))
}

/// The clips ordered: how many seconds each, and until when.
fn orders(effects: &[Effect]) -> Vec<(u32, Timestamp)> {
    let order = |e: &Effect| {
        if let Effect::Save(order) = e {
            Some((order.seconds, order.pressed))
        } else {
            None
        }
    };
    effects.iter().filter_map(order).collect()
}

/// The wait for a clip that goes on after its press, and its press's number.
fn tail_of(effects: &[Effect]) -> Option<(Duration, u64)> {
    effects.iter().find_map(|e| {
        if let Effect::Schedule {
            after,
            timer: Timer::Tail(generation),
        } = e
        {
            Some((*after, *generation))
        } else {
            None
        }
    })
}

/// A clip that goes on is heard and seen at its press, holds its own length before
/// and what came after it, and takes the markers of both.
#[test]
fn a_clip_can_go_on_after_its_press() {
    let mut m = machine_with(|c| c.save.after = true);
    armed_on(&mut m, "Aniimo.exe", 7);
    let fx = pressed(&mut m, HotkeyAction::Save, 40_000);
    assert_eq!(fx[0], Effect::Cue(cue::PRESS));
    let [OverlayEvent::SavePressed { requested_ms, .. }] = overlay(&fx)[..] else {
        panic!("{fx:?}");
    };
    assert_eq!(requested_ms, 40_000);
    assert_eq!(orders(&fx), []);
    let (after, press) = tail_of(&fx).expect("a wait");
    assert_eq!(after, Duration::from_secs(10));
    pressed(&mut m, HotkeyAction::Marker, 45_000);
    let fx = m.step(Input::Tail(press), facts_at(50_000));
    assert_eq!(orders(&fx), [(40, at(50_000))]);
    let marked = |e: &Effect| matches!(e, Effect::Save(o) if o.markers == [at(45_000)]);
    assert!(fx.iter().any(marked), "{fx:?}");
    assert_eq!(cues(&fx), [] as [&str; 0], "heard at the press");
    assert_eq!(m.step(Input::Tail(press), facts_at(50_100)), [], "once");
    // Asked for by a program, a clip ends when it is asked for.
    let fx = m.step(
        Input::Request(1, Request::Save { seconds: 0 }),
        facts_at(60_000),
    );
    assert_eq!(orders(&fx), [(30, at(60_000))]);
}

/// Whatever ends the recording, or a second press, ends a clip that goes on there,
/// before anything it needs is gone.
#[test]
fn a_clip_that_goes_on_is_never_lost() {
    let ends: [(&str, Input); 4] = [
        ("a pause", Input::Tray(TrayCommand::Pause)),
        ("quitting", Input::Quit),
        ("the game closing", Input::Foreground(None)),
        ("another encoder", {
            let mut config = Config::default();
            config.save.after = true;
            config.encode.codec = Codec::Hevc;
            config.encode.fps = 30;
            Input::Config(Ok(Box::new(config)))
        }),
    ];
    for (what, input) in ends {
        let mut m = machine_with(|c| c.save.after = true);
        armed_on(&mut m, "Aniimo.exe", 7);
        let press = tail_of(&pressed(&mut m, HotkeyAction::Save, 40_000)).expect("a wait");
        let gone = Facts {
            now: at(43_500),
            target_alive: what != "the game closing",
        };
        let fx = m.step(input, gone);
        assert_eq!(orders(&fx), [(34, at(43_500))], "{what}: {fx:?}");
        let place = |is: fn(&Effect) -> bool| fx.iter().position(is);
        let saved = place(|e| matches!(e, Effect::Save(_)));
        let stopped = place(|e| matches!(e, Effect::StopPipeline(_) | Effect::ClearBuffer));
        assert!(saved < stopped, "{what}: {fx:?}");
        let late = m.step(Input::Tail(press.1), facts_at(50_000));
        assert_eq!(orders(&late), [], "{what}");
    }
    let mut m = machine_with(|c| c.save.after = true);
    armed_on(&mut m, "Aniimo.exe", 7);
    pressed(&mut m, HotkeyAction::Save, 40_000);
    let fx = pressed(&mut m, HotkeyAction::Save, 44_000);
    assert_eq!(orders(&fx), [(34, at(44_000))], "the first ends");
    let (_, press) = tail_of(&fx).expect("the second goes on");
    let fx = m.step(Input::Tail(press), facts_at(54_000));
    assert_eq!(orders(&fx), [(40, at(54_000))]);
}

/// With nothing left to record there is nothing to wait for.
#[test]
fn a_press_after_the_game_closed_does_not_wait() {
    let mut m = machine_with(|c| c.save.after = true);
    armed_on(&mut m, "Aniimo.exe", 7);
    m.step(Input::Foreground(None), facts(false));
    let fx = pressed(&mut m, HotkeyAction::Save, 40_000);
    assert_eq!(orders(&fx), [(30, at(40_000))]);
}

#[test]
fn each_game_can_have_its_own_length() {
    let mut m = machine_with(|c| {
        c.save.per_game = true;
        c.save.set_game("aniimo.exe", 60);
    });
    armed_on(&mut m, "Aniimo.exe", 7);
    let fx = pressed(&mut m, HotkeyAction::Save, 1000);
    assert_eq!(orders(&fx), [(60, at(1000))]);
    let fx = pressed(&mut m, HotkeyAction::SaveSecondary, 2000);
    assert_eq!(
        orders(&fx),
        [(120, at(2000))],
        "the other key keeps its own"
    );
    let mut other = machine_with(|c| {
        c.save.per_game = true;
        c.save.set_game("aniimo.exe", 60);
    });
    armed_on(&mut other, "Roblox.exe", 8);
    let fx = pressed(&mut other, HotkeyAction::Save, 1000);
    assert_eq!(orders(&fx), [(30, at(1000))]);
}

#[test]
fn the_screenshot_key_needs_a_game_and_says_what_it_saved() {
    let mut m = machine();
    let fx = pressed(&mut m, HotkeyAction::Screenshot, 500);
    assert_eq!(fx, [Effect::Cue(cue::FAILED)], "nothing is captured");
    armed_on(&mut m, "Aniimo.exe", 7);
    let fx = pressed(&mut m, HotkeyAction::Screenshot, 1000);
    assert_eq!(fx[0], Effect::Cue(cue::PRESS));
    let to =
        |e: &Effect| matches!(e, Effect::Screenshot { root, .. } if root == Path::new("clips"));
    assert!(fx.iter().any(to), "{fx:?}");
    let fx = m.step(
        Input::ScreenshotDone(Ok(("clips/a.png".into(), filed("Aniimo")))),
        facts(true),
    );
    assert_eq!(cues(&fx), [cue::SAVED]);
    assert_eq!(
        overlay(&fx),
        [OverlayEvent::Screenshot {
            game: "Aniimo".into(),
            file: "clips/a.png".into(),
        }]
    );
    let fx = m.step(Input::ScreenshotDone(Err("full".into())), facts(true));
    assert_eq!(cues(&fx), [cue::FAILED]);
}

/// Only where it is asked for: what the user copied is theirs.
#[test]
fn a_saved_clip_goes_on_the_clipboard_where_asked() {
    for copy in [false, true] {
        let mut m = machine_with(|c| c.save.copy = copy);
        let done = Input::SaveDone {
            request: None,
            game: filed("Aniimo"),
            result: Ok(Saved {
                path: "clips/x.mp4".into(),
                ..Saved::default()
            }),
        };
        let fx = m.step(done, facts(true));
        let copied = fx.contains(&Effect::CopyFile("clips/x.mp4".into()));
        assert_eq!(copied, copy, "{fx:?}");
    }
}

/// The game a clip is filed under, as the shell reports it.
fn filed(name: &str) -> Game {
    Game {
        name: name.into(),
        exe: format!("{name}.exe"),
    }
}

/// the card names the game whose footage the clip holds, which the shell
/// read from the buffer, not whatever is targeted when the write ends. One press is
/// one card and one cue, however many games the span showed.
#[test]
fn the_card_names_the_game_the_clip_was_filed_under() {
    let mut m = machine();
    armed_on(&mut m, "Two.exe", 4);
    let saved = Saved {
        path: "clips/One/x.mp4".into(),
        duration_ms: 12_000,
        requested_ms: 12_000,
        ..Saved::default()
    };
    let fx = m.step(
        Input::SaveDone {
            request: None,
            game: filed("One"),
            result: Ok(saved),
        },
        facts(true),
    );
    assert_eq!(cues(&fx), [cue::SAVED]);
    let cards = overlay(&fx);
    let [OverlayEvent::Saved { game, .. }] = cards.as_slice() else {
        panic!("{fx:?}");
    };
    assert_eq!(game, "One");
}

#[test]
fn a_save_before_any_capture_fails_at_once_and_answers_the_request() {
    let mut m = machine();
    let fx = m.step(Input::Request(9, Request::Save { seconds: 0 }), facts(true));
    assert_eq!(cues(&fx), [cue::PRESS, cue::FAILED]);
    assert!(fx.contains(&Effect::Reply(9, Response::Failed(Failure::BufferEmpty))));
    assert!(!fx.iter().any(|e| matches!(e, Effect::Save(_))));
    assert!(fx.contains(&Effect::Signal(Signal::NothingCaptured {
        focused: None,
        why: None
    })));
}

/// A save with nothing captured says what had focus and why detection passed it
/// over, so a missed game shows in the log.
#[test]
fn a_save_with_nothing_captured_names_what_had_focus_and_why() {
    let mut m = machine();
    let mut outside = game("Unknown.exe", 4);
    outside.facts.path = r"C:\Tools\Unknown.exe".into();
    let fx = m.step(Input::Foreground(Some(outside)), facts(true));
    assert!(started_ids(&fx).is_empty(), "not taken for a game");
    let fx = m.step(Input::Request(9, Request::Save { seconds: 0 }), facts(true));
    assert!(fx.contains(&Effect::Signal(Signal::NothingCaptured {
        focused: Some("Unknown.exe".into()),
        why: Some(Reason::Unproven)
    })));
}

#[test]
fn a_request_for_more_than_the_buffer_holds_asks_for_the_buffer() {
    let mut m = machine_with(|c| c.buffer.seconds = 60);
    armed_on(&mut m, "Aniimo.exe", 7);
    let fx = m.step(
        Input::Request(3, Request::Save { seconds: 600 }),
        facts(true),
    );
    assert!(
        fx.iter()
            .any(|e| matches!(e, Effect::Save(o) if o.seconds == 60 && o.request == Some(3)))
    );
}

/// the save lengths stay as chosen in the config; the buffer caps them
/// at the press, for both hotkeys.
#[test]
fn a_hotkey_save_longer_than_the_buffer_asks_for_the_buffer() {
    for action in [HotkeyAction::Save, HotkeyAction::SaveSecondary] {
        let mut m = machine_with(|c| c.buffer.seconds = 20);
        armed_on(&mut m, "Aniimo.exe", 7);
        let fx = m.step(
            Input::Hotkey {
                action,
                at: at(500),
                focused: None,
            },
            facts(true),
        );
        assert!(
            fx.iter()
                .any(|e| matches!(e, Effect::Save(o) if o.seconds == 20)),
            "{action:?}: {fx:?}"
        );
    }
}

/// with two games open, capture follows the one in front once it has
/// stayed there a moment. A glance does not move it, and following back to a game
/// captured before is quiet.
#[test]
fn non_games_are_ignored_and_capture_follows_the_game_in_front() {
    let mut m = machine();
    let fx = m.step(Input::Foreground(Some(game("chrome.exe", 3))), facts(true));
    assert!(fx.is_empty());
    armed_on(&mut m, "One.exe", 4);
    let in_front = |m: &mut Machine, exe: &str, pid: u32, ms: u64| {
        m.step(Input::Foreground(Some(game(exe, pid))), facts_at(ms))
    };
    // Two comes to the front: nothing yet, and nothing is wrong.
    assert!(in_front(&mut m, "Two.exe", 5, 1000).is_empty());
    assert!(m.status(&status_at(T0)).problems.is_empty());
    // A glance: back to One before Two stayed.
    let half = u64::try_from(FOLLOW_AFTER.as_millis()).expect("ms") / 2;
    assert!(in_front(&mut m, "Two.exe", 5, 1000 + half).is_empty());
    assert!(in_front(&mut m, "One.exe", 4, 1000 + 2 * half).is_empty());
    // Two again: its wait starts over.
    let again = 1000 + 3 * half;
    assert!(in_front(&mut m, "Two.exe", 5, again).is_empty());
    assert!(in_front(&mut m, "Two.exe", 5, again + half).is_empty());
    let fx = in_front(&mut m, "Two.exe", 5, again + 2 * half);
    assert!(fx.contains(&Effect::StopPipeline(1)), "{fx:?}");
    assert_eq!(started_ids(&fx), [(2, 5)]);
    assert!(fx.iter().any(|e| matches!(
        e,
        Effect::Signal(Signal::Armed {
            pid: 5,
            why: Some(Reason::Library),
            ..
        })
    )));
    // Announced as any game is, the first time.
    let fx = m.step(Input::Pipeline(2, started()), facts_at(5000));
    assert_eq!(cues(&fx), [cue::ARMED]);
    assert_eq!(overlay(&fx), [OverlayEvent::Armed { game: "Two".into() }]);
    // Back to One, which was captured before: followed quietly.
    assert!(in_front(&mut m, "One.exe", 4, 6000).is_empty());
    let fx = in_front(&mut m, "One.exe", 4, 7000);
    assert_eq!(started_ids(&fx), [(3, 4)]);
    let fx = m.step(Input::Pipeline(3, started()), facts_at(7500));
    assert!(cues(&fx).is_empty(), "{fx:?}");
    assert!(overlay(&fx).is_empty(), "{fx:?}");
    // A browser in front never takes capture.
    assert!(in_front(&mut m, "chrome.exe", 3, 8000).is_empty());
    assert!(in_front(&mut m, "chrome.exe", 3, 9000).is_empty());
    assert_eq!(m.target().map(|t| t.pid), Some(4));
}

/// a window the retarget hotkey picked that is no game is kept. A game
/// in front is flagged, once, and the hotkey takes it; from there capture follows
/// games again.
#[test]
fn a_window_picked_by_hand_is_kept_and_a_game_in_front_is_flagged() {
    let mut m = machine();
    armed_on(&mut m, "One.exe", 4);
    let fx = m.step(
        Input::Hotkey {
            action: HotkeyAction::Retarget,
            at: T0,
            focused: Some(game("chrome.exe", 3)),
        },
        facts(true),
    );
    assert_eq!(cues(&fx), [cue::PRESS]);
    assert_eq!(started_ids(&fx), [(2, 3)]);
    m.step(Input::Pipeline(2, started()), facts(true));
    let fx = m.step(Input::Foreground(Some(game("Two.exe", 5))), facts_at(2000));
    assert_eq!(
        fx,
        [
            Effect::Signal(Signal::WrongTarget {
                captured: "chrome.exe".into(),
                focused: "Two.exe".into()
            }),
            Effect::Cue(cue::WARN),
            Effect::Overlay(OverlayEvent::WrongTarget {
                focused: "Two.exe".into(),
                key: Config::default().hotkeys.retarget,
            }),
        ]
    );
    // Flagged once, not every tick, and never taken.
    let fx = m.step(Input::Foreground(Some(game("Two.exe", 5))), facts_at(9000));
    assert!(fx.is_empty());
    // Nor each time the user switches back to it: the status still says so.
    m.step(
        Input::Foreground(Some(game("chrome.exe", 3))),
        facts_at(10_000),
    );
    assert!(m.status(&status_at(T0)).problems.is_empty());
    let fx = m.step(
        Input::Foreground(Some(game("Two.exe", 5))),
        facts_at(11_000),
    );
    assert!(fx.is_empty(), "{fx:?}");
    assert!(
        m.status(&status_at(T0))
            .problems
            .contains(&Problem::WrongTarget {
                focused_exe: "Two.exe".into()
            })
    );
    // The retarget hotkey takes the game in front.
    let fx = m.step(
        Input::Hotkey {
            action: HotkeyAction::Retarget,
            at: T0,
            focused: Some(game("Two.exe", 5)),
        },
        facts_at(11_000),
    );
    assert_eq!(cues(&fx), [cue::PRESS]);
    assert!(fx.contains(&Effect::StopPipeline(2)));
    assert_eq!(started_ids(&fx), [(3, 5)]);
    // A game picked by hand is followed from as any game is.
    m.step(
        Input::Foreground(Some(game("One.exe", 4))),
        facts_at(12_000),
    );
    let fx = m.step(
        Input::Foreground(Some(game("One.exe", 4))),
        facts_at(13_000),
    );
    assert_eq!(started_ids(&fx), [(4, 4)]);
}

#[test]
fn retargeting_onto_nothing_fails_audibly() {
    let mut m = machine();
    let fx = m.step(
        Input::Hotkey {
            action: HotkeyAction::Retarget,
            at: T0,
            focused: None,
        },
        facts(true),
    );
    assert_eq!(cues(&fx), [cue::PRESS, cue::FAILED]);
}

/// A failure seen live: the captured app closed unnoticed by capture
/// while the user stayed in another game.
#[test]
fn a_captured_window_that_is_gone_is_dropped_on_the_next_tick() {
    let mut m = machine();
    armed_on(&mut m, "One.exe", 4);
    m.step(Input::Foreground(Some(game("Two.exe", 5))), facts(true));
    let fx = m.step(Input::Foreground(Some(game("Two.exe", 5))), facts(false));
    assert_eq!(
        fx[0],
        Effect::Signal(Signal::TargetGone {
            game: "One".into(),
            pid: 4
        })
    );
    assert!(fx.contains(&Effect::StopPipeline(1)));
    assert_eq!(started_ids(&fx), [(2, 5)]);
    assert!(m.status(&status_at(T0)).problems.is_empty());
}

#[test]
fn a_closed_game_disarms_and_late_news_from_old_pipelines_is_ignored() {
    let mut m = machine();
    armed_on(&mut m, "One.exe", 4);
    let fx = m.step(
        Input::Pipeline(1, PipelineEvent::Stopped(Err(PipelineError::TargetClosed))),
        facts(true),
    );
    assert!(fx.contains(&Effect::Signal(Signal::GameClosed)));
    assert!(fx.contains(&Effect::Tray(TrayState::Idle)));
    assert!(
        started_ids(&fx).is_empty(),
        "the stale focus is the closed game itself; do not re-arm on it"
    );
    assert_eq!(m.mode(), State::Idle);
    let fx = m.step(
        Input::Pipeline(1, PipelineEvent::Stalled(true)),
        facts(true),
    );
    assert!(fx.is_empty(), "pipeline 1 is gone");
}

/// The release capture's end scheduled, if any: how long it waits, and its generation.
fn release_of(effects: &[Effect]) -> Option<(Duration, u64)> {
    effects.iter().find_map(|e| {
        if let Effect::Schedule {
            after,
            timer: Timer::Release(generation),
        } = e
        {
            Some((*after, *generation))
        } else {
            None
        }
    })
}

/// The audio tracks a save pressed now would order.
fn saved_tracks(m: &mut Machine) -> usize {
    let fx = m.step(
        Input::Hotkey {
            action: HotkeyAction::Save,
            at: at(900),
            focused: None,
        },
        facts(false),
    );
    fx.iter()
        .find_map(|e| {
            if let Effect::Save(order) = e {
                Some(order.tracks_of(&Game::default()).len())
            } else {
                None
            }
        })
        .expect("a save ordered")
}

/// once the last game closed, the buffers stay saveable for a while,
/// then are let go, with the tracks they held.
#[test]
fn the_buffers_are_let_go_a_while_after_the_last_game_closes() {
    let mut m = machine_with_audio(|_| {});
    let fx = m.step(Input::Foreground(Some(game("One.exe", 7))), facts(true));
    let starts = audio_starts(&fx);
    m.step(Input::Pipeline(1, started()), facts(true));
    for ((id, _, _), name) in starts.iter().zip(["One", "Microphone", ""]) {
        m.step(Input::Audio(*id, audio_started(name)), facts(true));
    }
    let fx = m.step(
        Input::Pipeline(1, PipelineEvent::Stopped(Err(PipelineError::TargetClosed))),
        facts(false),
    );
    let (after, generation) = release_of(&fx).expect("a release scheduled");
    assert_eq!(after, Duration::from_secs(180), "three minutes by default");
    assert!(!fx.contains(&Effect::ClearBuffer));
    assert_eq!(saved_tracks(&mut m), 3, "a save soon after has every track");

    let fx = m.step(Input::Release(generation), facts(false));
    assert!(fx.contains(&Effect::ClearBuffer), "{fx:?}");
    assert!(fx.contains(&Effect::Signal(Signal::Released)));
    assert!(
        !fx.iter().any(|e| matches!(e, Effect::Overlay(_))),
        "letting go is silent"
    );
    assert_eq!(
        saved_tracks(&mut m),
        0,
        "the tracks went with their buffers"
    );
    // A second firing finds nothing to do.
    assert!(m.step(Input::Release(generation), facts(false)).is_empty());
}

/// capture starting again before the release keeps the buffer, which
/// carries on into the next game.
#[test]
fn a_game_starting_first_keeps_the_buffer() {
    let mut m = machine();
    armed_on(&mut m, "One.exe", 4);
    let fx = m.step(
        Input::Pipeline(1, PipelineEvent::Stopped(Err(PipelineError::TargetClosed))),
        facts(false),
    );
    let (_, generation) = release_of(&fx).expect("a release scheduled");
    armed_on(&mut m, "Two.exe", 5);
    assert!(
        !m.step(Input::Release(generation), facts(true))
            .contains(&Effect::ClearBuffer)
    );
    // That game closing schedules a release of its own.
    let fx = m.step(
        Input::Pipeline(2, PipelineEvent::Stopped(Err(PipelineError::TargetClosed))),
        facts(false),
    );
    let (_, later) = release_of(&fx).expect("a release scheduled");
    assert!(
        m.step(Input::Release(later), facts(false))
            .contains(&Effect::ClearBuffer)
    );
}

/// the buffer is kept as long as the config says; a pause lets it go the
/// same way.
#[test]
fn the_buffer_is_kept_as_long_as_chosen_and_a_pause_lets_go_too() {
    let mut m = machine_with(|c| c.buffer.keep_seconds = 600);
    armed_on(&mut m, "One.exe", 4);
    let fx = m.step(Input::Request(1, Request::Pause), facts(true));
    let (after, generation) = release_of(&fx).expect("a release scheduled");
    assert_eq!(after, Duration::from_secs(600));
    assert!(
        m.step(Input::Release(generation), facts(true))
            .contains(&Effect::ClearBuffer)
    );
}

/// a new time, chosen while the buffer waits, counts from when capture
/// stopped; the release scheduled under the old time is stale.
#[test]
fn a_new_keep_time_counts_from_when_capture_stopped() {
    let mut m = machine();
    armed_on(&mut m, "One.exe", 4);
    let fx = m.step(
        Input::Pipeline(1, PipelineEvent::Stopped(Err(PipelineError::TargetClosed))),
        facts(false),
    );
    let (_, old) = release_of(&fx).expect("a release scheduled");
    let mut config = m.config().clone();
    config.buffer.keep_seconds = 120;
    let later = Facts {
        now: at(61_000),
        target_alive: false,
    };
    let fx = m.step(Input::Config(Ok(Box::new(config.clone()))), later);
    let (after, new) = release_of(&fx).expect("rescheduled");
    assert_eq!(
        after,
        Duration::from_secs(60),
        "two minutes, one already waited"
    );
    assert!(
        !m.step(Input::Release(old), later)
            .contains(&Effect::ClearBuffer)
    );
    assert!(
        m.step(Input::Release(new), later)
            .contains(&Effect::ClearBuffer)
    );
    // Past its new time already: let go at once.
    let mut m = machine();
    armed_on(&mut m, "One.exe", 4);
    m.step(
        Input::Pipeline(1, PipelineEvent::Stopped(Err(PipelineError::TargetClosed))),
        facts(false),
    );
    config.buffer.keep_seconds = 60;
    let fx = m.step(
        Input::Config(Ok(Box::new(config))),
        Facts {
            now: at(301_000),
            target_alive: false,
        },
    );
    assert_eq!(release_of(&fx).map(|r| r.0), Some(Duration::ZERO));
}

#[test]
fn a_closed_game_hands_over_to_another_focused_game_at_once() {
    let mut m = machine();
    armed_on(&mut m, "One.exe", 4);
    m.step(Input::Foreground(Some(game("Two.exe", 5))), facts(true));
    let fx = m.step(
        Input::Pipeline(1, PipelineEvent::Stopped(Err(PipelineError::TargetClosed))),
        facts(true),
    );
    assert_eq!(started_ids(&fx), [(2, 5)]);
}

#[test]
fn a_failed_pipeline_retries_with_backoff_and_recovers() {
    let mut m = machine();
    armed_on(&mut m, "Game.exe", 9);
    let fail = || PipelineEvent::Stopped(Err(PipelineError::Encode("lost device".into())));
    let fx = m.step(Input::Pipeline(1, fail()), facts(true));
    assert_eq!(m.mode(), State::Recovering);
    assert!(fx.contains(&Effect::Schedule {
        after: RETRY.0,
        timer: Timer::Retry(1)
    }));
    assert!(matches!(
        m.status(&status_at(T0)).problems.as_slice(),
        [Problem::PipelineFailed(_)]
    ));
    assert!(
        !fx.contains(&Effect::ClearBuffer),
        "a failure keeps the buffer"
    );

    let fx = m.step(Input::Retry(1), facts(true));
    assert_eq!(started_ids(&fx), [(2, 9)]);
    // It fails again: the wait doubles.
    let fx = m.step(Input::Pipeline(2, fail()), facts(true));
    assert!(fx.contains(&Effect::Schedule {
        after: RETRY.0 * 2,
        timer: Timer::Retry(2)
    }));
    // A stale timer does nothing.
    assert!(m.step(Input::Retry(1), facts(true)).is_empty());
    let fx = m.step(Input::Retry(2), facts(true));
    assert_eq!(started_ids(&fx), [(3, 9)]);
    m.step(Input::Pipeline(3, started()), facts(true));
    assert_eq!(m.mode(), State::Armed);
    assert!(m.status(&status_at(T0)).problems.is_empty());
    // A retry for a game that closed meanwhile disarms instead.
    m.step(Input::Pipeline(3, fail()), facts(true));
    let fx = m.step(Input::Retry(3), facts(false));
    assert!(started_ids(&fx).is_empty());
    assert_eq!(m.mode(), State::Idle);
}

/// An encoder that opens and fails a moment later, time after time, is given up
/// for Windows' software one, so recording goes on. A setting that asks for an
/// encoder, or the buffers let go after the last game, tries the hardware again.
#[test]
fn an_encoder_that_keeps_failing_gives_way_to_the_software_one() {
    use glint_core::config::EncoderChoice;
    let fail = || PipelineEvent::Stopped(Err(PipelineError::Encode("no room".into())));
    let late = |ms| Facts {
        now: at(ms),
        target_alive: true,
    };
    let encoder = |fx: &[Effect]| {
        let config = started_configs(fx).pop().expect("started again");
        (config.encode.encoder, config.encode.codec)
    };
    let mut m = machine();
    let mut config = Config::default();
    config.encode.codec = Codec::Hevc;
    m.step(Input::Config(Ok(Box::new(config.clone()))), facts(true));
    armed_on(&mut m, "Game.exe", 9);
    // Fails after minutes of recording, now and then: the hardware each time.
    let mut now = 0;
    let mut id = 1;
    for _ in 0..5 {
        now += 300_000;
        m.step(Input::Pipeline(id, fail()), late(now));
        let fx = m.step(Input::Retry(id), late(now + 1000));
        assert_eq!(encoder(&fx), (EncoderChoice::Auto, Codec::Hevc));
        id += 1;
        m.step(Input::Pipeline(id, started()), late(now + 1000));
    }
    // The last of those began a row; now each start fails after two seconds, and
    // the third in the row is the last.
    now += 1000;
    for tries in 2..=3 {
        now += 2000;
        m.step(Input::Pipeline(id, fail()), late(now));
        m.step(Input::Buffered(Duration::from_secs(2)), late(now));
        let fx = m.step(Input::Retry(id), late(now + 1000));
        let soft = tries == 3;
        let wanted = if soft {
            (EncoderChoice::Software, Codec::H264)
        } else {
            (EncoderChoice::Auto, Codec::Hevc)
        };
        assert_eq!(encoder(&fx), wanted, "failure {tries}");
        // Two encoders' pictures never share a file.
        assert_eq!(fx.contains(&Effect::ClearBuffer), soft, "failure {tries}");
        assert_eq!(overlay(&fx).contains(&OverlayEvent::BufferReset), soft);
        id += 1;
        now += 1000;
        m.step(Input::Pipeline(id, started()), late(now));
    }
    // It stays, whatever else restarts capture.
    let mut other = config;
    other.capture.cursor = !other.capture.cursor;
    let fx = m.step(Input::Config(Ok(Box::new(other.clone()))), late(now));
    assert_eq!(encoder(&fx).0, EncoderChoice::Software);
    assert!(!fx.contains(&Effect::ClearBuffer));
    // The encoder's settings changed: the hardware is asked again.
    other.encode.bitrate_kbps += 1000;
    let fx = m.step(Input::Config(Ok(Box::new(other))), late(now));
    assert_eq!(encoder(&fx), (EncoderChoice::Auto, Codec::Hevc));
    assert!(fx.contains(&Effect::ClearBuffer));
}

/// The hardware is asked again once the last game's buffers were let go.
#[test]
fn the_hardware_encoder_is_asked_again_after_the_buffers_are_let_go() {
    use glint_core::config::EncoderChoice;
    let fail = || PipelineEvent::Stopped(Err(PipelineError::Encode("no room".into())));
    let mut m = machine();
    let fx = m.step(Input::Foreground(Some(game("Game.exe", 9))), facts(true));
    let mut id = started_ids(&fx)[0].0;
    for retry in 1..=3 {
        m.step(Input::Pipeline(id, started()), facts(true));
        m.step(Input::Pipeline(id, fail()), facts(true));
        let fx = m.step(Input::Retry(retry), facts(true));
        id = started_ids(&fx)[0].0;
    }
    m.step(Input::Pipeline(id, started()), facts(true));
    let closed = || PipelineEvent::Stopped(Err(PipelineError::TargetClosed));
    m.step(Input::Pipeline(id, closed()), facts(false));
    // The next game right after: the buffers are still held.
    let fx = m.step(Input::Foreground(Some(game("Other.exe", 10))), facts(true));
    assert_eq!(
        started_configs(&fx)[0].encode.encoder,
        EncoderChoice::Software
    );
    let id = started_ids(&fx)[0].0;
    let fx = m.step(Input::Pipeline(id, closed()), facts(false));
    let (_, generation) = release_of(&fx).expect("the buffers' time runs");
    m.step(Input::Buffered(Duration::from_secs(20)), facts(false));
    m.step(Input::Release(generation), facts(false));
    let fx = m.step(Input::Foreground(Some(game("Game.exe", 11))), facts(true));
    assert_eq!(started_configs(&fx)[0].encode.encoder, EncoderChoice::Auto);
    assert!(overlay(&fx).is_empty(), "nothing was held to reset");
}

/// Runs what `fx` just started from `now` on, its encoder failing `fails` times, each
/// `ran` ms after it opened, and made again a second later. The effects that started
/// the last one, and when.
fn failing(
    m: &mut Machine,
    mut fx: Vec<Effect>,
    mut now: u64,
    ran: u64,
    fails: usize,
) -> (Vec<Effect>, u64) {
    for _ in 0..fails {
        let id = started_ids(&fx)[0].0;
        m.step(Input::Pipeline(id, started()), facts_at(now));
        now += ran;
        let failed = PipelineEvent::Stopped(Err(PipelineError::Encode("no room".into())));
        let fallen = m.step(Input::Pipeline(id, failed), facts_at(now));
        let retry = fallen.iter().find_map(|e| {
            if let Effect::Schedule {
                timer: Timer::Retry(generation),
                ..
            } = e
            {
                Some(*generation)
            } else {
                None
            }
        });
        now += 1000;
        fx = m.step(Input::Retry(retry.expect("made again")), facts_at(now));
    }
    (fx, now)
}

/// The encoder the capture `fx` started was asked for.
fn encoder_of(fx: &[Effect]) -> glint_core::config::EncoderChoice {
    started_configs(fx).pop().expect("started").encode.encoder
}

const HOUR_MS: u64 = 3_600_000;

/// An encoder that fails once a day, with hours of good recording between, is not
/// failing time after time, however each game ends.
#[test]
fn a_failure_a_day_never_adds_up_to_the_software_encoder() {
    use glint_core::config::EncoderChoice;
    let mut m = machine();
    for day in 1..=4 {
        let now = u64::from(day) * 24 * HOUR_MS;
        let fx = m.step(
            Input::Foreground(Some(game("Game.exe", day))),
            facts_at(now),
        );
        let (fx, now) = failing(&mut m, fx, now, 10_000, 1);
        assert_eq!(encoder_of(&fx), EncoderChoice::Auto, "day {day}");
        let id = started_ids(&fx)[0].0;
        m.step(Input::Pipeline(id, started()), facts_at(now));
        let recorded = PipelineEvent::Progress {
            frames: 9_000,
            dropped: 0,
        };
        m.step(Input::Pipeline(id, recorded), facts_at(now + 3 * HOUR_MS));
        let closed = PipelineEvent::Stopped(Err(PipelineError::TargetClosed));
        m.step(Input::Pipeline(id, closed), facts_at(now + 3 * HOUR_MS));
    }
}

/// With the desktop captured between games the buffers are never let go, so an hour
/// after the software encoder took over the next game asks the hardware again. A
/// game that only opened another window has not ended.
#[test]
fn the_hardware_encoder_is_asked_again_by_a_game_an_hour_later() {
    use glint_core::config::EncoderChoice;
    let mut m = machine_with(|c| c.capture.desktop = true);
    let fx = m.step(Input::Foreground(Some(game("Game.exe", 9))), facts_at(0));
    let (fx, over) = failing(&mut m, fx, 0, 2000, 3);
    assert_eq!(encoder_of(&fx), EncoderChoice::Software);
    let mut id = started_ids(&fx)[0].0;
    let mut play = |pid, now| {
        let closed = PipelineEvent::Stopped(Err(PipelineError::TargetClosed));
        m.step(Input::Pipeline(id, closed), facts_at(now));
        m.step(Input::Foreground(None), facts_at(now));
        let fx = m.step(Input::Foreground(None), facts_at(now));
        assert_eq!(encoder_of(&fx), EncoderChoice::Software, "on the desktop");
        let fx = m.step(
            Input::Foreground(Some(game("Game.exe", pid))),
            facts_at(now),
        );
        id = started_ids(&fx)[0].0;
        fx
    };
    let fx = play(10, over + HOUR_MS / 2);
    assert_eq!(encoder_of(&fx), EncoderChoice::Software);
    let fx = play(11, over + HOUR_MS);
    assert_eq!(encoder_of(&fx), EncoderChoice::Auto);
    assert!(
        fx.contains(&Effect::ClearBuffer),
        "another encoder's pictures"
    );
    // Still failing: three more, and an hour more.
    let (fx, over) = failing(&mut m, fx, over + HOUR_MS, 2000, 3);
    assert_eq!(encoder_of(&fx), EncoderChoice::Software);
    let mut replaced = game("Game.exe", 11);
    replaced.handle = 99;
    let later = Facts {
        now: at(over + 2 * HOUR_MS),
        target_alive: false,
    };
    let fx = m.step(Input::Foreground(Some(replaced)), later);
    assert_eq!(encoder_of(&fx), EncoderChoice::Software, "the same game");
}

#[test]
fn backoff_stops_growing_at_its_cap() {
    let mut m = machine();
    armed_on(&mut m, "Game.exe", 9);
    let mut last = Duration::ZERO;
    for generation in 1..=10u64 {
        let id = generation;
        let fx = m.step(
            Input::Pipeline(
                id,
                PipelineEvent::Stopped(Err(PipelineError::Capture("x".into()))),
            ),
            facts(true),
        );
        last = fx
            .iter()
            .find_map(|e| {
                if let Effect::Schedule { after, .. } = e {
                    Some(*after)
                } else {
                    None
                }
            })
            .expect("scheduled");
        m.step(Input::Retry(generation), facts(true));
    }
    assert_eq!(last, RETRY.1);
}

#[test]
fn pause_stops_capture_and_resume_starts_over_on_the_same_game() {
    let mut m = machine();
    armed_on(&mut m, "Game.exe", 2);
    let fx = m.step(Input::Request(1, Request::Pause), facts(true));
    assert!(fx.contains(&Effect::StopPipeline(1)));
    assert!(fx.contains(&Effect::Tray(TrayState::Paused)));
    assert!(fx.contains(&Effect::Reply(1, Response::Done)));
    assert!(
        !fx.contains(&Effect::ClearBuffer),
        "paused clips stay saveable"
    );
    // A focused game does not arm while paused.
    assert!(
        m.step(Input::Foreground(Some(game("Other.exe", 3))), facts(true))
            .is_empty()
    );
    // Saving still works from the buffer.
    let fx = m.step(
        Input::Hotkey {
            action: HotkeyAction::Save,
            at: T0,
            focused: None,
        },
        facts(true),
    );
    assert!(fx.iter().any(|e| matches!(e, Effect::Save(_))));

    let fx = m.step(Input::Tray(TrayCommand::Resume), facts(true));
    assert!(fx.contains(&Effect::ClearBuffer));
    assert_eq!(started_ids(&fx), [(2, 2)]);
    assert_eq!(m.mode(), State::Armed);
}

/// Retargeted while paused, capture goes on as it does resumed: the buffer starts over,
/// so no clip holds the pause as a picture that stands still.
#[test]
fn a_retarget_while_paused_starts_the_buffer_over() {
    let mut m = machine();
    armed_on(&mut m, "Game.exe", 2);
    let retarget = || Input::Hotkey {
        action: HotkeyAction::Retarget,
        at: T0,
        focused: Some(game("Game.exe", 2)),
    };
    let fx = m.step(retarget(), facts(true));
    assert!(!fx.contains(&Effect::ClearBuffer), "recording, it goes on");
    m.step(Input::Tray(TrayCommand::Pause), facts(true));
    let fx = m.step(retarget(), facts(true));
    assert!(fx.contains(&Effect::ClearBuffer), "{fx:?}");
    assert_eq!(started_ids(&fx), [(3, 2)]);
    assert_eq!(m.mode(), State::Armed);
}

/// The key that takes an offered display takes Glint out of a pause too: the tray says
/// that it records, and the pause is in no clip.
#[test]
fn a_display_taken_out_of_a_pause_starts_the_buffer_over() {
    let mut m = machine();
    armed_on(&mut m, "Game.exe", 9);
    let failed = PipelineEvent::Stopped(Err(PipelineError::Capture("lost device".into())));
    m.step(Input::Pipeline(1, failed), facts(true));
    m.step(Input::Tray(TrayCommand::Pause), facts(true));
    let retarget = Input::Hotkey {
        action: HotkeyAction::Retarget,
        at: T0,
        focused: Some(game("Game.exe", 9)),
    };
    let fx = m.step(retarget, facts(true));
    assert!(profiles_written(&fx).is_some(), "the offer is taken");
    assert!(fx.contains(&Effect::ClearBuffer), "{fx:?}");
    assert!(fx.contains(&Effect::Tray(TrayState::Armed)), "{fx:?}");
    assert_eq!(m.mode(), State::Armed);
}

#[test]
fn resume_after_the_game_closed_takes_the_focused_game() {
    let mut m = machine();
    armed_on(&mut m, "Game.exe", 2);
    m.step(Input::Tray(TrayCommand::Pause), facts(true));
    m.step(Input::Foreground(Some(game("Other.exe", 3))), facts(false));
    let fx = m.step(Input::Tray(TrayCommand::Resume), facts(false));
    assert_eq!(started_ids(&fx), [(2, 3)]);
}

#[test]
fn hotkey_problems_are_reported() {
    let env = env();
    let mut config = Config::default();
    config.hotkeys.retarget = "Shift+Q".into();
    let (mut m, startup) = Machine::new(config, env, T0);
    assert!(startup.iter().any(|e| matches!(
        e,
        Effect::Signal(Signal::HotkeyInvalid {
            action: HotkeyAction::Retarget,
            ..
        })
    )));
    let Some(Effect::RegisterHotkeys(wanted)) = startup
        .iter()
        .find(|e| matches!(e, Effect::RegisterHotkeys(_)))
    else {
        panic!("{startup:?}");
    };
    assert_eq!(wanted.len(), 4, "the invalid one is not registered");
    // Windows refuses the secondary save combination.
    let fx = m.step(
        Input::HotkeysGranted(vec![true, false, true, true]),
        facts(true),
    );
    assert_eq!(
        fx,
        [Effect::Signal(Signal::HotkeyTaken {
            action: HotkeyAction::SaveSecondary,
            combo: "Alt+Shift+F10".into()
        })]
    );
    let problems = m.status(&status_at(T0)).problems;
    assert_eq!(
        problems,
        [
            Problem::HotkeyInvalid(HotkeyAction::Retarget),
            Problem::HotkeyTaken(HotkeyAction::SaveSecondary)
        ]
    );
}

/// The guide has the save keys pressed in the app's own window: they are lent to it, and
/// come back once it no longer asks, or as soon as another window is seen in front.
#[test]
fn the_save_keys_are_lent_to_the_guide_and_come_back() {
    let mut m = machine();
    // Whether the save keys are among those asked for, if any are.
    let held = |fx: &[Effect]| {
        let asked = |e: &Effect| {
            let Effect::RegisterHotkeys(keys) = e else {
                return None;
            };
            Some(keys.iter().any(|(a, _)| *a == HotkeyAction::Save))
        };
        fx.iter().find_map(asked)
    };
    let app = || {
        let window = game("glint-app.exe", 4);
        Input::Foreground(Some(window))
    };
    let lend = |m: &mut Machine, ms| {
        let fx = m.step(Input::Request(1, Request::LendKeys), facts_at(ms));
        assert!(fx.contains(&Effect::Reply(1, Response::Done)), "{fx:?}");
        held(&fx)
    };
    assert_eq!(lend(&mut m, 1000), Some(false));
    // The others are had still, and nothing is said of any.
    let four = Input::HotkeysGranted(vec![true; 4]);
    assert_eq!(m.step(four, facts_at(1000)), []);
    assert!(m.status(&status_at(T0)).problems.is_empty());
    assert_eq!(held(&m.step(app(), facts_at(2000))), None);
    assert_eq!(lend(&mut m, 3000), None, "once is enough");
    assert_eq!(held(&m.step(app(), facts_at(5500))), None);
    assert_eq!(held(&m.step(app(), facts_at(6100))), Some(true));
    // Away from the window, a press is a save at once.
    assert_eq!(lend(&mut m, 7000), Some(false));
    let fx = m.step(Input::Foreground(None), facts_at(7100));
    assert_eq!(held(&fx), Some(true));
}

/// Another program held a key when Glint started, and is closed later. Glint asks for
/// the keys again now and then until it has them all, says what changed once, and then
/// leaves them be.
#[test]
fn a_hotkey_another_program_let_go_is_taken_up() {
    let mut m = machine();
    let mut config = m.config().clone();
    config.hotkeys.save = "Ctrl+F9".into();
    m.step(Input::Config(Ok(Box::new(config))), facts_at(1000));
    let asked = |fx: &[Effect]| {
        fx.iter().find_map(|e| {
            if let Effect::RegisterHotkeys(keys) = e {
                Some(keys.len())
            } else {
                None
            }
        })
    };
    let refused = Input::HotkeysGranted(vec![false, true, true, true, true]);
    let fx = m.step(refused.clone(), facts_at(1000));
    assert!(matches!(
        fx.as_slice(),
        [Effect::Signal(Signal::HotkeyTaken { .. })]
    ));
    let retry = HOTKEY_RETRY.as_millis() as u64;
    let tick = |m: &mut Machine, ms| asked(&m.step(Input::Foreground(None), facts_at(ms)));
    assert_eq!(tick(&mut m, 999 + retry), None, "not every tick");
    assert_eq!(tick(&mut m, 1000 + retry), Some(5));
    // Still taken: nothing new to say.
    assert_eq!(m.step(refused, facts_at(1000 + retry)), []);
    assert_eq!(m.status(&status_at(T0)).problems.len(), 1);
    // Let go meanwhile, with Glint paused: saving works then too.
    m.step(Input::Tray(TrayCommand::Pause), facts_at(1000 + retry));
    assert_eq!(tick(&mut m, 1000 + 2 * retry), Some(5));
    let fx = m.step(
        Input::HotkeysGranted(vec![true; 5]),
        facts_at(1000 + 2 * retry),
    );
    let combo = "Ctrl+F9".to_owned();
    let action = HotkeyAction::Save;
    assert_eq!(fx, [Effect::Signal(Signal::HotkeyFreed { action, combo })]);
    let status = m.status(&status_at(T0));
    assert!(status.problems.is_empty());
    assert!(
        status
            .hotkeys
            .iter()
            .all(|h| h.registered || h.combo.is_empty())
    );
    assert_eq!(tick(&mut m, 1000 + 9 * retry), None);
}

#[test]
fn the_priority_is_set_at_start_and_changes_without_stopping_capture() {
    let mut config = Config::default();
    config.system.priority = Priority::High;
    let (_, startup) = Machine::new(config, env(), T0);
    assert!(startup.contains(&Effect::Priority(Priority::High)));

    let mut m = machine();
    armed_on(&mut m, "Game.exe", 1);
    let mut config = m.config().clone();
    config.system.priority = Priority::AboveNormal;
    let fx = m.step(Input::Config(Ok(Box::new(config.clone()))), facts(true));
    assert!(fx.contains(&Effect::Priority(Priority::AboveNormal)));
    assert!(!fx.contains(&Effect::StopPipeline(1)), "capture carries on");
    assert!(started_ids(&fx).is_empty());
    // Another change leaves it alone.
    config.sound.master_volume = Volume::new(0.5);
    let fx = m.step(Input::Config(Ok(Box::new(config))), facts(true));
    assert!(!fx.iter().any(|e| matches!(e, Effect::Priority(_))));
}

#[test]
fn cold_config_changes_restart_the_encoder_and_hot_ones_do_not() {
    let mut m = machine();
    armed_on(&mut m, "Game.exe", 1);
    let mut config = m.config().clone();
    config.sound.master_volume = Volume::new(0.25);
    let fx = m.step(Input::Config(Ok(Box::new(config.clone()))), facts(true));
    assert!(fx.contains(&Effect::Volume(0.25)));
    assert!(started_ids(&fx).is_empty(), "volume is hot");

    config.encode.fps = 30;
    let fx = m.step(Input::Config(Ok(Box::new(config.clone()))), facts(true));
    assert!(fx.contains(&Effect::StopPipeline(1)));
    assert_eq!(started_ids(&fx), [(2, 1)]);
    // The same config again does nothing.
    assert!(
        m.step(Input::Config(Ok(Box::new(config))), facts(true))
            .is_empty()
    );
    // A broken file keeps the config and says why.
    m.step(Input::Config(Err("bad toml".into())), facts(true));
    assert_eq!(
        m.status(&status_at(T0)).problems,
        [Problem::ConfigInvalid("bad toml".into())]
    );
}

/// the encoder's depth is a cold change; a new H.264 profile
/// also starts the buffer over, once the old encoder stops, as its packets could not
/// share a file with the new ones. A preset keeps the buffer.
#[test]
fn a_new_h264_profile_starts_the_buffer_over_and_a_preset_does_not() {
    let mut m = machine_with(|c| c.encode.codec = Codec::H264);
    armed_on(&mut m, "Game.exe", 1);
    let mut config = m.config().clone();
    config.encode.preset = glint_core::config::Preset::Quality;
    let fx = m.step(Input::Config(Ok(Box::new(config.clone()))), facts(true));
    assert_eq!(started_ids(&fx), [(2, 1)], "a preset restarts the encoder");
    assert!(!fx.contains(&Effect::ClearBuffer), "and keeps the buffer");
    config.encode.profile = glint_core::config::Profile::High;
    let fx = m.step(Input::Config(Ok(Box::new(config.clone()))), facts(true));
    let stop = fx.iter().position(|e| *e == Effect::StopPipeline(2));
    let clear = fx.iter().position(|e| *e == Effect::ClearBuffer);
    let start = fx
        .iter()
        .position(|e| matches!(e, Effect::StartPipeline { .. }));
    assert!(stop < clear && clear < start, "{fx:?}");
    assert!(stop.is_some() && start.is_some());
    // HEVC has no profile to change: its key changing alone clears nothing.
    config.encode.codec = Codec::Hevc;
    m.step(Input::Config(Ok(Box::new(config.clone()))), facts(true));
    config.encode.profile = glint_core::config::Profile::Baseline;
    let fx = m.step(Input::Config(Ok(Box::new(config))), facts(true));
    assert!(!fx.contains(&Effect::ClearBuffer));
}

/// A source never stops for a new size; a pipeline restarted for any
/// other reason does not announce the game again.
#[test]
fn a_restarted_pipeline_is_quiet_and_a_stall_is_a_problem_until_it_clears() {
    let mut m = machine();
    armed_on(&mut m, "Game.exe", 1);
    m.step(
        Input::Pipeline(1, PipelineEvent::Stalled(true)),
        facts(true),
    );
    assert_eq!(m.status(&status_at(T0)).problems, [Problem::CaptureStalled]);
    m.step(
        Input::Pipeline(1, PipelineEvent::Stalled(false)),
        facts(true),
    );
    assert!(m.status(&status_at(T0)).problems.is_empty());
    let lost = PipelineEvent::Stopped(Err(PipelineError::Encode("lost device".into())));
    let fx = m.step(Input::Pipeline(1, lost), facts(true));
    assert!(!fx.contains(&Effect::ClearBuffer), "the buffer stays");
    let fx = m.step(Input::Retry(1), facts(true));
    assert_eq!(started_ids(&fx), [(2, 1)]);
    // The restarted encoder does not announce itself again.
    let fx = m.step(Input::Pipeline(2, started()), facts(true));
    assert!(cues(&fx).is_empty());
}

#[test]
fn quit_stops_capture_then_shuts_down() {
    let mut m = machine();
    armed_on(&mut m, "Game.exe", 1);
    let fx = m.step(Input::Quit, facts(true));
    assert_eq!(fx, [Effect::StopPipeline(1), Effect::Shutdown]);
}

#[test]
fn status_reports_the_buffer_and_uptime_it_is_given() {
    let m = machine();
    let status = m.status(&StatusFacts {
        buffer: Stats {
            span: Duration::from_millis(1500),
            bytes: 10,
            packets: 3,
            gops: 2,
        },
        now: at(4000),
        inputs: vec!["Headset Microphone".into()],
        ..StatusFacts::default()
    });
    assert_eq!(status.inputs, ["Headset Microphone"]);
    assert_eq!(status.buffer.span_ms, 1500);
    assert_eq!(status.buffer.gops, 2);
    assert_eq!(status.uptime_ms, 4000);
    assert_eq!(status.clips_root, "clips");
}

fn facts_at(ms: u64) -> Facts {
    Facts {
        now: at(ms),
        target_alive: true,
    }
}

fn audio_stops(effects: &[Effect]) -> Vec<u64> {
    effects
        .iter()
        .filter_map(|e| {
            if let Effect::StopAudio(id) = e {
                Some(*id)
            } else {
                None
            }
        })
        .collect()
}

/// the game's sound follows the captured game, the mic runs alongside, and
/// both stop while paused; their buffers carry on across video encoder restarts.
#[test]
fn tracks_follow_capture_and_survive_encoder_restarts() {
    let mut m = machine_with_audio(|_| {});
    let fx = m.step(Input::Foreground(Some(game("One.exe", 7))), facts(true));
    let starts = audio_starts(&fx);
    assert_eq!(
        starts
            .iter()
            .map(|(_, k, t)| (k.clone(), t.clone()))
            .collect::<Vec<_>>(),
        [
            (TrackKey::Game, AudioTarget::ProcessTree(7)),
            (TrackKey::Mic, AudioTarget::Input(String::new())),
            // Track 1 mixes them.
            (
                TrackKey::Mix(1),
                AudioTarget::Mix(vec![TrackKey::Game, TrackKey::Mic])
            ),
        ]
    );
    let (game_id, mic_id) = (starts[0].0, starts[1].0);
    m.step(Input::Audio(game_id, audio_started("One")), facts(true));
    m.step(
        Input::Audio(mic_id, audio_started("Microphone (Focusrite)")),
        facts(true),
    );
    let status = m.status(&status_at(T0));
    assert_eq!(status.audio.len(), 3);
    assert_eq!(
        status.audio[1].name, "Microphone (Focusrite)",
        "a device names itself"
    );

    // The video encoder fails and restarts: audio keeps running throughout.
    let lost = PipelineEvent::Stopped(Err(PipelineError::Encode("lost device".into())));
    let fx = m.step(Input::Pipeline(1, lost), facts(true));
    assert!(audio_starts(&fx).is_empty() && audio_stops(&fx).is_empty());
    let fx = m.step(Input::Retry(1), facts(true));
    assert_eq!(started_ids(&fx), [(2, 7)]);
    assert!(audio_starts(&fx).is_empty() && audio_stops(&fx).is_empty());

    // Retargeting moves the game track to the new process; the mic stays.
    let fx = m.step(
        Input::Hotkey {
            action: HotkeyAction::Retarget,
            at: T0,
            focused: Some(game("Two.exe", 8)),
        },
        facts(true),
    );
    assert_eq!(audio_stops(&fx), [game_id]);
    let starts = audio_starts(&fx);
    assert_eq!(starts.len(), 1);
    assert_eq!(starts[0].2, AudioTarget::ProcessTree(8));

    // Pause stops every track; resume starts them over with the buffer.
    let fx = m.step(Input::Tray(TrayCommand::Pause), facts(true));
    assert_eq!(audio_stops(&fx).len(), 3);
    let fx = m.step(Input::Tray(TrayCommand::Resume), facts(true));
    assert!(fx.contains(&Effect::ClearBuffer));
    assert_eq!(audio_starts(&fx).len(), 3);
}

#[test]
fn gain_is_a_hot_change_and_bitrate_a_cold_one() {
    let mut m = machine_with_audio(|_| {});
    let fx = m.step(Input::Foreground(Some(game("One.exe", 7))), facts(true));
    let mic_id = audio_starts(&fx)[1].0;
    let mut config = m.config().clone();
    config.audio.mic.muted = true;
    let fx = m.step(Input::Config(Ok(Box::new(config.clone()))), facts(true));
    assert!(
        fx.iter()
            .any(|e| matches!(e, Effect::AudioStrip { id, strip } if *id == mic_id && strip.muted)),
        "{fx:?}"
    );
    assert!(
        audio_starts(&fx).is_empty(),
        "a mute never restarts a track"
    );
    config.audio.bitrate_kbps = 96;
    let fx = m.step(Input::Config(Ok(Box::new(config))), facts(true));
    assert_eq!(audio_stops(&fx).len(), 3);
    assert_eq!(audio_starts(&fx).len(), 3);
}

/// Another mic chosen restarts the mic's track on it, by its name; the game's
/// track and the mix carry on.
#[test]
fn another_mic_restarts_only_the_mic_track() {
    let mut m = machine_with_audio(|_| {});
    let fx = m.step(Input::Foreground(Some(game("One.exe", 7))), facts(true));
    let mic_id = audio_starts(&fx)[1].0;
    let mut config = m.config().clone();
    config.audio.mic.device = "USB Mic".into();
    let fx = m.step(Input::Config(Ok(Box::new(config))), facts(true));
    assert_eq!(audio_stops(&fx), [mic_id]);
    let starts = audio_starts(&fx);
    assert_eq!(
        starts
            .iter()
            .map(|(_, k, t)| (k.clone(), t.clone()))
            .collect::<Vec<_>>(),
        [(TrackKey::Mic, AudioTarget::Input("USB Mic".into()))]
    );
}

/// With no mic chosen, the recording's is the one Windows had as its default when it
/// began. Gone, it is silent until it is back, whatever Windows makes its default
/// meanwhile: that one would be heard without anyone having chosen it. The next
/// recording asks Windows anew.
#[test]
fn a_default_mic_that_goes_is_silence_until_it_is_back() {
    let mut m = machine_with_audio(|c| c.audio.game.enabled = false);
    let one = || Input::Foreground(Some(game("One.exe", 7)));
    let begun = |fx: &[Effect]| {
        let (id, _, target) = audio_starts(fx).into_iter().next().expect("a start");
        (id, target)
    };
    let headset = || AudioTarget::Input("Headset".into());
    let windows = || AudioTarget::Input(String::new());
    let (id, target) = begun(&m.step(one(), facts_at(1_000)));
    assert_eq!(target, windows());
    let fx = m.step(Input::Audio(id, audio_started("Headset")), facts_at(1_100));
    assert!(audio_stops(&fx).is_empty(), "it goes on: {fx:?}");
    let fx = m.step(one(), facts_at(2_000));
    assert!(audio_stops(&fx).is_empty() && audio_starts(&fx).is_empty());

    let gone = || AudioNews::Stopped(Err("the audio source closed".into()));
    m.step(Input::Audio(id, gone()), facts_at(60_000));
    let (id, target) = begun(&m.step(one(), facts_at(60_500)));
    assert_eq!(target, headset(), "never another");
    m.step(Input::Audio(id, gone()), facts_at(60_600));
    let (id, target) = begun(&m.step(one(), facts_at(66_000)));
    assert_eq!(target, headset(), "however long it takes");
    m.step(Input::Audio(id, audio_started("Headset")), facts_at(66_100));

    // Chosen by its name, it is the same mic and goes on.
    let mut named = m.config().clone();
    named.audio.mic.device = "Headset".into();
    let fx = m.step(Input::Config(Ok(Box::new(named))), facts_at(67_000));
    assert!(audio_stops(&fx).is_empty(), "{fx:?}");
    // No longer chosen, Windows is asked which it is now.
    let mut unnamed = m.config().clone();
    unnamed.audio.mic.device = " ".into();
    let fx = m.step(Input::Config(Ok(Box::new(unnamed))), facts_at(68_000));
    assert_eq!(audio_stops(&fx), [id]);
    let (id, target) = begun(&fx);
    assert_eq!(target, windows());
    m.step(Input::Audio(id, audio_started("Headset")), facts_at(68_100));

    m.step(Input::Tray(TrayCommand::Pause), facts_at(69_000));
    let fx = m.step(Input::Tray(TrayCommand::Resume), facts_at(70_000));
    assert_eq!(begun(&fx).1, windows(), "another recording");
}

/// by default track 1 mixes every source and each source has a track of
/// its own after it; a clip lists them in that order, track 1 played first.
#[test]
fn a_clip_holds_the_mix_first_then_each_source() {
    let mut m = machine_with_audio(|_| {});
    let fx = m.step(Input::Foreground(Some(game("One.exe", 7))), facts(true));
    let starts = audio_starts(&fx);
    m.step(Input::Pipeline(1, started()), facts(true));
    for ((id, _, _), name) in starts.iter().zip(["One", "Microphone", ""]) {
        m.step(Input::Audio(*id, audio_started(name)), facts(true));
    }
    let fx = m.step(
        Input::Hotkey {
            action: HotkeyAction::Save,
            at: at(900),
            focused: None,
        },
        facts(true),
    );
    let Some(Effect::Save(order)) = fx.iter().find(|e| matches!(e, Effect::Save(_))) else {
        panic!("{fx:?}");
    };
    let tracks: Vec<(TrackKey, TrackRole, &str, bool, Vec<&str>)> = order
        .tracks_of(&game("One.exe", 7).game())
        .iter()
        .map(|t| {
            let sources = t.sources.iter().map(String::as_str).collect();
            (t.key.clone(), t.role, t.name.as_str(), t.default, sources)
        })
        .collect();
    assert_eq!(
        tracks,
        [
            (
                TrackKey::Mix(1),
                TrackRole::Mix,
                "One + Microphone",
                true,
                vec!["game", "mic"]
            ),
            (TrackKey::Game, TrackRole::Game, "One", false, vec!["game"]),
            (
                TrackKey::Mic,
                TrackRole::Mic,
                "Microphone",
                false,
                vec!["mic"]
            ),
        ]
    );
}

/// routing and strips change while recording: a mix takes new sources
/// without a restart, and one left with a single source stops.
#[test]
fn routing_changes_are_hot() {
    let mut m = machine_with_audio(|_| {});
    let fx = m.step(Input::Foreground(Some(game("One.exe", 7))), facts(true));
    let mix_id = audio_starts(&fx)[2].0;
    let mut config = m.config().clone();
    config.audio.apps.push(glint_core::config::AppTrack {
        exe: "Discord.exe".into(),
        tracks: vec![1, 4],
        ..Default::default()
    });
    let fx = m.step(Input::Config(Ok(Box::new(config.clone()))), facts(true));
    assert!(audio_starts(&fx).is_empty() && audio_stops(&fx).is_empty());
    assert!(fx.contains(&Effect::MixSources {
        id: mix_id,
        sources: vec![
            TrackKey::Game,
            TrackKey::Mic,
            TrackKey::App("discord.exe".into())
        ],
    }));
    // The game and the mic leave track 1: only Discord is left in it, alone.
    config.audio.game.tracks = vec![2];
    config.audio.mic.tracks = vec![3];
    let fx = m.step(Input::Config(Ok(Box::new(config))), facts(true));
    assert_eq!(audio_stops(&fx), [mix_id]);
}

/// a game can keep its own strip for a source; the rest follow the shared
/// mixer, and switching games switches strips without a restart.
#[test]
fn a_games_own_strip_replaces_the_shared_one() {
    use glint_core::mixer::{Own, Strip};
    use glint_core::profiles::{Profile, Profiles};
    let mut m = machine_with_audio(|_| {});
    let mut profiles = Profiles::default();
    let mut two = Profile::for_game("Two.exe", "Two", &profiles.default);
    two.mixer.push(Own {
        source: "mic".into(),
        strip: Strip {
            gain: 0.5,
            mono: true,
            tracks: vec![3],
            ..Strip::default()
        },
    });
    profiles.set(two);
    m.step(Input::Profiles(Ok(Box::new(profiles))), facts(true));
    let fx = m.step(Input::Foreground(Some(game("One.exe", 7))), facts(true));
    let mic_id = audio_starts(&fx)[1].0;
    let fx = m.step(
        Input::Hotkey {
            action: HotkeyAction::Retarget,
            at: T0,
            focused: Some(game("Two.exe", 8)),
        },
        facts(true),
    );
    let strip = fx.iter().find_map(|e| {
        if let Effect::AudioStrip { id, strip } = e
            && *id == mic_id
        {
            Some(strip.clone())
        } else {
            None
        }
    });
    assert_eq!(strip.map(|s| (s.gain, s.mono)), Some((0.5, true)));
    // Its mic left track 1, so the mix there is the game alone: no mix runs.
    assert!(
        !audio_starts(&fx)
            .iter()
            .any(|(_, k, _)| matches!(k, TrackKey::Mix(_)))
    );
    assert!(audio_stops(&fx).len() == 2, "the game's track and the mix");
}

/// Studio's meters ask for the running sources' levels.
#[test]
fn levels_are_asked_of_the_running_sources() {
    let mut m = machine_with_audio(|_| {});
    m.step(Input::Foreground(Some(game("One.exe", 7))), facts(true));
    let fx = m.step(Input::Request(4, Request::Levels), facts(true));
    assert!(fx.contains(&Effect::ReplyLevels {
        id: 4,
        sources: vec![
            (TrackKey::Game, "game".into()),
            (TrackKey::Mic, "mic".into())
        ],
    }));
}

#[test]
fn a_failed_track_is_a_problem_and_retries_after_a_wait() {
    let mut m = machine_with_audio(|c| c.audio.mic.enabled = false);
    let fx = m.step(Input::Foreground(Some(game("One.exe", 7))), facts_at(1000));
    let id = audio_starts(&fx)[0].0;
    m.step(
        Input::Audio(id, AudioNews::Stopped(Err("loopback refused".into()))),
        facts_at(1000),
    );
    assert!(
        m.status(&status_at(at(1000)))
            .problems
            .iter()
            .any(|p| matches!(
                p,
                Problem::AudioFailed {
                    role: TrackRole::Game,
                    ..
                }
            ))
    );
    let soon = 1000 + SOURCE_RETRY.as_millis() as u64 - 1;
    let fx = m.step(Input::Foreground(Some(game("One.exe", 7))), facts_at(soon));
    assert!(audio_starts(&fx).is_empty(), "no retry storm");
    let later = 1000 + SOURCE_RETRY.as_millis() as u64;
    let fx = m.step(Input::Foreground(Some(game("One.exe", 7))), facts_at(later));
    assert_eq!(audio_starts(&fx).len(), 1);
}

/// A mic whose device changed (another sample rate, a headset pulled out) has a new
/// one a moment later: a track that had been recording is started again at the next
/// tick. Only one that fails again waits, as does one that fails as soon as it starts.
#[test]
fn a_track_lost_while_recording_is_back_at_the_next_tick() {
    let mut m = machine_with_audio(|c| c.audio.game.enabled = false);
    let mic = |m: &mut Machine, ms| {
        let fx = m.step(Input::Foreground(Some(game("One.exe", 7))), facts_at(ms));
        audio_starts(&fx).first().map(|(id, _, _)| *id)
    };
    let lost = |m: &mut Machine, id, ms| {
        let gone = AudioNews::Stopped(Err("the audio source closed".into()));
        let fx = m.step(Input::Audio(id, gone), facts_at(ms));
        assert!(audio_starts(&fx).is_empty(), "not in the same moment");
    };
    let first = mic(&mut m, 1_000).expect("started");
    m.step(
        Input::Audio(first, audio_started("Headset")),
        facts_at(1_100),
    );
    lost(&mut m, first, 60_000);
    let second = mic(&mut m, 60_500).expect("back at the next tick");
    // The new one does not open either: now it waits.
    lost(&mut m, second, 60_600);
    assert_eq!(mic(&mut m, 61_500), None);
    let third = mic(&mut m, 65_600).expect("after the wait");
    // It opens and is lost at once, again and again: no storm.
    m.step(
        Input::Audio(third, audio_started("Webcam")),
        facts_at(65_700),
    );
    lost(&mut m, third, 65_800);
    assert_eq!(mic(&mut m, 66_500), None);
    assert!(mic(&mut m, 70_800).is_some());
}

/// A track that stopped on its own is let go. Each retry starts a new one, and
/// every one before it would otherwise be held until Glint quits: a mic that is
/// refused, retried every few seconds, held hundreds an hour.
#[test]
fn a_track_that_stopped_on_its_own_is_let_go() {
    let mut m = machine_with_audio(|c| c.audio.mic.enabled = false);
    let fx = m.step(Input::Foreground(Some(game("One.exe", 7))), facts_at(1000));
    let first = audio_starts(&fx)[0].0;
    let failed = Err("loopback refused".into());
    let fx = m.step(
        Input::Audio(first, AudioNews::Stopped(failed)),
        facts_at(1000),
    );
    assert!(fx.contains(&Effect::StopAudio(first)), "{fx:?}");
    // The retry's track ends cleanly: let go too.
    let later = 1000 + SOURCE_RETRY.as_millis() as u64;
    let fx = m.step(Input::Foreground(Some(game("One.exe", 7))), facts_at(later));
    let next = audio_starts(&fx)[0].0;
    let fx = m.step(
        Input::Audio(next, AudioNews::Stopped(Ok(()))),
        facts_at(later),
    );
    assert!(fx.contains(&Effect::StopAudio(next)), "{fx:?}");
}

#[test]
fn a_listed_app_is_recorded_while_it_runs() {
    let mut m = machine_with_audio(|c| {
        c.audio.mic.enabled = false;
        c.audio.apps.push(glint_core::config::AppTrack {
            exe: "Discord.exe".into(),
            ..Default::default()
        });
    });
    assert!(m.wanted_apps().is_empty(), "nothing is captured");
    m.step(Input::Foreground(Some(game("One.exe", 7))), facts(true));
    assert_eq!(m.wanted_apps(), ["discord.exe"]);
    let discord = RunningApp {
        exe: "discord.exe".into(),
        pid: 99,
        name: "Discord".into(),
    };
    let fx = m.step(Input::Apps(vec![discord]), facts(true));
    let starts = audio_starts(&fx);
    assert_eq!(
        starts
            .iter()
            .map(|(_, k, t)| (k.clone(), t.clone()))
            .collect::<Vec<_>>(),
        [(
            TrackKey::App("discord.exe".into()),
            AudioTarget::ProcessTree(99)
        )]
    );
    // Its game closes with another in front, which is captured at once: the app was
    // running all along, so its sound has no hole.
    m.step(Input::Foreground(Some(game("Two.exe", 8))), facts(true));
    let closed = PipelineEvent::Stopped(Err(PipelineError::TargetClosed));
    let fx = m.step(Input::Pipeline(1, closed), facts(false));
    assert_eq!(started_ids(&fx), [(2, 8)]);
    assert!(!audio_stops(&fx).contains(&starts[0].0));
    let fx = m.step(Input::Apps(Vec::new()), facts(true));
    assert_eq!(audio_stops(&fx), [starts[0].0]);
}

/// The tracks a save pressed at `ms` has, by name.
fn track_names(m: &mut Machine, ms: u64) -> Vec<String> {
    let action = HotkeyAction::Save;
    let press = Input::Hotkey {
        action,
        at: at(ms),
        focused: None,
    };
    let fx = m.step(press, facts_at(ms));
    let Some(Effect::Save(order)) = fx.iter().find(|e| matches!(e, Effect::Save(_))) else {
        panic!("{fx:?}");
    };
    let tracks = order.tracks_of(&Game::default()).iter();
    tracks.map(|t| t.name.clone()).collect()
}

/// An app that quit is in clips for as long as the buffer reaches back to it, then in
/// none: hours later its track would be silence from end to end, which every save
/// waits for. A buffer that is kept, with nothing recorded, still has all it held.
#[test]
fn an_app_that_quit_leaves_the_clips_as_it_leaves_the_buffer() {
    let mut m = machine_with_audio(|c| {
        c.buffer.seconds = 120;
        c.buffer.keep_seconds = 3600;
        c.audio.apps.push(glint_core::config::AppTrack {
            exe: "Discord.exe".into(),
            tracks: vec![1, 4],
            ..glint_core::config::AppTrack::default()
        });
    });
    let discord = RunningApp {
        exe: "discord.exe".into(),
        pid: 50,
        name: "Discord".into(),
    };
    let names = |id: u64, key: &TrackKey| {
        let name = match key {
            TrackKey::Game => "One",
            TrackKey::Mic => "Mic",
            TrackKey::App(_) => "Discord",
            TrackKey::Mix(_) => "",
        };
        Input::Audio(id, audio_started(name))
    };
    let runs = |m: &mut Machine, pipeline: u64, ms: u64| {
        let one = Some(game("One.exe", 7));
        let mut fx = m.step(Input::Foreground(one), facts_at(ms));
        fx.extend(m.step(Input::Apps(vec![discord.clone()]), facts_at(ms)));
        for (id, key, _) in audio_starts(&fx) {
            m.step(names(id, &key), facts_at(ms));
        }
        m.step(Input::Pipeline(pipeline, started()), facts_at(ms));
        let frames = PipelineEvent::Progress {
            frames: 300,
            dropped: 0,
        };
        m.step(Input::Pipeline(pipeline, frames), facts_at(ms + 5000));
    };
    let all = ["One + Mic + Discord", "One", "Mic", "Discord"];
    runs(&mut m, 1, 0);
    m.step(Input::Apps(Vec::new()), facts_at(10_000));
    assert_eq!(track_names(&mut m, 20_000), all);
    assert_eq!(track_names(&mut m, 130_000), all);
    m.step(Input::Apps(Vec::new()), facts_at(133_000));
    assert_eq!(track_names(&mut m, 133_000), ["One + Mic", "One", "Mic"]);
    // It is started again: from now on it is in clips again.
    runs(&mut m, 1, 200_000);
    assert_eq!(track_names(&mut m, 210_000), all);
    // The game closes, and nothing pushes what it left out of the buffer.
    let closed = PipelineEvent::Stopped(Err(PipelineError::TargetClosed));
    m.step(Input::Pipeline(1, closed), facts_at(220_000));
    m.step(Input::Foreground(None), facts_at(900_000));
    assert_eq!(track_names(&mut m, 900_000), all);
    // Nor does a capture that has not recorded anything yet.
    m.step(
        Input::Foreground(Some(game("One.exe", 8))),
        facts_at(901_000),
    );
    m.step(Input::Pipeline(2, started()), facts_at(901_500));
    assert_eq!(track_names(&mut m, 901_600).len(), 4);
}

#[test]
fn markers_and_recorded_tracks_go_into_the_save_game_first() {
    let mut m = machine_with_audio(|_| {});
    let fx = m.step(Input::Foreground(Some(game("One.exe", 7))), facts(true));
    let starts = audio_starts(&fx);
    m.step(Input::Pipeline(1, started()), facts(true));
    // The mic reports first; the clip still lists the game's sound first.
    m.step(
        Input::Audio(starts[1].0, audio_started("Microphone")),
        facts(true),
    );
    m.step(Input::Audio(starts[0].0, audio_started("One")), facts(true));
    let fx = m.step(
        Input::Hotkey {
            action: HotkeyAction::Marker,
            at: at(700),
            focused: None,
        },
        facts(true),
    );
    assert_eq!(cues(&fx), [cue::MARKER]);
    let fx = m.step(
        Input::Hotkey {
            action: HotkeyAction::Save,
            at: at(900),
            focused: None,
        },
        facts(true),
    );
    let Some(Effect::Save(order)) = fx.iter().find(|e| matches!(e, Effect::Save(_))) else {
        panic!("{fx:?}");
    };
    let tracks: Vec<(TrackRole, &str, bool)> = order
        .tracks_of(&game("One.exe", 7).game())
        .iter()
        .map(|t| (t.role, t.name.as_str(), t.default))
        .collect();
    assert_eq!(
        tracks,
        [
            (TrackRole::Game, "One", true),
            (TrackRole::Mic, "Microphone", false)
        ]
    );
    assert_eq!(order.markers, [at(700)]);
    assert_eq!(order.webcam, None);
}

#[test]
fn a_marker_without_capture_fails_audibly() {
    let mut m = machine();
    let fx = m.step(
        Input::Hotkey {
            action: HotkeyAction::Marker,
            at: T0,
            focused: None,
        },
        facts(true),
    );
    assert_eq!(cues(&fx), [cue::FAILED]);
}

/// the camera records while a game is captured, only when turned on, and a
/// clip names it once it has recorded.
#[test]
fn the_camera_records_while_capturing_when_turned_on() {
    use glint_core::{profiles::Profiles, scene::Source};
    let mut m = machine();
    let fx = m.step(Input::Foreground(Some(game("One.exe", 7))), facts(true));
    assert!(
        !fx.iter().any(|e| matches!(e, Effect::StartWebcam { .. })),
        "off by default"
    );

    let mut m = machine_with(|c| c.webcam.enabled = true);
    let fx = m.step(Input::Foreground(Some(game("One.exe", 7))), facts(true));
    let Some(Effect::StartWebcam { id, webcam }) =
        fx.iter().find(|e| matches!(e, Effect::StartWebcam { .. }))
    else {
        panic!("{fx:?}");
    };
    assert_eq!((webcam.width, webcam.height, webcam.fps), (1280, 720, 30));
    let id = *id;
    m.step(Input::Pipeline(1, started()), facts(true));
    m.step(
        Input::Webcam(
            id,
            WebcamNews::Started {
                backend: "AMF".into(),
                stream: Some(StreamInfo {
                    codec: Codec::Hevc,
                    width: 1280,
                    height: 720,
                    fps: 30,
                    color: glint_core::media::Color::default(),
                }),
                device: "Elgato Facecam MK.2".into(),
            },
        ),
        facts(true),
    );
    assert!(m.status(&status_at(T0)).webcam.is_some_and(|w| w.live));
    let fx = m.step(
        Input::Hotkey {
            action: HotkeyAction::Save,
            at: T0,
            focused: None,
        },
        facts(true),
    );
    let Some(Effect::Save(order)) = fx.iter().find(|e| matches!(e, Effect::Save(_))) else {
        panic!("{fx:?}");
    };
    let camera = order.webcam.as_ref().expect("the camera ran");
    assert_eq!(
        (camera.device.as_str(), camera.encoder.as_str()),
        ("Elgato Facecam MK.2", "AMF")
    );
    // Taken out of the layout, it stops at once; put back, it starts again.
    let with = |sources: Vec<Source>| {
        let mut profiles = Profiles::default();
        *profiles.default.sources_mut() = sources;
        Input::Profiles(Ok(Box::new(profiles)))
    };
    let fx = m.step(with(vec![Source::game()]), facts(true));
    assert!(fx.contains(&Effect::StopWebcam(id)), "{fx:?}");
    let fx = m.step(with(vec![Source::game(), Source::webcam()]), facts(true));
    let again = |e: &&Effect| matches!(e, Effect::StartWebcam { .. });
    let Some(Effect::StartWebcam { id, .. }) = fx.iter().find(again) else {
        panic!("{fx:?}");
    };
    let id = *id;
    // The game closes: the camera stops, and the clip it recorded stays saveable.
    let fx = m.step(Input::Foreground(None), facts(false));
    assert!(fx.contains(&Effect::StopWebcam(id)));
}

#[test]
fn a_silent_game_track_is_a_problem_a_silent_mic_is_not() {
    let mut m = machine_with_audio(|_| {});
    let fx = m.step(Input::Foreground(Some(game("One.exe", 7))), facts(true));
    let starts = audio_starts(&fx);
    for (id, _, _) in &starts {
        m.step(Input::Audio(*id, audio_started("x")), facts(true));
        m.step(Input::Audio(*id, AudioNews::Silent(true)), facts(true));
    }
    let silent: Vec<_> = m
        .status(&status_at(T0))
        .problems
        .into_iter()
        .filter(|p| matches!(p, Problem::SilentTrack { .. }))
        .collect();
    assert_eq!(silent.len(), 1);
    assert!(matches!(
        &silent[0],
        Problem::SilentTrack {
            role: TrackRole::Game,
            ..
        }
    ));
}

fn profile_of(fx: &[Effect]) -> Option<glint_core::profiles::Profile> {
    fx.iter().find_map(|e| {
        if let Effect::StartPipeline { profile, .. } = e {
            Some((**profile).clone())
        } else {
            None
        }
    })
}

/// the captured game's own profile applies; others follow the default.
#[test]
fn a_game_starts_with_its_own_profile() {
    use glint_core::profiles::{Output, Profile, Profiles};
    let mut m = machine();
    let mut profiles = Profiles::default();
    let mut own = Profile::for_game("Two.exe", "Two", &profiles.default);
    own.output = Output {
        width: 1920,
        height: 1080,
        fps: 60,
    };
    own.sources_mut().pop();
    profiles.set(own.clone());
    m.step(Input::Profiles(Ok(Box::new(profiles))), facts(true));

    let fx = m.step(Input::Foreground(Some(game("One.exe", 1))), facts(true));
    assert_eq!(profile_of(&fx).map(|p| p.exe), Some(String::new()));
    let fx = m.step(
        Input::Hotkey {
            action: HotkeyAction::Retarget,
            at: T0,
            focused: Some(game("two.EXE", 2)),
        },
        facts(true),
    );
    assert_eq!(profile_of(&fx), Some(own));
}

/// a scene change for the captured game swaps in, nothing restarts; an output
/// change restarts the encoder; a change to another game's profile does nothing now.
/// Studio's change is written to disk and answered.
#[test]
fn scene_changes_are_hot_and_output_changes_are_cold() {
    use glint_core::profiles::{Profile, Profiles};
    let mut m = machine();
    m.step(Input::Foreground(Some(game("One.exe", 1))), facts(true));
    m.step(Input::Pipeline(1, started()), facts(true));

    let mut moved = Profiles::default().default;
    moved.sources_mut()[1].placement.x = 0.2;
    let fx = m.step(
        Input::Request(5, Request::SetProfile(Box::new(moved.clone()))),
        facts(true),
    );
    assert!(fx.contains(&Effect::SetScene(moved.sources().to_vec())));
    assert!(
        !fx.iter()
            .any(|e| matches!(e, Effect::StopPipeline(_) | Effect::StartPipeline { .. }))
    );
    assert!(
        fx.iter()
            .any(|e| matches!(e, Effect::WriteProfiles(p) if p.default == moved))
    );
    let fx = m.step(Input::ProfilesWritten(Ok(())), facts(true));
    assert_eq!(fx, [Effect::Reply(5, Response::Done)]);

    let mut smaller = moved.clone();
    smaller.output.width = 1280;
    let fx = m.step(
        Input::Request(6, Request::SetProfile(Box::new(smaller.clone()))),
        facts(true),
    );
    assert!(fx.contains(&Effect::StopPipeline(1)));
    assert_eq!(profile_of(&fx), Some(smaller));

    let other = Profile::for_game("Other.exe", "Other", &Profiles::default().default);
    let fx = m.step(
        Input::Request(7, Request::SetProfile(Box::new(other))),
        facts(true),
    );
    assert!(
        !fx.iter()
            .any(|e| matches!(e, Effect::SetScene(_) | Effect::StopPipeline(_)))
    );
    assert!(
        fx.iter()
            .any(|e| matches!(e, Effect::WriteProfiles(p) if p.games.len() == 1))
    );

    // The file read back is the same: nothing happens.
    let fx = m.step(Input::Request(8, Request::Profiles), facts(true));
    let Some(Effect::Reply(8, Response::Profiles(now))) = fx.first() else {
        panic!("{fx:?}");
    };
    let fx = m.step(Input::Profiles(Ok(now.clone())), facts(true));
    assert!(fx.iter().all(|e| matches!(e, Effect::Signal(_))), "{fx:?}");
}

#[test]
fn unusable_profiles_are_a_problem_and_keep_the_last_good_ones() {
    let mut m = machine();
    m.step(Input::Profiles(Err("bad toml".into())), facts(true));
    let problems = m.status(&status_at(T0)).problems;
    assert_eq!(
        problems,
        [Problem::ConfigInvalid("profiles.toml: bad toml".into())]
    );
    m.step(Input::Profiles(Ok(Box::default())), facts(true));
    assert!(m.status(&status_at(T0)).problems.is_empty());
}

#[test]
fn a_preview_is_answered_by_the_shell() {
    let mut m = machine();
    let fx = m.step(
        Input::Request(
            3,
            Request::Preview {
                width: 640,
                height: 360,
            },
        ),
        facts(true),
    );
    assert_eq!(
        fx,
        [Effect::ReplyPreview {
            id: 3,
            width: 640,
            height: 360
        }]
    );
}

/// a few seconds into a capture the game's frame is kept as its reference,
/// then refreshed; a timer from a pipeline that is gone does nothing.
#[test]
fn reference_frames_are_saved_while_capturing() {
    use glint_service::logic::machine::{REFERENCE_EVERY, REFERENCE_FIRST};
    let mut m = machine();
    m.step(Input::Foreground(Some(game("One.exe", 1))), facts(true));
    let fx = m.step(Input::Pipeline(1, started()), facts(true));
    assert!(fx.contains(&Effect::Schedule {
        after: REFERENCE_FIRST,
        timer: Timer::Reference(1),
    }));
    let fx = m.step(Input::Reference(1), facts(true));
    assert_eq!(
        fx,
        [
            Effect::SaveReference {
                exe: "One.exe".into()
            },
            Effect::Schedule {
                after: REFERENCE_EVERY,
                timer: Timer::Reference(1),
            },
        ]
    );
    assert!(m.step(Input::Reference(7), facts(true)).is_empty());
}

// ---- the overlay ------------------------------------------------------------------

/// Every event shown is heard: its cue goes out with it, in the same step.
fn assert_heard(fx: &[Effect]) {
    for event in overlay(fx) {
        if matches!(
            event,
            OverlayEvent::Armed { .. }
                | OverlayEvent::Retargeted { .. }
                | OverlayEvent::SavePressed { .. }
                | OverlayEvent::Saved { .. }
                | OverlayEvent::SaveFailed(_)
        ) {
            // These ride on the capture and save cues (armed, press, saved, failed).
            continue;
        }
        assert!(
            cues(fx).contains(&event.cue()),
            "{event:?} without its cue: {fx:?}"
        );
    }
}

#[test]
fn the_overlay_gets_its_settings_at_start_and_when_they_change() {
    let config = Config::default();
    let (mut m, startup) = Machine::new(config.clone(), env(), T0);
    assert!(startup.contains(&Effect::OverlaySettings(
        Box::new(config.overlay.clone()),
        None
    )));
    let mut changed = config;
    changed.overlay.corner = glint_core::config::Corner::TopLeft;
    let fx = m.step(Input::Config(Ok(Box::new(changed.clone()))), facts(true));
    assert!(fx.contains(&Effect::OverlaySettings(
        Box::new(changed.overlay.clone()),
        None
    )));
    // Something else changing leaves the overlay alone.
    changed.save.seconds = 45;
    let fx = m.step(Input::Config(Ok(Box::new(changed))), facts(true));
    assert!(!fx.iter().any(|e| matches!(e, Effect::OverlaySettings(..))));
}

#[test]
fn the_overlay_and_the_tray_get_the_look_at_start_and_when_it_changes() {
    let config = Config::default();
    let (mut m, startup) = Machine::new(config.clone(), env(), T0);
    let look = |fx: &[Effect]| fx.iter().position(|e| matches!(e, Effect::Look(_)));
    let settings = |e: &Effect| matches!(e, Effect::OverlaySettings(..));
    // Before the overlay starts, so it starts in it.
    assert!(look(&startup) < startup.iter().position(settings));
    let mut changed = config;
    changed.look.theme = glint_core::config::ThemeName::Rose;
    let fx = m.step(Input::Config(Ok(Box::new(changed.clone()))), facts(true));
    assert!(fx.contains(&Effect::Look(Box::new(changed.look.clone()))));
    changed.save.seconds = 45;
    let fx = m.step(Input::Config(Ok(Box::new(changed))), facts(true));
    assert_eq!(look(&fx), None);
}

#[test]
fn the_overlay_hears_windows_animation_switch_while_it_follows_windows() {
    use glint_core::config::ReducedMotion;
    for (reduced, told) in [
        (ReducedMotion::System, 1),
        (ReducedMotion::Always, 0),
        (ReducedMotion::Never, 0),
    ] {
        let mut config = Config::default();
        config.motion.reduced = reduced;
        let (mut m, _) = Machine::new(config.clone(), env(), T0);
        let fx = m.step(Input::Animations, facts(true));
        // The same settings, to be read with Windows' answer of now; nothing else.
        let again = Effect::OverlaySettings(Box::new(config.overlay), None);
        assert_eq!(fx.iter().filter(|e| **e == again).count(), told);
        assert_eq!(fx.len(), told, "{reduced:?}: {fx:?}");
    }
}

#[test]
fn arming_shows_the_game_once_capture_runs_and_a_retarget_says_so() {
    let mut m = machine();
    let fx = m.step(Input::Foreground(Some(game("One.exe", 4))), facts(true));
    assert!(overlay(&fx).is_empty(), "nothing until the encoder runs");
    let fx = m.step(Input::Pipeline(1, started()), facts(true));
    assert_eq!(overlay(&fx), [OverlayEvent::Armed { game: "One".into() }]);
    assert_eq!(cues(&fx), [cue::ARMED]);

    let fx = m.step(
        Input::Hotkey {
            action: HotkeyAction::Retarget,
            at: T0,
            focused: Some(game("Two.exe", 5)),
        },
        facts(true),
    );
    assert!(overlay(&fx).is_empty());
    let fx = m.step(Input::Pipeline(2, started()), facts(true));
    assert_eq!(
        overlay(&fx),
        [OverlayEvent::Retargeted { game: "Two".into() }]
    );
    assert_eq!(cues(&fx), [cue::ARMED]);
}

#[test]
fn the_buffer_is_ready_once_it_holds_a_save_and_again_only_after_emptying() {
    let mut m = machine();
    // Not armed: nothing to be ready for.
    let fx = m.step(Input::Buffered(Duration::from_secs(40)), facts(true));
    assert!(overlay(&fx).is_empty());
    armed_on(&mut m, "One.exe", 4);
    let fx = m.step(Input::Buffered(Duration::from_secs(29)), facts(true));
    assert!(overlay(&fx).is_empty());
    let fx = m.step(Input::Buffered(Duration::from_secs(30)), facts(true));
    assert_eq!(overlay(&fx), [OverlayEvent::BufferReady { seconds: 30 }]);
    assert_heard(&fx);
    // Trimmed a keyframe at a time around the save's length: no flapping.
    for held in [29, 30, 28, 31] {
        let fx = m.step(Input::Buffered(Duration::from_secs(held)), facts(true));
        assert!(overlay(&fx).is_empty(), "{held}");
    }
    // Emptied (a reset), then full again: told again.
    m.step(Input::Buffered(Duration::from_secs(1)), facts(true));
    let fx = m.step(Input::Buffered(Duration::from_secs(30)), facts(true));
    assert_eq!(overlay(&fx), [OverlayEvent::BufferReady { seconds: 30 }]);
}

#[test]
fn a_press_carries_what_the_buffer_holds() {
    let mut m = machine();
    armed_on(&mut m, "One.exe", 4);
    m.step(Input::Buffered(Duration::from_millis(12_345)), facts(true));
    let fx = m.step(
        Input::Hotkey {
            action: HotkeyAction::Save,
            at: T0,
            focused: None,
        },
        facts(true),
    );
    assert_eq!(
        overlay(&fx),
        [OverlayEvent::SavePressed {
            requested_ms: 30_000,
            held_ms: 12_345,
        }]
    );
}

#[test]
fn a_failed_save_shows_its_failure() {
    let mut m = machine();
    armed_on(&mut m, "One.exe", 4);
    let fx = m.step(
        Input::SaveDone {
            request: None,
            game: Game::default(),
            result: Err(Failure::DiskFull),
        },
        facts(true),
    );
    assert_eq!(overlay(&fx), [OverlayEvent::SaveFailed(Failure::DiskFull)]);
    assert_eq!(cues(&fx), [cue::FAILED]);
}

#[test]
fn low_disk_warns_once_until_space_comes_back() {
    let mut m = machine();
    let fx = m.step(Input::DiskFree(LOW_DISK + 1), facts(true));
    assert!(overlay(&fx).is_empty());
    let fx = m.step(Input::DiskFree(LOW_DISK - 1), facts(true));
    assert_eq!(overlay(&fx), [OverlayEvent::LowDisk { free_gb: 4 }]);
    assert_heard(&fx);
    for free in [LOW_DISK - 2, LOW_DISK + 1, LOW_DISK_CLEAR] {
        let fx = m.step(Input::DiskFree(free), facts(true));
        assert!(overlay(&fx).is_empty(), "{free}");
    }
    m.step(Input::DiskFree(LOW_DISK_CLEAR + 1), facts(true));
    let fx = m.step(Input::DiskFree(1 << 30), facts(true));
    assert_eq!(overlay(&fx), [OverlayEvent::LowDisk { free_gb: 1 }]);
}

#[test]
fn a_burst_of_dropped_frames_warns_a_trickle_does_not() {
    let mut m = machine();
    armed_on(&mut m, "One.exe", 4);
    let progress =
        |frames, dropped| Input::Pipeline(1, PipelineEvent::Progress { frames, dropped });
    let fx = m.step(progress(300, DROPPED_MIN - 1), facts(true));
    assert!(overlay(&fx).is_empty());
    // Counted since the last report, not since the start.
    let fx = m.step(progress(600, DROPPED_MIN), facts(true));
    assert!(overlay(&fx).is_empty());
    let fx = m.step(progress(900, 2 * DROPPED_MIN + 3), facts(true));
    assert_eq!(
        overlay(&fx),
        [OverlayEvent::DroppedFrames {
            count: u32::try_from(DROPPED_MIN + 3).unwrap()
        }]
    );
    assert_heard(&fx);
}

#[test]
fn a_stall_warns_and_recovering_is_quiet() {
    let mut m = machine();
    armed_on(&mut m, "One.exe", 4);
    // The first stall of a game's window offers its display; that one
    // is the monitor's here, so it warns.
    let mut config = m.config().clone();
    config.capture.mode = glint_core::config::CaptureMode::Monitor;
    m.step(Input::Config(Ok(Box::new(config))), facts(true));
    let fx = m.step(
        Input::Pipeline(2, PipelineEvent::Stalled(true)),
        facts(true),
    );
    assert_eq!(overlay(&fx), [OverlayEvent::Stalled]);
    assert_heard(&fx);
    let fx = m.step(
        Input::Pipeline(2, PipelineEvent::Stalled(false)),
        facts(true),
    );
    assert!(overlay(&fx).is_empty());
}

#[test]
fn a_cleared_buffer_and_a_resume_show_the_reset() {
    let mut m = machine();
    let fx = m.step(Input::Foreground(Some(game("One.exe", 4))), facts(true));
    let (id, _) = started_ids(&fx)[0];
    let mut cleared = started();
    if let PipelineEvent::Started { buffer_cleared, .. } = &mut cleared {
        *buffer_cleared = true;
    }
    let fx = m.step(Input::Pipeline(id, cleared), facts(true));
    assert!(overlay(&fx).contains(&OverlayEvent::BufferReset));
    assert_heard(&fx);

    m.step(Input::Buffered(Duration::from_secs(20)), facts(true));
    m.step(Input::Tray(TrayCommand::Pause), facts(true));
    let fx = m.step(Input::Tray(TrayCommand::Resume), facts(true));
    assert!(overlay(&fx).contains(&OverlayEvent::BufferReset));
    assert_heard(&fx);
    // Paused again before anything was recorded: there is nothing to say.
    m.step(Input::Tray(TrayCommand::Pause), facts(true));
    let fx = m.step(Input::Tray(TrayCommand::Resume), facts(true));
    assert!(!overlay(&fx).contains(&OverlayEvent::BufferReset));
    assert!(!cues(&fx).contains(&OverlayEvent::BufferReset.cue()));
}

#[test]
fn muting_the_mic_and_toggling_the_camera_show_and_sound() {
    let mut config = Config::default();
    config.audio.mic.enabled = true;
    let mut m = machine_with(|c| c.audio.mic.enabled = true);
    config.save.seconds = 30;
    config.audio.game.enabled = false;
    config.audio.mic.muted = true;
    let fx = m.step(Input::Config(Ok(Box::new(config.clone()))), facts(true));
    assert_eq!(overlay(&fx), [OverlayEvent::MicMuted(true)]);
    assert_eq!(cues(&fx), [cue::MUTE]);
    config.audio.mic.muted = false;
    let fx = m.step(Input::Config(Ok(Box::new(config.clone()))), facts(true));
    assert_eq!(overlay(&fx), [OverlayEvent::MicMuted(false)]);
    assert_eq!(cues(&fx), [cue::UNMUTE]);
    config.webcam.enabled = !config.webcam.enabled;
    let fx = m.step(Input::Config(Ok(Box::new(config.clone()))), facts(true));
    assert_eq!(
        overlay(&fx),
        [OverlayEvent::WebcamToggled(config.webcam.enabled)]
    );
    assert_heard(&fx);
}

#[test]
fn a_silent_game_track_shows_a_silent_mic_does_not() {
    let mut m = machine_with_audio(|_| {});
    let fx = m.step(Input::Foreground(Some(game("One.exe", 7))), facts(true));
    let starts = audio_starts(&fx);
    let mut shown = Vec::new();
    for (id, _, _) in &starts {
        m.step(Input::Audio(*id, audio_started("x")), facts(true));
        let fx = m.step(Input::Audio(*id, AudioNews::Silent(true)), facts(true));
        assert_heard(&fx);
        shown.extend(overlay(&fx));
    }
    assert_eq!(shown, [OverlayEvent::SilentTrack]);
}

/// Many games mute themselves behind another window: that silence is no trouble. One
/// that lasts with the game in front again is.
#[test]
fn a_game_silent_behind_another_window_warns_only_once_it_lasts_in_front() {
    let mut m = machine_with_audio(|c| c.audio.mic.enabled = false);
    let fx = m.step(Input::Foreground(Some(game("One.exe", 7))), facts_at(0));
    let id = audio_starts(&fx)[0].0;
    m.step(Input::Audio(id, audio_started("x")), facts_at(0));
    let tick = |m: &mut Machine, in_front: bool, ms: u64| {
        let window = if in_front {
            game("One.exe", 7)
        } else {
            let mut other = game("notes.exe", 8);
            other.facts = Foreground {
                exe: "notes.exe".into(),
                visible: true,
                ..Foreground::default()
            };
            other
        };
        overlay(&m.step(Input::Foreground(Some(window)), facts_at(ms)))
    };
    let flagged = |m: &Machine| {
        let problems = m.status(&status_at(T0)).problems;
        problems
            .iter()
            .any(|p| matches!(p, Problem::SilentTrack { .. }))
    };
    // Behind another window for a minute, silent.
    tick(&mut m, false, 1_000);
    let fx = m.step(Input::Audio(id, AudioNews::Silent(true)), facts_at(11_000));
    assert_eq!((overlay(&fx), cues(&fx)), (vec![], vec![]));
    assert_eq!(tick(&mut m, false, 60_000), []);
    assert!(!flagged(&m));
    // In front again its sound comes back: nothing was ever wrong.
    assert_eq!(tick(&mut m, true, 61_000), []);
    m.step(Input::Audio(id, AudioNews::Silent(false)), facts_at(61_500));
    assert_eq!(tick(&mut m, true, 90_000), []);
    // The same again, but in front it stays silent.
    tick(&mut m, false, 91_000);
    m.step(Input::Audio(id, AudioNews::Silent(true)), facts_at(101_000));
    assert_eq!(tick(&mut m, true, 102_000), []);
    assert_eq!(tick(&mut m, true, 111_000), []);
    assert_eq!(tick(&mut m, true, 112_000), [OverlayEvent::SilentTrack]);
    assert!(flagged(&m));
    assert_eq!(tick(&mut m, true, 113_000), [], "told once");
}

/// Whoever records the game silent does not need to hear that it is.
#[test]
fn a_silent_game_whose_fader_is_down_is_no_trouble() {
    let mut m = machine_with_audio(|c| c.audio.game.gain = 0.0);
    let fx = m.step(Input::Foreground(Some(game("One.exe", 7))), facts(true));
    let id = audio_starts(&fx)[0].0;
    m.step(Input::Audio(id, audio_started("x")), facts(true));
    let fx = m.step(Input::Audio(id, AudioNews::Silent(true)), facts(true));
    assert_eq!((overlay(&fx), cues(&fx)), (vec![], vec![]));
    assert!(m.status(&status_at(T0)).problems.is_empty());
}

#[test]
fn debug_events_show_with_their_cue_and_unknown_names_fail() {
    let mut m = machine();
    for name in glint_core::events::NAMES {
        let fx = m.step(
            Input::Request(1, Request::DebugEvent(name.into())),
            facts(true),
        );
        let event = OverlayEvent::sample(name).unwrap();
        assert_eq!(overlay(&fx), std::slice::from_ref(&event), "{name}");
        assert_eq!(cues(&fx), [event.cue()], "{name}");
        assert!(fx.contains(&Effect::Reply(1, Response::Done)), "{name}");
    }
    let fx = m.step(
        Input::Request(2, Request::DebugEvent("nope".into())),
        facts(true),
    );
    assert!(overlay(&fx).is_empty());
    assert!(
        fx.iter()
            .any(|e| matches!(e, Effect::Reply(2, Response::Failed(_))))
    );
}

// ---- The overlay's live preview ---------------------------------------------------

fn ms(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).expect("short")
}

/// The preview timer `effects` ask for: when, after now, and its generation.
fn preview_timer(effects: &[Effect]) -> Option<(u64, u64)> {
    effects.iter().find_map(|e| {
        if let Effect::Schedule {
            after,
            timer: Timer::Preview(generation),
        } = e
        {
            Some((ms(*after), *generation))
        } else {
            None
        }
    })
}

/// A preview played out: `fx` are the effects at `from` ms, and each timer they ask
/// for fires when asked. Every moment's time and effects, `fx`'s first.
fn played(m: &mut Machine, from: u64, fx: Vec<Effect>) -> Vec<(u64, Vec<Effect>)> {
    let mut moments = vec![(from, fx)];
    while let Some((now, fx)) = moments.last()
        && let Some((after, generation)) = preview_timer(fx)
    {
        let now = now + after;
        let fx = m.step(Input::Preview(generation), facts_at(now));
        moments.push((now, fx));
    }
    moments
}

/// Each moment's time, the events shown, the cues and the HUD's changes.
type Moment = (u64, Vec<&'static str>, Vec<&'static str>, Vec<Option<Hud>>);

fn moments(played: &[(u64, Vec<Effect>)]) -> Vec<Moment> {
    played
        .iter()
        .map(|(t, fx)| {
            let shown = overlay(fx).iter().map(OverlayEvent::name).collect();
            (*t, shown, cues(fx), huds(fx))
        })
        .collect()
}

/// Only what a preview may do: show, sound, light the HUD, time itself, answer Done.
fn only_shown(played: &[(u64, Vec<Effect>)]) {
    for effect in played.iter().flat_map(|(_, fx)| fx) {
        assert!(
            matches!(
                effect,
                Effect::Cue(_)
                    | Effect::Overlay(_)
                    | Effect::Hud(_)
                    | Effect::Schedule {
                        timer: Timer::Preview(_),
                        ..
                    }
                    | Effect::Reply(_, Response::Done)
            ),
            "a preview never does {effect:?}"
        );
    }
}

#[test]
fn the_overlay_preview_plays_its_sample_with_its_cues_and_nothing_real_happens() {
    let pace = Pace::of(&Tokens::builtin());
    let (w, g, stay) = (ms(pace.written), ms(pace.gap), 2500);
    // Nothing captured yet, the HUD on: the preview lights it while it plays.
    let mut m = machine_with(|c| c.overlay.hud = true);
    let fx = m.step(Input::Request(1, Request::PreviewOverlay), facts_at(1000));
    let play = played(&mut m, 1000, fx);
    assert_eq!(
        moments(&play),
        [
            (
                1000,
                vec!["pressed"],
                vec![cue::PRESS],
                vec![Some(Hud::Live)]
            ),
            (1000 + w, vec!["saved"], vec![cue::SAVED], vec![]),
            (1000 + w + g, vec!["ready"], vec!["ready"], vec![]),
            (1000 + w + 2 * g, vec!["armed"], vec!["armed"], vec![]),
            // Its light goes as what it showed starts to leave.
            (1000 + w + 2 * g + stay, vec![], vec![], vec![None]),
        ]
    );
    // The card is a sample's: no game, no picture, no clip to reveal.
    let card = overlay(&play[1].1);
    assert!(matches!(
        card.as_slice(),
        [OverlayEvent::Saved { thumbnail, clip, game, duration_ms: 30_000, .. }]
            if thumbnail.is_empty() && clip.is_empty() && game.is_empty()
    ));
    // Nothing real: no save ordered, nothing written, scanned or filed, no signal,
    // no answer but Done, and no last save.
    only_shown(&play);
    assert!(play[0].1.contains(&Effect::Reply(1, Response::Done)));
    assert_eq!(m.status(&status_at(at(9000))).last_save, None);
}

#[test]
fn the_preview_shows_the_captured_game_on_its_frame_and_leaves_its_light_be() {
    let mut m = machine_with(|c| c.overlay.hud = true);
    armed_on(&mut m, "Roblox.exe", 7);
    let fx = m.step(Input::Request(1, Request::PreviewOverlay), facts_at(5000));
    let play = played(&mut m, 5000, fx);
    only_shown(&play);
    // The game's own light is on: the preview neither lights nor puts it out.
    assert!(play.iter().all(|(_, fx)| huds(fx).is_empty()));
    let frame = PathBuf::from("reference").join("roblox.exe.png");
    let shown: Vec<OverlayEvent> = play.iter().flat_map(|(_, fx)| overlay(fx)).collect();
    assert!(shown.iter().any(|e| matches!(
        e,
        OverlayEvent::Saved { thumbnail, clip, game, .. }
            if *thumbnail == frame.display().to_string() && clip.is_empty() && game == "Roblox"
    )));
    assert!(shown.contains(&OverlayEvent::Armed {
        game: "Roblox".into()
    }));
}

#[test]
fn pressed_again_the_preview_plays_on_and_only_then_starts_anew() {
    let pace = Pace::of(&Tokens::builtin());
    let mut m = machine();
    let first = m.step(Input::Request(1, Request::PreviewOverlay), facts_at(1000));
    // Pressed again as it plays: nothing restarts, nothing sounds twice.
    let again = m.step(Input::Request(2, Request::PreviewOverlay), facts_at(1100));
    assert_eq!(again, [Effect::Reply(2, Response::Done)]);
    let play = played(&mut m, 1000, first);
    let (last, _) = play.last().unwrap();
    // Until all it showed has left (its stay, then its exit), a press still waits.
    let over = last + 2500 + ms(pace.leave);
    let fx = m.step(
        Input::Request(3, Request::PreviewOverlay),
        facts_at(over - 1),
    );
    assert_eq!(fx, [Effect::Reply(3, Response::Done)]);
    let fx = m.step(Input::Request(4, Request::PreviewOverlay), facts_at(over));
    assert_eq!(cues(&fx), [cue::PRESS]);
    let (_, generation) = preview_timer(&fx).unwrap();
    // A timer of the first does nothing to the second.
    let stale = m.step(Input::Preview(generation - 1), facts_at(over + 5000));
    assert!(stale.is_empty(), "{stale:?}");
}

#[test]
fn the_preview_shows_only_what_shows_and_nothing_with_show_off() {
    let pace = Pace::of(&Tokens::builtin());
    // Saves and Ready switched off: they are left out, seen and heard; the next
    // chip takes Ready's place and the first comes at once.
    let mut m = machine_with(|c| c.overlay.hidden = vec!["saved".into(), "ready".into()]);
    let fx = m.step(Input::Request(1, Request::PreviewOverlay), facts_at(1000));
    let play = played(&mut m, 1000, fx);
    assert_eq!(
        moments(&play),
        [
            (1000, vec!["low_disk"], vec!["warn"], vec![]),
            (1000 + ms(pace.gap), vec!["armed"], vec!["armed"], vec![]),
        ]
    );
    // Show off: refused, and nothing shows or sounds.
    let mut m = machine_with(|c| c.overlay.enabled = false);
    let fx = m.step(Input::Request(1, Request::PreviewOverlay), facts_at(1000));
    assert_eq!(
        fx,
        [Effect::Reply(
            1,
            Response::Failed(Failure::Io("the overlay is off".into()))
        )]
    );
    // Switched off as it plays: what is still to come stays away; Show off lets
    // the rest go, the HUD's light with it.
    let mut m = machine_with(|c| c.overlay.hud = true);
    let fx = m.step(Input::Request(1, Request::PreviewOverlay), facts_at(1000));
    let (after, generation) = preview_timer(&fx).unwrap();
    let mut config = m.config().clone();
    config.overlay.hidden = vec!["saved".into()];
    m.step(Input::Config(Ok(Box::new(config.clone()))), facts_at(1100));
    let fx = m.step(Input::Preview(generation), facts_at(1000 + after));
    assert!(overlay(&fx).is_empty() && cues(&fx).is_empty(), "{fx:?}");
    config.overlay.enabled = false;
    let fx = m.step(Input::Config(Ok(Box::new(config))), facts_at(1200));
    assert_eq!(huds(&fx), [None]);
    assert!(overlay(&fx).is_empty() && cues(&fx).is_empty(), "{fx:?}");
    let fx = m.step(Input::Preview(generation), facts_at(9000));
    assert!(fx.is_empty(), "{fx:?}");
}

#[test]
fn a_real_save_takes_the_overlay_from_the_preview_and_none_starts_while_it_writes() {
    let mut m = machine();
    armed_on(&mut m, "Aniimo.exe", 7);
    let preview = m.step(Input::Request(1, Request::PreviewOverlay), facts_at(2000));
    let (_, generation) = preview_timer(&preview).unwrap();
    let save = Input::Hotkey {
        action: HotkeyAction::Save,
        at: at(2100),
        focused: None,
    };
    let fx = m.step(save, facts_at(2100));
    assert!(fx.iter().any(|e| matches!(e, Effect::Save(_))));
    // The preview's card never lands on the real save's catch.
    let fx = m.step(Input::Preview(generation), facts_at(5000));
    assert!(fx.is_empty(), "{fx:?}");
    // While the clip is written, a preview is refused: the catch is the save's.
    let fx = m.step(Input::Request(2, Request::PreviewOverlay), facts_at(2200));
    assert_eq!(fx, [Effect::Reply(2, Response::Failed(Failure::Busy))]);
    m.step(
        Input::SaveDone {
            request: None,
            game: filed("Aniimo"),
            result: Ok(Saved::default()),
        },
        facts_at(2300),
    );
    let fx = m.step(Input::Request(3, Request::PreviewOverlay), facts_at(2400));
    assert_eq!(cues(&fx), [cue::PRESS]);
}

fn huds(effects: &[Effect]) -> Vec<Option<Hud>> {
    effects
        .iter()
        .filter_map(|e| {
            if let Effect::Hud(hud) = e {
                Some(*hud)
            } else {
                None
            }
        })
        .collect()
}

fn measures(effects: &[Effect]) -> usize {
    effects
        .iter()
        .filter(|e| matches!(e, Effect::MeasureEncoderLoad))
        .count()
}

#[test]
fn the_hud_is_a_live_light_while_capture_runs_and_measures_only_while_on() {
    // Off (the default): no counters read, nothing shown.
    let mut m = machine();
    let fx = m.step(Input::Foreground(Some(game("One.exe", 4))), facts(true));
    let (id, _) = started_ids(&fx)[0];
    let fx = m.step(Input::Pipeline(id, started()), facts(true));
    assert!(huds(&fx).is_empty());
    let fx = m.step(Input::Foreground(Some(game("One.exe", 4))), facts(true));
    assert_eq!(measures(&fx), 0);

    // On: nothing before capture; the light as the encoder starts.
    let mut m = machine_with(|c| c.overlay.hud = true);
    let fx = m.step(Input::Foreground(None), facts(true));
    assert_eq!(measures(&fx), 0);
    let fx = m.step(Input::Foreground(Some(game("One.exe", 4))), facts(true));
    assert!(huds(&fx).is_empty(), "not before the encoder runs");
    let (id, _) = started_ids(&fx)[0];
    let fx = m.step(Input::Pipeline(id, started()), facts(true));
    assert_eq!(huds(&fx), [Some(Hud::Live)]);
    // Each tick while capturing asks for the load, for the System tab; the light
    // does not change with it, so nothing is redrawn.
    let fx = m.step(Input::Foreground(Some(game("One.exe", 4))), facts(true));
    assert_eq!(measures(&fx), 1);
    let fx = m.step(Input::EncoderLoad(Some(36.6)), facts(true));
    assert!(huds(&fx).is_empty());
    let cost = Input::Pipeline(
        id,
        PipelineEvent::Cost {
            take: Duration::from_millis(21),
            encode: Duration::from_millis(63),
            frames: 60,
        },
    );
    assert!(huds(&m.step(cost, facts(true))).is_empty());
    // The System tab reads them: 21 ms taking and 63 ms encoding over 60 frames.
    let perf = m.status(&status_at(Timestamp::ZERO)).perf;
    assert_eq!(
        (perf.picture_us, perf.encode_us, perf.encoder_percent),
        (350, 1_050, Some(37))
    );
    // Capture ends: the HUD goes.
    let fx = m.step(
        Input::Pipeline(id, PipelineEvent::Stopped(Ok(()))),
        facts(true),
    );
    assert_eq!(huds(&fx), [None]);
}

#[test]
fn the_hud_light_turns_warm_while_capture_stalls_or_drops_frames() {
    let mut m = machine_with(|c| c.overlay.hud = true);
    armed_on(&mut m, "One.exe", 4);
    let step =
        |m: &mut Machine, e: PipelineEvent| huds(&m.step(Input::Pipeline(1, e), facts(true)));
    assert_eq!(
        step(&mut m, PipelineEvent::Stalled(true)),
        [Some(Hud::Trouble)]
    );
    assert_eq!(
        step(&mut m, PipelineEvent::Stalled(false)),
        [Some(Hud::Live)]
    );
    // A burst of drops in a report, then a report without.
    let progress = |dropped| PipelineEvent::Progress {
        frames: 600,
        dropped,
    };
    assert_eq!(step(&mut m, progress(DROPPED_MIN)), [Some(Hud::Trouble)]);
    assert!(
        step(&mut m, progress(DROPPED_MIN * 2)).is_empty(),
        "still dropping"
    );
    assert_eq!(step(&mut m, progress(DROPPED_MIN * 2)), [Some(Hud::Live)]);
}

#[test]
fn turning_the_hud_off_takes_it_away_and_on_brings_it_back() {
    let mut m = machine_with(|c| c.overlay.hud = true);
    armed_on(&mut m, "One.exe", 4);
    let mut config = Config::default();
    config.save.seconds = 30;
    config.audio.game.enabled = false;
    config.audio.mic.enabled = false;
    let fx = m.step(Input::Config(Ok(Box::new(config.clone()))), facts(true));
    assert_eq!(huds(&fx), [None]);
    config.overlay.hud = true;
    let fx = m.step(Input::Config(Ok(Box::new(config))), facts(true));
    assert_eq!(huds(&fx), [Some(Hud::Live)]);
}

// ---- library ----------------------------------------------------------------------

fn library_entry(id: &str, unix_ms: i64) -> glint_core::library::Entry {
    glint_core::library::Entry {
        id: id.into(),
        game: "Roblox".into(),
        started_unix_ms: unix_ms,
        started_local: "2026-12-06T10:00:00".into(),
        ..glint_core::library::Entry::default()
    }
}

fn scanned(entries: &[glint_core::library::Entry]) -> Input {
    let mut index = Index::new("clips");
    index.entries = entries.to_vec();
    Input::Library(Box::new(index))
}

fn replies(effects: &[Effect]) -> Vec<Response> {
    effects
        .iter()
        .filter_map(|e| {
            if let Effect::Reply(_, r) = e {
                Some(r.clone())
            } else {
                None
            }
        })
        .collect()
}

fn library_of(m: &mut Machine) -> Index {
    let fx = m.step(Input::Request(90, Request::Library), facts(true));
    match replies(&fx).pop() {
        Some(Response::Library(index)) => *index,
        other => panic!("{other:?}"),
    }
}

fn recycles(effects: &[Effect]) -> Vec<Vec<String>> {
    effects
        .iter()
        .filter_map(|e| {
            if let Effect::Recycle { ids, .. } = e {
                Some(ids.clone())
            } else {
                None
            }
        })
        .collect()
}

const A: &str = "Clips/Roblox/a.mp4";
const B: &str = "Clips/Roblox/b.mp4";

/// A machine whose library holds clips a (older) and b.
fn with_library() -> Machine {
    let env = env();
    let (mut m, startup) = Machine::new(Config::default(), env, T0);
    assert!(
        startup.iter().any(
            |e| matches!(e, Effect::ScanLibrary { previous, .. } if previous.entries.is_empty())
        ),
        "the library is read at start"
    );
    let fx = m.step(
        scanned(&[library_entry(A, 1), library_entry(B, 2)]),
        facts(true),
    );
    assert!(fx.iter().any(|e| matches!(e, Effect::WriteIndex(_))));
    assert!(fx.iter().any(|e| matches!(
        e,
        Effect::Schedule {
            timer: Timer::Clean,
            ..
        }
    )));
    m
}

#[test]
fn the_library_is_read_at_start_newest_first_and_its_revision_moves() {
    let mut m = with_library();
    let index = library_of(&mut m);
    let ids: Vec<&str> = index.entries.iter().map(|e| e.id.as_str()).collect();
    assert_eq!(ids, [B, A]);
    assert_eq!(index.revision, 1);
    assert_eq!(m.status(&status_at(at(1))).library_revision, 1);
    // The same library again changes nothing.
    let fx = m.step(
        scanned(&[library_entry(A, 1), library_entry(B, 2)]),
        facts(true),
    );
    assert!(!fx.iter().any(|e| matches!(e, Effect::WriteIndex(_))));
}

#[test]
fn an_edit_reaches_the_index_only_once_its_sidecar_is_written() {
    let mut m = with_library();
    let fx = m.step(
        Input::Request(
            5,
            Request::EditClip {
                id: "../../windows/x.mp4".into(),
                edit: ClipEdit::Favorite(true),
            },
        ),
        facts(true),
    );
    assert!(
        matches!(replies(&fx)[..], [Response::Failed(_)]),
        "only known clips"
    );
    let fx = m.step(
        Input::Request(
            6,
            Request::EditClip {
                id: A.into(),
                edit: ClipEdit::Title("  big   win ".into()),
            },
        ),
        facts(true),
    );
    let edit = fx
        .iter()
        .find_map(|e| {
            if let Effect::EditSidecar { id, edit, .. } = e
                && id == A
            {
                Some(edit.clone())
            } else {
                None
            }
        })
        .expect("the sidecar is written first");
    assert_eq!(edit, ClipEdit::Title("big win".into()));
    assert!(replies(&fx).is_empty());
    assert_eq!(library_of(&mut m).get(A).expect("a").title, "");
    let fx = m.step(
        Input::SidecarEdited {
            request: 6,
            id: A.into(),
            edit,
            result: Ok(()),
        },
        facts(true),
    );
    assert_eq!(replies(&fx), [Response::Done]);
    let index = library_of(&mut m);
    assert_eq!(index.get(A).expect("a").title, "big win");
    assert_eq!(index.revision, 2);
}

/// A star given while the library is read is kept, though the scan had read the
/// clip before it: it shows, and the clean-up leaves the clip where it is.
#[test]
fn an_edit_made_while_the_library_is_read_outlives_the_scan() {
    let mut m = cleaning();
    let clean = Input::Clean { now_unix_ms: LATER };
    let fx = m.step(Input::Request(8, Request::Library), facts_at(40_000));
    assert!(fx.iter().any(|e| matches!(e, Effect::ScanLibrary { .. })));
    for edit in [
        ClipEdit::Favorite(false),
        ClipEdit::Favorite(true),
        ClipEdit::Title("kept".into()),
    ] {
        m.step(
            Input::SidecarEdited {
                request: 9,
                id: A.into(),
                edit,
                result: Ok(()),
            },
            facts(true),
        );
    }
    m.step(scanned(&[expired(A), newest()]), facts(true));
    let index = library_of(&mut m);
    let a = index.get(A).expect("a");
    assert_eq!((a.favorite, a.title.as_str()), (true, "kept"));
    let fx = m.step(clean.clone(), facts(true));
    assert!(recycles(&fx).is_empty(), "a starred clip is never cleaned");
    // The next scan began after the edits: it tells the clip as it is.
    m.step(scanned(&[expired(A), newest()]), facts(true));
    assert!(!library_of(&mut m).get(A).expect("a").favorite);
    assert_eq!(recycles(&m.step(clean, facts(true))), [vec![A.to_owned()]]);
}

/// The request that stars clip `id`.
fn star(request: u64, id: &str) -> Input {
    let edit = ClipEdit::Favorite(true);
    let id = id.into();
    Input::Request(request, Request::EditClip { id, edit })
}

/// The shell's answer to [`star`]: written.
fn starred(request: u64, id: &str) -> Input {
    Input::SidecarEdited {
        request,
        id: id.into(),
        edit: ClipEdit::Favorite(true),
        result: Ok(()),
    }
}

/// A star is on its way to a slow drive when the clean-up runs: the clip is left
/// alone, though the library does not show the star yet.
#[test]
fn a_clip_being_edited_is_not_cleaned() {
    let mut m = cleaning();
    let clean = Input::Clean { now_unix_ms: LATER };
    m.step(scanned(&[expired(A), expired(B), newest()]), facts(true));
    m.step(star(5, A), facts(true));
    let fx = m.step(clean.clone(), facts(true));
    assert_eq!(recycles(&fx), [vec![B.to_owned()]]);
    let fx = m.step(starred(5, A), facts(true));
    assert_eq!(replies(&fx), [Response::Done]);
    assert!(recycles(&m.step(clean, facts(true))).is_empty());
}

/// A clip deleted while its star is still being written, then taken back, has it.
#[test]
fn an_edit_written_after_its_clip_was_deleted_comes_back_with_it() {
    let mut m = with_library();
    m.step(star(5, A), facts(true));
    m.step(
        Input::Request(6, Request::DeleteClip(A.into())),
        facts(true),
    );
    m.step(starred(5, A), facts(true));
    m.step(
        Input::Request(7, Request::UndoDelete(A.into())),
        facts(true),
    );
    assert!(library_of(&mut m).get(A).expect("back").favorite);
}

/// The clip folder changes while an edit is written: the clip of the same name in
/// the new folder is another clip.
#[test]
fn an_edit_never_reaches_a_clip_of_another_folder() {
    let mut m = with_library();
    m.step(star(5, A), facts(true));
    let mut config = Config::default();
    config.clips.folder = "D:\\Clips".into();
    m.step(Input::Config(Ok(Box::new(config))), facts(true));
    let mut index = Index::new("D:\\Clips");
    index.entries = vec![library_entry(A, 1)];
    m.step(Input::Library(Box::new(index)), facts(true));
    let fx = m.step(starred(5, A), facts(true));
    assert_eq!(replies(&fx), [Response::Done]);
    assert!(!library_of(&mut m).get(A).expect("a").favorite);
}

/// A scan that fails leaves the library as it is, edits made meanwhile and all, and
/// the next one runs.
#[test]
fn a_scan_that_fails_leaves_the_library_and_the_next_one_runs() {
    let mut m = with_library();
    let ask = |m: &mut Machine, at| {
        let fx = m.step(Input::Request(8, Request::Library), facts_at(at));
        fx.iter().any(|e| matches!(e, Effect::ScanLibrary { .. }))
    };
    assert!(ask(&mut m, 40_000));
    m.step(star(9, A), facts(true));
    m.step(starred(9, A), facts(true));
    m.step(unread(), facts(true));
    assert!(ask(&mut m, 41_000), "the next one asked for runs");
    let index = library_of(&mut m);
    assert_eq!(index.entries.len(), 2);
    assert!(index.get(A).expect("a").favorite);
}

/// A clip whose sidecar cannot be written may be gone (deleted in Explorer): the
/// library is read again, so its card goes too.
#[test]
fn an_edit_that_fails_reads_the_library_again() {
    let mut m = with_library();
    let fx = m.step(
        Input::SidecarEdited {
            request: 6,
            id: A.into(),
            edit: ClipEdit::Viewed(5),
            result: Err("the clip is gone".into()),
        },
        facts(true),
    );
    assert!(matches!(replies(&fx)[..], [Response::Failed(_)]));
    assert!(fx.iter().any(|e| matches!(e, Effect::ScanLibrary { .. })));
    m.step(scanned(&[library_entry(B, 2)]), facts(true));
    assert!(library_of(&mut m).get(A).is_none());
}

/// The app stars a card as it is clicked. A star that could not be written comes off
/// again, or the user would count on it while the clean-up does not.
#[test]
fn a_star_that_could_not_be_written_comes_off_its_card() {
    let mut m = with_library();
    let before = library_of(&mut m).revision;
    m.step(star(6, A), facts(true));
    m.step(
        Input::SidecarEdited {
            request: 6,
            id: A.into(),
            edit: ClipEdit::Favorite(true),
            result: Err("the disk is full".into()),
        },
        facts(true),
    );
    let index = library_of(&mut m);
    assert!(!index.get(A).expect("a").favorite);
    assert!(index.revision > before, "the app is not told");
}

/// Edits made while the service was away reach the one that starts before it has read
/// the library: they go to their clip all the same, and the disk says whether it is
/// there. Once read, only its clips are written beside.
#[test]
fn edits_sent_before_the_library_is_read_are_not_refused() {
    let (mut m, _) = Machine::new(Config::default(), env(), T0);
    let save = |m: &mut Machine, clip: &str| {
        let edits = Box::new(glint_core::edits::EditList::new(clip, 1_000_000, 1));
        let id = clip.to_owned();
        let fx = m.step(
            Input::Request(7, Request::SaveEdits { id, edits }),
            facts(true),
        );
        fx.iter().any(|e| matches!(e, Effect::WriteEdits { .. }))
    };
    assert!(save(&mut m, A));
    m.step(unread(), facts(true));
    assert!(save(&mut m, A), "its drive is away");
    m.step(scanned(&[library_entry(B, 2)]), facts(true));
    assert!(save(&mut m, B));
    assert!(!save(&mut m, A));
}

/// The edits `fx` sends to a sidecar, each with its clip.
fn sidecar_edits(fx: &[Effect]) -> Vec<(String, ClipEdit)> {
    fx.iter()
        .filter_map(|e| {
            if let Effect::EditSidecar { id, edit, .. } = e {
                Some((id.clone(), edit.clone()))
            } else {
                None
            }
        })
        .collect()
}

/// A star given while the service was away reaches the one that starts before it has
/// read the library: it goes to its clip, and a scan that read the clip before it does
/// not take it off again. Once read, only its clips are edited.
#[test]
fn a_star_sent_before_the_library_is_read_is_kept() {
    let (mut m, _) = Machine::new(Config::default(), env(), T0);
    let fx = m.step(star(5, A), facts(true));
    assert_eq!(
        sidecar_edits(&fx),
        [(A.to_owned(), ClipEdit::Favorite(true))]
    );
    assert!(replies(&fx).is_empty());
    let fx = m.step(starred(5, A), facts(true));
    assert_eq!(replies(&fx), [Response::Done]);
    m.step(
        scanned(&[library_entry(A, 1), library_entry(B, 2)]),
        facts(true),
    );
    assert!(library_of(&mut m).get(A).expect("a").favorite);
    let fx = m.step(star(6, "Clips/Roblox/c.mp4"), facts(true));
    assert!(matches!(replies(&fx)[..], [Response::Failed(_)]));
    assert!(sidecar_edits(&fx).is_empty());
}

/// The clips' drive is away as the service starts: a star and names given meanwhile
/// wait for the library, in the order given, and the window does not. One for a clip
/// that is not there then is let go.
#[test]
fn edits_wait_for_a_library_whose_drive_is_away() {
    let (mut m, _) = Machine::new(Config::default(), env(), T0);
    let title = |to: &str| ClipEdit::Title(to.into());
    let mut request = 5;
    let mut ask = |m: &mut Machine, id: &str, edit: ClipEdit| {
        request += 1;
        let edit = Request::EditClip {
            id: id.into(),
            edit,
        };
        let mut fx = m.step(Input::Request(request, edit), facts(true));
        for (id, edit) in sidecar_edits(&fx) {
            let result = Err("its drive is away".into());
            let answer = Input::SidecarEdited {
                request,
                id,
                edit,
                result,
            };
            fx.extend(m.step(answer, facts(true)));
        }
        assert_eq!(replies(&fx), [Response::Done]);
    };
    ask(&mut m, A, title("first"));
    ask(&mut m, "Clips/Roblox/c.mp4", ClipEdit::Favorite(true));
    m.step(unread(), facts(true));
    ask(&mut m, A, title("second"));
    ask(&mut m, B, ClipEdit::Favorite(true));
    let entries = [library_entry(A, 1), library_entry(B, 2)];
    let fx = m.step(scanned(&entries), facts(true));
    let sent = sidecar_edits(&fx);
    assert_eq!(
        sent,
        [
            (A.to_owned(), title("first")),
            (A.to_owned(), title("second")),
            (B.to_owned(), ClipEdit::Favorite(true)),
        ]
    );
    for (request, (id, edit)) in sent.into_iter().enumerate() {
        let answer = Input::SidecarEdited {
            request: 100 + request as u64,
            id,
            edit,
            result: Ok(()),
        };
        m.step(answer, facts(true));
    }
    let index = library_of(&mut m);
    assert_eq!(index.get(A).expect("a").title, "second");
    assert!(index.get(B).expect("b").favorite);
    // Once: the next read sends nothing.
    assert!(sidecar_edits(&m.step(scanned(&entries), facts(true))).is_empty());
}

/// `m` with stars on the way to A and B, whose drive was away when A's was tried.
fn starred_while_away() -> Machine {
    let (mut m, _) = Machine::new(Config::default(), env(), T0);
    let known = [library_entry(A, 1), library_entry(B, 2)];
    m.step(remembered(&known), facts(true));
    let star = |m: &mut Machine, request: u64, id: &str| {
        let edit = Request::EditClip {
            id: id.into(),
            edit: ClipEdit::Favorite(true),
        };
        m.step(Input::Request(request, edit), facts(true))
    };
    let fx = star(&mut m, 6, A);
    let [(id, edit)] = &sidecar_edits(&fx)[..] else {
        panic!("{fx:?}")
    };
    let answer = Input::SidecarEdited {
        request: 6,
        id: id.clone(),
        edit: edit.clone(),
        result: Err("its drive is away".into()),
    };
    m.step(answer, facts(true));
    let fx = star(&mut m, 7, B);
    assert!(sidecar_edits(&fx).is_empty(), "{fx:?}");
    assert_eq!(replies(&fx), [Response::Done]);
    m
}

fn both_starred(m: &mut Machine) -> bool {
    let index = library_of(m);
    let starred = |id: &str| index.get(id).expect("there").favorite;
    starred(A) && starred(B)
}

/// The clips' share is off, and each write to it takes half a minute to say so: once one
/// did, the edits after it wait at once, whichever clip they are of. All of them show
/// from the start until they are written.
#[test]
fn edits_that_wait_show_and_ask_nothing_of_a_drive_that_is_away() {
    let mut m = starred_while_away();
    assert!(both_starred(&mut m));
    let known = [library_entry(A, 1), library_entry(B, 2)];
    let fx = m.step(scanned(&known), facts(true));
    let star = || ClipEdit::Favorite(true);
    assert_eq!(sidecar_edits(&fx), [(A.into(), star()), (B.into(), star())]);
    assert!(both_starred(&mut m), "on their way");
}

/// Another clip folder meanwhile: nothing is asked of the drive that is away, and the
/// edits go to their clips once their folder is the clip folder again and was read.
#[test]
fn edits_that_wait_keep_to_their_folder() {
    let mut m = starred_while_away();
    let folder = |to: &str| {
        let mut config = Config::default();
        config.clips.folder = to.into();
        Input::Config(Ok(Box::new(config)))
    };
    let known = [library_entry(A, 1), library_entry(B, 2)];
    let mut other = Index::new("D:\\Clips");
    other.entries = known.to_vec();
    for input in [folder("D:\\Clips"), Input::Library(Box::new(other))] {
        assert!(sidecar_edits(&m.step(input, facts(true))).is_empty());
    }
    assert!(!both_starred(&mut m), "others of the same names");
    m.step(folder(""), facts(true));
    let fx = m.step(scanned(&known), facts(true));
    assert_eq!(sidecar_edits(&fx).len(), 2);
}

/// A clip starred while its drive was away and deleted then: taken back, it has its star.
#[test]
fn an_edit_that_waited_reaches_a_clip_whose_delete_is_undone() {
    let mut m = starred_while_away();
    let delete = Request::DeleteClip(A.into());
    m.step(Input::Request(8, delete), facts(true));
    let known = [library_entry(A, 1), library_entry(B, 2)];
    let fx = m.step(scanned(&known), facts(true));
    let sent = sidecar_edits(&fx);
    assert_eq!(sent.len(), 2);
    for (request, (id, edit)) in [6, 7].into_iter().zip(sent) {
        let answer = Input::SidecarEdited {
            request,
            id,
            edit,
            result: Ok(()),
        };
        m.step(answer, facts(true));
    }
    let undo = Request::UndoDelete(A.into());
    m.step(Input::Request(9, undo), facts(true));
    assert!(both_starred(&mut m));
}

/// The old clip folder, on a share that is off, says that it cannot be read only once
/// another one is: that one's own read goes on.
/// Explorer takes no path with a `/` in it, and the folder may be typed by hand.
#[test]
#[cfg(windows)]
fn a_folder_typed_with_slashes_is_a_windows_path() {
    let m = machine_with(|c| c.clips.folder = "D:/My Clips/".into());
    assert_eq!(m.clips_root().as_os_str(), "D:\\My Clips");
}

#[test]
fn a_late_word_of_the_old_folder_leaves_the_new_one_alone() {
    let (mut m, _) = Machine::new(Config::default(), env(), T0);
    let mut config = Config::default();
    config.clips.folder = "D:\\Clips".into();
    let fx = m.step(Input::Config(Ok(Box::new(config))), facts(true));
    let scans = |fx: &[Effect]| {
        let scan = |e: &&Effect| matches!(e, Effect::ScanLibrary { .. });
        fx.iter().filter(scan).count()
    };
    assert_eq!(scans(&fx), 1);
    let fx = m.step(unread(), facts(true));
    assert!(fx.is_empty(), "{fx:?}");
    let fx = m.step(Input::Request(90, Request::Library), facts(true));
    assert_eq!(scans(&fx), 0, "one is running");
}

/// The library under the clip root could not be read.
fn unread() -> Input {
    Input::LibraryUnread {
        root: "clips".into(),
    }
}

/// The library as the last service left it: `entries` at the clip root.
fn remembered(entries: &[glint_core::library::Entry]) -> Input {
    let mut index = Index::new("clips");
    index.entries = entries.to_vec();
    index.revision = 41;
    Input::LibraryCached(Box::new(index))
}

/// A service that has just started tells the window nothing until it knows what the
/// last one held, and then that: a window that hears of no clips takes its cards away.
/// It stands until the library is read, whatever a slow or missing drive says.
#[test]
fn the_library_stands_as_it_was_until_it_is_read() {
    let (mut m, _) = Machine::new(Config::default(), env(), T0);
    let fx = m.step(Input::Request(5, Request::Library), facts(true));
    assert!(replies(&fx).is_empty(), "nothing is known yet: {fx:?}");
    let fx = m.step(
        remembered(&[library_entry(B, 2), library_entry(A, 1)]),
        facts(true),
    );
    let Some(Response::Library(index)) = replies(&fx).pop() else {
        panic!("not answered: {fx:?}");
    };
    assert_eq!(index.entries.len(), 2);
    let told = m.status(&status_at(T0)).library_revision;
    assert_eq!(told, index.revision);
    let ends = |fx: &[Effect]| {
        fx.iter().any(|e| {
            matches!(
                e,
                Effect::Schedule {
                    timer: Timer::Clean,
                    ..
                }
            )
        })
    };
    assert!(!ends(&fx), "nothing is cleaned by an old list");
    m.step(unread(), facts(true));
    assert_eq!(library_of(&mut m).entries.len(), 2, "its drive is away");
    // Read again, it was as it is: nothing moves.
    let fx = m.step(
        scanned(&[library_entry(A, 1), library_entry(B, 2)]),
        facts(true),
    );
    assert!(ends(&fx));
    assert_eq!(library_of(&mut m).revision, told);
    // What was read counts, not what is remembered.
    m.step(scanned(&[library_entry(A, 1)]), facts(true));
    m.step(remembered(&[library_entry(B, 2)]), facts(true));
    let index = library_of(&mut m);
    assert!(index.get(A).is_some() && index.get(B).is_none());

    // With nothing remembered the answer is as before, and a drive that is away
    // answers too.
    for news in [remembered(&[]), unread()] {
        let (mut m, _) = Machine::new(Config::default(), env(), T0);
        m.step(Input::Request(5, Request::Library), facts(true));
        let fx = m.step(news, facts(true));
        assert!(matches!(&replies(&fx)[..], [Response::Library(i)] if i.entries.is_empty()));
    }
}

/// The wait before the library is read again, after `fx`, and its timer's news.
fn read_again(fx: &[Effect]) -> Option<(Duration, Input)> {
    fx.iter().find_map(|e| {
        if let Effect::Schedule {
            after,
            timer: Timer::ReadLibrary(generation),
        } = e
        {
            Some((*after, Input::ReadLibrary(*generation)))
        } else {
            None
        }
    })
}

/// A library that could not be read is read again by itself, ever more seldom, down to
/// once a minute, and at once when the window asks for it.
#[test]
fn a_library_that_could_not_be_read_is_read_again() {
    let scans = |fx: &[Effect]| fx.iter().any(|e| matches!(e, Effect::ScanLibrary { .. }));
    let (mut m, _) = Machine::new(Config::default(), env(), T0);
    let mut waits = Vec::new();
    for _ in 0..6 {
        let fx = m.step(unread(), facts(true));
        let (after, due) = read_again(&fx).expect("tried again");
        waits.push(after.as_secs());
        assert!(scans(&m.step(due.clone(), facts(true))));
        assert!(!scans(&m.step(due, facts(true))), "once");
    }
    assert_eq!(waits, [5, 10, 20, 40, 60, 60]);
    // The window asks: now, and the wait that runs is no longer of use.
    let fx = m.step(unread(), facts(true));
    let (_, old) = read_again(&fx).expect("tried again");
    assert!(scans(
        &m.step(Input::Request(5, Request::Library), facts(true))
    ));
    let fx = m.step(unread(), facts(true));
    assert!(!scans(&m.step(old, facts(true))));
    let (_, due) = read_again(&fx).expect("tried again");
    assert!(scans(&m.step(due.clone(), facts(true))));
    // Read: nothing more to wait for, and the next failure begins anew.
    m.step(scanned(&[library_entry(A, 1)]), facts(true));
    assert!(!scans(&m.step(due, facts(true))));
    let fx = m.step(unread(), facts(true));
    assert_eq!(
        read_again(&fx).expect("tried again").0,
        Duration::from_secs(5)
    );
}

/// An edit list sent with numbers no file can hold is saved as one that loads.
#[test]
fn an_edit_list_with_impossible_numbers_saves_a_file_that_loads_again() {
    use glint_core::edits::{CropKey, EditList, Title, TrackEdit};
    use glint_core::schema::{load, to_text};
    let mut m = with_library();
    let edits = EditList {
        tracks: vec![TrackEdit {
            on: true,
            volume: f32::NAN,
        }],
        titles: vec![Title {
            words: "gg".into(),
            to_us: 1_000_000,
            x: f64::INFINITY,
            size: f64::NAN,
            ..Title::default()
        }],
        crop: vec![CropKey {
            x: f64::NAN,
            w: 0.5,
            h: 0.5,
            ..CropKey::default()
        }],
        ..EditList::default()
    };
    let fx = m.step(
        Input::Request(
            7,
            Request::SaveEdits {
                id: A.into(),
                edits: Box::new(edits),
            },
        ),
        facts(true),
    );
    let written = fx
        .iter()
        .find_map(|e| {
            if let Effect::WriteEdits { edits, .. } = e {
                Some(edits.clone())
            } else {
                None
            }
        })
        .expect("the edits are written");
    let text = to_text(&*written).expect("written as text");
    let loaded = load::<EditList>(&text).unwrap_or_else(|e| panic!("{e}\n{text}"));
    assert_eq!(loaded.value.titles[0].words, "gg");
}

#[test]
fn a_delete_waits_out_its_undo_time_and_undo_puts_it_back() {
    let mut m = with_library();
    let fx = m.step(
        Input::Request(7, Request::DeleteClip(A.into())),
        facts(true),
    );
    assert_eq!(replies(&fx), [Response::Done]);
    let undo_over = fx
        .iter()
        .find_map(|e| {
            if let Effect::Schedule {
                after,
                timer: Timer::UndoOver(id),
            } = e
            {
                (id == A).then_some(*after)
            } else {
                None
            }
        })
        .expect("the undo time is kept");
    assert!(undo_over > UNDO, "a little grace past the toast's ring");
    assert!(recycles(&fx).is_empty(), "nothing moves yet");
    assert!(library_of(&mut m).get(A).is_none());
    // A scan meanwhile still finds the file on disk; it stays out.
    m.step(
        scanned(&[library_entry(A, 1), library_entry(B, 2)]),
        facts(true),
    );
    assert!(library_of(&mut m).get(A).is_none());
    let fx = m.step(
        Input::Request(8, Request::UndoDelete(A.into())),
        facts(true),
    );
    assert_eq!(replies(&fx), [Response::Done]);
    assert!(library_of(&mut m).get(A).is_some());
    // Its old timer finds nothing to do.
    assert!(recycles(&m.step(Input::UndoOver(A.into()), facts(true))).is_empty());
}

#[test]
fn a_clip_deleted_again_waits_out_its_own_undo_time() {
    let mut m = with_library();
    m.step(
        Input::Request(7, Request::DeleteClip(A.into())),
        facts(true),
    );
    m.step(
        Input::Request(8, Request::UndoDelete(A.into())),
        facts(true),
    );
    m.step(
        Input::Request(9, Request::DeleteClip(A.into())),
        facts(true),
    );
    // The first delete's time ends while the second's still runs.
    assert!(
        recycles(&m.step(Input::UndoOver(A.into()), facts(true))).is_empty(),
        "the clip waits for the second undo time"
    );
    let fx = m.step(
        Input::Request(10, Request::UndoDelete(A.into())),
        facts(true),
    );
    assert_eq!(replies(&fx), [Response::Done]);
    assert!(library_of(&mut m).get(A).is_some());
    assert!(recycles(&m.step(Input::UndoOver(A.into()), facts(true))).is_empty());
    // Deleted again and left: its last time ends and it goes, once.
    m.step(
        Input::Request(11, Request::DeleteClip(A.into())),
        facts(true),
    );
    let sent = m.step(Input::UndoOver(A.into()), facts(true));
    assert_eq!(recycles(&sent), [vec![A.to_owned()]]);
}

#[test]
fn a_delete_not_taken_back_goes_to_the_recycle_bin_and_a_refusal_keeps_the_clip() {
    let mut m = with_library();
    m.step(
        Input::Request(7, Request::DeleteClip(A.into())),
        facts(true),
    );
    let sent = m.step(Input::UndoOver(A.into()), facts(true));
    assert_eq!(recycles(&sent), [vec![A.to_owned()]]);
    let fx = m.step(
        Input::Request(8, Request::UndoDelete(A.into())),
        facts(true),
    );
    assert!(
        matches!(replies(&fx)[..], [Response::Failed(_)]),
        "too late"
    );
    // The Recycle Bin said no (a drive without one): the clip shows again from disk.
    let refused = Recycled {
        error: Some("no bin".into()),
        video_left: true,
        companions_left: 3,
        ..recycled(A)
    };
    let fx = m.step(answer(&sent, vec![refused]), facts(true));
    assert!(fx.iter().any(|e| matches!(e, Effect::ScanLibrary { .. })));
    assert!(fx.contains(&Effect::Signal(Signal::RecycleFailed("no bin".into()))));
    m.step(
        scanned(&[library_entry(A, 1), library_entry(B, 2)]),
        facts(true),
    );
    assert!(library_of(&mut m).get(A).is_some());
}

/// Clip `id` gone whole from the root `clips`.
fn recycled(id: &str) -> Recycled {
    Recycled {
        root: PathBuf::from("clips"),
        id: id.into(),
        error: None,
        video_left: false,
        companions_left: 0,
    }
}

/// The shell's answer, `clips`, to the trip to the Recycle Bin among `sent`.
fn answer(sent: &[Effect], clips: Vec<Recycled>) -> Input {
    let job = sent
        .iter()
        .find_map(|e| {
            if let Effect::Recycle { job, .. } | Effect::RecycleRest { job, .. } = e {
                Some(*job)
            } else {
                None
            }
        })
        .expect("a trip to the Recycle Bin");
    Input::Recycled { job, clips }
}

/// The clips whose rest the machine sends to the Recycle Bin now, and the waits
/// it schedules before sending a rest again.
fn sent_again(effects: &[Effect]) -> (Vec<String>, Vec<Duration>) {
    let mut rests = Vec::new();
    let mut waits = Vec::new();
    for effect in effects {
        if let Effect::RecycleRest { id, .. } = effect {
            rests.push(id.clone());
        }
        if let Effect::Schedule {
            after,
            timer: Timer::RecycleRest(_),
        } = effect
        {
            waits.push(*after);
        }
    }
    (rests, waits)
}

/// a clip whose video went and some companions did not has the rest
/// sent again after a wait, three times, then a warning; it is never a clip again.
#[test]
fn what_a_recycled_video_leaves_behind_is_sent_again_three_times() {
    let mut m = with_library();
    m.step(
        Input::Request(7, Request::DeleteClip(A.into())),
        facts(true),
    );
    let sent = m.step(Input::UndoOver(A.into()), facts(true));
    let split = || Recycled {
        error: Some("A.peaks is in use".into()),
        companions_left: 2,
        ..recycled(A)
    };
    let mut fx = m.step(answer(&sent, vec![split()]), facts(true));
    for wait in RECYCLE_AGAIN {
        assert_eq!(sent_again(&fx), (vec![], vec![wait]));
        assert!(fx.contains(&Effect::Signal(Signal::FilesLeft {
            id: A.into(),
            left: 2,
            again: true
        })));
        assert!(
            !fx.iter().any(|e| matches!(
                e,
                Effect::ScanLibrary { .. } | Effect::Signal(Signal::RecycleFailed(_))
            )),
            "its video is gone: not a failure, and nothing to show again"
        );
        let due = m.step(Input::RecycleRest(A.into()), facts(true));
        assert_eq!(sent_again(&due), (vec![A.to_owned()], vec![]));
        fx = m.step(answer(&due, vec![split()]), facts(true));
    }
    assert_eq!(sent_again(&fx), (vec![], vec![]), "the tries are over");
    assert!(fx.contains(&Effect::Signal(Signal::FilesLeft {
        id: A.into(),
        left: 2,
        again: false
    })));
    assert!(
        sent_again(&m.step(Input::RecycleRest(A.into()), facts(true)))
            .0
            .is_empty()
    );
}

/// the rest sent again goes, and nothing more happens; a video put back
/// meanwhile is a clip again, not a failure.
#[test]
fn the_rest_goes_or_the_clip_was_put_back() {
    let mut m = with_library();
    let split = |id| Recycled {
        companions_left: 1,
        ..recycled(id)
    };
    for id in [A, B] {
        m.step(
            Input::Request(7, Request::DeleteClip(id.into())),
            facts(true),
        );
        let sent = m.step(Input::UndoOver(id.into()), facts(true));
        m.step(answer(&sent, vec![split(id)]), facts(true));
    }
    let due = m.step(Input::RecycleRest(A.into()), facts(true));
    let fx = m.step(answer(&due, vec![recycled(A)]), facts(true));
    assert!(fx.is_empty(), "{fx:?}");
    let due = m.step(Input::RecycleRest(B.into()), facts(true));
    let restored = Recycled {
        video_left: true,
        ..split(B)
    };
    let fx = m.step(answer(&due, vec![restored]), facts(true));
    assert!(fx.iter().any(|e| matches!(e, Effect::ScanLibrary { .. })));
    assert!(
        !fx.iter()
            .any(|e| matches!(e, Effect::Signal(Signal::RecycleFailed(_)))),
        "put back from the Recycle Bin"
    );
    assert_eq!(sent_again(&fx), (vec![], vec![]));
}

/// What clip `id` left behind when its video went: two of its files.
fn left_behind(id: &str) -> Recycled {
    Recycled {
        error: Some("its peaks are in use".into()),
        companions_left: 2,
        ..recycled(id)
    }
}

/// A's delete left files behind twice (once more when they were sent again), then
/// its video was put back from the Recycle Bin and A was deleted again: the machine
/// and that trip to the Recycle Bin. The 30 s wait the second leftover set still
/// runs.
fn deleted_again_after_two_leftovers() -> (Machine, Vec<Effect>) {
    let mut m = with_library();
    let delete = |m: &mut Machine| {
        m.step(
            Input::Request(7, Request::DeleteClip(A.into())),
            facts(true),
        );
        m.step(Input::UndoOver(A.into()), facts(true))
    };
    let sent = delete(&mut m);
    m.step(answer(&sent, vec![left_behind(A)]), facts(true));
    let due = m.step(Input::RecycleRest(A.into()), facts(true));
    let fx = m.step(answer(&due, vec![left_behind(A)]), facts(true));
    assert_eq!(sent_again(&fx), (vec![], vec![RECYCLE_AGAIN[1]]));
    m.step(
        scanned(&[library_entry(A, 1), library_entry(B, 2)]),
        facts(true),
    );
    assert!(library_of(&mut m).get(A).is_some(), "put back");
    let sent = delete(&mut m);
    assert_eq!(recycles(&sent), [vec![A.to_owned()]]);
    (m, sent)
}

/// A clip deleted again is a new delete. The Recycle Bin
/// refusing it is a failure, and the log says so.
#[test]
fn a_clip_deleted_again_says_when_the_recycle_bin_refuses_it() {
    let (mut m, sent) = deleted_again_after_two_leftovers();
    let refused = Recycled {
        error: Some("no bin".into()),
        video_left: true,
        companions_left: 3,
        ..recycled(A)
    };
    let fx = m.step(answer(&sent, vec![refused]), facts(true));
    assert!(fx.contains(&Effect::Signal(Signal::RecycleFailed("no bin".into()))));
    assert!(fx.iter().any(|e| matches!(e, Effect::ScanLibrary { .. })));
}

/// What a clip deleted again leaves is sent again three times,
/// as for any delete. The first goes when the wait the earlier delete set ends (one
/// wait per clip at a time), so that wait never uses up one of the new tries.
#[test]
fn a_clip_deleted_again_has_all_its_tries() {
    let (mut m, sent) = deleted_again_after_two_leftovers();
    let mut fx = m.step(answer(&sent, vec![left_behind(A)]), facts(true));
    assert_eq!(sent_again(&fx), (vec![], vec![]), "a wait already runs");
    let (mut tries, mut waits) = (0, Vec::new());
    loop {
        let due = m.step(Input::RecycleRest(A.into()), facts(true));
        if sent_again(&due).0.is_empty() {
            break;
        }
        tries += 1;
        fx = m.step(answer(&due, vec![left_behind(A)]), facts(true));
        waits.extend(sent_again(&fx).1);
    }
    assert_eq!((tries, waits.as_slice()), (3, &RECYCLE_AGAIN[1..]));
    assert!(fx.contains(&Effect::Signal(Signal::FilesLeft {
        id: A.into(),
        left: 2,
        again: false
    })));
}

/// the Recycle Bin answers late. A clip on its way stays out of the
/// library, as does one it took while a scan ran, which that scan may have read
/// before it went. A scan after that tells it as it is.
#[test]
fn a_clip_on_its_way_to_the_recycle_bin_stays_out_of_the_library() {
    let mut m = with_library();
    let both = || scanned(&[library_entry(A, 1), library_entry(B, 2)]);
    m.step(
        Input::Request(7, Request::DeleteClip(A.into())),
        facts(true),
    );
    let sent = m.step(Input::UndoOver(A.into()), facts(true));
    m.step(both(), facts(true));
    assert!(library_of(&mut m).get(A).is_none(), "on its way");

    let fx = m.step(Input::Request(8, Request::Library), facts_at(40_000));
    assert!(fx.iter().any(|e| matches!(e, Effect::ScanLibrary { .. })));
    let fx = m.step(answer(&sent, vec![recycled(A)]), facts(true));
    assert!(fx.is_empty(), "{fx:?}");
    m.step(both(), facts(true));
    assert!(library_of(&mut m).get(A).is_none(), "read before it went");

    m.step(both(), facts(true));
    assert!(library_of(&mut m).get(A).is_some(), "put back since");
}

/// an answer counts once, and only for a trip that was asked for.
#[test]
fn an_answer_from_the_recycle_bin_counts_once() {
    let mut m = with_library();
    m.step(
        Input::Request(7, Request::DeleteClip(A.into())),
        facts(true),
    );
    let sent = m.step(Input::UndoOver(A.into()), facts(true));
    let fx = m.step(answer(&sent, vec![left_behind(A)]), facts(true));
    assert_eq!(sent_again(&fx), (vec![], vec![RECYCLE_AGAIN[0]]));
    let fx = m.step(answer(&sent, vec![left_behind(A)]), facts(true));
    assert!(fx.is_empty(), "the same answer again: {fx:?}");
    let refused = Recycled {
        error: Some("no bin".into()),
        video_left: true,
        ..recycled(B)
    };
    let fx = m.step(
        Input::Recycled {
            job: 99,
            clips: vec![refused],
        },
        facts(true),
    );
    assert!(fx.is_empty(), "a trip never asked for: {fx:?}");
}

/// The profiles `fx` writes, if it writes them.
fn profiles_written(fx: &[Effect]) -> Option<glint_core::profiles::Profiles> {
    fx.iter().find_map(|e| {
        if let Effect::WriteProfiles(p) = e {
            Some((**p).clone())
        } else {
            None
        }
    })
}

/// The clock has run on for a while up to `now_unix_ms`, so it is believed.
fn settle(m: &mut Machine, now_unix_ms: i64) {
    let day = 86_400_000;
    for d in (1..=8).rev() {
        let now_unix_ms = now_unix_ms - d * day;
        m.step(Input::Clean { now_unix_ms }, facts(true));
    }
}

/// The hourly tick dates the games seen and lets a game without its own profile
/// go 30 days after its last capture, whatever the clean-up's settings; the game
/// being captured stays. Profiles that could not be read are never written.
#[test]
fn the_hourly_tick_dates_the_games_seen_and_lets_the_old_go() {
    use glint_core::profiles::{Profile, Profiles};
    let day = 86_400_000;
    let now = 1_800_000_000_000;
    let mut m = with_library();
    let mut profiles = Profiles::default();
    profiles.saw("Old.exe", "Old");
    profiles.saw("Laid.exe", "Laid");
    let laid = Profile::for_game("Laid.exe", "Laid", &profiles.default);
    profiles.games.push(laid);
    m.step(Input::Profiles(Ok(Box::new(profiles))), facts(true));
    armed_on(&mut m, "Game.exe", 9);
    let fx = m.step(Input::Clean { now_unix_ms: now }, facts(true));
    let dated = profiles_written(&fx).expect("dated");
    assert!(dated.seen.iter().all(|s| s.last == now), "{:?}", dated.seen);
    assert!(profiles_written(&m.step(Input::Clean { now_unix_ms: now }, facts(true))).is_none());
    let later = now + 31 * day;
    settle(&mut m, later);
    let fx = m.step(Input::Clean { now_unix_ms: later }, facts(true));
    let aged = profiles_written(&fx).expect("aged");
    let left: Vec<&str> = aged.seen.iter().map(|s| s.exe.as_str()).collect();
    assert_eq!(
        left,
        ["Game.exe", "Laid.exe"],
        "the live game redated, the laid out kept"
    );
    assert_eq!(aged.seen[0].last, later);

    // A file that could not be read is left for the user to mend.
    m.step(Input::Profiles(Err("bad".into())), facts(true));
    let fx = m.step(
        Input::Clean {
            now_unix_ms: later + 40 * day,
        },
        facts(true),
    );
    assert!(profiles_written(&fx).is_none());
}

/// The poll reads the service's own writes back too, and one may arrive after a
/// newer edit: the newer edit stands. Once the file has caught up, an older layout
/// in it was put there by hand and counts.
#[test]
fn profiles_read_back_late_never_undo_a_newer_edit() {
    use glint_core::profiles::Profiles;
    use glint_core::schema::{load, to_text};
    let mut m = machine();
    let layout = |fps: u32| {
        let mut profile = Profiles::default().default;
        profile.output.fps = fps;
        // Numbers a dragged source leaves: the file must give them back as they were.
        for source in profile.sources_mut() {
            (source.placement.x, source.placement.y) = (1.0 / 3.0, 0.1 + 0.2);
        }
        profile
    };
    let edit = |m: &mut Machine, fps: u32| {
        let request = Request::SetProfile(Box::new(layout(fps)));
        let fx = m.step(Input::Request(4, request), facts(true));
        profiles_written(&fx).expect("written")
    };
    let first = edit(&mut m, 30);
    let second = edit(&mut m, 60);
    let fps = |m: &Machine| m.active_profile().output.fps;
    let read = |p: &Profiles| {
        let text = to_text(p).expect("text");
        Input::Profiles(Ok(Box::new(load(&text).expect("loads").value)))
    };
    m.step(read(&first), facts(true));
    assert_eq!(fps(&m), 60, "an older write read back late");
    m.step(read(&second), facts(true));
    assert_eq!(fps(&m), 60);
    m.step(read(&first), facts(true));
    assert_eq!(fps(&m), 30, "put back by hand since");
}

/// Forgetting a game takes it off the games seen; one with its own profile is
/// hidden, its profile kept, until it is captured again.
#[test]
fn a_forgotten_game_is_written_off_and_comes_back_when_captured() {
    use glint_core::profiles::{Profile, Profiles};
    let mut m = machine();
    let mut profiles = Profiles::default();
    profiles.saw("Plain.exe", "Plain");
    profiles.saw("Game.exe", "Game");
    let laid = Profile::for_game("Game.exe", "Game", &profiles.default);
    profiles.games.push(laid);
    m.step(Input::Profiles(Ok(Box::new(profiles))), facts(true));
    let fx = m.step(
        Input::Request(4, Request::ForgetGame("plain.exe".into())),
        facts(true),
    );
    let written = profiles_written(&fx).expect("written");
    assert_eq!(written.known().len(), 1);
    let fx = m.step(Input::ProfilesWritten(Ok(())), facts(true));
    assert_eq!(fx, [Effect::Reply(4, Response::Done)]);
    let fx = m.step(
        Input::Request(5, Request::ForgetGame("Game.exe".into())),
        facts(true),
    );
    let written = profiles_written(&fx).expect("written");
    assert!(written.known().is_empty());
    assert!(written.laid_out("Game.exe"), "its profile kept");
    let fx = m.step(
        Input::Request(6, Request::ForgetGame("Game.exe".into())),
        facts(true),
    );
    assert!(profiles_written(&fx).is_none(), "nothing more to write");
    let fx = m.step(Input::Foreground(Some(game("Game.exe", 9))), facts(true));
    let back = profiles_written(&fx).expect("captured again");
    assert_eq!(back.known()[0].exe, "Game.exe");
}

#[test]
fn the_auto_clean_recycles_old_unstarred_clips_only_when_asked_to() {
    let day = 86_400_000;
    let now = 1_800_000_000_000;
    let mut m = with_library();
    m.step(
        scanned(&[
            library_entry(A, now - 40 * day),
            library_entry(B, now - day),
        ]),
        facts(true),
    );
    // Off by default.
    let fx = m.step(Input::Clean { now_unix_ms: now }, facts(true));
    assert!(recycles(&fx).is_empty());
    assert!(fx.iter().any(|e| matches!(
        e,
        Effect::Schedule {
            timer: Timer::Clean,
            ..
        }
    )));
    // Days set but the switch off: still nothing.
    let mut config = Config::default();
    config.storage.clean_after_days = 30;
    m.step(Input::Config(Ok(Box::new(config.clone()))), facts(true));
    let fx = m.step(Input::Clean { now_unix_ms: now }, facts(true));
    assert!(recycles(&fx).is_empty());
    settle(&mut m, now);
    config.storage.clean = true;
    m.step(Input::Config(Ok(Box::new(config))), facts(true));
    let fx = m.step(Input::Clean { now_unix_ms: now }, facts(true));
    assert_eq!(recycles(&fx), [vec![A.to_owned()]]);
    assert!(library_of(&mut m).get(A).is_none());
    assert!(library_of(&mut m).get(B).is_some());
}

/// A clock set years ahead makes every clip look old. Nothing goes while it is
/// wrong, nor when it is put right; clips go by age again once it has run on.
#[test]
fn a_clock_set_far_ahead_cleans_nothing() {
    let day = 86_400_000;
    let hour = day / 24;
    let start = 1_800_000_000_000;
    let mut m = with_library();
    m.step(
        scanned(&[
            library_entry(A, start - 10 * day),
            library_entry(B, start - 2 * day),
        ]),
        facts(true),
    );
    let mut config = Config::default();
    config.storage.clean = true;
    config.storage.clean_after_days = 30;
    m.step(Input::Config(Ok(Box::new(config))), facts(true));
    let mut clean = |now_unix_ms| recycles(&m.step(Input::Clean { now_unix_ms }, facts(true)));
    for d in 0..9 {
        assert!(clean(start + d * day).is_empty(), "day {d}");
    }
    let ahead = start + 4000 * day;
    for h in 0..24 {
        assert!(
            clean(ahead + h * hour).is_empty(),
            "hour {h} of a wrong clock"
        );
    }
    // Put right again, A turns 30 days old on day 20, and goes once the clock has
    // run on for a week.
    let gone: Vec<i64> = (9..25)
        .filter(|d| !clean(start + d * day + hour).is_empty())
        .collect();
    assert_eq!(gone, [20]);
}

/// What the service saw of the clock is kept with the index, so a restart neither
/// forgets that the clock was believed nor believes a wrong one.
#[test]
fn the_clock_as_seen_outlives_a_restart() {
    let day = 86_400_000;
    let start = 1_800_000_000_000;
    let mut m = with_library();
    let mut kept = None;
    for d in 0..9 {
        let now_unix_ms = start + d * day;
        for e in m.step(Input::Clean { now_unix_ms }, facts(true)) {
            if let Effect::WriteIndex(index) = e {
                kept = Some(index);
            }
        }
    }
    let kept = kept.expect("written once a day");
    let again = |now_unix_ms| {
        let mut m = with_library_from(&kept, start);
        recycles(&m.step(Input::Clean { now_unix_ms }, facts(true)))
    };
    assert_eq!(again(start + 9 * day), [vec![A.to_owned()]]);
    assert!(again(start + 4000 * day).is_empty(), "wrong at the start");
}

/// A service that starts on the index `kept`, holding one clip 40 days older than
/// `start` and one a day older, cleaning after 30 days.
fn with_library_from(kept: &Index, start: i64) -> Machine {
    let day = 86_400_000;
    let mut config = Config::default();
    config.storage.clean = true;
    config.storage.clean_after_days = 30;
    let (mut m, _) = Machine::new(config, env(), T0);
    let mut index = kept.clone();
    index.entries = vec![
        library_entry(A, start - 40 * day),
        library_entry(B, start - day),
    ];
    m.step(Input::Library(Box::new(index)), facts(true));
    m
}

/// A machine whose clean-up takes clips over 30 days old, its library holding clip
/// a, just expired, and one from today, and its clock believed.
fn cleaning() -> Machine {
    let mut m = machine_with(|c| {
        c.storage.clean = true;
        c.storage.clean_after_days = 30;
    });
    m.step(scanned(&[expired(A), newest()]), facts(true));
    settle(&mut m, LATER);
    m
}

/// Now, long after every clip of these tests, ms since 1970.
const LATER: i64 = 1_800_000_000_000;

/// Clip `id`, 31 days old by [`LATER`]: a clean-up after 30 takes it then, not while
/// the clock settles.
fn expired(id: &str) -> glint_core::library::Entry {
    library_entry(id, LATER - 31 * 86_400_000 + 1)
}

/// A clip from [`LATER`]: the last day's never go, so the others can.
fn newest() -> glint_core::library::Entry {
    library_entry("Clips/Roblox/newest.mp4", LATER)
}

/// Where the Recycle Bin will not take a clip, the clean-up asks once: the clip
/// comes back and stays, instead of leaving the library every hour.
#[test]
fn a_clip_the_recycle_bin_refuses_is_not_cleaned_again() {
    let mut m = cleaning();
    let clean = Input::Clean { now_unix_ms: LATER };
    let sent = m.step(clean.clone(), facts(true));
    assert_eq!(recycles(&sent), [vec![A.to_owned()]]);
    let fx = m.step(answer(&sent, vec![left_in_place(A)]), facts(true));
    assert!(fx.iter().any(|e| matches!(e, Effect::ScanLibrary { .. })));
    assert!(!fx.contains(&Effect::Cue(cue::FAILED)), "nobody asked");
    m.step(scanned(&[expired(A), newest()]), facts(true));
    let fx = m.step(clean.clone(), facts(true));
    assert!(recycles(&fx).is_empty(), "asked again an hour on");
    assert!(library_of(&mut m).get(A).is_some());
    // Another folder may be on a drive that takes them.
    let mut config = m.config().clone();
    config.clips.folder = "D:\\Clips".into();
    m.step(Input::Config(Ok(Box::new(config))), facts(true));
    let mut index = Index::new("D:\\Clips");
    index.entries = vec![expired(A), newest()];
    m.step(Input::Library(Box::new(index)), facts(true));
    assert_eq!(recycles(&m.step(clean, facts(true))), [vec![A.to_owned()]]);
}

/// Clips a clean-up could not take, a thousand at once maybe, come back together: the
/// library is written once for all of them.
#[test]
fn clips_that_stayed_come_back_together() {
    let mut m = cleaning();
    m.step(scanned(&[expired(A), expired(B), newest()]), facts(true));
    let sent = m.step(Input::Clean { now_unix_ms: LATER }, facts(true));
    let stayed = vec![left_in_place(A), left_in_place(B)];
    let fx = m.step(answer(&sent, stayed), facts(true));
    let writes = fx.iter().filter(|e| matches!(e, Effect::WriteIndex(_)));
    assert_eq!(writes.count(), 1);
    let index = library_of(&mut m);
    assert!(index.get(A).is_some() && index.get(B).is_some());
}

/// A clip the user deleted that the Recycle Bin will not take comes back with the
/// failed cue: seconds after the delete, nothing else would say so.
#[test]
fn a_delete_the_recycle_bin_refuses_is_heard() {
    let mut m = with_library();
    m.step(
        Input::Request(7, Request::DeleteClip(A.into())),
        facts(true),
    );
    let sent = m.step(Input::UndoOver(A.into()), facts(true));
    let fx = m.step(answer(&sent, vec![left_in_place(A)]), facts(true));
    assert!(fx.contains(&Effect::Cue(cue::FAILED)), "{fx:?}");
}

/// A clip that stayed, its drive away say, has its card back at once: the scan that
/// follows cannot read it there, and one that ran meanwhile does not know of it.
#[test]
fn a_clip_that_was_not_deleted_shows_again_at_once() {
    for scanning in [false, true] {
        let mut m = with_library();
        m.step(
            Input::Request(7, Request::DeleteClip(A.into())),
            facts(true),
        );
        let sent = m.step(Input::UndoOver(A.into()), facts(true));
        if scanning {
            let fx = m.step(Input::Request(8, Request::Library), facts_at(40_000));
            assert!(fx.iter().any(|e| matches!(e, Effect::ScanLibrary { .. })));
        }
        m.step(answer(&sent, vec![left_in_place(A)]), facts(true));
        let back = library_of(&mut m).get(A).cloned();
        assert_eq!(back, Some(library_entry(A, 1)), "{scanning}");
        if scanning {
            let fx = m.step(scanned(&[library_entry(B, 2)]), facts(true));
            let asks = |e: &Effect| matches!(e, Effect::ScanLibrary { previous, .. } if previous.get(A).is_some());
            assert!(fx.iter().any(asks), "the next scan knows of it");
        }
        m.step(unread(), facts(true));
        assert!(library_of(&mut m).get(A).is_some(), "{scanning}");
    }
}

/// A delete taken back while a scan runs that does not know of the clip, its folder
/// not answering, is taken back all the same.
#[test]
fn a_delete_taken_back_outlives_the_scan_that_ran() {
    let mut m = with_library();
    m.step(
        Input::Request(7, Request::DeleteClip(A.into())),
        facts(true),
    );
    let fx = m.step(Input::Request(8, Request::Library), facts_at(40_000));
    assert!(fx.iter().any(|e| matches!(e, Effect::ScanLibrary { .. })));
    m.step(
        Input::Request(9, Request::UndoDelete(A.into())),
        facts(true),
    );
    m.step(scanned(&[library_entry(B, 2)]), facts(true));
    assert!(library_of(&mut m).get(A).is_some());
    // The scan after it knew of the clip: what that says counts.
    m.step(scanned(&[library_entry(B, 2)]), facts(true));
    assert!(library_of(&mut m).get(A).is_none());
}

/// Clip `id` as the Recycle Bin leaves it where there is none: all of it in place.
fn left_in_place(id: &str) -> Recycled {
    Recycled {
        error: Some("no bin".into()),
        video_left: true,
        companions_left: 3,
        ..recycled(id)
    }
}

#[test]
fn a_stale_library_is_read_again_one_scan_at_a_time_and_a_new_root_starts_over() {
    let mut m = with_library();
    let late = |ms| Facts {
        now: at(ms),
        target_alive: true,
    };
    // Fresh: answered as it stands. Older than RESCAN_AFTER: read again too.
    let fx = m.step(Input::Request(8, Request::Library), late(10_000));
    assert!(!fx.iter().any(|e| matches!(e, Effect::ScanLibrary { .. })));
    let fx = m.step(Input::Request(9, Request::Library), late(31_000));
    assert!(fx.iter().any(|e| matches!(e, Effect::ScanLibrary { .. })));
    // A scan already running: the next one waits for it.
    let fx = m.step(Input::Request(10, Request::Library), late(70_000));
    assert!(!fx.iter().any(|e| matches!(e, Effect::ScanLibrary { .. })));
    let fx = m.step(scanned(&[library_entry(A, 1)]), facts(true));
    assert!(
        fx.iter().any(|e| matches!(e, Effect::ScanLibrary { .. })),
        "the waiting scan runs"
    );
    let mut config = Config::default();
    config.clips.folder = "D:\\Clips".into();
    let fx = m.step(Input::Config(Ok(Box::new(config))), facts(true));
    let root = fx
        .iter()
        .find_map(|e| {
            if let Effect::ScanLibrary { root, previous, .. } = e {
                assert!(previous.entries.is_empty());
                Some(root.clone())
            } else {
                None
            }
        })
        .expect("a scan of the new root");
    assert_eq!(root, PathBuf::from("D:\\Clips"));
    // A late answer about the old root is dropped.
    m.step(scanned(&[library_entry(B, 2)]), facts(true));
    assert!(library_of(&mut m).entries.is_empty());
}

#[test]
fn the_processor_share_is_of_every_processor_and_a_track_costs_its_busy_time() {
    use glint_service::service::cpu_permille;
    // Half a second of processor time over a second on four processors: 12.5%.
    assert_eq!(
        cpu_permille(Duration::from_millis(500), Duration::from_secs(1), 4),
        125
    );
    assert_eq!(cpu_permille(Duration::from_secs(1), Duration::ZERO, 4), 0);
    assert_eq!(
        cpu_permille(Duration::from_secs(9), Duration::from_secs(1), 2),
        1000,
        "held to all of them"
    );
}

#[test]
fn quitting_from_the_tray_closes_the_app_and_only_then() {
    let mut m = machine();
    armed_on(&mut m, "Game.exe", 2);
    let fx = m.step(Input::Tray(TrayCommand::Quit), facts(true));
    let close = fx.iter().position(|e| *e == Effect::CloseApp);
    let shut = fx.iter().position(|e| *e == Effect::Shutdown);
    assert!(close.is_some() && close < shut, "{fx:?}");

    // Windows ending the session, or the setup's close, leave the app to itself.
    let mut m = machine();
    armed_on(&mut m, "Game.exe", 2);
    let fx = m.step(Input::Quit, facts(true));
    assert!(!fx.contains(&Effect::CloseApp), "{fx:?}");
    assert!(fx.contains(&Effect::Shutdown));
}

#[test]
fn the_tray_opens_glint_where_asked_and_its_menu_sounds_as_it_opens() {
    // a click on the icon or Open shows Glint as it was; Clips in Glint
    // shows it on Clips; Clips in File Explorer opens the folder; opening the
    // menu, or its flyout at a press, is the select cue. None of it touches capture.
    let mut m = machine();
    armed_on(&mut m, "Game.exe", 2);
    for show in [Show::AsItWas, Show::Clips] {
        let fx = m.step(Input::Tray(TrayCommand::Show(show)), facts(true));
        assert_eq!(fx, vec![Effect::OpenApp(show)]);
    }
    let fx = m.step(Input::Tray(TrayCommand::OpenClips), facts(true));
    assert!(matches!(fx.as_slice(), [Effect::OpenFolder(_)]), "{fx:?}");
    let fx = m.step(Input::Tray(TrayCommand::Opened), facts(true));
    assert_eq!(fx, vec![Effect::Cue(cue::SELECT)]);
    assert_eq!(m.mode(), State::Armed);
}

#[test]
fn each_game_captured_is_remembered_for_studio_once() {
    // with no game running, Studio edits the game it last saw.
    let seen = |fx: &[Effect]| {
        fx.iter().find_map(|e| {
            if let Effect::WriteProfiles(p) = e {
                Some(p.seen.iter().map(|s| s.exe.clone()).collect::<Vec<_>>())
            } else {
                None
            }
        })
    };
    let mut m = machine();
    let fx = m.step(Input::Foreground(Some(game("Aniimo.exe", 7))), facts(true));
    assert_eq!(seen(&fx), Some(vec!["Aniimo.exe".to_owned()]));
    // Another game, then the first again: each moves to the front once.
    m.step(
        Input::Pipeline(1, PipelineEvent::Stopped(Err(PipelineError::TargetClosed))),
        facts(true),
    );
    let fx = m.step(Input::Foreground(Some(game("Two.exe", 8))), facts(true));
    assert_eq!(
        seen(&fx),
        Some(vec!["Two.exe".to_owned(), "Aniimo.exe".to_owned()])
    );
    let (id, _) = started_ids(&fx)[0];
    m.step(
        Input::Pipeline(id, PipelineEvent::Stopped(Err(PipelineError::TargetClosed))),
        facts(true),
    );
    let fx = m.step(Input::Foreground(Some(game("Two.exe", 9))), facts(true));
    assert!(!started_ids(&fx).is_empty(), "{fx:?}");
    assert_eq!(seen(&fx), None, "already first: nothing is written");

    // A file that did not parse is never overwritten by remembering a game.
    let mut m = machine();
    m.step(Input::Profiles(Err("bad".into())), facts(false));
    let fx = m.step(Input::Foreground(Some(game("Aniimo.exe", 7))), facts(true));
    assert_eq!(seen(&fx), None);
}

fn started_configs(effects: &[Effect]) -> Vec<Config> {
    effects
        .iter()
        .filter_map(|e| {
            if let Effect::StartPipeline { config, .. } = e {
                Some((**config).clone())
            } else {
                None
            }
        })
        .collect()
}

fn started_targets(effects: &[Effect]) -> Vec<Window> {
    effects
        .iter()
        .filter_map(|e| {
            if let Effect::StartPipeline { target, .. } = e {
                Some((**target).clone())
            } else {
                None
            }
        })
        .collect()
}

#[test]
fn without_desktop_capture_nothing_is_captured_without_a_game() {
    let mut m = machine();
    let fx = m.step(Input::Foreground(None), facts(false));
    assert!(started_ids(&fx).is_empty());
    assert_eq!(m.mode(), State::Idle);
}

/// A reported case: a clipping tool's overlay, filling the screen over the
/// desktop, was captured as a game, and then held capture while the real game ran.
/// Only the game takes over.
#[test]
fn a_clipping_tools_overlay_never_takes_capture_but_the_game_does() {
    let mut m = machine_with(|c| c.capture.desktop = true);
    m.step(Input::Foreground(None), facts(false));
    m.step(Input::Pipeline(1, started()), facts(false));
    for (exe, path) in [
        (
            "NVIDIA Overlay.exe",
            r"C:\Program Files\NVIDIA Corporation\NVIDIA App\CEF\NVIDIA Overlay.exe",
        ),
        (
            "Medal.exe",
            r"C:\Users\u\AppData\Local\Medal\app-4\Medal.exe",
        ),
        (
            "GameBar.exe",
            r"C:\Program Files\WindowsApps\Microsoft.XboxGamingOverlay_7_x64__8wekyb3d8bbwe\GameBar.exe",
        ),
        (
            "obs64.exe",
            r"C:\Program Files\obs-studio\bin\64bit\obs64.exe",
        ),
        ("Tool.exe", r"C:\Program Files\Vendor\Tool.exe"),
    ] {
        let mut tool = game(exe, 20);
        tool.facts.path = path.into();
        let fx = m.step(Input::Foreground(Some(tool)), facts(true));
        assert!(started_ids(&fx).is_empty(), "{exe}: {fx:?}");
        assert!(overlay(&fx).is_empty(), "{exe}: {fx:?}");
    }
    let fx = m.step(Input::Foreground(Some(game("Game.exe", 9))), facts(true));
    assert_eq!(started_ids(&fx), [(2, 9)]);
    let armed = fx.iter().find_map(|e| {
        if let Effect::Signal(Signal::Armed { why, .. }) = e {
            Some(*why)
        } else {
            None
        }
    });
    assert_eq!(armed, Some(Some(Reason::Library)));
}

/// A game that replaces its window (a display mode change, or its launcher handing
/// over within the same process) is followed at once and quietly: it never left.
#[test]
fn a_game_whose_window_is_replaced_is_followed_without_a_second_announcement() {
    let mut m = machine();
    armed_on(&mut m, "Game.exe", 9);
    let mut replaced = game("Game.exe", 9);
    replaced.handle = 99;
    let fx = m.step(Input::Foreground(Some(replaced)), facts(false));
    assert!(fx.contains(&Effect::Signal(Signal::TargetGone {
        game: "Game".into(),
        pid: 9
    })));
    assert_eq!(started_ids(&fx), [(2, 9)]);
    let fx = m.step(Input::Pipeline(2, started()), facts(true));
    assert!(overlay(&fx).is_empty(), "{fx:?}");
    assert!(!cues(&fx).contains(&cue::ARMED));
    // Another game after it is announced as usual.
    let fx = m.step(
        Input::Pipeline(2, PipelineEvent::Stopped(Err(PipelineError::TargetClosed))),
        facts(false),
    );
    assert!(started_ids(&fx).is_empty());
    let fx = m.step(Input::Foreground(Some(game("Other.exe", 10))), facts(true));
    assert_eq!(started_ids(&fx), [(3, 10)]);
    let fx = m.step(Input::Pipeline(3, started()), facts(true));
    assert_eq!(
        overlay(&fx),
        [OverlayEvent::Armed {
            game: "Other".into()
        }]
    );
}

/// With desktop capture on, a game's window that vanishes is not followed by the
/// desktop in the same tick: its new window, a moment later, takes over directly
/// and quietly. Only when nothing comes does the desktop return.
#[test]
fn a_vanished_window_does_not_flick_capture_to_the_desktop_and_back() {
    let mut m = machine_with(|c| c.capture.desktop = true);
    armed_on(&mut m, "Game.exe", 9);
    // The window is gone while nothing that is a game is in front.
    let fx = m.step(Input::Foreground(None), facts(false));
    assert!(fx.contains(&Effect::StopPipeline(1)));
    assert!(started_targets(&fx).is_empty(), "{fx:?}");
    // The game's new window, a tick later.
    let mut replaced = game("Game.exe", 9);
    replaced.handle = 99;
    let fx = m.step(Input::Foreground(Some(replaced)), facts(true));
    assert_eq!(started_ids(&fx), [(2, 9)]);
    let fx = m.step(Input::Pipeline(2, started()), facts(true));
    assert!(overlay(&fx).is_empty(), "{fx:?}");
    // It closes for good: the desktop returns on the next tick with nothing.
    let fx = m.step(Input::Foreground(None), facts(false));
    assert!(started_targets(&fx).is_empty());
    let fx = m.step(Input::Foreground(None), facts(false));
    let targets = started_targets(&fx);
    assert!(targets.len() == 1 && targets[0].is_desktop(), "{targets:?}");
}

/// A window that closes ends its capture at once, mostly before a look could find it
/// gone. A game that opens another one is the same game going on all the same: no
/// desktop between, no second announcement. Another game in front is taken at once.
#[test]
fn a_game_that_closes_a_window_and_opens_another_goes_on() {
    let closed = || PipelineEvent::Stopped(Err(PipelineError::TargetClosed));
    let window = |handle| Window {
        handle,
        ..game("Game.exe", 9)
    };
    let mut m = machine_with(|c| c.capture.desktop = true);
    armed_on(&mut m, "Game.exe", 9);
    // Its next window at the first look after that, then at the second.
    for (id, looks) in [(1, 0), (2, 1)] {
        let mut fx = m.step(Input::Pipeline(id, closed()), facts(false));
        for _ in 0..looks {
            fx.extend(m.step(Input::Foreground(None), facts(true)));
        }
        assert!(started_ids(&fx).is_empty(), "{:?}", started_targets(&fx));
        let next = window(90 + id as isize);
        let fx = m.step(Input::Foreground(Some(next)), facts(true));
        assert_eq!(started_ids(&fx), [(id + 1, 9)]);
        let fx = m.step(Input::Pipeline(id + 1, started()), facts(true));
        assert!(overlay(&fx).is_empty() && cues(&fx).is_empty(), "{fx:?}");
    }
    // Closed for good: the desktop, as after a look that finds the window gone.
    let mut fx = m.step(Input::Pipeline(3, closed()), facts(false));
    fx.extend(m.step(Input::Foreground(None), facts(true)));
    assert!(started_ids(&fx).is_empty());
    let fx = m.step(Input::Foreground(None), facts(true));
    assert!(started_targets(&fx)[0].is_desktop(), "{fx:?}");

    // Another game was in front as it closed.
    let mut m = machine_with(|c| c.capture.desktop = true);
    armed_on(&mut m, "Game.exe", 9);
    m.step(Input::Foreground(Some(game("Other.exe", 10))), facts(true));
    let fx = m.step(Input::Pipeline(1, closed()), facts(false));
    assert_eq!(started_ids(&fx), [(2, 10)]);
    // The desktop's own display went: the next look knows what the main one is.
    let mut m = machine_with(|c| c.capture.desktop = true);
    m.step(Input::Foreground(None), facts(true));
    m.step(Input::Pipeline(1, started()), facts(true));
    let fx = m.step(Input::Pipeline(1, closed()), facts(true));
    assert!(started_ids(&fx).is_empty());
    let fx = m.step(Input::Foreground(None), facts(true));
    assert!(started_targets(&fx)[0].is_desktop(), "{fx:?}");
}

/// The desktop has no process to hear: no game track is asked of process 0, which
/// could only fail and retry every few seconds with the HUD showing trouble. The
/// mic still records; a game that comes gets its own.
#[test]
fn the_desktop_asks_no_process_for_its_sound() {
    let mut m = machine_with_audio(|c| c.capture.desktop = true);
    let mut fx = m.step(Input::Foreground(None), facts(false));
    fx.extend(m.step(Input::Pipeline(1, started()), facts(false)));
    let starts = audio_starts(&fx);
    assert!(
        !starts
            .iter()
            .any(|(_, _, t)| *t == AudioTarget::ProcessTree(0)),
        "{starts:?}"
    );
    assert!(
        starts.iter().any(|(_, k, _)| *k == TrackKey::Mic),
        "{starts:?}"
    );
    let fx = m.step(Input::Foreground(Some(game("Game.exe", 9))), facts(true));
    let starts = audio_starts(&fx);
    assert!(
        starts
            .iter()
            .any(|(_, k, t)| *k == TrackKey::Game && *t == AudioTarget::ProcessTree(9)),
        "{starts:?}"
    );
}

/// With the PC's sound wanted, the desktop records everything it plays in the
/// game's place. An app with a track of its own is in that already: it keeps its
/// own track and is not mixed in twice. Quiet is no trouble. A game that comes is
/// recorded alone, as ever.
#[test]
fn the_desktop_records_what_the_pc_plays_where_that_is_wanted() {
    let mut m = machine_with_audio(|c| {
        c.capture.desktop = true;
        c.audio.desktop = true;
        c.audio.apps.push(glint_core::config::AppTrack {
            exe: "Discord.exe".into(),
            tracks: vec![1, 4],
            ..glint_core::config::AppTrack::default()
        });
    });
    let mut fx = m.step(Input::Foreground(None), facts(false));
    fx.extend(m.step(Input::Pipeline(1, started()), facts(false)));
    let discord = RunningApp {
        exe: "discord.exe".into(),
        pid: 50,
        name: "Discord".into(),
    };
    fx.extend(m.step(Input::Apps(vec![discord]), facts(false)));
    let starts = audio_starts(&fx);
    let target = |key: &TrackKey| {
        let found = starts.iter().find(|(_, k, _)| k == key);
        found.map(|(_, _, t)| t.clone()).expect("runs")
    };
    assert_eq!(target(&TrackKey::Game), AudioTarget::Everything);
    let app = TrackKey::App("discord.exe".into());
    assert_eq!(target(&app), AudioTarget::ProcessTree(50));
    assert_eq!(
        target(&TrackKey::Mix(1)),
        AudioTarget::Mix(vec![TrackKey::Game, TrackKey::Mic])
    );
    let id = starts.iter().find(|(_, k, _)| *k == TrackKey::Game);
    let id = id.expect("runs").0;
    let fx = m.step(Input::Audio(id, AudioNews::Silent(true)), facts(false));
    assert!(overlay(&fx).is_empty() && cues(&fx).is_empty(), "{fx:?}");
    assert!(m.status(&status_at(T0)).problems.is_empty());
    let fx = m.step(Input::Foreground(Some(game("Game.exe", 9))), facts(true));
    let starts = audio_starts(&fx);
    assert!(
        starts
            .iter()
            .any(|(_, k, t)| *k == TrackKey::Game && *t == AudioTarget::ProcessTree(9)),
        "{starts:?}"
    );
    let mixed = fx.iter().any(|e| {
        matches!(e, Effect::MixSources { sources, .. }
            if *sources == [TrackKey::Game, TrackKey::Mic, app.clone()])
    });
    assert!(mixed, "{fx:?}");
}

/// What is heard in each phase of capture, by the track that recorded it.
type Heard = Vec<(TrackKey, Vec<TrackKey>)>;

/// The tracks running after `fx`, each with what it holds: itself, or what it mixes.
fn follow_tracks(running: &mut Vec<(u64, TrackKey, Vec<TrackKey>)>, fx: &[Effect]) {
    for e in fx {
        if let Effect::StopAudio(id) = e {
            running.retain(|(of, _, _)| of != id);
        } else if let Effect::StartAudio { id, spec } = e {
            let holds = if let AudioTarget::Mix(of) = &spec.target {
                of.clone()
            } else {
                vec![spec.key.clone()]
            };
            running.push((*id, spec.key.clone(), holds));
        } else if let Effect::MixSources { id, sources } = e {
            for (_, _, holds) in running.iter_mut().filter(|(of, _, _)| of == id) {
                holds.clone_from(sources);
            }
        }
    }
}

/// A clip of the desktop and one of a game, saved together over the join either way
/// round: the track each plays was running then, and holds all it should. That is the
/// desktop's sound, or the game's and the app's, and the mic's where it is routed there.
#[test]
fn each_clip_over_a_join_plays_a_track_that_was_recorded_then() {
    let discord = TrackKey::App("discord.exe".into());
    for case in 0..12 {
        let desktop_first = case % 2 == 0;
        let with_app = case % 4 < 2;
        // On, off, or on a track of its own only.
        let mic = [Some(vec![1, 3]), None, Some(vec![3])][case / 4].clone();
        let what = format!("desktop first {desktop_first}, app {with_app}, mic {mic:?}");
        let mic_plays = mic.as_ref().is_some_and(|t| t.contains(&1));
        let mut m = machine_with_audio(|c| {
            c.capture.desktop = true;
            c.audio.desktop = true;
            c.audio.mic.enabled = mic.is_some();
            c.audio.mic.tracks = mic.unwrap_or_default();
            if with_app {
                c.audio.apps.push(glint_core::config::AppTrack {
                    exe: "Discord.exe".into(),
                    tracks: vec![1, 4],
                    ..glint_core::config::AppTrack::default()
                });
            }
        });
        let app = RunningApp {
            exe: "discord.exe".into(),
            pid: 50,
            name: "Discord".into(),
        };
        let mut running = Vec::new();
        // What ran, and what it held, while the desktop was captured and the game was.
        let mut heard: [Heard; 2] = [Vec::new(), Vec::new()];
        for desktop in [desktop_first, !desktop_first] {
            let window = (!desktop).then(|| game("Game.exe", 9));
            // A game gone from the front is dropped first, the desktop taken next.
            for _ in 0..2 {
                let mut fx = m.step(Input::Foreground(window.clone()), facts(!desktop));
                fx.extend(m.step(Input::Apps(vec![app.clone()]), facts(!desktop)));
                for (id, _, _) in audio_starts(&fx) {
                    m.step(Input::Audio(id, audio_started("on")), facts(!desktop));
                }
                follow_tracks(&mut running, &fx);
                for (pipeline, _) in started_ids(&fx) {
                    m.step(Input::Pipeline(pipeline, started()), facts(!desktop));
                }
            }
            heard[usize::from(!desktop)] = running
                .iter()
                .map(|(_, key, holds)| (key.clone(), holds.clone()))
                .collect();
        }
        let fx = m.step(
            Input::Hotkey {
                action: HotkeyAction::Save,
                at: at(900),
                focused: None,
            },
            facts(!desktop_first),
        );
        let order = fx.iter().find(|e| matches!(e, Effect::Save(_)));
        let Some(Effect::Save(order)) = order else {
            panic!("{what}: {fx:?}");
        };
        for (of, heard) in [Window::desktop(), game("Game.exe", 9)].iter().zip(&heard) {
            let played = order.tracks_of(&of.game()).iter().find(|t| t.default);
            let played = played.unwrap_or_else(|| panic!("{what}: nothing plays"));
            let (_, holds) = heard
                .iter()
                .find(|(key, _)| *key == played.key)
                .unwrap_or_else(|| panic!("{what}: {:?} was not recorded", played.key));
            let mut wanted = vec![TrackKey::Game];
            wanted.extend(mic_plays.then_some(TrackKey::Mic));
            wanted.extend((with_app && !of.is_desktop()).then(|| discord.clone()));
            assert_eq!(*holds, wanted, "{what}: {}", of.name);
            assert!(played.name.starts_with(&of.name), "{what}: {}", played.name);
            let sources: Vec<TrackKey> = played
                .sources
                .iter()
                .map(|s| TrackKey::of(&glint_core::mixer::Source::parse(s)))
                .collect();
            assert_eq!(sources, wanted, "{what}: {}", of.name);
        }
    }
}

#[test]
fn with_desktop_capture_the_desktop_is_captured_quietly_until_a_game_comes() {
    let mut m = machine_with(|c| c.capture.desktop = true);
    let fx = m.step(Input::Foreground(None), facts(false));
    let targets = started_targets(&fx);
    assert_eq!(targets.len(), 1);
    assert!(targets[0].is_desktop());
    // No cue, no chip: the desktop is not a game arriving.
    let fx = m.step(Input::Pipeline(1, started()), facts(false));
    assert!(!cues(&fx).contains(&cue::ARMED));
    assert!(overlay(&fx).is_empty());
    assert_eq!(m.mode(), State::Armed);
    let status = m.status(&status_at(T0));
    assert_eq!(status.target.expect("a target").name, "Desktop");
    // It has no process: platform code cannot see it alive, and it stays.
    let fx = m.step(Input::Foreground(None), facts(false));
    assert!(!fx.contains(&Effect::StopPipeline(1)));
    // A still desktop sends no frames: that is not a stall worth a word.
    let fx = m.step(
        Input::Pipeline(1, PipelineEvent::Stalled(true)),
        facts(false),
    );
    assert!(
        !fx.iter()
            .any(|e| matches!(e, Effect::Signal(Signal::Stalled(_))))
    );
    assert!(overlay(&fx).is_empty());
    assert!(m.status(&status_at(T0)).problems.is_empty());

    // A game takes over, and is announced.
    let fx = m.step(Input::Foreground(Some(game("Game.exe", 9))), facts(true));
    assert!(fx.contains(&Effect::StopPipeline(1)));
    assert_eq!(started_ids(&fx), [(2, 9)]);
    let fx = m.step(Input::Pipeline(2, started()), facts(true));
    assert!(cues(&fx).contains(&cue::ARMED));
    // The game closes: back to the desktop, once no window of it came.
    m.step(
        Input::Pipeline(2, PipelineEvent::Stopped(Err(PipelineError::TargetClosed))),
        facts(false),
    );
    m.step(Input::Foreground(None), facts(false));
    let fx = m.step(Input::Foreground(None), facts(false));
    let targets = started_targets(&fx);
    assert!(targets.len() == 1 && targets[0].is_desktop(), "{targets:?}");

    // Switched off, the desktop's capture stops.
    let mut config = m.config().clone();
    config.capture.desktop = false;
    let fx = m.step(Input::Config(Ok(Box::new(config))), facts(false));
    assert!(fx.contains(&Effect::StopPipeline(3)));
    assert_eq!(m.mode(), State::Idle);
}

/// The main display's size and rate, as the shell tells them before each look.
fn shows(size: (u32, u32), hz: u32) -> Input {
    main_is(1, size, hz)
}

/// The same of the display `monitor`, which is the main one now.
fn main_is(monitor: isize, size: (u32, u32), hz: u32) -> Input {
    Input::MainDisplay(Some(MainDisplay {
        monitor,
        size,
        refresh: Some(hz),
    }))
}

const QHD: (u32, u32) = (2560, 1440);

/// The desktop captured between games never empties the buffer of the game that just
/// closed: where its stream is another (a faster display, another size), it waits for
/// as long as the buffer is kept. Alike, it is captured at once, and a game that comes
/// meanwhile is.
#[test]
fn the_desktop_waits_for_what_was_just_played() {
    // (what the desktop shows as the game closes, whether its stream is the game's)
    let cases = [
        (shows(QHD, 60), true),
        (shows(QHD, 59), true),
        (Input::MainDisplay(None), true),
        (shows(QHD, 50), false),
        (shows((1920, 1200), 60), false),
    ];
    for (then, alike) in cases {
        let mut m = machine_with(|c| c.capture.desktop = true);
        m.step(shows(QHD, 60), facts(false));
        armed_on(&mut m, "Game.exe", 9);
        let closed = PipelineEvent::Stopped(Err(PipelineError::TargetClosed));
        m.step(then.clone(), facts(true));
        let mut fx = m.step(Input::Pipeline(1, closed), facts(false));
        for _ in 0..5 {
            fx.extend(m.step(then.clone(), facts(false)));
            fx.extend(m.step(Input::Foreground(None), facts(false)));
        }
        let targets = started_targets(&fx);
        assert_eq!(!targets.is_empty(), alike, "{then:?}: {targets:?}");
        if alike {
            continue;
        }
        assert_eq!(m.mode(), State::Idle);
        // Another game takes over as ever, and what it leaves is kept as well.
        m.step(shows(QHD, 60), facts(false));
        armed_on(&mut m, "Other.exe", 10);
        let closed = PipelineEvent::Stopped(Err(PipelineError::TargetClosed));
        m.step(then.clone(), facts(true));
        let mut fx = m.step(Input::Pipeline(2, closed), facts(false));
        for _ in 0..5 {
            fx.extend(m.step(Input::Foreground(None), facts(false)));
        }
        assert!(started_targets(&fx).is_empty(), "{then:?}: {fx:?}");
        // Once its time is over the desktop has the buffer.
        let (_, generation) = release_of(&fx).expect("a release scheduled");
        m.step(Input::Release(generation), facts(false));
        let fx = m.step(Input::Foreground(None), facts(false));
        assert!(started_targets(&fx)[0].is_desktop(), "{fx:?}");
    }
}

/// A laptop is docked, and the monitor is the main display from then on: the desktop is
/// captured from there once it has stayed so, by what that display is.
#[test]
fn the_desktop_is_captured_from_the_main_display_as_it_is_now() {
    const UHD: (u32, u32) = (3840, 2160);
    let mut m = machine_with(|c| {
        c.capture.desktop = true;
        c.encode.fps = 120;
    });
    let looks = |m: &mut Machine, ms: u64, main: &[isize]| {
        let mut fx = Vec::new();
        for (n, &monitor) in main.iter().enumerate() {
            let size = if monitor == 1 { QHD } else { UHD };
            let facts = facts_at(ms + 1000 * n as u64);
            m.step(main_is(monitor, size, 60 * monitor as u32), facts);
            fx.extend(m.step(Input::Foreground(None), facts));
        }
        fx
    };
    let fx = looks(&mut m, 0, &[1, 1]);
    assert_eq!(monitors(&fx), [1]);
    m.step(Input::Pipeline(1, started()), facts_at(1500));
    // For a moment only, as Windows sorts its displays out: nothing.
    let fx = looks(&mut m, 2000, &[2, 1, 2]);
    assert!(fx.is_empty(), "{fx:?}");
    let fx = looks(&mut m, 5000, &[2, 2]);
    assert!(fx.contains(&Effect::StopPipeline(1)), "{fx:?}");
    assert_eq!(monitors(&fx), [2]);
    assert!(started_targets(&fx)[0].is_desktop());
    assert_eq!(held_rates(&fx), [None], "of another size: as fast as asked");
    assert!(cues(&fx).is_empty() && overlay(&fx).is_empty(), "{fx:?}");
    m.step(Input::Pipeline(2, started()), facts_at(7000));
    assert!(looks(&mut m, 8000, &[2, 2, 2]).is_empty());
    // No display for a moment is not another one.
    let none = Input::MainDisplay(None);
    m.step(none, facts_at(11_000));
    assert!(m.step(Input::Foreground(None), facts_at(11_000)).is_empty());
    // A game stays where its window is.
    let mut m = machine_with(|c| c.capture.desktop = true);
    m.step(main_is(1, QHD, 60), facts(true));
    armed_on(&mut m, "Game.exe", 9);
    for ms in [2000, 3000, 4000] {
        m.step(main_is(2, UHD, 120), facts_at(ms));
        let fx = m.step(Input::Foreground(Some(game("Game.exe", 9))), facts_at(ms));
        assert!(started_ids(&fx).is_empty(), "{fx:?}");
    }
}

/// A game with a size, a rate or a codec of its own: the desktop's stream is another
/// though both show on one display.
#[test]
fn the_desktop_waits_for_a_game_recorded_its_own_way() {
    use glint_core::profiles::{Output, Profile, Profiles};
    let output = |width, height, fps| Output { width, height, fps };
    for (own, alike) in [
        (output(0, 0, 0), true),
        (output(0, 1440, 60), true),
        (output(0, 1080, 0), false),
        (output(0, 0, 60), true),
    ] {
        let mut m = machine_with(|c| c.capture.desktop = true);
        let mut profiles = Profiles::default();
        profiles.set(Profile {
            exe: "Game.exe".into(),
            output: own,
            ..Profile::default()
        });
        m.step(Input::Profiles(Ok(Box::new(profiles))), facts(false));
        m.step(shows(QHD, 144), facts(false));
        armed_on(&mut m, "Game.exe", 9);
        let closed = PipelineEvent::Stopped(Err(PipelineError::TargetClosed));
        let mut fx = m.step(Input::Pipeline(1, closed), facts(false));
        for _ in 0..3 {
            fx.extend(m.step(Input::Foreground(None), facts(false)));
        }
        assert_eq!(!started_targets(&fx).is_empty(), alike, "{own:?}");
        if alike {
            continue;
        }
        // The desktop asked for as the game was: it may begin.
        let mut config = m.config().clone();
        config.encode.height = 1080;
        m.step(Input::Config(Ok(Box::new(config))), facts(false));
        let fx = m.step(Input::Foreground(None), facts(false));
        assert_eq!(started_targets(&fx).len(), 1);
    }
}

/// The encoder fails for the last time as the game goes: the software one, next, would
/// empty the buffer. The desktop waits, and asks the hardware again after that.
#[test]
fn the_desktop_waits_where_another_encoder_would_record_it() {
    use glint_core::config::EncoderChoice;
    let mut m = machine_with(|c| c.capture.desktop = true);
    m.step(shows(QHD, 60), facts(false));
    let fx = m.step(Input::Foreground(Some(game("Game.exe", 9))), facts_at(0));
    let (fx, now) = failing(&mut m, fx, 0, 2000, 2);
    let id = started_ids(&fx)[0].0;
    m.step(Input::Pipeline(id, started()), facts_at(now));
    let failed = PipelineEvent::Stopped(Err(PipelineError::Encode("no room".into())));
    m.step(Input::Pipeline(id, failed), facts_at(now + 2000));
    let gone = facts(false);
    let mut fx = Vec::new();
    for _ in 0..4 {
        fx.extend(m.step(Input::Foreground(None), gone));
    }
    assert!(started_targets(&fx).is_empty(), "{fx:?}");
    assert!(!fx.contains(&Effect::ClearBuffer));
    let (_, generation) = release_of(&fx).expect("a release scheduled");
    m.step(Input::Release(generation), gone);
    let fx = m.step(Input::Foreground(None), gone);
    assert!(started_targets(&fx)[0].is_desktop());
    assert_eq!(encoder_of(&fx), EncoderChoice::Auto);
}

/// Minutes after a game the desktop recorded since has pushed it out of the buffer:
/// nothing is kept for it any more, and the desktop starts anew at once.
#[test]
fn the_desktop_waits_only_while_the_buffer_holds_what_was_played() {
    let cases = [
        (60_000, false, true),
        (60_000, true, true),
        (200_000, false, false),
        (200_000, true, false),
    ];
    for (later, gone, waits) in cases {
        let mut m = machine_with(|c| {
            c.capture.desktop = true;
            c.buffer.keep_seconds = 600;
            c.buffer.seconds = 120;
        });
        m.step(shows(QHD, 60), facts(false));
        armed_on(&mut m, "Game.exe", 9);
        m.step(Input::Foreground(None), facts(false));
        let fx = m.step(Input::Foreground(None), facts(false));
        let (id, _) = started_ids(&fx)[0];
        m.step(Input::Pipeline(id, started()), facts(false));
        // The main display is another now, the old one there still or gone.
        if gone {
            let closed = PipelineEvent::Stopped(Err(PipelineError::TargetClosed));
            m.step(Input::Pipeline(id, closed), facts_at(later));
        }
        let mut fx = Vec::new();
        for ms in [later, later + 1000, later + 2000] {
            m.step(main_is(2, (1920, 1080), 60), facts_at(ms));
            fx.extend(m.step(Input::Foreground(None), facts_at(ms)));
        }
        let started = started_targets(&fx);
        assert_eq!(started.is_empty(), waits, "{later} {gone}: {started:?}");
        assert_eq!(m.mode() == State::Idle, waits, "the old one is let go");
    }
}

#[test]
fn switching_desktop_capture_leaves_a_game_s_capture_alone() {
    let mut m = machine();
    armed_on(&mut m, "Game.exe", 9);
    let mut config = m.config().clone();
    config.capture.desktop = true;
    let fx = m.step(Input::Config(Ok(Box::new(config))), facts(true));
    assert!(
        !fx.contains(&Effect::StopPipeline(1)),
        "no restart, the buffer stays"
    );
    assert!(started_ids(&fx).is_empty());
}

/// A display source in the scene used with no game records on its own: the
/// desktop is captured with desktop capture off, the game's place in the scene
/// left empty, and capture stops once the scene no longer shows a display.
#[test]
fn a_display_in_the_scene_with_no_game_is_captured_without_desktop_capture() {
    use glint_core::profiles::Profiles;
    use glint_core::scene::Source;
    let mut m = machine();
    let mut profiles = Profiles::default();
    profiles.default.sources_mut().push(Source::display(""));
    m.step(
        Input::Profiles(Ok(Box::new(profiles.clone()))),
        facts(false),
    );
    let fx = m.step(Input::Foreground(None), facts(false));
    let targets = started_targets(&fx);
    assert!(targets.len() == 1 && targets[0].is_desktop(), "{targets:?}");
    assert!(!targets[0].shows_game(m.config().capture.desktop));
    // Desktop capture on: the game's place shows the desktop, so capture starts
    // again; off, it starts again for the display alone.
    let mut config = m.config().clone();
    config.capture.desktop = true;
    let fx = m.step(Input::Config(Ok(Box::new(config.clone()))), facts(false));
    assert!(fx.contains(&Effect::StopPipeline(1)));
    assert_eq!(started_targets(&fx).len(), 1);
    config.capture.desktop = false;
    let fx = m.step(Input::Config(Ok(Box::new(config))), facts(false));
    assert!(fx.contains(&Effect::StopPipeline(2)));
    assert_eq!(started_targets(&fx).len(), 1);
    // Hidden, the display no longer asks for capture: it stops, and stays stopped.
    if let Some(display) = profiles.default.sources_mut().last_mut() {
        display.visible = false;
    }
    let fx = m.step(Input::Profiles(Ok(Box::new(profiles))), facts(false));
    assert!(fx.contains(&Effect::StopPipeline(3)));
    assert_eq!(m.mode(), State::Idle);
    let fx = m.step(Input::Foreground(None), facts(false));
    assert!(started_targets(&fx).is_empty());
    // A game is captured as always, its place in the scene shown.
    let fx = m.step(Input::Foreground(Some(game("Game.exe", 9))), facts(true));
    let targets = started_targets(&fx);
    assert!(
        targets.len() == 1 && targets[0].shows_game(false),
        "{targets:?}"
    );
}

/// A client that sends numbers no file can hold (a fault, or not Glint's app) does
/// not leave the service writing a profiles file it cannot read again.
#[test]
fn a_profile_with_impossible_numbers_saves_a_file_that_loads_again() {
    use glint_core::mixer::{Own, Strip};
    use glint_core::profiles::{Profile, Profiles};
    use glint_core::scene::Source;
    use glint_core::schema::{load, to_text};
    let mut m = machine();
    let mut own = Profile::for_game("Game.exe", "Game", &Profiles::default().default);
    let mut source = Source::display("");
    source.opacity = f32::NAN;
    source.placement.x = f32::INFINITY;
    source.placement.height = f32::NAN;
    source.crop.left = f32::NEG_INFINITY;
    source.mask.radius = f32::NAN;
    source.border.width = f32::INFINITY;
    source.transform.rotation = f32::NAN;
    own.sources_mut().push(source);
    own.mixer.push(Own {
        source: "game".into(),
        strip: Strip {
            gain: f32::INFINITY,
            balance: f32::NAN,
            ..Strip::default()
        },
    });
    let fx = m.step(
        Input::Request(1, Request::SetProfile(Box::new(own))),
        facts(false),
    );
    let written = fx
        .iter()
        .find_map(|e| {
            if let Effect::WriteProfiles(p) = e {
                Some(p.clone())
            } else {
                None
            }
        })
        .expect("the profiles are written");
    let text = to_text(&*written).expect("written as text");
    let loaded = load::<Profiles>(&text).unwrap_or_else(|e| panic!("{e}\n{text}"));
    let game = loaded.value.for_exe("Game.exe");
    let shown = game.sources().last().expect("the display");
    assert!(shown.opacity.is_finite() && shown.placement.x.is_finite());
}

/// A display in a game's own scene waits for that game: only the scene used with
/// no game captures the desktop.
#[test]
fn a_display_in_a_game_s_own_scene_does_not_capture_the_desktop() {
    use glint_core::profiles::{Profile, Profiles};
    use glint_core::scene::Source;
    let mut m = machine();
    let mut profiles = Profiles::default();
    let mut own = Profile::for_game("Game.exe", "Game", &profiles.default);
    own.sources_mut().push(Source::display(""));
    profiles.set(own);
    m.step(Input::Profiles(Ok(Box::new(profiles))), facts(false));
    let fx = m.step(Input::Foreground(None), facts(false));
    assert!(started_targets(&fx).is_empty());
    assert_eq!(m.mode(), State::Idle);
}

#[test]
fn a_window_that_cannot_be_captured_offers_its_display_and_retarget_takes_it() {
    let mut m = machine();
    armed_on(&mut m, "Game.exe", 9);
    // An encoder failure is not the window's: nothing is offered.
    let encode = PipelineEvent::Stopped(Err(PipelineError::Encode("lost device".into())));
    let fx = m.step(Input::Pipeline(1, encode), facts(true));
    assert!(overlay(&fx).is_empty());
    let fx = m.step(Input::Retry(1), facts(true));
    assert_eq!(started_ids(&fx), [(2, 9)]);

    // Capture fails: the display is offered, with the hotkey that takes it.
    let denied = || PipelineEvent::Stopped(Err(PipelineError::Capture("access denied".into())));
    let fx = m.step(Input::Pipeline(2, denied()), facts(true));
    let retarget = m.config().hotkeys.retarget.clone();
    assert_eq!(
        overlay(&fx),
        [OverlayEvent::DisplayOffer {
            game: "Game.exe".into(),
            key: retarget,
        }]
    );
    assert!(cues(&fx).contains(&"warn"));
    // Once a game: failing again says nothing new.
    let fx = m.step(Input::Retry(2), facts(true));
    assert_eq!(started_ids(&fx), [(3, 9)]);
    let fx = m.step(Input::Pipeline(3, denied()), facts(true));
    assert!(overlay(&fx).is_empty());

    // The retarget hotkey takes it: remembered, and captured by the display now.
    let fx = m.step(
        Input::Hotkey {
            action: HotkeyAction::Retarget,
            at: T0,
            focused: Some(game("Game.exe", 9)),
        },
        facts(true),
    );
    let written = fx.iter().find_map(|e| {
        if let Effect::WriteProfiles(p) = e {
            Some(p.clone())
        } else {
            None
        }
    });
    assert!(written.expect("profiles written").by_display("Game.exe"));
    let configs = started_configs(&fx);
    assert_eq!(configs.len(), 1);
    assert_eq!(
        configs[0].capture.mode,
        glint_core::config::CaptureMode::Monitor
    );
    assert_eq!(m.mode(), State::Armed);
    // The retry that was waiting does nothing now.
    assert!(started_ids(&m.step(Input::Retry(3), facts(true))).is_empty());
    let fx = m.step(Input::Pipeline(4, started()), facts(true));
    assert_eq!(
        overlay(&fx),
        [OverlayEvent::Retargeted {
            game: "Game".into()
        }]
    );

    // The next time the game runs, its display is captured from the start.
    m.step(
        Input::Pipeline(4, PipelineEvent::Stopped(Err(PipelineError::TargetClosed))),
        facts(false),
    );
    let fx = m.step(Input::Foreground(Some(game("Game.exe", 11))), facts(true));
    assert_eq!(
        started_configs(&fx)[0].capture.mode,
        glint_core::config::CaptureMode::Monitor
    );
}

#[test]
fn a_stalled_window_offers_its_display_too() {
    let mut m = machine();
    armed_on(&mut m, "Game.exe", 9);
    let fx = m.step(
        Input::Pipeline(1, PipelineEvent::Stalled(true)),
        facts(true),
    );
    assert!(
        matches!(overlay(&fx).as_slice(), [OverlayEvent::DisplayOffer { .. }]),
        "the offer says it all"
    );
    // Offered once: the next stall only warns.
    m.step(
        Input::Pipeline(1, PipelineEvent::Stalled(false)),
        facts(true),
    );
    let fx = m.step(
        Input::Pipeline(1, PipelineEvent::Stalled(true)),
        facts(true),
    );
    assert_eq!(overlay(&fx), [OverlayEvent::Stalled]);
}

/// a game behind another window may stop drawing. That stall is not a
/// window that cannot be captured: no offer, no notice, no problem, no warm light.
/// It counts once the game is in front again and stays stalled as long as a
/// stall takes.
#[test]
fn a_stall_behind_another_window_counts_only_once_it_lasts_in_front() {
    let mut m = machine_with(|c| c.overlay.hud = true);
    armed_on(&mut m, "Game.exe", 9);
    // The user goes to another app; the game stops drawing.
    m.step(
        Input::Foreground(Some(game("chrome.exe", 3))),
        facts_at(2000),
    );
    let fx = m.step(
        Input::Pipeline(1, PipelineEvent::Stalled(true)),
        facts_at(2500),
    );
    assert!(overlay(&fx).is_empty(), "{fx:?}");
    assert!(cues(&fx).is_empty(), "{fx:?}");
    assert!(!fx.contains(&Effect::Hud(Some(Hud::Trouble))), "{fx:?}");
    assert!(m.status(&status_at(T0)).problems.is_empty());
    // Away for a while: still nothing.
    let fx = m.step(
        Input::Foreground(Some(game("chrome.exe", 3))),
        facts_at(9000),
    );
    assert!(overlay(&fx).is_empty(), "{fx:?}");
    // Back in front, still stalled: it counts after a stall's length in front.
    let in_front =
        |m: &mut Machine, ms| m.step(Input::Foreground(Some(game("Game.exe", 9))), facts_at(ms));
    assert!(overlay(&in_front(&mut m, 10_000)).is_empty());
    let first = 10_000 + u64::try_from(STALL_AFTER.as_millis()).expect("ms") - 1000;
    assert!(overlay(&in_front(&mut m, first)).is_empty());
    let fx = in_front(&mut m, first + 1000);
    assert!(
        matches!(overlay(&fx).as_slice(), [OverlayEvent::DisplayOffer { .. }]),
        "{fx:?}"
    );
    assert!(fx.contains(&Effect::Hud(Some(Hud::Trouble))), "{fx:?}");
    assert!(
        m.status(&status_at(T0))
            .problems
            .contains(&Problem::CaptureStalled)
    );
}

/// a stall behind another window that ends before the game is back in
/// front never counts, and leaves nothing to take later.
#[test]
fn a_stall_that_ends_behind_another_window_is_forgotten() {
    let mut m = machine();
    armed_on(&mut m, "Game.exe", 9);
    m.step(
        Input::Foreground(Some(game("chrome.exe", 3))),
        facts_at(2000),
    );
    m.step(
        Input::Pipeline(1, PipelineEvent::Stalled(true)),
        facts_at(2500),
    );
    let fx = m.step(
        Input::Pipeline(1, PipelineEvent::Stalled(false)),
        facts_at(4000),
    );
    assert!(overlay(&fx).is_empty(), "{fx:?}");
    for ms in [5000, 6000, 7000, 8000] {
        let fx = m.step(Input::Foreground(Some(game("Game.exe", 9))), facts_at(ms));
        assert!(overlay(&fx).is_empty(), "{ms}: {fx:?}");
    }
    // The retarget hotkey retargets: there is no offer for it to take.
    let fx = m.step(
        Input::Hotkey {
            action: HotkeyAction::Retarget,
            at: T0,
            focused: Some(game("Game.exe", 9)),
        },
        facts_at(9000),
    );
    assert!(
        !fx.iter().any(|e| matches!(e, Effect::WriteProfiles(_))),
        "{fx:?}"
    );
    assert_eq!(started_ids(&fx), [(2, 9)]);
}

/// the display offered for a stall is withdrawn when frames come again,
/// so a retarget press long after does not move the game to its display.
#[test]
fn a_display_offer_is_withdrawn_when_capture_recovers() {
    let mut m = machine();
    armed_on(&mut m, "Game.exe", 9);
    let fx = m.step(
        Input::Pipeline(1, PipelineEvent::Stalled(true)),
        facts(true),
    );
    assert!(matches!(
        overlay(&fx).as_slice(),
        [OverlayEvent::DisplayOffer { .. }]
    ));
    let fx = m.step(
        Input::Pipeline(1, PipelineEvent::Stalled(false)),
        facts(true),
    );
    assert!(fx.contains(&Effect::Signal(Signal::DisplayWithdrawn {
        exe: "Game.exe".into()
    })));
    let fx = m.step(
        Input::Hotkey {
            action: HotkeyAction::Retarget,
            at: T0,
            focused: Some(game("Game.exe", 9)),
        },
        facts(true),
    );
    assert!(
        !fx.iter()
            .any(|e| matches!(e, Effect::WriteProfiles(p) if p.by_display("Game.exe"))),
        "{fx:?}"
    );
    assert_eq!(
        started_configs(&fx)[0].capture.mode,
        glint_core::config::CaptureMode::Window
    );
}

#[test]
fn the_app_moves_a_game_to_its_display_and_back() {
    use glint_core::config::CaptureMode;
    let mut m = machine();
    armed_on(&mut m, "Game.exe", 9);
    let ask = |display| {
        Input::Request(
            7,
            Request::CaptureByDisplay {
                exe: "game.exe".into(),
                display,
            },
        )
    };
    let fx = m.step(ask(true), facts(true));
    assert!(
        fx.iter()
            .any(|e| matches!(e, Effect::WriteProfiles(p) if p.by_display("Game.exe")))
    );
    assert!(
        fx.contains(&Effect::StopPipeline(1)),
        "the running capture restarts"
    );
    assert_eq!(started_configs(&fx)[0].capture.mode, CaptureMode::Monitor);
    // Asked again, nothing changes.
    let fx = m.step(ask(true), facts(true));
    assert!(started_ids(&fx).is_empty());
    let fx = m.step(ask(false), facts(true));
    assert_eq!(started_configs(&fx)[0].capture.mode, CaptureMode::Window);
}

/// A profiles file that could not be read is left for the user to mend, whatever
/// changes a profile: Studio, the display offer, the scene hotkeys. What the app asks
/// for is refused, not shown until the service ends.
#[test]
fn an_unreadable_profiles_file_is_never_written_over() {
    use glint_core::profiles::{Profiles, Scene};
    let mut m = machine();
    armed_on(&mut m, "One.exe", 1);
    let mut profiles = Profiles::default();
    profiles.saw("One.exe", "One");
    let break_scene = Scene {
        id: profiles.default.next_scene_id(),
        name: "Break".into(),
        sources: vec![glint_core::scene::Source::color("#000000")],
    };
    profiles.default.scenes.push(break_scene);
    m.step(Input::Profiles(Ok(Box::new(profiles.clone()))), facts(true));
    m.step(Input::Profiles(Err("bad".into())), facts(true));
    let one = Profiles::default().default;
    for request in [
        Request::SetProfile(Box::new(one)),
        Request::CaptureByDisplay {
            exe: "One.exe".into(),
            display: true,
        },
        Request::ForgetGame("One.exe".into()),
    ] {
        let fx = m.step(Input::Request(5, request.clone()), facts(true));
        assert!(
            matches!(fx.as_slice(), [Effect::Reply(5, Response::Failed(_))]),
            "{request:?}: {fx:?}"
        );
    }
    let fx = m.step(Input::Request(6, Request::Profiles), facts(true));
    assert_eq!(
        fx,
        [Effect::Reply(6, Response::Profiles(Box::new(profiles)))]
    );
    let fx = m.step(
        Input::Hotkey {
            action: HotkeyAction::NextScene,
            at: T0,
            focused: None,
        },
        facts(true),
    );
    assert_eq!(cues(&fx), [cue::PRESS], "the scene still steps");
    assert_eq!(profiles_written(&fx), None);
}

/// A change that could not be written is taken back and the app told, the game captured
/// as before; what the service itself had to write is only the log's.
#[test]
fn a_change_that_is_not_written_is_taken_back() {
    use glint_core::config::CaptureMode;
    use glint_core::profiles::Profiles;
    let mut m = machine();
    armed_on(&mut m, "One.exe", 1);
    let full = || Input::ProfilesWritten(Err("the disk is full".into()));
    let refused = Effect::Reply(5, Response::Failed(Failure::Io("the disk is full".into())));
    assert!(m.step(full(), facts(true)).is_empty(), "the game seen");
    let before = Profiles::default().default;
    let mut moved = before.clone();
    moved.sources_mut()[1].placement.x = 0.2;
    let fx = m.step(
        Input::Request(5, Request::SetProfile(Box::new(moved))),
        facts(true),
    );
    assert!(!fx.iter().any(|e| matches!(e, Effect::Reply(..))), "{fx:?}");
    let fx = m.step(full(), facts(true));
    assert!(fx.contains(&Effect::SetScene(before.sources().to_vec())));
    assert_eq!(fx.last(), Some(&refused));
    assert_eq!(*m.active_profile(), before);
    // The capture that started again for it does so once more.
    let by_display = Request::CaptureByDisplay {
        exe: "One.exe".into(),
        display: true,
    };
    let fx = m.step(Input::Request(5, by_display), facts(true));
    assert_eq!(started_configs(&fx)[0].capture.mode, CaptureMode::Monitor);
    let fx = m.step(full(), facts(true));
    assert_eq!(started_configs(&fx)[0].capture.mode, CaptureMode::Window);
    assert_eq!(fx.last(), Some(&refused));
}

/// the scene hotkeys show the game's next and previous scene, round at the
/// ends, hot (nothing restarts, so the buffer keeps every frame) and written; with
/// one scene there is nowhere to go, and it says so.
#[test]
fn scene_hotkeys_step_through_the_scenes_hot() {
    use glint_core::profiles::{Profiles, Scene};
    let mut m = machine();
    armed_on(&mut m, "One.exe", 1);
    let press = |m: &mut Machine, action| {
        m.step(
            Input::Hotkey {
                action,
                at: T0,
                focused: None,
            },
            facts(true),
        )
    };
    let fx = press(&mut m, HotkeyAction::NextScene);
    assert_eq!(cues(&fx), [cue::FAILED], "one scene");
    let mut profiles = Profiles::default();
    let id = profiles.default.next_scene_id();
    profiles.default.scenes.push(Scene {
        id,
        name: "Break".into(),
        sources: vec![glint_core::scene::Source::color("#000000")],
    });
    m.step(Input::Profiles(Ok(Box::new(profiles.clone()))), facts(true));
    let scene = |i: usize| Effect::SetScene(profiles.default.scenes[i].sources.clone());

    let fx = press(&mut m, HotkeyAction::NextScene);
    assert_eq!(cues(&fx), [cue::PRESS]);
    assert!(fx.contains(&scene(1)), "{fx:?}");
    assert!(
        !fx.iter()
            .any(|e| matches!(e, Effect::StopPipeline(_) | Effect::StartPipeline { .. }))
    );
    assert!(
        fx.iter()
            .any(|e| matches!(e, Effect::WriteProfiles(p) if p.default.scene == id))
    );
    // Round the ends.
    assert!(press(&mut m, HotkeyAction::NextScene).contains(&scene(0)));
    assert!(press(&mut m, HotkeyAction::PreviousScene).contains(&scene(1)));
}

/// The display offered for a failure that passed is withdrawn once capture runs
/// again, whichever way it came back: a retarget press long after must not write the
/// game down as captured by its display.
#[test]
fn a_display_offer_is_withdrawn_once_a_restarted_capture_sends_frames() {
    let mut m = machine();
    armed_on(&mut m, "Game.exe", 9);
    let failed = PipelineEvent::Stopped(Err(PipelineError::Capture("lost device".into())));
    let fx = m.step(Input::Pipeline(1, failed), facts(true));
    assert!(matches!(
        overlay(&fx).as_slice(),
        [OverlayEvent::DisplayOffer { .. }]
    ));
    m.step(Input::Retry(1), facts(true));
    m.step(Input::Pipeline(2, started()), facts(true));
    let running = PipelineEvent::Progress {
        frames: 300,
        dropped: 0,
    };
    let fx = m.step(Input::Pipeline(2, running), facts(true));
    assert!(fx.contains(&Effect::Signal(Signal::DisplayWithdrawn {
        exe: "Game.exe".into()
    })));
    let press = || Input::Hotkey {
        action: HotkeyAction::Retarget,
        at: T0,
        focused: Some(game("Game.exe", 9)),
    };
    let fx = m.step(press(), facts(true));
    assert_eq!(profiles_written(&fx), None, "{fx:?}");

    // A window that sends nothing is still encoded, its last frame repeated: that is
    // not capture running, and the offer stands.
    let mut m = machine();
    armed_on(&mut m, "Game.exe", 9);
    m.step(
        Input::Pipeline(1, PipelineEvent::Stalled(true)),
        facts(true),
    );
    let repeats = PipelineEvent::Progress {
        frames: 300,
        dropped: 0,
    };
    m.step(Input::Pipeline(1, repeats), facts(true));
    let fx = m.step(press(), facts(true));
    assert!(profiles_written(&fx).is_some_and(|p| p.by_display("Game.exe")));
}

/// Every monitor the pipelines started capture, in order.
fn monitors(effects: &[Effect]) -> Vec<isize> {
    started_targets(effects).iter().map(|t| t.monitor).collect()
}

/// A game captured by its display is captured on the display it is on: left where it
/// was, capture would record whatever the user has on the old one.
#[test]
fn a_game_captured_by_its_display_is_followed_to_another_one() {
    use glint_core::config::CaptureMode;
    let mut m = machine_with(|c| c.capture.mode = CaptureMode::Monitor);
    armed_on(&mut m, "Game.exe", 9);
    let see = |m: &mut Machine, monitor, ms| {
        let window = Window {
            monitor,
            ..game("Game.exe", 9)
        };
        m.step(Input::Foreground(Some(window)), facts_at(ms))
    };
    // Dragged across and back: nothing restarts.
    assert!(monitors(&see(&mut m, 2, 2000)).is_empty());
    assert!(monitors(&see(&mut m, 1, 2500)).is_empty());
    assert!(monitors(&see(&mut m, 2, 3000)).is_empty());
    // It stayed: capture moves to where it is, without a word.
    let fx = see(&mut m, 2, 4000);
    assert!(fx.contains(&Effect::StopPipeline(1)), "{fx:?}");
    assert_eq!(monitors(&fx), [2]);
    assert!(overlay(&fx).is_empty() && cues(&fx).is_empty(), "{fx:?}");
    let fx = m.step(Input::Pipeline(2, started()), facts_at(4100));
    assert!(overlay(&fx).is_empty() && cues(&fx).is_empty(), "{fx:?}");
    assert_eq!(m.mode(), State::Armed);
    assert!(monitors(&see(&mut m, 2, 5000)).is_empty(), "there already");
}

/// The rate each start goes on with.
fn held_rates(effects: &[Effect]) -> Vec<Option<u32>> {
    effects
        .iter()
        .filter_map(|e| {
            if let Effect::StartPipeline { held, .. } = e {
                Some(*held)
            } else {
                None
            }
        })
        .collect()
}

/// Capture of the same game by the same settings goes on at the rate the buffer
/// holds, whatever made it start again. Another game, another rate asked for and an
/// emptied buffer start afresh.
#[test]
fn a_start_goes_on_at_the_buffer_s_rate_only_for_the_same_game_and_settings() {
    use glint_core::config::CaptureMode;
    let mut m = machine_with(|c| c.capture.mode = CaptureMode::Monitor);
    let fx = m.step(Input::Foreground(Some(game("One.exe", 9))), facts(true));
    assert_eq!(held_rates(&fx), [None]);
    m.step(Input::Pipeline(1, started()), facts(true));
    // Its window goes to another display, and the encoder fails there.
    let moved = || {
        Input::Foreground(Some(Window {
            monitor: 2,
            ..game("One.exe", 9)
        }))
    };
    m.step(moved(), facts_at(2000));
    assert_eq!(held_rates(&m.step(moved(), facts_at(3000))), [Some(60)]);
    let failed = PipelineEvent::Stopped(Err(PipelineError::Encode("lost device".into())));
    m.step(Input::Pipeline(2, failed), facts_at(4000));
    assert_eq!(
        held_rates(&m.step(Input::Retry(1), facts_at(5000))),
        [Some(60)]
    );
    m.step(Input::Pipeline(3, started()), facts_at(5100));
    // A setting that is not the stream's keeps it, one that is does not.
    let mut config = m.config().clone();
    config.encode.preset = glint_core::config::Preset::Quality;
    let fx = m.step(Input::Config(Ok(Box::new(config.clone()))), facts_at(6000));
    assert_eq!(held_rates(&fx), [Some(60)]);
    m.step(Input::Pipeline(4, started()), facts_at(6100));
    config.encode.fps = 120;
    let fx = m.step(Input::Config(Ok(Box::new(config))), facts_at(7000));
    assert_eq!(held_rates(&fx), [None]);
    m.step(Input::Pipeline(5, started()), facts_at(7100));
    // Another game.
    let two = Input::Hotkey {
        action: HotkeyAction::Retarget,
        at: at(8000),
        focused: Some(game("Two.exe", 8)),
    };
    assert_eq!(held_rates(&m.step(two, facts_at(8000))), [None]);
    m.step(Input::Pipeline(6, started()), facts_at(8100));
    // Paused and resumed, the buffer starts over.
    m.step(Input::Tray(TrayCommand::Pause), facts_at(9000));
    let fx = m.step(Input::Tray(TrayCommand::Resume), facts_at(9500));
    assert_eq!(held_rates(&fx), [None]);
}

/// A game captured by its window is captured wherever that window goes; what is
/// shown over it goes to the display it is on.
#[test]
fn a_game_captured_by_its_window_takes_only_the_overlay_to_another_display() {
    let mut m = machine();
    armed_on(&mut m, "Game.exe", 9);
    let moved = || {
        Input::Foreground(Some(Window {
            monitor: 2,
            ..game("Game.exe", 9)
        }))
    };
    m.step(moved(), facts_at(2000));
    let fx = m.step(moved(), facts_at(3000));
    assert!(monitors(&fx).is_empty(), "{fx:?}");
    assert!(fx.contains(&Effect::OverlayDisplay(2)), "{fx:?}");
    let fx = m.step(moved(), facts_at(4000));
    assert!(!fx.contains(&Effect::OverlayDisplay(2)), "told once");
    // The next pipeline starts from where it is now.
    let failed = PipelineEvent::Stopped(Err(PipelineError::Encode("lost device".into())));
    m.step(Input::Pipeline(1, failed), facts_at(5000));
    assert_eq!(monitors(&m.step(Input::Retry(1), facts_at(6000))), [2]);
}

/// An emulator opens its game in a window beside its list, in the same process: the
/// game is what is played, so it is what is captured. A dialog of its own is not.
#[test]
fn a_second_window_of_the_same_game_is_captured_once_it_stays_in_front() {
    let mut m = machine();
    armed_on(&mut m, "Game.exe", 9);
    let see = |m: &mut Machine, handle, large, ms| {
        let mut window = game("Game.exe", 9);
        window.handle = handle;
        window.facts.covers_monitor = large;
        m.step(Input::Foreground(Some(window)), facts_at(ms))
    };
    let handles =
        |fx: &[Effect]| -> Vec<isize> { started_targets(fx).iter().map(|t| t.handle).collect() };
    for ms in [2000, 3000] {
        assert!(handles(&see(&mut m, 70, false, ms)).is_empty(), "a dialog");
    }
    assert!(handles(&see(&mut m, 71, true, 4000)).is_empty());
    let fx = see(&mut m, 71, true, 5000);
    assert_eq!(handles(&fx), [71]);
    assert!(overlay(&fx).is_empty() && cues(&fx).is_empty(), "{fx:?}");
}

/// Without a file of its own the camera still runs for the clip it shows in, a save
/// writes none, and hidden it does not run at all.
#[test]
fn a_camera_without_its_own_file_runs_only_where_it_shows() {
    use glint_core::{profiles::Profiles, scene::Source};
    let mut m = machine_with(|c| {
        c.webcam.enabled = true;
        c.webcam.separate = false;
    });
    let fx = m.step(Input::Foreground(Some(game("One.exe", 7))), facts(true));
    let start = |e: &&Effect| matches!(e, Effect::StartWebcam { .. });
    let Some(Effect::StartWebcam { id, webcam }) = fx.iter().find(start) else {
        panic!("{fx:?}");
    };
    assert!(!webcam.separate);
    let id = *id;
    m.step(Input::Pipeline(1, started()), facts(true));
    let news = WebcamNews::Started {
        backend: String::new(),
        stream: None,
        device: "Facecam".into(),
    };
    m.step(Input::Webcam(id, news), facts(true));
    assert!(m.status(&status_at(T0)).webcam.is_some_and(|w| w.live));
    let save = Input::Hotkey {
        action: HotkeyAction::Save,
        at: T0,
        focused: None,
    };
    let fx = m.step(save, facts(true));
    let Some(Effect::Save(order)) = fx.iter().find(|e| matches!(e, Effect::Save(_))) else {
        panic!("{fx:?}");
    };
    assert!(order.webcam.is_none());
    let mut hidden = Source::webcam();
    hidden.visible = false;
    let mut profiles = Profiles::default();
    *profiles.default.sources_mut() = vec![Source::game(), hidden];
    let fx = m.step(Input::Profiles(Ok(Box::new(profiles))), facts(true));
    assert!(fx.contains(&Effect::StopWebcam(id)), "{fx:?}");
}
