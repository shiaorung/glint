//! The service's imperative shell. Events from the OS arrive on one
//! thread: foreground ticks, hotkeys, CLI requests, pipeline, audio and camera news,
//! finished saves, config edits. Each becomes an [`Input`] for the [`Machine`],
//! stamped with the [`Facts`] of the moment, and the machine's [`Effect`]s are carried
//! out here, in order: pipelines, audio tracks, the camera, the buffers, the saver,
//! cues, the tray, replies, timers and logs. Platform specifics go through
//! [`Platform`], so the shell also runs on synthetic sources.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime};

use glint_audio::{CuePlayer, Played};
use glint_compose::Stage;
use glint_core::audio_ring::AudioRing;
use glint_core::calendar::WallClock;
use glint_core::clock::{Clock, Timestamp};
use glint_core::config::{
    Config, EncoderChoice, Look, Overlay as OverlaySettings, Priority, Webcam,
};
use glint_core::events::{Hud, OverlayEvent};
use glint_core::fsx::{atomic_write, rewrite};
use glint_core::hotkey::Hotkey;
use glint_core::ipc::{
    AppWindow, Display, ExportState, Failure, HotkeyAction, Image, Preview, Request, Response,
    Show, State, Status,
};
use glint_core::library::{ClipEdit, ClipId, Index};
use glint_core::media::Bgra;
use glint_core::profiles::{Profile, Profiles};
use glint_core::ring::{Limits, RingBuffer, Snapshot};
use glint_core::scene::Source;
use glint_core::schema::to_text;
use glint_core::sidecar::Game;

use crate::audio::{AudioHandle, AudioNews, Outlets};
use crate::exporter::Progress;
use crate::images::{self, ImagePlayer};
use crate::library::{self as disk, CacheWriter, ClipWriter, RecycleJob, RecycleWorker, Recycler};
use crate::logic::exports::ExportOrder;
use crate::logic::library::Recycled;
pub use crate::logic::machine::{
    AudioTarget, Effect, Env, Facts, Input, Machine, MainDisplay, RETRY, RequestId, RunningApp,
    SaveOrder, SaveTrack, Signal, StatusFacts, Timer, TrackKey, TrackSpec, TrayCommand, TrayState,
    Window, audio_age, cpu_permille, cue, limits,
};
use crate::logic::markers;
use crate::logic::news::WebcamNews;
use crate::pipeline::{PipelineEvent, PipelineHandle};
use crate::saver::{Part, SaveDone, SaveJob, Saver, TrackCut, WebcamCut};
use crate::timers::Timers;
use crate::webcam::{Leaving, WebcamHandle};
use crate::worker::caught;

/// Runs one export on the calling thread and says how it ended. The
/// platform picks the backend: the GPU on Windows, the software codec in tests.
pub type Exporter = Box<dyn FnOnce(&ExportOrder, &mut Progress<'_>) -> ExportState + Send>;

/// Asks the drive that holds a path how many bytes are free on it, on the calling
/// thread: a drive asleep or a share that went away takes its time to answer.
pub type FreeSpace = Box<dyn FnOnce(&Path) -> Option<u64> + Send>;

/// Export progress is reported in steps of this share, not every frame.
const PROGRESS_STEP: f32 = 0.01;

/// Longest a preview waits for the pipeline's frame (it answers between frames).
const PREVIEW_WAIT: Duration = Duration::from_millis(250);
/// Longest a screenshot waits for it: asked for once, and the card may be busy with a
/// game.
const SCREENSHOT_WAIT: Duration = Duration::from_secs(2);
/// Foreground ticks (one a second) between checks of free disk space.
const DISK_EVERY: u64 = 10;
/// Games whose last frame is kept for the thumbnail of a clip of them saved after
/// they ended. A buffer rarely spans more; each frame is 480 by 270.
const KEPT_FRAMES: usize = 4;

/// Something that happened, as the OS side reports it.
#[derive(Debug)]
pub enum Event {
    /// The foreground window, reported on every poll tick whether or not it changed
    /// (`None`: nothing usable is focused).
    Foreground(Option<Window>),
    /// A hotkey fired at `at`; `focused` is the foreground window at that moment.
    Hotkey {
        /// Which one.
        action: HotkeyAction,
        /// When, on the service clock.
        at: Timestamp,
        /// The focused window.
        focused: Option<Window>,
    },
    /// A CLI request and where to answer.
    Request(Request, Sender<Response>),
    /// News from pipeline `id`.
    Pipeline(u64, PipelineEvent),
    /// News from audio track `id`.
    Audio(u64, AudioNews),
    /// News from camera recording `id`.
    Webcam(u64, WebcamNews),
    /// A save finished.
    Saved(SaveDone),
    /// `config.toml` changed: the new config, or why it cannot be used.
    Config(Result<Box<Config>, String>),
    /// `profiles.toml` was read: the profiles, or why they cannot be used.
    Profiles(Result<Box<Profiles>, String>),
    /// A tray menu choice.
    Tray(TrayCommand),
    /// Windows' animation effects were switched on or off.
    Animations,
    /// A scheduled pipeline restart (generation number).
    Retry(u64),
    /// Time to save pipeline `id`'s reference frame.
    Reference(u64),
    /// Time to save the clip of press `generation`.
    Tail(u64),
    /// A picture of the game was written, or why not.
    ScreenshotDone(Result<(PathBuf, Game), String>),
    /// The library as the last service left it, before it is read.
    LibraryCached(Box<Index>),
    /// The library as read from disk.
    Library(Box<Index>),
    /// The library under a clip root could not be read, and why.
    LibraryUnread(PathBuf, String),
    /// Time to read a library again that could not be read.
    ReadLibrary(u64),
    /// Export `job` is `share` done.
    ExportProgress {
        /// Which export.
        job: u64,
        /// A share's encode, from 1; 0 for an export.
        attempt: u32,
        /// How far, 0 to 1.
        share: f32,
    },
    /// Export `job` ended.
    Exported {
        /// Which export.
        job: u64,
        /// How.
        state: ExportState,
    },
    /// A deleted clip's undo time is over.
    UndoOver(ClipId),
    /// Time to send again what a recycled clip left behind.
    RecycleRest(ClipId),
    /// A trip to the Recycle Bin ended: each clip of job `job`, as found afterwards.
    Recycled {
        /// Which job.
        job: u64,
        /// Its clips.
        clips: Vec<Recycled>,
    },
    /// Clip `id`'s sidecar was written with `edit`, or why not.
    SidecarEdited {
        /// The request that asked.
        request: RequestId,
        /// Which clip.
        id: ClipId,
        /// What changed.
        edit: ClipEdit,
        /// Written, or why not.
        result: Result<(), String>,
    },
    /// A clip's edit list was written, or why not.
    EditsWritten {
        /// The request that asked.
        request: RequestId,
        /// Written, or why not.
        result: Result<(), String>,
    },
    /// The clip drive said how many bytes are free, if it knows.
    DiskFree(Option<u64>),
    /// The folder the user asked to open is there now, or could not be made.
    Folder(Result<PathBuf, String>),
    /// Time for the auto-clean.
    Clean,
    /// Time to let the buffers go.
    Release(u64),
    /// Time for the next of overlay preview `generation`'s events.
    Preview(u64),
    /// Stop the service.
    Quit,
}

/// What the shell needs from the platform.
pub trait Platform: Send {
    /// Starts capturing `target` into `ring` with `config`, at `profile`'s output size
    /// and rate, or at the rate `held` in the buffer where the capture carries it on,
    /// compositing the scene `stage` holds over the game. Events go to `events` as
    /// `Event::Pipeline(id, ..)`.
    #[expect(
        clippy::too_many_arguments,
        reason = "each is a separate input of one start"
    )]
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
    ) -> PipelineHandle;

    /// Starts recording `spec` into `ring` from now. Events go to `events` as
    /// `Event::Audio(id, ..)`.
    fn start_audio(
        &mut self,
        id: u64,
        spec: &TrackSpec,
        ring: Arc<Mutex<AudioRing>>,
        outlets: &Outlets,
        events: Sender<Event>,
    ) -> AudioHandle;

    /// Starts recording the camera into `ring`, and handing each frame to `stage` for
    /// the compositor. `after` is the one let go before, for [`crate::webcam::spawn`].
    /// Events go to `events` as `Event::Webcam(id, ..)`.
    fn start_webcam(
        &mut self,
        id: u64,
        webcam: &Webcam,
        ring: Arc<Mutex<RingBuffer>>,
        stage: Arc<Stage>,
        after: Option<Leaving>,
        events: Sender<Event>,
    ) -> WebcamHandle;

    /// Where `profiles.toml` lives.
    fn profiles_path(&self) -> PathBuf;

    /// The folder of reference frames.
    fn reference_dir(&self) -> PathBuf;

    /// The library index cache.
    fn library_file(&self) -> PathBuf;

    /// Shows an event on the overlay; a saved clip's thumbnail is read here.
    fn overlay(&mut self, event: OverlayEvent);

    /// The theme and the font the overlay and the tray's menu are drawn in.
    fn look(&mut self, _look: &Look) {}

    /// The overlay's settings; `reduced` is reduced motion, or `None` to follow the
    /// system.
    fn overlay_settings(&mut self, settings: &OverlaySettings, reduced: Option<bool>);

    /// The mini HUD's state, or `None` to take it away.
    fn overlay_hud(&mut self, hud: Option<Hud>);

    /// Moves the overlay to `monitor` (its platform handle), where the captured game
    /// went.
    fn overlay_display(&mut self, _monitor: isize) {}

    /// The GPU video encoder's load from this process, percent, where the system
    /// reports it.
    fn encoder_load(&mut self) -> Option<f32>;

    /// What asks a drive for its free space, called off the control thread.
    fn disk_free(&self) -> FreeSpace;

    /// This process's processor time so far and its memory, for the readout.
    fn usage(&self) -> Option<Usage>;

    /// The displays connected now, the main one first.
    fn displays(&self) -> Vec<Display>;

    /// The main one, asked at each look at the window in front.
    fn main_display(&self) -> Option<MainDisplay>;

    /// Lists the sources again where their lists are stale: the apps with a window
    /// or sound open, the video capture devices and the audio inputs. Asked for only while the app
    /// shows them; each list arrives for a later status where it takes a
    /// while.
    fn list_sources(&self) {}

    /// The apps with a window that can be captured, each once, by name, as
    /// last listed.
    fn windows(&self) -> Vec<AppWindow>;

    /// The apps with sound open, each once, by name: as last
    /// listed, so asking never waits on the audio devices.
    fn sounding(&self) -> Vec<AppWindow>;

    /// The video capture devices by name, in Windows' order: as last listed,
    /// so asking never waits on the devices.
    fn devices(&self) -> Vec<String>;

    /// The audio input devices by name, in Windows' order: as last listed, so
    /// asking never waits on the devices.
    fn inputs(&self) -> Vec<String>;

    /// The video encoders this machine has, in Glint's order: as
    /// listed, so asking never waits on them. The first ask begins the search for an
    /// x264, which runs programs of the user's.
    fn encoders(&self) -> Vec<glint_core::ipc::EncoderOffer>;

    /// What moves files to the Recycle Bin, called off the control thread.
    fn recycler(&self) -> Recycler;

    /// Which of `exes` (lowercase) run now, each as the root of its process tree.
    fn running_apps(&self, exes: &[String]) -> Vec<RunningApp>;

    /// Replaces the registered hotkeys; returns which ones Windows granted.
    fn register_hotkeys(&mut self, wanted: &[(HotkeyAction, Hotkey)]) -> Vec<bool>;

    /// Updates the tray icon.
    fn set_tray(&mut self, state: TrayState);

    /// Runs the service at `priority` on the processor and the graphics card, with
    /// the encoder's own program where it runs as one.
    fn priority(&mut self, priority: Priority);

    /// Opens a folder in the file manager.
    fn open_folder(&mut self, path: &Path);

    /// Puts a file on the clipboard, to be pasted as one.
    fn copy_file(&mut self, path: PathBuf);

    /// Starts the app showing `show`; one already open comes forward there.
    fn open_app(&mut self, show: Show);

    /// The clip root when the config leaves it empty (`Videos\Glint`).
    fn default_clips_root(&self) -> PathBuf;
    /// The clip root when that one cannot be written either.
    fn last_clips_root(&self) -> PathBuf;

    /// Whether `target`'s window still exists.
    fn is_alive(&self, target: &Window) -> bool;

    /// What runs exports.
    fn exporter(&self) -> Exporter;

    /// Ends the platform's own loop (the tray's message loop).
    fn quit(&mut self);

    /// Asks the app's windows to close, as their own close button would.
    fn close_app(&mut self);
}

/// What the service process uses.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    /// Processor time since it started, every thread summed.
    pub cpu: Duration,
    /// Memory only it holds, bytes.
    pub memory: u64,
}

/// How long a processor-share reading averages over.
const USAGE_WINDOW: Duration = Duration::from_secs(1);

/// Clocks and output the service runs with.
#[derive(Clone)]
pub struct Deps {
    /// Monotonic clock for timing.
    pub clock: Arc<dyn Clock>,
    /// Wall clock for file names.
    pub wall: Arc<dyn WallClock>,
    /// Sound cues.
    pub cues: Arc<dyn CuePlayer>,
}

/// The camera's buffer caps: like the video buffer's, with the audio's extra time.
fn webcam_limits(config: &Config) -> Limits {
    Limits {
        max_age: audio_age(config),
        ..limits(config)
    }
}

/// The running service: the machine plus everything it drives.
pub struct Service<P: Platform> {
    machine: Machine,
    platform: P,
    deps: Deps,
    events: Sender<Event>,
    ring: Arc<Mutex<RingBuffer>>,
    audio_rings: BTreeMap<TrackKey, Arc<Mutex<AudioRing>>>,
    /// Each source track's tap and meter.
    outlets: Outlets,
    webcam_ring: Arc<Mutex<RingBuffer>>,
    saver: Saver,
    pipeline: Option<PipelineHandle>,
    audio: HashMap<u64, AudioHandle>,
    webcam: Option<WebcamHandle>,
    /// The camera stopped last, where it did not close in time.
    leaving: Option<Leaving>,
    replies: HashMap<RequestId, Sender<Response>>,
    next_request: RequestId,
    /// Foreground ticks seen, for the occasional disk check.
    ticks: u64,
    /// The clip drive was asked for its free space and has not answered: it is
    /// asked once at a time.
    measuring: bool,
    press: Option<Played>,
    /// The game the running pipeline captures; its packets are marked as its.
    pipeline_game: Game,
    /// The thumbnail each stopped pipeline kept, with its game, oldest first, for
    /// clips saved after it ended.
    kept: Vec<(Game, Bgra)>,
    /// What the compositor draws over the game; shared with the pipeline and camera.
    stage: Arc<Stage>,
    /// The last processor-time sample and the share it gave.
    usage: Mutex<(Option<(Timestamp, Duration)>, u16)>,
    /// Plays the scene's image sources into the stage.
    images: ImagePlayer,
    /// Whether it plays any: only while something is captured.
    images_on: bool,
    stopping: bool,
    /// Writes the library index cache off the control thread.
    index_writer: CacheWriter,
    /// Sends clips to the Recycle Bin off the control thread.
    recycling: RecycleWorker,
    /// What the machine asked to be told of later.
    timers: Timers<Event>,
    /// Writes beside clips off the control thread.
    writer: ClipWriter,
    /// The running export's stop flag and thread.
    export: Option<(Arc<AtomicBool>, JoinHandle<()>)>,
    /// Why the library could not be read, as last logged: it is tried for hours where
    /// a drive is away.
    unread: Option<String>,
}

impl<P: Platform> Service<P> {
    /// A service with `config`, ready to [`Service::run`]. `events` must be the
    /// sender of the channel `run` will read.
    pub fn new(config: Config, platform: P, deps: Deps, events: Sender<Event>) -> Self {
        let done = Mutex::new(events.clone());
        let saver = Saver::start(Arc::clone(&deps.clock), move |result| {
            if let Ok(tx) = done.lock() {
                let _ = tx.send(Event::Saved(result));
            }
        });
        let answer = events.clone();
        let answer_later = events.clone();
        let timers = Timers::start(move |event| {
            let _ = answer_later.send(event);
        });
        let recycling = RecycleWorker::start(platform.recycler(), move |job, clips| {
            let _ = answer.send(Event::Recycled { job, clips });
        });
        let tokens = glint_core::tokens::Tokens::builtin();
        let library_file = platform.library_file();
        let env = Env {
            default_clips_root: platform.default_clips_root(),
            last_clips_root: platform.last_clips_root(),
            undo: tokens.beats(tokens.motion.library.undo_beats),
            reference_dir: platform.reference_dir(),
            pace: glint_overlay::preview::Pace::of(&tokens),
        };
        // The first ask looks for an x264, which takes seconds: begun now where one
        // records, or the first game's start would wait for it.
        if config.encode.encoder == EncoderChoice::X264 {
            drop(platform.encoders());
        }
        let (machine, effects) = Machine::new(config, env, deps.clock.now());
        let stage = Arc::new(Stage::default());
        let deps_clock = Arc::clone(&deps.clock);
        let ring = Arc::new(Mutex::new(RingBuffer::new(limits(machine.config()))));
        let webcam_ring = Arc::new(Mutex::new(RingBuffer::new(webcam_limits(machine.config()))));
        let mut service = Self {
            machine,
            platform,
            deps,
            events,
            ring,
            audio_rings: BTreeMap::new(),
            outlets: Outlets::default(),
            webcam_ring,
            saver,
            pipeline: None,
            audio: HashMap::new(),
            webcam: None,
            leaving: None,
            replies: HashMap::new(),
            next_request: 0,
            ticks: 0,
            measuring: false,
            press: None,
            pipeline_game: Game::default(),
            kept: Vec::new(),
            images: ImagePlayer::start(Arc::clone(&stage), Arc::clone(&deps_clock)),
            images_on: false,
            stage,
            usage: Mutex::new((None, 0)),
            stopping: false,
            index_writer: CacheWriter::start(library_file),
            recycling,
            writer: ClipWriter::start(),
            export: None,
            unread: None,
            timers,
        };
        service.perform(effects);
        service
    }

    /// The compositor's stage: the scene and the camera's newest frame.
    pub fn stage(&self) -> &Arc<Stage> {
        &self.stage
    }

    /// Handles events until the machine asks to shut down, then finishes.
    pub fn run(mut self, events: &Receiver<Event>) {
        while let Ok(event) = events.recv() {
            if !self.handle(event) {
                break;
            }
        }
        self.shutdown();
    }

    /// Handles one event. Returns `false` when the service should stop.
    pub fn handle(&mut self, event: Event) -> bool {
        let input = match event {
            Event::Foreground(window) => {
                self.look(window);
                // Then the apps to hear, so a game armed just now has them too.
                let apps = self.machine.wanted_apps();
                if apps.is_empty() {
                    return !self.stopping;
                }
                Input::Apps(self.platform.running_apps(&apps))
            }
            Event::Hotkey {
                action,
                at,
                focused,
            } => Input::Hotkey {
                action,
                at,
                focused,
            },
            Event::Request(request, reply) => {
                self.next_request += 1;
                self.replies.insert(self.next_request, reply);
                Input::Request(self.next_request, request)
            }
            Event::Pipeline(id, event) => Input::Pipeline(id, event),
            Event::Audio(id, news) => Input::Audio(id, news),
            Event::Webcam(id, news) => Input::Webcam(id, news),
            Event::Saved(done) => Input::SaveDone {
                request: done.request,
                game: done.game,
                result: done.result,
            },
            Event::Config(result) => Input::Config(result),
            Event::Profiles(result) => Input::Profiles(result),
            Event::Tray(command) => Input::Tray(command),
            Event::Animations => Input::Animations,
            Event::Retry(generation) => Input::Retry(generation),
            Event::Release(generation) => Input::Release(generation),
            Event::Reference(id) => Input::Reference(id),
            Event::Tail(generation) => Input::Tail(generation),
            Event::ScreenshotDone(result) => Input::ScreenshotDone(result),
            Event::Preview(generation) => Input::Preview(generation),
            Event::LibraryCached(index) => Input::LibraryCached(index),
            Event::Library(index) => {
                self.unread = None;
                Input::Library(index)
            }
            Event::LibraryUnread(root, error) => {
                self.log_unread(error);
                Input::LibraryUnread { root }
            }
            Event::ReadLibrary(wait) => Input::ReadLibrary(wait),
            Event::ExportProgress {
                job,
                attempt,
                share,
            } => Input::ExportProgress {
                job,
                attempt,
                share,
            },
            Event::Exported { job, state } => {
                if let Some((_, thread)) = self.export.take() {
                    let _ = thread.join();
                }
                Input::Exported { job, state }
            }
            Event::UndoOver(id) => Input::UndoOver(id),
            Event::RecycleRest(id) => Input::RecycleRest(id),
            Event::Recycled { job, clips } => Input::Recycled { job, clips },
            Event::SidecarEdited {
                request,
                id,
                edit,
                result,
            } => Input::SidecarEdited {
                request,
                id,
                edit,
                result,
            },
            Event::EditsWritten { request, result } => Input::EditsWritten { request, result },
            Event::DiskFree(free) => {
                self.measuring = false;
                let Some(free) = free else {
                    return true;
                };
                Input::DiskFree(free)
            }
            Event::Folder(folder) => {
                self.show_folder(folder);
                return true;
            }
            Event::Clean => Input::Clean {
                now_unix_ms: self.deps.wall.now().unix_ms,
            },
            Event::Quit => Input::Quit,
        };
        self.dispatch(input);
        !self.stopping
    }

    /// The once-a-second look: what the buffer holds (for "buffer ready"), free disk
    /// space now and then, the main display, and the window in front.
    fn look(&mut self, window: Option<Window>) {
        let held = self.ring.lock().map(|r| r.stats().span).unwrap_or_default();
        self.dispatch(Input::Buffered(held));
        self.ticks = self.ticks.wrapping_add(1);
        if self.ticks % DISK_EVERY == 1 && !self.measuring {
            self.measure_drive();
        }
        self.dispatch(Input::MainDisplay(self.platform.main_display()));
        self.dispatch(Input::Foreground(window));
    }

    /// Logs why the library could not be read, once for each reason.
    fn log_unread(&mut self, error: String) {
        if self.unread.as_ref() != Some(&error) {
            tracing::warn!(%error, "library not read; it stands as it was");
            self.unread = Some(error);
        }
    }

    /// Stops capture, writes every queued clip, and ends the platform loop.
    pub fn shutdown(mut self) {
        if let Some(pipeline) = self.pipeline.take() {
            pipeline.stop();
        }
        for (_, track) in self.audio.drain() {
            track.stop();
        }
        if let Some(webcam) = self.webcam.take() {
            webcam.stop();
        }
        self.saver.finish();
        self.writer.finish();
        // A clip on its way to the Recycle Bin finishes its trip; the rest stay.
        self.recycling.finish();
        // A running export stops at its next frame and removes what it wrote.
        if let Some((stop, thread)) = self.export.take() {
            stop.store(true, Ordering::Relaxed);
            let _ = thread.join();
        }
        self.platform.quit();
        tracing::info!("service stopped");
    }

    /// Runs `order` on a thread of its own; its news comes back as events.
    fn start_export(&mut self, order: ExportOrder) {
        let run = self.platform.exporter();
        let stop = Arc::new(AtomicBool::new(false));
        let events = self.events.clone();
        let flag = Arc::clone(&stop);
        let job = order.job;
        let spawned = std::thread::Builder::new()
            .name("glint-export".into())
            .spawn(move || {
                let (mut told, mut on) = (0.0f32, 0u32);
                let mut progress = |attempt, share| {
                    if attempt != on || share - told >= PROGRESS_STEP {
                        (told, on) = (share, attempt);
                        let _ = events.send(Event::ExportProgress {
                            job,
                            attempt,
                            share,
                        });
                    }
                    !flag.load(Ordering::Relaxed)
                };
                // A strange file can make a decoder panic; the export ends all the same.
                let state = caught(|| run(&order, &mut progress))
                    .unwrap_or_else(|said| ExportState::Failed(Failure::Io(said)));
                let _ = events.send(Event::Exported { job, state });
            });
        match spawned {
            Ok(thread) => self.export = Some((stop, thread)),
            Err(error) => {
                tracing::warn!(%error, "export thread not started");
                let state = ExportState::Failed(Failure::Io(error.to_string()));
                self.dispatch(Input::Exported { job, state });
            }
        }
    }

    /// Does `work` on the clip drive off the control thread, after what was asked
    /// before it; its answer comes back as an event.
    fn write(&self, work: impl FnOnce() -> Event + Send + 'static) {
        let events = self.events.clone();
        self.writer.queue(move || {
            let _ = events.send(work());
        });
    }

    /// Applies `edit` to clip `id`'s sidecar off the control thread.
    fn edit_sidecar(&self, request: RequestId, root: PathBuf, id: ClipId, edit: ClipEdit) {
        self.write(move || {
            let result = caught(|| disk::edit_sidecar(&root, &id, &edit)).flatten();
            Event::SidecarEdited {
                request,
                id,
                edit,
                result,
            }
        });
    }

    /// Asks the clip drive for its free space off the control thread.
    fn measure_drive(&mut self) {
        let ask = self.platform.disk_free();
        let root = self.machine.clips_root();
        let events = self.events.clone();
        let asked = std::thread::Builder::new()
            .name("glint-drive".into())
            .spawn(move || {
                let free = caught(|| ask(&root)).ok().flatten();
                let _ = events.send(Event::DiskFree(free));
            });
        self.measuring = asked.is_ok();
    }

    /// Opens the folder asked for; one that could not be made is heard.
    fn show_folder(&mut self, folder: Result<PathBuf, String>) {
        match folder {
            Ok(path) => self.platform.open_folder(&path),
            Err(error) => {
                tracing::warn!(%error, "folder not opened");
                self.deps.cues.play(cue::FAILED);
            }
        }
    }

    /// The shared replay buffer.
    pub fn ring(&self) -> &Arc<Mutex<RingBuffer>> {
        &self.ring
    }

    /// The audio buffer for `key`, if that track ever ran.
    pub fn audio_ring(&self, key: &TrackKey) -> Option<&Arc<Mutex<AudioRing>>> {
        self.audio_rings.get(key)
    }

    /// The camera buffer.
    pub fn webcam_ring(&self) -> &Arc<Mutex<RingBuffer>> {
        &self.webcam_ring
    }

    /// The platform, for tests.
    pub fn platform(&self) -> &P {
        &self.platform
    }

    /// What `glint status` shows.
    pub fn status(&self) -> Status {
        let now = self.deps.clock.now();
        let used = self.platform.usage();
        let cpu_permille = used.map_or(0, |u| self.cpu_share(now, u.cpu));
        let facts = StatusFacts {
            displays: self.platform.displays(),
            windows: self.platform.windows(),
            sounding: self.platform.sounding(),
            devices: self.platform.devices(),
            inputs: self.platform.inputs(),
            encoders: self.platform.encoders(),
            cpu_permille,
            memory_mb: used.map_or(0, |u| {
                u32::try_from(u.memory / 1_000_000).unwrap_or(u32::MAX)
            }),
            buffer: self.ring.lock().map(|r| r.stats()).unwrap_or_default(),
            audio: self
                .audio_rings
                .iter()
                .map(|(key, ring)| {
                    let span = ring.lock().map(|r| r.stats().0).unwrap_or_default();
                    (key.clone(), span)
                })
                .collect(),
            webcam: self
                .webcam_ring
                .lock()
                .map(|r| r.stats().span)
                .unwrap_or_default(),
            now,
        };
        self.machine.status(&facts)
    }

    /// Answers `id` with the status, the sources listed again first where stale
    /// when the app shows them.
    fn reply_status(&mut self, id: RequestId, sources: bool) {
        if sources {
            self.platform.list_sources();
        }
        let status = self.status();
        self.reply(id, Response::Status(Box::new(status)));
    }

    /// The processor share since the sample before, once a window has passed;
    /// until then the last share.
    fn cpu_share(&self, now: Timestamp, cpu: Duration) -> u16 {
        let Ok(mut usage) = self.usage.lock() else {
            return 0;
        };
        let (last, share) = &mut *usage;
        match *last {
            Some((at, before)) if now.saturating_since(at) >= USAGE_WINDOW => {
                let cores = std::thread::available_parallelism().map_or(1, usize::from);
                *share = cpu_permille(cpu.saturating_sub(before), now.saturating_since(at), cores);
                *last = Some((now, cpu));
            }
            Some(_) => {}
            None => *last = Some((now, cpu)),
        }
        *share
    }

    fn facts(&self) -> Facts {
        Facts {
            now: self.deps.clock.now(),
            target_alive: self
                .machine
                .target()
                .is_none_or(|target| self.platform.is_alive(target)),
        }
    }

    /// Steps the machine with `input`, and with every input its effects answer with.
    fn dispatch(&mut self, input: Input) {
        let mut queue = VecDeque::from([input]);
        while let Some(input) = queue.pop_front() {
            let facts = self.facts();
            let effects = self.machine.step(input, facts);
            for effect in effects {
                if let Some(answer) = self.perform_one(effect) {
                    queue.push_back(answer);
                }
            }
        }
        // Capture ended and nothing took its place: nobody sees the scene.
        if self.images_on && !self.capturing() {
            self.play_images(&[]);
        }
    }

    fn capturing(&self) -> bool {
        matches!(self.machine.mode(), State::Armed | State::Recovering)
    }

    /// Plays the pictures `sources` show into the stage, in place of those before.
    fn play_images(&mut self, sources: &[Source]) {
        self.images_on = !sources.is_empty();
        self.images.show(images::wanted(sources));
    }

    fn perform(&mut self, effects: Vec<Effect>) {
        for effect in effects {
            if let Some(answer) = self.perform_one(effect) {
                self.dispatch(answer);
            }
        }
    }

    /// Carries out one effect; some answer with an input for the machine.
    fn perform_one(&mut self, effect: Effect) -> Option<Input> {
        match effect {
            Effect::Cue(name) => {
                let played = self.deps.cues.play(name);
                if name == cue::PRESS {
                    self.press = Some(played);
                }
            }
            Effect::Volume(volume) => self.deps.cues.set_volume(volume),
            Effect::Priority(priority) => self.platform.priority(priority),
            Effect::Tray(state) => self.platform.set_tray(state),
            Effect::RegisterHotkeys(wanted) => {
                let granted = self.platform.register_hotkeys(&wanted);
                return Some(Input::HotkeysGranted(granted));
            }
            Effect::StartPipeline {
                id,
                target,
                config,
                profile,
                held,
            } => self.run_pipeline(id, &target, &config, &profile, held),
            Effect::Overlay(event) => self.platform.overlay(event),
            Effect::Look(look) => self.platform.look(&look),
            Effect::OverlaySettings(settings, reduced) => {
                self.platform.overlay_settings(&settings, reduced);
            }
            Effect::ScanLibrary {
                root,
                previous,
                fresh,
            } => self.scan_library(root, previous, fresh),
            Effect::WriteIndex(index) => self.index_writer.write(*index),
            Effect::EditSidecar {
                request,
                root,
                id,
                edit,
            } => self.edit_sidecar(request, root, id, edit),
            Effect::WriteEdits {
                request,
                root,
                id,
                edits,
            } => self.write(move || {
                let result = caught(|| disk::write_edits(&root, &id, &edits)).flatten();
                Event::EditsWritten { request, result }
            }),
            Effect::Export(order) => self.start_export(*order),
            Effect::CancelExport => self.cancel_export(),
            Effect::Recycle { job, root, ids } => self.recycle(job, root, ids, false),
            Effect::RecycleRest { job, root, id } => self.recycle(job, root, vec![id], true),
            Effect::Hud(hud) => {
                tracing::debug!(?hud, "hud");
                self.platform.overlay_hud(hud);
            }
            Effect::OverlayDisplay(monitor) => self.platform.overlay_display(monitor),
            Effect::MeasureEncoderLoad => {
                return Some(Input::EncoderLoad(self.platform.encoder_load()));
            }
            Effect::SetScene(sources) => {
                self.stage.set_sources(&sources);
                if self.capturing() {
                    self.play_images(&sources);
                }
            }
            Effect::SaveReference { exe } => self.save_reference(&exe),
            Effect::WriteProfiles(profiles) => return Some(self.write_profiles(&profiles)),
            Effect::ReplyPreview { id, width, height } => self.reply_preview(id, width, height),
            Effect::StopPipeline(id) => self.stop_pipeline(id),
            Effect::StartAudio { id, spec } => self.run_audio(id, &spec),
            Effect::StopAudio(id) => self.stop_audio(id),
            Effect::AudioStrip { id, strip } => self.set_strip(id, &strip),
            Effect::MixSources { id, sources } => self.set_mix_sources(id, &sources),
            Effect::ReplyLevels { id, sources } => {
                if let Some(reply) = self.replies.remove(&id) {
                    let levels = crate::audio::levels(&self.outlets, &sources);
                    let _ = reply.send(Response::Levels(levels));
                }
            }
            Effect::StartWebcam { id, webcam } => self.run_webcam(id, &webcam),
            Effect::StopWebcam(id) => self.stop_webcam(id),
            Effect::ClearBuffer => self.clear_buffers(),
            Effect::BufferLimits(limits) => self.set_buffer_limits(limits),
            Effect::Save(order) => return self.save(*order),
            Effect::Screenshot { root, spares } => self.screenshot(root, spares),
            Effect::CopyFile(path) => self.platform.copy_file(path),
            Effect::Reply(id, response) => self.reply(id, response),
            Effect::ReplyStatus { id, sources } => self.reply_status(id, sources),
            Effect::OpenFolder(path) => self.write(move || {
                let made = std::fs::create_dir_all(&path);
                Event::Folder(made.map(|()| path).map_err(|e| e.to_string()))
            }),
            Effect::OpenApp(show) => self.platform.open_app(show),
            Effect::Schedule { after, timer } => self.schedule(after, timer),
            Effect::Signal(signal) => log(&signal),
            Effect::CloseApp => self.platform.close_app(),
            Effect::Shutdown => self.stopping = true,
        }
        None
    }

    fn cancel_export(&self) {
        if let Some((stop, _)) = &self.export {
            stop.store(true, Ordering::Relaxed);
        }
    }

    /// Stops pipeline `id` if it is the one running, keeping its last frame.
    fn stop_pipeline(&mut self, id: u64) {
        if self.pipeline.as_ref().is_some_and(|p| p.id() == id)
            && let Some(pipeline) = self.pipeline.take()
        {
            self.keep_preview(pipeline.stop());
        }
    }

    fn set_strip(&self, id: u64, strip: &glint_core::mixer::Strip) {
        if let Some(track) = self.audio.get(&id) {
            track.set_strip(strip);
        }
    }

    fn set_mix_sources(&self, id: u64, sources: &[TrackKey]) {
        if let Some(track) = self.audio.get(&id) {
            track.set_sources(sources);
        }
    }

    fn stop_audio(&mut self, id: u64) {
        if let Some(track) = self.audio.remove(&id) {
            track.stop();
        }
    }

    /// Stops camera `id` if it is the one running.
    fn stop_webcam(&mut self, id: u64) {
        if self.webcam.as_ref().is_some_and(|w| w.id() == id)
            && let Some(webcam) = self.webcam.take()
        {
            self.leaving = webcam.stop();
        }
    }

    /// Answers request `id`, if its asker still waits.
    fn reply(&mut self, id: RequestId, response: Response) {
        if let Some(reply) = self.replies.remove(&id) {
            let _ = reply.send(response);
        }
    }

    /// Starts pipeline `id` for `target`, stopping the one before.
    fn run_pipeline(
        &mut self,
        id: u64,
        target: &Window,
        config: &Config,
        profile: &Profile,
        held: Option<u32>,
    ) {
        if let Some(old) = self.pipeline.take() {
            self.keep_preview(old.stop());
        }
        self.pipeline_game = target.game();
        self.stage.set_sources(profile.sources());
        self.play_images(profile.sources());
        self.pipeline = Some(self.platform.start_pipeline(
            id,
            target,
            config,
            profile,
            held,
            Arc::clone(&self.stage),
            Arc::clone(&self.ring),
            self.events.clone(),
        ));
    }

    /// Reads the library under `root` off the control thread: only sidecars changed
    /// since `previous`, or since the cache. `fresh`: what is known goes ahead, before
    /// the clip drive is asked anything, and what writes cut short left is cleared.
    fn scan_library(&self, root: PathBuf, previous: Box<Index>, fresh: bool) {
        let events = self.events.clone();
        let cache = self.platform.library_file();
        let ahead = events.clone();
        let (under, unread) = (root.clone(), root.clone());
        let read = move || {
            let mut previous = *previous;
            if previous.entries.is_empty()
                && let Some(cached) = disk::load_cache(&cache)
                && cached.usable_for(&previous.root)
            {
                previous = cached;
            }
            if fresh {
                let _ = ahead.send(Event::LibraryCached(Box::new(previous.clone())));
                let swept = disk::sweep(&root, SystemTime::now());
                if swept > 0 {
                    tracing::info!(swept, "temporary files of unfinished writes removed");
                }
            }
            disk::scan(&root, &previous)
        };
        let spawned = std::thread::Builder::new()
            .name("glint-scan".into())
            .spawn(move || {
                let index = caught(read).map_err(std::io::Error::other).flatten();
                let _ = events.send(match index {
                    Ok(index) => Event::Library(Box::new(index)),
                    Err(error) => Event::LibraryUnread(under, error.to_string()),
                });
            });
        if let Err(error) = spawned {
            let error = format!("scan thread not started: {error}");
            let _ = self.events.send(Event::LibraryUnread(unread, error));
        }
    }

    /// Queues a trip to the Recycle Bin for the worker. `rest`: only what
    /// each clip whose video went left behind.
    fn recycle(&self, job: u64, root: PathBuf, ids: Vec<ClipId>, rest: bool) {
        self.recycling.send(RecycleJob {
            job,
            root,
            ids,
            rest,
        });
    }

    /// Writes the game's newest frame as its reference picture, off the control thread.
    fn save_reference(&self, exe: &str) {
        let dir = self.platform.reference_dir();
        let path = glint_core::paths::reference_file(&dir, exe);
        let frame = self
            .pipeline
            .as_ref()
            .and_then(PipelineHandle::game_preview);
        if let (Some(path), Some(frame)) = (path, frame) {
            // The pipeline answers between frames; encode and write off the
            // control thread.
            let _ = std::thread::Builder::new()
                .name("glint-reference".into())
                .spawn(move || {
                    let Ok(frame) = frame.recv_timeout(PREVIEW_WAIT) else {
                        return;
                    };
                    let written = crate::saver::png(&frame)
                        .ok_or_else(|| "not encoded".to_owned())
                        .and_then(|png| {
                            std::fs::create_dir_all(&dir)
                                .and_then(|()| atomic_write(&path, &png))
                                .map_err(|e| e.to_string())
                        });
                    match written {
                        Ok(()) => {
                            tracing::info!(path = %path.display(), "reference frame saved");
                        }
                        Err(error) => tracing::warn!(%error, "reference frame not saved"),
                    }
                });
        }
    }

    /// Writes the game's newest frame, at its own size, off the control thread.
    fn screenshot(&self, root: PathBuf, spares: [PathBuf; 2]) {
        let frame = self
            .pipeline
            .as_ref()
            .and_then(PipelineHandle::game_picture);
        let game = self.pipeline_game.clone();
        let time = self.deps.wall.now().local;
        self.write(move || {
            let roots = [vec![root], spares.to_vec()].concat();
            let written = caught(|| {
                let frame = frame.and_then(|rx| rx.recv_timeout(SCREENSHOT_WAIT).ok());
                let frame = frame.ok_or("no frame came")?;
                crate::saver::write_screenshot(&frame, &game.name, &roots, &time)
            });
            Event::ScreenshotDone(written.flatten().map(|file| (file, game)))
        });
    }

    /// Writes `profiles.toml` and says how it went; a failure is logged.
    fn write_profiles(&self, profiles: &Profiles) -> Input {
        let path = self.platform.profiles_path();
        // Its folder may have been deleted since the service made it.
        let folder = path.parent().map_or(Ok(()), std::fs::create_dir_all);
        let written = to_text(profiles)
            .map_err(|e| e.to_string())
            .and_then(|text| {
                folder
                    .and_then(|()| rewrite::<Profiles>(&path, &text))
                    .map_err(|e| e.to_string())
            });
        if let Err(error) = &written {
            tracing::warn!(%error, path = %path.display(), "profiles.toml not written");
        }
        Input::ProfilesWritten(written)
    }

    /// Answers request `id` with the newest pictures, fit to `width` by `height`.
    fn reply_preview(&mut self, id: RequestId, width: u32, height: u32) {
        if let Some(reply) = self.replies.remove(&id) {
            let game = self
                .pipeline
                .as_ref()
                .and_then(PipelineHandle::game_preview);
            let webcam = self.stage.webcam();
            let (_, sources) = self.stage.sources();
            let captures: Vec<(String, Receiver<Bgra>)> =
                glint_core::scene::captures_shown(&sources)
                    .into_iter()
                    .filter_map(|key| {
                        let rx = self.pipeline.as_ref()?.capture_preview(&key)?;
                        Some((key, rx))
                    })
                    .collect();
            // The pipeline answers between frames; wait off the control thread.
            let _ = std::thread::Builder::new()
                .name("glint-preview".into())
                .spawn(move || {
                    let image = |b: Bgra| {
                        let b = b.fit(width, height);
                        Image {
                            width: b.width,
                            height: b.height,
                            bgra: b.data.to_vec(),
                        }
                    };
                    let game = game
                        .and_then(|rx| rx.recv_timeout(PREVIEW_WAIT).ok())
                        .map(image);
                    let webcam = webcam.map(|w| image(w.value));
                    let captures = captures
                        .into_iter()
                        .filter_map(|(key, rx)| {
                            Some((key, image(rx.recv_timeout(PREVIEW_WAIT).ok()?)))
                        })
                        .collect();
                    let _ = reply.send(Response::Preview(Box::new(Preview {
                        game,
                        webcam,
                        captures,
                    })));
                });
        }
    }

    /// Starts audio track `id` into its ring, made on first use.
    fn run_audio(&mut self, id: u64, spec: &TrackSpec) {
        let age = audio_age(self.machine.config());
        let ring = Arc::clone(
            self.audio_rings
                .entry(spec.key.clone())
                .or_insert_with(|| Arc::new(Mutex::new(AudioRing::new(age)))),
        );
        let handle = self
            .platform
            .start_audio(id, spec, ring, &self.outlets, self.events.clone());
        self.audio.insert(id, handle);
    }

    /// Starts camera `id`, stopping the one before.
    fn run_webcam(&mut self, id: u64, webcam: &Webcam) {
        if let Some(old) = self.webcam.take() {
            self.leaving = old.stop();
        }
        self.webcam = Some(self.platform.start_webcam(
            id,
            webcam,
            Arc::clone(&self.webcam_ring),
            Arc::clone(&self.stage),
            self.leaving.take(),
            self.events.clone(),
        ));
    }

    /// Empties every buffer: video, each audio track, the camera.
    /// Empties every buffer. The frames kept for clips of ended games go too: no clip
    /// can show those games now.
    fn clear_buffers(&mut self) {
        if let Ok(mut ring) = self.ring.lock() {
            ring.clear();
        }
        self.kept = Vec::new();
        for ring in self.audio_rings.values() {
            if let Ok(mut ring) = ring.lock() {
                ring.clear();
            }
        }
        if let Ok(mut ring) = self.webcam_ring.lock() {
            ring.clear();
        }
    }

    /// Applies the buffer limits to every buffer.
    fn set_buffer_limits(&self, limits: Limits) {
        if let Ok(mut ring) = self.ring.lock() {
            ring.set_limits(limits);
        }
        let age = audio_age(self.machine.config());
        for ring in self.audio_rings.values() {
            if let Ok(mut ring) = ring.lock() {
                ring.set_max_age(age);
            }
        }
        if let Ok(mut ring) = self.webcam_ring.lock() {
            ring.set_limits(webcam_limits(self.machine.config()));
        }
    }

    /// Cuts the clip from every buffer and queues it; an empty buffer or a full queue
    /// answers at once. A span showing more than one game is a clip per game, each
    /// under its own name.
    fn save(&mut self, order: SaveOrder) -> Option<Input> {
        // The buffer as it stood at the press, however late the save is handled.
        let requested = Duration::from_secs(u64::from(order.seconds));
        let snapshot = self
            .ring
            .lock()
            .ok()
            .and_then(|ring| ring.snapshot_at(requested, order.pressed));
        let Some(snapshot) = snapshot else {
            return Some(Input::SaveDone {
                request: order.request,
                game: Game::default(),
                result: Err(Failure::BufferEmpty),
            });
        };
        let parts = snapshot.by_game();
        let spans: Vec<Range<Timestamp>> = parts
            .iter()
            .map(|(_, part)| span_of(part, order.pressed))
            .collect();
        let frame = snapshot.info.frame_duration();
        let markers = markers::place(&spans, frame, order.pressed, &order.markers);
        let parts = parts
            .into_iter()
            .zip(spans)
            .zip(markers)
            .rev()
            .map(|(((game, snapshot), span), markers)| {
                self.part(&order, game, snapshot, span, markers)
            })
            .collect();
        let job = SaveJob {
            parts,
            root: order.root,
            spares: order.spares,
            wall: self.deps.wall.now(),
            pressed: order.pressed,
            press_cue: self.press.take().unwrap_or_else(Played::never),
            encoder: order.encoder,
            settings: order.settings,
            request: order.request,
        };
        match self.saver.submit(job) {
            Ok(()) => None,
            Err(job) => Some(Input::SaveDone {
                request: job.request,
                game: Game::default(),
                result: Err(Failure::Busy),
            }),
        }
    }

    /// One game's clip of a save: its packets over `span`, with the audio and camera
    /// of that range and its `markers` (ms from its start).
    fn part(
        &self,
        order: &SaveOrder,
        game: Game,
        snapshot: Snapshot,
        span: Range<Timestamp>,
        markers: Vec<u64>,
    ) -> Part {
        let (from, to) = (span.start, span.end);
        let audio = order
            .tracks_of(&game)
            .iter()
            .filter_map(|track| {
                let ring = Arc::clone(self.audio_rings.get(&track.key)?);
                let cut = ring.lock().ok()?.cut(from, to)?;
                Some(TrackCut {
                    track: track.clone(),
                    cut,
                    ring,
                })
            })
            .collect();
        let webcam = order.webcam.as_ref().and_then(|camera| {
            let cut = self.webcam_ring.lock().ok()?.range(from, to)?;
            Some(WebcamCut {
                device: camera.device.clone(),
                encoder: camera.encoder.clone(),
                snapshot: cut,
                start: from,
            })
        });
        let thumbnail = self.thumbnail_of(&game);
        Part {
            game,
            snapshot,
            span,
            audio,
            webcam,
            markers,
            thumbnail,
        }
    }

    /// `game`'s newest frame: from the running pipeline if it captures `game`, else
    /// the one kept when its pipeline ended.
    fn thumbnail_of(&self, game: &Game) -> Option<Receiver<Bgra>> {
        let live = self
            .pipeline
            .as_ref()
            .filter(|_| self.pipeline_game == *game)
            .and_then(PipelineHandle::preview);
        live.or_else(|| {
            let (_, kept) = self.kept.iter().rev().find(|(g, _)| g == game)?;
            let (tx, rx) = mpsc::channel();
            let _ = tx.send(kept.clone());
            Some(rx)
        })
    }

    /// Keeps the stopped pipeline's last frame as its game's.
    fn keep_preview(&mut self, preview: Option<Bgra>) {
        let Some(frame) = preview else {
            return;
        };
        self.kept.retain(|(game, _)| *game != self.pipeline_game);
        self.kept.push((self.pipeline_game.clone(), frame));
        if self.kept.len() > KEPT_FRAMES {
            self.kept.remove(0);
        }
    }

    fn schedule(&self, after: Duration, timer: Timer) {
        let event = match timer {
            Timer::Retry(generation) => Event::Retry(generation),
            Timer::Reference(id) => Event::Reference(id),
            Timer::Tail(generation) => Event::Tail(generation),
            Timer::Preview(generation) => Event::Preview(generation),
            Timer::UndoOver(id) => Event::UndoOver(id),
            Timer::RecycleRest(id) => Event::RecycleRest(id),
            Timer::ReadLibrary(wait) => Event::ReadLibrary(wait),
            Timer::Clean => Event::Clean,
            Timer::Release(generation) => Event::Release(generation),
        };
        self.timers.after(after, event);
    }
}

/// A clip's range on the service clock: its first frame to the end of its last.
fn span_of(snapshot: &Snapshot, pressed: Timestamp) -> Range<Timestamp> {
    let from = snapshot.packets.first().map_or(pressed, |p| p.time);
    from..from + snapshot.span
}

/// A capture thread's news, sent on to the control loop as `wrap(id, news)`.
pub(crate) fn forward<N: 'static>(
    events: Sender<Event>,
    wrap: fn(u64, N) -> Event,
) -> impl Fn(u64, N) + Send + 'static {
    let events = Mutex::new(events);
    move |id, news| {
        if let Ok(tx) = events.lock() {
            let _ = tx.send(wrap(id, news));
        }
    }
}

/// One log line per signal.
#[expect(
    clippy::cognitive_complexity,
    reason = "a flat match, one log line per signal: the count is the tracing macros' expansion"
)]
fn log(signal: &Signal) {
    match signal {
        Signal::Armed {
            game,
            exe,
            pid,
            why,
        } => {
            tracing::info!(%game, %exe, pid, ?why, "arming");
        }
        Signal::Capturing {
            backend,
            stream,
            buffer_cleared,
        } => tracing::info!(%backend, ?stream, buffer_cleared, "capturing"),
        Signal::TargetGone { game, pid } => tracing::info!(
            %game,
            pid,
            "the captured window is gone; the buffer stays saveable"
        ),
        Signal::GameClosed => tracing::info!("the game closed; the buffer stays saveable"),
        Signal::WrongTarget { captured, focused } => {
            tracing::info!(%captured, %focused, "wrong target");
        }
        Signal::DisplayOffered { exe } => {
            tracing::info!(%exe, "window not captured; its display offered");
        }
        Signal::DisplayWithdrawn { exe } => {
            tracing::info!(%exe, "capture recovered; its display no longer offered");
        }
        Signal::DisplayTaken { exe } => tracing::info!(%exe, "captured by its display now"),
        Signal::Stalled(stalled) => tracing::info!(stalled, "capture stall state"),
        Signal::PipelineFinished => tracing::info!("pipeline finished"),
        Signal::PipelineFailed { error, retry_in } => {
            tracing::warn!(%error, ?retry_in, "pipeline failed");
        }
        Signal::SoftwareEncoder => {
            tracing::warn!("the encoder keeps failing; the software encoder takes over");
        }
        Signal::SaveFailed(failure) => tracing::warn!(?failure, "save failed"),
        Signal::ScreenshotFailed(error) => tracing::warn!(%error, "screenshot not saved"),
        Signal::NothingCaptured { focused, why } => {
            tracing::info!(?focused, ?why, "nothing captured to save");
        }
        Signal::Paused => tracing::info!("paused"),
        Signal::Resumed => tracing::info!("resumed; the buffer starts over"),
        Signal::Released => tracing::info!("nothing captured for a while; the buffers are let go"),
        Signal::ConfigChanged => tracing::info!("config changed"),
        Signal::ProfileApplied { name, cold } => {
            tracing::info!(profile = %name, cold, "profile applied");
        }
        Signal::ConfigRejected(error) => {
            tracing::warn!(%error, "config not applied; keeping the previous one");
        }
        Signal::HotkeyInvalid {
            action,
            text,
            error,
        } => tracing::warn!(?action, %text, %error, "hotkey not understood"),
        Signal::HotkeyTaken { action, combo } => {
            tracing::warn!(?action, %combo, "hotkey taken by another app");
        }
        Signal::HotkeyFreed { action, combo } => {
            tracing::info!(?action, %combo, "hotkey let go by the other app; it works now");
        }
        Signal::AudioStarted {
            name,
            source,
            backend,
        } => tracing::info!(%name, %source, %backend, "audio track recording"),
        Signal::AudioStopped { name, error } => {
            if let Some(error) = error {
                tracing::warn!(%name, %error, "audio track failed");
            } else {
                tracing::info!(%name, "audio track stopped");
            }
        }
        Signal::TrackSilent { name, silent } => tracing::info!(%name, silent, "track silence"),
        Signal::WebcamStarted { device, backend } => {
            tracing::info!(%device, %backend, "camera recording");
        }
        Signal::WebcamStopped { error } => {
            if let Some(error) = error {
                tracing::warn!(%error, "camera failed");
            } else {
                tracing::info!("camera stopped");
            }
        }
        Signal::Marker => tracing::info!("marker"),
        Signal::LibraryRead { clips } => tracing::info!(clips, "library read"),
        Signal::ClipsRecycled { count, cleaned } => {
            tracing::info!(count, cleaned, "clips to the Recycle Bin");
        }
        Signal::RecycleFailed(error) => {
            tracing::warn!(%error, "the Recycle Bin did not take a clip; it stays");
        }
        Signal::FilesLeft { id, left, again } => {
            tracing::warn!(%id, left, again, "a recycled clip left files behind");
        }
    }
}
