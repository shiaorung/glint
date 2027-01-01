//! Messages between the service and its clients, over any byte
//! stream: a named pipe on Windows, memory in tests.
//!
//! Wire format:
//! - **Handshake**, each side once, first: the magic `GLNT` and the protocol version
//!   as a little-endian `u32`. It never changes shape, so every Glint can read every
//!   other Glint's version and refuse cleanly instead of misreading a message.
//! - **Frames** after a matching handshake: a little-endian `u32` length, then a
//!   postcard-encoded message. A client sends a [`Request`]; the service answers each
//!   with exactly one [`Response`].
//!
//! Postcard has no field names, so any change to a message changes its bytes. The
//! fixture test in this module compares sample messages with
//! `fixtures/ipc/v<PROTOCOL>.hex`; a change without a protocol bump fails it.
//!
//! Versions: 1 (status, save, pause, resume). 2: audio tracks and
//! webcam in the status, the marker hotkey, silent-track and failed-source problems.
//! 3: profiles (get, set) and preview frames for Studio; frames up to 8 MiB.
//! 4: overlay events triggered by name for testing (`glint debug-event`).
//! 5: the library (the index; title, star and tag edits; delete with undo)
//! and the library's revision in the status. 6: edit lists saved beside
//! clips, exports with their progress in the status. 7: shares (an export
//! to a preset, fitted to its size cap), with the preset and attempt in the
//! status and the two ways a share is refused. 8: what capture costs,
//! per source, for the System tab's readout. 11: displays: the
//! status lists them, a source can show one, and a preview carries their frames.
//! 12: profiles carry the games captured by their display, and a game is
//! moved to or from its display by name. 13: windows:
//! the status lists the apps with a window, and a preview carries each
//! capture beside the game by its key. 14: a source can be a solid color.
//! 15: a source can be words. 16: a source can be a
//! folder's pictures, one after another. 17: a source can
//! be a video file. 18: a source can be a video capture
//! device; the status lists them. 19: a profile holds
//! scenes, one of them shown, and hotkeys show the next or previous.
//! 32: the overlay page plays its sample on the overlay itself.
//! 33: each library entry carries the bytes the clip takes.
//! 39: the guide has the save keys pressed in its own window.
//! 40: an edit can stretch the picture without its black bars.

use std::io::{self, Read, Write};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::config::{EncoderChoice, TrackRole};
use crate::edits::EditList;
use crate::library::{ClipEdit, ClipId, Index};
use crate::media::{AudioCodec, Codec, RateControl};
use crate::presets::{Ladder, Preset};
use crate::profiles::{Profile, Profiles};

/// The protocol version this build speaks.
pub const PROTOCOL: u32 = 40;

/// The window class of the app's window, so the service can find it (quitting Glint
/// from the tray closes the app too).
pub const APP_WINDOW_CLASS: &str = "GlintApp";

/// Where the app comes up when something outside it opens it: the
/// tray's menu starts the app with [`Show::args`], and an app started while one is
/// open hands the place to it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Show {
    /// As it was: the place it shows, or the one it last closed on.
    #[default]
    AsItWas,
    /// On Clips.
    Clips,
}

impl Show {
    /// The app's command line for it.
    pub fn args(self) -> &'static [&'static str] {
        match self {
            Self::AsItWas => &[],
            Self::Clips => &["--clips"],
        }
    }

    /// What a command line asks for; anything else on it is ignored.
    pub fn from_args<S: AsRef<str>>(args: impl IntoIterator<Item = S>) -> Self {
        if args.into_iter().any(|a| a.as_ref() == "--clips") {
            Self::Clips
        } else {
            Self::AsItWas
        }
    }
}

/// First bytes of every handshake.
pub const MAGIC: [u8; 4] = *b"GLNT";

/// Largest frame either side accepts: room for a preview's frames (the game, the
/// camera and a few displays), while a bad length still cannot allocate gigabytes.
pub const MAX_FRAME: u32 = 32 << 20;

/// What a client asks.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Request {
    /// Report state (`glint status`). With `sources`, the lists of apps with a
    /// window or sound open, of cameras and of mics are listed again where stale, for
    /// Studio's pickers and the names the System tab shows; without, they come as
    /// last listed and nothing is listed.
    Status {
        /// List the sources again where stale.
        sources: bool,
    },
    /// Save the last `seconds`; 0 means the primary length from config (`glint save`).
    Save {
        /// Seconds to save, or 0.
        seconds: u32,
    },
    /// Stop capturing. The buffer stays and can still be saved.
    Pause,
    /// Capture again. The buffer starts over.
    Resume,
    /// Every profile.
    Profiles,
    /// Apply and keep a profile: a scene change shows on the next frame, an
    /// output change restarts the encoder.
    SetProfile(Box<Profile>),
    /// Capture `exe` by its display (`true`) or its window from now on, and keep it.
    /// A running capture of it restarts so.
    CaptureByDisplay {
        /// The game's executable.
        exe: String,
        /// By its display.
        display: bool,
    },
    /// Take the game `exe` (its executable) off the games Studio offers, and keep
    /// it off: forgotten, or hidden with its own profile kept, until it is
    /// captured again.
    ForgetGame(String),
    /// The newest game and camera frames, each fitted within `width` by `height`, for
    /// Studio's preview.
    Preview {
        /// Widest frame wanted.
        width: u32,
        /// Tallest frame wanted.
        height: u32,
    },
    /// Show an overlay event by name, with its cue, as if it happened (testing,
    /// `glint debug-event`).
    DebugEvent(String),
    /// The library index.
    Library,
    /// Change a clip's title, star or tags; written to its sidecar.
    EditClip {
        /// Which clip.
        id: ClipId,
        /// What changes.
        edit: ClipEdit,
    },
    /// Delete a clip: it leaves the library now, and goes to the Recycle Bin
    /// with its companion files once the undo time is over.
    DeleteClip(ClipId),
    /// Take back a delete while its undo time lasts.
    UndoDelete(ClipId),
    /// Keep a clip's edit list beside it. The clip itself is never touched.
    SaveEdits {
        /// Which clip.
        id: ClipId,
        /// The edits.
        edits: Box<EditList>,
    },
    /// Export a clip through an edit list into `Exports`. One at a time;
    /// progress and the result show in the status.
    Export {
        /// Which clip.
        id: ClipId,
        /// The edits.
        edits: Box<EditList>,
    },
    /// Stop the running export. Nothing of it is left on disk.
    CancelExport,
    /// Export a clip through an edit list to a preset, fitted to its size
    /// cap by the ladder: an export, so one at a time, stopped with
    /// [`Request::CancelExport`], its progress in the status.
    Share {
        /// Which clip.
        id: ClipId,
        /// The edits.
        edits: Box<EditList>,
        /// Where it is going, as `presets.toml` says now.
        preset: Box<Preset>,
        /// How its cap is met.
        ladder: Box<Ladder>,
    },
    /// Each source's levels since the last ask: Studio's meters ask
    /// several times a second while the mixer shows.
    Levels,
    /// Play the overlay's sample on the overlay, live, as it shows over a game, with
    /// its cues: the overlay page's preview. Nothing is saved,
    /// written, filed or told as a real event. Answered `Done`, also while one plays
    /// (it plays on); refused with the overlay off, and `Busy` while a save is
    /// being written.
    PreviewOverlay,
    /// The save keys go to the app's window, not to a save: its guide has them pressed.
    /// They are lent for [`LENT`] from the last of these, and only while that window is
    /// in front.
    LendKeys,
}

/// How long the save keys stay lent to the app's window.
pub const LENT: std::time::Duration = std::time::Duration::from_secs(3);

/// A source's levels in [`Response::Levels`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SourceLevel {
    /// The source, by `mixer::Source::id`.
    pub source: String,
    /// Peaks and RMS since the last ask.
    pub level: crate::mixer::Level,
}

/// The service's answer to one request.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Response {
    /// Answer to [`Request::Status`]. Boxed: it is far larger than the others.
    Status(Box<Status>),
    /// A clip was written.
    Saved(Saved),
    /// A clip was not written.
    Failed(Failure),
    /// Pause, resume or a profile change took effect.
    Done,
    /// Answer to [`Request::Profiles`].
    Profiles(Box<Profiles>),
    /// Answer to [`Request::Preview`].
    Preview(Box<Preview>),
    /// Answer to [`Request::Library`].
    Library(Box<Index>),
    /// Answer to [`Request::Levels`]: each source being captured.
    Levels(Vec<SourceLevel>),
}

/// A small picture: BGRA rows, `width * 4` bytes each.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Image {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// The pixels.
    #[serde(with = "bytes")]
    pub bgra: Vec<u8>,
}

/// A byte vector as one run of bytes. Postcard writes it as it writes any `Vec<u8>`
/// (the length, then the bytes), so the wire is unchanged; but serde's own `Vec<u8>`
/// goes through each byte apart, 1.5 ms a 960 by 540 frame each way, against 0.25
/// as one run.
mod bytes {
    use serde::{Deserializer, Serializer};

    pub(super) fn serialize<S: Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_bytes(bytes)
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Vec<u8>, D::Error> {
        struct Bytes;
        impl serde::de::Visitor<'_> for Bytes {
            type Value = Vec<u8>;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("bytes")
            }
            fn visit_bytes<E>(self, bytes: &[u8]) -> Result<Vec<u8>, E> {
                Ok(bytes.to_vec())
            }
        }
        deserializer.deserialize_bytes(Bytes)
    }
}

/// What Studio shows behind its layout.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Preview {
    /// The game's newest frame, without the scene drawn over it.
    pub game: Option<Image>,
    /// The camera's newest frame, if it runs.
    pub webcam: Option<Image>,
    /// Each shown capture's newest frame (a display's, a window's), by its key
    /// (`glint_core::scene::Source::capture_key`).
    pub captures: Vec<(String, Image)>,
}

/// An app with a window that can be captured, or with sound that
/// can be recorded on a track of its own. Never its title.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppWindow {
    /// Its executable, like `Discord.exe`: what a window source names.
    pub exe: String,
    /// Its product name, else the executable's stem.
    pub name: String,
}

/// The display a source naming `name` shows, of `displays`: the one of that device
/// name (without case), or the main one when `name` is empty.
pub fn display_named<'a>(displays: &'a [Display], name: &str) -> Option<&'a Display> {
    displays.iter().find(|d| {
        if name.is_empty() {
            d.primary
        } else {
            d.name.eq_ignore_ascii_case(name)
        }
    })
}

/// A display the service can capture.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Display {
    /// Its device name, like `\\.\DISPLAY1`: what a display source names.
    pub name: String,
    /// Its size, pixels.
    pub width: u32,
    /// Its size, pixels.
    pub height: u32,
    /// Whether it is the main display.
    pub primary: bool,
    /// Its effective DPI: 96 is 100 % (0, unknown, reads as 96). The overlay's parts
    /// are this much larger on it.
    pub dpi: u32,
    /// Whether the overlay shows on it: the captured game's display, else the main
    /// one.
    pub overlay: bool,
}

impl Display {
    /// Its width in px at 100 %: what the overlay's parts are measured against.
    pub fn logical_width(&self) -> f64 {
        let dpi = if self.dpi == 0 { 96 } else { self.dpi };
        f64::from(self.width) * 96.0 / f64::from(dpi)
    }
}

/// Service state for `glint status`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Status {
    /// Service package version.
    pub version: String,
    /// What the service is doing.
    pub state: State,
    /// What is captured, when armed.
    pub target: Option<Target>,
    /// The running encoder, when armed.
    pub encoder: Option<EncoderStatus>,
    /// Replay buffer contents and caps.
    pub buffer: BufferStatus,
    /// Audio tracks being recorded, in clip order.
    pub audio: Vec<TrackStatus>,
    /// The raw camera recording, when on.
    pub webcam: Option<WebcamStatus>,
    /// Each hotkey and whether Windows gave it to Glint.
    pub hotkeys: Vec<HotkeyStatus>,
    /// Things the user may need to act on.
    pub problems: Vec<Problem>,
    /// Where clips go.
    pub clips_root: String,
    /// The last save, if any since the service started.
    pub last_save: Option<Saved>,
    /// Milliseconds since the service started.
    pub uptime_ms: u64,
    /// The library index's revision: a client asks for the library again when it
    /// moves (a clip saved, edited, deleted or cleaned).
    pub library_revision: u64,
    /// The running or last export since the service started.
    pub export: Option<ExportStatus>,
    /// What capture costs.
    pub perf: Perf,
    /// The displays connected now, the main one first.
    pub displays: Vec<Display>,
    /// The apps with a window that can be captured, each once, by name.
    pub windows: Vec<AppWindow>,
    /// The apps with sound open now, each once, by name: what can be recorded on a
    /// track of its own.
    pub sounding: Vec<AppWindow>,
    /// The video capture devices (cameras, capture cards) by name, in Windows' order.
    pub devices: Vec<String>,
    /// The video encoders this machine has, in Glint's order.
    pub encoders: Vec<EncoderOffer>,
    /// The audio input devices (microphones) by name, in Windows' order.
    pub inputs: Vec<String>,
}

/// A video encoder this machine has, and the codecs it makes.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EncoderOffer {
    /// Which one: never `Auto`.
    pub choice: EncoderChoice,
    /// Its codecs, H.264 first.
    pub codecs: Vec<Codec>,
}

/// What capture costs, per source, as last measured while it ran.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Perf {
    /// Taking the game's newest frame and composing the scene over it, µs a frame,
    /// over about a second; 0 when not capturing.
    pub picture_us: u32,
    /// Handing the frame to the encoder and collecting what it made, µs a frame.
    /// The encoder's own work runs on its engine: see `encoder_percent`.
    pub encode_us: u32,
    /// The video encoder engine's load from this process, percent, where measured.
    pub encoder_percent: Option<u8>,
    /// Frame times skipped since capture began.
    pub dropped: u64,
    /// The service's share of all the machine's processors, thousandths.
    pub cpu_permille: u16,
    /// The service's memory, MB (the buffers included).
    pub memory_mb: u32,
}

/// An export.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ExportStatus {
    /// Counts exports since the service started, so a client tells this one's
    /// result from the last one's.
    pub job: u64,
    /// The clip exported from.
    pub clip: ClipId,
    /// Where it is.
    pub state: ExportState,
    /// The preset's name for a share; empty for an export.
    pub preset: String,
    /// A share's encode under way, from 1 (the ladder may need more than one);
    /// 0 for an export.
    pub attempt: u32,
}

/// Where an export is.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ExportState {
    /// Running, this share done (0 to 1).
    Running(f32),
    /// Written; the export's id in the library.
    Done(ClipId),
    /// Not written, and nothing of it left on disk.
    Failed(Failure),
    /// Stopped on request; nothing of it left on disk.
    Cancelled,
}

/// What the service is doing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum State {
    /// Waiting for a game.
    #[default]
    Idle,
    /// Capturing into the buffer.
    Armed,
    /// Capture restarting after a failure.
    Recovering,
    /// Paused by the user.
    Paused,
}

/// The captured window or monitor.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Target {
    /// Display name.
    pub name: String,
    /// Executable file name.
    pub exe: String,
    /// Process id.
    pub pid: u32,
}

/// The running encoder.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct EncoderStatus {
    /// Backend and version, like `AMF 1.5.2`.
    pub backend: String,
    /// Codec.
    pub codec: Codec,
    /// Rate control.
    pub rate_control: RateControl,
    /// Coded width.
    pub width: u32,
    /// Coded height.
    pub height: u32,
    /// Frames per second.
    pub fps: u32,
    /// Target bitrate, kbit/s.
    pub bitrate_kbps: u32,
    /// Frames encoded since the encoder started.
    pub frames: u64,
}

/// Replay buffer contents and caps.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BufferStatus {
    /// Time covered, ms.
    pub span_ms: u64,
    /// Bytes held.
    pub bytes: u64,
    /// GOPs held.
    pub gops: u32,
    /// Age cap, s.
    pub max_seconds: u32,
    /// Memory cap, MB.
    pub max_mb: u32,
}

/// One audio track.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TrackStatus {
    /// What it records.
    pub role: TrackRole,
    /// Its name in clips: the game, input device or app.
    pub name: String,
    /// Encoder backend, once running.
    pub backend: String,
    /// Codec.
    pub codec: AudioCodec,
    /// Gain applied (0 when muted).
    pub gain: f32,
    /// Capturing now.
    pub live: bool,
    /// Silent for a while.
    pub silent: bool,
    /// Time held in its buffer, ms.
    pub buffered_ms: u64,
    /// Time spent on it per second of its sound (gain, peaks, encoding),
    /// thousandths, as last measured.
    pub busy_permille: u16,
}

/// The raw camera recording.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebcamStatus {
    /// Camera name.
    pub device: String,
    /// Encoder backend, once running.
    pub backend: String,
    /// Width, pixels.
    pub width: u32,
    /// Height, pixels.
    pub height: u32,
    /// Frames per second.
    pub fps: u32,
    /// Capturing now.
    pub live: bool,
    /// Time held in its buffer, ms.
    pub buffered_ms: u64,
}

/// One configured hotkey.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HotkeyStatus {
    /// What it does.
    pub action: HotkeyAction,
    /// Canonical text, like `Alt+F10`; empty when disabled.
    pub combo: String,
    /// Whether Glint holds it. False when another app took it first.
    pub registered: bool,
}

/// What a hotkey does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum HotkeyAction {
    /// Save the primary length.
    Save,
    /// Save the secondary length.
    SaveSecondary,
    /// Capture the focused window.
    Retarget,
    /// Mark this moment.
    Marker,
    /// Show the game's next scene.
    NextScene,
    /// Show the game's previous scene.
    PreviousScene,
    /// Save a picture of the game.
    Screenshot,
}

/// Something the user may need to act on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Problem {
    /// `config.toml` could not be used; the previous settings stay. Carries the reason.
    ConfigInvalid(String),
    /// A hotkey's text is not a hotkey.
    HotkeyInvalid(HotkeyAction),
    /// Another app holds this hotkey.
    HotkeyTaken(HotkeyAction),
    /// No new frames for a while although the target is still there.
    CaptureStalled,
    /// Capture or encode stopped. Carries the reason; the service retries.
    PipelineFailed(String),
    /// The focused app is a different game than the captured one.
    WrongTarget {
        /// Focused executable.
        focused_exe: String,
    },
    /// An audio track has been silent for a while.
    SilentTrack {
        /// Which track.
        role: TrackRole,
        /// Its name.
        name: String,
    },
    /// An audio track could not record; the others continue. Carries the reason.
    AudioFailed {
        /// Which track.
        role: TrackRole,
        /// Its name.
        name: String,
        /// Why.
        reason: String,
    },
    /// The camera could not record; clips are saved without it. Carries the reason.
    WebcamFailed(String),
}

/// A written clip.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    /// Full path of the video.
    pub path: String,
    /// What the clip covers, ms.
    pub duration_ms: u64,
    /// What was asked for, ms.
    pub requested_ms: u64,
    /// File size.
    pub bytes: u64,
    /// Frames in the clip.
    pub frames: u32,
    /// Request to the press cue reaching the audio device, ms.
    pub ack_ms: f32,
    /// Request to the file being final on disk, ms.
    pub write_ms: f32,
}

/// Why a clip was not written.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Failure {
    /// The buffer holds nothing yet.
    BufferEmpty,
    /// The disk is full.
    DiskFull,
    /// Another save is still writing.
    Busy,
    /// The clip folder could not be written. Carries the reason.
    Io(String),
    /// A share: the clip runs longer than its preset allows.
    TooLong,
    /// A share: its size cap leaves too few bits for a watchable picture, or the
    /// ladder ran out of attempts.
    WontFit,
}

/// Why talking to the other side failed.
#[derive(Debug, thiserror::Error)]
pub enum IpcError {
    /// The stream failed or closed.
    #[error("connection: {0}")]
    Io(#[from] io::Error),
    /// The other side is not Glint.
    #[error("the other side is not Glint")]
    BadMagic,
    /// The two sides speak different protocols. Restarting Glint updates the service.
    #[error("this is protocol {ours}, the other side speaks {theirs}; restart Glint so both match")]
    Version {
        /// Our protocol.
        ours: u32,
        /// Theirs.
        theirs: u32,
    },
    /// A frame claims more than [`MAX_FRAME`] bytes.
    #[error("message of {0} bytes is too large")]
    TooLarge(u32),
    /// A frame did not decode as the expected message.
    #[error("malformed message: {0}")]
    Decode(String),
}

/// Sends our handshake.
pub fn write_handshake(stream: &mut impl Write) -> Result<(), IpcError> {
    let mut hello = [0u8; 8];
    hello[..4].copy_from_slice(&MAGIC);
    hello[4..].copy_from_slice(&PROTOCOL.to_le_bytes());
    stream.write_all(&hello)?;
    stream.flush()?;
    Ok(())
}

/// Reads the other side's handshake and checks it matches ours.
pub fn read_handshake(stream: &mut impl Read) -> Result<(), IpcError> {
    let mut hello = [0u8; 8];
    stream.read_exact(&mut hello)?;
    if hello[..4] != MAGIC {
        return Err(IpcError::BadMagic);
    }
    let theirs = u32::from_le_bytes([hello[4], hello[5], hello[6], hello[7]]);
    if theirs != PROTOCOL {
        return Err(IpcError::Version {
            ours: PROTOCOL,
            theirs,
        });
    }
    Ok(())
}

/// Encodes `message` as a frame payload.
pub fn encode<T: Serialize>(message: &T) -> Result<Vec<u8>, IpcError> {
    postcard::to_allocvec(message).map_err(|error| IpcError::Decode(error.to_string()))
}

/// Decodes a frame payload.
pub fn decode<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, IpcError> {
    postcard::from_bytes(bytes).map_err(|error| IpcError::Decode(error.to_string()))
}

/// Sends one message as a frame.
pub fn write_message<T: Serialize>(stream: &mut impl Write, message: &T) -> Result<(), IpcError> {
    let payload = encode(message)?;
    let len = u32::try_from(payload.len()).map_err(|_| IpcError::TooLarge(u32::MAX))?;
    if len > MAX_FRAME {
        return Err(IpcError::TooLarge(len));
    }
    let mut frame = Vec::with_capacity(payload.len() + 4);
    frame.extend_from_slice(&len.to_le_bytes());
    frame.extend_from_slice(&payload);
    stream.write_all(&frame)?;
    stream.flush()?;
    Ok(())
}

/// Reads one frame and decodes it.
pub fn read_message<T: DeserializeOwned>(stream: &mut impl Read) -> Result<T, IpcError> {
    let mut len = [0u8; 4];
    stream.read_exact(&mut len)?;
    let len = u32::from_le_bytes(len);
    if len > MAX_FRAME {
        return Err(IpcError::TooLarge(len));
    }
    let mut payload = vec![0u8; len as usize];
    stream.read_exact(&mut payload)?;
    decode(&payload)
}

/// Client side: handshake, one request, one response (a connection per request,
/// like the CLI).
pub fn call(stream: &mut (impl Read + Write), request: &Request) -> Result<Response, IpcError> {
    hello(stream)?;
    ask(stream, request)
}

/// Client side, opening a session: the handshake, once per connection.
pub fn hello(stream: &mut (impl Read + Write)) -> Result<(), IpcError> {
    write_handshake(stream)?;
    read_handshake(stream)
}

/// Client side, within a session opened by [`hello`]: one request, one response.
pub fn ask(stream: &mut (impl Read + Write), request: &Request) -> Result<Response, IpcError> {
    write_message(stream, request)?;
    read_message(stream)
}

/// Server side: answers every request on `stream` with `handle` until the client
/// hangs up. Our handshake goes out even on a mismatch, so the client can say which
/// side is out of date.
pub fn serve(
    stream: &mut (impl Read + Write),
    mut handle: impl FnMut(Request) -> Response,
) -> Result<(), IpcError> {
    let peer = read_handshake(stream);
    write_handshake(stream)?;
    peer?;
    loop {
        let request = match read_message::<Request>(stream) {
            Ok(request) => request,
            Err(IpcError::Io(error)) if is_hangup(&error) => return Ok(()),
            Err(error) => return Err(error),
        };
        write_message(stream, &handle(request))?;
    }
}

fn is_hangup(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::UnexpectedEof | io::ErrorKind::BrokenPipe | io::ErrorKind::ConnectionReset
    )
}

#[cfg(test)]
mod tests {
    //! Wire stability. Every message variant has a sample here; their bytes must
    //! equal `fixtures/ipc/v<PROTOCOL>.hex`.

    use super::*;
    use crate::schema::Schema;
    use std::collections::VecDeque;
    use std::fmt::Write as _;
    use std::path::PathBuf;

    #[test]
    fn a_place_to_show_goes_through_the_command_line() {
        for show in [Show::AsItWas, Show::Clips] {
            assert_eq!(Show::from_args(show.args()), show);
        }
        assert_eq!(Show::from_args(["--other", "--clips"]), Show::Clips);
        assert_eq!(Show::from_args(Vec::<String>::new()), Show::AsItWas);
    }

    fn saved() -> Saved {
        Saved {
            path: r"C:\Users\me\Videos\Glint\Clips\Aniimo\2026-11-20_14-03-22.mp4".into(),
            duration_ms: 30_533,
            requested_ms: 30_000,
            bytes: 76_000_000,
            frames: 1832,
            ack_ms: 12.5,
            write_ms: 140.25,
        }
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one literal filling every field of the status"
    )]
    fn status() -> Status {
        Status {
            version: "0.1.0".into(),
            state: State::Armed,
            target: Some(Target {
                name: "Aniimo".into(),
                exe: "Aniimo.exe".into(),
                pid: 4242,
            }),
            encoder: Some(EncoderStatus {
                backend: "AMF 1.5.2".into(),
                codec: Codec::Hevc,
                rate_control: RateControl::Qvbr,
                width: 2560,
                height: 1440,
                fps: 60,
                bitrate_kbps: 19_907,
                frames: 123_456,
            }),
            buffer: BufferStatus {
                span_ms: 120_500,
                bytes: 300_000_000,
                gops: 121,
                max_seconds: 120,
                max_mb: 1024,
            },
            audio: vec![
                TrackStatus {
                    role: TrackRole::Game,
                    name: "Aniimo".into(),
                    backend: "Microsoft AAC Audio Encoder MFT".into(),
                    codec: AudioCodec::Aac,
                    gain: 1.0,
                    live: true,
                    silent: false,
                    buffered_ms: 120_480,
                    busy_permille: 3,
                },
                TrackStatus {
                    role: TrackRole::Mic,
                    name: "Microphone".into(),
                    backend: String::new(),
                    codec: AudioCodec::Pcm,
                    gain: 0.0,
                    live: false,
                    silent: true,
                    buffered_ms: 0,
                    busy_permille: 0,
                },
            ],
            webcam: Some(WebcamStatus {
                device: "Elgato Facecam MK.2".into(),
                backend: "AMF 1.5.2".into(),
                width: 1280,
                height: 720,
                fps: 30,
                live: true,
                buffered_ms: 120_100,
            }),
            hotkeys: vec![
                HotkeyStatus {
                    action: HotkeyAction::Save,
                    combo: "Alt+F10".into(),
                    registered: true,
                },
                HotkeyStatus {
                    action: HotkeyAction::SaveSecondary,
                    combo: String::new(),
                    registered: false,
                },
                HotkeyStatus {
                    action: HotkeyAction::Retarget,
                    combo: "Alt+F11".into(),
                    registered: false,
                },
                HotkeyStatus {
                    action: HotkeyAction::Marker,
                    combo: "Alt+F9".into(),
                    registered: true,
                },
            ],
            problems: vec![
                Problem::ConfigInvalid("encode.fps: invalid type".into()),
                Problem::HotkeyInvalid(HotkeyAction::SaveSecondary),
                Problem::HotkeyTaken(HotkeyAction::Retarget),
                Problem::CaptureStalled,
                Problem::PipelineFailed("device removed".into()),
                Problem::WrongTarget {
                    focused_exe: "Other.exe".into(),
                },
                Problem::SilentTrack {
                    role: TrackRole::Game,
                    name: "Aniimo".into(),
                },
                Problem::AudioFailed {
                    role: TrackRole::App,
                    name: "Discord".into(),
                    reason: "process loopback refused".into(),
                },
                Problem::WebcamFailed("camera in use".into()),
            ],
            clips_root: r"C:\Users\me\Videos\Glint".into(),
            last_save: Some(saved()),
            uptime_ms: 3_600_000,
            library_revision: 7,
            export: Some(ExportStatus {
                job: 3,
                clip: "Clips/Roblox/2026-12-06_10-00-00.mp4".into(),
                state: ExportState::Running(0.25),
                preset: "Discord".into(),
                attempt: 2,
            }),
            perf: Perf {
                picture_us: 410,
                encode_us: 1_250,
                encoder_percent: Some(18),
                dropped: 2,
                cpu_permille: 21,
                memory_mb: 1_480,
            },
            displays: vec![Display {
                name: r"\\.\DISPLAY1".into(),
                width: 2560,
                height: 1440,
                primary: true,
                dpi: 120,
                overlay: true,
            }],
            windows: vec![AppWindow {
                exe: "Discord.exe".into(),
                name: "Discord".into(),
            }],
            sounding: vec![AppWindow {
                exe: "Spotify.exe".into(),
                name: "Spotify".into(),
            }],
            devices: vec!["Cam Link 4K".into()],
            inputs: vec!["Microphone (USB Audio)".into()],
            encoders: vec![
                EncoderOffer {
                    choice: EncoderChoice::Nvidia,
                    codecs: vec![Codec::H264, Codec::Hevc, Codec::Av1],
                },
                EncoderOffer {
                    choice: EncoderChoice::Software,
                    codecs: vec![Codec::H264],
                },
                EncoderOffer {
                    choice: EncoderChoice::X264,
                    codecs: vec![Codec::H264],
                },
            ],
        }
    }

    /// One sample per variant. The exhaustive matches make a new variant a compile
    /// error here until it has a sample.
    #[expect(clippy::too_many_lines, reason = "one sample per message variant")]
    fn samples() -> Vec<(String, Vec<u8>)> {
        let requests = [
            Request::Status { sources: true },
            Request::Save { seconds: 30 },
            Request::Pause,
            Request::Resume,
            Request::Profiles,
            Request::SetProfile(Box::new(Profiles::example().games[0].clone())),
            Request::CaptureByDisplay {
                exe: "Fortress.exe".into(),
                display: true,
            },
            Request::ForgetGame("Fortress.exe".into()),
            Request::Preview {
                width: 640,
                height: 360,
            },
            Request::DebugEvent("saved".into()),
            Request::Library,
            Request::EditClip {
                id: "Clips/Roblox/2026-12-06_10-00-00.mp4".into(),
                edit: ClipEdit::Tags(vec!["clutch".into()]),
            },
            Request::DeleteClip("Clips/Roblox/2026-12-06_10-00-00.mp4".into()),
            Request::UndoDelete("Clips/Roblox/2026-12-06_10-00-00.mp4".into()),
            Request::SaveEdits {
                id: "Clips/Roblox/2026-12-06_10-00-00.mp4".into(),
                edits: Box::new(EditList::example()),
            },
            Request::Export {
                id: "Clips/Roblox/2026-12-06_10-00-00.mp4".into(),
                edits: Box::new(EditList::example()),
            },
            Request::CancelExport,
            Request::Share {
                id: "Clips/Roblox/2026-12-06_10-00-00.mp4".into(),
                edits: Box::new(EditList::example()),
                preset: Box::new(crate::presets::Presets::default().presets[0].clone()),
                ladder: Box::default(),
            },
            Request::Levels,
            Request::PreviewOverlay,
            Request::LendKeys,
        ];
        let responses = [
            Response::Status(Box::new(status())),
            Response::Status(Box::default()),
            Response::Saved(saved()),
            Response::Failed(Failure::BufferEmpty),
            Response::Failed(Failure::DiskFull),
            Response::Failed(Failure::Busy),
            Response::Failed(Failure::Io("access denied".into())),
            Response::Failed(Failure::TooLong),
            Response::Failed(Failure::WontFit),
            Response::Done,
            Response::Profiles(Box::new(Profiles::example())),
            Response::Preview(Box::new(Preview {
                game: Some(Image {
                    width: 2,
                    height: 1,
                    bgra: vec![1, 2, 3, 255, 4, 5, 6, 255],
                }),
                webcam: None,
                captures: vec![(
                    r"display:\\.\DISPLAY1".into(),
                    Image {
                        width: 1,
                        height: 1,
                        bgra: vec![7, 8, 9, 255],
                    },
                )],
            })),
            Response::Library(Box::new(library())),
            Response::Levels(vec![SourceLevel {
                source: "mic".into(),
                level: crate::mixer::Level {
                    peak: [0.5, 0.25],
                    rms: [0.125, 0.0625],
                },
            }]),
            Response::Status(Box::new(Status {
                export: Some(ExportStatus {
                    job: 4,
                    clip: "Clips/Roblox/2026-12-06_10-00-00.mp4".into(),
                    state: ExportState::Done("Exports/Roblox/2026-12-06_10-00-00-edit.mp4".into()),
                    preset: String::new(),
                    attempt: 0,
                }),
                ..Status::default()
            })),
            Response::Status(Box::new(Status {
                export: Some(ExportStatus {
                    job: 5,
                    clip: "Clips/Roblox/2026-12-06_10-00-00.mp4".into(),
                    state: ExportState::Failed(Failure::DiskFull),
                    preset: String::new(),
                    attempt: 0,
                }),
                ..Status::default()
            })),
            Response::Status(Box::new(Status {
                export: Some(ExportStatus {
                    job: 7,
                    clip: "Clips/Roblox/2026-12-06_10-00-00.mp4".into(),
                    state: ExportState::Done(
                        "Exports/Roblox/2026-12-06_10-00-00-discord.mp4".into(),
                    ),
                    preset: "Discord".into(),
                    attempt: 3,
                }),
                ..Status::default()
            })),
            Response::Status(Box::new(Status {
                export: Some(ExportStatus {
                    job: 6,
                    clip: "Clips/Roblox/2026-12-06_10-00-00.mp4".into(),
                    state: ExportState::Cancelled,
                    preset: String::new(),
                    attempt: 0,
                }),
                ..Status::default()
            })),
        ];
        let mut out = Vec::new();
        for request in &requests {
            let name = match request {
                Request::Status { .. } => "request.status",
                Request::Save { .. } => "request.save",
                Request::Pause => "request.pause",
                Request::Resume => "request.resume",
                Request::Profiles => "request.profiles",
                Request::SetProfile(_) => "request.set_profile",
                Request::CaptureByDisplay { .. } => "request.capture_by_display",
                Request::ForgetGame(_) => "request.forget_game",
                Request::Preview { .. } => "request.preview",
                Request::DebugEvent(_) => "request.debug_event",
                Request::Library => "request.library",
                Request::EditClip { .. } => "request.edit_clip",
                Request::DeleteClip(_) => "request.delete_clip",
                Request::UndoDelete(_) => "request.undo_delete",
                Request::SaveEdits { .. } => "request.save_edits",
                Request::Export { .. } => "request.export",
                Request::CancelExport => "request.cancel_export",
                Request::Share { .. } => "request.share",
                Request::Levels => "request.levels",
                Request::PreviewOverlay => "request.preview_overlay",
                Request::LendKeys => "request.lend_keys",
            };
            out.push((name.to_owned(), encode(request).unwrap()));
        }
        for (i, response) in responses.iter().enumerate() {
            let name = match response {
                Response::Status(_) => "response.status",
                Response::Saved(_) => "response.saved",
                Response::Failed(_) => "response.failed",
                Response::Done => "response.done",
                Response::Profiles(_) => "response.profiles",
                Response::Preview(_) => "response.preview",
                Response::Library(_) => "response.library",
                Response::Levels(_) => "response.levels",
            };
            out.push((format!("{name}.{i}"), encode(response).unwrap()));
        }
        out
    }

    fn library() -> Index {
        let sidecar = crate::sidecar::Sidecar {
            game: crate::sidecar::Game {
                name: "Roblox".into(),
                exe: "RobloxPlayerBeta.exe".into(),
            },
            started_unix_ms: 1_796_000_000_000,
            started_local: "2026-12-06T10:00:00".into(),
            duration_ms: 30_000,
            audio: vec![crate::sidecar::AudioTrack::default()],
            thumbnail: Some("2026-12-06_10-00-00.thumb.png".into()),
            tags: vec!["clutch".into()],
            ..crate::sidecar::Sidecar::default()
        };
        let mut index = Index::new("C:/Users/me/Videos/Glint");
        index.revision = 7;
        index.entries.push(crate::library::Entry::from_sidecar(
            "Clips/Roblox/2026-12-06_10-00-00.mp4",
            &sidecar,
            crate::library::Stamp {
                len: 1200,
                modified_ms: 1_796_000_031_000,
            },
        ));
        index.entries[0].bytes = 48_000_000;
        index
    }

    fn fixture_path(version: u32) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/ipc")
            .join(format!("v{version}.hex"))
    }

    fn render(samples: &[(String, Vec<u8>)]) -> String {
        let mut text = format!(
            "# IPC protocol {PROTOCOL}: sample messages and their exact bytes.\n\
             # Written once by `GLINT_BLESS_IPC=1 cargo test -p glint-core ipc`; never edited.\n"
        );
        for (name, bytes) in samples {
            let hex: String = bytes.iter().fold(String::new(), |mut s, b| {
                let _ = write!(s, "{b:02x}");
                s
            });
            let _ = writeln!(text, "{name} {hex}");
        }
        text
    }

    #[test]
    fn messages_match_the_protocol_fixture() {
        let path = fixture_path(PROTOCOL);
        let expected = render(&samples());
        match std::fs::read_to_string(&path) {
            Ok(fixture) => assert!(
                fixture.replace("\r\n", "\n") == expected,
                "IPC messages changed shape but PROTOCOL is still {PROTOCOL}. Bump \
                 glint_core::ipc::PROTOCOL, then write the new fixture with \
                 GLINT_BLESS_IPC=1. Never edit {}.",
                path.display()
            ),
            Err(_) if std::env::var_os("GLINT_BLESS_IPC").is_some() => {
                std::fs::write(&path, expected).unwrap();
            }
            Err(error) => panic!(
                "{} is required ({error}); create it once with GLINT_BLESS_IPC=1",
                path.display()
            ),
        }
    }

    #[test]
    fn a_display_is_named_by_its_device_or_is_the_main_one() {
        let display = |name: &str, primary| Display {
            name: name.into(),
            width: 1920,
            height: 1080,
            primary,
            ..Display::default()
        };
        let displays = [
            display(r"\\.\DISPLAY1", false),
            display(r"\\.\DISPLAY2", true),
        ];
        assert_eq!(display_named(&displays, "").unwrap().name, r"\\.\DISPLAY2");
        assert_eq!(
            display_named(&displays, r"\\.\display1").unwrap().name,
            r"\\.\DISPLAY1"
        );
        assert!(display_named(&displays, r"\\.\DISPLAY3").is_none());
        assert!(display_named(&[], "").is_none());
    }

    #[test]
    fn every_sample_decodes_back() {
        assert_eq!(
            decode::<Response>(&encode(&Response::Status(Box::new(status()))).unwrap()).unwrap(),
            Response::Status(Box::new(status()))
        );
        assert_eq!(
            decode::<Request>(&encode(&Request::Save { seconds: 7 }).unwrap()).unwrap(),
            Request::Save { seconds: 7 }
        );
    }

    /// A duplex pipe in memory: what one side writes, the other reads.
    struct Duplex {
        incoming: VecDeque<u8>,
        outgoing: Vec<u8>,
    }

    impl Read for Duplex {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.incoming.read(buf)
        }
    }

    impl Write for Duplex {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.outgoing.write(buf)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn server_answers_each_request_and_ends_on_hangup() {
        let mut client_bytes = Vec::new();
        write_handshake(&mut client_bytes).unwrap();
        write_message(&mut client_bytes, &Request::Pause).unwrap();
        write_message(&mut client_bytes, &Request::Status { sources: false }).unwrap();
        let mut server = Duplex {
            incoming: client_bytes.into(),
            outgoing: Vec::new(),
        };
        let mut seen = Vec::new();
        serve(&mut server, |request| {
            seen.push(request.clone());
            if matches!(request, Request::Status { .. }) {
                Response::Status(Box::default())
            } else {
                Response::Done
            }
        })
        .unwrap();
        assert_eq!(seen, [Request::Pause, Request::Status { sources: false }]);
        let mut reply: &[u8] = &server.outgoing;
        read_handshake(&mut reply).unwrap();
        assert_eq!(
            read_message::<Response>(&mut reply).unwrap(),
            Response::Done
        );
        assert!(matches!(
            read_message::<Response>(&mut reply).unwrap(),
            Response::Status(_)
        ));
    }

    /// A long-lived client (the app) says hello once and then asks many times; what
    /// it writes is exactly what the server expects. Found live: the app called
    /// `call` per request on one connection, and the second handshake read as a
    /// frame length (`GLNT` = 1,414,417,479 bytes) and ended the connection.
    #[test]
    fn a_session_says_hello_once_then_asks_many_times() {
        let mut client = Duplex {
            incoming: {
                let mut server_bytes = Vec::new();
                write_handshake(&mut server_bytes).unwrap();
                write_message(&mut server_bytes, &Response::Done).unwrap();
                write_message(&mut server_bytes, &Response::Done).unwrap();
                server_bytes.into()
            },
            outgoing: Vec::new(),
        };
        hello(&mut client).unwrap();
        assert_eq!(ask(&mut client, &Request::Pause).unwrap(), Response::Done);
        assert_eq!(ask(&mut client, &Request::Resume).unwrap(), Response::Done);
        let mut server = Duplex {
            incoming: client.outgoing.into(),
            outgoing: Vec::new(),
        };
        let mut seen = Vec::new();
        serve(&mut server, |request| {
            seen.push(request);
            Response::Done
        })
        .unwrap();
        assert_eq!(seen, [Request::Pause, Request::Resume]);
    }

    #[test]
    fn version_mismatch_is_reported_with_both_versions() {
        let mut hello = Vec::from(MAGIC);
        hello.extend_from_slice(&(PROTOCOL + 1).to_le_bytes());
        let mut server = Duplex {
            incoming: hello.into(),
            outgoing: Vec::new(),
        };
        let error = serve(&mut server, |_| Response::Done).unwrap_err();
        assert!(
            matches!(error, IpcError::Version { ours: PROTOCOL, theirs } if theirs == PROTOCOL + 1)
        );
        // The server still said who it is, so the client can explain.
        let mut reply: &[u8] = &server.outgoing;
        read_handshake(&mut reply).unwrap();
    }

    #[test]
    fn oversized_and_foreign_input_is_refused() {
        let mut huge: &[u8] = &(MAX_FRAME + 1).to_le_bytes();
        assert!(matches!(
            read_message::<Request>(&mut huge),
            Err(IpcError::TooLarge(_))
        ));
        let mut http: &[u8] = b"GET / HTTP/1.1\r\n";
        assert!(matches!(read_handshake(&mut http), Err(IpcError::BadMagic)));
    }
}
