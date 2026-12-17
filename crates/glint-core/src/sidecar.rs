//! Clip sidecar (`<stem>.glint.json`): what the clip is, written next to it at
//! save time. The library index is rebuilt from these, so they are the source
//! of truth for everything that is not in the video file itself.
//!
//! Version history:
//! - v1: file, game, times, video stream.
//! - v2: audio tracks, the raw webcam file, thumbnail, waveform peaks and markers.
//!   New keys only, all with defaults.
//! - v3: what the user says about a clip in the library: its title, star and tags,
//!   and for an export, its source clip. New keys only, all with defaults.
//! - v4: each audio track's sources, so a track mixing sources
//!   the clip also holds alone can be told apart. A new key only.

use serde::{Deserialize, Serialize};

use crate::config::TrackRole;
use crate::media::{AudioCodec, Codec, RateControl};
use crate::schema::{Format, Migration, Schema, adds_only};

/// One clip's metadata.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sidecar {
    /// The video's file name, without folders, so a moved folder stays valid.
    pub file: String,
    /// The captured game.
    pub game: Game,
    /// Wall-clock time of the first frame, ms since 1970-01-01 UTC.
    pub started_unix_ms: i64,
    /// The same instant as local time, `YYYY-MM-DDTHH:MM:SS`.
    pub started_local: String,
    /// What the clip covers, ms.
    pub duration_ms: u64,
    /// What the hotkey asked for, ms. Larger than `duration_ms` when the buffer was
    /// shorter.
    pub requested_ms: u64,
    /// The video stream.
    pub video: Video,
    /// Audio tracks in the order they are in the file (track 2 on).
    pub audio: Vec<AudioTrack>,
    /// The raw camera recording beside the clip, if one was made.
    pub webcam: Option<WebcamFile>,
    /// The thumbnail's file name (PNG), if one was written.
    pub thumbnail: Option<String>,
    /// The waveform peaks file's name, if one was written.
    pub peaks: Option<String>,
    /// Markers dropped by the marker hotkey, ms from the clip's start.
    pub markers: Vec<u64>,
    /// The Glint version that wrote the clip.
    pub written_by: String,
    /// The name the user gave the clip; empty for none. The video keeps its
    /// own file name.
    pub title: String,
    /// Starred: the auto-clean keeps it.
    pub favorite: bool,
    /// The user's tags.
    pub tags: Vec<String>,
    /// When the clip was last opened in the player, ms since 1970 UTC; `None` if
    /// never. A hover's preview is not an opening.
    pub viewed_unix_ms: Option<i64>,
    /// For an export: the clip it was made from, as a library id (its video's path
    /// under the clip root, `/`-separated). `None` for a clip.
    pub source: Option<String>,
}

impl Schema for Sidecar {
    const NAME: &'static str = "sidecar";
    const VERSION: u32 = 6;
    const FORMAT: Format = Format::Json;
    const MIGRATIONS: &'static [Migration] = &[
        adds_only, // v2: audio, webcam, thumbnail, peaks and markers; none in a v1 clip
        adds_only, // v3: the user's keys: no title, star or tags
        adds_only, // v4: each track's sources, one each as an empty list says
        adds_only, // v5: QVBR as the video's rate control
        adds_only, // v6: when the clip was last opened: never
    ];

    fn example() -> Self {
        Self {
            audio: vec![AudioTrack {
                sources: vec!["game".into()],
                ..AudioTrack::default()
            }],
            webcam: Some(WebcamFile::default()),
            thumbnail: Some(String::new()),
            peaks: Some(String::new()),
            markers: vec![0],
            tags: vec![String::new()],
            viewed_unix_ms: Some(0),
            source: Some(String::new()),
            ..Self::default()
        }
    }
}

/// The game a clip came from.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Game {
    /// Display name, also the folder name before sanitizing.
    pub name: String,
    /// Executable file name, like `Game.exe`.
    pub exe: String,
}

/// The video stream of a clip.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Video {
    /// Codec.
    pub codec: Codec,
    /// Width, pixels.
    pub width: u32,
    /// Height, pixels.
    pub height: u32,
    /// Nominal frames per second.
    pub fps: u32,
    /// Rate control.
    pub rate_control: RateControl,
    /// Target bitrate, kbit/s (0 for CQP).
    pub bitrate_kbps: u32,
    /// Encoded frames.
    pub frames: u32,
    /// Keyframes.
    pub keyframes: u32,
    /// The encoder, like `AMF 1.5.2`.
    pub encoder: String,
}

/// One audio track of a clip.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioTrack {
    /// What it recorded.
    pub role: TrackRole,
    /// What it is called in the file: the game, input device or app name.
    pub name: String,
    /// Codec.
    pub codec: AudioCodec,
    /// Frames per second.
    pub rate: u32,
    /// Channels.
    pub channels: u16,
    /// Bitrate, kbit/s (0 for PCM).
    pub bitrate_kbps: u32,
    /// Gain it was recorded with (0 when muted).
    pub gain: f32,
    /// Played by default (the game track).
    pub default: bool,
    /// Silence filled in where the source had no sound to give (it started late, or
    /// restarted), ms.
    pub filled_ms: u64,
    /// The encoder.
    pub encoder: String,
    /// The sources mixed in it, by `mixer::Source::id`: one for a source's
    /// own track, several for a mix. Empty in clips from before the mixer, whose
    /// every track was one source.
    pub sources: Vec<String>,
}

impl AudioTrack {
    /// Whether this track only mixes sources the clip also holds on tracks of their
    /// own: players and the editor use those, and exports make the mix
    /// again from them.
    pub fn derived(&self, all: &[AudioTrack]) -> bool {
        self.sources.len() > 1 && self.sources.iter().all(|s| alone(all, s).is_some())
    }
}

/// The track holding source `source` alone, if any.
fn alone(all: &[AudioTrack], source: &str) -> Option<usize> {
    all.iter()
        .position(|t| t.sources.len() == 1 && t.sources[0] == source)
}

/// Each derived track of `audio` (see [`AudioTrack::derived`]) by index, with the
/// indexes of the tracks holding its sources alone, in its sources' order.
pub fn mixes(audio: &[AudioTrack]) -> Vec<(usize, Vec<usize>)> {
    audio
        .iter()
        .enumerate()
        .filter(|(_, t)| t.derived(audio))
        .map(|(i, t)| {
            (
                i,
                t.sources.iter().filter_map(|s| alone(audio, s)).collect(),
            )
        })
        .collect()
}

impl Default for AudioTrack {
    fn default() -> Self {
        Self {
            role: TrackRole::Game,
            name: String::new(),
            codec: AudioCodec::Aac,
            rate: 48_000,
            channels: 2,
            bitrate_kbps: 0,
            gain: 1.0,
            default: false,
            filled_ms: 0,
            encoder: String::new(),
            sources: Vec::new(),
        }
    }
}

/// The raw camera file beside a clip. Its first frame plays at the clip's
/// first frame: the file's edit list already skips what came before.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WebcamFile {
    /// File name, without folders.
    pub file: String,
    /// Camera name.
    pub device: String,
    /// Codec.
    pub codec: Codec,
    /// Width, pixels.
    pub width: u32,
    /// Height, pixels.
    pub height: u32,
    /// Nominal frames per second.
    pub fps: u32,
    /// Encoded frames.
    pub frames: u32,
    /// What the edit list skips at the start, ms: the camera's keyframe came before
    /// the clip's first frame.
    pub skip_ms: u64,
    /// The encoder.
    pub encoder: String,
}

#[cfg(test)]
mod tests {
    use super::Sidecar;
    use crate::schema::{Schema, load, to_text};

    #[test]
    fn round_trips_and_empty_loads() {
        let text = to_text(&Sidecar::default()).unwrap();
        let head = format!("{{\n  \"version\": {}", Sidecar::VERSION);
        assert!(text.trim_start().starts_with(&head), "{text}");
        assert_eq!(load::<Sidecar>(&text).unwrap().value, Sidecar::default());
        assert_eq!(load::<Sidecar>("{}").unwrap().value, Sidecar::default());
    }

    #[test]
    fn a_track_mixing_sources_the_clip_holds_alone_is_derived() {
        use super::{AudioTrack, mixes};
        let track = |sources: &[&str]| AudioTrack {
            sources: sources.iter().map(|s| (*s).to_owned()).collect(),
            ..AudioTrack::default()
        };
        let clip = [track(&["game", "mic"]), track(&["game"]), track(&["mic"])];
        assert!(clip[0].derived(&clip));
        assert!(!clip[1].derived(&clip));
        // The mic only in the mix: the mix is the only way to hear it.
        let clip = [track(&["game", "mic"]), track(&["game"])];
        assert!(!clip[0].derived(&clip));
        // Clips from before the mixer: one source a track, none derived.
        let old = [track(&[]), track(&[])];
        assert!(!old[0].derived(&old));
        // A mix's sources, by the tracks that hold them alone.
        let clip = [track(&["mic"]), track(&["game", "mic"]), track(&["game"])];
        assert_eq!(mixes(&clip), [(1, vec![2, 0])]);
    }

    #[test]
    fn a_v1_sidecar_loads_with_no_audio_or_extras() {
        let v1 = r#"{"version": 1, "file": "a.mp4", "duration_ms": 30000}"#;
        let loaded = load::<Sidecar>(v1).unwrap();
        assert_eq!(loaded.from_version, 1);
        assert!(loaded.unknown_keys.is_empty());
        assert_eq!(loaded.value.duration_ms, 30_000);
        assert!(loaded.value.audio.is_empty());
        assert_eq!(loaded.value.webcam, None);
        assert!(loaded.value.markers.is_empty());
    }
}
