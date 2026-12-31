//! The service's decisions as a state machine. [`Machine::step`] takes one [`Input`] with the [`Facts`] of that moment
//! and returns the [`Effect`]s to carry out, in order. Nothing here waits, reads a
//! clock or touches the system; `crate::service` does all of that.

use std::borrow::Cow;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::time::Duration;

use glint_core::clock::Timestamp;
use glint_core::config::{
    CaptureMode, Config, Look, Overlay as OverlaySettings, Priority, ReducedMotion, TrackRole,
    Webcam,
};
use glint_core::edits::EditList;
use glint_core::events::{Hud, OverlayEvent};
use glint_core::games::{DESKTOP, Foreground, Reason, Verdict, can_retarget, classify};
use glint_core::hotkey::{Hotkey, HotkeyError};
use glint_core::ipc::{
    AppWindow, BufferStatus, Display, EncoderStatus, ExportState, Failure, HotkeyAction,
    HotkeyStatus, LENT, Perf, Problem, Request, Response, Saved, Show, State, Status, Target,
    TrackStatus, WebcamStatus,
};
use glint_core::layout::ClipPaths;
use glint_core::library::{ClipEdit, ClipId, Index};
use glint_core::media::{AudioCodec, Codec, Color, StreamInfo};
use glint_core::mixer::{self, Output, Strip};
use glint_core::profiles::{self, Change, Profile, Profiles};
use glint_core::ring::{Limits, Stats};
use glint_core::scene::{self, Source};
use glint_core::sidecar::Game;
use glint_core::signals::SILENT_AFTER;
use glint_encode::Settings;
use glint_overlay::preview::Pace;

use super::exports::{ExportOrder, Exports, ShareOrder};
use super::fallback::Fallback;
use super::library::{Library, Recycled};
use super::news::{AudioNews, PipelineError, PipelineEvent, STALL_AFTER, WebcamNews};
use super::preview::Preview;

pub use glint_core::profiles::{MAX_SCENES, MAX_SOURCES};

/// Cue names (tokens `sfx.cue.*`).
pub mod cue {
    /// Hotkey acknowledged.
    pub const PRESS: &str = "press";
    /// Capture started on a game.
    pub const ARMED: &str = "armed";
    /// A clip was written.
    pub const SAVED: &str = "saved";
    /// A clip was not written, or a hotkey could not act.
    pub const FAILED: &str = "failed";
    /// A marker was dropped.
    pub const MARKER: &str = "marker";
    /// The tray's menu, or its flyout, opened at a press.
    pub const SELECT: &str = "select";
    /// Something needs a look: wrong target, silence, low disk, drops, a stall.
    pub const WARN: &str = "warn";
    /// The mic was muted.
    pub const MUTE: &str = "mute";
    /// The mic was unmuted.
    pub const UNMUTE: &str = "unmute";
}

/// Identifies an audio track across restarts, so its buffer carries on.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum TrackKey {
    /// The captured game's sound.
    Game,
    /// The microphone.
    Mic,
    /// An app, by lowercase executable name.
    App(String),
    /// A clip track that mixes several sources, by its number.
    Mix(u8),
}

impl TrackKey {
    /// The track of a mixer source.
    pub fn of(source: &mixer::Source) -> TrackKey {
        match source {
            mixer::Source::Game => TrackKey::Game,
            mixer::Source::Mic => TrackKey::Mic,
            mixer::Source::App(exe) => TrackKey::App(exe.clone()),
        }
    }

    /// The mixer source it captures; `None` for a mix.
    pub fn source(&self) -> Option<mixer::Source> {
        match self {
            TrackKey::Game => Some(mixer::Source::Game),
            TrackKey::Mic => Some(mixer::Source::Mic),
            TrackKey::App(exe) => Some(mixer::Source::App(exe.clone())),
            TrackKey::Mix(_) => None,
        }
    }
}

/// What an audio track captures.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AudioTarget {
    /// A process and every process it started (process loopback).
    ProcessTree(u32),
    /// Everything the PC plays, but for the service's own cues.
    Everything,
    /// An input device, by name; empty is the one Windows has as its default.
    Input(String),
    /// The sound of these sources' tracks, mixed.
    Mix(Vec<TrackKey>),
}

/// An audio track to run.
#[derive(Clone, Debug, PartialEq)]
pub struct TrackSpec {
    /// Which track.
    pub key: TrackKey,
    /// What it records.
    pub role: TrackRole,
    /// Its name in clips.
    pub name: String,
    /// What it captures.
    pub target: AudioTarget,
    /// Its strip in the mixer in effect (unity for a mix).
    pub strip: Strip,
    /// AAC bitrate, bit/s.
    pub bitrate: u32,
}

/// A running app the config lists as a track: its root process.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunningApp {
    /// Executable, lowercase.
    pub exe: String,
    /// The root of its process tree.
    pub pid: u32,
    /// Display name.
    pub name: String,
}

/// Markers older than the buffer plus this are forgotten.
const MARKER_SLACK: Duration = Duration::from_secs(10);

/// A second game in front takes capture over once it has stayed there this long:
/// a glance at it does not move capture. The shell reports the window in
/// front each second, so this is the next report.
pub const FOLLOW_AFTER: Duration = Duration::from_millis(750);

/// How many games captured since the service started are remembered, to follow
/// back to quietly.
const MET: usize = 16;

/// First and longest wait before restarting a failed pipeline.
pub const RETRY: (Duration, Duration) = (Duration::from_secs(1), Duration::from_secs(30));

/// A top-level window as platform code sees it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Window {
    /// Facts the game rules judge.
    pub facts: Foreground,
    /// Display name (product name or executable stem).
    pub name: String,
    /// Process id.
    pub pid: u32,
    /// Platform window handle.
    pub handle: isize,
    /// Platform monitor handle for the window's monitor.
    pub monitor: isize,
}

impl Window {
    /// The desktop, captured when no game runs: no process, no window;
    /// platform code captures the main display for it.
    pub fn desktop() -> Self {
        Self {
            facts: Foreground {
                visible: true,
                covers_monitor: true,
                ..Foreground::default()
            },
            name: DESKTOP.to_owned(),
            ..Self::default()
        }
    }

    /// Whether this is [`Window::desktop`].
    pub fn is_desktop(&self) -> bool {
        self.pid == 0 && self.handle == 0 && self.facts.exe.is_empty()
    }

    /// Whether the scene's game source shows this capture: a game always; the
    /// desktop only while System's desktop capture is on, since a display source
    /// alone also captures it.
    pub fn shows_game(&self, desktop_capture: bool) -> bool {
        !self.is_desktop() || desktop_capture
    }

    /// The game as clip files name it.
    pub fn game(&self) -> Game {
        Game {
            name: self.name.clone(),
            exe: self.facts.exe.clone(),
        }
    }
}

/// The main display: the desktop is captured from it, and every recording is sized
/// against it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MainDisplay {
    /// Platform monitor handle.
    pub monitor: isize,
    /// Its size, pixels.
    pub size: (u32, u32),
    /// How often it shows a picture, Hz, where the system says.
    pub refresh: Option<u32>,
}

/// Tray icon look.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayState {
    /// Waiting for a game.
    Idle,
    /// Capturing.
    Armed,
    /// Paused by the user.
    Paused,
}

/// What the tray's icon and menu ask.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayCommand {
    /// The menu, or its flyout, opened at a press: the select cue.
    Opened,
    /// Open the app: a click on the icon, Open, or Clips in Glint.
    Show(Show),
    /// Stop capturing.
    Pause,
    /// Capture again.
    Resume,
    /// Open the clip folder in File Explorer.
    OpenClips,
    /// Stop the service.
    Quit,
}

/// A CLI request waiting for its answer; the shell keeps the connection.
pub type RequestId = u64;

/// Facts the shell gathers for each step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Facts {
    /// Now, on the service clock.
    pub now: Timestamp,
    /// Whether the captured window still exists (`true` when nothing is captured).
    pub target_alive: bool,
}

/// Facts that hold for the machine's whole life.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Env {
    /// The clip root when the config leaves it empty (`Videos\Glint`).
    pub default_clips_root: PathBuf,
    /// Where a clip goes that the default root does not take either (`Local\Glint`,
    /// Glint's own data): protection against ransomware may keep all of Videos.
    pub last_clips_root: PathBuf,
    /// How long a deleted clip can be taken back (the app's undo toast).
    pub undo: Duration,
    /// Where each game's reference frame is: the overlay's preview shows
    /// it on its card, read and never written.
    pub reference_dir: PathBuf,
    /// The overlay preview's pace, from the tokens.
    pub pace: Pace,
}

/// Something that happened, for the machine to decide about.
#[derive(Clone, Debug, PartialEq)]
pub enum Input {
    /// The main display as it is now, reported on every poll tick before the window in
    /// front (`None`: there is none).
    MainDisplay(Option<MainDisplay>),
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
    /// A CLI request.
    Request(RequestId, Request),
    /// News from pipeline `id`.
    Pipeline(u64, PipelineEvent),
    /// Answer to [`Effect::RegisterHotkeys`]: which ones Windows granted, in order.
    HotkeysGranted(Vec<bool>),
    /// Answer to [`Effect::Save`].
    SaveDone {
        /// The request that asked, if one did.
        request: Option<RequestId>,
        /// The game the clip is filed under: the one whose packets it holds,
        /// not necessarily the one targeted now.
        game: Game,
        /// The clip, or why not. With more than one game in the span, the newest.
        result: Result<Saved, Failure>,
    },
    /// Time to save the clip of press `generation`, which went on until now.
    Tail(u64),
    /// Answer to [`Effect::Screenshot`]: the picture's file and the game it shows, or
    /// why there is none.
    ScreenshotDone(Result<(PathBuf, Game), String>),
    /// `config.toml` changed: the new config, or why it cannot be used.
    Config(Result<Box<Config>, String>),
    /// `profiles.toml` changed (or was read at start): the profiles, or why they
    /// cannot be used.
    Profiles(Result<Box<Profiles>, String>),
    /// A tray menu choice.
    Tray(TrayCommand),
    /// Windows' animation effects were switched on or off.
    Animations,
    /// A scheduled pipeline restart (generation number).
    Retry(u64),
    /// Time to let the buffers go, if nothing was captured since release
    /// `generation` was scheduled.
    Release(u64),
    /// Time to save pipeline `id`'s reference frame.
    Reference(u64),
    /// Time for the next of overlay preview `generation`'s events.
    Preview(u64),
    /// What the video buffer holds now (the shell reports it every tick).
    Buffered(Duration),
    /// Free space where clips are saved, bytes (reported now and then).
    DiskFree(u64),
    /// Answer to [`Effect::MeasureEncoderLoad`]: the GPU video encoder's load from
    /// Glint, percent, if the system reports it.
    EncoderLoad(Option<f32>),
    /// The library as the last service left it, told by the first
    /// [`Effect::ScanLibrary`] before it reads (empty: nothing was kept).
    LibraryCached(Box<Index>),
    /// Answer to [`Effect::ScanLibrary`]: the library as read from disk.
    Library(Box<Index>),
    /// Answer to [`Effect::ScanLibrary`]: the library could not be read, so it stands
    /// as it is.
    LibraryUnread {
        /// The clip root it is under.
        root: PathBuf,
    },
    /// Time to read a library again that could not be read (which wait).
    ReadLibrary(u64),
    /// Answer to [`Effect::EditSidecar`].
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
    /// Answer to [`Effect::Recycle`] and [`Effect::RecycleRest`], whenever it comes:
    /// each clip's files as the shell found them afterwards.
    Recycled {
        /// The job it answers.
        job: u64,
        /// Its clips.
        clips: Vec<Recycled>,
    },
    /// Time to send again what a recycled clip left behind.
    RecycleRest(ClipId),
    /// Answer to [`Effect::WriteEdits`]: written, or why not.
    EditsWritten {
        /// The request that asked.
        request: RequestId,
        /// Written, or why not.
        result: Result<(), String>,
    },
    /// Answer to [`Effect::WriteProfiles`]: written, or why not.
    ProfilesWritten(Result<(), String>),
    /// Export `job` is `share` done (0 to 1).
    ExportProgress {
        /// Which export.
        job: u64,
        /// A share's encode, from 1; 0 for an export.
        attempt: u32,
        /// How far.
        share: f32,
    },
    /// Export `job` ended: written, failed or stopped (never `Running`).
    Exported {
        /// Which export.
        job: u64,
        /// How it ended.
        state: ExportState,
    },
    /// A deleted clip's undo time is over.
    UndoOver(ClipId),
    /// Time for the auto-clean; the wall clock now, ms since 1970 UTC.
    Clean {
        /// Now.
        now_unix_ms: i64,
    },
    /// News from audio track `id`.
    Audio(u64, AudioNews),
    /// News from webcam recording `id`.
    Webcam(u64, WebcamNews),
    /// The listed apps running now, sent each tick while any are listed.
    Apps(Vec<RunningApp>),
    /// Stop the service.
    Quit,
}

/// An audio track to put in a clip.
#[derive(Clone, Debug, PartialEq)]
pub struct SaveTrack {
    /// Which buffer to cut.
    pub key: TrackKey,
    /// What it recorded.
    pub role: TrackRole,
    /// Its name in the file.
    pub name: String,
    /// Gain it was recorded with.
    pub gain: f32,
    /// Played by default.
    pub default: bool,
    /// Its encoder, for the sidecar.
    pub encoder: String,
    /// The sources in it, by `mixer::Source::id`.
    pub sources: Vec<String>,
}

/// The camera recording to put beside a clip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SaveWebcam {
    /// Camera name.
    pub device: String,
    /// Its encoder, for the sidecar.
    pub encoder: String,
}

/// One clip to write. The shell cuts it from the buffer and hands it to the saver.
#[derive(Clone, Debug, PartialEq)]
pub struct SaveOrder {
    /// Each game's audio tracks, in file order, the newest captured last. What the
    /// buffer holds of a game was recorded by its own mixer.
    pub tracks: Vec<(Game, Vec<SaveTrack>)>,
    /// The camera recording, if the camera ran.
    pub webcam: Option<SaveWebcam>,
    /// Markers in the buffer; the shell keeps those inside the clip.
    pub markers: Vec<Timestamp>,
    /// The request that asked, if one did.
    pub request: Option<RequestId>,
    /// Seconds to save.
    pub seconds: u32,
    /// When it was asked for; the press cue played just before this order.
    pub pressed: Timestamp,
    /// Clips root.
    pub root: PathBuf,
    /// Where a clip goes that `root` does not take, in order.
    pub spares: [PathBuf; 2],
    /// Encoder backend, for the sidecar.
    pub encoder: String,
    /// Encoder settings, for the sidecar.
    pub settings: Settings,
}

impl SaveOrder {
    /// The audio tracks of `game`'s clip; the newest game's for one not known.
    pub fn tracks_of(&self, game: &Game) -> &[SaveTrack] {
        let own = self.tracks.iter().find(|(of, _)| of == game);
        own.or(self.tracks.last()).map_or(&[], |(_, tracks)| tracks)
    }
}

/// Something worth knowing happened: the shell logs it.
#[derive(Clone, Debug, PartialEq)]
pub enum Signal {
    /// A picture of the game was not saved. Carries the reason.
    ScreenshotFailed(String),
    /// A game's window could not be captured; its display was offered.
    DisplayOffered {
        /// Its executable.
        exe: String,
    },
    /// The display offer was withdrawn: capture recovered, so the window can be
    /// captured after all.
    DisplayWithdrawn {
        /// Its executable.
        exe: String,
    },
    /// The display offer was taken: the game is captured by its display from now on.
    DisplayTaken {
        /// Its executable.
        exe: String,
    },
    /// Capture is starting on a game.
    Armed {
        /// Display name.
        game: String,
        /// Executable.
        exe: String,
        /// Process id.
        pid: u32,
        /// Why detection took it for a game; `None` for the desktop, a retarget or
        /// a resume.
        why: Option<Reason>,
    },
    /// The encoder is running.
    Capturing {
        /// Encoder backend.
        backend: String,
        /// The stream.
        stream: StreamInfo,
        /// Whether the buffer was cleared for a different stream.
        buffer_cleared: bool,
    },
    /// The captured window no longer exists; the buffer stays saveable.
    TargetGone {
        /// Display name.
        game: String,
        /// Process id.
        pid: u32,
    },
    /// Capture reported the game closed; the buffer stays saveable.
    GameClosed,
    /// A different game is focused than the one captured.
    WrongTarget {
        /// Captured executable.
        captured: String,
        /// Focused executable.
        focused: String,
    },
    /// Capture stalled (`true`) or recovered (`false`).
    Stalled(bool),
    /// A pipeline ended because it was asked to or ran out of frames.
    PipelineFinished,
    /// A pipeline failed and will be retried.
    PipelineFailed {
        /// What went wrong.
        error: String,
        /// When the retry runs.
        retry_in: Duration,
    },
    /// The encoder kept failing: the software one records from the next start.
    SoftwareEncoder,
    /// A save could not be done.
    SaveFailed(Failure),
    /// A save found nothing captured: what had focus then, and detection's verdict
    /// on it, so a game it missed shows in the log.
    NothingCaptured {
        /// The focused executable, if any.
        focused: Option<String>,
        /// Why detection did not take it for a game.
        why: Option<Reason>,
    },
    /// Capture paused by the user.
    Paused,
    /// Capture resumed; the buffer starts over.
    Resumed,
    /// Nothing was captured for a while: the buffers were let go.
    Released,
    /// A new config is in use.
    ConfigChanged,
    /// A profile change took effect.
    ProfileApplied {
        /// The game's name; empty for the default profile.
        name: String,
        /// Whether it restarted the encoder.
        cold: bool,
    },
    /// A config edit could not be used; the previous one stays.
    ConfigRejected(String),
    /// A hotkey in the config is not understood.
    HotkeyInvalid {
        /// Which one.
        action: HotkeyAction,
        /// What the config says.
        text: String,
        /// Why it is not understood.
        error: String,
    },
    /// Another app holds a hotkey.
    HotkeyTaken {
        /// Which one.
        action: HotkeyAction,
        /// The combination.
        combo: String,
    },
    /// Another app let go of a hotkey: it works now.
    HotkeyFreed {
        /// Which one.
        action: HotkeyAction,
        /// The combination.
        combo: String,
    },
    /// An audio track is recording.
    AudioStarted {
        /// Its name.
        name: String,
        /// What it captures.
        source: String,
        /// Its encoder.
        backend: String,
    },
    /// An audio track stopped; `error` says why when it was not asked to.
    AudioStopped {
        /// Its name.
        name: String,
        /// Why, if it failed.
        error: Option<String>,
    },
    /// An audio track went silent or has sound again.
    TrackSilent {
        /// Its name.
        name: String,
        /// Silent now.
        silent: bool,
    },
    /// The camera is recording.
    WebcamStarted {
        /// Camera name.
        device: String,
        /// Its encoder.
        backend: String,
    },
    /// The camera stopped; `error` says why when it was not asked to.
    WebcamStopped {
        /// Why, if it failed.
        error: Option<String>,
    },
    /// A marker was dropped.
    Marker,
    /// The library was read: this many clips and exports.
    LibraryRead {
        /// How many.
        clips: usize,
    },
    /// Clips went to the Recycle Bin: deleted by the user, or by the auto-clean.
    ClipsRecycled {
        /// How many.
        count: usize,
        /// By the auto-clean.
        cleaned: bool,
    },
    /// The Recycle Bin did not take a clip's video; the clip stays where it is.
    RecycleFailed(String),
    /// A clip's video went to the Recycle Bin and `left` of its other files did not.
    /// They never show as a clip.
    FilesLeft {
        /// The clip.
        id: ClipId,
        /// How many files stayed.
        left: usize,
        /// They are sent again; `false` once the tries are over.
        again: bool,
    },
}

/// Timers the machine asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Timer {
    /// Restart a failed pipeline (generation number).
    Retry(u64),
    /// Save the game's reference frame, if pipeline `id` still runs.
    Reference(u64),
    /// Save the clip of press `generation`, which goes on until then.
    Tail(u64),
    /// The next of overlay preview `generation`'s events.
    Preview(u64),
    /// A deleted clip's undo time is over.
    UndoOver(ClipId),
    /// Send again what a recycled clip left behind.
    RecycleRest(ClipId),
    /// Read the library again, which could not be read (which wait).
    ReadLibrary(u64),
    /// The auto-clean.
    Clean,
    /// Let the buffers go, if nothing was captured since.
    Release(u64),
}

/// When the first reference frame of a capture is saved: after the game has drawn
/// a few seconds, past any loading flash.
pub const REFERENCE_FIRST: Duration = Duration::from_secs(5);
/// How often the reference frame is refreshed while capturing.
pub const REFERENCE_EVERY: Duration = Duration::from_secs(300);

/// Something for the shell to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    /// Play a cue. The shell remembers the latest press cue for the next save's
    /// acknowledgement time.
    Cue(&'static str),
    /// Master volume, 0 to 1.
    Volume(f32),
    /// Run the service, and the encoder's own program where it runs as one, at this
    /// priority.
    Priority(Priority),
    /// Show this tray state.
    Tray(TrayState),
    /// Replace the registered hotkeys; answer with [`Input::HotkeysGranted`].
    RegisterHotkeys(Vec<(HotkeyAction, Hotkey)>),
    /// Start capturing `target` as pipeline `id`.
    StartPipeline {
        /// Pipeline id; its news carries it.
        id: u64,
        /// What to capture.
        target: Box<Window>,
        /// The config to capture and encode with.
        config: Box<Config>,
        /// The game's profile: output size and rate, and the scene to composite.
        profile: Box<Profile>,
        /// The frame rate of what the buffer holds of this game, to go on with.
        held: Option<u32>,
    },
    /// Show this scene from the next frame on (a hot change).
    SetScene(Vec<Source>),
    /// Write `profiles.toml` (atomically); answer with [`Input::ProfilesWritten`].
    WriteProfiles(Box<Profiles>),
    /// Show an event on the overlay. Its cue is a separate [`Effect::Cue`].
    Overlay(OverlayEvent),
    /// The overlay's settings, and whether reduced motion is asked for (`None`:
    /// follow Windows).
    OverlaySettings(Box<OverlaySettings>, Option<bool>),
    /// The theme and the font the overlay and the tray's menu are drawn in.
    Look(Box<Look>),
    /// The mini HUD's state, or `None` to take it away.
    Hud(Option<Hud>),
    /// The captured game is on this monitor now (its platform handle): the overlay
    /// goes there. A pipeline's start says so itself.
    OverlayDisplay(isize),
    /// Read the encoder's load; answer with [`Input::EncoderLoad`]. Asked only while
    /// the mini HUD is on and capture runs, so it costs nothing otherwise. The HUD no
    /// longer shows it; the System tab's performance page does.
    MeasureEncoderLoad,
    /// Read the library under `root` on a thread of its own, sidecars whose stamp
    /// differs from `previous` only (or from the index cache, when `previous` is
    /// empty); answer with [`Input::Library`], or [`Input::LibraryUnread`].
    ScanLibrary {
        /// The clip root.
        root: PathBuf,
        /// The index as it stands.
        previous: Box<Index>,
        /// Nothing was read there yet: what is known goes ahead as
        /// [`Input::LibraryCached`], and what writes cut short left is cleared.
        fresh: bool,
    },
    /// Write the index cache.
    WriteIndex(Box<Index>),
    /// Apply `edit` to clip `id`'s sidecar, atomically; answer with
    /// [`Input::SidecarEdited`].
    EditSidecar {
        /// The request that asked.
        request: RequestId,
        /// The clip root.
        root: PathBuf,
        /// Which clip.
        id: ClipId,
        /// What changes.
        edit: ClipEdit,
    },
    /// Move these clips and their companion files to the Recycle Bin, never further,
    /// each clip in an operation of its own, video first, off the control
    /// thread; answer with [`Input::Recycled`] for `job`.
    Recycle {
        /// Its number.
        job: u64,
        /// The clip root.
        root: PathBuf,
        /// The clips.
        ids: Vec<ClipId>,
    },
    /// Move what clip `id` left behind to the Recycle Bin, never its video: nothing
    /// at all if its video is back. Answer with [`Input::Recycled`] for `job`.
    RecycleRest {
        /// Its number.
        job: u64,
        /// The clip root.
        root: PathBuf,
        /// The clip.
        id: ClipId,
    },
    /// Write `edits` beside clip `id` as its edit list, atomically; answer
    /// with [`Input::EditsWritten`].
    WriteEdits {
        /// The request that asked.
        request: RequestId,
        /// The clip root.
        root: PathBuf,
        /// Which clip.
        id: ClipId,
        /// The edits.
        edits: Box<EditList>,
    },
    /// Run an export on a thread of its own; news comes back as
    /// [`Input::ExportProgress`] and [`Input::Exported`].
    Export(Box<ExportOrder>),
    /// Stop the running export; it ends as [`ExportState::Cancelled`].
    CancelExport,
    /// Save the game's newest frame, without the scene, as its reference.
    SaveReference {
        /// The game's executable, which names the file.
        exe: String,
    },
    /// Answer a request with the newest preview frames, fitted within a size.
    ReplyPreview {
        /// The request.
        id: RequestId,
        /// Widest frame.
        width: u32,
        /// Tallest frame.
        height: u32,
    },
    /// Stop pipeline `id` and wait for it.
    StopPipeline(u64),
    /// Start audio track `id` into the buffer for `spec.key`, from now.
    StartAudio {
        /// Track id; its news carries it.
        id: u64,
        /// What to record.
        spec: TrackSpec,
    },
    /// Stop audio track `id` and wait for it.
    StopAudio(u64),
    /// Change a running track's strip (a hot change).
    AudioStrip {
        /// Track id.
        id: u64,
        /// The new strip.
        strip: Strip,
    },
    /// Change which sources a running mix reads (a hot change).
    MixSources {
        /// Track id.
        id: u64,
        /// The sources' tracks.
        sources: Vec<TrackKey>,
    },
    /// Answer a request with these source tracks' levels since the last ask, each
    /// named by its mixer source.
    ReplyLevels {
        /// The request.
        id: RequestId,
        /// Each running source's track and its name in the reply.
        sources: Vec<(TrackKey, String)>,
    },
    /// Start recording the camera as `id`.
    StartWebcam {
        /// Recording id; its news carries it.
        id: u64,
        /// Which camera and how.
        webcam: Webcam,
    },
    /// Stop camera recording `id` and wait for it.
    StopWebcam(u64),
    /// Empty the replay buffer: video, every audio track and the camera.
    ClearBuffer,
    /// New caps for the replay buffer.
    BufferLimits(Limits),
    /// Cut a clip from the buffer and write it; answer with [`Input::SaveDone`].
    Save(Box<SaveOrder>),
    /// Save the game's newest frame as a picture under `root`, or where that does not
    /// take it, under a spare; answer with [`Input::ScreenshotDone`].
    Screenshot {
        /// Clips root.
        root: PathBuf,
        /// Where the picture goes that `root` does not take, in order.
        spares: [PathBuf; 2],
    },
    /// Put a file on the clipboard, to be pasted as one.
    CopyFile(PathBuf),
    /// Answer a request.
    Reply(RequestId, Response),
    /// Answer a request with [`Machine::status`], the sources listed again first
    /// where stale when `sources`.
    ReplyStatus {
        /// The request.
        id: RequestId,
        /// Whether the app shows the sources now.
        sources: bool,
    },
    /// Open a folder in the file manager, creating it first.
    OpenFolder(PathBuf),
    /// Open the app, or bring it forward, showing there.
    OpenApp(Show),
    /// Feed `timer` back as an input after `after`.
    Schedule {
        /// How long to wait.
        after: Duration,
        /// What to feed back.
        timer: Timer,
    },
    /// Log, and later show.
    Signal(Signal),
    /// Close the app's windows: the user quit Glint from the tray, so nothing of
    /// it should stay open (the app would otherwise start the service again).
    CloseApp,
    /// Stop: finish every queued clip, then end the shell.
    Shutdown,
}

/// The replay buffer's caps from the config.
pub fn limits(config: &Config) -> Limits {
    Limits {
        max_age: Duration::from_secs(u64::from(config.buffer.seconds)),
        max_bytes: usize::try_from(u64::from(config.buffer.max_mb) * 1024 * 1024)
            .unwrap_or(usize::MAX),
    }
}

/// The audio buffers' age cap: the video's plus one keyframe interval and a second,
/// so the oldest GOP a clip can start on still has audio and its priming packet.
pub fn audio_age(config: &Config) -> Duration {
    Duration::from_secs(u64::from(config.buffer.seconds) + 1)
        + Duration::from_secs_f64(config.encode.keyframe_seconds)
}

/// Facts for [`Machine::status`] that the shell holds.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StatusFacts {
    /// The video buffer.
    pub buffer: Stats,
    /// Time each audio buffer holds.
    pub audio: Vec<(TrackKey, Duration)>,
    /// Time the camera buffer holds.
    pub webcam: Duration,
    /// Now.
    pub now: Timestamp,
    /// The service's share of the machine's processors, thousandths.
    pub cpu_permille: u16,
    /// The service's memory, MB.
    pub memory_mb: u32,
    /// The displays connected now, the main one first.
    pub displays: Vec<Display>,
    /// The apps with a window that can be captured.
    pub windows: Vec<AppWindow>,
    /// The apps with sound open.
    pub sounding: Vec<AppWindow>,
    /// The video capture devices by name.
    pub devices: Vec<String>,
    /// The video encoders this machine has.
    pub encoders: Vec<glint_core::ipc::EncoderOffer>,
    /// The audio input devices by name.
    pub inputs: Vec<String>,
}

/// The share of `cores` processors that `cpu` processor time over `wall` is,
/// thousandths (0 over no time).
pub fn cpu_permille(cpu: Duration, wall: Duration, cores: usize) -> u16 {
    let wall = wall.as_secs_f64() * cores.max(1) as f64;
    if wall <= 0.0 {
        return 0;
    }
    (cpu.as_secs_f64() / wall * 1000.0)
        .round()
        .clamp(0.0, 1000.0) as u16
}

/// The last two names of `folder` (`Videos\Glint`): what a card has room for.
fn short_name(folder: &Path) -> String {
    let names = folder.components().count();
    let last: PathBuf = folder.components().skip(names.saturating_sub(2)).collect();
    last.display().to_string()
}

/// A duration in whole µs, held to `u32`.
fn us(d: Duration) -> u32 {
    u32::try_from(d.as_micros()).unwrap_or(u32::MAX)
}

/// `busy` over `of`, thousandths (0 over nothing).
fn permille(busy: Duration, of: Duration) -> u16 {
    if of.is_zero() {
        return 0;
    }
    (busy.as_secs_f64() / of.as_secs_f64() * 1000.0)
        .round()
        .clamp(0.0, f64::from(u16::MAX)) as u16
}

/// A failed track or camera waits this long before trying again.
pub const SOURCE_RETRY: Duration = Duration::from_secs(5);
/// A track lost after it had recorded for longer than that waits only this long, the
/// first time: its device changed, and there is another by the next tick.
const SOURCE_LOST: Duration = Duration::from_millis(250);

/// The app's program: its window is who the save keys are lent to.
const APP: &str = "glint-app.exe";

/// While another program holds a hotkey, the keys are asked for again this often.
pub const HOTKEY_RETRY: Duration = Duration::from_secs(10);

/// An audio track the machine runs, or ran and keeps in clips.
#[derive(Clone, Debug)]
struct AudioTrackState {
    spec: TrackSpec,
    /// The running track, if any.
    id: Option<u64>,
    /// What its source reported it captures.
    source: String,
    backend: String,
    codec: Option<AudioCodec>,
    silent: bool,
    /// Silent, and not told yet: many games mute themselves behind another window.
    /// Holds when the game came back in front still silent, as a stall's does.
    silent_away: Option<Option<Timestamp>>,
    /// Since when it records, while it does.
    since: Option<Timestamp>,
    /// Why it failed, and when it is tried again.
    failed: Option<(String, Timestamp)>,
    /// The buffer reaches back to where it recorded, so clips include it.
    recorded: bool,
    /// When it last did.
    ran: Timestamp,
    /// Time spent on it per second of sound, thousandths.
    busy_permille: u16,
}

impl AudioTrackState {
    /// A track for `spec` that has not started yet.
    fn new(spec: TrackSpec, now: Timestamp) -> Self {
        Self {
            spec,
            id: None,
            source: String::new(),
            backend: String::new(),
            codec: None,
            silent: false,
            silent_away: None,
            since: None,
            failed: None,
            recorded: false,
            ran: now,
            busy_permille: 0,
        }
    }

    /// Whether its silence is trouble: a game's is, unless it is recorded silent. A
    /// quiet PC with no game running is not.
    fn should_sound(&self) -> bool {
        self.spec.role == TrackRole::Game
            && self.spec.target != AudioTarget::Everything
            && self.spec.strip.level() > 0.0
    }
}

/// A press whose clip goes on after it.
#[derive(Debug)]
struct Tail {
    pressed: Timestamp,
    /// How far back before the press the clip begins, seconds.
    seconds: u32,
}

/// The camera recording.
#[derive(Clone, Debug)]
struct WebcamState {
    settings: Webcam,
    id: Option<u64>,
    device: String,
    backend: String,
    stream: Option<StreamInfo>,
    failed: Option<(String, Timestamp)>,
    /// It runs, whether or not it is also a file of its own.
    live: bool,
    recorded: bool,
}

/// What makes a stream, as the settings ask for it.
type Asked = (profiles::Output, Codec, Color);

/// What the buffer's stream was recorded of.
#[derive(Clone, Debug)]
struct Buffered {
    game: Game,
    asked: Asked,
    /// Frames per second.
    fps: u32,
    /// The main display's size as it began, which it was sized against.
    canvas: Option<(u32, u32)>,
}

/// The service's state. See the module docs.
#[derive(Debug)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent latches, each set and cleared at its own moment; the mode is `State`"
)]
pub struct Machine {
    config: Config,
    env: Env,
    out: Vec<Effect>,
    alive: bool,
    now: Timestamp,
    tracks: Vec<AudioTrackState>,
    /// The mixer each game was last recorded with, the newest captured last.
    mixers: Vec<(Game, Vec<(mixer::Source, Strip)>)>,
    apps: Vec<RunningApp>,
    next_source: u64,
    webcam: Option<WebcamState>,
    markers: VecDeque<Timestamp>,
    mode: State,
    target: Option<Window>,
    last_target: Option<Window>,
    /// The mic Windows had as its default when this recording first opened it.
    default_mic: Option<String>,
    /// The process whose captured window vanished, until another game arms: the
    /// same game back in a new window is followed quietly.
    gone: Option<u32>,
    /// Its capture said that the game's window closed, and no tick has come since: the
    /// next one counts as that which finds it gone.
    closed: bool,
    focused: Option<Window>,
    pipeline: Option<u64>,
    next_id: u64,
    /// The main display, as last told.
    main: Option<MainDisplay>,
    /// Its size as the running pipeline started.
    canvas: Option<(u32, u32)>,
    encoder: Option<(EncoderStatus, Settings)>,
    last_encoder: Option<(String, Settings)>,
    /// The newest stream in the buffer, until the buffer is emptied.
    stream: Option<Buffered>,
    /// When a game's capture last ended, while what it left may be in the buffer.
    played: Option<Timestamp>,
    announced: bool,
    stalled: bool,
    pipeline_error: Option<String>,
    wrong_target: Option<String>,
    /// The apps already flagged as a wrong target while this one is captured: each
    /// is flagged once, not again each time the user switches back to it.
    warned: Vec<String>,
    /// A second game in front (its process) and when it came: capture follows it
    /// once it has stayed [`FOLLOW_AFTER`].
    front: Option<(u32, Timestamp)>,
    /// Where the captured game is in front now (its window and monitor), when that is
    /// not where it is captured, and since when: capture follows once it has stayed.
    moved: Option<((isize, isize), Timestamp)>,
    /// The target was picked by hand and is no game: it stays until it closes, and
    /// a game in front is only flagged.
    held: bool,
    /// Games whose capture started since the service started (process and
    /// executable), newest last: following back to one is quiet.
    met: Vec<(u32, String)>,
    /// The game whose display is offered now, its window not captured.
    /// Withdrawn when capture recovers: the window can be captured after all.
    display_offer: Option<String>,
    /// Capture stalled while the game was not in front, and has not counted yet: a
    /// game that stops drawing behind another window is not a window that cannot
    /// be captured. Holds when the game came back in front still
    /// stalled; it counts once it has stayed [`STALL_AFTER`] so.
    stall_away: Option<Option<Timestamp>>,
    /// Games offered their display since the service started, each offered once.
    display_offered: Vec<String>,
    retry_delay: Duration,
    /// The encoder's failures in a row, and whether the software one took over.
    fallback: Fallback,
    retry_generation: u64,
    /// Counts capture's starts and stops: a release scheduled before the latest
    /// is stale.
    release_generation: u64,
    /// When capture stopped, while the buffers wait to be let go.
    idle_since: Option<Timestamp>,
    hotkeys: Vec<HotkeyStatus>,
    hotkey_problems: Vec<Problem>,
    wanted_hotkeys: Vec<(HotkeyAction, Hotkey)>,
    /// When they were last asked for.
    hotkeys_asked: Timestamp,
    /// The save keys are the app's window's until then.
    lent: Option<Timestamp>,
    config_error: Option<String>,
    profiles: Profiles,
    profiles_error: Option<String>,
    /// The last few profiles written, newest last, until the file is read back
    /// holding the newest.
    written: VecDeque<Profiles>,
    /// Who asked for the change being written, and the profiles before it.
    changing: Option<(RequestId, Profiles)>,
    last_save: Option<Saved>,
    started: Timestamp,
    /// What the video buffer held at the last tick.
    buffered: Duration,
    /// "Buffer ready" was told for this capture.
    ready_told: bool,
    /// Dropped frames at the last progress report.
    dropped_seen: u64,
    /// Low disk was warned about, until space comes back.
    low_disk: bool,
    /// The capture starting comes from the retarget hotkey.
    retargeted: bool,
    /// Frames were dropped at the last progress report: the HUD's light is warm
    /// until one comes without.
    dropping: bool,
    /// Taking and encoding a frame, each, over the last second.
    frame_cost: Option<(Duration, Duration)>,
    /// The encoder's load, percent, at the last reading.
    hud_load: Option<f32>,
    /// What the HUD was last told to show.
    hud_shown: Option<Hud>,
    /// The overlay's live preview.
    preview: Preview,
    /// Saves asked for and not yet answered: of the shell, and the one that goes on.
    saving: usize,
    /// The save whose clip goes on after its press.
    tail: Option<Tail>,
    /// Which press [`Timer::Tail`] is for.
    tail_generation: u64,
    /// The clip library.
    library: Library,
    /// Edit lists and exports.
    exports: Exports,
}

/// Below this much free space where clips go, the overlay warns.
pub const LOW_DISK: u64 = 5 << 30;
/// The warning comes back only after space rose above this and fell again.
pub const LOW_DISK_CLEAR: u64 = 8 << 30;
/// Profiles written that are remembered while the file is read back: more than the
/// edits that can come between a read of the file and its news.
const WRITTEN: usize = 8;
/// Dropped frames between two progress reports (five seconds) worth a warning.
pub const DROPPED_MIN: u64 = 6;

impl Machine {
    /// A machine started at `now`, and the effects that set the shell up.
    pub fn new(config: Config, env: Env, now: Timestamp) -> (Self, Vec<Effect>) {
        let config = config.sanitized();
        let mut machine = Self {
            config,
            env,
            out: Vec::new(),
            alive: true,
            now,
            tracks: Vec::new(),
            mixers: Vec::new(),
            apps: Vec::new(),
            next_source: 0,
            webcam: None,
            markers: VecDeque::new(),
            mode: State::Idle,
            target: None,
            last_target: None,
            default_mic: None,
            gone: None,
            closed: false,
            focused: None,
            pipeline: None,
            next_id: 0,
            main: None,
            canvas: None,
            encoder: None,
            last_encoder: None,
            stream: None,
            played: None,
            announced: false,
            stalled: false,
            pipeline_error: None,
            wrong_target: None,
            moved: None,
            warned: Vec::new(),
            front: None,
            held: false,
            met: Vec::new(),
            display_offer: None,
            stall_away: None,
            display_offered: Vec::new(),
            retry_delay: RETRY.0,
            fallback: Fallback::default(),
            retry_generation: 0,
            release_generation: 0,
            idle_since: None,
            hotkeys: Vec::new(),
            hotkey_problems: Vec::new(),
            wanted_hotkeys: Vec::new(),
            hotkeys_asked: now,
            lent: None,
            config_error: None,
            profiles: Profiles::default(),
            profiles_error: None,
            written: VecDeque::new(),
            changing: None,
            last_save: None,
            started: now,
            buffered: Duration::ZERO,
            ready_told: false,
            dropped_seen: 0,
            low_disk: false,
            retargeted: false,
            dropping: false,
            frame_cost: None,
            hud_load: None,
            hud_shown: None,
            preview: Preview::default(),
            saving: 0,
            tail: None,
            tail_generation: 0,
            library: Library::new(PathBuf::new(), Duration::ZERO),
            exports: Exports::default(),
        };
        machine.library = Library::new(machine.clips_root(), machine.env.undo);
        machine.library.scan(now, &mut machine.out);
        machine
            .out
            .push(Effect::Volume(machine.config.sound.master_volume.get()));
        machine
            .out
            .push(Effect::Priority(machine.config.system.priority));
        machine.register_hotkeys();
        machine.out.push(Effect::Tray(TrayState::Idle));
        let look = Box::new(machine.config.look.clone());
        machine.out.push(Effect::Look(look));
        machine.overlay_settings();
        let effects = std::mem::take(&mut machine.out);
        (machine, effects)
    }

    /// Decides what `input` means, given `facts`.
    pub fn step(&mut self, input: Input, facts: Facts) -> Vec<Effect> {
        self.alive = facts.target_alive;
        self.now = facts.now;
        let quit = matches!(input, Input::Quit | Input::Tray(TrayCommand::Quit));
        let tray_quit = matches!(input, Input::Tray(TrayCommand::Quit));
        match input {
            Input::MainDisplay(main) => self.main = main,
            Input::Foreground(window) => {
                if self.hud_wanted() && self.encoder.is_some() {
                    self.out.push(Effect::MeasureEncoderLoad);
                }
                self.on_foreground(window);
                // Where the listed apps run is asked anew when capture starts. Only
                // here: a game that closes with another in front is no break.
                if !self.capturing() {
                    self.apps.clear();
                }
            }
            Input::EncoderLoad(load) => {
                self.hud_load = load.filter(|l| l.is_finite());
            }
            Input::Hotkey {
                action,
                at,
                focused,
            } => self.on_hotkey(action, at, focused),
            Input::Request(id, request) => self.on_request(id, request, facts.now),
            Input::Pipeline(id, event) => self.on_pipeline(id, event),
            Input::HotkeysGranted(granted) => self.on_hotkeys_granted(&granted),
            Input::SaveDone {
                request,
                game,
                result,
            } => self.on_save_done(request, &game.name, result),
            Input::Tail(generation) => self.on_tail(generation),
            Input::ScreenshotDone(result) => self.on_screenshot(result),
            Input::Config(Ok(config)) => self.apply_config(*config),
            Input::Config(Err(error)) => {
                self.signal(Signal::ConfigRejected(error.clone()));
                self.config_error = Some(error);
            }
            Input::Profiles(result) => self.on_profiles(result),
            Input::ProfilesWritten(result) => self.on_profiles_written(result),
            Input::Tray(TrayCommand::Quit) | Input::Quit => {
                self.stop_pipeline();
                self.stop_sources();
                // Only the user's own Quit closes the app: Windows ending the
                // session, or the setup, close it themselves.
                if tray_quit {
                    self.out.push(Effect::CloseApp);
                }
                self.out.push(Effect::Shutdown);
            }
            Input::Tray(command) => self.tray(command),
            Input::Retry(generation) => self.on_retry(generation),
            Input::Release(generation) => self.on_release(generation),
            Input::Buffered(held) => self.on_buffered(held),
            Input::DiskFree(bytes) => self.on_disk_free(bytes),
            Input::Reference(id) => self.on_reference(id),
            Input::Preview(generation) => self.on_preview(generation, facts.now),
            Input::Audio(id, news) => self.on_audio(id, news),
            Input::Webcam(id, news) => self.on_webcam(id, news),
            Input::Apps(apps) => self.apps = apps,
            Input::LibraryCached(index) => self.library.cached(*index, &mut self.out),
            Input::Library(index) => self.library.scanned(*index, facts.now, &mut self.out),
            Input::LibraryUnread { root } => {
                self.library.unread(&root, facts.now, &mut self.out);
            }
            Input::ReadLibrary(wait) => self.library.read_again(wait, facts.now, &mut self.out),
            Input::SidecarEdited {
                request,
                id,
                edit,
                result,
            } => self
                .library
                .edited(request, &id, &edit, result, facts.now, &mut self.out),
            Input::Recycled { job, clips } => {
                self.library.recycled(job, clips, facts.now, &mut self.out);
            }
            Input::RecycleRest(id) => self.library.recycle_rest(&id, &mut self.out),
            Input::EditsWritten { request, result } => {
                self.exports.edits_written(request, result, &mut self.out);
            }
            Input::ExportProgress {
                job,
                attempt,
                share,
            } => self.exports.progress(job, attempt, share),
            Input::Exported { job, state } => {
                // The export joins the library.
                if self.exports.ended(job, state) {
                    self.library.scan(facts.now, &mut self.out);
                }
            }
            Input::Animations => self.animations_switched(),
            Input::UndoOver(id) => self.library.undo_over(&id, &mut self.out),
            Input::Clean { now_unix_ms } => self.clean(now_unix_ms),
        }
        if !quit {
            self.sync_sources();
        }
        self.prune_markers();
        std::mem::take(&mut self.out)
    }

    /// The hourly clean-up. It dates the games seen too, and lets the old go.
    fn clean(&mut self, now_unix_ms: i64) {
        let storage = &self.config.storage;
        let (days, cap) = (storage.days(), storage.cap_bytes());
        let believed = self.library.clean(now_unix_ms, days, cap, &mut self.out);
        let playing = self.target.as_ref().map(|t| t.facts.exe.as_str());
        if self.profiles.age(now_unix_ms, believed, playing) {
            self.write_profiles();
        }
    }

    /// `profiles.toml` was read, or cannot be used.
    fn on_profiles(&mut self, result: Result<Box<Profiles>, String>) {
        match result {
            Ok(profiles) => {
                self.profiles_error = None;
                if !self.read_late(&profiles) {
                    self.apply_profiles(*profiles);
                }
            }
            Err(error) => {
                let error = format!("profiles.toml: {error}");
                self.signal(Signal::ConfigRejected(error.clone()));
                self.profiles_error = Some(error);
            }
        }
    }

    /// Whether `profiles`, just read, are an older write of the service's own: the
    /// file is polled, and a newer edit can come while the news is on its way. Once
    /// the newest is read back the file has caught up, and an older one in it later
    /// was put there by hand.
    fn read_late(&mut self, profiles: &Profiles) -> bool {
        let newest = self.written.len().saturating_sub(1);
        match self.written.iter().rposition(|w| w == profiles) {
            Some(at) if at < newest => true,
            Some(_) => {
                self.written.drain(..newest);
                false
            }
            None => false,
        }
    }

    fn on_buffered(&mut self, held: Duration) {
        self.buffered = held;
        // Told once as the buffer first holds a full save; again only after it
        // emptied (below half), so a buffer the size of a save, trimmed a keyframe
        // at a time, never flaps.
        let seconds = self.config.saves().seconds;
        let full = Duration::from_secs(u64::from(seconds));
        if self.ready_told && held < full / 2 {
            self.ready_told = false;
        } else if !self.ready_told && self.mode == State::Armed && held >= full {
            self.ready_told = true;
            self.notice(OverlayEvent::BufferReady { seconds });
        }
    }

    fn on_disk_free(&mut self, bytes: u64) {
        if !self.low_disk && bytes < LOW_DISK {
            self.low_disk = true;
            self.notice(OverlayEvent::LowDisk {
                free_gb: u32::try_from(bytes >> 30).unwrap_or(u32::MAX),
            });
        } else if self.low_disk && bytes > LOW_DISK_CLEAR {
            self.low_disk = false;
        }
    }

    fn on_reference(&mut self, id: u64) {
        let exe = self.target.as_ref().map(|t| t.facts.exe.clone());
        if let (true, Some(exe)) = (self.pipeline == Some(id), exe) {
            self.out.push(Effect::SaveReference { exe });
            self.out.push(Effect::Schedule {
                after: REFERENCE_EVERY,
                timer: Timer::Reference(id),
            });
        }
    }

    /// Executables of the apps the config records, lowercase; the shell reports
    /// which run with [`Input::Apps`]. None while nothing is captured: looking for
    /// them goes through every process.
    pub fn wanted_apps(&self) -> Vec<String> {
        if !self.capturing() {
            return Vec::new();
        }
        self.config
            .audio
            .apps
            .iter()
            .map(|a| a.exe.trim().to_ascii_lowercase())
            .filter(|e| !e.is_empty())
            .collect()
    }

    /// The window being captured, if any; the shell reports whether it still exists.
    pub fn target(&self) -> Option<&Window> {
        self.target.as_ref()
    }

    /// Idle, armed, recovering or paused.
    pub fn mode(&self) -> State {
        self.mode
    }

    /// The config in use.
    pub fn config(&self) -> &Config {
        &self.config
    }

    /// What `glint status` shows, given what the buffers hold and the time.
    pub fn status(&self, facts: &StatusFacts) -> Status {
        let (buffer, now) = (facts.buffer, facts.now);
        let ms = |d: Duration| u64::try_from(d.as_millis()).unwrap_or(u64::MAX);
        let problems = self.problems();
        let audio = self
            .tracks
            .iter()
            .map(|t| TrackStatus {
                role: t.spec.role,
                name: t.spec.name.clone(),
                backend: t.backend.clone(),
                codec: t.codec.unwrap_or_default(),
                gain: t.spec.strip.level(),
                live: t.id.is_some() && t.codec.is_some(),
                silent: t.silent,
                buffered_ms: facts
                    .audio
                    .iter()
                    .find(|(k, _)| *k == t.spec.key)
                    .map_or(0, |(_, d)| ms(*d)),
                busy_permille: if t.id.is_some() { t.busy_permille } else { 0 },
            })
            .collect();
        let webcam = self.webcam.as_ref().map(|w| WebcamStatus {
            device: w.device.clone(),
            backend: w.backend.clone(),
            width: w.stream.map_or(w.settings.width, |s| s.width),
            height: w.stream.map_or(w.settings.height, |s| s.height),
            fps: w.stream.map_or(w.settings.fps, |s| s.fps),
            live: w.id.is_some() && w.live,
            buffered_ms: ms(facts.webcam),
        });
        Status {
            audio,
            webcam,
            version: env!("CARGO_PKG_VERSION").to_owned(),
            state: self.mode,
            target: self.target.as_ref().map(|t| Target {
                name: t.name.clone(),
                exe: t.facts.exe.clone(),
                pid: t.pid,
            }),
            encoder: self.encoder.as_ref().map(|(status, _)| status.clone()),
            buffer: BufferStatus {
                span_ms: ms(buffer.span),
                bytes: buffer.bytes as u64,
                gops: u32::try_from(buffer.gops).unwrap_or(u32::MAX),
                max_seconds: self.config.buffer.seconds,
                max_mb: self.config.buffer.max_mb,
            },
            hotkeys: self.hotkeys.clone(),
            problems,
            clips_root: self.clips_root().display().to_string(),
            last_save: self.last_save.clone(),
            uptime_ms: ms(now.saturating_since(self.started)),
            library_revision: self.library.revision(),
            export: self.exports.status(),
            perf: Perf {
                picture_us: self.frame_cost.map_or(0, |(take, _)| us(take)),
                encode_us: self.frame_cost.map_or(0, |(_, encode)| us(encode)),
                encoder_percent: self.hud_load.map(|l| l.round().clamp(0.0, 100.0) as u8),
                dropped: if self.encoder.is_some() {
                    self.dropped_seen
                } else {
                    0
                },
                cpu_permille: facts.cpu_permille,
                memory_mb: facts.memory_mb,
            },
            displays: facts.displays.clone(),
            windows: facts.windows.clone(),
            sounding: facts.sounding.clone(),
            devices: facts.devices.clone(),
            inputs: facts.inputs.clone(),
            encoders: facts.encoders.clone(),
        }
    }

    /// What is wrong now, for `glint status`.
    fn problems(&self) -> Vec<Problem> {
        let mut problems = Vec::new();
        if let Some(error) = &self.profiles_error {
            problems.push(Problem::ConfigInvalid(error.clone()));
        }
        if let Some(error) = &self.config_error {
            problems.push(Problem::ConfigInvalid(error.clone()));
        }
        problems.extend(self.hotkey_problems.iter().cloned());
        if self.stall_counts() {
            problems.push(Problem::CaptureStalled);
        }
        if let Some(error) = &self.pipeline_error {
            problems.push(Problem::PipelineFailed(error.clone()));
        }
        if let Some(exe) = &self.wrong_target {
            problems.push(Problem::WrongTarget {
                focused_exe: exe.clone(),
            });
        }
        for t in &self.tracks {
            let told = t.silent && t.silent_away.is_none();
            if told && t.should_sound() && t.id.is_some() {
                problems.push(Problem::SilentTrack {
                    role: t.spec.role,
                    name: t.spec.name.clone(),
                });
            }
            if let Some((reason, _)) = &t.failed {
                problems.push(Problem::AudioFailed {
                    role: t.spec.role,
                    name: t.spec.name.clone(),
                    reason: reason.clone(),
                });
            }
        }
        if let Some((reason, _)) = self.webcam.as_ref().and_then(|w| w.failed.as_ref()) {
            problems.push(Problem::WebcamFailed(reason.clone()));
        }
        problems
    }

    // ---- audio tracks and the camera ----------------------------------------------

    /// The tracks that should run now: while a game is captured, its sound, the mic
    /// and each listed app that is running.
    /// The mixer in effect for the captured game.
    fn strips(&self) -> Vec<(mixer::Source, Strip)> {
        let strips = mixer::strips(&self.config, &self.active_profile());
        if self.on_desktop() && self.config.audio.desktop {
            mixer::with_everything(strips)
        } else {
            strips
        }
    }

    /// The tracks to run: each recorded source, and a mix for each clip track that
    /// holds several. A mix reads every source routed to it; one that is
    /// not running is silence in it.
    fn wanted_tracks(&self, strips: &[(mixer::Source, Strip)]) -> Vec<TrackSpec> {
        let Some(target) = self.target.as_ref().filter(|_| self.capturing()) else {
            return Vec::new();
        };
        let bitrate = self.config.audio.bitrate_kbps * 1000;
        let mut out = Vec::new();
        for (source, strip) in strips {
            let (name, capture) = match source {
                // The desktop has no process to hear: everything the PC plays,
                // where that is wanted. Else a mix reads its game source as
                // silence, as it does any source not running.
                mixer::Source::Game if target.is_desktop() => {
                    if !self.config.audio.desktop {
                        continue;
                    }
                    (target.name.clone(), AudioTarget::Everything)
                }
                mixer::Source::Game => (target.name.clone(), AudioTarget::ProcessTree(target.pid)),
                mixer::Source::Mic => {
                    let chosen = self.config.audio.mic.device.trim();
                    let device = if chosen.is_empty() {
                        self.default_mic.as_deref().unwrap_or_default()
                    } else {
                        chosen
                    };
                    (String::new(), AudioTarget::Input(device.to_owned()))
                }
                mixer::Source::App(exe) => {
                    let Some(app) = self.apps.iter().find(|a| a.exe == *exe) else {
                        continue;
                    };
                    (app.name.clone(), AudioTarget::ProcessTree(app.pid))
                }
            };
            out.push(TrackSpec {
                key: TrackKey::of(source),
                role: source.role(),
                name,
                target: capture,
                strip: strip.clone(),
                bitrate,
            });
        }
        for output in mixer::outputs(strips).into_iter().filter(Output::mixed) {
            out.push(TrackSpec {
                key: TrackKey::Mix(output.number),
                role: TrackRole::Mix,
                name: String::new(),
                target: AudioTarget::Mix(output.sources.iter().map(TrackKey::of).collect()),
                strip: Strip::default(),
                bitrate,
            });
        }
        out
    }

    /// Starts, stops, restarts and re-gains tracks and the camera to match what is
    /// wanted. Idempotent: running it again with nothing changed does nothing.
    fn sync_sources(&mut self) {
        // Nothing is wanted while nothing is captured: the mixer is not read then.
        let strips = if self.capturing() {
            self.strips()
        } else {
            Vec::new()
        };
        // Windows is asked anew for its default once no recording has the mic by it.
        let by_default = self.config.audio.mic.device.trim().is_empty()
            && strips.iter().any(|(s, _)| *s == mixer::Source::Mic);
        if !by_default {
            self.default_mic = None;
        }
        let wanted = self.wanted_tracks(&strips);
        if !wanted.is_empty() {
            self.keep_mixer(strips);
        }
        // Stop what is no longer wanted, or wanted differently (another process,
        // device or bitrate). A mix takes new sources while it runs.
        for t in &mut self.tracks {
            let keep = wanted
                .iter()
                .find(|w| w.key == t.spec.key)
                .is_some_and(|w| {
                    let mixes = matches!(
                        (&w.target, &t.spec.target),
                        (AudioTarget::Mix(_), AudioTarget::Mix(_))
                    );
                    (mixes || w.target == t.spec.target) && w.bitrate == t.spec.bitrate
                });
            if !keep && let Some(id) = t.id.take() {
                self.out.push(Effect::StopAudio(id));
                t.silent = false;
            }
            if !keep {
                t.failed = None;
            }
        }
        for spec in wanted {
            let index = if let Some(i) = self.tracks.iter().position(|t| t.spec.key == spec.key) {
                i
            } else {
                let track = AudioTrackState::new(spec.clone(), self.now);
                self.tracks.push(track);
                self.tracks.len() - 1
            };
            let now = self.now;
            let t = &mut self.tracks[index];
            if let Some(id) = t.id {
                if t.spec.strip != spec.strip {
                    self.out.push(Effect::AudioStrip {
                        id,
                        strip: spec.strip.clone(),
                    });
                }
                if let AudioTarget::Mix(sources) = &spec.target
                    && t.spec.target != spec.target
                {
                    self.out.push(Effect::MixSources {
                        id,
                        sources: sources.clone(),
                    });
                }
                // Keep the name its source reported (a device's own name).
                let name = std::mem::take(&mut t.spec.name);
                t.spec = TrackSpec {
                    name: if spec.name.is_empty() {
                        name
                    } else {
                        spec.name
                    },
                    ..spec
                };
                continue;
            }
            let waiting = t.failed.as_ref().is_some_and(|(_, again)| now < *again);
            if waiting {
                continue;
            }
            self.next_source += 1;
            let id = self.next_source;
            if !spec.name.is_empty() {
                t.spec.name.clone_from(&spec.name);
            }
            let name = t.spec.name.clone();
            t.spec = TrackSpec { name, ..spec };
            t.id = Some(id);
            t.codec = None;
            t.since = None;
            self.out.push(Effect::StartAudio {
                id,
                spec: t.spec.clone(),
            });
        }
        self.leave_buffer();
        // Tracks that neither run, hold anything for a clip, nor wait to retry after
        // a failure are forgotten.
        self.tracks
            .retain(|t| t.id.is_some() || t.recorded || t.failed.is_some());
        // Order: game, mic, then apps by name, as clips list them.
        self.tracks.sort_by(|a, b| a.spec.key.cmp(&b.spec.key));
        self.sync_webcam();
        self.hud_update();
    }

    /// A track whose app or device has been gone for longer than the buffer reaches is
    /// in clips no more: it would be silence from end to end, which each save waits
    /// for. Only new pictures push old sound out, so none leaves while nothing is
    /// recorded, nor before a capture that starts has given its first.
    fn leave_buffer(&mut self) {
        let (now, reach) = (self.now, audio_age(&self.config));
        let recording = self.encoder.as_ref().is_some_and(|(e, _)| e.frames > 0);
        for t in &mut self.tracks {
            if t.id.is_some() && t.codec.is_some() {
                t.ran = now;
            } else if recording && now.saturating_since(t.ran) > reach {
                t.recorded = false;
            }
        }
    }

    /// Keeps `strips` as what the captured game is recorded with.
    fn keep_mixer(&mut self, strips: Vec<(mixer::Source, Strip)>) {
        let Some(game) = self.target.as_ref().map(Window::game) else {
            return;
        };
        if let Some((of, kept)) = self.mixers.last_mut()
            && *of == game
        {
            *kept = strips;
            return;
        }
        self.mixers.retain(|(of, _)| *of != game);
        if self.mixers.len() == MET {
            self.mixers.remove(0);
        }
        self.mixers.push((game, strips));
    }

    fn sync_webcam(&mut self) {
        // Only where the game's layout has the camera: taken out of it, the camera's
        // light goes too. Hidden there, it runs only for a file of its own.
        let separate = self.config.webcam.separate;
        let placed = |p: &Profile| {
            let mut sources = p.scenes.iter().flat_map(|s| &s.sources);
            sources.any(|s| s.kind == scene::Kind::Webcam && (s.visible || separate))
        };
        let wanted = (self.capturing()
            && self.target.is_some()
            && self.config.webcam.enabled
            && placed(&self.active_profile()))
        .then(|| self.config.webcam.clone());
        // Stop a camera that is no longer wanted, or wanted with other settings.
        if let Some(w) = &mut self.webcam
            && let Some(id) = w.id
            && wanted.as_ref() != Some(&w.settings)
        {
            w.id = None;
            w.failed = None;
            self.out.push(Effect::StopWebcam(id));
        }
        let Some(settings) = wanted else {
            if self
                .webcam
                .as_ref()
                .is_some_and(|w| w.id.is_none() && !w.recorded)
            {
                self.webcam = None;
            }
            return;
        };
        if self.webcam.as_ref().is_some_and(|w| w.id.is_some()) {
            return;
        }
        let now = self.now;
        let waiting = self
            .webcam
            .as_ref()
            .and_then(|w| w.failed.as_ref())
            .is_some_and(|(_, at)| now.saturating_since(*at) < SOURCE_RETRY);
        if waiting {
            return;
        }
        self.next_source += 1;
        let id = self.next_source;
        let (device, recorded, failed) = self
            .webcam
            .as_ref()
            .map(|w| (w.device.clone(), w.recorded, w.failed.clone()))
            .unwrap_or_default();
        self.webcam = Some(WebcamState {
            settings: settings.clone(),
            id: Some(id),
            device,
            backend: String::new(),
            stream: None,
            failed,
            live: false,
            recorded,
        });
        self.out.push(Effect::StartWebcam {
            id,
            webcam: settings,
        });
    }

    fn stop_sources(&mut self) {
        for t in &mut self.tracks {
            if let Some(id) = t.id.take() {
                self.out.push(Effect::StopAudio(id));
            }
        }
        if let Some(id) = self.webcam.as_mut().and_then(|w| w.id.take()) {
            self.out.push(Effect::StopWebcam(id));
        }
    }

    fn on_audio(&mut self, id: u64, news: AudioNews) {
        let in_front = self.target_in_front();
        let Some(t) = self.tracks.iter_mut().find(|t| t.id == Some(id)) else {
            return; // a stopped track's last words
        };
        let signal = match news {
            AudioNews::Cost { busy, sound } => {
                t.busy_permille = permille(busy, sound);
                return;
            }
            AudioNews::Started {
                backend,
                info,
                source,
            } => {
                t.backend.clone_from(&backend);
                t.codec = Some(info.codec);
                t.since = Some(self.now);
                t.failed = None;
                t.recorded = true;
                if t.spec.name.is_empty() {
                    t.spec.name.clone_from(&source);
                }
                t.source.clone_from(&source);
                // The mic Windows gave as its default is the recording's from here.
                // Gone, it is silence until it is back: Windows' next default is
                // another mic, one nobody chose to be heard by.
                if let AudioTarget::Input(device) = &mut t.spec.target
                    && device.is_empty()
                    && !source.is_empty()
                {
                    device.clone_from(&source);
                    self.default_mic = Some(source.clone());
                }
                Signal::AudioStarted {
                    name: t.spec.name.clone(),
                    source,
                    backend,
                }
            }
            AudioNews::Silent(silent) => {
                t.silent = silent;
                t.silent_away = (silent && !in_front).then_some(None);
                let told = silent && in_front && t.should_sound();
                let signal = Signal::TrackSilent {
                    name: t.spec.name.clone(),
                    silent,
                };
                if told {
                    self.notice(OverlayEvent::SilentTrack);
                }
                signal
            }
            AudioNews::Stopped(result) => {
                // Stopped on its own: its handle is let go, as a retry makes a
                // new one.
                self.out.push(Effect::StopAudio(id));
                t.id = None;
                t.silent = false;
                let ran = t.since.take().map(|s| self.now.saturating_since(s));
                let error = result.err();
                if let Some(reason) = &error {
                    let lost = ran.is_some_and(|ran| ran > SOURCE_RETRY);
                    let wait = if lost { SOURCE_LOST } else { SOURCE_RETRY };
                    t.failed = Some((reason.clone(), self.now + wait));
                }
                Signal::AudioStopped {
                    name: t.spec.name.clone(),
                    error,
                }
            }
        };
        self.signal(signal);
        // A track that dropped out, or came back, turns the HUD's light.
        self.hud_update();
    }

    /// A game's silence that began behind another window counts once the game has
    /// stayed in front, still silent, as long as silence takes.
    fn silence_in_front(&mut self) {
        let (now, in_front) = (self.now, self.target_in_front());
        let mut told = false;
        for t in &mut self.tracks {
            let Some(away) = t.silent_away.filter(|_| t.silent) else {
                t.silent_away = None;
                continue;
            };
            let since = in_front.then(|| away.unwrap_or(now));
            let lasted = since.is_some_and(|s| now.saturating_since(s) >= SILENT_AFTER);
            t.silent_away = (!lasted).then_some(since);
            told |= lasted && t.should_sound();
        }
        if told {
            self.notice(OverlayEvent::SilentTrack);
        }
    }

    fn on_webcam(&mut self, id: u64, news: WebcamNews) {
        let Some(w) = self.webcam.as_mut().filter(|w| w.id == Some(id)) else {
            return;
        };
        let signal = match news {
            WebcamNews::Started {
                backend,
                stream,
                device,
            } => {
                w.backend.clone_from(&backend);
                w.stream = stream;
                w.device.clone_from(&device);
                w.failed = None;
                w.live = true;
                w.recorded |= stream.is_some();
                Signal::WebcamStarted { device, backend }
            }
            WebcamNews::Stopped(result) => {
                w.id = None;
                let error = result.err();
                if let Some(reason) = &error {
                    w.failed = Some((reason.clone(), self.now));
                }
                Signal::WebcamStopped { error }
            }
        };
        self.signal(signal);
    }

    fn prune_markers(&mut self) {
        let keep = Duration::from_secs(u64::from(self.config.buffer.seconds)) + MARKER_SLACK;
        while self
            .markers
            .front()
            .is_some_and(|m| self.now.saturating_since(*m) > keep)
        {
            self.markers.pop_front();
        }
    }

    /// Empties the buffer, and says so where it held something: with nothing lost
    /// there is nothing to say.
    fn reset_buffer(&mut self) {
        if self.clear_buffer() {
            self.notice(OverlayEvent::BufferReset);
        }
    }

    /// Empties the buffer: whether it held something.
    fn clear_buffer(&mut self) -> bool {
        self.finish_tail(self.now);
        self.stream = None;
        self.played = None;
        self.out.push(Effect::ClearBuffer);
        !std::mem::take(&mut self.buffered).is_zero()
    }

    /// The buffer starts over: nothing recorded so far belongs in a clip.
    fn forget_recordings(&mut self) {
        self.markers.clear();
        self.mixers.clear();
        for t in &mut self.tracks {
            t.recorded = false;
        }
        if let Some(w) = &mut self.webcam {
            w.recorded = false;
        }
    }

    /// The audio tracks and camera a clip cut now would include, the tracks for each
    /// game the buffer may hold.
    fn save_sources(&self) -> (Vec<(Game, Vec<SaveTrack>)>, Option<SaveWebcam>) {
        let tracks = self
            .mixers
            .iter()
            .map(|(game, strips)| (game.clone(), self.save_tracks(game, strips)))
            .collect();
        let webcam = self
            .webcam
            .as_ref()
            .filter(|w| w.recorded && self.config.webcam.separate)
            .map(|w| SaveWebcam {
                device: w.device.clone(),
                encoder: w.backend.clone(),
            });
        (tracks, webcam)
    }

    /// The audio tracks of a clip of `game`, recorded with `strips`: the clip's tracks
    /// as routed, each made of the sources recorded since the buffer
    /// began. A track of one source is that source's own; a mix of several is its
    /// mix track. A mix with nothing to cut (it failed, or has not started) gives
    /// its sources a track each instead, so no routed source is left out.
    fn save_tracks(&self, game: &Game, strips: &[(mixer::Source, Strip)]) -> Vec<SaveTrack> {
        let recorded = |key: &TrackKey| {
            self.tracks
                .iter()
                .find(|t| t.recorded && t.spec.key == *key)
        };
        let sources: Vec<mixer::Source> = self
            .tracks
            .iter()
            .filter(|t| t.recorded)
            .filter_map(|t| t.spec.key.source())
            .collect();
        let routing: Vec<Output> = mixer::outputs(strips)
            .into_iter()
            .flat_map(|o| {
                if o.mixed() && recorded(&TrackKey::Mix(o.number)).is_none() {
                    o.sources
                        .iter()
                        .map(|s| Output {
                            number: o.number,
                            sources: vec![s.clone()],
                        })
                        .collect()
                } else {
                    vec![o]
                }
            })
            .collect();
        // The game's track goes on from one game to the next under the newest's name.
        let name_of = |t: &AudioTrackState| {
            if t.spec.key == TrackKey::Game && !game.name.is_empty() {
                game.name.clone()
            } else {
                t.spec.name.clone()
            }
        };
        let mut tracks: Vec<SaveTrack> = Vec::new();
        for output in mixer::clip_tracks(&routing, &sources) {
            let key = match output.sources.as_slice() {
                [one] => TrackKey::of(one),
                _ => TrackKey::Mix(output.number),
            };
            let Some(t) = recorded(&key) else {
                continue;
            };
            let name = if output.mixed() {
                let names: Vec<String> = output
                    .sources
                    .iter()
                    .filter_map(|s| recorded(&TrackKey::of(s)))
                    .map(name_of)
                    .collect();
                names.join(" + ")
            } else {
                name_of(t)
            };
            let alone = strips.iter().find(|(s, _)| output.sources == [s.clone()]);
            tracks.push(SaveTrack {
                key,
                role: t.spec.role,
                name,
                gain: alone.map_or(1.0, |(_, strip)| strip.level()),
                default: false,
                encoder: t.backend.clone(),
                sources: output.sources.iter().map(mixer::Source::id).collect(),
            });
        }
        if let Some(first) = tracks.first_mut() {
            first.default = true; // track 1: everything mixed, as routed by default
        }
        tracks
    }

    fn signal(&mut self, signal: Signal) {
        self.out.push(Effect::Signal(signal));
    }

    /// Shows an event; its cue is played by whoever decided it.
    fn overlay(&mut self, event: OverlayEvent) {
        self.out.push(Effect::Overlay(event));
    }

    /// An event with its own cue (heard even where nothing can be shown).
    fn notice(&mut self, event: OverlayEvent) {
        self.out.push(Effect::Cue(event.cue()));
        self.out.push(Effect::Overlay(event));
    }

    /// Whether the mini HUD is asked for.
    fn hud_wanted(&self) -> bool {
        self.config.overlay.enabled && self.config.overlay.hud
    }

    /// Tells the overlay the HUD's state when what it shows would change: a live
    /// light while capture runs, warm while capture stalls, frames are being dropped
    /// or a track dropped out; nothing while capture is off.
    fn hud_update(&mut self) {
        let trouble =
            self.stall_counts() || self.dropping || self.tracks.iter().any(|t| t.failed.is_some());
        let state = if trouble { Hud::Trouble } else { Hud::Live };
        let shown = (self.hud_wanted() && self.encoder.is_some()).then_some(state);
        if shown != self.hud_shown {
            self.hud_shown = shown;
            self.out.push(Effect::Hud(shown));
        }
    }

    fn overlay_settings(&mut self) {
        let reduced = match self.config.motion.reduced {
            ReducedMotion::System => None,
            ReducedMotion::Always => Some(true),
            ReducedMotion::Never => Some(false),
        };
        self.out.push(Effect::OverlaySettings(
            Box::new(self.config.overlay.clone()),
            reduced,
        ));
    }

    /// Windows' animation effects were switched: the overlay reads them anew, unless
    /// the user chose otherwise for Glint.
    fn animations_switched(&mut self) {
        if self.config.motion.reduced == ReducedMotion::System {
            self.overlay_settings();
        }
    }

    /// What the tray's icon or menu asked, short of quitting.
    fn tray(&mut self, command: TrayCommand) {
        match command {
            TrayCommand::Opened => self.cue(cue::SELECT),
            TrayCommand::Show(show) => self.out.push(Effect::OpenApp(show)),
            TrayCommand::Pause => self.pause(),
            TrayCommand::Resume => self.resume(),
            TrayCommand::OpenClips => {
                let root = self.clips_root();
                self.out.push(Effect::OpenFolder(root));
            }
            // Quitting is the step's, as Windows' own quit is.
            TrayCommand::Quit => {}
        }
    }

    fn cue(&mut self, name: &'static str) {
        self.out.push(Effect::Cue(name));
    }

    fn reply(&mut self, request: Option<RequestId>, response: Response) {
        if let Some(id) = request {
            self.out.push(Effect::Reply(id, response));
        }
    }

    /// Where clips are saved.
    pub fn clips_root(&self) -> PathBuf {
        if self.config.clips.folder.trim().is_empty() {
            self.env.default_clips_root.clone()
        } else {
            // Taken apart and put together with Windows' own separators: Explorer takes
            // no path with a `/` in it, and the setting may be typed by hand.
            Path::new(&self.config.clips.folder).components().collect()
        }
    }

    // ---- capture ------------------------------------------------------------------

    fn on_foreground(&mut self, window: Option<Window>) {
        self.retry_hotkeys();
        self.take_keys_back(window.as_ref());
        self.focused.clone_from(&window);
        if self.mode == State::Paused {
            self.front = None; // a game's stay counts from a report it is not paused in
            return; // resume checks the target
        }
        // Capture's own close signal can be missed; this runs every poll tick.
        let mut vanished = std::mem::take(&mut self.closed);
        if let Some(target) = &self.target
            && !self.target_alive()
        {
            vanished = true;
            let signal = Signal::TargetGone {
                game: target.name.clone(),
                pid: target.pid,
            };
            if !target.is_desktop() {
                self.gone = Some(target.pid);
            }
            self.signal(signal);
            self.disarm();
        }
        // A stall that began with the game behind another window counts once the
        // game has stayed in front, still stalled, as long as a stall takes.
        if let Some(away) = self.stall_away {
            let now = self.now;
            let since = self.target_in_front().then(|| away.unwrap_or(now));
            self.stall_away = Some(since);
            if since.is_some_and(|s| now.saturating_since(s) >= STALL_AFTER) {
                self.stall_away = None;
                self.hud_update();
                self.stall_noticed();
            }
        }
        self.follow_window();
        self.silence_in_front();
        let game = window.and_then(|w| match classify(&w.facts, &self.config.games) {
            (Verdict::Game, why) => Some((w, why)),
            (Verdict::NotAGame, _) => None,
        });
        // A second game in front, and since when; forgotten as soon as it is not.
        let other = match (&self.target, &game) {
            (Some(target), Some((game, _))) if !target.is_desktop() && target.pid != game.pid => {
                Some(game.pid)
            }
            _ => None,
        };
        let now = self.now;
        self.front = other.map(|pid| match self.front {
            Some((was, since)) if was == pid => (pid, since),
            _ => (pid, now),
        });
        match (&self.target, game) {
            // A game takes over from the desktop.
            (Some(target), Some((game, why))) if target.is_desktop() => self.arm(game, Some(why)),
            (None, Some((game, why))) => self.arm(game, Some(why)),
            // No game: the desktop, where it is wanted. Not in the very tick a game's
            // window vanished: a game replacing its window shows the new one a
            // moment later, and capture should not flick to the desktop and back.
            (None, None) if self.wants_desktop() && !vanished && !self.desktop_waits() => {
                self.arm(Window::desktop(), None);
            }
            // Capture follows the game in front once it has stayed there, unless
            // the user picked what is captured.
            (Some(target), Some((game, why))) if target.pid != game.pid && !self.held => {
                self.wrong_target = None;
                let stayed = self
                    .front
                    .is_some_and(|(_, since)| now.saturating_since(since) >= FOLLOW_AFTER);
                if stayed {
                    self.follow(game, why);
                }
            }
            (Some(target), Some((game, _))) if target.pid != game.pid => {
                let warned = self
                    .warned
                    .iter()
                    .any(|e| e.eq_ignore_ascii_case(&game.facts.exe));
                if !warned {
                    self.warned.push(game.facts.exe.clone());
                    let signal = Signal::WrongTarget {
                        captured: target.facts.exe.clone(),
                        focused: game.facts.exe.clone(),
                    };
                    self.signal(signal);
                    self.notice(OverlayEvent::WrongTarget {
                        focused: game.facts.exe.clone(),
                        key: self.config.hotkeys.retarget.clone(),
                    });
                }
                self.wrong_target = Some(game.facts.exe);
            }
            _ => self.wrong_target = None,
        }
    }

    /// The captured game's window went to another display, or the game opened another
    /// window as large as a game's (an emulator, from its list): once it has stayed so,
    /// capture takes it as it is now. The stream stays the same, so the buffer
    /// carries on and nothing is said. The desktop goes where the main display is, as
    /// it is now: a laptop docked makes another one that.
    fn follow_window(&mut self) {
        let window = match (&self.target, &self.focused) {
            (Some(target), _) if target.is_desktop() => match self.main {
                Some(main) if main.monitor != target.monitor => Window {
                    monitor: main.monitor,
                    ..target.clone()
                },
                _ => {
                    self.moved = None;
                    return;
                }
            },
            (Some(target), Some(w))
                if w.pid == target.pid
                    && (w.handle, w.monitor) != (target.handle, target.monitor)
                    && (w.handle == target.handle || self.is_played(w)) =>
            {
                w.clone()
            }
            _ => {
                self.moved = None;
                return;
            }
        };
        let place = (window.handle, window.monitor);
        let since = match self.moved {
            Some((was, since)) if was == place => since,
            _ => self.now,
        };
        self.moved = Some((place, since));
        if self.now.saturating_since(since) < FOLLOW_AFTER {
            return;
        }
        self.moved = None;
        // That display's stream may be another.
        if window.is_desktop() && self.desktop_waits() {
            self.disarm();
            return;
        }
        let by_display = window.is_desktop()
            || self.config.capture.mode == CaptureMode::Monitor
            || self.profiles.by_display(&window.facts.exe);
        let Some(target) = &mut self.target else {
            return;
        };
        let away = target.monitor != window.monitor;
        let another = target.handle != window.handle;
        (target.handle, target.monitor) = place;
        if self.pipeline.is_some() && (if by_display { away } else { another }) {
            self.stop_pipeline();
            self.start_pipeline();
        } else if away {
            self.out.push(Effect::OverlayDisplay(window.monitor));
        }
    }

    /// Whether `window` is one a game is played in, not a dialog of its process, and
    /// capture is not held to the one picked by hand.
    fn is_played(&self, window: &Window) -> bool {
        !self.held
            && (window.facts.covers_monitor || window.facts.large)
            && classify(&window.facts, &self.config.games).0 == Verdict::Game
    }

    /// Capture moves to the game in front. One captured before since the
    /// service started is followed quietly, so alt-tabbing between two games does
    /// not announce each switch; the first time, it is announced as any game is.
    fn follow(&mut self, game: Window, why: Reason) {
        let met = self.met(&game);
        self.arm(game, Some(why));
        self.announced |= met;
    }

    /// Whether `window`'s game was captured before since the service started.
    fn met(&self, window: &Window) -> bool {
        self.met
            .iter()
            .any(|(pid, exe)| *pid == window.pid && exe.eq_ignore_ascii_case(&window.facts.exe))
    }

    fn arm(&mut self, window: Window, why: Option<Reason>) {
        self.retargeted = false;
        self.held = false;
        self.signal(Signal::Armed {
            game: window.name.clone(),
            exe: window.facts.exe.clone(),
            pid: window.pid,
            why,
        });
        self.stop_pipeline();
        // The desktop is captured quietly: it is not a game arriving. Nor is a game
        // whose window was replaced (a display mode change, a launcher handing over
        // in the same process): it never left.
        let back = !window.is_desktop() && self.gone == Some(window.pid);
        if !window.is_desktop() {
            self.gone = None;
        }
        self.announced = window.is_desktop() || back;
        if !self.announced {
            self.fallback.next_game(self.now);
        }
        self.wrong_target = None;
        self.warned.clear();
        self.display_offer = None;
        // Studio edits the game it last saw when none runs: remember it.
        if self.profiles.saw(&window.facts.exe, &window.name) {
            self.write_profiles();
        }
        self.target = Some(window.clone());
        self.last_target = Some(window);
        self.mode = State::Armed;
        self.out.push(Effect::Tray(TrayState::Armed));
        self.start_pipeline();
    }

    fn start_pipeline(&mut self) {
        let Some(target) = &mut self.target else {
            return;
        };
        if let Some(main) = self.main.filter(|_| target.is_desktop()) {
            target.monitor = main.monitor;
        }
        let target = target.clone();
        self.release_generation += 1;
        self.idle_since = None;
        self.next_id += 1;
        self.pipeline = Some(self.next_id);
        let mut config = self.config.clone();
        // A game whose window could not be captured is captured by its display.
        if self.profiles.by_display(&target.facts.exe) {
            config.capture.mode = CaptureMode::Monitor;
        }
        if self.fallback.start(&mut config.encode) {
            self.reset_buffer();
        }
        self.canvas = self.main.map(|main| main.size);
        // The same game by the same settings goes on as it was recorded, so what is
        // buffered stays: its window may be on a slower display now, or a faster one.
        let held = self.rate_held(&target.game(), &self.asked());
        self.out.push(Effect::StartPipeline {
            id: self.next_id,
            held,
            target: Box::new(target),
            config: Box::new(config),
            profile: Box::new(self.active_profile().into_owned()),
        });
    }

    /// The rate the buffer holds of `game` recorded as `asked`, for its capture to go
    /// on with. None where the size will be another, which empties the buffer anyway.
    fn rate_held(&self, game: &Game, asked: &Asked) -> Option<u32> {
        let held = self.stream.as_ref();
        let own = held.filter(|s| s.game == *game && s.asked == *asked);
        own.filter(|s| self.sized_alike(s, asked)).map(|s| s.fps)
    }

    /// What the settings ask of the captured game's stream.
    fn asked(&self) -> Asked {
        self.asked_of(self.target.as_ref().map_or("", |t| t.facts.exe.as_str()))
    }

    /// What they ask of the stream of the game `exe`; empty, of the desktop's.
    fn asked_of(&self, exe: &str) -> Asked {
        let encode = &self.config.encode;
        let output = self.profiles.for_exe(exe).output;
        let output = output.with_defaults(encode.height, encode.fps);
        (output, encode.codec, encode.color())
    }

    fn stop_pipeline(&mut self) {
        // Nothing more comes for a clip that goes on.
        self.finish_tail(self.now);
        if let Some(id) = self.pipeline.take() {
            self.out.push(Effect::StopPipeline(id));
        }
        self.encoder = None;
        self.stalled = false;
        self.stall_away = None;
    }

    /// Whether the captured game's window is the one in front.
    fn target_in_front(&self) -> bool {
        match (&self.target, &self.focused) {
            (Some(target), Some(focused)) => target.pid == focused.pid,
            _ => false,
        }
    }

    /// Whether capture's stall is trouble: a still desktop sends no frames, and a
    /// game behind another window may stop drawing.
    fn stall_counts(&self) -> bool {
        self.stalled && self.stall_away.is_none() && !self.on_desktop()
    }

    /// A stall that counts: the game's window is offered its display, which says it
    /// all, else the overlay says capture stalled.
    fn stall_noticed(&mut self) {
        if !self.offer_display() {
            self.notice(OverlayEvent::Stalled);
        }
    }

    /// Whether the target is still there: the desktop always is.
    fn target_alive(&self) -> bool {
        self.target
            .as_ref()
            .is_some_and(|t| t.is_desktop() || self.alive)
    }

    /// Whether capture runs, or is restarting.
    fn capturing(&self) -> bool {
        matches!(self.mode, State::Armed | State::Recovering)
    }

    /// Whether the desktop is what is captured.
    fn on_desktop(&self) -> bool {
        self.target.as_ref().is_some_and(Window::is_desktop)
    }

    /// Whether the desktop is captured while no game runs: System's desktop
    /// capture asks for it, or the scene used with no game shows a display, which
    /// records on its own.
    fn wants_desktop(&self) -> bool {
        self.config.capture.desktop || scene::shows_display(self.profiles.for_exe("").sources())
    }

    /// Whether the desktop waits: its stream would empty the buffer of what was just
    /// played, which can be saved for as long as the buffer is kept.
    fn desktop_waits(&self) -> bool {
        self.holds_played() && !self.desktop_carries_on()
    }

    /// Whether the buffer may hold what was just played: with the desktop recorded
    /// after it, for as long as the buffer reaches, but no longer than it is kept.
    fn holds_played(&self) -> bool {
        let reach = Duration::from_secs(u64::from(self.config.buffer.seconds));
        let reach = reach.min(self.kept_for());
        self.played
            .is_some_and(|at| !self.on_desktop() || self.now.saturating_since(at) < reach)
    }

    /// Whether the desktop, captured now, would record the stream the buffer holds.
    fn desktop_carries_on(&self) -> bool {
        let Some(held) = &self.stream else {
            return true;
        };
        let asked = self.asked_of("");
        let (output, codec, color) = asked;
        let refresh = self.main.and_then(|main| main.refresh);
        let own = self.rate_held(&Window::desktop().game(), &asked);
        let fps = profiles::recording_rate(output.rate(self.config.encode.fps), refresh, own);
        (held.asked.1, held.asked.2, held.fps) == (codec, color, fps)
            && self.sized_alike(held, &asked)
            && !self.fallback.changes()
    }

    /// Whether a stream asked for as `asked` now has the size of the one `held`:
    /// without a display, it takes that one's.
    fn sized_alike(&self, held: &Buffered, asked: &Asked) -> bool {
        let canvas = self.main.map(|main| main.size);
        let size = |output: profiles::Output, canvas: Option<(u32, u32)>| {
            let (w, h, _) = output.resolve(canvas.unwrap_or_default(), output.fps);
            (w, h)
        };
        size(held.asked.0, held.canvas.or(canvas)) == size(asked.0, canvas.or(held.canvas))
    }

    /// A game's window could not be captured: offer its display, once a game, where
    /// the window is what is captured. Returns whether it was offered.
    fn offer_display(&mut self) -> bool {
        let Some(target) = &self.target else {
            return false;
        };
        let exe = target.facts.exe.clone();
        let window = self.config.capture.mode == CaptureMode::Window;
        if target.is_desktop()
            || !window
            || self.profiles.by_display(&exe)
            || self
                .display_offered
                .iter()
                .any(|e| e.eq_ignore_ascii_case(&exe))
        {
            return false;
        }
        self.display_offered.push(exe.clone());
        self.display_offer = Some(exe.clone());
        self.signal(Signal::DisplayOffered { exe: exe.clone() });
        self.notice(OverlayEvent::DisplayOffer {
            game: exe,
            key: self.config.hotkeys.retarget.clone(),
        });
        true
    }

    /// Frames come: the window can be captured after all, so its display is no longer
    /// offered.
    fn withdraw_display(&mut self) {
        if let Some(exe) = self.display_offer.take() {
            self.signal(Signal::DisplayWithdrawn { exe });
        }
    }

    /// The display offer was taken: the game is captured by its display from now on,
    /// and capture restarts so.
    fn take_display(&mut self) {
        let Some(exe) = self.display_offer.take() else {
            return;
        };
        if self.profiles.capture_by_display(&exe, true) {
            self.write_profiles();
        }
        self.signal(Signal::DisplayTaken { exe });
        // Out of a pause the buffer starts over, as it does resumed.
        if self.mode == State::Paused {
            self.reset_buffer();
            self.forget_recordings();
            self.out.push(Effect::Tray(TrayState::Armed));
        }
        self.retry_generation += 1; // a retry still waiting is not wanted now
        self.retry_delay = RETRY.0;
        self.pipeline_error = None;
        self.mode = State::Armed;
        self.retargeted = true;
        self.announced = false;
        self.stop_pipeline();
        self.start_pipeline();
    }

    fn disarm(&mut self) {
        self.stop_pipeline();
        if self.target.as_ref().is_some_and(|t| !t.is_desktop()) {
            self.played = Some(self.now);
        } else if !self.holds_played() {
            self.played = None;
        }
        self.target = None;
        self.wrong_target = None;
        self.display_offer = None;
        self.pipeline_error = None;
        if self.mode != State::Paused {
            self.mode = State::Idle;
            self.out.push(Effect::Tray(TrayState::Idle));
        }
        self.release_later();
    }

    /// Capture stopped: the buffers stay saveable for the time the config keeps
    /// them, then are let go.
    fn release_later(&mut self) {
        self.idle_since = Some(self.now);
        self.schedule_release(self.kept_for());
    }

    /// How long the config keeps the buffers once capture stops.
    fn kept_for(&self) -> Duration {
        Duration::from_secs(u64::from(self.config.buffer.keep_seconds))
    }

    fn schedule_release(&mut self, after: Duration) {
        self.release_generation += 1;
        self.out.push(Effect::Schedule {
            after,
            timer: Timer::Release(self.release_generation),
        });
    }

    fn on_release(&mut self, generation: u64) {
        if generation != self.release_generation || self.capturing() {
            return;
        }
        self.release_generation += 1;
        self.idle_since = None;
        self.signal(Signal::Released);
        self.fallback.again();
        self.clear_buffer();
        self.forget_recordings();
        self.sync_sources();
    }

    fn on_pipeline(&mut self, id: u64, event: PipelineEvent) {
        if Some(id) != self.pipeline {
            return; // a stopped pipeline's last words
        }
        match event {
            PipelineEvent::Started {
                stream,
                backend,
                settings,
                buffer_cleared,
            } => self.on_started(stream, backend, settings, buffer_cleared),
            PipelineEvent::Stalled(stalled) => {
                // A still desktop is no news: it comes and goes all day.
                if !self.on_desktop() {
                    self.signal(Signal::Stalled(stalled));
                }
                self.stalled = stalled;
                // A game behind another window may stop drawing: not trouble yet.
                // Its stall counts if it lasts with the game in front.
                self.stall_away = (stalled && !self.target_in_front()).then_some(None);
                if !stalled {
                    self.withdraw_display();
                }
                self.hud_update();
                if self.stall_counts() {
                    self.stall_noticed();
                }
            }
            PipelineEvent::Progress { frames, dropped } => {
                self.fallback.recording(self.now);
                if let Some((status, _)) = self.encoder.as_mut() {
                    status.frames = frames;
                }
                // A capture started again after a failure says nothing of a stall: that
                // it runs is said here.
                if !self.stalled {
                    self.withdraw_display();
                }
                // Reported every few seconds: a burst of skipped frame times since
                // the last report is worth a look; one or two are not.
                let fresh = dropped.saturating_sub(self.dropped_seen);
                self.dropped_seen = dropped;
                self.dropping = fresh >= DROPPED_MIN;
                if self.dropping {
                    self.notice(OverlayEvent::DroppedFrames {
                        count: u32::try_from(fresh).unwrap_or(u32::MAX),
                    });
                }
                self.hud_update();
            }
            PipelineEvent::Cost {
                take,
                encode,
                frames,
            } => {
                if frames > 0 {
                    let frames = u32::try_from(frames).unwrap_or(u32::MAX);
                    self.frame_cost = Some((take / frames, encode / frames));
                }
            }
            PipelineEvent::Stopped(result) => {
                self.finish_tail(self.now);
                self.pipeline = None;
                self.encoder = None;
                self.stalled = false;
                self.dropping = false;
                self.frame_cost = None;
                self.hud_load = None;
                self.hud_update();
                self.on_stopped(result);
            }
        }
    }

    fn on_started(
        &mut self,
        stream: StreamInfo,
        backend: String,
        settings: Settings,
        buffer_cleared: bool,
    ) {
        self.signal(Signal::Capturing {
            backend: backend.clone(),
            stream,
            buffer_cleared,
        });
        self.mode = State::Armed;
        self.pipeline_error = None;
        self.retry_delay = RETRY.0;
        self.fallback.started(self.now);
        self.last_encoder = Some((backend.clone(), settings));
        self.stream = self.target.as_ref().map(|target| Buffered {
            game: target.game(),
            asked: self.asked(),
            fps: stream.fps,
            canvas: self.canvas,
        });
        if buffer_cleared {
            self.played = None;
        }
        self.encoder = Some((
            EncoderStatus {
                backend,
                codec: stream.codec,
                rate_control: settings.rate_control,
                width: stream.width,
                height: stream.height,
                fps: stream.fps,
                bitrate_kbps: u32::try_from(settings.bitrate / 1000).unwrap_or(u32::MAX),
                frames: 0,
            },
            settings,
        ));
        self.hud_update();
        if !self.announced {
            self.announced = true;
            self.cue(cue::ARMED);
            let game = self
                .target
                .as_ref()
                .map(|t| t.name.clone())
                .unwrap_or_default();
            let event = if std::mem::take(&mut self.retargeted) {
                OverlayEvent::Retargeted { game }
            } else {
                OverlayEvent::Armed { game }
            };
            self.overlay(event);
        }
        if let Some(target) = self.target.clone()
            && !target.is_desktop()
            && !self.met(&target)
        {
            if self.met.len() == MET {
                self.met.remove(0);
            }
            self.met.push((target.pid, target.facts.exe));
        }
        if buffer_cleared {
            self.notice(OverlayEvent::BufferReset);
        }
        self.dropped_seen = 0;
        if let Some(id) = self.pipeline {
            self.out.push(Effect::Schedule {
                after: REFERENCE_FIRST,
                timer: Timer::Reference(id),
            });
        }
    }

    fn on_stopped(&mut self, result: Result<(), PipelineError>) {
        match result {
            Ok(()) => {
                self.signal(Signal::PipelineFinished);
                self.disarm();
            }
            Err(PipelineError::TargetClosed) => {
                // The last focused window is usually the game that just closed: only
                // another app may be armed from it before the next tick, and never the
                // desktop. The game may be opening its next window, and what the main
                // display is now is told by then.
                let game = self.target.as_ref().filter(|t| !t.is_desktop());
                let closed = game.map(|t| t.pid);
                self.signal(Signal::GameClosed);
                self.disarm();
                self.gone = closed.or(self.gone);
                let focused = self.focused.clone().filter(|w| Some(w.pid) != closed);
                self.closed = true;
                self.on_foreground(focused);
                // Nor from that tick, where it was a game: it finds the window gone.
                self.closed = closed.is_some() && self.target.is_none();
            }
            Err(error) => {
                let delay = self.retry_delay;
                let capture = matches!(error, PipelineError::Capture(_));
                self.signal(Signal::PipelineFailed {
                    error: error.to_string(),
                    retry_in: delay,
                });
                if matches!(error, PipelineError::Encode(_)) && self.fallback.failed(self.now) {
                    self.signal(Signal::SoftwareEncoder);
                }
                self.pipeline_error = Some(error.to_string());
                self.mode = State::Recovering;
                self.retry_generation += 1;
                self.retry_delay = (delay * 2).min(RETRY.1);
                self.out.push(Effect::Schedule {
                    after: delay,
                    timer: Timer::Retry(self.retry_generation),
                });
                if capture {
                    self.offer_display();
                }
            }
        }
    }

    fn on_retry(&mut self, generation: u64) {
        if generation != self.retry_generation || self.mode != State::Recovering {
            return;
        }
        if self.target_alive() && !(self.on_desktop() && self.desktop_waits()) {
            self.start_pipeline();
        } else {
            self.disarm();
        }
    }

    // ---- hotkeys and requests -----------------------------------------------------

    fn on_hotkey(&mut self, action: HotkeyAction, at: Timestamp, focused: Option<Window>) {
        match action {
            HotkeyAction::Save => self.press(self.save_seconds(), at),
            HotkeyAction::SaveSecondary => self.press(self.config.saves().secondary_seconds, at),
            HotkeyAction::Screenshot => {
                if self.capturing() {
                    self.cue(cue::PRESS);
                    self.out.push(Effect::Screenshot {
                        root: self.clips_root(),
                        spares: self.spares(),
                    });
                } else {
                    self.cue(cue::FAILED);
                }
            }
            HotkeyAction::Retarget => {
                self.cue(cue::PRESS);
                // With the display offered for the game in front, it takes the offer.
                let offered = self.target.as_ref().is_some_and(|t| {
                    self.display_offer.is_some() && focused.as_ref().is_none_or(|f| f.pid == t.pid)
                });
                if offered {
                    self.take_display();
                    return;
                }
                match focused.filter(|w| can_retarget(&w.facts)) {
                    Some(window) => {
                        let game =
                            matches!(classify(&window.facts, &self.config.games).0, Verdict::Game);
                        // Out of a pause the buffer starts over, as it does resumed.
                        if self.mode == State::Paused {
                            self.reset_buffer();
                            self.forget_recordings();
                        }
                        self.mode = State::Idle;
                        self.arm(window, None);
                        // Capture starting says so as "retargeted", not "armed".
                        self.retargeted = true;
                        // A window picked by hand that is no game is kept: a game
                        // in front does not take it over.
                        self.held = !game;
                    }
                    None => self.cue(cue::FAILED),
                }
            }
            HotkeyAction::NextScene => self.step_scene(true),
            HotkeyAction::PreviousScene => self.step_scene(false),
            // A marker only means something inside a buffer that is filling.
            HotkeyAction::Marker => {
                if self.capturing() {
                    self.markers.push_back(at);
                    self.signal(Signal::Marker);
                    self.cue(cue::MARKER);
                } else {
                    self.cue(cue::FAILED);
                }
            }
        }
    }

    /// Shows the game's next scene (or previous), round at the ends, as Studio's
    /// click does: the profile changes hot, so no frame is lost, and is
    /// written. With one scene there is nowhere to go.
    fn step_scene(&mut self, forward: bool) {
        let mut profile = self.active_profile().into_owned();
        let n = profile.scenes.len();
        if n < 2 {
            self.cue(cue::FAILED);
            return;
        }
        let at = profile.shown_index().unwrap_or(0);
        let to = if forward {
            (at + 1) % n
        } else {
            (at + n - 1) % n
        };
        profile.scene = profile.scenes[to].id;
        let mut next = self.profiles.clone();
        next.set(profile);
        self.apply_profiles(next);
        self.write_profiles();
        self.cue(cue::PRESS);
    }

    fn on_request(&mut self, id: RequestId, request: Request, now: Timestamp) {
        match request {
            Request::Status { sources } => self.out.push(Effect::ReplyStatus { id, sources }),
            Request::Save { seconds } => {
                let seconds = if seconds == 0 {
                    self.save_seconds()
                } else {
                    seconds.min(self.config.buffer.seconds)
                };
                self.save(seconds, now, Some(id));
            }
            Request::Pause => {
                self.pause();
                self.reply(Some(id), Response::Done);
            }
            Request::Resume => {
                self.resume();
                self.reply(Some(id), Response::Done);
            }
            Request::Profiles => {
                let profiles = Box::new(self.profiles.clone());
                self.reply(Some(id), Response::Profiles(profiles));
            }
            Request::CaptureByDisplay { exe, display } => {
                self.change_profiles(id, |m| m.capture_by_display(&exe, display));
            }
            Request::ForgetGame(exe) => self.change_profiles(id, |m| {
                let known = m.profiles.forget(&exe);
                if known {
                    m.write_profiles();
                }
                known
            }),
            Request::SetProfile(profile) => self.change_profiles(id, |m| {
                m.set_profile(*profile);
                true
            }),
            Request::Preview { width, height } => {
                self.out.push(Effect::ReplyPreview { id, width, height });
            }
            Request::Levels => {
                let sources = self
                    .tracks
                    .iter()
                    .filter(|t| t.id.is_some())
                    .filter_map(|t| Some((t.spec.key.clone(), t.spec.key.source()?.id())))
                    .collect();
                self.out.push(Effect::ReplyLevels { id, sources });
            }
            Request::DebugEvent(name) => self.debug_event(id, &name),
            Request::PreviewOverlay => self.preview_overlay(id, now),
            Request::LendKeys => self.lend_keys(id),
            Request::Library => self.library.request(id, now, &mut self.out),
            Request::EditClip { id: clip, edit } => {
                self.library.edit(id, clip, &edit, &mut self.out);
            }
            Request::DeleteClip(clip) => self.library.delete(id, &clip, &mut self.out),
            Request::UndoDelete(clip) => self.library.undo(id, &clip, &mut self.out),
            Request::SaveEdits { id: clip, edits } => {
                let root = self.clips_root();
                let index = self.library.known();
                self.exports
                    .save_edits(id, index, root, clip, edits.finite(), &mut self.out);
            }
            Request::Export { id: clip, edits } => {
                let order = ExportOrder {
                    job: 0,
                    root: self.clips_root(),
                    id: clip,
                    edits: edits.finite(),
                    audio_bitrate: self.config.audio.bitrate_kbps * 1000,
                    encoder: self.config.encode.encoder,
                    share: None,
                };
                let index = self.library.index();
                self.exports.start(id, index, order, &mut self.out);
            }
            Request::Share {
                id: clip,
                edits,
                preset,
                ladder,
            } => {
                let order = ExportOrder {
                    job: 0,
                    root: self.clips_root(),
                    id: clip,
                    edits: edits.finite(),
                    audio_bitrate: preset.audio_kbps * 1000,
                    encoder: self.config.encode.encoder,
                    share: Some(ShareOrder {
                        preset: *preset,
                        ladder: *ladder,
                    }),
                };
                let index = self.library.index();
                self.exports.start(id, index, order, &mut self.out);
            }
            Request::CancelExport => self.exports.cancel(id, &mut self.out),
        }
    }

    /// Writes the profiles, unless the file could not be read: then it is left
    /// as it is, for the user to mend.
    fn write_profiles(&mut self) {
        if self.profiles_error.is_none() {
            if self.written.len() == WRITTEN {
                self.written.pop_front();
            }
            self.written.push_back(self.profiles.clone());
            self.out
                .push(Effect::WriteProfiles(Box::new(self.profiles.clone())));
        }
    }

    /// The app asks for `change`, which says whether it changed the profiles and had
    /// them written: answered once they are. While their file could not be read nothing
    /// of it would be kept, so it is refused.
    fn change_profiles(&mut self, id: RequestId, change: impl FnOnce(&mut Self) -> bool) {
        if let Some(error) = self.profiles_error.clone() {
            self.reply(Some(id), Response::Failed(Failure::Io(error)));
            return;
        }
        let before = self.profiles.clone();
        if change(self) {
            self.changing = Some((id, before));
        } else {
            self.reply(Some(id), Response::Done);
        }
    }

    /// The profiles are in their file, or could not be written: then what the app
    /// asked for is taken back, for it would be gone with the service.
    fn on_profiles_written(&mut self, result: Result<(), String>) {
        let changing = self.changing.take();
        let answer = match result {
            Ok(()) => Response::Done,
            Err(error) => {
                self.written.pop_back();
                if let Some((_, before)) = &changing {
                    self.take_back(before.clone());
                }
                Response::Failed(Failure::Io(error))
            }
        };
        self.reply(changing.map(|(id, _)| id), answer);
    }

    /// The profiles are `before` again, the game captured as they say.
    fn take_back(&mut self, before: Profiles) {
        let exe = self.target.as_ref().map(|t| t.facts.exe.clone());
        let moved = exe.is_some_and(|e| before.by_display(&e) != self.profiles.by_display(&e));
        self.apply_profiles(before);
        if moved {
            self.capture_again();
        }
    }

    /// Has the game `exe` captured by its display, or by its window. Whether that is
    /// news, and is being written.
    fn capture_by_display(&mut self, exe: &str, display: bool) -> bool {
        let news = self.profiles.capture_by_display(exe, display);
        if news {
            self.write_profiles();
            let running = self
                .target
                .as_ref()
                .is_some_and(|t| t.facts.exe.eq_ignore_ascii_case(exe));
            if running {
                self.display_offer = None;
                self.capture_again();
            }
        }
        news
    }

    /// Capture under way starts again, as the settings are now.
    fn capture_again(&mut self) {
        if self.capturing() {
            self.stop_pipeline();
            self.start_pipeline();
        }
    }

    fn set_profile(&mut self, profile: Profile) {
        let mut profile = profile.finite();
        let mut next = self.profiles.clone();
        profile.scenes.truncate(MAX_SCENES);
        for scene in &mut profile.scenes {
            scene.sources.truncate(MAX_SOURCES);
        }
        next.set(profile);
        self.apply_profiles(next);
        self.write_profiles();
    }

    /// The profile of the game being captured, or the default.
    pub fn active_profile(&self) -> Cow<'_, Profile> {
        let exe = self.target.as_ref().map_or("", |t| t.facts.exe.as_str());
        self.profiles.for_exe(exe)
    }

    /// Takes new profiles: a scene change for the captured game swaps in on the next
    /// frame; an output change restarts the encoder.
    fn apply_profiles(&mut self, next: Profiles) {
        let before = self.active_profile().into_owned();
        self.profiles = next;
        // The desktop captured for a display the scene no longer shows stops; one
        // it now shows starts on the next poll, as any target does.
        if self.on_desktop() && !self.wants_desktop() {
            self.signal(Signal::PipelineFinished);
            self.disarm();
            return;
        }
        let after = self.active_profile().into_owned();
        match before.change(&after) {
            Change::Same => {}
            Change::Hot => {
                self.signal(Signal::ProfileApplied {
                    name: after.name.clone(),
                    cold: false,
                });
                // The scene, or the game's own mixer: tracks take it on the next sync.
                self.out.push(Effect::SetScene(after.sources().to_vec()));
            }
            Change::Cold => {
                self.signal(Signal::ProfileApplied {
                    name: after.name.clone(),
                    cold: true,
                });
                if self.capturing() {
                    self.stop_pipeline();
                    self.start_pipeline();
                } else {
                    self.out.push(Effect::SetScene(after.sources().to_vec()));
                }
            }
        }
    }

    /// The save hotkey's length: the captured game's own where games have theirs.
    fn save_seconds(&self) -> u32 {
        let game = self.target.as_ref().or(self.last_target.as_ref());
        self.config
            .save_seconds(game.map_or("", |g| g.facts.exe.as_str()))
    }

    /// A save hotkey was pressed `at`: its clip ends there, or goes on for as long as
    /// the config says while capture runs.
    fn press(&mut self, seconds: u32, at: Timestamp) {
        // One that still goes on ends here: no moment is lost to a second press.
        self.finish_tail(at);
        let after = self.config.save.after_seconds;
        if !self.config.save.after || !self.capturing() || self.last_encoder.is_none() {
            self.save(seconds, at, None);
            return;
        }
        self.acknowledge(seconds, after);
        self.saving += 1;
        self.tail_generation += 1;
        self.tail = Some(Tail {
            pressed: at,
            seconds,
        });
        self.out.push(Effect::Schedule {
            after: Duration::from_secs(u64::from(after))
                .saturating_sub(self.now.saturating_since(at)),
            timer: Timer::Tail(self.tail_generation),
        });
    }

    fn on_tail(&mut self, generation: u64) {
        if generation == self.tail_generation {
            self.finish_tail(self.now);
        }
    }

    /// The clip that goes on after its press ends `at`, and is saved.
    fn finish_tail(&mut self, at: Timestamp) {
        let Some(tail) = self.tail.take() else {
            return;
        };
        self.saving = self.saving.saturating_sub(1);
        let on = at.saturating_since(tail.pressed).as_millis().div_ceil(1000);
        let seconds = tail.seconds + u32::try_from(on).unwrap_or(u32::MAX - tail.seconds);
        self.order(seconds.min(self.config.buffer.seconds), at, None);
    }

    /// A press is heard and seen at once: the cue goes out first, before anything that
    /// could wait, then the overlay's catch, for a clip that goes on for `after` seconds.
    fn acknowledge(&mut self, seconds: u32, after: u32) {
        // A real save takes the overlay over: the preview's card never lands on its
        // catch.
        self.preview.stop(self.hud_shown, &mut self.out);
        self.cue(cue::PRESS);
        // Catch the moment begins at the press; the result follows the file.
        let buffer = Duration::from_secs(u64::from(self.config.buffer.seconds));
        let on = Duration::from_secs(u64::from(after));
        let ms = |d: Duration| u64::try_from(d.min(buffer).as_millis()).unwrap_or(u64::MAX);
        self.overlay(OverlayEvent::SavePressed {
            requested_ms: ms(Duration::from_secs(u64::from(seconds)) + on),
            held_ms: ms(self.buffered + on),
        });
    }

    fn save(&mut self, seconds: u32, at: Timestamp, request: Option<RequestId>) {
        self.acknowledge(seconds, 0);
        self.order(seconds, at, request);
    }

    /// Has the last `seconds` before `at` cut from the buffer and written.
    fn order(&mut self, seconds: u32, at: Timestamp, request: Option<RequestId>) {
        let Some((encoder, settings)) = self.last_encoder.clone() else {
            let focused = self.focused.as_ref().map(|w| &w.facts);
            self.signal(Signal::NothingCaptured {
                focused: focused.map(|f| f.exe.clone()),
                why: focused.map(|f| classify(f, &self.config.games).1),
            });
            self.on_saved(request, "", Err(Failure::BufferEmpty));
            return;
        };
        let (tracks, webcam) = self.save_sources();
        let order = SaveOrder {
            tracks,
            webcam,
            markers: self.markers.iter().copied().collect(),
            request,
            seconds,
            pressed: at,
            root: self.clips_root(),
            spares: self.spares(),
            encoder,
            settings,
        };
        self.saving += 1;
        self.out.push(Effect::Save(Box::new(order)));
    }

    /// `glint debug-event`: an event as if it happened, with its cue.
    fn debug_event(&mut self, id: RequestId, name: &str) {
        match OverlayEvent::sample(name) {
            Some(event) => {
                self.notice(event);
                self.reply(Some(id), Response::Done);
            }
            None => self.reply(
                Some(id),
                Response::Failed(Failure::Io(format!("no event called {name}"))),
            ),
        }
    }

    /// The overlay page's play button: the page's sample, played
    /// on the overlay as over a game, with its cues. The card is the game's
    /// reference frame, read where it is; nothing is saved, written or told as a real
    /// event. Refused with Show off, and while a real save is being written, so its
    /// catch stays its own; pressed again while one plays, it plays on.
    fn preview_overlay(&mut self, id: RequestId, now: Timestamp) {
        let overlay = &self.config.overlay;
        if !overlay.enabled {
            let off = Failure::Io("the overlay is off".to_owned());
            self.reply(Some(id), Response::Failed(off));
            return;
        }
        if self.saving > 0 {
            self.reply(Some(id), Response::Failed(Failure::Busy));
            return;
        }
        if !self.preview.playing(now) {
            let game = self.target.as_ref().or(self.last_target.as_ref());
            let frame = game
                .and_then(|g| {
                    glint_core::paths::reference_file(&self.env.reference_dir, &g.facts.exe)
                })
                .map(|path| path.display().to_string())
                .unwrap_or_default();
            let name = game.map(|g| g.name.clone()).unwrap_or_default();
            let seconds = self.config.saves().seconds;
            let steps =
                glint_overlay::preview::steps(overlay, &name, seconds, &frame, self.env.pace);
            let light = overlay.hud && self.hud_shown.is_none();
            if !steps.is_empty() || light {
                let leave = self.env.pace.leave;
                self.preview
                    .start(now, steps, overlay, leave, light, &mut self.out);
            }
        }
        self.reply(Some(id), Response::Done);
    }

    /// Timer `generation` of the overlay's preview is due.
    fn on_preview(&mut self, generation: u64, now: Timestamp) {
        let overlay = &self.config.overlay;
        self.preview
            .due(generation, now, overlay, self.hud_shown, &mut self.out);
    }

    /// The shell answered an [`Effect::Save`].
    fn on_save_done(
        &mut self,
        request: Option<RequestId>,
        game: &str,
        result: Result<Saved, Failure>,
    ) {
        self.saving = self.saving.saturating_sub(1);
        self.on_saved(request, game, result);
    }

    /// The shell answered an [`Effect::Screenshot`].
    fn on_screenshot(&mut self, result: Result<(PathBuf, Game), String>) {
        match result {
            Ok((file, game)) => self.notice(OverlayEvent::Screenshot {
                game: game.name,
                file: file.display().to_string(),
            }),
            Err(error) => {
                self.signal(Signal::ScreenshotFailed(error));
                self.cue(cue::FAILED);
            }
        }
    }

    /// Where a clip goes that the clips root does not take, in order.
    fn spares(&self) -> [PathBuf; 2] {
        let env = &self.env;
        [env.default_clips_root.clone(), env.last_clips_root.clone()]
    }

    fn on_saved(&mut self, request: Option<RequestId>, game: &str, result: Result<Saved, Failure>) {
        let response = match result {
            Ok(saved) => {
                // A clip its own folder did not take is in a spare one, which Clips does
                // not show: the card says so in the game's place, and it is heard.
                let holds = Path::new(&saved.path).ancestors().nth(3);
                let spare = self.spares().into_iter().find(|s| holds == Some(s));
                let game = if let Some(spare) = spare.filter(|s| *s != self.clips_root()) {
                    self.cue(cue::WARN);
                    short_name(&spare)
                } else {
                    self.cue(cue::SAVED);
                    game.to_owned()
                };
                // The new clip joins the library (the Clips tab lands it).
                self.library.scan(self.now, &mut self.out);
                self.overlay(OverlayEvent::Saved {
                    duration_ms: saved.duration_ms,
                    requested_ms: saved.requested_ms,
                    thumbnail: ClipPaths::for_video(Path::new(&saved.path))
                        .thumbnail
                        .display()
                        .to_string(),
                    clip: saved.path.clone(),
                    game,
                });
                if self.config.save.copy {
                    self.out.push(Effect::CopyFile(PathBuf::from(&saved.path)));
                }
                self.last_save = Some(saved.clone());
                Response::Saved(saved)
            }
            Err(failure) => {
                self.signal(Signal::SaveFailed(failure.clone()));
                self.cue(cue::FAILED);
                self.overlay(OverlayEvent::SaveFailed(failure.clone()));
                Response::Failed(failure)
            }
        };
        self.reply(request, response);
    }

    fn pause(&mut self) {
        if self.mode == State::Paused {
            return;
        }
        self.signal(Signal::Paused);
        self.stop_pipeline();
        self.mode = State::Paused;
        self.wrong_target = None;
        self.out.push(Effect::Tray(TrayState::Paused));
        self.release_later();
    }

    fn resume(&mut self) {
        if self.mode != State::Paused {
            return;
        }
        self.signal(Signal::Resumed);
        self.reset_buffer();
        self.forget_recordings();
        self.mode = State::Idle;
        self.out.push(Effect::Tray(TrayState::Idle));
        let target = self.target.take();
        match target {
            Some(target) if target.is_desktop() || self.alive => self.arm(target, None),
            _ => {
                let focused = self.focused.clone();
                self.on_foreground(focused);
            }
        }
    }

    // ---- config and hotkeys -------------------------------------------------------

    fn apply_config(&mut self, config: Config) {
        let config = config.sanitized();
        self.config_error = None;
        if config == self.config {
            return;
        }
        self.signal(Signal::ConfigChanged);
        let old = std::mem::replace(&mut self.config, config);
        self.out
            .push(Effect::Volume(self.config.sound.master_volume.get()));
        self.out.push(Effect::BufferLimits(limits(&self.config)));
        if old.system.priority != self.config.system.priority {
            self.out.push(Effect::Priority(self.config.system.priority));
        }
        // A release waiting under the old time counts from when capture stopped.
        if old.buffer.keep_seconds != self.config.buffer.keep_seconds
            && let Some(since) = self.idle_since
        {
            let waited = self.now.saturating_since(since);
            self.schedule_release(self.kept_for().saturating_sub(waited));
        }
        if old.look != self.config.look {
            let look = Box::new(self.config.look.clone());
            self.out.push(Effect::Look(look));
        }
        if old.overlay != self.config.overlay || old.motion != self.config.motion {
            self.overlay_settings();
            // A new overlay thread (turned back on) starts without the HUD.
            if !old.overlay.enabled {
                self.hud_shown = None;
            }
            self.hud_update();
            let overlay = &self.config.overlay;
            self.preview.follow(overlay, self.hud_shown, &mut self.out);
        }
        let mic = &self.config.audio.mic;
        if mic.enabled && old.audio.mic.muted != mic.muted {
            self.notice(OverlayEvent::MicMuted(mic.muted));
        }
        if old.webcam.enabled != self.config.webcam.enabled {
            self.notice(OverlayEvent::WebcamToggled(self.config.webcam.enabled));
        }
        if old.clips.folder != self.config.clips.folder {
            let root = self.clips_root();
            self.library.reroot(root, self.now, &mut self.out);
        }
        if old.hotkeys != self.config.hotkeys {
            self.register_hotkeys();
        }
        // Cold changes restart the encoder; a different stream clears the buffer.
        // Desktop capture is not one: it says only what happens without a game.
        let capture = |c: &Config| (c.capture.mode, c.capture.cursor);
        let cold = old.encode != self.config.encode || capture(&old) != capture(&self.config);
        if old.encode != self.config.encode {
            self.fallback.again();
        }
        // A new H.264 profile changes the stream's parameter sets: what is buffered
        // cannot share a file with what follows, so the buffer starts over, after the
        // old encoder stops. A new codec does so on its own (the ring).
        let reprofiled = self.config.encode.codec == Codec::H264
            && old.encode.codec == Codec::H264
            && old.encode.profile != self.config.encode.profile;
        let reset = |m: &mut Self| {
            if reprofiled {
                m.reset_buffer();
            }
        };
        // On the desktop, desktop capture decides whether the game's place in the
        // scene shows it: capture starts again when that changes.
        let shown = old.capture.desktop != self.config.capture.desktop && self.on_desktop();
        if !self.wants_desktop() && self.on_desktop() {
            self.signal(Signal::PipelineFinished);
            self.disarm();
            reset(self);
        } else if (cold || shown) && self.capturing() {
            self.stop_pipeline();
            reset(self);
            self.start_pipeline();
        } else {
            reset(self);
        }
    }

    fn register_hotkeys(&mut self) {
        let h = &self.config.hotkeys;
        let configured = [
            (HotkeyAction::Save, h.save.clone()),
            (HotkeyAction::SaveSecondary, h.save_secondary.clone()),
            (HotkeyAction::Screenshot, h.screenshot.clone()),
            (HotkeyAction::Retarget, h.retarget.clone()),
            (HotkeyAction::Marker, h.marker.clone()),
            (HotkeyAction::NextScene, h.next_scene.clone()),
            (HotkeyAction::PreviousScene, h.previous_scene.clone()),
        ];
        let mut wanted = Vec::new();
        let mut statuses = Vec::new();
        let mut problems = Vec::new();
        for (action, text) in configured {
            match Hotkey::parse(&text) {
                Ok(hotkey) => {
                    wanted.push((action, hotkey));
                    statuses.push(HotkeyStatus {
                        action,
                        combo: hotkey.to_string(),
                        registered: false,
                    });
                }
                Err(HotkeyError::Empty) => statuses.push(HotkeyStatus {
                    action,
                    combo: String::new(),
                    registered: false,
                }),
                Err(error) => {
                    self.out.push(Effect::Signal(Signal::HotkeyInvalid {
                        action,
                        text: text.clone(),
                        error: error.to_string(),
                    }));
                    problems.push(Problem::HotkeyInvalid(action));
                    statuses.push(HotkeyStatus {
                        action,
                        combo: text,
                        registered: false,
                    });
                }
            }
        }
        self.hotkeys = statuses;
        self.hotkey_problems = problems;
        self.wanted_hotkeys = wanted;
        self.ask_hotkeys();
    }

    /// The keys to hold: all, but for the save keys while they are lent.
    fn held_hotkeys(&self) -> Vec<(HotkeyAction, Hotkey)> {
        let lent = self.lent.is_some();
        let held = |(action, _): &&(HotkeyAction, Hotkey)| !lent || *action != HotkeyAction::Save;
        self.wanted_hotkeys.iter().filter(held).cloned().collect()
    }

    fn ask_hotkeys(&mut self) {
        self.hotkeys_asked = self.now;
        let held = self.held_hotkeys();
        self.out.push(Effect::RegisterHotkeys(held));
    }

    /// The save keys go to the app's window for a while.
    fn lend_keys(&mut self, id: RequestId) {
        if self.lent.replace(self.now + LENT).is_none() {
            self.ask_hotkeys();
        }
        self.reply(Some(id), Response::Done);
    }

    /// They come back once no one asks for them, or at once as another window comes to
    /// the front: a press there is a save.
    fn take_keys_back(&mut self, front: Option<&Window>) {
        let app = front.is_some_and(|w| w.facts.exe.eq_ignore_ascii_case(APP));
        if self.lent.is_some_and(|until| !app || self.now >= until) {
            self.lent = None;
            self.ask_hotkeys();
        }
    }

    /// Asks for the keys again while another program holds one: it may be closed by
    /// now. Those Glint has already stay as they are.
    fn retry_hotkeys(&mut self) {
        let taken = |p: &Problem| matches!(p, Problem::HotkeyTaken(_));
        if self.hotkey_problems.iter().any(taken)
            && self.now.saturating_since(self.hotkeys_asked) >= HOTKEY_RETRY
        {
            self.ask_hotkeys();
        }
    }

    fn on_hotkeys_granted(&mut self, granted: &[bool]) {
        for ((action, hotkey), ok) in self.held_hotkeys().iter().zip(granted) {
            if let Some(status) = self.hotkeys.iter_mut().find(|s| s.action == *action) {
                status.registered = *ok;
            }
            // Said when it changes, not at every try.
            let taken = Problem::HotkeyTaken(*action);
            let known = self.hotkey_problems.contains(&taken);
            let (action, combo) = (*action, hotkey.to_string());
            if *ok && known {
                self.hotkey_problems.retain(|p| *p != taken);
                let freed = Signal::HotkeyFreed { action, combo };
                self.out.push(Effect::Signal(freed));
            } else if !ok && !known {
                self.hotkey_problems.push(taken);
                let taken = Signal::HotkeyTaken { action, combo };
                self.out.push(Effect::Signal(taken));
            }
        }
    }
}
