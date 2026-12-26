use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use glint_audio::RecordingPlayer;
use glint_core::clock::{Clock, SystemClock};
use glint_core::config::{AppTrack, Config, EncoderChoice};
use glint_core::edits::{EditList, Piece};
use glint_core::games::Foreground;
use glint_core::ipc::{ExportState, Request, Response, Status};
use glint_core::media::{Bgra, Codec};
use glint_core::profiles::Profile;
use glint_core::scene::Source;
use glint_editor::win::WinBackend;
use glint_mux::mp4::{self, File};
use glint_service::service::{Deps, Event, Service, TrayCommand, Window};
use glint_service::win::{platform, shell, time};
use windows::Win32::Foundation::HWND;

use crate::screen::{SHOWN, after, blank, number};

/// A small random sequence: the same seed asks for the same run.
struct Rand(u64);

impl Rand {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n.max(1)
    }

    fn pick<T: Copy>(&mut self, of: &[T]) -> T {
        of[self.below(of.len() as u64) as usize]
    }
}

/// What asks the service, and what went wrong.
struct Bench {
    events: Mutex<Sender<Event>>,
    wrong: AtomicU64,
    /// Studio's pictures and meters answered.
    looks: AtomicU64,
}

impl Bench {
    fn send(&self, event: Event) {
        if let Ok(tx) = self.events.lock() {
            let _ = tx.send(event);
        }
    }

    fn ask(&self, request: Request) -> Option<Response> {
        let (tx, rx) = channel();
        self.send(Event::Request(request, tx));
        rx.recv_timeout(Duration::from_secs(20)).ok()
    }

    fn status(&self) -> Option<Box<Status>> {
        match self.ask(Request::Status { sources: false }) {
            Some(Response::Status(status)) => Some(status),
            _ => None,
        }
    }

    fn fail(&self, what: &str) {
        self.wrong.fetch_add(1, Ordering::Relaxed);
        println!("  WRONG: {what}");
        // Beside what the service says it did then.
        tracing::error!(what, "wrong");
    }
}

fn index(path: &Path) -> Result<File, String> {
    let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    mp4::index(&mut file).map_err(|e| e.to_string())
}

fn seconds(samples: &[mp4::SampleInfo], timescale: u32) -> f64 {
    let ticks: u64 = samples.iter().map(|s| u64::from(s.duration)).sum();
    ticks as f64 / f64::from(timescale.max(1))
}

/// What is wrong with the clip at `path`, asked to last `wanted` s at `fps`, with a
/// keyframe every `group` s: it starts on one, so it may be that much longer.
fn check(path: &Path, wanted: f64, fps: f64, group: f64) -> Result<String, String> {
    let file = index(path)?;
    let video = seconds(&file.samples, file.track.timescale);
    let frame = f64::from(file.track.timescale) / fps;
    let longest = file.samples.iter().map(|s| s.duration).max().unwrap_or(0);
    let rate = file.samples.len() as f64 / video.max(1e-9);
    let mut wrong = Vec::new();
    if !file.samples.first().is_some_and(|s| s.sync) {
        wrong.push("starts off a keyframe".to_owned());
    }
    if video < wanted - 0.2 || video > wanted + group + 0.2 {
        wrong.push(format!("{video:.2} s of picture for {wanted:.1}"));
    }
    if rate < fps * 0.97 || rate > fps * 1.03 {
        wrong.push(format!("{rate:.1} frames a second of {fps}"));
    }
    if f64::from(longest) > frame * 6.0 {
        wrong.push(format!(
            "a frame held {:.1} times",
            f64::from(longest) / frame
        ));
    }
    for track in &file.audio {
        let sound = seconds(&track.samples, track.timescale)
            - track.skip as f64 / f64::from(track.timescale.max(1))
            + track.delay_ms as f64 / 1000.0;
        if (sound - video).abs() > 0.08 {
            wrong.push(format!(
                "{}: {sound:.2} s of sound for {video:.2}",
                track.name
            ));
        }
    }
    let told = format!(
        "{:?} {}x{}, {} frames in {video:.2} s, {} tracks",
        file.track.codec,
        file.track.width,
        file.track.height,
        file.samples.len(),
        file.audio.len()
    );
    if wrong.is_empty() {
        Ok(told)
    } else {
        Err(format!("{told}: {}", wrong.join("; ")))
    }
}

/// What is wrong with the pictures in the clip at `path`, of nothing but the soak's
/// window: each is the one after the last, they keep up with its own, and few repeat.
fn look(path: &Path) -> Result<(), String> {
    let file = index(path)?;
    let every = seconds(&file.samples, file.track.timescale) / file.samples.len() as f64;
    let count = file.samples.len();
    let device = glint_capture::d3d::create_device().map_err(|e| e.to_string())?;
    let mut clip = WinBackend::new(device, path, file, 0).map_err(|e| e.to_string())?;
    let mut seen: Vec<u64> = Vec::new();
    clip.read_back(0, count, None, &mut |_, picture| {
        let number = number(&picture);
        // One not whole as the window takes another size counts as the last again.
        let last = seen.last().copied().filter(|last| blank(*last));
        let whole = last.is_none_or(|last| after(last, number) < 100);
        seen.push(last.filter(|_| !whole).unwrap_or(number));
        Ok(())
    })
    .map_err(|e| e.to_string())?;
    // The window shows one every 5 ms or slower: this many between two of the clip's
    // is a tenth of a second, and a few late ones.
    let most = (0.1_f64.max(every * 4.0) / 0.005) as u64;
    let steps: Vec<u64> = seen.windows(2).map(|w| after(w[0], w[1])).collect();
    let same = steps.iter().filter(|s| **s == 0).count();
    if let Some(i) = steps.iter().position(|s| *s > most) {
        return Err(format!(
            "picture {i} shows {}, the next {}",
            seen[i],
            seen[i + 1]
        ));
    }
    if seen.len() != count || same * 10 > count {
        return Err(format!("{} pictures of {count}, {same} twice", seen.len()));
    }
    Ok(())
}

/// A scene over the game: none, a color, words, or several, some hidden.
fn scene(rand: &mut Rand, picture: &Path) -> Profile {
    let mut profile = Profile::default();
    let mut sources = vec![Source::game()];
    for _ in 0..rand.below(6).saturating_sub(2) {
        let mut source = match rand.below(3) {
            0 => Source::color(rand.pick(&["#FF8800", "#3366FF", "#112233"])),
            1 => Source::text(format!("soak {}", rand.below(1000))),
            _ => Source::image(picture.to_string_lossy()),
        };
        source.placement.height = 0.1 + rand.below(6) as f32 / 10.0;
        source.placement.x = rand.below(9) as f32 / 10.0 - 0.4;
        source.opacity = rand.pick(&[1.0, 0.5, 0.0]);
        source.visible = rand.below(5) > 0;
        sources.push(source);
    }
    profile.scenes[0].sources = sources;
    profile
}

/// Settings of every kind this machine has an encoder for.
fn settings(rand: &mut Rand, clips: &Path, app: &str) -> Config {
    let mut config = Config::default();
    config.clips.folder = clips.to_string_lossy().into_owned();
    config.overlay.enabled = false;
    config.system.update_check = false;
    config.audio.mic.enabled = false;
    config.buffer.seconds = 30;
    config.encode.encoder = rand.pick(&[
        EncoderChoice::Auto,
        EncoderChoice::Auto,
        EncoderChoice::Auto,
        EncoderChoice::Software,
        EncoderChoice::X264,
    ]);
    config.encode.codec = rand.pick(&[Codec::H264, Codec::Hevc, Codec::Av1]);
    config.encode.fps = rand.pick(&[30, 60, 60, 120]);
    config.encode.height = rand.pick(&[0, 720, 1080]);
    config.encode.keyframe_seconds = rand.pick(&[0.5, 1.0, 2.0]);
    if rand.below(2) == 0 {
        config.audio.apps.push(AppTrack {
            exe: app.into(),
            tracks: vec![1, 4],
            ..AppTrack::default()
        });
    }
    config
}

/// Exports the clip, trimmed and perhaps retimed, while recording goes on.
fn export(bench: &Bench, rand: &mut Rand, clips: &Path, saved: &Path) {
    let Ok(file) = index(saved) else {
        return;
    };
    let id = saved
        .strip_prefix(clips)
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_default();
    let length = seconds(&file.samples, file.track.timescale);
    let name = saved.file_name().unwrap_or_default().to_string_lossy();
    let mut edits = EditList::new(&name, 0, file.audio.len());
    let speed = rand.pick(&[100, 100, 50, 150]);
    let (from, to) = (0.4, length - 0.7);
    edits.pieces = vec![Piece {
        from_us: (from * 1e6) as u64,
        to_us: (to * 1e6) as u64,
        speed_pct: speed,
        ..Piece::default()
    }];
    // A clip is exported once the library lists it, as in the app.
    let listed = |id: &str| match bench.ask(Request::Library) {
        Some(Response::Library(index)) => index.get(id).is_some(),
        _ => false,
    };
    let saved_at = Instant::now();
    while !listed(&id) {
        if saved_at.elapsed() > Duration::from_secs(10) {
            return bench.fail("a saved clip is not in the library after 10 s");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let started = Instant::now();
    let asked = bench.ask(Request::Export {
        id,
        edits: Box::new(edits),
    });
    if !matches!(asked, Some(Response::Done)) {
        return bench.fail(&format!("export answered {asked:?}"));
    }
    while started.elapsed() < Duration::from_secs(120) {
        std::thread::sleep(Duration::from_millis(150));
        let state = bench.status().and_then(|s| s.export).map(|e| e.state);
        match state {
            Some(ExportState::Running(_)) => {}
            Some(ExportState::Done(done)) => {
                let wanted = (to - from) * 100.0 / f64::from(speed);
                let made =
                    index(&clips.join(&done)).map(|f| seconds(&f.samples, f.track.timescale));
                match made {
                    Ok(made) if (made - wanted).abs() < 0.1 => println!(
                        "  exported {made:.2} s at {speed} % in {:.1} s",
                        started.elapsed().as_secs_f64()
                    ),
                    made => bench.fail(&format!("export {made:?} for {wanted:.2} s")),
                }
                return;
            }
            other => return bench.fail(&format!("export ended {other:?}")),
        }
    }
    bench.fail("an export still running after two minutes");
}

/// One round: new settings and scene, a while of recording, a save checked.
fn round(bench: &Bench, rand: &mut Rand, clips: &Path, picture: &Path, app: &str) {
    let config = settings(rand, clips, app);
    let encode = config.encode.clone();
    let mut bare = false;
    bench.send(Event::Config(Ok(Box::new(config))));
    for _ in 0..=rand.below(3) {
        let profile = Box::new(scene(rand, picture));
        bare = profile.scenes[0].sources.len() == 1;
        if !matches!(
            bench.ask(Request::SetProfile(profile)),
            Some(Response::Done)
        ) {
            bench.fail("a scene was not taken");
        }
        std::thread::sleep(Duration::from_millis(100 + rand.below(400)));
    }
    if rand.below(4) == 0 {
        let paused = bench.ask(Request::Pause);
        std::thread::sleep(Duration::from_millis(rand.below(1500)));
        let resumed = bench.ask(Request::Resume);
        if (paused, resumed) != (Some(Response::Done), Some(Response::Done)) {
            bench.fail("pause and resume");
        }
    }
    let wanted = 2 + rand.below(5);
    std::thread::sleep(Duration::from_millis(wanted * 1000 + 3500));
    let Some(status) = bench.status() else {
        return bench.fail("no status in 20 s");
    };
    let Some(encoder) = status.encoder else {
        return bench.fail(&format!(
            "not recording with {:?} {:?}: {:?}",
            encode.encoder, encode.codec, status.problems
        ));
    };
    if !status.problems.is_empty() {
        println!("  problems: {:?}", status.problems);
    }
    let saved = match bench.ask(Request::Save {
        seconds: wanted as u32,
    }) {
        Some(Response::Saved(saved)) => PathBuf::from(saved.path),
        other => return bench.fail(&format!("save answered {other:?}")),
    };
    let told = check(
        &saved,
        wanted as f64,
        f64::from(encoder.fps),
        encode.keyframe_seconds,
    );
    let dropped = status.perf.dropped;
    let about = format!(
        "{} at {} fps, picture {} us, encode {} us, {dropped} dropped",
        encoder.backend, encoder.fps, status.perf.picture_us, status.perf.encode_us
    );
    let told = told.and_then(|told| {
        let looked = if bare { look(&saved) } else { Ok(()) };
        looked.map(|()| told)
    });
    match told {
        Ok(told) => println!("  {told}; {about}"),
        Err(why) => bench.fail(&format!("{why}; {about}")),
    }
    if rand.below(3) == 0 {
        export(bench, rand, clips, &saved);
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "a tool's run, set up, driven and wound up in order"
)]
pub(crate) fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (Some(run_for), Some(out)) = (
        args.first().and_then(|s| s.parse::<u64>().ok()),
        args.get(1).map(PathBuf::from),
    ) else {
        println!("usage: soak <seconds> <folder> [seed]");
        return ExitCode::from(2);
    };
    if !glint_core::paths::data_dir().starts_with(&out) {
        println!("LOCALAPPDATA must point into {}", out.display());
        return ExitCode::from(2);
    }
    let mut rand = Rand(args.get(2).and_then(|s| s.parse().ok()).unwrap_or(1).max(1));
    // Itself: a program that can be heard, though it says nothing.
    let app = "soak.exe";
    let stop = Arc::new(AtomicBool::new(false));
    let (made, handle) = channel();
    let closing = Arc::clone(&stop);
    let screen = std::thread::spawn(move || crate::screen::run(&made, &closing));
    let Ok(handle) = handle.recv() else {
        println!("no window to record");
        return ExitCode::FAILURE;
    };
    let clips = out.join("clips");
    let picture = out.join("picture.png");
    let _ = std::fs::create_dir_all(&clips);
    let drawn = image::RgbaImage::from_fn(320, 180, |x, y| {
        image::Rgba([x as u8, y as u8, 200, if x < 40 { 90 } else { 255 }])
    });
    if let Err(error) = drawn.save(&picture) {
        println!("{error}");
        return ExitCode::FAILURE;
    }
    let _log = glint_core::logging::init("soak", &out);

    let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
    let (tx, rx) = channel();
    let shared = Arc::new(shell::Shared::default());
    let hands = platform::WindowsPlatform::new(HWND::default(), shared, Arc::clone(&clock));
    let deps = Deps {
        clock: Arc::clone(&clock),
        wall: Arc::new(time::LocalWallClock),
        cues: Arc::new(RecordingPlayer::new(clock)),
    };
    let service = Service::new(settings(&mut rand, &clips, app), hands, deps, tx.clone());
    let control = std::thread::spawn(move || service.run(&rx));

    let bench = Bench {
        events: Mutex::new(tx),
        wrong: AtomicU64::new(0),
        looks: AtomicU64::new(0),
    };
    let window = Window {
        facts: Foreground {
            exe: "Soak.exe".into(),
            visible: true,
            covers_monitor: true,
            path: r"D:\SteamLibrary\steamapps\common\Soak.exe".into(),
            ..Foreground::default()
        },
        name: "Soak".into(),
        pid: std::process::id(),
        handle,
        monitor: 0,
    };
    let started = Instant::now();
    std::thread::scope(|threads| {
        // The shell's poll, once a second.
        threads.spawn(|| {
            while !stop.load(Ordering::Relaxed) {
                bench.send(Event::Foreground(Some(window.clone())));
                std::thread::sleep(Duration::from_secs(1));
            }
        });
        // Studio, looking.
        threads.spawn(|| {
            while !stop.load(Ordering::Relaxed) {
                let (width, height) = (1620, 540);
                let shown = bench.ask(Request::Preview { width, height });
                let heard = bench.ask(Request::Levels);
                if shown.is_none() || heard.is_none() {
                    bench.fail("Studio got no answer in 20 s");
                }
                if let Some(Response::Preview(shown)) = shown
                    && let Some(game) = shown.game
                {
                    let picture = Bgra {
                        width: game.width,
                        height: game.height,
                        data: game.bgra.into(),
                    };
                    // As old as capture is while an x264 starts, a second or so.
                    let (shown, newest) = (number(&picture), SHOWN.load(Ordering::Relaxed));
                    if after(shown, newest) > 400 && !blank(newest) {
                        bench.fail(&format!("Studio was shown {shown} with {newest} there"));
                    }
                }
                bench.looks.fetch_add(1, Ordering::Relaxed);
                std::thread::sleep(Duration::from_millis(66));
            }
        });
        let mut n = 0;
        while started.elapsed() < Duration::from_secs(run_for) {
            n += 1;
            println!("round {n}, {:.0} s", started.elapsed().as_secs_f64());
            round(&bench, &mut rand, &clips, &picture, app);
        }
        stop.store(true, Ordering::Relaxed);
    });
    let _ = screen.join();
    bench.send(Event::Tray(TrayCommand::Quit));
    let quit = Instant::now();
    let ended = control.join().is_ok();
    let wrong = bench.wrong.load(Ordering::Relaxed);
    println!(
        "{wrong} wrong, {} looks from Studio, quit in {:.1} s{}",
        bench.looks.load(Ordering::Relaxed),
        quit.elapsed().as_secs_f64(),
        if ended { "" } else { ", by a panic" }
    );
    if wrong == 0 && ended {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
