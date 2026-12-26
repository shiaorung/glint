//! What capture pipelines, audio tracks and the camera report to the machine. Plain
//! data: their threads produce it, [`super::machine::Machine`] decides what it means.

use glint_core::media::{AudioInfo, StreamInfo};
use glint_encode::Settings;

/// No new frame for this long while capturing counts as stalled. With the
/// game behind another window, a stall counts only once it has lasted this long
/// with the game in front again.
pub const STALL_AFTER: std::time::Duration = std::time::Duration::from_secs(3);

/// What an audio track reports.
#[derive(Clone, Debug, PartialEq)]
pub enum AudioNews {
    /// Capture and encode began.
    Started {
        /// Encoder backend.
        backend: String,
        /// The stream.
        info: AudioInfo,
        /// What the source captures, like a device's name.
        source: String,
    },
    /// The track went silent (`true`) or has sound again.
    Silent(bool),
    /// Time spent on the track (gain, peaks, encoding) over a stretch of its sound.
    Cost {
        /// Busy time.
        busy: std::time::Duration,
        /// Sound it covers.
        sound: std::time::Duration,
    },
    /// The track ended: `Ok` when asked to, `Err` when its source or encoder failed.
    Stopped(Result<(), String>),
}

/// What the camera recording reports.
#[derive(Clone, Debug, PartialEq)]
pub enum WebcamNews {
    /// The camera runs.
    Started {
        /// Encoder backend; empty while it only shows in the clip.
        backend: String,
        /// The encoded stream, where it is also a file of its own.
        stream: Option<StreamInfo>,
        /// Camera name.
        device: String,
    },
    /// Recording ended: `Ok` when asked to, `Err` when the camera or encoder failed.
    Stopped(Result<(), String>),
}

/// Why a pipeline stopped. A change of the source's size is never a reason: its
/// frames are fitted to the clip's frame and capture carries on.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PipelineError {
    /// The captured window or monitor is gone.
    #[error("the capture target closed")]
    TargetClosed,
    /// Capture failed.
    #[error("{0}")]
    Capture(String),
    /// Encode failed.
    #[error("{0}")]
    Encode(String),
    /// The pipeline could not be built.
    #[error("{0}")]
    Start(String),
}

/// What a pipeline tells the service.
#[derive(Clone, Debug, PartialEq)]
pub enum PipelineEvent {
    /// Encoding began. Carries the stream, the backend and its settings.
    Started {
        /// The stream in the buffer.
        stream: StreamInfo,
        /// Encoder backend and version.
        backend: String,
        /// Encoder settings.
        settings: Settings,
        /// Whether the buffer was cleared because the stream differs from before.
        buffer_cleared: bool,
    },
    /// Capture stalled (`true`) or recovered (`false`).
    Stalled(bool),
    /// Frames encoded so far, and frame times skipped because the pipeline fell
    /// behind (dropped frames), both since it started.
    Progress {
        /// Encoded.
        frames: u64,
        /// Skipped.
        dropped: u64,
    },
    /// Time spent capturing, compositing and encoding over the last `frames`
    /// frames (about a second's worth), for the System tab.
    Cost {
        /// Time taking the newest frame (and composing it), summed.
        take: std::time::Duration,
        /// Time handing frames to the encoder, summed.
        encode: std::time::Duration,
        /// Frames it covers.
        frames: u64,
    },
    /// The pipeline ended: `Ok` when asked to stop or out of frames, `Err` on failure.
    Stopped(Result<(), PipelineError>),
}
