//! Audio behind traits: sound cue output and capture.
//!
//! - [`RecordingPlayer`]: remembers what played and when, for tests.
//! - `wasapi::WasapiPlayer` (Windows): shared-mode output, stopped while silent.
//! - [`AudioSource`]: captured blocks on the service clock, in the master format
//!   (`glint_core::audio`). [`synthetic::SyntheticAudio`] anywhere;
//!   `capture::Capture` (Windows) for a process tree or an input device.

#[cfg(windows)]
pub mod capture;
pub mod synthetic;
#[cfg(windows)]
pub mod wasapi;

/// Audio from a device: interleaved stereo float at 48 kHz (the master format,
/// `glint_core::audio`), with when its first frame was captured.
#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    /// Capture time of the first frame, on the service clock.
    pub time: Timestamp,
    /// Interleaved samples.
    pub samples: Vec<f32>,
}

/// Why a source stopped.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum AudioError {
    /// The process or device is gone.
    #[error("the audio source closed")]
    Closed,
    /// Anything else.
    #[error("{0}")]
    Failed(String),
}

/// Something that captures audio.
pub trait AudioSource: Send {
    /// What it captures, for logs.
    fn describe(&self) -> String;

    /// Blocks captured since the last call, waiting up to `wait` for the first one.
    /// An empty list means nothing arrived (the source may be idle: process
    /// loopback delivers nothing while its process is silent).
    fn read(&mut self, wait: Duration) -> Result<Vec<Block>, AudioError>;
}

use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use glint_core::clock::{Clock, Timestamp};

/// Rendered cues by name, mono samples at the player's rate.
pub type CueBank = HashMap<String, Arc<[f32]>>;

/// Tells the caller when a cue reached the speakers: the time its first sample was
/// handed to the device plus the device's latency.
#[derive(Debug)]
pub struct Played(Option<Receiver<Timestamp>>);

impl Played {
    /// A cue that will never report (unknown name, or a silent player).
    pub fn never() -> Self {
        Self(None)
    }

    /// A pair: the sender for the player, the `Played` for the caller.
    pub fn channel() -> (Sender<Timestamp>, Self) {
        let (tx, rx) = mpsc::channel();
        (tx, Self(Some(rx)))
    }

    /// Waits up to `timeout` for the cue to start.
    pub fn wait(&self, timeout: Duration) -> Option<Timestamp> {
        self.0.as_ref()?.recv_timeout(timeout).ok()
    }
}

/// Something that plays sound cues.
pub trait CuePlayer: Send + Sync {
    /// Plays `cue` now, mixed over anything already playing. Never blocks.
    fn play(&self, cue: &str) -> Played;

    /// Master volume, 0 to 1.
    fn set_volume(&self, volume: f32);
}

/// Plays nothing, remembers everything: `(cue, time)` per call, on its clock.
pub struct RecordingPlayer {
    clock: Arc<dyn Clock>,
    log: Mutex<Vec<(String, Timestamp)>>,
}

impl RecordingPlayer {
    /// A player stamping plays with `clock`.
    pub fn new(clock: Arc<dyn Clock>) -> Self {
        Self {
            clock,
            log: Mutex::new(Vec::new()),
        }
    }

    /// Every play so far.
    pub fn played(&self) -> Vec<(String, Timestamp)> {
        self.log.lock().map(|log| log.clone()).unwrap_or_default()
    }
}

impl CuePlayer for RecordingPlayer {
    fn play(&self, cue: &str) -> Played {
        let now = self.clock.now();
        if let Ok(mut log) = self.log.lock() {
            log.push((cue.to_owned(), now));
        }
        let (tx, played) = Played::channel();
        let _ = tx.send(now);
        played
    }

    fn set_volume(&self, _volume: f32) {}
}

#[cfg(test)]
mod tests {
    use super::{CuePlayer, RecordingPlayer};
    use glint_core::clock::{FakeClock, Timestamp};
    use std::sync::Arc;
    use std::time::Duration;

    #[test]
    fn recording_player_reports_at_once() {
        let clock = FakeClock::new();
        let player = RecordingPlayer::new(Arc::new(clock.clone()));
        clock.advance(Duration::from_millis(5));
        let played = player.play("press");
        assert_eq!(
            played.wait(Duration::ZERO),
            Some(Timestamp::from_nanos(5_000_000))
        );
        assert_eq!(
            player.played(),
            [("press".to_owned(), Timestamp::from_nanos(5_000_000))]
        );
    }
}
