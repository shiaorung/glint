//! Fragmented MP4 writing and reading for H.264, HEVC and AV1 video with AAC (and
//! test PCM) audio tracks, plus the bitstream pieces it needs: NAL
//! units, OBUs, parameter-set parsing, audio configuration.
//!
//! Pure Rust, no platform code, tested on any OS.

pub mod aac;
pub mod av1;
pub mod avc;
pub mod bits;
pub mod clip;
pub mod hevc;
pub mod mp4;
pub mod nal;

pub use clip::{ClipAudio, Summary, TIMESCALE, write_aligned, write_clip};

/// Why a clip could not be muxed.
#[derive(Clone, Debug, thiserror::Error)]
pub enum MuxError {
    /// Nothing to write.
    #[error("no packets")]
    Empty,
    /// The first packet is not a keyframe, so nothing could decode it.
    #[error("the first packet is not a keyframe")]
    NotAKeyframe,
    /// The bitstream lacks or garbles something the container needs.
    #[error("bitstream: {0}")]
    Codec(&'static str),
    /// Writing failed. Keeps the kind, so callers can tell a full disk apart.
    #[error("write: {1}")]
    Io(std::io::ErrorKind, String),
}

impl From<std::io::Error> for MuxError {
    fn from(error: std::io::Error) -> Self {
        MuxError::Io(error.kind(), error.to_string())
    }
}
