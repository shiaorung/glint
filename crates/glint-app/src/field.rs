//! Settings whose value is picked from a menu or typed: what each
//! offers, how its value reads, what typing it accepts, and where the arrow keys
//! take it. Pure.
//!
//! A field that can be typed is a combo box: a click puts a caret in it, and its
//! chevron opens the presets. A field that cannot be typed opens its menu on a
//! click. Either way the menu lists the presets in order, the value's own first
//! where 0 has a name ("Native", "Auto", "Off", "System").

use glint_core::config::{
    Config, EncoderChoice, Preset, Priority, Profile, ScaleFilter, ThemeName, limits,
};
use glint_core::media::Codec;
use glint_core::media::{ColorRange, ColorSpace};
use glint_core::mixer::{OFFSET_MAX_MS, Strip};
use glint_core::profiles::{MAX_SIDE, MIN_SIDE, Output};
use glint_core::scene::Bounds;
use glint_player::SPEEDS;
use glint_ui::strings;

/// A setting whose value is picked from a menu, or typed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Field {
    /// Which video encoder records, its place in `EncoderChoice::ALL`.
    /// Its menu shows only those the machine has: [`Menu::shown`].
    Encoder,
    /// The recorded frame rate.
    Fps,
    /// The recorded height; 0 the main display's own size.
    Height,
    /// The video codec.
    Codec,
    /// The target bitrate, kbit/s; 0 picked from the size and rate.
    Bitrate,
    /// CQP's quantizer.
    Qp,
    /// The highest bitrate VBR and QVBR reach, kbit/s; 0 is 1.5 times the target.
    MaxBitrate,
    /// QVBR's quality level, 1 to 51.
    Quality,
    /// The encoder's preset, its place in `Preset::ALL`.
    Preset,
    /// The H.264 profile, its place in `Profile::ALL`.
    Profile,
    /// The output's downscale filter, its place in `ScaleFilter::ALL`.
    Filter,
    /// The output's color space, its place in `ColorSpace::ALL`.
    ColorSpace,
    /// The output's color range, its place in `ColorRange::ALL`.
    ColorRange,
    /// Seconds between keyframes.
    Keyframe,
    /// AAC bitrate per track, kbit/s.
    AudioBitrate,
    /// The open clip's playback speed: one of the player's speeds, which the
    /// app reads and sets on the transport.
    Speed,
    /// The mic's input device: 0 Windows' default, else its place in
    /// `App::inputs_offered` after it. The app reads and names it, since only
    /// the service's list says which device a place is.
    Input,
    /// While the clean-up is on, clips older than this many days go; 0 no age
    /// limit.
    Clean,
    /// While the clean-up is on, the oldest clips go while all take more than this
    /// many GB; 0 no size limit.
    CleanSize,
    /// The edited game's frame rate; 0 the System tab's.
    OutputFps,
    /// The edited game's height; 0 the System tab's.
    OutputHeight,
    /// The selected mixer strip's delay, ms.
    Delay,
    /// The selected source's box's left edge, frame px.
    Left,
    /// The selected source's box's top edge, frame px.
    Top,
    /// The selected source's box's width, frame px.
    Width,
    /// The selected source's box's height, frame px.
    Tall,
    /// The selected source's turn, degrees clockwise.
    Turn,
    /// The selected source's bounding box, its place in `scene::Bounds::ALL`.
    Bounds,
    /// The service's priority, its place in `Priority::ALL`.
    Priority,
    /// The theme, its place in `ThemeName::ALL`.
    Theme,
    /// The font, its place in `App::faces`, which only the app can name.
    Font,
}

/// Frame rates offered, ascending.
const RATES: [f64; 10] = [
    24.0, 30.0, 48.0, 50.0, 60.0, 90.0, 120.0, 144.0, 165.0, 240.0,
];
/// Heights offered, ascending.
const HEIGHTS: [f64; 7] = [480.0, 540.0, 720.0, 900.0, 1080.0, 1440.0, 2160.0];
/// The codecs, in the order offered.
pub const CODECS: [Codec; 3] = [Codec::H264, Codec::Hevc, Codec::Av1];

/// Where config values live that a field sets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Home {
    /// `[encode]`.
    Encode,
    /// `[audio]`.
    Audio,
    /// `[storage]`.
    Storage,
    /// `[system]`.
    System,
    /// `[look]`.
    Look,
    /// The edited game's profile.
    Profile,
    /// The selected mixer strip, wherever it lives.
    Strip,
    /// The selected Studio source's transform, which Studio reads and
    /// writes: [`crate::studio::Studio::part`].
    Source,
    /// The open clip's transport, which the app reads and sets.
    Playback,
}

/// Turns offered, degrees.
const TURNS: [f64; 6] = [-90.0, -45.0, 0.0, 45.0, 90.0, 180.0];
/// The widest place or size typed, frame px.
const MOST_PX: f64 = 99_999.0;

impl Field {
    /// Whether a value can be typed, besides picked.
    pub fn typed(self) -> bool {
        !matches!(
            self,
            Field::Encoder
                | Field::Codec
                | Field::AudioBitrate
                | Field::Input
                | Field::Speed
                | Field::Clean
                | Field::CleanSize
                | Field::Bounds
                | Field::Preset
                | Field::Profile
                | Field::Filter
                | Field::ColorSpace
                | Field::ColorRange
                | Field::Priority
                | Field::Theme
                | Field::Font
        )
    }

    /// Whether it has a menu: a place or size in pixels has none to offer.
    pub fn has_menu(self) -> bool {
        !self.presets().is_empty()
    }

    /// Whether a value may be below 0 (a place, a turn): `-` can be typed.
    pub fn signed(self) -> bool {
        self.range().0 < 0.0
    }

    /// Where its value is kept.
    pub fn home(self) -> Home {
        match self {
            Field::AudioBitrate | Field::Input => Home::Audio,
            Field::Clean | Field::CleanSize => Home::Storage,
            Field::Priority => Home::System,
            Field::Theme | Field::Font => Home::Look,
            Field::OutputFps | Field::OutputHeight => Home::Profile,
            Field::Delay => Home::Strip,
            Field::Speed => Home::Playback,
            Field::Left | Field::Top | Field::Width | Field::Tall | Field::Turn | Field::Bounds => {
                Home::Source
            }
            _ => Home::Encode,
        }
    }

    /// Whether it is a value of the layout Studio edits, or of what is in it.
    pub fn of_layout(self) -> bool {
        matches!(self.home(), Home::Profile | Home::Strip | Home::Source)
    }

    /// What the menu offers, in order.
    pub fn presets(self) -> Vec<f64> {
        let with_zero = |rest: &[f64]| std::iter::once(0.0).chain(rest.iter().copied()).collect();
        match self {
            Field::Fps => RATES.to_vec(),
            Field::OutputFps => with_zero(&RATES),
            Field::Height | Field::OutputHeight => with_zero(&HEIGHTS),
            Field::Encoder => (0..EncoderChoice::ALL.len()).map(|i| i as f64).collect(),
            Field::Codec => (0..CODECS.len()).map(|i| i as f64).collect(),
            Field::Bitrate | Field::MaxBitrate => with_zero(&[
                6_000.0, 8_000.0, 10_000.0, 15_000.0, 20_000.0, 30_000.0, 50_000.0,
            ]),
            Field::Qp | Field::Quality => vec![16.0, 18.0, 20.0, 23.0, 26.0, 30.0, 34.0],
            Field::Preset => (0..Preset::ALL.len()).map(|i| i as f64).collect(),
            Field::Profile => (0..Profile::ALL.len()).map(|i| i as f64).collect(),
            Field::Filter => (0..ScaleFilter::ALL.len()).map(|i| i as f64).collect(),
            Field::ColorSpace => (0..ColorSpace::ALL.len()).map(|i| i as f64).collect(),
            Field::ColorRange => (0..ColorRange::ALL.len()).map(|i| i as f64).collect(),
            Field::Keyframe => vec![0.5, 1.0, 2.0, 4.0],
            Field::AudioBitrate => limits::AAC_KBPS.iter().map(|k| f64::from(*k)).collect(),
            // As many places as a menu shows; `App::menu_shown` keeps those listed.
            Field::Input | Field::Font => (0..u32::BITS).map(f64::from).collect(),
            Field::Speed => SPEEDS.iter().map(|s| f64::from(*s)).collect(),
            Field::Clean => with_zero(&[7.0, 30.0, 90.0, 365.0]),
            Field::CleanSize => with_zero(&[25.0, 50.0, 100.0, 250.0, 500.0, 1_000.0]),
            Field::Delay => vec![0.0, 20.0, 50.0, 100.0, 150.0, 200.0, 300.0, 500.0, 1_000.0],
            Field::Left | Field::Top | Field::Width | Field::Tall => Vec::new(),
            Field::Turn => TURNS.to_vec(),
            Field::Bounds => (0..Bounds::ALL.len()).map(|i| i as f64).collect(),
            Field::Priority => (0..Priority::ALL.len()).map(|i| i as f64).collect(),
            Field::Theme => (0..ThemeName::ALL.len()).map(|i| i as f64).collect(),
        }
    }

    /// The range a typed value is pulled into.
    pub fn range(self) -> (f64, f64) {
        let pair = |(lo, hi): (u32, u32)| (f64::from(lo), f64::from(hi));
        match self {
            Field::Fps | Field::OutputFps => pair(limits::FPS),
            Field::Height => pair(limits::HEIGHT),
            Field::OutputHeight => pair((MIN_SIDE, MAX_SIDE)),
            Field::Bitrate | Field::MaxBitrate => pair(limits::KBPS),
            Field::Qp => (0.0, f64::from(limits::QP_MAX)),
            Field::Quality => (f64::from(limits::QUALITY.0), f64::from(limits::QUALITY.1)),
            Field::Preset => (0.0, (Preset::ALL.len() - 1) as f64),
            Field::Profile => (0.0, (Profile::ALL.len() - 1) as f64),
            Field::Filter => (0.0, (ScaleFilter::ALL.len() - 1) as f64),
            Field::ColorSpace => (0.0, (ColorSpace::ALL.len() - 1) as f64),
            Field::ColorRange => (0.0, (ColorRange::ALL.len() - 1) as f64),
            Field::Keyframe => limits::KEYFRAME_S,
            Field::Codec => (0.0, (CODECS.len() - 1) as f64),
            Field::Encoder => (0.0, (EncoderChoice::ALL.len() - 1) as f64),
            Field::AudioBitrate | Field::Clean | Field::CleanSize => (0.0, f64::MAX),
            Field::Input | Field::Font => (0.0, f64::from(u32::BITS - 1)),
            Field::Speed => (f64::from(SPEEDS[0]), f64::from(SPEEDS[SPEEDS.len() - 1])),
            Field::Delay => (0.0, f64::from(OFFSET_MAX_MS)),
            Field::Left | Field::Top => (-MOST_PX, MOST_PX),
            Field::Width | Field::Tall => (1.0, MOST_PX),
            // Any turn typed comes round to within a half turn (Studio).
            Field::Turn => (-360.0, 360.0),
            Field::Bounds => (0.0, (Bounds::ALL.len() - 1) as f64),
            Field::Priority => (0.0, (Priority::ALL.len() - 1) as f64),
            Field::Theme => (0.0, (ThemeName::ALL.len() - 1) as f64),
        }
    }

    /// What a value of 0 is called, when 0 means something other than a number.
    pub fn zero(self) -> Option<&'static str> {
        match self {
            Field::Height => Some(strings::NATIVE),
            Field::Bitrate | Field::MaxBitrate => Some(strings::AUTO),
            Field::Clean | Field::CleanSize => Some(strings::OFF),
            Field::OutputFps | Field::OutputHeight => Some(strings::FROM_SYSTEM),
            Field::Input => Some(strings::DEFAULT_INPUT),
            _ => None,
        }
    }

    /// Decimal places a value keeps.
    pub fn decimals(self) -> usize {
        match self {
            Field::Keyframe | Field::Speed => 2,
            Field::Turn => 1,
            _ => 0,
        }
    }

    /// Its value in `config`, the edited game's `output`, or the selected `strip`.
    pub fn get(self, config: &Config, output: &Output, strip: &Strip) -> f64 {
        let e = &config.encode;
        match self {
            Field::Fps => f64::from(e.fps),
            Field::Height => f64::from(e.height),
            Field::Encoder => EncoderChoice::ALL
                .iter()
                .position(|c| *c == e.encoder)
                .unwrap_or(0) as f64,
            Field::Codec => CODECS.iter().position(|c| *c == e.codec).unwrap_or(0) as f64,
            Field::Bitrate => f64::from(e.bitrate_kbps),
            Field::MaxBitrate => f64::from(e.max_bitrate_kbps),
            Field::Qp => f64::from(e.qp),
            Field::Quality => f64::from(e.quality),
            Field::Preset => Preset::ALL.iter().position(|p| *p == e.preset).unwrap_or(1) as f64,
            Field::Filter => ScaleFilter::ALL
                .iter()
                .position(|f| *f == e.filter)
                .unwrap_or(0) as f64,
            Field::ColorSpace => ColorSpace::ALL
                .iter()
                .position(|c| *c == e.color_space)
                .unwrap_or(0) as f64,
            Field::ColorRange => ColorRange::ALL
                .iter()
                .position(|c| *c == e.color_range)
                .unwrap_or(0) as f64,
            Field::Profile => Profile::ALL
                .iter()
                .position(|p| *p == e.profile)
                .unwrap_or(1) as f64,
            Field::Keyframe => e.keyframe_seconds,
            Field::AudioBitrate => f64::from(config.audio.bitrate_kbps),
            // Chosen or not: the place is the app's to read (`App::field_value`).
            Field::Input => f64::from(u8::from(!config.audio.mic.device.is_empty())),
            // The transport's: `App::field_value`.
            Field::Speed => 1.0,
            Field::Theme => ThemeName::ALL
                .iter()
                .position(|t| *t == config.look.theme)
                .unwrap_or(0) as f64,
            Field::Clean => f64::from(config.storage.clean_after_days),
            Field::CleanSize => f64::from(config.storage.clean_over_gb),
            Field::Priority => Priority::ALL
                .iter()
                .position(|p| *p == config.system.priority)
                .unwrap_or(0) as f64,
            Field::OutputFps => f64::from(output.fps),
            Field::OutputHeight => f64::from(output.height),
            Field::Delay => f64::from(strip.offset_ms),
            // Studio's to read: `Studio::part`.
            Field::Left
            | Field::Top
            | Field::Width
            | Field::Tall
            | Field::Turn
            | Field::Bounds
            | Field::Font => 0.0,
        }
    }

    /// Sets it to `value` (already a legal one, from [`Field::presets`] or
    /// [`Field::parse`]). An edited game's height is set on its own, keeping the
    /// game's aspect.
    pub fn set(self, config: &mut Config, output: &mut Output, strip: &mut Strip, value: f64) {
        let whole = value.round().max(0.0) as u32;
        let e = &mut config.encode;
        match self {
            Field::Fps => e.fps = whole,
            Field::Height => e.height = whole,
            Field::Encoder => {
                e.encoder = EncoderChoice::ALL
                    .get(whole as usize)
                    .copied()
                    .unwrap_or(e.encoder);
            }
            Field::Codec => e.codec = CODECS.get(whole as usize).copied().unwrap_or(e.codec),
            Field::Bitrate => e.bitrate_kbps = whole,
            Field::MaxBitrate => e.max_bitrate_kbps = whole,
            Field::Qp => e.qp = u8::try_from(whole).unwrap_or(limits::QP_MAX),
            Field::Quality => e.quality = u8::try_from(whole).unwrap_or(limits::QUALITY.1),
            Field::Preset => {
                e.preset = Preset::ALL.get(whole as usize).copied().unwrap_or(e.preset);
            }
            Field::Filter => {
                e.filter = ScaleFilter::ALL
                    .get(whole as usize)
                    .copied()
                    .unwrap_or(e.filter);
            }
            Field::ColorSpace => {
                e.color_space = ColorSpace::ALL
                    .get(whole as usize)
                    .copied()
                    .unwrap_or(e.color_space);
            }
            Field::ColorRange => {
                e.color_range = ColorRange::ALL
                    .get(whole as usize)
                    .copied()
                    .unwrap_or(e.color_range);
            }
            Field::Profile => {
                e.profile = Profile::ALL
                    .get(whole as usize)
                    .copied()
                    .unwrap_or(e.profile);
            }
            Field::Keyframe => e.keyframe_seconds = value,
            Field::AudioBitrate => config.audio.bitrate_kbps = whole,
            // Back to the default; a device is the app's to name (`App::set_field`).
            Field::Input => {
                if whole == 0 {
                    config.audio.mic.device.clear();
                }
            }
            Field::Clean => config.storage.clean_after_days = whole,
            Field::CleanSize => config.storage.clean_over_gb = whole,
            Field::Priority => {
                let s = &mut config.system;
                s.priority = Priority::ALL
                    .get(whole as usize)
                    .copied()
                    .unwrap_or(s.priority);
            }
            Field::Theme => {
                let look = &mut config.look;
                let chosen = ThemeName::ALL.get(whole as usize).copied();
                look.theme = chosen.unwrap_or(look.theme);
            }
            Field::OutputFps => output.fps = whole,
            Field::OutputHeight => {
                output.width = 0;
                output.height = whole;
            }
            Field::Delay => strip.offset_ms = whole.min(OFFSET_MAX_MS),
            // Studio's to write (`Studio::set_part`), and the transport's and a
            // font's name (`App::set_field`).
            Field::Left
            | Field::Top
            | Field::Width
            | Field::Tall
            | Field::Turn
            | Field::Bounds
            | Field::Speed
            | Field::Font => {}
        }
    }

    /// The value as its field and its menu show it: a number with its unit, the
    /// name of 0, or the codec's name.
    pub fn text(self, value: f64) -> String {
        if value == 0.0
            && let Some(name) = self.zero()
        {
            return name.to_owned();
        }
        let number = self.digits(value);
        match self {
            Field::Encoder => match EncoderChoice::ALL.get(value.round().max(0.0) as usize) {
                Some(EncoderChoice::Amd) => strings::AMF,
                Some(EncoderChoice::Nvidia) => strings::NVENC,
                Some(EncoderChoice::Intel) => strings::QUICK_SYNC,
                Some(EncoderChoice::Software) => strings::SOFTWARE,
                Some(EncoderChoice::X264) => strings::X264,
                _ => strings::AUTO,
            }
            .to_owned(),
            Field::Codec => match CODECS.get(value.round().max(0.0) as usize) {
                Some(Codec::H264) => strings::H264,
                Some(Codec::Av1) => strings::AV1,
                _ => strings::HEVC,
            }
            .to_owned(),
            Field::Fps | Field::OutputFps => format!("{number} {}", strings::FPS_UNIT),
            Field::Height | Field::OutputHeight => format!("{number}{}", strings::LINES),
            Field::Preset => match Preset::ALL.get(value.round().max(0.0) as usize) {
                Some(Preset::Speed) => strings::SPEED,
                Some(Preset::Quality) => strings::QUALITY,
                Some(Preset::HighQuality) => strings::HIGH_QUALITY,
                _ => strings::BALANCED,
            }
            .to_owned(),
            Field::Filter => match ScaleFilter::ALL.get(value.round().max(0.0) as usize) {
                Some(ScaleFilter::Bicubic) => strings::BICUBIC,
                Some(ScaleFilter::Lanczos) => strings::LANCZOS,
                Some(ScaleFilter::Area) => strings::AREA,
                _ => strings::BILINEAR,
            }
            .to_owned(),
            Field::ColorSpace => match ColorSpace::ALL.get(value.round().max(0.0) as usize) {
                Some(ColorSpace::Srgb) => strings::SRGB,
                _ => strings::REC_709,
            }
            .to_owned(),
            Field::ColorRange => match ColorRange::ALL.get(value.round().max(0.0) as usize) {
                Some(ColorRange::Full) => strings::FULL,
                _ => strings::LIMITED,
            }
            .to_owned(),
            Field::Profile => match Profile::ALL.get(value.round().max(0.0) as usize) {
                Some(Profile::Baseline) => strings::BASELINE,
                Some(Profile::High) => strings::HIGH,
                _ => strings::MAIN,
            }
            .to_owned(),
            Field::Bitrate | Field::MaxBitrate | Field::AudioBitrate => {
                format!("{number} {}", strings::KBPS)
            }
            Field::Keyframe => format!("{number} {}", strings::SECONDS),
            Field::Clean => format!("{number} {}", strings::DAYS),
            Field::CleanSize => format!("{number} {}", strings::GIGABYTES),
            Field::Delay => format!("{number} {}", strings::MILLISECONDS),
            Field::Qp | Field::Quality => number,
            // A device or a font by its name: `App::field_label`.
            Field::Input | Field::Font => String::new(),
            Field::Speed => crate::clips_view::speed_text((value * 100.0).round() as u64),
            Field::Left | Field::Top | Field::Width | Field::Tall => {
                format!("{number} {}", strings::PX)
            }
            Field::Turn => format!("{number}{}", strings::DEGREES),
            Field::Bounds => match Bounds::ALL.get(value.round().max(0.0) as usize) {
                Some(Bounds::Fit) => strings::FIT,
                Some(Bounds::Fill) => strings::FILL,
                Some(Bounds::Stretch) => strings::STRETCH,
                Some(Bounds::Width) => strings::WIDTH,
                Some(Bounds::Height) => strings::HEIGHT,
                _ => strings::OFF,
            }
            .to_owned(),
            Field::Priority => match Priority::ALL.get(value.round().max(0.0) as usize) {
                Some(Priority::AboveNormal) => strings::ABOVE_NORMAL,
                Some(Priority::High) => strings::HIGH,
                _ => strings::NORMAL,
            }
            .to_owned(),
            Field::Theme => match ThemeName::ALL.get(value.round().max(0.0) as usize) {
                Some(ThemeName::Ice) => strings::ICE,
                Some(ThemeName::Violet) => strings::VIOLET,
                Some(ThemeName::Rose) => strings::ROSE,
                Some(ThemeName::Ember) => strings::EMBER,
                Some(ThemeName::Graphite) => strings::GRAPHITE,
                Some(ThemeName::Midnight) | None => strings::MIDNIGHT,
            }
            .to_owned(),
        }
    }

    /// The value as typed: digits, with its decimals only where it has them.
    pub fn digits(self, value: f64) -> String {
        let text = format!("{value:.*}", self.decimals());
        if text.contains('.') {
            text.trim_end_matches('0').trim_end_matches('.').to_owned()
        } else {
            text
        }
    }

    /// What `text` sets, pulled into range and rounded; 0 where 0 has a name.
    /// `None` for nothing usable (an empty field changes nothing).
    pub fn parse(self, text: &str) -> Option<f64> {
        let value: f64 = text.trim().parse().ok()?;
        if !value.is_finite() {
            return None;
        }
        if value == 0.0 && self.zero().is_some() {
            return Some(0.0);
        }
        let (lo, hi) = self.range();
        let scale = 10f64.powi(self.decimals() as i32);
        Some(((value.clamp(lo, hi)) * scale).round() / scale)
    }

    /// Where an arrow takes `current`: the next preset in the menu's order (`down`),
    /// or the one before; a typed value between presets goes to the nearest one on
    /// that side. It stops at the ends.
    pub fn step(self, current: f64, down: bool) -> f64 {
        self.step_in(current, down, &self.presets())
    }

    /// The presets a `shown` mask keeps: bit `i` for the `i`th.
    pub fn entries(self, shown: u32) -> Vec<f64> {
        self.presets()
            .into_iter()
            .enumerate()
            .filter(|(i, _)| *i < 32 && shown & (1 << i) != 0)
            .map(|(_, p)| p)
            .collect()
    }

    /// As [`Field::step`], over `presets` only.
    pub fn step_in(self, current: f64, down: bool, presets: &[f64]) -> f64 {
        // A place or size has no menu: a pixel each way.
        if presets.is_empty() {
            let (lo, hi) = self.range();
            return (current.round() + if down { 1.0 } else { -1.0 }).clamp(lo, hi);
        }
        if let Some(i) = presets.iter().position(|p| (*p - current).abs() < 1e-9) {
            let j = if down {
                (i + 1).min(presets.len() - 1)
            } else {
                i.saturating_sub(1)
            };
            return presets[j];
        }
        let numbers = presets
            .iter()
            .copied()
            .filter(|p| *p != 0.0 || self.zero().is_none());
        let found = if down {
            numbers.filter(|p| *p > current).reduce(f64::min)
        } else {
            numbers.filter(|p| *p < current).reduce(f64::max)
        };
        found.unwrap_or(current)
    }
}

/// A field's menu, open.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Menu {
    /// Whose menu.
    pub field: Field,
    /// The entry the keyboard is on, among those shown.
    pub at: usize,
    /// Which presets it shows: bit `i` for the `i`th. Every one, but for the
    /// encoders, which show those the machine has.
    pub shown: u32,
}

impl Menu {
    /// `field`'s menu, every preset shown, on the entry for `value` (or the first).
    pub fn new(field: Field, value: f64) -> Self {
        Self::showing(field, value, u32::MAX)
    }

    /// `field`'s menu showing the presets `shown` keeps, on the entry for `value`
    /// (or the first).
    pub fn showing(field: Field, value: f64, shown: u32) -> Self {
        let at = field
            .entries(shown)
            .iter()
            .position(|p| (*p - value).abs() < 1e-9)
            .unwrap_or(0);
        Self { field, at, shown }
    }

    /// What it lists, in order.
    pub fn entries(&self) -> Vec<f64> {
        self.field.entries(self.shown)
    }

    /// The keyboard a step down the menu (or up); it stops at the ends.
    pub fn walk(&mut self, down: bool) {
        let last = self.entries().len().saturating_sub(1);
        self.at = if down {
            (self.at + 1).min(last)
        } else {
            self.at.saturating_sub(1)
        };
    }
}

/// A value being typed into a field.
#[derive(Clone, Debug, PartialEq)]
pub struct Typing {
    /// Which field.
    pub field: Field,
    /// What is typed so far.
    pub text: String,
    /// Nothing typed yet: the old value is shown chosen, and the first key replaces it.
    pub fresh: bool,
}

/// The longest typed value.
const MOST: usize = 7;

impl Typing {
    /// Typing into `field`, which holds `value`.
    pub fn new(field: Field, value: f64) -> Self {
        Self {
            field,
            text: field.digits(value),
            fresh: true,
        }
    }

    /// Keys typed: digits, one point where the field has decimals, and a minus
    /// first where it may be below 0. Anything else is ignored.
    pub fn typed(&mut self, keys: &str) {
        for c in keys.chars() {
            let point = c == '.' && self.field.decimals() > 0;
            let minus = c == '-' && self.field.signed();
            if !c.is_ascii_digit() && !point && !minus {
                continue;
            }
            if self.fresh {
                self.text.clear();
                self.fresh = false;
            }
            if minus {
                if self.text.is_empty() {
                    self.text.push(c);
                }
                continue;
            }
            if (point && self.text.contains('.')) || self.text.len() >= MOST {
                continue;
            }
            self.text.push(c);
        }
    }

    /// Backspace: the last key, or the whole value while fresh.
    pub fn back(&mut self) {
        if self.fresh {
            self.text.clear();
            self.fresh = false;
        } else {
            self.text.pop();
        }
    }

    /// What it would set.
    pub fn value(&self) -> Option<f64> {
        self.field.parse(&self.text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_transform_s_numbers_type_below_0_step_by_pixels_and_name_their_box() {
        assert_eq!(Field::Left.text(-12.0), "-12 px");
        assert_eq!(Field::Turn.text(-12.5), "-12.5°");
        assert_eq!(Field::Bounds.text(0.0), strings::OFF);
        assert_eq!(Field::Bounds.text(2.0), strings::FILL);
        assert!(!Field::Left.has_menu() && Field::Turn.has_menu());
        assert!(!Field::Bounds.typed());
        let mut t = Typing::new(Field::Left, 40.0);
        t.typed("-3-0");
        assert_eq!(t.value(), Some(-30.0), "a minus first, and only there");
        let mut w = Typing::new(Field::Width, 40.0);
        w.typed("-5");
        assert_eq!(w.value(), Some(5.0), "a size has no minus");
        assert_eq!(Field::Width.parse("0"), Some(1.0));
        assert_eq!(Field::Turn.parse("12.34"), Some(12.3));
        assert_eq!(Field::Top.step(10.4, true), 11.0);
        assert_eq!(Field::Top.step(10.0, false), 9.0);
        assert_eq!(Field::Turn.step(10.0, true), 45.0, "the next turn offered");
        assert_eq!(Field::Left.home(), Home::Source);
    }

    #[test]
    fn values_read_with_their_units_and_0_by_its_name() {
        assert_eq!(Field::Fps.text(60.0), "60 fps");
        assert_eq!(Field::Height.text(1080.0), "1080p");
        assert_eq!(Field::Height.text(0.0), strings::NATIVE);
        assert_eq!(Field::Bitrate.text(0.0), strings::AUTO);
        assert_eq!(Field::Bitrate.text(20_000.0), "20000 kbps");
        assert_eq!(Field::Keyframe.text(0.5), "0.5 s");
        assert_eq!(Field::Keyframe.text(2.0), "2 s");
        assert_eq!(Field::Codec.text(2.0), strings::AV1);
        assert_eq!(Field::Clean.text(30.0), "30 d");
        assert_eq!(Field::CleanSize.text(100.0), "100 GB");
        assert_eq!(Field::CleanSize.text(0.0), strings::OFF);
        assert_eq!(Field::OutputFps.text(0.0), strings::FROM_SYSTEM);
        assert_eq!(Field::Qp.text(23.0), "23");
    }

    #[test]
    fn typed_values_are_pulled_into_range_and_0_keeps_its_meaning() {
        assert_eq!(Field::Fps.parse("75"), Some(75.0));
        assert_eq!(Field::Fps.parse("999"), Some(360.0));
        assert_eq!(Field::Fps.parse("0"), Some(10.0), "a rate of 0 has no name");
        assert_eq!(Field::Bitrate.parse("0"), Some(0.0), "Auto");
        assert_eq!(Field::Bitrate.parse("12"), Some(1_000.0));
        assert_eq!(Field::Height.parse("1200"), Some(1200.0));
        assert_eq!(Field::Keyframe.parse("0.333"), Some(0.33));
        assert_eq!(Field::Keyframe.parse("40"), Some(10.0));
        assert_eq!(Field::Fps.parse(""), None);
        assert_eq!(Field::Fps.parse("."), None);
    }

    #[test]
    fn typing_takes_digits_replaces_a_fresh_value_and_backs_up() {
        let mut t = Typing::new(Field::Fps, 60.0);
        assert_eq!((t.text.as_str(), t.fresh), ("60", true));
        t.typed("7a5.");
        assert_eq!(
            t.text, "75",
            "letters and a point are ignored where no decimals"
        );
        assert_eq!(t.value(), Some(75.0));
        t.back();
        assert_eq!(t.text, "7");
        let mut k = Typing::new(Field::Keyframe, 1.0);
        k.back();
        assert!(k.text.is_empty(), "backspace on a fresh value clears it");
        k.typed("0.5.5");
        assert_eq!(k.text, "0.55");
        let mut long = Typing::new(Field::Bitrate, 0.0);
        long.typed("123456789");
        assert_eq!(long.text, "1234567");
    }

    #[test]
    fn arrows_walk_the_presets_and_a_typed_value_goes_to_its_neighbour() {
        assert_eq!(Field::Fps.step(60.0, true), 90.0);
        assert_eq!(Field::Fps.step(60.0, false), 50.0);
        assert_eq!(Field::Fps.step(240.0, true), 240.0, "stops at the end");
        assert_eq!(Field::Fps.step(75.0, true), 90.0);
        assert_eq!(Field::Fps.step(75.0, false), 60.0);
        assert_eq!(
            Field::Height.step(0.0, true),
            480.0,
            "Native, then the sizes"
        );
        assert_eq!(Field::Height.step(480.0, false), 0.0);
        assert_eq!(Field::Height.step(1200.0, true), 1440.0);
        let mut menu = Menu::new(Field::Codec, 1.0);
        assert_eq!(menu.at, 1);
        menu.walk(true);
        menu.walk(true);
        assert_eq!(menu.at, 2, "stops at the end");
    }

    #[test]
    fn a_field_sets_its_own_value_and_a_game_s_height_keeps_its_aspect() {
        let mut config = Config::default();
        let mut strip = Strip::default();
        let mut output = Output {
            width: 1280,
            height: 720,
            fps: 0,
        };
        for field in [
            Field::Fps,
            Field::Height,
            Field::Codec,
            Field::Bitrate,
            Field::Qp,
            Field::Keyframe,
            Field::AudioBitrate,
            Field::Clean,
            Field::CleanSize,
            Field::OutputFps,
            Field::OutputHeight,
            Field::Delay,
        ] {
            let last = *field.presets().last().expect("presets");
            field.set(&mut config, &mut output, &mut strip, last);
            assert_eq!(field.get(&config, &output, &strip), last, "{field:?}");
        }
        assert_eq!(strip.offset_ms, OFFSET_MAX_MS);
        assert_eq!(output.width, 0);
        assert_eq!(config.encode.codec, Codec::Av1);
    }
}
