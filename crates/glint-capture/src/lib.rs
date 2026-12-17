//! Frame capture behind the [`CaptureSource`] trait.
//!
//! - [`synthetic::Synthetic`]: generated frames, any OS, for tests and the self-test.
//! - `wgc::Wgc` (Windows): Windows Graphics Capture of a window or a monitor. No
//!   injection, no hooks.

pub mod synthetic;

#[cfg(windows)]
pub mod camera;
#[cfg(windows)]
pub mod d3d;
#[cfg(windows)]
pub mod wgc;

use glint_core::clock::Timestamp;
use glint_core::media::Bgra;

/// Thumbnails fit within this, pixels (16:9, sharp on a library card at 150%).
pub const THUMBNAIL: (u32, u32) = (480, 270);

/// One captured frame.
#[derive(Clone, Debug)]
pub struct Frame<I> {
    /// The pixels.
    pub image: I,
    /// When it was captured, on the service clock.
    pub time: Timestamp,
    /// Content width; the image may be larger.
    pub width: u32,
    /// Content height; the image may be larger.
    pub height: u32,
}

/// Why capture stopped. A change of size is never one: a source whose window
/// resizes goes on at the new size, and the compositor fits its frames to the clip's
/// frame.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CaptureError {
    /// The window or monitor went away.
    #[error("the capture target closed")]
    Closed,
    /// Capture cannot start or continue. Carries the reason.
    #[error("capture: {0}")]
    Failed(String),
}

/// A source of frames. `Image` is what frames are made of; the pipeline pairs the
/// source with an encoder that reads the same type. Frames may change size from one
/// to the next, as a window does.
pub trait CaptureSource: Send {
    /// The frame type it produces.
    type Image;

    /// What is being captured, for logs.
    fn describe(&self) -> String;

    /// The newest frame since the last call, if the content changed. Never blocks.
    fn latest(&mut self) -> Result<Option<Frame<Self::Image>>, CaptureError>;

    /// A CPU copy of `image` at least [`THUMBNAIL`] in size where the source can
    /// make one cheaply; the caller fits it exactly. `None` when it cannot.
    fn thumbnail(&mut self, _image: &Self::Image) -> Option<Bgra> {
        None
    }

    /// Like [`CaptureSource::thumbnail`], of the newest frame of the source itself
    /// before anything was drawn over it. Only a compositing source differs from
    /// its frames; the rest have none.
    fn source_thumbnail(&mut self) -> Option<Bgra> {
        None
    }

    /// Like [`CaptureSource::thumbnail`], of the newest frame of a display or window
    /// the source draws, by its capture key. Only a compositing source has
    /// any.
    fn capture_thumbnail(&mut self, _key: &str) -> Option<Bgra> {
        None
    }
}
