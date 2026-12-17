//! Playback: hardware decode to a texture, audio mixing and the clock.
//!
//! - [`transport`], pure: where playback is at any moment (play, pause, seek, frame
//!   step, speed).
//! - [`mix`], pure: what each audio track contributes (volume, mute, solo), and the
//!   gain ramps that make switching a track click-free.
//! - `win` (Windows): the decoders and the audio device, which follow the transport.

pub mod mix;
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
}
