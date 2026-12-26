//! Playback: hardware decode to a texture, audio mixing and the clock.
//!
//! - [`transport`], pure: where playback is at any moment (play, pause, seek, frame
//!   step, speed).
//! - [`mix`], pure: what each audio track contributes (volume, mute, solo), and the
//!   gain ramps that make switching a track click-free.
//! - `sounding`: keeping the sound with the picture on whichever output there is.
//! - `win` (Windows): the decoders and the audio device, which follow the transport.

pub mod mix;
#[cfg(any(windows, test))]
mod sounding;
pub mod transport;
#[cfg(windows)]
pub mod win;

pub use mix::{Mix, Ramp, Resampler, TrackMix};
pub use transport::{SPEEDS, Transport};

/// A clip's playback state: the transport and the mix.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Playback {
    /// Where playback is.
    pub transport: Transport,
    /// What each track contributes.
    pub mix: Mix,
}

impl Playback {
    /// A clip of `duration` with `tracks` audio tracks, paused at the start.
    pub fn new(duration: std::time::Duration, tracks: usize) -> Self {
        Self {
            transport: Transport::new(duration),
            mix: Mix::new(tracks),
        }
    }

    /// The playback of the clip opened in place of this one's, or read again: held
    /// where this one is.
    pub fn next(&self, duration: std::time::Duration, tracks: usize) -> Self {
        let mut next = Self::new(duration, tracks);
        next.transport.held = self.transport.held;
        next
    }
}
