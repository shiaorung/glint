//! What the overlay shows, as data. The service decides when each happens;
//! the overlay decides how it looks. Every event has a sound cue, so a game
//! in exclusive fullscreen, where no window can draw, still hears it.

use serde::{Deserialize, Serialize};

use crate::ipc::Failure;

/// One overlay event.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum OverlayEvent {
    /// A game was detected and capture armed on it.
    Armed {
        /// Its name.
        game: String,
    },
    /// The buffer now holds a full save.
    BufferReady {
        /// Seconds it holds.
        seconds: u32,
    },
    /// The save hotkey was pressed: catch the moment begins.
    SavePressed {
        /// The length asked for, ms.
        requested_ms: u64,
        /// What the buffer held at the press, ms.
        held_ms: u64,
    },
    /// The clip is written: the catch settles.
    Saved {
        /// Its length, ms.
        duration_ms: u64,
        /// The length asked for, ms; more than `duration_ms` means a short save.
        requested_ms: u64,
        /// Its thumbnail file, if one was written.
        thumbnail: String,
        /// The clip's file, which the overlay's card reveals when clicked.
        clip: String,
        /// The game's name.
        game: String,
    },
    /// The clip was not written.
    SaveFailed(Failure),
    /// A picture of the game was saved.
    Screenshot {
        /// The game's name.
        game: String,
        /// The picture's file, which the overlay's chip reveals when clicked.
        file: String,
    },
    /// A different game is focused than the one captured.
    WrongTarget {
        /// The focused executable.
        focused: String,
        /// The retarget hotkey, which takes it.
        key: String,
    },
    /// The game's window could not be captured: capturing its display instead is
    /// offered, taken with the retarget hotkey or a click.
    DisplayOffer {
        /// The game's executable.
        game: String,
        /// The retarget hotkey, which takes the offer.
        key: String,
    },
    /// Capture moved to the focused window (the retarget hotkey).
    Retargeted {
        /// The new target's name.
        game: String,
    },
    /// The mic was muted (`true`) or unmuted.
    MicMuted(bool),
    /// The camera was turned on (`true`) or off.
    WebcamToggled(bool),
    /// The game's sound has been silent for a while.
    SilentTrack,
    /// Little space is left where clips are saved.
    LowDisk {
        /// Free space, GB.
        free_gb: u32,
    },
    /// Frames were dropped: capture or the encoder fell behind.
    DroppedFrames {
        /// How many, in the last few seconds.
        count: u32,
    },
    /// The game stopped delivering frames.
    Stalled,
    /// The buffer was emptied (an encoder restart for a new stream, or resume).
    BufferReset,
}

/// The mini HUD: a recording light in the corner while capture runs, as
/// ShadowPlay's indicator is. Only what it shows, so a change is a visible
/// one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Hud {
    /// The buffer runs and all is well: a quiet live light.
    #[default]
    Live,
    /// Something needs a look: capture stalled, frames are being dropped, or a track
    /// dropped out. The light turns warm and its ring breaks.
    Trouble,
}

/// Every event's name, as the settings and `glint debug-event` use it.
pub const NAMES: [&str; 16] = [
    "armed",
    "ready",
    "pressed",
    "saved",
    "failed",
    "screenshot",
    "wrong_target",
    "display",
    "retarget",
    "mic",
    "webcam",
    "silent",
    "low_disk",
    "dropped",
    "stalled",
    "reset",
];

impl OverlayEvent {
    /// Its name (one of [`NAMES`]).
    pub fn name(&self) -> &'static str {
        match self {
            OverlayEvent::Armed { .. } => "armed",
            OverlayEvent::BufferReady { .. } => "ready",
            OverlayEvent::SavePressed { .. } => "pressed",
            OverlayEvent::Saved { .. } => "saved",
            OverlayEvent::SaveFailed(_) => "failed",
            OverlayEvent::Screenshot { .. } => "screenshot",
            OverlayEvent::WrongTarget { .. } => "wrong_target",
            OverlayEvent::DisplayOffer { .. } => "display",
            OverlayEvent::Retargeted { .. } => "retarget",
            OverlayEvent::MicMuted(_) => "mic",
            OverlayEvent::WebcamToggled(_) => "webcam",
            OverlayEvent::SilentTrack => "silent",
            OverlayEvent::LowDisk { .. } => "low_disk",
            OverlayEvent::DroppedFrames { .. } => "dropped",
            OverlayEvent::Stalled => "stalled",
            OverlayEvent::BufferReset => "reset",
        }
    }

    /// Its sound cue (tokens `sfx.cue.*`).
    pub fn cue(&self) -> &'static str {
        match self {
            OverlayEvent::Armed { .. } | OverlayEvent::Retargeted { .. } => "armed",
            OverlayEvent::BufferReady { .. } => "ready",
            OverlayEvent::SavePressed { .. } => "press",
            OverlayEvent::Saved { .. } | OverlayEvent::Screenshot { .. } => "saved",
            OverlayEvent::SaveFailed(_) => "failed",
            OverlayEvent::MicMuted(true) => "mute",
            OverlayEvent::MicMuted(false) => "unmute",
            OverlayEvent::WebcamToggled(_) => "select",
            OverlayEvent::BufferReset => "delete",
            OverlayEvent::WrongTarget { .. }
            | OverlayEvent::DisplayOffer { .. }
            | OverlayEvent::SilentTrack
            | OverlayEvent::LowDisk { .. }
            | OverlayEvent::DroppedFrames { .. }
            | OverlayEvent::Stalled => "warn",
        }
    }

    /// A sample of the event called `name`, for `glint debug-event`.
    pub fn sample(name: &str) -> Option<Self> {
        Some(match name {
            "armed" => OverlayEvent::Armed {
                game: "Game".into(),
            },
            "ready" => OverlayEvent::BufferReady { seconds: 30 },
            "pressed" => OverlayEvent::SavePressed {
                requested_ms: 30_000,
                held_ms: 120_000,
            },
            "saved" => OverlayEvent::Saved {
                duration_ms: 30_000,
                requested_ms: 30_000,
                thumbnail: String::new(),
                clip: String::new(),
                game: "Game".into(),
            },
            "failed" => OverlayEvent::SaveFailed(Failure::DiskFull),
            "screenshot" => OverlayEvent::Screenshot {
                game: "Game".into(),
                file: String::new(),
            },
            "wrong_target" => OverlayEvent::WrongTarget {
                focused: "Other.exe".into(),
                key: "Alt+F11".into(),
            },
            "display" => OverlayEvent::DisplayOffer {
                game: "Game.exe".into(),
                key: "Alt+F11".into(),
            },
            "retarget" => OverlayEvent::Retargeted {
                game: "Game".into(),
            },
            "mic" => OverlayEvent::MicMuted(true),
            "webcam" => OverlayEvent::WebcamToggled(true),
            "silent" => OverlayEvent::SilentTrack,
            "low_disk" => OverlayEvent::LowDisk { free_gb: 4 },
            "dropped" => OverlayEvent::DroppedFrames { count: 12 },
            "stalled" => OverlayEvent::Stalled,
            "reset" => OverlayEvent::BufferReset,
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_name_has_a_sample_that_answers_to_it() {
        for name in NAMES {
            let event = OverlayEvent::sample(name).unwrap_or_else(|| panic!("{name}"));
            assert_eq!(event.name(), name);
            assert!(!event.cue().is_empty());
        }
        assert_eq!(OverlayEvent::sample("nope"), None);
    }
}
