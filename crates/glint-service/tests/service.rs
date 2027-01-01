//! The control loop on synthetic pipelines: arming, saving, cues, wrong-target,
//! failure recovery, pause and resume, config changes, and the self-test.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use glint_audio::RecordingPlayer;
use glint_core::calendar::{CivilTime, FixedWallClock, WallTime};
use glint_core::clock::{Clock, FakeClock, SystemClock, Timestamp};
use glint_core::config::{Config, Priority, TrackRole};
use glint_core::events::OverlayEvent;
use glint_core::games::Foreground;
use glint_core::ipc::{Failure, HotkeyAction, Problem, Request, Response, State};
use glint_core::schema::load;
use glint_core::sidecar::Sidecar;
use glint_mux::mp4;
use glint_service::selftest::{self, Params};
use glint_service::service::{
    Deps, Event, RunningApp, Service, TrackKey, TrayCommand, TrayState, Window, cue,
};
use glint_service::synthetic::SyntheticPlatform;

struct Harness {
    service: Service<SyntheticPlatform>,
    rx: Receiver<Event>,
    cues: Arc<RecordingPlayer>,
    platform: SyntheticPlatform,
    clock: Arc<dyn Clock>,
    _dir: tempfile::TempDir,
}

fn wall() -> Arc<FixedWallClock> {
    Arc::new(FixedWallClock(WallTime {
        unix_ms: 1_795_183_402_000,
        local: CivilTime::from_unix(1_795_183_402, 60),
    }))
}

fn harness(fast_frames: Option<u64>, edit: impl FnOnce(&mut Config)) -> Harness {
    harness_on(fast_frames, |_| {}, edit)
}

/// A harness whose platform `on` changes first.
fn harness_on(
    fast_frames: Option<u64>,
    on: impl FnOnce(&mut SyntheticPlatform),
    edit: impl FnOnce(&mut Config),
) -> Harness {
    harness_with(Arc::new(SystemClock::new()), fast_frames, on, edit)
}

/// A harness on `clock`, whose platform `on` changes first.
fn harness_with(
    clock: Arc<dyn Clock>,
    fast_frames: Option<u64>,
    on: impl FnOnce(&mut SyntheticPlatform),
    edit: impl FnOnce(&mut Config),
) -> Harness {
    let dir = tempfile::tempdir().expect("temp dir");
    let cues = Arc::new(RecordingPlayer::new(Arc::clone(&clock)));
    let mut platform = SyntheticPlatform::new(dir.path().to_path_buf(), Arc::clone(&clock));
    platform.size = (64, 48);
    platform.display = Some((64, 48));
    platform.fast_frames = fast_frames;
    on(&mut platform);
    let mut config = Config::default();
    config.encode.fps = 30;
    config.save.seconds = 3;
    edit(&mut config);
    let (tx, rx) = mpsc::channel();
    let deps = Deps {
        clock: Arc::clone(&clock),
        wall: wall(),
        cues: cues.clone(),
    };
    let service = Service::new(config, platform.clone(), deps, tx);
    Harness {
        service,
        rx,
        cues,
        platform,
        clock,
        _dir: dir,
    }
}

impl Harness {
    /// Handles queued events until `done` holds or 20 s pass.
    fn pump_until(&mut self, what: &str, done: impl Fn(&Service<SyntheticPlatform>) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while !done(&self.service) {
            assert!(Instant::now() < deadline, "timed out waiting for: {what}");
            if let Ok(event) = self.rx.recv_timeout(Duration::from_millis(10)) {
                self.service.handle(event);
            }
        }
    }

    /// Handles queued events while `waiting` holds, for 20 s at most.
    fn pump_while(&mut self, what: &str, mut waiting: impl FnMut(&Self) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while waiting(self) {
            assert!(Instant::now() < deadline, "timed out waiting for: {what}");
            if let Ok(event) = self.rx.recv_timeout(Duration::from_millis(10)) {
                self.service.handle(event);
            }
        }
    }

    /// Handles queued events until a trip to the Recycle Bin has ended and its
    /// answer was handled, or 20 s pass; `meanwhile` runs before each.
    fn recycled(&mut self, mut meanwhile: impl FnMut(&mut Self)) {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            assert!(Instant::now() < deadline, "the Recycle Bin never answered");
            meanwhile(self);
            if let Ok(event) = self.rx.recv_timeout(Duration::from_millis(10)) {
                let answer = matches!(event, Event::Recycled { .. });
                self.service.handle(event);
                if answer {
                    return;
                }
            }
        }
    }

    /// Handles queued events until the library was read, or could not be.
    #[cfg(windows)]
    fn scanned(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            assert!(Instant::now() < deadline, "the library was never read");
            if let Ok(event) = self.rx.recv_timeout(Duration::from_millis(10)) {
                let read = matches!(event, Event::Library(_) | Event::LibraryUnread(..));
                self.service.handle(event);
                if read {
                    return;
                }
            }
        }
    }

    fn request(&mut self, request: Request) -> Response {
        let (tx, rx) = mpsc::channel();
        self.service.handle(Event::Request(request, tx));
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if let Ok(response) = rx.try_recv() {
                return response;
            }
            assert!(Instant::now() < deadline, "no response");
            if let Ok(event) = self.rx.recv_timeout(Duration::from_millis(10)) {
                self.service.handle(event);
            }
        }
    }

    fn cue_names(&self) -> Vec<String> {
        self.cues.played().into_iter().map(|(n, _)| n).collect()
    }

    fn now(&self) -> Timestamp {
        self.clock.now()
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

fn state(s: &Service<SyntheticPlatform>) -> State {
    s.status().state
}

fn buffered(s: &Service<SyntheticPlatform>) -> Duration {
    s.ring().lock().map(|r| r.stats().span).unwrap_or_default()
}

/// In the 3 s clip at `path`, every track's clicks (on whole seconds of the shared
/// clock, where the video's keyframes are) land on whole seconds of the clip: in sync
/// to the sample.
fn assert_three_tracks_click_on_seconds(path: &std::path::Path) {
    let bytes = std::fs::read(path).expect("clip");
    let file = mp4::read(&bytes).expect("parses");
    assert_eq!(file.audio.len(), 3);
    for track in &file.audio {
        let mut pcm = Vec::new();
        for s in &track.samples {
            pcm.extend_from_slice(file.sample_data(&bytes, s));
        }
        let clicks: Vec<u64> = pcm
            .as_chunks::<4>()
            .0
            .iter()
            .enumerate()
            .filter(|(_, f)| i16::from_le_bytes([f[0], f[1]]) > 10_000)
            .filter_map(|(i, _)| (i as u64).checked_sub(track.skip))
            .collect();
        assert_eq!(clicks, [0, 48_000, 96_000], "{}", track.name);
    }
}

#[test]
fn arms_on_a_fullscreen_game_saves_with_cues_and_never_overwrites() {
    let mut h = harness(Some(30 * 5), |_| {});
    h.service
        .handle(Event::Foreground(Some(game("Aniimo.exe", 7))));
    assert_eq!(state(&h.service), State::Armed);
    h.pump_until("5 s buffered and the game ended", |s| {
        buffered(s) >= Duration::from_millis(4999) && state(s) == State::Idle
    });
    assert_eq!(h.cue_names(), [cue::ARMED]);

    // Two saves in the same second: the second gets a new name, never overwrites.
    let at = h.now();
    for _ in 0..2 {
        h.service.handle(Event::Hotkey {
            action: HotkeyAction::Save,
            at,
            focused: None,
        });
    }
    h.pump_until("two clips written", |s| {
        s.status()
            .last_save
            .is_some_and(|l| l.path.ends_with("_2.mp4"))
    });
    // Press is the first cue after each hotkey, before any save cue.
    assert_eq!(
        h.cue_names(),
        [cue::ARMED, cue::PRESS, cue::PRESS, cue::SAVED, cue::SAVED]
    );
    let saved = h.service.status().last_save.expect("saved");
    assert!(
        saved.ack_ms >= 0.0 && saved.ack_ms < 100.0,
        "{}",
        saved.ack_ms
    );
    assert_eq!(
        saved.duration_ms, 3000,
        "3 s from a 5 s buffer with 1 s GOPs"
    );
    let folder = std::path::Path::new(&saved.path).parent().expect("folder");
    assert!(folder.ends_with("Clips/Aniimo"));
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .expect("folder")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            "2026-11-20_15-03-22.glint.json",
            "2026-11-20_15-03-22.mp4",
            "2026-11-20_15-03-22.peaks",
            "2026-11-20_15-03-22.thumb.png",
            "2026-11-20_15-03-22_2.glint.json",
            "2026-11-20_15-03-22_2.mp4",
            "2026-11-20_15-03-22_2.peaks",
            "2026-11-20_15-03-22_2.thumb.png"
        ]
    );
    let sidecar =
        std::fs::read_to_string(folder.join("2026-11-20_15-03-22.glint.json")).expect("sidecar");
    let sidecar = load::<Sidecar>(&sidecar).expect("valid sidecar").value;
    assert_eq!(sidecar.game.exe, "Aniimo.exe");
    assert_eq!(sidecar.file, "2026-11-20_15-03-22.mp4");
    assert_eq!(sidecar.requested_ms, 3000);
    assert_eq!(sidecar.video.fps, 30);
    // track 1 mixes both (played by default), then the game's sound
    // and the mic, each its own track.
    let roles: Vec<_> = sidecar.audio.iter().map(|a| (a.role, a.default)).collect();
    assert_eq!(
        roles,
        [
            (TrackRole::Mix, true),
            (TrackRole::Game, false),
            (TrackRole::Mic, false)
        ]
    );
    assert!(sidecar.audio[0].derived(&sidecar.audio));
    assert_eq!(sidecar.audio[0].sources, ["game", "mic"]);
    assert_eq!(sidecar.peaks.as_deref(), Some("2026-11-20_15-03-22.peaks"));
    assert_eq!(
        sidecar.thumbnail.as_deref(),
        Some("2026-11-20_15-03-22.thumb.png")
    );

    assert_three_tracks_click_on_seconds(&folder.join("2026-11-20_15-03-22.mp4"));
    let peaks = std::fs::read(folder.join("2026-11-20_15-03-22.peaks")).expect("peaks");
    let peaks = glint_core::peaks::decode(&peaks).expect("peaks decode");
    assert_eq!(peaks.tracks.len(), 3);
    assert_eq!(peaks.tracks[0].1.len(), (3 * 48_000usize).div_ceil(256));
    let png = std::fs::read(folder.join("2026-11-20_15-03-22.thumb.png")).expect("png");
    assert_eq!(&png[1..4], b"PNG");
}

#[test]
fn an_empty_buffer_fails_with_the_failure_cue() {
    let mut h = harness(Some(30), |_| {});
    let response = h.request(Request::Save { seconds: 0 });
    assert_eq!(response, Response::Failed(Failure::BufferEmpty));
    assert_eq!(h.cue_names(), [cue::PRESS, cue::FAILED]);
}

/// An update writes the layouts in a form the Glint before it cannot read, and going
/// back would start over from the defaults: the file it left is kept beside, once.
#[test]
fn the_layouts_of_an_older_glint_are_kept_before_they_are_written_over() {
    use glint_core::profiles::{Profile, Profiles};
    let old = include_str!("../../../fixtures/schemas/profiles/v13.toml");
    let mut h = harness(None, |_| {});
    let folder = h.platform.clips_root.clone();
    let (file, kept) = (
        folder.join("profiles.toml"),
        folder.join("profiles.v13.toml"),
    );
    let read = |path: &std::path::Path| std::fs::read_to_string(path).expect("read");
    let set = |h: &mut Harness, exe: &str| {
        let profile = Profile {
            exe: exe.into(),
            ..Profile::default()
        };
        let answer = h.request(Request::SetProfile(Box::new(profile)));
        assert_eq!(answer, Response::Done);
        let text = std::fs::read_to_string(&file).expect("written");
        assert!(text.contains(exe), "{text}");
        assert!(load::<Profiles>(&text).is_ok());
    };
    std::fs::write(&file, old).expect("the older Glint's");
    set(&mut h, "One.exe");
    assert_eq!(read(&kept), old);
    set(&mut h, "Two.exe");
    assert_eq!(read(&kept), old, "not the file written meanwhile");
    // An older file put back by hand: the one kept first stays.
    std::fs::write(&file, "version = 13\n").expect("by hand");
    set(&mut h, "Three.exe");
    assert_eq!(read(&kept), old);
    let beside = std::fs::read_dir(&folder).expect("folder").flatten();
    let names = beside.map(|e| e.file_name().to_string_lossy().into_owned());
    let mut names: Vec<String> = names.filter(|n| n.contains("profiles")).collect();
    names.sort();
    assert_eq!(names, ["profiles.toml", "profiles.v13.toml"]);
}

/// The service's folder was deleted while it ran, or is not made yet: a layout is kept
/// all the same.
#[test]
fn a_layout_is_kept_though_its_folder_went() {
    use glint_core::profiles::Profile;
    let mut h = harness(None, |_| {});
    let folder = h.platform.clips_root.clone();
    std::fs::remove_dir_all(&folder).expect("deleted");
    let answer = h.request(Request::SetProfile(Box::new(Profile {
        exe: "One.exe".into(),
        ..Profile::default()
    })));
    assert_eq!(answer, Response::Done);
    let text = std::fs::read_to_string(folder.join("profiles.toml")).expect("written");
    assert!(text.contains("One.exe"), "{text}");
}

/// A clips folder that cannot be written (its drive is away, Windows keeps it, a file
/// has its name) does not cost the clip: it goes to the default folder, and that is
/// heard and on its card, for Clips does not show it.
#[test]
fn a_clip_its_folder_does_not_take_goes_to_the_default_one() {
    let taken = tempfile::NamedTempFile::new().expect("a file");
    let mut h = harness(None, |c| {
        c.clips.folder = taken.path().join("Clips folder").display().to_string();
    });
    h.platform.alive.lock().expect("lock").insert(4);
    h.service
        .handle(Event::Foreground(Some(game("One.exe", 4))));
    h.pump_until("a second of One", |s| buffered(s) >= Duration::from_secs(1));
    let saved = h.save_now();
    let default = h.platform.clips_root.clone();
    assert!(std::path::Path::new(&saved.path).starts_with(default.join("Clips").join("One")));
    assert!(decoded_frames(&saved.path) > 0);
    assert!(
        sidecar_of(std::path::Path::new(&saved.path))
            .thumbnail
            .is_some()
    );
    let cues = h.cue_names();
    assert!(cues.contains(&cue::WARN.to_owned()), "{cues:?}");
    assert!(!cues.contains(&cue::SAVED.to_owned()), "{cues:?}");
    let name = default.file_name().expect("name").to_string_lossy();
    assert!(
        h.platform.log().overlay.iter().any(|e| matches!(
            e,
            OverlayEvent::Saved { game, .. } if game.ends_with(&*name)
        )),
        "the card says where"
    );
}

/// Protection against ransomware keeps other programs from writing in Videos, where
/// clips go by default: a clip still has a place, in Glint's own data.
#[test]
fn a_clip_the_default_folder_does_not_take_goes_to_glints_own() {
    let mut h = harness(None, |_| {});
    let default = h.platform.clips_root.clone();
    std::fs::write(default.join("Clips"), b"in the way").expect("written");
    h.platform.alive.lock().expect("lock").insert(4);
    h.service
        .handle(Event::Foreground(Some(game("One.exe", 4))));
    h.pump_until("a second of One", |s| buffered(s) >= Duration::from_secs(1));
    let saved = h.save_now();
    assert!(std::path::Path::new(&saved.path).starts_with(default.join("Last").join("Clips")));
    assert!(decoded_frames(&saved.path) > 0);
    let cues = h.cue_names();
    assert!(cues.contains(&cue::WARN.to_owned()), "{cues:?}");
    assert!(
        h.platform.log().overlay.iter().any(|e| matches!(
            e,
            OverlayEvent::Saved { game, .. } if game.ends_with("Last")
        )),
        "the card says where"
    );
}

/// Every file under `dir`, at any depth.
fn files_under(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .flat_map(|e| {
            let path = e.path();
            if path.is_dir() {
                files_under(&path)
            } else {
                vec![path]
            }
        })
        .collect()
}

/// the sources are listed again only for a status asked with them (while
/// Studio or System shows); otherwise the status carries them as last listed.
#[test]
fn a_status_lists_the_sources_only_when_asked_to() {
    let mut h = harness(Some(30), |_| {});
    let listed = |h: &Harness| h.platform.log().sources_listed;
    let Response::Status(status) = h.request(Request::Status { sources: false }) else {
        panic!("a status");
    };
    assert_eq!(listed(&h), 0, "nothing listed for Clips");
    assert_eq!(status.windows.len(), 1, "the last lists still come");
    let _ = h.request(Request::Status { sources: true });
    let _ = h.request(Request::Status { sources: true });
    assert_eq!(listed(&h), 2);
}

/// Asking for the encoders runs the x264 on this PC, to see that it works. The first
/// game waits for that where x264 records, so it begins with the service; nobody else's
/// programs run before a window lists them.
#[test]
fn the_encoders_are_asked_for_at_the_start_only_where_x264_records() {
    use glint_core::config::EncoderChoice;
    for choice in EncoderChoice::ALL {
        let h = harness(Some(30), |c| c.encode.encoder = choice);
        let asked = u32::from(choice == EncoderChoice::X264);
        assert_eq!(h.platform.log().encoders_asked, asked, "{choice:?}");
    }
}

/// the overlay page's play button, through the shell: the sample shows
/// event by event on its timers, each with its cue, and no clip, picture or sidecar
/// is written.
#[test]
fn the_overlay_preview_plays_on_its_timers_and_writes_nothing() {
    let mut h = harness(Some(30), |_| {});
    assert_eq!(h.request(Request::PreviewOverlay), Response::Done);
    let platform = h.platform.clone();
    h.pump_until("the preview's last chip", |_| {
        platform.log().overlay.len() >= 4
    });
    let shown: Vec<&str> = h
        .platform
        .log()
        .overlay
        .iter()
        .map(OverlayEvent::name)
        .collect();
    assert_eq!(shown, ["pressed", "saved", "ready", "armed"]);
    assert_eq!(h.cue_names(), [cue::PRESS, cue::SAVED, "ready", "armed"]);
    let written: Vec<_> = files_under(h._dir.path())
        .into_iter()
        .filter(|f| {
            let name = f.to_string_lossy();
            [".mp4", ".png", ".glint.json", ".peaks"]
                .iter()
                .any(|end| name.ends_with(end))
        })
        .collect();
    assert!(written.is_empty(), "{written:?}");
}

/// capture follows a second game once it has stayed in front.
#[test]
fn non_games_are_ignored_and_capture_follows_a_second_game_in_front() {
    let clock = FakeClock::new();
    let mut h = harness_with(Arc::new(clock.clone()), Some(1_000_000), |_| {}, |_| {});
    h.platform.alive.lock().expect("lock").extend([4, 5]);
    let browser = game("chrome.exe", 3);
    h.service.handle(Event::Foreground(Some(browser.clone())));
    assert_eq!(state(&h.service), State::Idle);
    h.service
        .handle(Event::Foreground(Some(game("One.exe", 4))));
    assert_eq!(state(&h.service), State::Armed);
    h.service
        .handle(Event::Foreground(Some(game("Two.exe", 5))));
    assert!(h.service.status().problems.is_empty());
    assert_eq!(h.service.status().target.expect("target").pid, 4);
    // The next report, a second on: Two has stayed, and capture follows it.
    clock.advance(Duration::from_secs(1));
    h.service
        .handle(Event::Foreground(Some(game("Two.exe", 5))));
    assert_eq!(h.service.status().target.expect("target").pid, 5);
    // A browser in front: no warning, still on Two.
    h.service.handle(Event::Foreground(Some(browser)));
    assert!(h.service.status().problems.is_empty());
    // The retarget hotkey moves capture to the focused window at once.
    h.service.handle(Event::Hotkey {
        action: HotkeyAction::Retarget,
        at: h.now(),
        focused: Some(game("One.exe", 4)),
    });
    assert_eq!(h.service.status().target.expect("target").pid, 4);
    assert_eq!(h.platform.log().started, [4, 5, 4]);
}

/// A failure seen live: capture armed on an app, the app closed
/// without capture noticing, and the user played another game for hours.
#[test]
fn a_captured_window_that_vanishes_is_dropped_on_the_next_tick() {
    let mut h = harness(Some(1_000_000), |_| {});
    h.platform.alive.lock().expect("lock").extend([4, 5]);
    h.service
        .handle(Event::Foreground(Some(game("One.exe", 4))));
    h.pump_until("buffering", |s| buffered(s) > Duration::ZERO);
    let two = game("Two.exe", 5);
    h.service.handle(Event::Foreground(Some(two.clone())));
    assert_eq!(h.service.status().target.expect("target").pid, 4);

    // One's window goes away; its pipeline reports nothing. The next tick, with the
    // same focused window as before, moves capture to it.
    h.platform.alive.lock().expect("lock").remove(&4);
    h.service.handle(Event::Foreground(Some(two)));
    assert_eq!(state(&h.service), State::Armed);
    assert_eq!(h.service.status().target.expect("target").pid, 5);
    assert!(h.service.status().problems.is_empty());
    assert_eq!(h.platform.log().started, [4, 5]);
}

/// the next game, with a window of another shape and after a break
/// longer than the second the buffer used to bridge, records into the same frame and
/// carries the buffer on.
#[test]
fn the_next_game_carries_the_buffer_on_in_the_same_frame() {
    let mut h = harness_on(
        None,
        |p| {
            p.display = Some((256, 144));
            p.size = (256, 144);
        },
        |_| {},
    );
    h.platform
        .windows
        .lock()
        .expect("lock")
        .insert(5, (192, 192));
    h.platform.alive.lock().expect("lock").extend([4, 5]);
    h.service
        .handle(Event::Foreground(Some(game("One.exe", 4))));
    h.pump_until("a second of One", |s| buffered(s) >= Duration::from_secs(1));
    // One closes and is dropped on the next tick; Two comes up 1.5 s later.
    h.platform.alive.lock().expect("lock").remove(&4);
    h.service.handle(Event::Foreground(None));
    h.pump_until("One dropped", |s| s.status().target.is_none());
    let held = |s: &Service<SyntheticPlatform>| {
        let ring = s.ring().lock().expect("lock");
        let first = ring
            .snapshot(Duration::from_secs(3600))
            .map(|snap| snap.packets[0].time);
        (first, ring.stats().packets)
    };
    let (first, packets) = held(&h.service);
    let one = buffered(&h.service);
    std::thread::sleep(Duration::from_millis(1500));
    h.service
        .handle(Event::Foreground(Some(game("Two.exe", 5))));
    h.pump_until("Two's frames in the buffer", |s| held(s).1 > packets + 10);
    assert_eq!(held(&h.service).0, first, "One's frames are still held");
    assert!(buffered(&h.service) > one + Duration::from_millis(1500));
    let encoder = h.service.status().encoder.expect("encoding");
    assert_eq!(
        (encoder.width, encoder.height),
        (256, 144),
        "the same frame"
    );
    assert_eq!(h.platform.log().started, [4, 5]);
    assert!(
        !h.platform
            .log()
            .overlay
            .contains(&OverlayEvent::BufferReset)
    );
}

/// The sidecar beside the clip at `path`.
fn sidecar_of(path: &std::path::Path) -> Sidecar {
    let text = std::fs::read_to_string(glint_core::layout::ClipPaths::for_video(path).sidecar)
        .expect("sidecar");
    load::<Sidecar>(&text).expect("valid sidecar").value
}

/// a save whose span shows two games is a clip per game, each in its own
/// game's folder under its own name, each holding only its own frames: every frame
/// of One in One's clip, Two's clip from Two's first frame, the break between them
/// (a picture of neither) in neither, and a marker placed in that break on the
/// nearer game's clip. One press is one saved cue and one card, for the newest clip.
#[test]
fn a_save_across_a_game_switch_files_each_game_under_its_own_name() {
    let mut h = harness(None, |c| c.save.seconds = 30);
    h.platform.alive.lock().expect("lock").extend([4, 5]);
    let packets = |s: &Service<SyntheticPlatform>| s.ring().lock().expect("lock").stats().packets;
    h.service
        .handle(Event::Foreground(Some(game("One.exe", 4))));
    h.pump_until("a second of One", |s| buffered(s) >= Duration::from_secs(1));
    h.platform.alive.lock().expect("lock").remove(&4);
    h.service.handle(Event::Foreground(None));
    h.pump_until("One dropped", |s| s.status().target.is_none());
    let of_one = packets(&h.service);
    std::thread::sleep(Duration::from_millis(500));
    // A marker placed as Two is armed, before its first frame: in the break, nearer
    // Two.
    let marked = h.now();
    h.service
        .handle(Event::Foreground(Some(game("Two.exe", 5))));
    h.service.handle(Event::Hotkey {
        action: HotkeyAction::Marker,
        at: marked,
        focused: None,
    });
    h.pump_until("a second of Two", |s| packets(s) >= of_one + 30);
    let saved = h.save_now();

    let two = std::path::Path::new(&saved.path);
    assert!(two.parent().expect("folder").ends_with("Clips/Two"));
    let one = two
        .parent()
        .and_then(std::path::Path::parent)
        .expect("clips")
        .join("One")
        .join("2026-11-20_15-03-22.mp4");
    let (one_side, two_side) = (sidecar_of(&one), sidecar_of(two));
    assert_eq!(one_side.game.exe, "One.exe");
    assert_eq!(two_side.game.exe, "Two.exe");
    assert_eq!(
        one_side.video.frames as usize, of_one,
        "all of One, only One"
    );
    assert_eq!(decoded_frames(&one.display().to_string()), of_one);
    assert_eq!(decoded_frames(&saved.path), two_side.video.frames as usize);
    let one_ends = one_side.started_unix_ms + i64::try_from(one_side.duration_ms).expect("ms");
    assert!(
        two_side.started_unix_ms - one_ends >= 400,
        "the break is in neither clip: One ends {one_ends}, Two starts {}",
        two_side.started_unix_ms
    );
    // The buffer held less than the 30 s asked: the lack is before One, not in Two.
    assert!(one_side.requested_ms > one_side.duration_ms + 20_000);
    assert!(
        saved.requested_ms.abs_diff(saved.duration_ms) <= 1,
        "{saved:?}"
    );
    assert!(one_side.thumbnail.is_some() && two_side.thumbnail.is_some());
    assert_eq!(
        (one_side.markers, two_side.markers),
        (vec![], vec![0]),
        "the marker in the break is on Two's first frame"
    );

    let saves = h.cue_names().iter().filter(|c| *c == cue::SAVED).count();
    assert_eq!(saves, 1, "one press, one saved cue");
    let cards: Vec<String> = h
        .platform
        .log()
        .overlay
        .into_iter()
        .filter_map(|e| {
            if let OverlayEvent::Saved { game, .. } = e {
                Some(game)
            } else {
                None
            }
        })
        .collect();
    assert_eq!(cards, ["Two"], "one card, for the newest clip");
}

/// The loudest sample in the first half of the default track of the clip at `path`,
/// and the sources in it.
fn default_track(path: &std::path::Path) -> (f64, Vec<String>) {
    let sidecar = sidecar_of(path);
    let at = sidecar.audio.iter().position(|a| a.default);
    let at = at.expect("a default track");
    let bytes = std::fs::read(path).expect("clip");
    let file = mp4::read(&bytes).expect("parses");
    let track = &file.audio[at];
    let mut pcm = Vec::new();
    for s in &track.samples {
        pcm.extend_from_slice(file.sample_data(&bytes, s));
    }
    let samples = &pcm.as_chunks::<2>().0[..pcm.len() / 4];
    let samples = samples.iter().map(|b| i16::from_le_bytes(*b));
    let loudest = samples.map(i16::unsigned_abs).max().unwrap_or(0);
    let loudest = f64::from(loudest) / f64::from(i16::MAX);
    (loudest, sidecar.audio[at].sources.clone())
}

/// With the desktop's sound recorded, the mic off and an app beside the game, a save
/// across the join of the desktop and a game is a clip of each, and the track each
/// plays has its whole sound: everything the PC played for the desktop, the game and
/// the app for the game.
#[test]
fn a_clip_on_either_side_of_the_desktop_and_a_game_has_its_sound() {
    for desktop_first in [true, false] {
        let mut h = harness(None, |c| {
            c.save.seconds = 30;
            c.capture.desktop = true;
            c.audio.desktop = true;
            c.audio.mic.enabled = false;
            c.audio.apps.push(glint_core::config::AppTrack {
                exe: "Discord.exe".into(),
                tracks: vec![1, 3],
                ..glint_core::config::AppTrack::default()
            });
        });
        h.platform.alive.lock().expect("lock").insert(4);
        h.platform.apps.lock().expect("lock").push(RunningApp {
            exe: "discord.exe".into(),
            pid: 50,
            name: "Discord".into(),
        });
        let packets =
            |s: &Service<SyntheticPlatform>| s.ring().lock().expect("lock").stats().packets;
        // At 30 frames a second: half of it holds a click, which comes each second.
        let captured = |h: &mut Harness, desktop: bool| {
            if desktop {
                h.platform.alive.lock().expect("lock").remove(&4);
                // A game's window gone is dropped on one tick, the desktop taken on
                // the next.
                h.service.handle(Event::Foreground(None));
                h.service.handle(Event::Foreground(None));
            } else {
                h.service
                    .handle(Event::Foreground(Some(game("Game.exe", 4))));
            }
            let before = packets(&h.service);
            h.pump_until("2.5 seconds of it", |s| packets(s) >= before + 75);
        };
        captured(&mut h, desktop_first);
        captured(&mut h, !desktop_first);
        let saved = h.save_now();

        let newest = std::path::Path::new(&saved.path);
        let clips = newest.parent().and_then(std::path::Path::parent);
        let of = |name: &str| {
            clips
                .expect("clips")
                .join(name)
                .join("2026-11-20_15-03-22.mp4")
        };
        let (loudest, sources) = default_track(&of("Desktop"));
        assert!(loudest > 0.4, "the desktop's, {desktop_first}: {loudest}");
        assert_eq!(sources, ["game"], "the desktop's, {desktop_first}");
        let (loudest, sources) = default_track(&of("Game"));
        assert!(loudest > 0.4, "the game's, {desktop_first}: {loudest}");
        assert_eq!(sources, ["game", "discord.exe"], "{desktop_first}");
    }
}

impl Harness {
    /// Saves the default length now, and waits for the clip: a different one from
    /// the last saved.
    fn save_now(&mut self) -> glint_core::ipc::Saved {
        let now = self.now();
        self.save_at(now)
    }

    /// Save pressed at `at`, handled now; the clip it wrote.
    fn save_at(&mut self, at: Timestamp) -> glint_core::ipc::Saved {
        let before = self.service.status().last_save.map(|s| s.path);
        self.service.handle(Event::Hotkey {
            action: HotkeyAction::Save,
            at,
            focused: None,
        });
        self.pump_until("a new clip written", |s| {
            s.status().last_save.map(|l| l.path) != before
        });
        self.service.status().last_save.expect("saved")
    }
}

/// a save handled late still ends at its press. Save is pressed as One
/// ends; on the service clock, the save is handled 10 s later, after Two played. The
/// clip is One's, every frame of it, and nothing of Two's.
/// A picture is the game's own size, whatever a thumbnail is, and two in a second are
/// two files.
#[test]
fn a_screenshot_is_the_game_s_whole_picture() {
    let size = (1280, 720);
    let mut h = harness_on(
        None,
        |p| (p.size, p.display) = (size, Some(size)),
        |c| c.save.copy = true,
    );
    h.service
        .handle(Event::Foreground(Some(game("Aniimo.exe", 7))));
    h.pump_until("a frame", |s| !buffered(s).is_zero());
    let folder = h.platform.clips_root.join("Screenshots").join("Aniimo");
    for name in ["2026-11-20_15-03-22.png", "2026-11-20_15-03-22_2.png"] {
        let at = h.now();
        h.service.handle(Event::Hotkey {
            action: HotkeyAction::Screenshot,
            at,
            focused: None,
        });
        let file = folder.join(name);
        h.pump_while("the picture", |_| !file.exists());
        let picture = image::open(&file).expect("a picture");
        assert_eq!((picture.width(), picture.height()), size);
    }
    let files = std::fs::read_dir(&folder).expect("folder").count();
    assert_eq!(files, 2, "nothing beside them");
    assert!(h.platform.log().copied.is_empty(), "only clips are copied");
}

#[test]
fn a_save_handled_late_ends_at_its_press() {
    let clock = FakeClock::new();
    clock.set(Timestamp::from_nanos(10_000_000_000));
    let mut h = harness_with(Arc::new(clock.clone()), Some(60), |_| {}, |_| {});
    h.platform.alive.lock().expect("lock").extend([4, 5]);
    let packets = |s: &Service<SyntheticPlatform>| s.ring().lock().expect("lock").stats().packets;
    h.service
        .handle(Event::Foreground(Some(game("One.exe", 4))));
    h.pump_until("One's 60 frames", |s| packets(s) >= 60);
    h.platform.alive.lock().expect("lock").remove(&4);
    h.service.handle(Event::Foreground(None));
    h.pump_until("One dropped", |s| s.status().target.is_none());
    let pressed = h.now();

    clock.set(Timestamp::from_nanos(20_000_000_000));
    h.service
        .handle(Event::Foreground(Some(game("Two.exe", 5))));
    h.pump_until("Two's 60 frames", |s| packets(s) >= 120);
    let saved = h.save_at(pressed);

    let path = std::path::Path::new(&saved.path);
    assert!(
        path.parent().expect("folder").ends_with("Clips/One"),
        "{}",
        saved.path
    );
    assert_eq!(sidecar_of(path).video.frames, 60, "all of One");
    assert_eq!(decoded_frames(&saved.path), 60);
    assert!(
        !h.platform.clips_root.join("Clips").join("Two").exists(),
        "nothing of Two"
    );
}

/// The first frame time the buffer holds, and its frame size.
fn held(s: &Service<SyntheticPlatform>) -> (Option<Timestamp>, Option<(u32, u32)>) {
    let ring = s.ring().lock().expect("lock");
    let first = ring
        .snapshot(Duration::from_secs(3600))
        .map(|snap| snap.packets[0].time);
    (first, ring.held_size())
}

/// How many frames of the clip at `path` Glint's own reader and decoder give back
/// whole, at the clip's size.
fn decoded_frames(path: &str) -> usize {
    let bytes = std::fs::read(path).expect("clip");
    let file = mp4::read(&bytes).expect("the clip reads");
    let size = (file.track.width, file.track.height);
    let mut decoder = glint_encode::software::SoftwareDecoder::new(size.0, size.1);
    file.samples
        .iter()
        .filter(|s| {
            decoder
                .decode(glint_mux::nal::split_sample(file.sample_data(&bytes, s)))
                .expect("decodes")
                .is_some_and(|p| (p.width, p.height) == size)
        })
        .count()
}

/// A display and a window of the same size, which flaps by a row at `flaps`: a
/// 2560 by 1440 game window that is now and then 1439 rows, in small.
fn flapping(p: &mut glint_service::synthetic::SyntheticPlatform, flaps: Vec<u64>) {
    p.size = (256, 144);
    p.display = Some((256, 144));
    p.flaps = flaps;
}

/// a game window that loses and regains a row of pixels at random moments
/// never stops capture or empties the buffer. One start, the whole run held, a clip
/// of the full length whose every frame decodes, and the next clip beside it, never
/// over it.
#[test]
fn a_flapping_window_keeps_the_whole_buffer_and_saves_full_length() {
    let frames = 30 * 20;
    let flaps = glint_capture::synthetic::moments(0x0230, 40, frames);
    let mut h = harness_on(
        Some(frames),
        |p| flapping(p, flaps),
        |c| c.save.seconds = 15,
    );
    h.service
        .handle(Event::Foreground(Some(game("Flappy.exe", 7))));
    h.pump_until("the whole run buffered", |s| {
        state(s) == State::Idle && buffered(s) >= Duration::from_millis(19_999)
    });
    assert_eq!(h.platform.log().started, [7], "never restarted");
    assert!(
        !h.platform
            .log()
            .overlay
            .contains(&OverlayEvent::BufferReset)
    );
    let stats = h.service.ring().lock().expect("lock").stats();
    assert_eq!(stats.packets, 600, "every frame held");
    assert_eq!(held(&h.service).1, Some((256, 144)));

    let first = h.save_now();
    assert!(first.duration_ms >= 15_000, "{first:?}");
    assert!(first.frames >= 450, "{first:?}");
    assert_eq!(decoded_frames(&first.path), first.frames as usize);
    let kept = hash(std::path::Path::new(&first.path));

    // The game plays on, flapping again, and a second clip is saved in the same
    // second of the wall clock: it takes a name of its own.
    h.service
        .handle(Event::Foreground(Some(game("Flappy.exe", 7))));
    assert_eq!(state(&h.service), State::Armed);
    h.pump_until("the second run ended", |s| state(s) == State::Idle);
    let second = h.save_now();
    assert_ne!(second.path, first.path);
    assert_eq!(decoded_frames(&second.path), second.frames as usize);
    assert_eq!(
        hash(std::path::Path::new(&first.path)),
        kept,
        "the first clip is untouched"
    );
}

/// with no display to record against, a pipeline started again while the
/// window is a row short records the frame the buffer holds, so the buffer carries
/// on.
#[test]
fn without_a_display_a_restart_mid_flap_keeps_the_buffer() {
    let mut h = harness_on(
        Some(30 * 3),
        |p| {
            flapping(p, glint_capture::synthetic::moments(0x0230, 6, 90));
            p.display = None;
        },
        |_| {},
    );
    h.service
        .handle(Event::Foreground(Some(game("Game.exe", 9))));
    h.pump_until("buffered", |s| {
        state(s) == State::Idle && buffered(s) > Duration::ZERO
    });
    let before = held(&h.service);
    assert_eq!(before.1, Some((256, 144)));

    h.platform
        .windows
        .lock()
        .expect("lock")
        .insert(9, (256, 143));
    h.service
        .handle(Event::Foreground(Some(game("Game.exe", 9))));
    assert_eq!(state(&h.service), State::Armed);
    h.pump_until("the second run ended", |s| state(s) == State::Idle);
    assert_eq!(h.platform.log().started, [9, 9]);
    assert_eq!(held(&h.service), before, "the same buffer, the same frame");
    assert!(
        !h.platform
            .log()
            .overlay
            .contains(&OverlayEvent::BufferReset)
    );
}

/// A game captured by its display goes to a slower one: what is buffered goes on, at
/// the rate it was recorded at. Another game there is recorded as fast as it shows.
#[test]
fn a_game_that_goes_to_a_slower_display_keeps_the_buffer() {
    let mut h = harness(None, |c| {
        c.capture.mode = glint_core::config::CaptureMode::Monitor;
    });
    h.platform.alive.lock().expect("lock").extend([4, 5]);
    let hz = [(1, 60), (2, 15)];
    h.platform.refresh.lock().expect("lock").extend(hz);
    let on = |monitor, exe, pid| {
        Event::Foreground(Some(Window {
            monitor,
            ..game(exe, pid)
        }))
    };
    h.service.handle(on(1, "One.exe", 4));
    h.pump_until("a second of One", |s| buffered(s) >= Duration::from_secs(1));
    let (first, _) = held(&h.service);
    h.service.handle(on(2, "One.exe", 4));
    std::thread::sleep(Duration::from_millis(800));
    h.service.handle(on(2, "One.exe", 4));
    assert_eq!(h.platform.log().started, [4, 4], "it was followed");
    let encoding = |s: &Service<SyntheticPlatform>| s.status().encoder.map(|e| e.fps);
    h.pump_until("One on the other display", |s| encoding(s).is_some());
    assert_eq!(encoding(&h.service), Some(30));
    assert_eq!(held(&h.service).0, first, "the first frames are still held");
    let told = h.platform.log().overlay;
    assert!(!told.contains(&OverlayEvent::BufferReset), "{told:?}");

    h.platform.alive.lock().expect("lock").remove(&4);
    h.service.handle(Event::Foreground(None));
    h.service.handle(on(2, "Two.exe", 5));
    h.pump_until("Two recorded", |s| encoding(s).is_some());
    assert_eq!(encoding(&h.service), Some(15));
}

/// A game on a slow display closes with the desktop captured between games, and the
/// main display is a faster one: a stream of its rate would empty the buffer. A save a
/// second later still has the game.
#[test]
fn a_game_just_closed_is_saved_though_the_desktop_s_stream_is_another() {
    let mut h = harness(None, |c| {
        c.capture.desktop = true;
        c.save.seconds = 30;
    });
    h.platform.alive.lock().expect("lock").insert(4);
    // The main display is 0, the game's is 1.
    let hz = [(0, 144), (1, 15)];
    h.platform.refresh.lock().expect("lock").extend(hz);
    h.service
        .handle(Event::Foreground(Some(game("Game.exe", 4))));
    h.pump_until("a second of it", |s| buffered(s) >= Duration::from_secs(1));
    h.platform.alive.lock().expect("lock").remove(&4);
    for _ in 0..2 {
        let looked = h.now();
        h.service.handle(Event::Foreground(None));
        h.pump_while("a look later", |h| {
            h.now().saturating_since(looked) < Duration::from_millis(500)
        });
    }
    let saved = h.save_now();
    let folder = std::path::Path::new(&saved.path).parent().expect("folder");
    assert!(folder.ends_with("Clips/Game"), "{}", saved.path);
    assert!(saved.duration_ms >= 1000, "{saved:?}");
}

/// A game goes full screen by closing its window and opening another, with the desktop
/// captured between games: a save over that is one clip, the game's.
#[test]
fn a_save_over_a_game_s_new_window_is_one_clip() {
    use glint_service::pipeline::{PipelineError, PipelineEvent};
    let mut h = harness(None, |c| {
        c.capture.desktop = true;
        c.save.seconds = 30;
    });
    h.platform.alive.lock().expect("lock").insert(4);
    let packets = |s: &Service<SyntheticPlatform>| s.ring().lock().expect("lock").stats().packets;
    h.service
        .handle(Event::Foreground(Some(game("Game.exe", 4))));
    h.pump_until("a second of it", |s| packets(s) >= 30);
    let closed = PipelineEvent::Stopped(Err(PipelineError::TargetClosed));
    h.service.handle(Event::Pipeline(1, closed));
    let gone = h.now();
    h.pump_while("half a second without a window", |h| {
        h.now().saturating_since(gone) < Duration::from_millis(500)
    });
    h.service.handle(Event::Foreground(None));
    let window = Window {
        handle: 44,
        ..game("Game.exe", 4)
    };
    h.service.handle(Event::Foreground(Some(window)));
    let before = packets(&h.service);
    h.pump_until("a second more", |s| packets(s) >= before + 30);
    let saved = h.save_now();
    let clips = files_under(&h.platform.clips_root.join("Clips"));
    let videos: Vec<_> = clips
        .iter()
        .filter(|p| p.extension().is_some_and(|e| e == "mp4"))
        .collect();
    assert_eq!(videos, [std::path::Path::new(&saved.path)]);
    assert_eq!(h.platform.log().started, [4, 4]);
    let armed = h.cue_names().iter().filter(|c| *c == cue::ARMED).count();
    assert_eq!(armed, 1, "it never left");
}

/// The real clock, moved on by the time the PC was asleep.
#[derive(Default)]
struct SleepingClock {
    awake: SystemClock,
    asleep: FakeClock,
}

impl Clock for SleepingClock {
    fn now(&self) -> Timestamp {
        self.awake.now() + self.asleep.now().saturating_since(Timestamp::ZERO)
    }
}

/// The PC sleeps for a night with a game captured. Every track starts anew, and a
/// clip saved after waking has the game's sound, the mic's and their mix, each on the
/// same moments and as long as the picture.
#[test]
fn after_a_night_asleep_every_track_starts_anew_and_a_clip_has_its_sound() {
    let clock = Arc::new(SleepingClock::default());
    let mut h = harness_with(clock.clone(), None, |_| {}, |c| c.save.seconds = 2);
    h.platform.alive.lock().expect("lock").insert(4);
    h.service
        .handle(Event::Foreground(Some(game("Game.exe", 4))));
    h.pump_until("sound before", |s| buffered(s) > Duration::from_secs(1));
    let before = h.platform.log().audio.len();
    assert_eq!(before, 3);
    clock.asleep.advance(Duration::from_secs(8 * 3600));
    let woke = clock.now();
    // Four seconds awake: whole groups of pictures from after the sleep.
    h.pump_until("four seconds awake", |_| {
        clock.now().saturating_since(woke) > Duration::from_secs(4)
    });
    assert_eq!(h.platform.log().audio.len(), 2 * before);
    let saved = h.save_now();
    let bytes = std::fs::read(&saved.path).expect("clip");
    let file = mp4::read(&bytes).expect("parses");
    let seconds = saved.duration_ms as f64 / 1000.0;
    assert!((1.9..4.0).contains(&seconds), "{seconds} s");
    assert_eq!(file.audio.len(), 3);
    let clicks: Vec<Vec<u64>> = file
        .audio
        .iter()
        .map(|track| {
            let mut pcm = Vec::new();
            for s in &track.samples {
                pcm.extend_from_slice(file.sample_data(&bytes, s));
            }
            let frames = pcm.as_chunks::<4>().0;
            let long = (frames.len() as u64 - track.skip) as f64 / 48_000.0;
            assert!((long - seconds).abs() < 0.05, "{}: {long} s", track.name);
            frames
                .iter()
                .enumerate()
                .filter(|(_, f)| i16::from_le_bytes([f[0], f[1]]) > 10_000)
                .filter_map(|(i, _)| (i as u64).checked_sub(track.skip))
                .collect()
        })
        .collect();
    let first = *clicks[0].first().expect("a click");
    // One a second, to a millisecond, and on the same moments in every track.
    let near = |a: u64, b: u64| a.abs_diff(b) <= 48;
    for (track, clicks) in clicks.iter().enumerate() {
        let mut seconds: Vec<u64> = Vec::new();
        for at in clicks {
            if seconds.last().is_none_or(|last| !near(*last, *at)) {
                seconds.push(*at);
            }
        }
        assert!(seconds.len() >= 2, "{track}: {seconds:?}");
        assert!(seconds.windows(2).all(|w| near(w[1] - w[0], 48_000)));
        assert!(near(seconds[0], first), "{track}: {seconds:?}");
    }
}

/// Which apps run is asked only while something is captured: it takes a look at every
/// process. A game arming has its listed app's sound from that same tick, and an app
/// that closed while nothing was captured is not looked for where it was.
#[test]
fn the_running_apps_are_asked_for_only_while_capturing() {
    let discord = |pid| RunningApp {
        exe: "discord.exe".into(),
        pid,
        name: "Discord".into(),
    };
    let mut h = harness(None, |c| {
        c.audio.apps.push(glint_core::config::AppTrack {
            exe: "Discord.exe".into(),
            ..Default::default()
        });
    });
    let apps = Arc::clone(&h.platform.apps);
    *apps.lock().expect("lock") = vec![discord(70)];
    for _ in 0..5 {
        h.service.handle(Event::Foreground(None));
    }
    assert_eq!(h.platform.log().apps_asked, 0, "idle");
    let app = TrackKey::App("discord.exe".into());
    h.platform.alive.lock().expect("lock").insert(5);
    h.service
        .handle(Event::Foreground(Some(game("Game.exe", 5))));
    assert_eq!(h.platform.log().apps_asked, 1);
    assert!(h.platform.log().audio.contains(&app));
    assert_eq!(h.request(Request::Pause), Response::Done);
    h.service.handle(Event::Foreground(None));
    assert_eq!(h.platform.log().apps_asked, 1, "paused");
    // It closes meanwhile. Capture goes on without a track for what was there.
    apps.lock().expect("lock").clear();
    let before = h.platform.log().audio.len();
    assert_eq!(h.request(Request::Resume), Response::Done);
    h.service
        .handle(Event::Foreground(Some(game("Game.exe", 5))));
    assert!(!h.platform.log().audio[before..].contains(&app));
}

#[test]
fn a_failed_pipeline_restarts_and_keeps_its_buffer() {
    let mut h = harness(Some(30 * 3), |_| {});
    h.platform.alive.lock().expect("lock").insert(9);
    h.service
        .handle(Event::Foreground(Some(game("Game.exe", 9))));
    h.pump_until("buffered", |s| {
        state(s) == State::Idle && buffered(s) > Duration::ZERO
    });
    let before = buffered(&h.service);

    // Arm again with the next start failing.
    h.platform.fail_starts.store(1, Ordering::SeqCst);
    h.service
        .handle(Event::Foreground(Some(game("Game.exe", 9))));
    h.pump_until("recovering", |s| state(s) == State::Recovering);
    assert!(matches!(
        h.service.status().problems.as_slice(),
        [Problem::PipelineFailed(_)]
    ));
    assert!(
        buffered(&h.service) >= before,
        "a failure never drops the buffer"
    );
    h.pump_until("restarted after the retry delay", |s| {
        s.platform().log().started.len() == 3 && state(s) != State::Recovering
    });
    assert!(h.service.status().problems.is_empty());
}

#[test]
fn pause_keeps_the_buffer_saveable_and_resume_starts_over() {
    let mut h = harness(Some(1_000_000), |_| {});
    h.platform.alive.lock().expect("lock").insert(2);
    h.service
        .handle(Event::Foreground(Some(game("Game.exe", 2))));
    h.pump_until("some buffer", |s| buffered(s) >= Duration::from_secs(2));
    assert_eq!(h.request(Request::Pause), Response::Done);
    assert_eq!(state(&h.service), State::Paused);
    let paused = buffered(&h.service);
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(
        buffered(&h.service),
        paused,
        "nothing captured while paused"
    );
    // A focused game does not arm while paused.
    h.service
        .handle(Event::Foreground(Some(game("Other.exe", 3))));
    assert_eq!(state(&h.service), State::Paused);
    assert!(matches!(
        h.request(Request::Save { seconds: 1 }),
        Response::Saved(_)
    ));
    assert_eq!(h.request(Request::Resume), Response::Done);
    assert_eq!(state(&h.service), State::Armed);
    assert_eq!(h.service.status().target.expect("target").pid, 2);
    assert!(h.platform.log().tray.contains(&TrayState::Paused));
}

#[test]
fn the_service_starts_at_its_priority() {
    let h = harness(None, |c| c.system.priority = Priority::AboveNormal);
    assert_eq!(h.platform.log().priority, [Priority::AboveNormal]);
}

#[test]
fn hotkey_problems_and_cold_config_changes() {
    let mut h = harness(Some(1_000_000), |c| c.hotkeys.retarget = "Shift+Q".into());
    let status = h.service.status();
    assert!(
        status
            .problems
            .contains(&Problem::HotkeyInvalid(HotkeyAction::Retarget))
    );
    assert_eq!(status.hotkeys.iter().filter(|k| k.registered).count(), 4);

    h.service
        .handle(Event::Foreground(Some(game("Game.exe", 1))));
    h.pump_until("started", |s| s.status().encoder.is_some());
    let mut config = Config::default();
    config.encode.fps = 20; // cold: restarts the encoder
    config.hotkeys.retarget = "Alt+F11".into();
    h.service.handle(Event::Config(Ok(Box::new(config))));
    h.pump_until("restarted at 20 fps", |s| {
        s.status().encoder.is_some_and(|e| e.fps == 20)
    });
    assert_eq!(h.platform.log().started.len(), 2);
    assert!(h.service.status().problems.is_empty());
    h.service.handle(Event::Config(Err("bad toml".into())));
    assert_eq!(
        h.service.status().problems,
        [Problem::ConfigInvalid("bad toml".into())]
    );
}

#[test]
fn self_test_passes_over_the_memory_pipe() {
    let params = Params {
        size: (96, 64),
        fps: 30,
        buffered_s: 6,
        save_s: 4,
        long_s: 20,
    };
    let report = selftest::run_in_memory(params, wall());
    for check in &report.checks {
        println!(
            "{} {}: {}",
            if check.passed { "PASS" } else { "FAIL" },
            check.name,
            check.detail
        );
    }
    assert!(report.passed());
}

/// Through the shell: Studio's scene change reaches the compositor's stage at
/// once, with no restart, and is written to `profiles.toml`; the pipeline then
/// composites it on its next frame (glint-compose tests that step).
#[test]
fn a_profile_change_swaps_the_scene_without_a_restart() {
    use glint_core::profiles::{Profile, Profiles};
    use glint_core::schema::load;
    let mut h = harness(Some(1_000_000), |_| {});
    h.platform.alive.lock().expect("lock").insert(4);
    h.service
        .handle(Event::Foreground(Some(game("One.exe", 4))));
    h.pump_until("capturing", |s| s.status().encoder.is_some());
    let (_, sources) = h.service.stage().sources();
    assert_eq!(&*sources, Profile::default().sources());

    let mut moved = Profile::default();
    moved.sources_mut()[1].placement.anchor = glint_core::scene::Anchor::TopLeft;
    assert_eq!(
        h.request(Request::SetProfile(Box::new(moved.clone()))),
        Response::Done
    );
    let (_, sources) = h.service.stage().sources();
    assert_eq!(&*sources, moved.sources());
    assert_eq!(h.platform.log().started, [4], "no restart");
    let path = h.platform.clips_root.join("profiles.toml");
    let written = std::fs::read_to_string(path).expect("profiles.toml written");
    assert_eq!(
        load::<Profiles>(&written).expect("loads").value.default,
        moved
    );
    let Response::Profiles(profiles) = h.request(Request::Profiles) else {
        panic!("profiles");
    };
    assert_eq!(profiles.default, moved);
}

/// A layout that could not be written is not kept as if it were: the app hears that it
/// failed, and what was there before is what is recorded and told.
#[test]
fn a_layout_that_cannot_be_written_is_taken_back() {
    use glint_core::profiles::{Profile, Profiles};
    let mut h = harness(Some(1_000_000), |_| {});
    // Nothing can be put in the file's place.
    let path = h.platform.clips_root.join("profiles.toml");
    std::fs::create_dir_all(&path).expect("a folder there");
    h.platform.alive.lock().expect("lock").insert(4);
    h.service
        .handle(Event::Foreground(Some(game("One.exe", 4))));
    h.pump_until("capturing", |s| s.status().encoder.is_some());
    let told = |h: &mut Harness| h.request(Request::Profiles);
    let before = told(&mut h);
    assert!(matches!(before, Response::Profiles(_)));
    let mut moved = Profile::default();
    moved.sources_mut()[1].placement.anchor = glint_core::scene::Anchor::TopLeft;
    let answer = h.request(Request::SetProfile(Box::new(moved.clone())));
    assert!(matches!(answer, Response::Failed(_)), "{answer:?}");
    assert_eq!(told(&mut h), before);
    let (_, sources) = h.service.stage().sources();
    assert_eq!(&*sources, Profile::default().sources());
    // The place is free again: the next is kept, with nothing of the one refused.
    std::fs::remove_dir(&path).expect("gone");
    let mut turned = Profile::default();
    turned.sources_mut()[1].opacity = 0.5;
    let answer = h.request(Request::SetProfile(Box::new(turned.clone())));
    assert_eq!(answer, Response::Done);
    let text = std::fs::read_to_string(&path).expect("written");
    let written = glint_core::schema::load::<Profiles>(&text).expect("loads");
    assert_eq!(written.value.default, turned);
}

/// the config's height sizes a game whose profile sets none, keeping its
/// aspect.
#[test]
fn the_config_s_height_sizes_the_recording() {
    let mut h = harness(None, |c| c.encode.height = 144);
    h.platform.alive.lock().expect("lock").insert(4);
    h.service
        .handle(Event::Foreground(Some(game("One.exe", 4))));
    h.pump_until("capturing", |s| s.status().encoder.is_some());
    let encoder = h.service.status().encoder.expect("encoding");
    assert_eq!((encoder.width, encoder.height), (192, 144));
}

/// Studio's preview: the game's frame without the scene, fitted to the size asked.
#[test]
fn a_preview_returns_the_game_frame_fitted() {
    let mut h = harness(None, |_| {});
    h.platform.alive.lock().expect("lock").insert(4);
    h.service
        .handle(Event::Foreground(Some(game("One.exe", 4))));
    h.pump_until("capturing", |s| s.status().encoder.is_some());
    let Response::Preview(preview) = h.request(Request::Preview {
        width: 32,
        height: 32,
    }) else {
        panic!("preview");
    };
    let game = preview.game.expect("a game frame");
    assert_eq!((game.width, game.height), (32, 24));
    assert_eq!(game.bgra.len(), 32 * 24 * 4);
    assert!(preview.webcam.is_none(), "the camera is off");
}

/// A hash of the file at `path`.
fn hash(path: &std::path::Path) -> u64 {
    use std::hash::{Hash, Hasher};
    let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut hasher);
    hasher.finish()
}

impl Harness {
    /// The library once it holds `n` entries.
    fn library_with(&mut self, n: usize) -> glint_core::library::Index {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if let Response::Library(index) = self.request(Request::Library)
                && index.entries.len() == n
            {
                return *index;
            }
            assert!(Instant::now() < deadline, "the library never held {n}");
            if let Ok(event) = self.rx.recv_timeout(Duration::from_millis(20)) {
                self.service.handle(event);
            }
        }
    }
}

/// A 5 s game played to its end, and one clip of it saved.
fn one_clip() -> Harness {
    one_clip_on(|_| {})
}

/// The same on a platform `on` changes first.
fn one_clip_on(on: impl FnOnce(&mut SyntheticPlatform)) -> Harness {
    let mut h = harness_on(Some(30 * 5), on, |_| {});
    h.service
        .handle(Event::Foreground(Some(game("Aniimo.exe", 7))));
    h.pump_until("buffered and the game ended", |s| {
        buffered(s) >= Duration::from_millis(4999) && state(s) == State::Idle
    });
    let at = h.now();
    h.service.handle(Event::Hotkey {
        action: HotkeyAction::Save,
        at,
        focused: None,
    });
    h.pump_until("a clip written", |s| s.status().last_save.is_some());
    h
}

#[test]
fn library_operations_never_touch_a_clip_and_a_lost_index_loses_nothing() {
    use glint_core::library::{ClipEdit, Index};
    let mut h = one_clip();
    let index = h.library_with(1);
    let id = index.entries[0].id.clone();
    assert_eq!(id, "Clips/Aniimo/2026-11-20_15-03-22.mp4");
    let root = h.platform.clips_root.clone();
    let folder = root.join("Clips").join("Aniimo");
    let originals =
        ["mp4", "peaks", "thumb.png"].map(|ext| folder.join(format!("2026-11-20_15-03-22.{ext}")));
    let before: Vec<u64> = originals.iter().map(|p| hash(p)).collect();
    let untouched = |what: &str| {
        let now: Vec<u64> = originals.iter().map(|p| hash(p)).collect();
        assert_eq!(now, before, "{what} changed a clip's files");
    };

    // Name, star and tags: the sidecar only.
    for edit in [
        ClipEdit::Title("first clutch".into()),
        ClipEdit::Favorite(true),
        ClipEdit::Tags(vec!["ranked".into()]),
    ] {
        let response = h.request(Request::EditClip {
            id: id.clone(),
            edit,
        });
        assert_eq!(response, Response::Done);
        untouched("an edit");
    }
    let entry = h.library_with(1).entries[0].clone();
    assert_eq!(
        (entry.title.as_str(), entry.favorite, entry.tags.as_slice()),
        ("first clutch", true, ["ranked".to_owned()].as_slice())
    );

    // Delete, then undo: nothing on disk ever moved.
    assert_eq!(h.request(Request::DeleteClip(id.clone())), Response::Done);
    assert!(h.library_with(0).entries.is_empty());
    untouched("a delete within its undo time");
    assert_eq!(h.request(Request::UndoDelete(id.clone())), Response::Done);
    assert_eq!(h.library_with(1).entries[0].title, "first clutch");
    untouched("an undo");

    // The index cache gone: a fresh read of the disk gives the same library.
    let cache = root.join("library.json");
    let deadline = Instant::now() + Duration::from_secs(5);
    while !cache.exists() {
        assert!(
            Instant::now() < deadline,
            "the index cache was never written"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    std::fs::remove_file(&cache).expect("cache deleted");
    let rebuilt = glint_service::library::scan(&root, &Index::default()).expect("read");
    assert!(
        rebuilt.entries.iter().all(|e| e.bytes > 0),
        "sizes measured"
    );
    // What was measured on disk differs by the sidecar's own edits since.
    let strip = |mut e: glint_core::library::Entry| {
        e.stamp = None;
        e.bytes = 0;
        e
    };
    assert_eq!(
        rebuilt.entries.into_iter().map(strip).collect::<Vec<_>>(),
        h.library_with(1)
            .entries
            .into_iter()
            .map(strip)
            .collect::<Vec<_>>(),
        "deleting the index loses nothing"
    );
    untouched("a rebuild");

    // Delete for good: once the undo time is over, the files go to the Recycle Bin
    // whole, byte for byte.
    assert_eq!(h.request(Request::DeleteClip(id.clone())), Response::Done);
    h.service.handle(Event::UndoOver(id));
    h.recycled(|_| {});
    let bin = &h.platform.recycle_bin;
    let recycled: Vec<u64> = ["mp4", "peaks", "thumb.png"]
        .iter()
        .map(|ext| hash(&bin.join(format!("2026-11-20_15-03-22.{ext}"))))
        .collect();
    assert_eq!(recycled, before);
    assert!(bin.join("2026-11-20_15-03-22.glint.json").exists());
    assert!(!originals[0].exists());
    assert!(h.library_with(0).entries.is_empty());
}

/// The clips' drive is unplugged, or their share gone for a moment, and a card is
/// clicked: the library keeps its clips, there when the drive is back.
#[cfg(windows)]
#[test]
fn a_click_while_the_clips_drive_is_away_empties_nothing() {
    let mut h = one_clip_on(|p| p.clips_root = p.clips_root.join("drive").join("Glint"));
    let id = h.library_with(1).entries[0].id.clone();
    let drive = h.platform.clips_root.parent().expect("drive").to_path_buf();
    let away = drive.with_file_name("unplugged");
    // The library's own cache may still be on its way into it.
    let deadline = Instant::now() + Duration::from_secs(20);
    while std::fs::rename(&drive, &away).is_err() {
        assert!(Instant::now() < deadline, "the drive is never let go");
        std::thread::sleep(Duration::from_millis(10));
    }
    let viewed = glint_core::library::ClipEdit::Viewed(5);
    let edit = Request::EditClip {
        id: id.clone(),
        edit: viewed,
    };
    assert!(matches!(h.request(edit), Response::Failed(_)));
    h.scanned();
    std::fs::rename(&away, &drive).expect("plugged in");
    let Response::Library(index) = h.request(Request::Library) else {
        panic!("no library");
    };
    assert!(index.get(&id).is_some(), "the clip went with its drive");
}

/// Glint starts with the clips' drive away: the library is the one it knew, and the
/// real one by itself once the drive is there.
#[cfg(windows)]
#[test]
fn a_service_started_with_its_drive_away_shows_the_library_it_knew() {
    use glint_core::library::{Entry, Index};
    let drive = tempfile::tempdir().expect("temp dir");
    let away = drive.path().join("away");
    let root = away.join("Glint");
    let known = |dir: &std::path::Path| {
        let mut index = Index::new(&root.to_string_lossy());
        index.entries = vec![Entry {
            id: "Clips/One/a.mp4".into(),
            ..Entry::default()
        }];
        let text = serde_json::to_vec(&index).expect("text");
        std::fs::write(dir.join("library.json"), text).expect("written");
    };
    let mut h = harness_on(
        None,
        |p| known(&p.clips_root),
        |c| c.clips.folder = root.to_string_lossy().into_owned(),
    );
    let Response::Library(index) = h.request(Request::Library) else {
        panic!("no library");
    };
    assert!(index.get("Clips/One/a.mp4").is_some(), "{index:?}");
    h.scanned();
    let folder = root.join("Clips").join("One");
    std::fs::create_dir_all(&folder).expect("plugged in");
    std::fs::write(folder.join("b.mp4"), b"clip").expect("clip");
    // Nobody asks: the service's own timer reads it.
    let revision = h.service.status().library_revision;
    h.pump_until("the library is read", |s| {
        s.status().library_revision != revision
    });
    let index = h.library_with(1);
    assert!(index.get("Clips/One/b.mp4").is_some(), "{index:?}");
}

/// The names in `folder` of the files of the clip named `stem`, sorted.
fn files_named(folder: &std::path::Path, stem: &str) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .expect("folder")
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with(stem))
        .collect();
    names.sort();
    names
}

/// a companion held open is left by the delete and taken when it is sent
/// again, so the clip reaches the Recycle Bin whole. Meanwhile what it left is no
/// clip.
#[test]
fn a_clip_held_open_in_part_still_reaches_the_recycle_bin_whole() {
    let mut h = one_clip();
    let id = h.library_with(1).entries[0].id.clone();
    let folder = h.platform.clips_root.join("Clips").join("Aniimo");
    let stem = "2026-11-20_15-03-22";
    let before = files_named(&folder, stem);
    assert_eq!(
        before.len(),
        4,
        "video, sidecar, peaks, thumbnail: {before:?}"
    );
    let peaks = folder.join(format!("{stem}.peaks"));
    h.platform.in_use.lock().expect("lock").insert(peaks);

    assert_eq!(h.request(Request::DeleteClip(id.clone())), Response::Done);
    h.service.handle(Event::UndoOver(id.clone()));
    h.recycled(|_| {});
    assert_eq!(
        files_named(&folder, stem),
        [format!("{stem}.peaks"), format!("{stem}.thumb.png")],
        "the video went first; the rest stopped at the file in use"
    );
    assert!(h.library_with(0).entries.is_empty());

    h.platform.in_use.lock().expect("lock").clear();
    h.service.handle(Event::RecycleRest(id));
    h.recycled(|_| {});
    assert!(files_named(&folder, stem).is_empty());
    assert_eq!(files_named(&h.platform.recycle_bin, stem), before);
}

/// clips go to the Recycle Bin off the control thread. While a slow
/// Recycle Bin takes a deleted clip, a save pressed meanwhile is cut and written at
/// once; the deleted clip still goes whole, and the scan the save started, which
/// still found its files, never shows it again.
#[test]
fn a_save_never_waits_on_the_recycle_bin() {
    let mut h = one_clip();
    let id = h.library_with(1).entries[0].id.clone();
    let folder = h.platform.clips_root.join("Clips").join("Aniimo");
    let stem = "2026-11-20_15-03-22";
    let video = folder.join(format!("{stem}.mp4"));
    let files = files_named(&folder, stem);
    *h.platform.recycle_takes.lock().expect("lock") = Duration::from_secs(2);
    assert_eq!(h.request(Request::DeleteClip(id.clone())), Response::Done);

    let started = Instant::now();
    h.service.handle(Event::UndoOver(id.clone()));
    let held = started.elapsed();
    assert!(
        held < Duration::from_millis(500),
        "the control loop waited {held:?} on the Recycle Bin"
    );
    let saved = h.save_now();
    assert!(
        video.exists(),
        "the save was written while the Recycle Bin still worked"
    );

    h.recycled(|h| {
        let Response::Library(index) = h.request(Request::Library) else {
            panic!("the library");
        };
        assert!(index.get(&id).is_none(), "the deleted clip showed again");
    });
    assert!(!video.exists());
    assert_eq!(files_named(&h.platform.recycle_bin, stem), files);
    let index = h.library_with(1);
    assert!(
        saved
            .path
            .replace('\\', "/")
            .ends_with(&index.entries[0].id),
        "{} is the only clip",
        saved.path
    );
}

/// An export that panics ends as failed, so the next one starts.
#[test]
fn an_export_that_panics_ends_as_failed() {
    use glint_core::ipc::ExportState;
    let mut h = one_clip();
    let id = h.library_with(1).entries[0].id.clone();
    let edits = glint_core::edits::EditList::new("a.mp4", 1_000_000, 1);
    h.platform.broken_exports.store(1, Ordering::SeqCst);
    let order = Request::Export {
        id: id.clone(),
        edits: Box::new(edits.clone()),
    };
    assert_eq!(h.request(order), Response::Done);
    let state = |h: &Harness| h.service.status().export.expect("an export").state;
    h.pump_while("the export to end", |h| {
        matches!(state(h), ExportState::Running(_))
    });
    let ended = state(&h);
    assert!(
        matches!(&ended, ExportState::Failed(Failure::Io(why)) if why.contains("injected")),
        "{ended:?}"
    );
    export(&mut h, &id, &edits);
}

/// A clip deleted while it is exported still gives its export its game, its date
/// and its waveform.
#[test]
fn an_export_keeps_what_its_clip_said_though_the_clip_goes_meanwhile() {
    use glint_core::ipc::ExportState;
    use glint_service::logic::exports::ExportOrder;
    use glint_service::service::Platform;
    let mut h = one_clip();
    let clip = h.library_with(1).entries[0].clone();
    let root = h.platform.clips_root.clone();
    let video = root.join(&clip.id);
    let order = ExportOrder {
        job: 1,
        root: root.clone(),
        id: clip.id.clone(),
        edits: glint_core::edits::EditList::new("a.mp4", 1_000_000, 1),
        audio_bitrate: 192_000,
        encoder: glint_core::config::EncoderChoice::Auto,
        share: None,
    };
    let state = h.platform.exporter()(&order, &mut |_, _| {
        let _ = std::fs::remove_file(video.with_extension("glint.json"));
        let _ = std::fs::remove_file(video.with_extension("peaks"));
        true
    });
    let ExportState::Done(id) = state else {
        panic!("{state:?}");
    };
    assert!(
        !video.with_extension("glint.json").exists(),
        "gone meanwhile"
    );
    let made = std::fs::read_to_string(root.join(id).with_extension("glint.json"));
    let made = load::<Sidecar>(&made.expect("sidecar"))
        .expect("loads")
        .value;
    assert_eq!(made.game.exe, clip.exe);
    assert_eq!(made.started_unix_ms, clip.started_unix_ms);
    assert!(made.peaks.is_some(), "its waveform");
}

/// A clock that panics once, when a save first reads it.
struct Faulty {
    clock: SystemClock,
    broken: AtomicBool,
}

impl Clock for Faulty {
    fn now(&self) -> Timestamp {
        let saver = std::thread::current().name() == Some("glint-saver");
        assert!(
            !(saver && self.broken.swap(false, Ordering::SeqCst)),
            "injected panic"
        );
        self.clock.now()
    }
}

/// A save that panics is told as failed, and the next one is written.
#[test]
fn a_save_that_panics_is_told_as_failed() {
    let clock = Arc::new(Faulty {
        clock: SystemClock::new(),
        broken: AtomicBool::new(true),
    });
    let mut h = harness_with(clock, Some(30 * 5), |_| {}, |_| {});
    h.service
        .handle(Event::Foreground(Some(game("Aniimo.exe", 7))));
    h.pump_until("buffered and the game ended", |s| {
        buffered(s) >= Duration::from_millis(4999) && state(s) == State::Idle
    });
    let failed = h.request(Request::Save { seconds: 0 });
    assert!(matches!(failed, Response::Failed(_)), "{failed:?}");
    let saved = h.request(Request::Save { seconds: 0 });
    assert!(matches!(saved, Response::Saved(_)), "{saved:?}");
}

/// A control loop that ends without its shutdown (a panic unwinding it) still
/// writes the clips already asked for.
#[test]
fn a_clip_asked_for_is_written_however_the_service_ends() {
    let mut h = harness(Some(30 * 5), |_| {});
    h.service
        .handle(Event::Foreground(Some(game("Aniimo.exe", 7))));
    h.pump_until("buffered and the game ended", |s| {
        buffered(s) >= Duration::from_millis(4999) && state(s) == State::Idle
    });
    let at = h.now();
    h.service.handle(Event::Hotkey {
        action: HotkeyAction::Save,
        at,
        focused: None,
    });
    let folder = h.platform.clips_root.join("Clips").join("Aniimo");
    drop(h.service);
    assert!(folder.join("2026-11-20_15-03-22.glint.json").exists());
}

/// The clips may be on a drive that sleeps or a share that went away: asking it for
/// its free space never holds up the control loop, and is asked once at a time.
#[test]
fn the_control_loop_never_waits_on_the_clip_drive_for_its_free_space() {
    let mut h = harness(None, |_| {});
    *h.platform.drive_takes.lock().expect("lock") = Duration::from_secs(2);
    h.platform.disk_free.store(1 << 30, Ordering::SeqCst);
    let started = Instant::now();
    for _ in 0..40 {
        h.service.handle(Event::Foreground(None));
    }
    let held = started.elapsed();
    assert!(held < Duration::from_millis(500), "waited {held:?}");
    let warned = |h: &Harness| {
        let events = h.platform.log().overlay;
        events
            .iter()
            .any(|e| matches!(e, OverlayEvent::LowDisk { .. }))
    };
    h.pump_while("low disk", |h| !warned(h));
    assert_eq!(h.platform.log().drive_asked, 1, "one ask at a time");
    for _ in 0..20 {
        h.service.handle(Event::Foreground(None));
    }
    h.pump_while("asked again", |h| h.platform.log().drive_asked < 2);
}

/// A clip's star, its edit list and the clip folder are written off the control
/// loop: handling the request only sends it on, and the answer follows the file.
#[test]
fn the_control_loop_never_writes_beside_a_clip() {
    let mut h = one_clip();
    let id = h.library_with(1).entries[0].id.clone();
    let video = h.platform.clips_root.join(&id);
    let sidecar = video.with_extension("glint.json");
    let before = std::fs::read(&sidecar).expect("sidecar");
    let edits = Box::new(glint_core::edits::EditList::new("a.mp4", 1_000_000, 1));
    let star = glint_core::library::ClipEdit::Favorite(true);
    for request in [
        Request::EditClip {
            id: id.clone(),
            edit: star,
        },
        Request::SaveEdits { id, edits },
    ] {
        let (tx, rx) = mpsc::channel();
        h.service.handle(Event::Request(request, tx));
        assert!(rx.try_recv().is_err(), "answered on the control loop");
        h.pump_while("the answer", |_| rx.try_recv() != Ok(Response::Done));
    }
    assert_ne!(std::fs::read(&sidecar).expect("sidecar"), before);
    assert!(video.with_extension("edit.json").exists());

    let opened = |h: &Harness| h.platform.log().opened.len();
    h.service.handle(Event::Tray(TrayCommand::OpenClips));
    assert_eq!(opened(&h), 0, "the folder is made first");
    h.pump_while("the folder", |h| opened(h) == 0);
}

/// What was asked of a clip is written before the service ends.
#[test]
fn an_edit_asked_for_is_written_before_the_service_ends() {
    let mut h = one_clip();
    let entry = h.library_with(1).entries[0].clone();
    let sidecar = h
        .platform
        .clips_root
        .join(&entry.id)
        .with_extension("glint.json");
    for n in 0..20 {
        let (tx, _rx) = mpsc::channel();
        let edit = glint_core::library::ClipEdit::Title(format!("take {n}"));
        let id = entry.id.clone();
        h.service
            .handle(Event::Request(Request::EditClip { id, edit }, tx));
    }
    h.service.shutdown();
    let text = std::fs::read_to_string(&sidecar).expect("sidecar");
    assert_eq!(
        load::<Sidecar>(&text).expect("loads").value.title,
        "take 19"
    );
}

/// a new clip never takes a name whose edit list an earlier clip left
/// behind, and that file stays as it was.
#[test]
fn a_new_clip_never_adopts_an_edit_list_left_behind() {
    let mut h = harness(Some(30 * 5), |_| {});
    let folder = h.platform.clips_root.join("Clips").join("Aniimo");
    std::fs::create_dir_all(&folder).expect("folder");
    let stale = folder.join("2026-11-20_15-03-22.edit.json");
    std::fs::write(&stale, b"an earlier clip's").expect("written");
    h.service
        .handle(Event::Foreground(Some(game("Aniimo.exe", 7))));
    h.pump_until("buffered and the game ended", |s| {
        buffered(s) >= Duration::from_millis(4999) && state(s) == State::Idle
    });
    let saved = h.save_now();
    assert!(
        saved.path.ends_with("2026-11-20_15-03-22_2.mp4"),
        "{}",
        saved.path
    );
    assert_eq!(std::fs::read(&stale).expect("kept"), b"an earlier clip's");
}

/// Exports clip `id` as `edits` and waits for it; the export's library id.
fn export(h: &mut Harness, id: &str, edits: &glint_core::edits::EditList) -> String {
    use glint_core::ipc::ExportState;
    let started = h.request(Request::Export {
        id: id.to_owned(),
        edits: Box::new(edits.clone()),
    });
    assert_eq!(started, Response::Done);
    h.pump_until("the export ended", |s| {
        s.status()
            .export
            .is_some_and(|e| !matches!(e.state, ExportState::Running(_)))
    });
    match h.service.status().export.expect("export status").state {
        ExportState::Done(made) => made,
        other @ (ExportState::Running(_) | ExportState::Failed(_) | ExportState::Cancelled) => {
            panic!("the export did not finish: {other:?}")
        }
    }
}

/// Shares clip `id` as `edits` with the first preset capped at `(size_mb, max_seconds)`,
/// in `shape`, and waits for it.
fn share_as(
    h: &mut Harness,
    id: &str,
    edits: &glint_core::edits::EditList,
    (size_mb, max_seconds): (f64, f64),
    shape: glint_core::presets::Shape,
) -> glint_core::ipc::ExportState {
    use glint_core::ipc::ExportState;
    let presets = glint_core::presets::Presets::default();
    let mut preset = presets.presets[0].clone();
    (preset.size_mb, preset.max_seconds) = (size_mb, max_seconds);
    preset.shape = shape;
    let started = h.request(Request::Share {
        id: id.to_owned(),
        edits: Box::new(edits.clone()),
        preset: Box::new(preset),
        ladder: Box::new(presets.ladder),
    });
    assert_eq!(started, Response::Done);
    h.pump_until("the share ended", |s| {
        s.status()
            .export
            .is_some_and(|e| !matches!(e.state, ExportState::Running(_)))
    });
    let status = h.service.status().export.expect("share status");
    assert_eq!(status.preset, "Discord");
    status.state
}

/// The first export of clip `id` in `out`: two seconds at 30 fps, its sidecar naming
/// the clip and the marker on the export's timeline, its thumbnail and peaks beside it.
fn assert_first_export(out: &std::path::Path, stem: &str, id: &str) {
    let video = std::fs::read(out.join(format!("{stem}-edit.mp4"))).expect("export");
    let made = mp4::read(&video).expect("the export reads");
    assert_eq!(made.samples.len(), 60, "two seconds at 30 fps");
    let side = std::fs::read_to_string(out.join(format!("{stem}-edit.glint.json")))
        .expect("export sidecar");
    let side = load::<Sidecar>(&side).expect("sidecar reads").value;
    assert_eq!(side.source.as_deref(), Some(id));
    assert_eq!(
        side.markers,
        vec![1000],
        "the marker on the export's timeline"
    );
    assert!(out.join(format!("{stem}-edit.thumb.png")).exists());
    assert!(out.join(format!("{stem}-edit.peaks")).exists());
}

/// Half a second into the titled export (the clip's 2 s), the words are drawn in
/// white over the frame, in the lower third.
fn assert_title_drawn(titled: &[u8], source: &[u8]) {
    let picture = |bytes: &[u8], k: usize| {
        let file = mp4::read(bytes).expect("reads");
        let mut decoder =
            glint_encode::software::SoftwareDecoder::new(file.track.width, file.track.height);
        let mut last = None;
        for s in &file.samples[..=k] {
            last = decoder
                .decode(glint_mux::nal::split_sample(file.sample_data(bytes, s)))
                .expect("decodes");
        }
        last.expect("a picture")
    };
    let (with, without) = (picture(titled, 15), picture(source, 60));
    let (w, h) = (with.width, with.height);
    let lit = |p: &glint_core::media::Bgra| {
        let mut n = 0;
        for y in (h * 3 / 4)..(h * 9 / 10) {
            for x in (w * 2 / 5)..(w * 3 / 5) {
                n += usize::from(p.pixel(x, y)[1] > 200);
            }
        }
        n
    };
    let differ: u64 = with
        .data
        .iter()
        .zip(without.data.iter())
        .map(|(a, b)| u64::from(a.abs_diff(*b)))
        .sum();
    assert!(
        lit(&with) > lit(&without) + 20,
        "{} vs {} at {w}x{h}, differing by {differ}",
        lit(&with),
        lit(&without)
    );
}

#[test]
fn edits_and_exports_never_touch_the_clip() {
    use glint_core::edits::{EditList, Piece, file_name};
    use glint_core::ipc::ExportState;
    use glint_core::presets::Shape;
    let mut h = one_clip();
    let id = h.library_with(1).entries[0].id.clone();
    let root = h.platform.clips_root.clone();
    let folder = root.join("Clips").join("Aniimo");
    let stem = "2026-11-20_15-03-22";
    let originals =
        ["mp4", "peaks", "thumb.png", "glint.json"].map(|ext| folder.join(format!("{stem}.{ext}")));
    let before: Vec<u64> = originals.iter().map(|p| hash(p)).collect();
    let clip = mp4::read(&std::fs::read(&originals[0]).expect("clip")).expect("clip reads");

    // The edit list lands beside the clip; the clip stays as it was.
    let mut edits = EditList::new(&id, clip.duration_ms * 1000, clip.audio.len());
    edits.pieces = vec![Piece {
        gap_us: 0,
        from_us: 1_000_000,
        to_us: 3_000_000,
        ..Default::default()
    }];
    edits.markers = vec![2_000_000];
    let saved = h.request(Request::SaveEdits {
        id: id.clone(),
        edits: Box::new(edits.clone()),
    });
    assert_eq!(saved, Response::Done);
    let text = std::fs::read_to_string(folder.join(file_name(stem))).expect("edit list");
    assert_eq!(load::<EditList>(&text).expect("reads").value, edits);
    let refused = h.request(Request::SaveEdits {
        id: "Clips/Aniimo/../../elsewhere.mp4".into(),
        edits: Box::new(edits.clone()),
    });
    assert!(matches!(refused, Response::Failed(Failure::Io(_))));

    // An export lands in Exports with its companions, and joins the library.
    let first = export(&mut h, &id, &edits);
    assert_eq!(first, format!("Exports/Aniimo/{stem}-edit.mp4"));
    let out = root.join("Exports").join("Aniimo");
    assert_first_export(&out, stem, &id);
    let library = h.library_with(2);
    assert!(library.get(&first).is_some());

    // A second export of the same clip takes the next name. Its title
    // is drawn in white over its frames, in the lower third.
    edits.pieces[0].from_us = 1_500_000;
    edits.titles = vec![glint_core::edits::Title {
        words: "GG".into(),
        from_us: 200_000,
        to_us: 800_000,
        // The largest: this clip is only 128 px tall.
        size: glint_core::edits::TITLE_SIZES[4],
        ..Default::default()
    }];
    let second = export(&mut h, &id, &edits);
    assert_eq!(second, format!("Exports/Aniimo/{stem}-edit-2.mp4"));
    h.library_with(3);
    let titled = std::fs::read(out.join(format!("{stem}-edit-2.mp4"))).expect("export");
    let source = std::fs::read(&originals[0]).expect("clip");
    assert_title_drawn(&titled, &source);
    edits.titles.clear();

    // A share is named for its preset, fits its cap and carries one sound track.
    edits.pieces[0].from_us = 1_000_000;
    let share = |h: &mut Harness, size_mb: f64, max_seconds: f64| {
        share_as(h, &id, &edits, (size_mb, max_seconds), Shape::Source)
    };
    let shared = share(&mut h, 5.0, 0.0);
    assert_eq!(
        shared,
        ExportState::Done(format!("Exports/Aniimo/{stem}-discord.mp4"))
    );
    let bytes = std::fs::read(out.join(format!("{stem}-discord.mp4"))).expect("share");
    assert!(bytes.len() <= 5_000_000, "{} bytes", bytes.len());
    let made = mp4::read(&bytes).expect("the share reads");
    assert_eq!(made.samples.len(), 60, "two seconds at 30 fps");
    assert_eq!(made.audio.len(), 1, "every track mixed into one");
    assert!(out.join(format!("{stem}-discord.glint.json")).exists());
    h.library_with(4);
    // Too long, too small a cap, and a cap the ladder cannot meet (the synthetic
    // sound is raw PCM, far over what the preset counts on): refused, nothing
    // written.
    assert_eq!(
        share(&mut h, 5.0, 1.0),
        ExportState::Failed(Failure::TooLong)
    );
    assert_eq!(
        share(&mut h, 0.05, 0.0),
        ExportState::Failed(Failure::WontFit)
    );
    assert_eq!(
        share(&mut h, 0.1, 0.0),
        ExportState::Failed(Failure::WontFit)
    );
    assert!(!out.join(format!("{stem}-discord-2.mp4")).exists());

    // Nothing of the clip changed, and nothing was left half-written.
    let now: Vec<u64> = originals.iter().map(|p| hash(p)).collect();
    assert_eq!(now, before, "an export changed the clip's files");
    let leftovers: Vec<_> = std::fs::read_dir(&out)
        .expect("exports")
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
        .collect();
    assert!(leftovers.is_empty(), "temporary files left: {leftovers:?}");

    // Only clips in the library export.
    let refused = h.request(Request::Export {
        id: "Clips/Aniimo/missing.mp4".into(),
        edits: Box::new(edits),
    });
    assert!(matches!(refused, Response::Failed(Failure::Io(_))));
}

/// A clip stretched to 16:9 is shared as that picture: a preset's shape is cut from it,
/// not from the clip with its bars.
#[test]
fn a_stretched_clip_is_shared_in_the_shape_asked_for() {
    use glint_core::edits::{EditList, Fill, Stretch};
    use glint_core::ipc::ExportState;
    use glint_core::presets::Shape;
    let mut h = one_clip();
    let entry = h.library_with(1).entries[0].clone();
    let root = h.platform.clips_root.clone();
    let mut edits = EditList::new(&entry.id, 1_000_000, entry.tracks.len());
    let size = (entry.width, entry.height);
    assert!(edits.set_stretch(Stretch::over((0.125, 0.0), size, Fill::WIDE)));
    for (shape, want) in [
        (Shape::Source, 16.0 / 9.0),
        (Shape::Wide, 16.0 / 9.0),
        (Shape::Tall, 9.0 / 16.0),
        (Shape::Square, 1.0),
    ] {
        let done = share_as(&mut h, &entry.id, &edits, (5.0, 0.0), shape);
        let ExportState::Done(made) = done else {
            panic!("{shape:?}: {done:?}");
        };
        let made = mp4::read(&std::fs::read(root.join(made)).expect("share")).expect("reads");
        let (w, h) = (made.track.width, made.track.height);
        let ratio = f64::from(w) / f64::from(h);
        assert!((ratio / want - 1.0).abs() < 0.03, "{shape:?}: {w}x{h}");
    }
}

/// The scene's pictures play for the clip alone: with nothing captured, none is
/// decoded, faded or held.
#[test]
fn the_scene_s_pictures_leave_when_capture_stops_and_come_back_with_it() {
    use glint_core::profiles::Profile;
    use glint_core::scene::Source;
    let mut h = harness(Some(1_000_000), |_| {});
    let logo = h.platform.clips_root.join("logo.png");
    image::RgbaImage::from_pixel(8, 4, image::Rgba([1, 2, 3, 255]))
        .save(&logo)
        .expect("saved");
    let logo = logo.to_string_lossy().into_owned();
    let mut scene = Profile::default();
    scene.sources_mut().push(Source::image(logo.clone()));
    let shown = |s: &Service<SyntheticPlatform>| s.stage().images().contains_key(&logo);
    let alive = Arc::clone(&h.platform.alive);
    for pid in [4, 5] {
        alive.lock().expect("lock").insert(pid);
        h.service
            .handle(Event::Foreground(Some(game("One.exe", pid))));
        if pid == 4 {
            h.request(Request::SetProfile(Box::new(scene.clone())));
        }
        h.pump_until("the picture", shown);
        alive.lock().expect("lock").remove(&pid);
        h.service.handle(Event::Foreground(None));
        assert_eq!(state(&h.service), State::Idle);
        h.pump_until("no picture", |s| !shown(s));
    }
}
