//! Share presets (`presets.toml`): where a clip is going and what that
//! place allows. Platform limits change, so every limit lives in this file, which
//! can be edited without recompiling; the built-in values only seed it.
//!
//! A preset with a size cap is fitted to it by the retry ladder ([`crate::share`]);
//! one without is encoded once at its bitrate.
//!
//! Version history:
//! - v1: presets and the ladder.
//! - v2: each preset's mark, the glyph its entry shows.
//! - v3: each preset's caps, the size caps its place offers.
//! - v4: the seeded "MP4" preset goes, where it is still as seeded: the export page
//!   makes a file in any format.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::edits::Aspect;
use crate::media::Codec;
use crate::schema::{Format, Migration, Schema};

/// Megabyte, bytes. Caps count in millions of bytes: under a cap in either
/// megabytes or mebibytes.
pub const MB: f64 = 1_000_000.0;

/// The sound bitrates a preset may ask for, kbit/s: the ones the Windows AAC
/// encoder makes.
pub const AUDIO_KBPS: [u32; 4] = [96, 128, 160, 192];

/// The presets file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Presets {
    /// How a size cap is met.
    pub ladder: Ladder,
    /// The presets, in the order shown.
    #[serde(rename = "preset")]
    pub presets: Vec<Preset>,
}

/// One place to share to.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preset {
    /// Its name, shown on its chip.
    pub name: String,
    /// The largest file allowed, MB; 0 for no cap.
    pub size_mb: f64,
    /// The longest clip allowed, seconds; 0 for no limit.
    pub max_seconds: f64,
    /// The picture's shape.
    pub shape: Shape,
    /// The picture's shorter side at most, px; 0 for the source's.
    pub max_size: u32,
    /// Frames per second at most; 0 for the source's.
    pub max_fps: u32,
    /// The video codec.
    pub codec: Codec,
    /// The video bitrate without a cap, kbit/s (with a cap the ladder sets it).
    pub bitrate_kbps: u32,
    /// The sound's bitrate, kbit/s: every track mixed into one.
    pub audio_kbps: u32,
    /// The glyph its entry shows (v2).
    pub mark: Mark,
    /// The size caps its place offers, MB, smallest first: a free account's and the
    /// paid ones' (Discord's 10, 50 and 500). The export panel offers them, and the
    /// one chosen becomes `size_mb`. Empty for a place with one cap or none (v3).
    pub caps: Vec<f64>,
}

/// What the export page sets for one render: the format, the picture's
/// shorter side and frame rate at most, and the video bitrate where no cap sets it.
/// Each destination starts from its own; nothing here is kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Output {
    /// The codec; `None` keeps the clip's own: the export as edited, every
    /// stretch it can copied as it is.
    pub codec: Option<Codec>,
    /// The picture's shorter side at most, px; 0 for the edits' own.
    pub max_size: u32,
    /// Frames per second at most; 0 for the clip's own.
    pub max_fps: u32,
    /// The video bitrate, kbit/s, where no size cap sets it.
    pub bitrate_kbps: u32,
}

/// A file in another format starts at this video bitrate, kbit/s: the old "MP4"
/// preset's.
pub const FILE_KBPS: u32 = 16_000;

/// The video bitrates the export page offers, kbit/s, least and most.
pub const PAGE_KBPS: (u32, u32) = (2_000, 64_000);

/// The picture sizes the export page offers below the edits' own: the shorter
/// side, px, largest first.
pub const PAGE_SIZES: [u32; 4] = [1440, 1080, 720, 480];

/// The frame rates the export page offers below the clip's own, largest first.
pub const PAGE_RATES: [u32; 2] = [60, 30];

impl Output {
    /// A destination's own settings: `preset`'s, or (`None`) the export as edited.
    pub fn of(preset: Option<&Preset>) -> Self {
        match preset {
            Some(p) => Self {
                codec: Some(p.codec),
                max_size: p.max_size,
                max_fps: p.max_fps,
                bitrate_kbps: if p.bitrate_kbps > 0 {
                    p.bitrate_kbps
                } else {
                    FILE_KBPS
                },
            },
            None => Self {
                codec: None,
                max_size: 0,
                max_fps: 0,
                bitrate_kbps: FILE_KBPS,
            },
        }
    }

    /// The preset a render with these settings asks the service for: `base` with
    /// them, or for a file in another format a preset of its own, named for its
    /// codec (its file is tagged so). `None` for a file in the clip's own format:
    /// the export as edited. A capped preset keeps its cap, which sets the bitrate.
    pub fn preset(&self, base: Option<&Preset>) -> Option<Preset> {
        let codec = self.codec?;
        let mut p = match base {
            Some(b) => b.clone(),
            None => Preset {
                name: codec.name().into(),
                ..Preset::default()
            },
        };
        p.codec = codec;
        p.max_size = self.max_size;
        p.max_fps = self.max_fps;
        if p.size_mb == 0.0 {
            p.bitrate_kbps = self.bitrate_kbps.clamp(PAGE_KBPS.0, PAGE_KBPS.1);
        }
        Some(p)
    }

    /// The sizes the page offers for a picture of `size` (width, height): 0 (the
    /// picture's own), then each of [`PAGE_SIZES`] under its shorter side.
    pub fn sizes(size: (u32, u32)) -> Vec<u32> {
        let short = size.0.min(size.1);
        std::iter::once(0)
            .chain(PAGE_SIZES.into_iter().filter(|s| *s < short))
            .collect()
    }

    /// The bitrate at `place` along the page's quality slider, 0 to 1, kbit/s: even
    /// steps of quality are even ratios of bitrate, so the slider runs on their
    /// logarithm, in half-megabit steps.
    pub fn kbps_at(place: f64) -> u32 {
        let (lo, hi) = (f64::from(PAGE_KBPS.0), f64::from(PAGE_KBPS.1));
        let kbps = lo * (hi / lo).powf(place.clamp(0.0, 1.0));
        ((kbps / 500.0).round() as u32 * 500).clamp(PAGE_KBPS.0, PAGE_KBPS.1)
    }

    /// Where `kbps` sits along the page's quality slider, 0 to 1.
    pub fn place_of(kbps: u32) -> f64 {
        let (lo, hi) = (f64::from(PAGE_KBPS.0), f64::from(PAGE_KBPS.1));
        let k = f64::from(kbps.clamp(PAGE_KBPS.0, PAGE_KBPS.1));
        (k / lo).ln() / (hi / lo).ln()
    }

    /// The frame rates the page offers for a clip at `fps`: 0 (its own), then each
    /// of [`PAGE_RATES`] under it.
    pub fn rates(fps: u32) -> Vec<u32> {
        std::iter::once(0)
            .chain(PAGE_RATES.into_iter().filter(|r| *r < fps))
            .collect()
    }
}

/// Discord's caps, MB: free, Nitro Basic, Nitro.
pub const DISCORD_CAPS: [f64; 3] = [10.0, 50.0, 500.0];

/// The glyph a preset's entry shows: where the clip is going.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mark {
    /// A video file.
    #[default]
    File,
    /// Discord.
    Discord,
    /// A short, upright video (Shorts, TikTok, Reels).
    Shorts,
    /// X.
    X,
}

impl Mark {
    /// The mark a preset named `name` with picture `shape` most likely means: how
    /// a v1 file's presets get theirs.
    pub fn guess(name: &str, shape: &str) -> Self {
        let name = name.trim().to_lowercase();
        if name.contains("discord") {
            Mark::Discord
        } else if name == "x" || name.contains("twitter") {
            Mark::X
        } else if ["short", "tiktok", "reel"].iter().any(|w| name.contains(w)) || shape == "9:16" {
            Mark::Shorts
        } else {
            Mark::File
        }
    }
}

/// The picture's shape for a preset.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Shape {
    /// As edited.
    #[default]
    #[serde(rename = "source")]
    Source,
    /// 16:9.
    #[serde(rename = "16:9")]
    Wide,
    /// 9:16.
    #[serde(rename = "9:16")]
    Tall,
    /// 1:1.
    #[serde(rename = "1:1")]
    Square,
}

impl Shape {
    /// The crop shape it asks for; `None` keeps the edit's.
    pub fn aspect(self) -> Option<Aspect> {
        match self {
            Shape::Source => None,
            Shape::Wide => Some(Aspect::Wide),
            Shape::Tall => Some(Aspect::Tall),
            Shape::Square => Some(Aspect::Square),
        }
    }
}

/// How a size cap is met: the bitrate the cap allows, then, while that is
/// too few bits for the picture, the next rung down: a smaller picture first, then
/// a lower frame rate.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ladder {
    /// The share of the cap kept free for the container and the encoder's
    /// overshoot, 0 to 0.5.
    pub overhead: f64,
    /// The fewest bits a pixel of a frame may get before stepping down a rung.
    pub min_bits_per_pixel: f64,
    /// `[shorter side px, frames per second]`, tried in order. Rungs above the
    /// clip or the preset are held to them.
    pub rungs: Vec<[u32; 2]>,
    /// Encodes tried at most before giving up.
    pub attempts: u32,
    /// The fewest video bits a second worth sending, kbit/s: a cap that leaves less
    /// is refused.
    pub min_video_kbps: u32,
}

impl Default for Ladder {
    /// Size before frame rate, but not to the end: a 60 s clip in 10 MB is clearer
    /// at 720p30 than at 360p60.
    fn default() -> Self {
        Self {
            overhead: 0.04,
            min_bits_per_pixel: 0.04,
            rungs: vec![
                [1440, 60],
                [1080, 60],
                [720, 60],
                [720, 30],
                [540, 30],
                [360, 30],
            ],
            attempts: 6,
            min_video_kbps: 150,
        }
    }
}

impl Default for Preset {
    fn default() -> Self {
        Self {
            name: String::new(),
            size_mb: 0.0,
            max_seconds: 0.0,
            shape: Shape::Source,
            max_size: 0,
            max_fps: 0,
            codec: Codec::H264,
            bitrate_kbps: 16_000,
            audio_kbps: 160,
            mark: Mark::File,
            caps: Vec::new(),
        }
    }
}

impl Default for Presets {
    /// The seed values, current at the time of writing. H.264 throughout: it plays
    /// in every app and browser a friend might open it in.
    fn default() -> Self {
        Self {
            ladder: Ladder::default(),
            presets: vec![
                Preset {
                    name: "Discord".into(),
                    mark: Mark::Discord,
                    size_mb: 10.0,
                    caps: DISCORD_CAPS.to_vec(),
                    max_size: 1080,
                    max_fps: 60,
                    bitrate_kbps: 0,
                    audio_kbps: 128,
                    ..Preset::default()
                },
                Preset {
                    name: "Shorts".into(),
                    mark: Mark::Shorts,
                    shape: Shape::Tall,
                    max_size: 1080,
                    max_fps: 60,
                    bitrate_kbps: 12_000,
                    ..Preset::default()
                },
                Preset {
                    name: "X".into(),
                    mark: Mark::X,
                    size_mb: 512.0,
                    max_seconds: 140.0,
                    max_size: 1080,
                    max_fps: 60,
                    bitrate_kbps: 0,
                    audio_kbps: 128,
                    ..Preset::default()
                },
            ],
        }
    }
}

impl Schema for Presets {
    const NAME: &'static str = "presets";
    const VERSION: u32 = 4;
    const FORMAT: Format = Format::Toml;
    const MIGRATIONS: &'static [Migration] = &[v1_to_v2, v2_to_v3, v3_to_v4];
}

/// v4 drops the seeded "MP4" preset: the export page makes a file in
/// any format the machine encodes. One the user changed in any way is theirs,
/// and stays.
fn v3_to_v4(doc: &mut Map<String, Value>) -> Result<(), String> {
    let Some(Value::Array(presets)) = doc.get_mut("preset") else {
        return Ok(());
    };
    presets.retain(|p| !is_seeded_mp4(p));
    Ok(())
}

/// Whether `preset` is the "MP4" preset exactly as v1 to v3 seeded it.
fn is_seeded_mp4(preset: &Value) -> bool {
    let Some(p) = preset.as_object() else {
        return false;
    };
    let number = |key: &str, want: f64| {
        p.get(key)
            .and_then(Value::as_f64)
            .is_none_or(|v| (v - want).abs() < 1e-9)
    };
    let text = |key: &str, want: &str| p.get(key).and_then(Value::as_str).is_none_or(|v| v == want);
    p.get("name").and_then(Value::as_str) == Some("MP4")
        && number("size_mb", 0.0)
        && number("max_seconds", 0.0)
        && text("shape", "source")
        && number("max_size", 0.0)
        && number("max_fps", 0.0)
        && text("codec", "h264")
        && number("bitrate_kbps", 16_000.0)
        && number("audio_kbps", 160.0)
        && text("mark", "file")
        && p.get("caps")
            .and_then(Value::as_array)
            .is_none_or(Vec::is_empty)
}

/// v3 gives Discord's preset its caps; every other place has none.
fn v2_to_v3(doc: &mut Map<String, Value>) -> Result<(), String> {
    let Some(Value::Array(presets)) = doc.get_mut("preset") else {
        return Ok(());
    };
    for preset in presets.iter_mut().filter_map(Value::as_object_mut) {
        if preset.contains_key("caps") {
            continue;
        }
        let discord = preset.get("mark").and_then(Value::as_str) == Some("discord");
        let caps: Vec<Value> = if discord {
            DISCORD_CAPS.iter().map(|c| Value::from(*c)).collect()
        } else {
            Vec::new()
        };
        preset.insert("caps".into(), Value::Array(caps));
    }
    Ok(())
}

/// v2 gives each preset a mark, guessed from its name and shape.
fn v1_to_v2(doc: &mut Map<String, Value>) -> Result<(), String> {
    let Some(Value::Array(presets)) = doc.get_mut("preset") else {
        return Ok(());
    };
    for preset in presets.iter_mut().filter_map(Value::as_object_mut) {
        if preset.contains_key("mark") {
            continue;
        }
        let text = |key: &str| preset.get(key).and_then(Value::as_str).unwrap_or("");
        let mark = Mark::guess(text("name"), text("shape"));
        let mark = serde_json::to_value(mark).map_err(|e| e.to_string())?;
        preset.insert("mark".into(), mark);
    }
    Ok(())
}

impl Presets {
    /// Sets the preset named `name` to the cap `size_mb`, one of those it offers;
    /// the rest stays as it is.
    pub fn set_cap(&mut self, name: &str, size_mb: f64) -> Result<(), String> {
        let Some(preset) = self.presets.iter_mut().find(|p| p.name == name) else {
            return Err(format!("no preset named {name}"));
        };
        if !preset.caps.contains(&size_mb) {
            return Err(format!("{name} offers no {size_mb} MB cap"));
        }
        preset.size_mb = size_mb;
        Ok(())
    }

    /// Why this file cannot be used as it is, if it cannot.
    pub fn problem(&self) -> Option<String> {
        let l = &self.ladder;
        if !(0.0..=0.5).contains(&l.overhead) {
            return Some("ladder.overhead must be 0 to 0.5".into());
        }
        if l.min_bits_per_pixel <= 0.0 {
            return Some("ladder.min_bits_per_pixel must be above 0".into());
        }
        if l.attempts == 0 {
            return Some("ladder.attempts must be at least 1".into());
        }
        if l.rungs.is_empty() || l.rungs.iter().any(|[size, fps]| *size < 2 || *fps == 0) {
            return Some("ladder.rungs needs at least one [size, fps], both above 0".into());
        }
        for p in &self.presets {
            if p.name.trim().is_empty() {
                return Some("every preset needs a name".into());
            }
            if p.size_mb < 0.0 || p.max_seconds < 0.0 {
                return Some(format!(
                    "{}: size_mb and max_seconds cannot be negative",
                    p.name
                ));
            }
            if p.size_mb == 0.0 && p.bitrate_kbps == 0 {
                return Some(format!("{}: without size_mb it needs bitrate_kbps", p.name));
            }
            if p.caps.iter().any(|c| *c <= 0.0) || !p.caps.is_sorted() {
                return Some(format!("{}: caps must be above 0, smallest first", p.name));
            }
            if !AUDIO_KBPS.contains(&p.audio_kbps) {
                return Some(format!(
                    "{}: audio_kbps must be 96, 128, 160 or 192",
                    p.name
                ));
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{load, to_text};

    #[test]
    fn the_seed_file_round_trips_and_is_usable() {
        let seed = Presets::default();
        assert_eq!(seed.problem(), None);
        let text = to_text(&seed).unwrap();
        assert!(text.contains("[[preset]]"), "{text}");
        assert!(text.contains("shape = \"9:16\""), "{text}");
        assert_eq!(load::<Presets>(&text).unwrap().value, seed);
    }

    #[test]
    fn a_v1_file_gives_each_preset_the_mark_its_name_or_shape_means() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/schemas/presets/v1.toml");
        // Renamed, so v4 keeps it (it drops only the seeded "MP4").
        let v1 = std::fs::read_to_string(path)
            .expect("fixture")
            .replace("name = \"MP4\"", "name = \"Archive\"");
        let presets = load::<Presets>(&v1).expect("read").value;
        let marks: Vec<Mark> = presets.presets.iter().map(|p| p.mark).collect();
        assert_eq!(marks, [Mark::Discord, Mark::Shorts, Mark::X, Mark::File]);
        assert_eq!(Mark::guess("TikTok", "source"), Mark::Shorts);
        assert_eq!(Mark::guess("Friends", "9:16"), Mark::Shorts);
        assert_eq!(Mark::guess("Twitter", "source"), Mark::X);
        assert_eq!(Mark::guess("Discord Nitro", "source"), Mark::Discord);
        assert_eq!(Mark::guess("Archive", "source"), Mark::File);
    }

    #[test]
    fn an_empty_file_is_the_seed_and_a_bad_one_is_named() {
        assert_eq!(load::<Presets>("").unwrap().value, Presets::default());
        let mut bad = Presets::default();
        bad.presets[0].size_mb = 0.0;
        assert_eq!(
            bad.problem().as_deref(),
            Some("Discord: without size_mb it needs bitrate_kbps")
        );
    }

    #[test]
    fn discord_offers_its_caps_and_only_those_can_be_set() {
        let mut p = Presets::default();
        assert_eq!(p.presets[0].caps, DISCORD_CAPS);
        p.set_cap("Discord", 50.0).expect("offered");
        assert_eq!(p.presets[0].size_mb, 50.0);
        assert!(p.set_cap("Discord", 25.0).is_err());
        assert!(p.set_cap("X", 512.0).is_err(), "X offers no choice");
        assert!(p.set_cap("Nowhere", 10.0).is_err());
        assert_eq!(p.problem(), None);
        // A file with caps out of order is not used.
        p.presets[0].caps = vec![500.0, 10.0];
        assert!(p.problem().is_some());
    }

    #[test]
    fn a_v2_file_gives_discord_its_caps_and_keeps_its_own_cap() {
        let v2 = include_str!("../../../fixtures/schemas/presets/v2.toml");
        let text = v2.replace("size_mb = 10.0", "size_mb = 50.0");
        let loaded = load::<Presets>(&text).expect("migrates");
        let discord = &loaded.value.presets[0];
        assert_eq!(discord.caps, DISCORD_CAPS);
        assert_eq!(discord.size_mb, 50.0, "the user's own cap stays");
        assert!(loaded.value.presets[1..].iter().all(|p| p.caps.is_empty()));
        // And round-trips as the newest.
        let back = load::<Presets>(&to_text(&loaded.value).expect("text")).expect("loads");
        assert_eq!(back.value, loaded.value);
    }

    #[test]
    fn the_page_asks_for_the_clip_s_own_or_a_preset_of_the_format_chosen() {
        let file = Output::of(None);
        assert_eq!(file.preset(None), None, "the export as edited");
        let h264 = Output {
            codec: Some(Codec::H264),
            max_size: 720,
            max_fps: 30,
            bitrate_kbps: 99_000,
        };
        let made = h264.preset(None).expect("a preset");
        assert_eq!(made.name, "h264");
        assert_eq!((made.max_size, made.max_fps), (720, 30));
        assert_eq!(
            made.bitrate_kbps, PAGE_KBPS.1,
            "held to what the page offers"
        );
        assert_eq!(made.size_mb, 0.0);
        let usable = Presets {
            presets: vec![made],
            ..Presets::default()
        };
        assert_eq!(usable.problem(), None);
        // A preset keeps its name, cap and shape; a capped one its ladder's bitrate.
        let seed = Presets::default();
        let discord = &seed.presets[0];
        let own = Output::of(Some(discord));
        assert_eq!(own.codec, Some(Codec::H264));
        assert_eq!(own.preset(Some(discord)).as_ref(), Some(discord));
        let hevc = Output {
            codec: Some(Codec::Hevc),
            ..own
        }
        .preset(Some(discord))
        .expect("a preset");
        assert_eq!((hevc.name.as_str(), hevc.codec), ("Discord", Codec::Hevc));
        assert_eq!((hevc.size_mb, hevc.bitrate_kbps), (10.0, 0));
        let shorts = &seed.presets[1];
        assert_eq!(
            Output::of(Some(shorts)).preset(Some(shorts)).as_ref(),
            Some(shorts)
        );
    }

    #[test]
    fn the_page_offers_sizes_and_rates_under_the_picture_s_own() {
        assert_eq!(Output::sizes((1920, 1080)), [0, 720, 480]);
        assert_eq!(Output::sizes((810, 1440)), [0, 720, 480]);
        assert_eq!(Output::sizes((2560, 1440)), [0, 1080, 720, 480]);
        assert_eq!(Output::rates(60), [0, 30]);
        assert_eq!(Output::rates(144), [0, 60, 30]);
        assert_eq!(Output::rates(30), [0]);
    }

    #[test]
    fn the_quality_slider_runs_on_the_bitrate_s_logarithm() {
        assert_eq!(Output::kbps_at(0.0), PAGE_KBPS.0);
        assert_eq!(Output::kbps_at(1.0), PAGE_KBPS.1);
        assert_eq!(
            Output::kbps_at(0.5),
            11_500,
            "the ratios' middle, 11.3 Mbit/s"
        );
        for kbps in [2_000, 8_000, 16_000, 40_000] {
            assert_eq!(Output::kbps_at(Output::place_of(kbps)), kbps);
        }
        assert_eq!(Output::place_of(1), 0.0);
    }

    #[test]
    fn v4_drops_the_seeded_mp4_preset_but_keeps_one_that_was_changed() {
        let v3 = include_str!("../../../fixtures/schemas/presets/v3.toml");
        let names = |text: &str| -> Vec<String> {
            load::<Presets>(text)
                .expect("migrates")
                .value
                .presets
                .into_iter()
                .map(|p| p.name)
                .collect()
        };
        assert_eq!(names(v3), ["Discord", "Shorts", "X"]);
        let changed = v3.replace("bitrate_kbps = 16000", "bitrate_kbps = 20000");
        assert_eq!(names(&changed), ["Discord", "Shorts", "X", "MP4"]);
        let renamed = v3.replace("name = \"MP4\"", "name = \"Archive\"");
        assert_eq!(names(&renamed), ["Discord", "Shorts", "X", "Archive"]);
    }
}
