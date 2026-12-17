//! The service's decisions, pure: inputs in, effects out. No threads, clocks, files
//! or pipelines; each test reads as a script of what happened and what Glint did.

use std::path::PathBuf;
use std::time::Duration;

use glint_core::clock::Timestamp;
use glint_core::config::TrackRole;
use glint_core::config::{Config, Volume};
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
    AudioTarget, DROPPED_MIN, Effect, Env, FOLLOW_AFTER, Facts, Input, LOW_DISK, LOW_DISK_CLEAR,
    Machine, RETRY, RunningApp, SOURCE_RETRY, Signal, StatusFacts, Timer, TrackKey, TrayCommand,
    TrayState, Window, cue,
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
            .any(|e| matches!(e, Effect::RegisterHotkeys(k) if k.len() == 4))
    );
    assert!(startup.contains(&Effect::Tray(TrayState::Idle)));
    machine.step(Input::HotkeysGranted(vec![true; 4]), facts(true));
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
                Some(order.tracks.len())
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
    assert_eq!(wanted.len(), 3, "the invalid one is not registered");
    // Windows refuses the secondary save combination.
    let fx = m.step(Input::HotkeysGranted(vec![true, false, true]), facts(true));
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
        ..StatusFacts::default()
    });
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
        .tracks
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

#[test]
fn a_listed_app_is_recorded_while_it_runs() {
    let mut m = machine_with_audio(|c| {
        c.audio.mic.enabled = false;
        c.audio.apps.push(glint_core::config::AppTrack {
            exe: "Discord.exe".into(),
            ..Default::default()
        });
    });
    assert_eq!(m.listed_apps(), ["discord.exe"]);
    m.step(Input::Foreground(Some(game("One.exe", 7))), facts(true));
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
    let fx = m.step(Input::Apps(Vec::new()), facts(true));
    assert_eq!(audio_stops(&fx), [starts[0].0]);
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
        .tracks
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
                stream: StreamInfo {
                    codec: Codec::Hevc,
                    width: 1280,
                    height: 720,
                    fps: 30,
                    color: glint_core::media::Color::default(),
                },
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
    assert!(fx.contains(&Effect::Reply(5, Response::Done)));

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

    m.step(Input::Tray(TrayCommand::Pause), facts(true));
    let fx = m.step(Input::Tray(TrayCommand::Resume), facts(true));
    assert!(overlay(&fx).contains(&OverlayEvent::BufferReset));
    assert_heard(&fx);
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
    config.storage.clean = true;
    m.step(Input::Config(Ok(Box::new(config))), facts(true));
    let fx = m.step(Input::Clean { now_unix_ms: now }, facts(true));
    assert_eq!(recycles(&fx), [vec![A.to_owned()]]);
    assert!(library_of(&mut m).get(A).is_none());
    assert!(library_of(&mut m).get(B).is_some());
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
            if let Effect::ScanLibrary { root, previous } = e {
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
    assert!(overlay(&fx).is_empty());
    assert!(m.status(&status_at(T0)).problems.is_empty());

    // A game takes over, and is announced.
    let fx = m.step(Input::Foreground(Some(game("Game.exe", 9))), facts(true));
    assert!(fx.contains(&Effect::StopPipeline(1)));
    assert_eq!(started_ids(&fx), [(2, 9)]);
    let fx = m.step(Input::Pipeline(2, started()), facts(true));
    assert!(cues(&fx).contains(&cue::ARMED));
    // The game closes: back to the desktop.
    let fx = m.step(
        Input::Pipeline(2, PipelineEvent::Stopped(Err(PipelineError::TargetClosed))),
        facts(false),
    );
    let targets = started_targets(&fx);
    assert!(targets.len() == 1 && targets[0].is_desktop(), "{targets:?}");

    // Switched off, the desktop's capture stops.
    let mut config = m.config().clone();
    config.capture.desktop = false;
    let fx = m.step(Input::Config(Ok(Box::new(config))), facts(false));
    assert!(fx.contains(&Effect::StopPipeline(3)));
    assert_eq!(m.mode(), State::Idle);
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
