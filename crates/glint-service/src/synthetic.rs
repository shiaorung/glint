//! A platform with no OS behind it: synthetic capture, a synthetic camera and
//! synthetic audio devices, the software encoder and PCM, no tray, hotkeys always
//! granted. Drives the service in tests and in `glint doctor --self-test`.
//!
//! Video, audio and the camera of one capture share a time base: in fast mode one
//! fake clock that starts on a whole second, so video keyframes, audio clicks and
//! camera frames all fall on known times and a saved clip shows whether they line up.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use glint_audio::synthetic::SyntheticAudio;
use glint_capture::synthetic::{Resizing, SyntheticCamera};
use glint_compose::cpu::CpuCompositor;
use glint_compose::{Composed, Stage};
use glint_core::audio_ring::AudioRing;
use glint_core::clock::{Clock, FakeClock, Timestamp};
use glint_core::config::{Config, Overlay as OverlaySettings, Priority, TrackRole, Webcam};
use glint_core::events::{Hud, OverlayEvent};
use glint_core::hotkey::Hotkey;
use glint_core::ipc::{HotkeyAction, Show};
use glint_core::media::{Codec, RateControl};
use glint_core::profiles::Profile;
use glint_core::ring::RingBuffer;
use glint_editor::soft::SoftBackend;
use glint_encode::Settings;
use glint_encode::audio::PcmEncoder;
use glint_encode::software::SoftwareH264;

use crate::audio::{self, AudioHandle, Track};
use crate::library::Recycler;
use crate::pipeline::{Pace, Pipeline, PipelineError, PipelineHandle, spawn};
use crate::service::{
    AudioTarget, Event, Exporter, FreeSpace, MainDisplay, Platform, RunningApp, TrackKey,
    TrackSpec, TrayState, Window, forward,
};
use crate::webcam::{self, Camera, Leaving, WebcamHandle};

/// The one display the synthetic platform has.
pub const SYNTHETIC_DISPLAY: &str = r"\\.\DISPLAY1";

/// What the synthetic platform was asked to do, for assertions.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Log {
    /// Tray states, in order.
    pub tray: Vec<TrayState>,
    /// Hotkey sets registered.
    pub hotkeys: Vec<Vec<(HotkeyAction, Hotkey)>>,
    /// Pipelines started, by target pid.
    pub started: Vec<u32>,
    /// Audio tracks started, by key.
    pub audio: Vec<TrackKey>,
    /// Camera recordings started.
    pub webcams: u32,
    /// How often it was asked which apps run.
    pub apps_asked: u32,
    /// Folders opened.
    pub opened: Vec<PathBuf>,
    /// Files put on the clipboard.
    pub copied: Vec<PathBuf>,
    /// The app opened, and where it was to show.
    pub shown: Vec<Show>,
    /// Whether `quit` was called.
    pub quit: bool,
    /// How often the app was asked to close.
    pub app_closed: u32,
    /// Overlay events shown, in order.
    pub overlay: Vec<OverlayEvent>,
    /// Overlay settings handed over, with reduced motion.
    pub overlay_settings: Vec<(OverlaySettings, Option<bool>)>,
    /// Mini HUD readings handed over, in order.
    pub hud: Vec<Option<Hud>>,
    /// Files moved to the Recycle Bin, where they were.
    pub recycled: Vec<PathBuf>,
    /// How often the sources were listed again.
    pub sources_listed: u32,
    /// How often the encoders were asked for.
    pub encoders_asked: u32,
    /// How often the clip drive was asked for its free space.
    pub drive_asked: u32,
    /// Priorities set, in order.
    pub priority: Vec<Priority>,
}

/// The clock and start time the newest capture runs on.
type TimeBase = Arc<Mutex<Option<(Arc<dyn Clock>, Timestamp)>>>;

/// The synthetic platform.
#[derive(Clone)]
pub struct SyntheticPlatform {
    /// The game window's size, unless `windows` names it.
    pub size: (u32, u32),
    /// Window sizes by pid, for games whose window is not `size`.
    pub windows: Arc<Mutex<HashMap<u32, (u32, u32)>>>,
    /// The main display's size; `None` for none, when the game's own size stands in.
    pub display: Option<(u32, u32)>,
    /// How often a display shows a picture, Hz, by its monitor handle, the main one's
    /// 0; one not in it says nothing.
    pub refresh: Arc<Mutex<HashMap<isize, u32>>>,
    /// Frame numbers, counted from each pipeline's start, at which the game's window
    /// loses a row of pixels or gets it back, as a window flapping between 1440 and
    /// 1439 rows does. Empty for a steady window.
    pub flaps: Vec<u64>,
    /// Frames each pipeline produces before ending on its own, as fast as it can; or
    /// `None` to run in real time until stopped.
    pub fast_frames: Option<u64>,
    /// The clock real-time pipelines run on.
    pub clock: Arc<dyn Clock>,
    /// Where clips go.
    pub clips_root: PathBuf,
    /// Pids whose windows exist.
    pub alive: Arc<Mutex<HashSet<u32>>>,
    /// The next this-many pipelines fail to start.
    pub fail_starts: Arc<AtomicU32>,
    /// The next this-many exports panic, as a decoder given a strange file can.
    pub broken_exports: Arc<AtomicU32>,
    /// How far the synthetic audio devices' clocks are off, parts per million: the
    /// game's runs this much fast, the mic's this much slow.
    pub audio_ppm: f64,
    /// Apps that are running, for app tracks.
    pub apps: Arc<Mutex<Vec<RunningApp>>>,
    /// Everything asked of the platform.
    pub log: Arc<Mutex<Log>>,
    /// Free space reported where clips go, bytes.
    pub disk_free: Arc<AtomicU64>,
    /// How long the clip drive takes to say how much is free, as one asleep or a
    /// share that went away can.
    pub drive_takes: Arc<Mutex<Duration>>,
    /// The encoder's load reported, percent.
    pub encoder_load: Arc<Mutex<Option<f32>>>,
    /// Where recycled files go (a folder in the clip root the library never reads, so
    /// tests can hash what went there).
    pub recycle_bin: PathBuf,
    /// Refuse to recycle (a drive without a Recycle Bin).
    pub no_recycle_bin: Arc<std::sync::atomic::AtomicBool>,
    /// Files another program holds open: the Recycle Bin refuses each, and the
    /// operation stops there, as `FOFX_EARLYFAILURE` makes it on Windows.
    pub in_use: Arc<Mutex<HashSet<PathBuf>>>,
    /// How long the Recycle Bin takes over each operation, as the shell's can.
    pub recycle_takes: Arc<Mutex<Duration>>,
    time_base: TimeBase,
}

impl SyntheticPlatform {
    /// A platform writing clips under `clips_root`.
    pub fn new(clips_root: PathBuf, clock: Arc<dyn Clock>) -> Self {
        let recycle_bin = clips_root.join("Recycle Bin");
        Self {
            size: (320, 180),
            windows: Arc::default(),
            display: None,
            refresh: Arc::default(),
            flaps: Vec::new(),
            fast_frames: None,
            clock,
            clips_root,
            alive: Arc::default(),
            fail_starts: Arc::default(),
            broken_exports: Arc::default(),
            audio_ppm: 0.0,
            apps: Arc::default(),
            log: Arc::default(),
            disk_free: Arc::new(AtomicU64::new(u64::MAX)),
            drive_takes: Arc::default(),
            encoder_load: Arc::default(),
            recycle_bin,
            no_recycle_bin: Arc::default(),
            in_use: Arc::default(),
            recycle_takes: Arc::default(),
            time_base: Arc::default(),
        }
    }

    /// A copy of the log.
    pub fn log(&self) -> Log {
        self.log.lock().map(|l| l.clone()).unwrap_or_default()
    }

    /// The clock and start the newest capture uses (the real clock and now, before
    /// any capture).
    fn time_base(&self) -> (Arc<dyn Clock>, Timestamp) {
        self.time_base
            .lock()
            .ok()
            .and_then(|t| t.clone())
            .unwrap_or_else(|| (Arc::clone(&self.clock), self.clock.now()))
    }
}

impl SyntheticPlatform {
    /// The synthetic Recycle Bin: moves `paths` into [`Self::recycle_bin`] in order,
    /// stopping at the first one refused, as `FOFX_EARLYFAILURE` does.
    fn recycle(&self, paths: &[PathBuf]) -> Result<(), String> {
        std::thread::sleep(self.recycle_takes.lock().map(|t| *t).unwrap_or_default());
        if self.no_recycle_bin.load(Ordering::SeqCst) {
            return Err("no Recycle Bin there".into());
        }
        std::fs::create_dir_all(&self.recycle_bin).map_err(|e| e.to_string())?;
        for path in paths {
            let name = path.file_name().ok_or("no file name")?;
            if self.in_use.lock().is_ok_and(|held| held.contains(path)) {
                return Err(format!("{} is in use", name.to_string_lossy()));
            }
            let mut to = self.recycle_bin.join(name);
            let mut n = 1;
            while to.exists() {
                n += 1;
                to = self
                    .recycle_bin
                    .join(format!("{n}-{}", name.to_string_lossy()));
            }
            std::fs::rename(path, &to).map_err(|e| e.to_string())?;
            if let Ok(mut log) = self.log.lock() {
                log.recycled.push(path.clone());
            }
        }
        Ok(())
    }
}

/// The next whole second at or after `t`.
fn whole_second(t: Timestamp) -> Timestamp {
    Timestamp::from_nanos(t.as_nanos().div_ceil(1_000_000_000) * 1_000_000_000)
}

impl Platform for SyntheticPlatform {
    fn start_pipeline(
        &mut self,
        id: u64,
        target: &Window,
        config: &Config,
        profile: &Profile,
        held: Option<u32>,
        stage: Arc<Stage>,
        ring: Arc<Mutex<RingBuffer>>,
        events: Sender<Event>,
    ) -> PipelineHandle {
        if let Ok(mut log) = self.log.lock() {
            log.started.push(target.pid);
        }
        let (w, h) = self
            .windows
            .lock()
            .ok()
            .and_then(|sizes| sizes.get(&target.pid).copied())
            .unwrap_or(self.size);
        let output = profile
            .output
            .with_defaults(config.encode.height, config.encode.fps);
        let sizes = if self.flaps.is_empty() {
            vec![(w, h)]
        } else {
            vec![(w, h), (w, h.saturating_sub(1))]
        };
        let flaps = self.flaps.clone();
        let game = target.game();
        let game_shown = target.shows_game(config.capture.desktop);
        let held_size = ring.lock().ok().and_then(|r| r.held_size());
        let canvas = glint_core::profiles::recording_canvas(self.display, held_size, (w, h));
        let (ow, oh, asked) = output.resolve(canvas, config.encode.fps);
        let refresh = self.refresh.lock().ok();
        let refresh = refresh.and_then(|hz| hz.get(&target.monitor).copied());
        let fps = glint_core::profiles::recording_rate(asked, refresh, held);
        // The software encoder only writes H.264.
        let mut encode = config.encode.clone();
        encode.codec = Codec::H264;
        let settings = Settings::from_config(&encode, ow, oh, fps);
        let filter = encode.filter;
        let fail = self
            .fail_starts
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
            .is_ok();
        let (pace, frame_clock): (Pace, Arc<dyn Clock>) = match self.fast_frames {
            Some(frames) => {
                let clock = FakeClock::new();
                clock.set(whole_second(self.clock.now()));
                (
                    Pace::Fast {
                        clock: clock.clone(),
                        frames,
                    },
                    Arc::new(clock),
                )
            }
            None => (
                Pace::RealTime(Arc::clone(&self.clock)),
                Arc::clone(&self.clock),
            ),
        };
        if let Ok(mut base) = self.time_base.lock() {
            *base = Some((Arc::clone(&frame_clock), frame_clock.now()));
        }
        // Arrival in the buffer is the service's time, a fast frame clock's or not.
        let arrival = Arc::clone(&self.clock);
        spawn(
            id,
            pace,
            move || {
                if fail {
                    return Err(PipelineError::Start("injected failure".into()));
                }
                let encoder =
                    SoftwareH264::new(settings).map_err(|e| PipelineError::Start(e.to_string()))?;
                let source = Composed::new(
                    Resizing::new(&sizes, flaps, &frame_clock),
                    CpuCompositor { filter },
                    stage,
                    (ow, oh),
                )
                .with_game_shown(game_shown);
                Ok(Pipeline::new(source, encoder, ring, game, arrival))
            },
            forward(events, Event::Pipeline),
        )
    }

    fn start_audio(
        &mut self,
        id: u64,
        spec: &TrackSpec,
        ring: Arc<Mutex<AudioRing>>,
        outlets: &audio::Outlets,
        events: Sender<Event>,
    ) -> AudioHandle {
        if let Ok(mut log) = self.log.lock() {
            log.audio.push(spec.key.clone());
        }
        let (clock, start) = self.time_base();
        let ppm = match spec.role {
            TrackRole::Game => self.audio_ppm,
            TrackRole::Mic => -self.audio_ppm,
            TrackRole::App | TrackRole::Mix => 0.0,
        };
        if let AudioTarget::Mix(sources) = &spec.target {
            return audio::spawn_mix(
                id,
                clock,
                sources.clone(),
                Arc::clone(outlets),
                ring,
                || Ok(PcmEncoder::new()),
                forward(events, Event::Audio),
            );
        }
        let name = format!("synthetic {:?}", spec.role).to_ascii_lowercase();
        let source_clock = Arc::clone(&clock);
        // In real time a track starts now, as a real one does; a fast clock may have
        // run ahead of this thread, and its tracks start with the pictures.
        let from = if self.fast_frames.is_some() {
            start
        } else {
            clock.now()
        };
        audio::spawn(
            id,
            from,
            clock,
            &spec.strip,
            ring,
            audio::outlet(outlets, &spec.key),
            move || {
                Ok(Track {
                    source: SyntheticAudio::new(
                        &name,
                        source_clock,
                        start,
                        Duration::from_secs(1),
                        ppm,
                    ),
                    encoder: PcmEncoder::new(),
                })
            },
            forward(events, Event::Audio),
        )
    }

    fn start_webcam(
        &mut self,
        id: u64,
        settings: &Webcam,
        ring: Arc<Mutex<RingBuffer>>,
        stage: Arc<Stage>,
        after: Option<Leaving>,
        events: Sender<Event>,
    ) -> WebcamHandle {
        if let Ok(mut log) = self.log.lock() {
            log.webcams += 1;
        }
        let (clock, start) = self.time_base();
        let (w, h, fps) = (settings.width, settings.height, settings.fps);
        let separate = settings.separate;
        webcam::spawn(
            id,
            ring,
            stage,
            after,
            move |_| {
                let encoder = SoftwareH264::new(Settings {
                    codec: Codec::H264,
                    rate_control: RateControl::Cqp,
                    bitrate: 0,
                    peak: 0,
                    depth: None,
                    color: glint_core::media::Color::default(),
                    qp: 0,
                    fps,
                    gop_frames: fps,
                    width: w,
                    height: h,
                })
                .map_err(|e| e.to_string())?;
                Ok(Camera {
                    source: SyntheticCamera::new(w, h, fps, start, Arc::clone(&clock)),
                    encoder: separate.then_some(encoder),
                    device: "synthetic camera".into(),
                    keyframe: Duration::from_secs(1),
                    clock,
                })
            },
            forward(events, Event::Webcam),
        )
    }

    fn running_apps(&self, exes: &[String]) -> Vec<RunningApp> {
        if let Ok(mut log) = self.log.lock() {
            log.apps_asked += 1;
        }
        self.apps
            .lock()
            .map(|apps| {
                apps.iter()
                    .filter(|a| exes.contains(&a.exe))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    fn register_hotkeys(&mut self, wanted: &[(HotkeyAction, Hotkey)]) -> Vec<bool> {
        if let Ok(mut log) = self.log.lock() {
            log.hotkeys.push(wanted.to_vec());
        }
        vec![true; wanted.len()]
    }

    fn set_tray(&mut self, state: TrayState) {
        if let Ok(mut log) = self.log.lock() {
            log.tray.push(state);
        }
    }

    fn priority(&mut self, priority: Priority) {
        if let Ok(mut log) = self.log.lock() {
            log.priority.push(priority);
        }
    }

    fn open_folder(&mut self, path: &Path) {
        if let Ok(mut log) = self.log.lock() {
            log.opened.push(path.to_path_buf());
        }
    }

    fn copy_file(&mut self, path: PathBuf) {
        if let Ok(mut log) = self.log.lock() {
            log.copied.push(path);
        }
    }

    fn open_app(&mut self, show: Show) {
        if let Ok(mut log) = self.log.lock() {
            log.shown.push(show);
        }
    }

    fn default_clips_root(&self) -> PathBuf {
        self.clips_root.clone()
    }

    fn last_clips_root(&self) -> PathBuf {
        self.clips_root.join("Last")
    }

    fn profiles_path(&self) -> PathBuf {
        self.clips_root.join("profiles.toml")
    }

    fn library_file(&self) -> PathBuf {
        self.clips_root.join("library.json")
    }

    fn reference_dir(&self) -> PathBuf {
        self.clips_root.join("reference")
    }

    fn overlay(&mut self, event: OverlayEvent) {
        if let Ok(mut log) = self.log.lock() {
            log.overlay.push(event);
        }
    }

    fn overlay_settings(&mut self, settings: &OverlaySettings, reduced: Option<bool>) {
        if let Ok(mut log) = self.log.lock() {
            log.overlay_settings.push((settings.clone(), reduced));
        }
    }

    fn overlay_hud(&mut self, hud: Option<Hud>) {
        if let Ok(mut log) = self.log.lock() {
            log.hud.push(hud);
        }
    }

    fn recycler(&self) -> Recycler {
        let bin = self.clone();
        Arc::new(move |paths| bin.recycle(paths))
    }

    fn encoder_load(&mut self) -> Option<f32> {
        self.encoder_load.lock().ok().and_then(|l| *l)
    }

    fn disk_free(&self) -> FreeSpace {
        let drive = self.clone();
        Box::new(move |_path| {
            if let Ok(mut log) = drive.log.lock() {
                log.drive_asked += 1;
            }
            std::thread::sleep(drive.drive_takes.lock().map(|t| *t).unwrap_or_default());
            Some(drive.disk_free.load(Ordering::SeqCst))
        })
    }

    fn usage(&self) -> Option<crate::service::Usage> {
        None
    }

    fn list_sources(&self) {
        if let Ok(mut log) = self.log.lock() {
            log.sources_listed += 1;
        }
    }

    fn devices(&self) -> Vec<String> {
        vec!["Synthetic Camera".into()]
    }

    fn inputs(&self) -> Vec<String> {
        vec!["Synthetic Mic".into()]
    }

    fn encoders(&self) -> Vec<glint_core::ipc::EncoderOffer> {
        if let Ok(mut log) = self.log.lock() {
            log.encoders_asked += 1;
        }
        // The pure-Rust encoder it records with makes H.264 on the processor.
        vec![glint_core::ipc::EncoderOffer {
            choice: glint_core::config::EncoderChoice::Software,
            codecs: vec![glint_core::media::Codec::H264],
        }]
    }

    fn windows(&self) -> Vec<glint_core::ipc::AppWindow> {
        vec![glint_core::ipc::AppWindow {
            exe: "Notes.exe".into(),
            name: "Notes".into(),
        }]
    }

    fn sounding(&self) -> Vec<glint_core::ipc::AppWindow> {
        vec![glint_core::ipc::AppWindow {
            exe: "Music.exe".into(),
            name: "Music".into(),
        }]
    }

    fn displays(&self) -> Vec<glint_core::ipc::Display> {
        vec![glint_core::ipc::Display {
            name: SYNTHETIC_DISPLAY.into(),
            width: 1920,
            height: 1080,
            primary: true,
            dpi: 96,
            overlay: true,
        }]
    }

    fn main_display(&self) -> Option<MainDisplay> {
        let refresh = self.refresh.lock().ok();
        self.display.map(|size| MainDisplay {
            monitor: 0,
            size,
            refresh: refresh.and_then(|hz| hz.get(&0).copied()),
        })
    }

    fn is_alive(&self, target: &Window) -> bool {
        self.alive
            .lock()
            .map(|alive| alive.contains(&target.pid))
            .unwrap_or(false)
    }

    fn exporter(&self) -> Exporter {
        let broken = Arc::clone(&self.broken_exports);
        // The software codec reads what the synthetic pipelines write.
        Box::new(move |order, progress| {
            let whole = broken
                .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
                .is_err();
            assert!(whole, "injected panic");
            crate::exporter::run(
                order,
                |path, file| {
                    let data = std::fs::File::open(path)
                        .map_err(|e| glint_editor::ExportError::Read(e.to_string()))?;
                    Ok(SoftBackend::new(file.clone(), data))
                },
                progress,
            )
        })
    }

    fn quit(&mut self) {
        if let Ok(mut log) = self.log.lock() {
            log.quit = true;
        }
    }

    fn close_app(&mut self) {
        if let Ok(mut log) = self.log.lock() {
            log.app_closed += 1;
        }
    }
}
