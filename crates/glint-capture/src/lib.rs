//! Frame capture behind the [`CaptureSource`] trait.
//!
//! - [`synthetic::Synthetic`]: generated frames, any OS, for tests and the self-test.
//! - `wgc::Wgc` (Windows): Windows Graphics Capture of a window or a monitor. No
//!   injection, no hooks.
//! - [`apart::Apart`]: any of them opened and closed off the caller's thread.

pub mod apart;
pub mod synthetic;

#[cfg(windows)]
pub mod camera;
#[cfg(windows)]
pub mod d3d;
#[cfg(windows)]
pub mod wgc;

use std::task::Poll;

use glint_core::clock::Timestamp;
use glint_core::media::Bgra;

/// Thumbnails fit within this, pixels (16:9, sharp on a library card at 150%).
pub const THUMBNAIL: (u32, u32) = (480, 270);

/// A copy at least this size is the whole frame: no frame is as large.
pub const WHOLE: (u32, u32) = (u32::MAX, u32::MAX);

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
    /// The graphics card failed, whatever is captured. Carries the reason.
    #[error("graphics: {0}")]
    Graphics(String),
}

/// A CPU copy of a frame on its way from where the frame lives. Each call asks whether
/// it came and never waits; `None` in it when it will not come.
pub type Reading = Box<dyn FnMut() -> Poll<Option<Bgra>>>;

/// A copy that is here already.
pub fn read(image: Bgra) -> Reading {
    let mut image = Some(image);
    Box::new(move || Poll::Ready(image.take()))
}

/// `reading`'s picture once it comes, waited for a quarter of a second at most: for
/// when no frame is due, as with the last one as capture ends.
pub fn waited(mut reading: Reading) -> Option<Bgra> {
    for _ in 0..250 {
        if let Poll::Ready(image) = reading() {
            return image;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    None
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

    /// Asks for a CPU copy of `image`, shrunk as far as is cheap but no smaller than
    /// `least` ([`WHOLE`]: not at all); the caller fits it exactly. `None` when the
    /// source cannot make one.
    fn thumbnail(&mut self, _image: &Self::Image, _least: (u32, u32)) -> Option<Reading> {
        None
    }

    /// Like [`CaptureSource::thumbnail`], of the newest frame of the source itself
    /// before anything was drawn over it. Only a compositing source differs from
    /// its frames; the rest have none.
    fn source_thumbnail(&mut self, _least: (u32, u32)) -> Option<Reading> {
        None
    }

    /// Like [`CaptureSource::thumbnail`], of the newest frame of a display or window
    /// the source draws, by its capture key. Only a compositing source has
    /// any.
    fn capture_thumbnail(&mut self, _key: &str) -> Option<Reading> {
        None
    }
}
