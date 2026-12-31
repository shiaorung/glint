//! The user's settings file (`config.toml`). Every key has a default, so an empty file
//! is a valid config.
//!
//! Version history:
//! - v1: clip folder, master volume, reduced motion.
//! - v2: capture, encode, buffer, save lengths, hotkeys, game allow and ignore lists.
//!   New sections only; v1 keys are unchanged.
//! - v3: audio tracks, the raw webcam, the marker hotkey.
//!   New sections and keys only.
//! - v4: the overlay. A new section only.
//! - v5: the overlay's mini HUD and its hold-to-interact keys. New
//!   keys only.
//! - v6: storage, with the auto-clean of old clips. A new section only.
//! - v7: system, with the update check's switch. A new section only.
//! - v8: studio, with the live preview's rate and size. A new section only;
//!   its defaults are the old fixed preview (15 fps, 540 px high).
//! - v9: window, with the arrangement and the hidden panels. A new section
//!   only; the default is Floating (the Island now; still `floating` in
//!   files) with every panel shown.
//! - v10: the recorded height. A new key only.
//! - v11: the mixer: each source's mono, balance, sync offset and
//!   tracks. The migration routes each source as the clip held it before and adds
//!   track 1 with everything mixed: the game to tracks 1 and 2, the mic to 1 and 3,
//!   each listed app to 1 and its own next track while any is free. Studio's mixer
//!   is a panel that can be hidden (`mixer` in the window's hidden panels).
//! - v12: Studio's sources, one list.
//! - v13: desktop capture when no game runs. A new key only.
//! - v14: the next and previous scene hotkeys, off. New keys
//!   only.
//! - v15: the encoder's depth. New keys only.
//! - v16: the output's downscale filter. A new key only.
//! - v17: the output's color space and range. New keys only.
//! - v18: how the Island opens. A new key only.
//! - v25: the auto-clean as a switch, with an age and a size limit. On where days were kept, those days kept.
//! - v26: the overlay's orbit and Convergence, both on. New keys
//!   only.
//! - v27: how long the buffer is kept once capture stops, three
//!   minutes. A new key only.
//! - v28: the service's priority, Normal as before. A new key only.
//! - v29: the PC's sound with the desktop, off. A new key only.
//! - v30: whether the clip's picture has rounded corners, on. A new key only.
//! - v31: whether the camera is also a file of its own, on. A new key only.
//! - v32: a clip that goes on after its press, a length per game, each clip on the
//!   clipboard and the review after a game, all off; the screenshot hotkey; the look:
//!   the theme, light or dark, and the font. New keys only.

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

use crate::media::{Codec, Color, ColorRange, ColorSpace, RateControl};
use crate::schema::{Format, Migration, Schema, adds_only};
use crate::tokens;

/// All user settings.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Where clips are saved.
    pub clips: Clips,
    /// Sound cues.
    pub sound: Sound,
    /// Animation preferences.
    pub motion: Motion,
    /// What is captured and how.
    pub capture: Capture,
    /// Encoder settings. Profiles override these per game.
    pub encode: Encode,
    /// Replay buffer caps.
    pub buffer: Buffer,
    /// Clip lengths per hotkey.
    pub save: Save,
    /// Global hotkeys.
    pub hotkeys: Hotkeys,
    /// Game detection lists.
    pub games: Games,
    /// Audio tracks.
    pub audio: Audio,
    /// The raw camera file saved beside each clip.
    pub webcam: Webcam,
    /// The overlay.
    pub overlay: Overlay,
    /// Storage and clean-up.
    pub storage: Storage,
    /// The app itself.
    pub system: System,
    /// Studio.
    pub studio: Studio,
    /// The app window.
    pub window: Window,
    /// The theme and the font.
    pub look: Look,
    /// How the Clips library is arranged.
    pub library: Library,
}

impl Schema for Config {
    const NAME: &'static str = "config";
    const VERSION: u32 = 32;
    const FORMAT: Format = Format::Toml;
    const MIGRATIONS: &'static [Migration] = &[
        adds_only,  // v2: sections, every new key with a default
        adds_only,  // v3: sections and the marker hotkey
        adds_only,  // v4: the overlay section
        adds_only,  // v5: overlay keys
        adds_only,  // v6: the storage section, the auto-clean off
        adds_only,  // v7: the system section, the update check on
        adds_only,  // v8: the studio section, the preview as it was fixed before
        adds_only,  // v9: the window section: Floating, every panel shown
        adds_only,  // v10: the recorded height, 0: the game's own size
        v10_to_v11, // v11
        v11_to_v12, // v12
        adds_only,  // v13: desktop capture when no game runs, off
        adds_only,  // v14: the scene hotkeys, off
        adds_only,  // v15: the encoder's depth, as the encoder used before
        adds_only,  // v16: the downscale filter, bilinear as always drawn
        adds_only,  // v17: color space and range, Rec. 709 limited as always
        adds_only,  // v18: how the Island opens, a press
        adds_only,  // v19: the player's listening level, full
        adds_only,  // v20: when Studio's meters run, with focus as before
        adds_only,  // v21: when Studio's canvas runs, with focus
        adds_only,  // v22: which video encoder records, Glint's pick
        adds_only,  // v23: x264 as an encoder, a new value only
        adds_only,  // v24: the library's arrangement: by game, recent first, as always
        v24_to_v25, // v25
        adds_only,  // v26: the overlay's orbit and Convergence, on
        adds_only,  // v27: how long the buffer is kept once capture stops
        adds_only,  // v28: the service's priority, Normal as before
        adds_only,  // v29: the PC's sound with the desktop, off
        adds_only,  // v30: the clip's picture, rounded as before
        adds_only,  // v31: the camera's own file, written as before
        adds_only, // v32: after the press, by game, the clipboard, the review, off; the look as before
    ];

    fn example() -> Self {
        let mut config = Self::default();
        config.audio.apps.push(AppTrack {
            exe: "Discord.exe".into(),
            tracks: vec![1, 4],
            ..AppTrack::default()
        });
        config.audio.desktop = true;
        config.audio.mic.mono = true;
        config.audio.mic.offset_ms = 40;
        config.audio.game.balance = -0.25;
        config.overlay.hidden.push("dropped".into());
        config.overlay.interact = "Ctrl+Shift".into();
        config.window.hidden = vec![Panel::Sources];
        config.window.rounded = false;
        config.look = Look {
            theme: ThemeName::Ember,
            appearance: Appearance::Light,
            font: "Segoe UI".into(),
        };
        config.webcam.separate = false;
        config.save.after = true;
        config.save.per_game = true;
        config.save.copy = true;
        config.save.set_game("Game.exe", 60);
        config.system.review = true;
        config.encode.height = 1080;
        config.encode.encoder = EncoderChoice::X264;
        config.encode.preset = Preset::Quality;
        config.encode.profile = Profile::High;
        config.encode.lookahead = true;
        config.encode.filter = ScaleFilter::Lanczos;
        config.encode.color_space = ColorSpace::Srgb;
        config.encode.color_range = ColorRange::Full;
        config
    }
}

/// v11 routes each source as the clip held it before (a track of its own, in the
/// same order) and adds track 1 with everything mixed. The other new
/// strip keys take their defaults: stereo, centered, no offset.
fn v10_to_v11(doc: &mut Map<String, Value>) -> Result<(), String> {
    let Some(Value::Object(audio)) = doc.get_mut("audio") else {
        return Ok(());
    };
    let routes = |n: u8| Value::from(vec![1u8, n]);
    for (key, n) in [("game", 2u8), ("mic", 3u8)] {
        if let Some(Value::Object(track)) = audio.get_mut(key) {
            track.entry("tracks").or_insert_with(|| routes(n));
        }
    }
    if let Some(Value::Array(apps)) = audio.get_mut("apps") {
        for (i, app) in apps.iter_mut().enumerate() {
            if let Value::Object(app) = app {
                let own = u8::try_from(4 + i)
                    .ok()
                    .filter(|n| *n <= crate::mixer::TRACKS);
                app.entry("tracks")
                    .or_insert_with(|| own.map_or_else(|| Value::from(vec![1u8]), routes));
            }
        }
    }
    Ok(())
}

/// v12 makes Studio's layers, inspector and mixer one list of sources. It
/// is hidden where the layers and the mixer both were, and shown otherwise; a
/// sources value already there stays. A written section keeps the file's version,
/// so this may run again over its own result and must leave it as it is.
fn v11_to_v12(doc: &mut Map<String, Value>) -> Result<(), String> {
    let Some(Value::Object(window)) = doc.get_mut("window") else {
        return Ok(());
    };
    let Some(Value::Array(hidden)) = window.get_mut("hidden") else {
        return Ok(());
    };
    let has = |name: &str| hidden.iter().any(|v| v.as_str() == Some(name));
    let sources = has("sources") || (has("layers") && has("mixer"));
    *hidden = if sources {
        vec![Value::from("sources")]
    } else {
        Vec::new()
    };
    Ok(())
}

/// v25 turns the auto-clean into a switch with two limits: on where a
/// number of days was kept, with those days; off where none was, the days left to
/// their default for when it is turned on. No size limit either way. A section
/// written since keeps the file's older version, so one that has the switch is
/// left as it is.
fn v24_to_v25(doc: &mut Map<String, Value>) -> Result<(), String> {
    let Some(Value::Object(storage)) = doc.get_mut("storage") else {
        return Ok(());
    };
    if storage.contains_key("clean") {
        return Ok(());
    }
    let days = storage
        .get("clean_after_days")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    storage.insert("clean".into(), Value::Bool(days > 0));
    if days == 0 {
        storage.remove("clean_after_days");
    }
    Ok(())
}

/// The app itself. Starting with Windows is not kept here: the Run entry
/// in the registry is the one place that says it, so Task Manager's switch and
/// this one never disagree.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct System {
    /// Ask GitHub Releases, at most once a day, whether a newer Glint exists. The
    /// request carries no identifiers; builds without a releases address never ask.
    pub update_check: bool,
    /// How the service's work is scheduled against the game's, on the processor and
    /// the graphics card alike.
    pub priority: Priority,
    /// Opened after a game, the app shows the clips saved since it last was, one at a
    /// time.
    pub review: bool,
}

impl Default for System {
    fn default() -> Self {
        Self {
            update_check: true,
            priority: Priority::default(),
            review: false,
        }
    }
}

/// The service's priority on the processor and the graphics card: capture,
/// compositing, encoding and saving, and the encoder's own program where it runs
/// as one. Windows' own names; Realtime is not offered, since it can starve the
/// system itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Priority {
    /// As any app: the game and Glint share alike.
    #[default]
    Normal,
    /// Ahead of the game, so frames are captured and encoded on time when the game
    /// takes the whole machine.
    AboveNormal,
    /// Further ahead still.
    High,
}

impl Priority {
    /// Every priority, in the order offered.
    pub const ALL: [Priority; 3] = [Priority::Normal, Priority::AboveNormal, Priority::High];
}

/// How the app window lays out its panels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Arrangement {
    /// The content fills the window; glass panels float over it, sized to what they
    /// hold; the Island, a glass capsule at the top center, holds the places.
    /// Kept in files as `floating`, its name before the Island.
    #[default]
    #[serde(rename = "floating")]
    Island,
    /// An icon rail on the left; panels docked full height beside the content.
    Rail,
    /// A bar on top; panels docked under the content.
    Docks,
}

impl Arrangement {
    /// Every arrangement, in the order offered.
    pub const ALL: [Arrangement; 3] = [Arrangement::Island, Arrangement::Rail, Arrangement::Docks];
}

/// A panel that can be shown or hidden.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Panel {
    /// Studio's list of sources: the game chooser, each source's picture and sound.
    Sources,
}

impl Panel {
    /// Every panel, in the order offered.
    pub const ALL: [Panel; 1] = [Panel::Sources];
}

/// How the Island opens.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IslandOpens {
    /// A press opens it, to stay until a place is chosen, Escape or a press
    /// elsewhere.
    #[default]
    Click,
    /// The pointer resting on it opens it, and leaving it closes it.
    Hover,
}

impl IslandOpens {
    /// Every way, in the order offered.
    pub const ALL: [IslandOpens; 2] = [IslandOpens::Click, IslandOpens::Hover];
}

/// How Glint looks: its window, its overlay and the tray's menu.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    /// The theme: its colors.
    pub theme: ThemeName,
    /// Dark or light.
    pub appearance: Appearance,
    /// The font's family name; empty, or one this PC has not, is Glint's own.
    pub font: String,
}

/// A theme. Its colors are in the design tokens, dark and light.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum ThemeName {
    /// Navy and mint.
    #[default]
    Midnight,
    /// Teal and pale blue.
    Ice,
    /// Plum and lilac.
    Violet,
    /// Wine and petal.
    Rose,
    /// Charcoal and coral.
    Ember,
    /// Slate and silver.
    Graphite,
}

impl ThemeName {
    /// Every theme, in the order offered.
    pub const ALL: [ThemeName; 6] = [
        ThemeName::Midnight,
        ThemeName::Ice,
        ThemeName::Violet,
        ThemeName::Rose,
        ThemeName::Ember,
        ThemeName::Graphite,
    ];

    /// Its name in files.
    pub fn as_str(self) -> &'static str {
        match self {
            ThemeName::Midnight => "midnight",
            ThemeName::Ice => "ice",
            ThemeName::Violet => "violet",
            ThemeName::Rose => "rose",
            ThemeName::Ember => "ember",
            ThemeName::Graphite => "graphite",
        }
    }
}

/// Whether the window is dark or light.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Appearance {
    /// As Windows' apps are.
    #[default]
    System,
    /// Always dark.
    Dark,
    /// Always light.
    Light,
}

impl Appearance {
    /// Every choice, in the order offered.
    pub const ALL: [Appearance; 3] = [Appearance::System, Appearance::Dark, Appearance::Light];

    /// Dark or light, while Windows' apps are `windows`.
    pub fn theme(self, windows: tokens::Theme) -> tokens::Theme {
        match self {
            Appearance::System => windows,
            Appearance::Dark => tokens::Theme::Dark,
            Appearance::Light => tokens::Theme::Light,
        }
    }
}

/// The app window.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Window {
    /// How the panels are laid out.
    pub arrangement: Arrangement,
    /// Panels hidden.
    pub hidden: Vec<Panel>,
    /// How the Island opens.
    pub island: IslandOpens,
    /// Whether the open clip's picture has rounded corners.
    pub rounded: bool,
}

impl Default for Window {
    /// Studio opens on its stage, the canvas nearly filling the window, with its
    /// sources closed into their button.
    fn default() -> Self {
        Self {
            arrangement: Arrangement::default(),
            hidden: vec![Panel::Sources],
            island: IslandOpens::default(),
            rounded: true,
        }
    }
}

impl Window {
    /// Whether `panel` shows.
    pub fn shows(&self, panel: Panel) -> bool {
        !self.hidden.contains(&panel)
    }
}

/// When a part of Studio that costs work runs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Runs {
    /// Only while Glint's window has focus.
    #[default]
    Focused,
    /// With Glint in the background too, while its window is not minimized.
    Always,
}

impl Runs {
    /// Every choice, in the order offered.
    pub const ALL: [Runs; 2] = [Runs::Focused, Runs::Always];
}

/// Studio.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Studio {
    /// Live preview frames a second while Studio shows; 0 follows the output's rate.
    pub preview_fps: u32,
    /// The live preview's height, px (its width follows the picture); 0 is the
    /// output's own.
    pub preview_height: u32,
    /// When the mixer's meters run.
    pub meters: Runs,
    /// When the canvas's live preview runs; with focus only, it frosts over while
    /// Glint is away.
    pub canvas: Runs,
}

impl Default for Studio {
    fn default() -> Self {
        Self {
            preview_fps: 15,
            preview_height: 540,
            meters: Runs::Focused,
            canvas: Runs::Focused,
        }
    }
}

/// Storage: the clean-up of old clips. It only ever takes
/// unstarred clips, to the Recycle Bin; exports are never cleaned or counted.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Storage {
    /// Whether clips are cleaned up at all. Off by default: every clip is kept.
    pub clean: bool,
    /// While on, clips older than this many days go; 0: no age limit.
    pub clean_after_days: u32,
    /// While on, the oldest clips go while all of them, starred ones too, take more
    /// than this many GB (2^30 bytes); 0: no size limit. A clip whose time cannot be
    /// told, like a video put in the folder by hand, is never taken and never counted.
    pub clean_over_gb: u32,
}

impl Default for Storage {
    fn default() -> Self {
        Self {
            clean: false,
            clean_after_days: 90,
            clean_over_gb: 0,
        }
    }
}

impl Storage {
    /// The age limit in force, days; 0 when none (off, or no age set).
    pub fn days(&self) -> u32 {
        if self.clean { self.clean_after_days } else { 0 }
    }

    /// The size limit in force, bytes; 0 when none (off, or no size set).
    pub fn cap_bytes(&self) -> u64 {
        if self.clean {
            u64::from(self.clean_over_gb) << 30
        } else {
            0
        }
    }
}

/// A corner of the screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Corner {
    /// Top left.
    TopLeft,
    /// Top right.
    TopRight,
    /// Bottom left.
    BottomLeft,
    /// Bottom right.
    #[default]
    BottomRight,
}

/// The overlay: where and how events show. Cues play either way.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent switches on the overlay page, each kept in the file as it is set"
)]
pub struct Overlay {
    /// Shows events at all.
    pub enabled: bool,
    /// The corner of the game's monitor.
    pub corner: Corner,
    /// Size, times the default.
    pub size: f32,
    /// Seconds an event stays before it leaves.
    pub seconds: f32,
    /// Strength, 0.2 to 1.
    pub opacity: f32,
    /// Events not shown, by name (`glint_core::events::NAMES`).
    pub hidden: Vec<String>,
    /// The mini HUD while capturing: a recording light.
    pub hud: bool,
    /// Saved clips round an orbit in the corner, the newest in front;
    /// off, one card.
    pub orbit: bool,
    /// A save arrives as Convergence: two streaks of light meet in Glint's star,
    /// which unfolds into the clip. The orbit always does; off,
    /// the card opens like a drawer.
    pub convergence: bool,
    /// Keys that, held, let the overlay take clicks: modifiers alone, like
    /// `Ctrl+Shift`, or a hotkey, like `Ctrl+Shift+I`. Empty: it never does.
    pub interact: String,
}

impl Default for Overlay {
    fn default() -> Self {
        Self {
            enabled: true,
            corner: Corner::BottomRight,
            size: 1.0,
            seconds: 2.5,
            opacity: 1.0,
            hidden: Vec::new(),
            hud: false,
            orbit: true,
            convergence: true,
            interact: String::new(),
        }
    }
}

impl Overlay {
    /// Whether the event called `name` shows.
    pub fn shows(&self, name: &str) -> bool {
        self.enabled && !self.hidden.iter().any(|h| h.eq_ignore_ascii_case(name))
    }

    /// The keys that make the overlay take clicks while held, if set and readable:
    /// modifiers alone, or a hotkey.
    pub fn interact_keys(&self) -> Option<crate::hotkey::Hold> {
        crate::hotkey::Hold::parse(&self.interact)
    }
}

impl Config {
    /// The save lengths as clipped: each as chosen, cut to the buffer. The choices
    /// stay in `save`, so shortening the buffer and lengthening it again gives them
    /// back.
    pub fn saves(&self) -> Save {
        let most = self.buffer.seconds;
        Save {
            seconds: self.save.seconds.min(most),
            secondary_seconds: self.save.secondary_seconds.min(most),
            ..self.save.clone()
        }
    }

    /// The save hotkey's length over the game `exe`: its own where games have theirs,
    /// cut to the buffer.
    pub fn save_seconds(&self, exe: &str) -> u32 {
        let own = self.save.per_game.then(|| self.save.game(exe)).flatten();
        own.unwrap_or(self.save.seconds).min(self.buffer.seconds)
    }

    /// The config with every number pulled into a range the service can run with, so
    /// a hand-edited value can slow clipping down but never stop it.
    pub fn sanitized(mut self) -> Self {
        let e = &mut self.encode;
        e.fps = e.fps.clamp(limits::FPS.0, limits::FPS.1);
        e.qp = e.qp.min(limits::QP_MAX);
        e.quality = e.quality.clamp(limits::QUALITY.0, limits::QUALITY.1);
        e.bitrate_kbps = unset_or_in(e.bitrate_kbps, limits::KBPS);
        e.max_bitrate_kbps = unset_or_in(e.max_bitrate_kbps, limits::KBPS);
        e.height = unset_or_in(e.height, limits::HEIGHT);
        e.keyframe_seconds = if e.keyframe_seconds.is_finite() {
            e.keyframe_seconds
                .clamp(limits::KEYFRAME_S.0, limits::KEYFRAME_S.1)
        } else {
            Encode::default().keyframe_seconds
        };
        let b = &mut self.buffer;
        b.seconds = b.seconds.clamp(limits::BUFFER_S.0, limits::BUFFER_S.1);
        b.max_mb = b.max_mb.clamp(limits::BUFFER_MB.0, limits::BUFFER_MB.1);
        b.keep_seconds = b.keep_seconds.clamp(limits::KEEP_S.0, limits::KEEP_S.1);
        // A save longer than the buffer is kept as chosen: `saves` cuts it where it
        // is used, so a longer buffer gives it back.
        let s = &mut self.save;
        s.seconds = s.seconds.clamp(1, limits::BUFFER_S.1);
        s.secondary_seconds = s.secondary_seconds.clamp(1, limits::BUFFER_S.1);
        s.after_seconds = s.after_seconds.clamp(limits::AFTER_S.0, limits::AFTER_S.1);
        for game in &mut s.games {
            game.seconds = game.seconds.clamp(1, limits::BUFFER_S.1);
        }
        let a = &mut self.audio;
        a.bitrate_kbps = limits::AAC_KBPS
            .iter()
            .copied()
            .min_by_key(|k| k.abs_diff(a.bitrate_kbps))
            .unwrap_or(160);
        let gain = |g: f32| finite_in(g, (0.0, limits::GAIN_MAX), 1.0);
        a.game.gain = gain(a.game.gain);
        a.mic.gain = gain(a.mic.gain);
        for app in &mut a.apps {
            app.gain = gain(app.gain);
        }
        let strip = a.game.strip();
        a.game.set_strip(&strip);
        let strip = a.mic.strip();
        a.mic.set_strip(&strip);
        for app in &mut a.apps {
            let strip = app.strip();
            app.set_strip(&strip);
        }
        let w = &mut self.webcam;
        w.width = w.width.clamp(limits::WEBCAM_SIZE.0, limits::WEBCAM_SIZE.1) & !1;
        w.height = w.height.clamp(limits::WEBCAM_SIZE.0, limits::WEBCAM_SIZE.1) & !1;
        w.fps = w.fps.clamp(limits::WEBCAM_FPS.0, limits::WEBCAM_FPS.1);
        let o = &mut self.overlay;
        o.size = finite_in(o.size, limits::OVERLAY_SIZE, 1.0);
        o.seconds = finite_in(o.seconds, limits::OVERLAY_SECONDS, 2.5);
        o.opacity = finite_in(o.opacity, limits::OVERLAY_OPACITY, 1.0);
        self.storage.clean_after_days = self.storage.clean_after_days.min(limits::CLEAN_DAYS_MAX);
        self.storage.clean_over_gb = self.storage.clean_over_gb.min(limits::CLEAN_GB_MAX);
        let st = &mut self.studio;
        st.preview_fps = unset_or_in(st.preview_fps, limits::PREVIEW_FPS);
        st.preview_height = unset_or_in(st.preview_height, limits::PREVIEW_HEIGHT);
        self
    }

    /// The tracks to record, in file order: game, mic, then each listed app.
    pub fn tracks(&self) -> impl Iterator<Item = (TrackRole, Option<&str>, f32)> {
        let a = &self.audio;
        let level = |gain: f32, muted: bool| if muted { 0.0 } else { gain };
        let game =
            a.game
                .enabled
                .then_some((TrackRole::Game, None, level(a.game.gain, a.game.muted)));
        let mic = a
            .mic
            .enabled
            .then_some((TrackRole::Mic, None, level(a.mic.gain, a.mic.muted)));
        let apps = a
            .apps
            .iter()
            .filter(|app| !app.exe.trim().is_empty())
            .map(move |app| {
                (
                    TrackRole::App,
                    Some(app.exe.as_str()),
                    level(app.gain, app.muted),
                )
            });
        game.into_iter().chain(mic).chain(apps)
    }
}

/// `v` in `lo..=hi`, or 0 (automatic, or following something else) as it is.
fn unset_or_in(v: u32, (lo, hi): (u32, u32)) -> u32 {
    if v == 0 { 0 } else { v.clamp(lo, hi) }
}

/// `v` in `lo..=hi`, or `fallback` when it is not a number.
pub(crate) fn finite_in(v: f32, (lo, hi): (f32, f32), fallback: f32) -> f32 {
    if v.is_finite() {
        v.clamp(lo, hi)
    } else {
        fallback
    }
}

/// Ranges [`Config::sanitized`] enforces.
pub mod limits {
    /// Frames per second.
    pub const FPS: (u32, u32) = (10, 360);
    /// The recorded height, px, when one is set.
    pub const HEIGHT: (u32, u32) = (144, 4320);
    /// Highest quantizer for CQP.
    pub const QP_MAX: u8 = 51;
    /// QVBR's quality level.
    pub const QUALITY: (u8, u8) = (1, 51);
    /// Bitrate, kbit/s, when not automatic.
    pub const KBPS: (u32, u32) = (1_000, 200_000);
    /// Keyframe interval, seconds.
    pub const KEYFRAME_S: (f64, f64) = (0.25, 10.0);
    /// Buffer length, seconds.
    pub const BUFFER_S: (u32, u32) = (5, 1800);
    /// How long a clip goes on after its press, seconds.
    pub const AFTER_S: (u32, u32) = (1, 60);
    /// Buffer memory, MB.
    pub const BUFFER_MB: (u32, u32) = (64, 16_384);
    /// How long the buffer is kept once capture stops, seconds.
    pub const KEEP_S: (u32, u32) = (60, 3600);
    /// AAC bitrates per track the Windows encoder offers, kbit/s.
    pub const AAC_KBPS: [u32; 4] = [96, 128, 160, 192];
    /// Highest track gain: +12 dB.
    pub const GAIN_MAX: f32 = 4.0;
    /// Webcam width and height, pixels.
    pub const WEBCAM_SIZE: (u32, u32) = (160, 3840);
    /// Webcam frames per second.
    pub const WEBCAM_FPS: (u32, u32) = (5, 120);
    /// Overlay size, times the default.
    pub const OVERLAY_SIZE: (f32, f32) = (0.5, 2.0);
    /// Seconds an overlay event stays.
    pub const OVERLAY_SECONDS: (f32, f32) = (1.0, 10.0);
    /// Overlay strength.
    pub const OVERLAY_OPACITY: (f32, f32) = (0.2, 1.0);
    /// Longest auto-clean age, days (ten years).
    pub const CLEAN_DAYS_MAX: u32 = 3650;
    /// Largest clean-up size limit, GB (a petabyte).
    pub const CLEAN_GB_MAX: u32 = 1_048_576;
    /// Studio's live preview, frames a second, when not following the output.
    pub const PREVIEW_FPS: (u32, u32) = (1, 360);
    /// Studio's live preview height, px, when not the output's own.
    pub const PREVIEW_HEIGHT: (u32, u32) = (144, 4320);
}

/// How the Clips library is arranged: kept across launches. The
/// default is the order the library always had: a section per game, the game with
/// the newest clip first, newest clips first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Library {
    /// A section per game; off, one grid in the clips' order.
    pub by_game: bool,
    /// The order of the games' sections.
    pub games: GameOrder,
    /// The order of clips in a section, or in the whole grid.
    pub clips: ClipOrder,
}

impl Default for Library {
    fn default() -> Self {
        Self {
            by_game: true,
            games: GameOrder::default(),
            clips: ClipOrder::default(),
        }
    }
}

/// The order of the library's game sections.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GameOrder {
    /// The game with the most recent capture first.
    #[default]
    Recent,
    /// By name, A to Z.
    AToZ,
    /// By name, Z to A.
    ZToA,
    /// The game with the most clips first.
    MostClips,
    /// The game with the fewest clips first.
    LeastClips,
}

/// The order of clips in a section, or in the whole grid.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClipOrder {
    /// The newest capture first.
    #[default]
    Newest,
    /// The oldest capture first.
    Oldest,
    /// The clip opened most recently first; clips never opened after them.
    Viewed,
    /// The longest first.
    Longest,
    /// The shortest first.
    Shortest,
}

/// Clip storage.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Clips {
    /// Root folder for clips. Empty means the default, `Videos\Glint`.
    pub folder: String,
}

/// Sound cues: one master volume, each event on or off.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sound {
    /// Master volume for every cue.
    pub master_volume: Volume,
    /// How loud a clip is heard in the player and the editor, as the place along
    /// its slider: the gain is its square. Only what is heard: never a
    /// clip's own sound, its edits or an export.
    pub listen: Volume,
}

impl Default for Sound {
    fn default() -> Self {
        Self {
            master_volume: Volume::new(0.5),
            listen: Volume::new(1.0),
        }
    }
}

/// A linear gain from 0 (silent) to 1 (full). Out-of-range values are clamped on
/// load, so a typo can never make a cue clip.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(transparent)]
pub struct Volume(f32);

impl Volume {
    /// Clamps `value` into `0.0..=1.0`. Not-a-number becomes silence.
    pub fn new(value: f32) -> Self {
        if value.is_nan() {
            Self(0.0)
        } else {
            Self(value.clamp(0.0, 1.0))
        }
    }

    /// The gain.
    pub fn get(self) -> f32 {
        self.0
    }
}

impl<'de> Deserialize<'de> for Volume {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        f32::deserialize(deserializer).map(Volume::new)
    }
}

/// Animation preferences: Windows' "animation effects" setting is honored.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Motion {
    /// Whether to replace travel and overshoot with short fades.
    pub reduced: ReducedMotion,
}

/// Reduced-motion choice.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReducedMotion {
    /// Follow the Windows animation-effects setting.
    #[default]
    System,
    /// Always reduce.
    Always,
    /// Never reduce.
    Never,
}

/// Capture settings.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Capture {
    /// Capture the game's window, or the whole monitor it is on.
    pub mode: CaptureMode,
    /// Include the mouse cursor.
    pub cursor: bool,
    /// When no game runs, capture the main display, so the desktop can be clipped
    /// too. Off: nothing is captured without a game.
    pub desktop: bool,
}

impl Default for Capture {
    fn default() -> Self {
        Self {
            mode: CaptureMode::Window,
            cursor: true,
            desktop: false,
        }
    }
}

/// What Windows Graphics Capture records.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CaptureMode {
    /// Only the game's window: notifications and other windows stay out.
    #[default]
    Window,
    /// The monitor showing the game.
    Monitor,
}

/// Whether the encoder can read ahead (AMF's pre-analysis), which look-ahead and
/// QVBR need. AMF refuses both on BGRA frames and takes them on NV12;
/// Glint feeds it NV12, and every codec took both on an RX 9070 XT.
/// Turned off, neither is offered or asked for, and a config that holds them keeps
/// them. An encoder fed BGRA after all refuses them and opens without.
pub const PRE_ANALYSIS: bool = true;

/// Which video encoder records. One the machine lacks, or one
/// that will not open, gives way to Glint's own order: [`EncoderChoice::ORDER`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EncoderChoice {
    /// Glint's pick: the first of [`EncoderChoice::ORDER`] that opens.
    #[default]
    Auto,
    /// AMD's hardware encoder: AMF, else through Media Foundation.
    Amd,
    /// NVIDIA's NVENC, through Media Foundation.
    Nvidia,
    /// Intel's Quick Sync, through Media Foundation.
    Intel,
    /// Windows' software H.264 encoder: any machine, on the processor.
    Software,
    /// x264, on the processor, from the x264 or ffmpeg the user installed: Glint
    /// ships none. Never Glint's own pick.
    X264,
}

impl EncoderChoice {
    /// Every choice, as offered.
    pub const ALL: [EncoderChoice; 6] = [
        EncoderChoice::Auto,
        EncoderChoice::Amd,
        EncoderChoice::Nvidia,
        EncoderChoice::Intel,
        EncoderChoice::Software,
        EncoderChoice::X264,
    ];

    /// Glint's own order: the GPUs' encoders, AMD's first as it always was, then
    /// the processor. x264 is not in it: it runs only when chosen.
    pub const ORDER: [EncoderChoice; 4] = [
        EncoderChoice::Amd,
        EncoderChoice::Nvidia,
        EncoderChoice::Intel,
        EncoderChoice::Software,
    ];

    /// The GPU maker's PCI vendor, as Windows names it on its encoders.
    pub fn vendor(self) -> Option<&'static str> {
        match self {
            EncoderChoice::Amd => Some("VEN_1002"),
            EncoderChoice::Nvidia => Some("VEN_10DE"),
            EncoderChoice::Intel => Some("VEN_8086"),
            EncoderChoice::Auto | EncoderChoice::Software | EncoderChoice::X264 => None,
        }
    }

    /// The hardware choice for a PCI vendor Windows names, if Glint knows it.
    pub fn of_vendor(vendor: &str) -> Option<Self> {
        Self::ORDER
            .into_iter()
            .find(|c| c.vendor().is_some_and(|v| v.eq_ignore_ascii_case(vendor)))
    }
}

/// How hard the encoder works on each frame: OBS's preset.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Preset {
    /// Fastest, lowest quality for the bitrate.
    Speed,
    /// What Glint always used.
    #[default]
    Balanced,
    /// Slower, better.
    Quality,
    /// Slowest, best; newer encoders only.
    HighQuality,
}

impl Preset {
    /// Every preset, fastest first.
    pub const ALL: [Preset; 4] = [
        Preset::Speed,
        Preset::Balanced,
        Preset::Quality,
        Preset::HighQuality,
    ];
}

/// The H.264 profile. HEVC and AV1 have one 8-bit profile each.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Profile {
    /// For the oldest decoders: no B-frames, no CABAC.
    Baseline,
    /// The encoder's default, what Glint always used.
    #[default]
    Main,
    /// The best H.264 offers; every current decoder plays it.
    High,
}

impl Profile {
    /// Every profile, simplest first.
    pub const ALL: [Profile; 3] = [Profile::Baseline, Profile::Main, Profile::High];
}

/// How a picture drawn at another size than its own is resampled:
/// OBS's downscale filter. The game into a smaller output above all; every other
/// scaled source too.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScaleFilter {
    /// Four pixels blended: fastest, soft, and it shimmers past half size. What
    /// the compositor always drew with.
    #[default]
    Bilinear,
    /// Catmull-Rom over the pixels the output pixel covers: sharper.
    Bicubic,
    /// Lanczos, three lobes: sharpest, the most work.
    Lanczos,
    /// Each output pixel the average of the area it covers: no shimmer, a little
    /// soft.
    Area,
}

impl ScaleFilter {
    /// Every filter, fastest first.
    pub const ALL: [ScaleFilter; 4] = [
        ScaleFilter::Bilinear,
        ScaleFilter::Bicubic,
        ScaleFilter::Lanczos,
        ScaleFilter::Area,
    ];
}

/// Encoder settings. B-frames are always off: the buffer, the muxer
/// and the editor take packets in the order they are shown.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Encode {
    /// Which encoder records.
    pub encoder: EncoderChoice,
    /// Codec.
    pub codec: Codec,
    /// Rate control.
    pub rate_control: RateControl,
    /// Target bitrate in kbit/s for CBR, VBR and QVBR's ceiling. 0 picks one from
    /// size and frame rate.
    pub bitrate_kbps: u32,
    /// The highest bitrate VBR and QVBR may reach, kbit/s; 0 is 1.5 times the
    /// target. Never below the target.
    pub max_bitrate_kbps: u32,
    /// Quantizer for CQP, 0 to 51.
    pub qp: u8,
    /// QVBR's quality level, 1 to 51, on the encoder's own scale.
    pub quality: u8,
    /// How hard the encoder works on each frame.
    pub preset: Preset,
    /// The H.264 profile; HEVC and AV1 ignore it.
    pub profile: Profile,
    /// Look-ahead: the encoder reads ahead to spend bits where they show (AMF's
    /// pre-analysis). VBR and QVBR only.
    pub lookahead: bool,
    /// Psycho-visual tuning: fewer bits where the eye misses them (AMF's adaptive
    /// quantization). Not with CQP.
    pub psycho_visual: bool,
    /// Frames per second, capped at the display refresh rate.
    pub fps: u32,
    /// The height recorded at, keeping the main display's aspect; 0 keeps
    /// the display's own size, which every game is fitted into. A game's
    /// profile may set its own.
    pub height: u32,
    /// How sources drawn smaller or larger than themselves are resampled.
    pub filter: ScaleFilter,
    /// The transfer function the stream declares.
    pub color_space: ColorSpace,
    /// The code values the stream uses.
    pub color_range: ColorRange,
    /// Seconds between keyframes. Clips start on a keyframe, so this is also how
    /// much longer than requested a clip can be.
    pub keyframe_seconds: f64,
}

impl Default for Encode {
    fn default() -> Self {
        Self {
            encoder: EncoderChoice::Auto,
            // H.264 plays on every Windows PC and in nearly every app a clip is sent
            // to. Windows plays HEVC only with the Store's HEVC extension.
            codec: Codec::H264,
            rate_control: RateControl::Cbr,
            bitrate_kbps: 0,
            max_bitrate_kbps: 0,
            qp: 23,
            quality: 23,
            preset: Preset::Balanced,
            profile: Profile::Main,
            lookahead: false,
            psycho_visual: true,
            fps: 60,
            height: 0,
            filter: ScaleFilter::Bilinear,
            color_space: ColorSpace::Rec709,
            color_range: ColorRange::Limited,
            keyframe_seconds: 1.0,
        }
    }
}

impl Encode {
    /// Frames per GOP at `fps`.
    pub fn gop_frames(&self, fps: u32) -> u32 {
        ((f64::from(fps) * self.keyframe_seconds).round() as u32).max(1)
    }

    /// The bitrate to use for a `width` by `height` stream at `fps`, in bit/s. An
    /// explicit setting wins; otherwise bits per pixel per frame by codec, tuned so
    /// HEVC at 1440p60 lands at the 20 Mbit/s measured on AMD's encoder.
    pub fn bitrate(&self, width: u32, height: u32, fps: u32) -> u64 {
        if self.bitrate_kbps > 0 {
            return u64::from(self.bitrate_kbps) * 1000;
        }
        let bits_per_pixel = match self.codec {
            Codec::H264 => 0.135,
            Codec::Hevc => 0.09,
            Codec::Av1 => 0.075,
        };
        let pixels_per_second = f64::from(width) * f64::from(height) * f64::from(fps);
        let auto = (pixels_per_second * bits_per_pixel).round() as u64;
        auto.clamp(
            u64::from(limits::KBPS.0) * 1000,
            u64::from(limits::KBPS.1) * 1000,
        )
    }

    /// The stream's color.
    pub fn color(&self) -> Color {
        Color {
            space: self.color_space,
            range: self.color_range,
        }
    }

    /// The rate control the encoder is asked for: the one set, but VBR for QVBR
    /// while the encoder cannot read ahead ([`PRE_ANALYSIS`]).
    pub fn rate(&self) -> RateControl {
        match self.rate_control {
            RateControl::Qvbr if !PRE_ANALYSIS => RateControl::Vbr,
            other
            @ (RateControl::Cbr | RateControl::Vbr | RateControl::Cqp | RateControl::Qvbr) => other,
        }
    }

    /// Whether the encoder is asked to read ahead: look-ahead on, under VBR or
    /// QVBR, where it can ([`PRE_ANALYSIS`]).
    pub fn reads_ahead(&self) -> bool {
        PRE_ANALYSIS
            && self.lookahead
            && matches!(self.rate(), RateControl::Vbr | RateControl::Qvbr)
    }

    /// The highest bitrate for a stream whose target is `target` bit/s: VBR and
    /// QVBR reach the max bitrate (1.5 times the target when it is 0, never below
    /// the target); CBR and CQP stay at the target.
    pub fn peak(&self, target: u64) -> u64 {
        match self.rate() {
            RateControl::Vbr | RateControl::Qvbr if self.max_bitrate_kbps > 0 => {
                (u64::from(self.max_bitrate_kbps) * 1000).max(target)
            }
            RateControl::Vbr | RateControl::Qvbr => target.saturating_mul(3) / 2,
            RateControl::Cbr | RateControl::Cqp => target,
        }
    }
}

/// Replay buffer caps.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Buffer {
    /// Seconds of history to keep.
    pub seconds: u32,
    /// Memory cap in MB. Wins over `seconds` when both cannot be met.
    pub max_mb: u32,
    /// Seconds the buffer stays saveable once capture stops, before it is let go.
    pub keep_seconds: u32,
}

impl Default for Buffer {
    fn default() -> Self {
        Self {
            seconds: 120,
            max_mb: 1024,
            keep_seconds: 180,
        }
    }
}

/// Clip lengths.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Save {
    /// Seconds saved by the primary hotkey.
    pub seconds: u32,
    /// Seconds saved by the secondary hotkey.
    pub secondary_seconds: u32,
    /// A clip goes on after its press, and is saved then.
    pub after: bool,
    /// For how long, seconds.
    pub after_seconds: u32,
    /// The primary hotkey saves each game's own length.
    pub per_game: bool,
    /// Each clip saved is put on the clipboard.
    pub copy: bool,
    /// The games with a length of their own.
    pub games: Vec<GameLength>,
}

/// The length the primary hotkey saves of one game.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GameLength {
    /// The game's executable file name.
    pub exe: String,
    /// Seconds saved.
    pub seconds: u32,
}

impl Save {
    /// The length chosen for the game `exe` (names compare without case), if it has one.
    pub fn game(&self, exe: &str) -> Option<u32> {
        let own = self.games.iter().find(|g| g.exe.eq_ignore_ascii_case(exe));
        own.map(|g| g.seconds)
    }

    /// Gives the game `exe` a length of its own.
    pub fn set_game(&mut self, exe: &str, seconds: u32) {
        self.games.retain(|g| !g.exe.eq_ignore_ascii_case(exe));
        self.games.push(GameLength {
            exe: exe.to_owned(),
            seconds,
        });
    }
}

impl Default for Save {
    fn default() -> Self {
        Self {
            seconds: 30,
            secondary_seconds: 120,
            after: false,
            after_seconds: 10,
            per_game: false,
            copy: false,
            games: Vec::new(),
        }
    }
}

/// Global hotkeys, like `Alt+F10`. Empty disables one. See `crate::hotkey` for the
/// syntax; an unreadable one is reported and skipped, never fatal.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hotkeys {
    /// Save the primary length.
    pub save: String,
    /// Save the secondary length.
    pub save_secondary: String,
    /// Save a picture of the game.
    pub screenshot: String,
    /// Capture the focused window instead.
    pub retarget: String,
    /// Drop a marker at this moment; saved clips list the markers they cover.
    pub marker: String,
    /// Show the game's next scene, round to the first after the last. Off
    /// until set: a global hotkey is taken from every game.
    pub next_scene: String,
    /// Show the game's previous scene, round to the last before the first.
    pub previous_scene: String,
}

impl Default for Hotkeys {
    fn default() -> Self {
        Self {
            save: "Alt+F10".to_owned(),
            save_secondary: "Alt+Shift+F10".to_owned(),
            screenshot: "Alt+F8".to_owned(),
            retarget: "Alt+F11".to_owned(),
            marker: "Alt+F9".to_owned(),
            next_scene: String::new(),
            previous_scene: String::new(),
        }
    }
}

/// What an audio track records.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TrackRole {
    /// The captured game's own sound: its process and every process it started.
    Game,
    /// The microphone.
    Mic,
    /// Another app, like Discord.
    App,
    /// Several sources mixed: by default a clip's first track.
    Mix,
}

/// The sources recorded and the shared mixer: each
/// source's strip, and the clip's tracks it is in.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Audio {
    /// AAC bitrate per track, kbit/s: 96, 128, 160 or 192.
    pub bitrate_kbps: u32,
    /// The game's sound.
    pub game: Track,
    /// The microphone.
    pub mic: Mic,
    /// Other apps, each its own track, by executable name.
    pub apps: Vec<AppTrack>,
    /// With no game running, everything the PC plays, in the game's place.
    pub desktop: bool,
}

impl Default for Audio {
    fn default() -> Self {
        Self {
            bitrate_kbps: 160,
            game: Track::default(),
            mic: Mic::default(),
            apps: Vec::new(),
            desktop: false,
        }
    }
}

/// The game's sound: recorded or not, and its strip.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Track {
    /// Recorded at all.
    pub enabled: bool,
    /// Linear gain, 0 to 4.
    pub gain: f32,
    /// Recorded silent; the track stays in the clip.
    pub muted: bool,
    /// Both channels carry their average.
    pub mono: bool,
    /// -1 (left only) to 1 (right only).
    pub balance: f32,
    /// Held back behind the other sources, ms.
    pub offset_ms: u32,
    /// The clip's tracks it is in, 1 to 6.
    pub tracks: Vec<u8>,
}

impl Default for Track {
    fn default() -> Self {
        Self {
            enabled: true,
            gain: 1.0,
            muted: false,
            mono: false,
            balance: 0.0,
            offset_ms: 0,
            tracks: vec![1, 2],
        }
    }
}

/// The strip fields every source carries, as one [`Strip`](crate::mixer::Strip).
macro_rules! strip_fields {
    ($t:ty) => {
        impl $t {
            /// Its strip in the shared mixer.
            pub fn strip(&self) -> crate::mixer::Strip {
                crate::mixer::Strip {
                    gain: self.gain,
                    muted: self.muted,
                    mono: self.mono,
                    balance: self.balance,
                    offset_ms: self.offset_ms,
                    tracks: self.tracks.clone(),
                }
                .sanitized()
            }

            /// Sets its strip in the shared mixer.
            pub fn set_strip(&mut self, strip: &crate::mixer::Strip) {
                let s = strip.sanitized();
                self.gain = s.gain;
                self.muted = s.muted;
                self.mono = s.mono;
                self.balance = s.balance;
                self.offset_ms = s.offset_ms;
                self.tracks = s.tracks;
            }
        }
    };
}

strip_fields!(Track);
strip_fields!(Mic);
strip_fields!(AppTrack);

/// The microphone track.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mic {
    /// Recorded at all.
    pub enabled: bool,
    /// Linear gain, 0 to 4.
    pub gain: f32,
    /// Recorded silent; the track stays in the clip.
    pub muted: bool,
    /// Both channels carry their average: a mic that speaks on one side only.
    pub mono: bool,
    /// -1 (left only) to 1 (right only).
    pub balance: f32,
    /// Held back behind the other sources, ms.
    pub offset_ms: u32,
    /// The clip's tracks it is in, 1 to 6.
    pub tracks: Vec<u8>,
    /// Input device, by the name Windows gives it (an id also works); empty uses
    /// the Windows default input.
    pub device: String,
}

impl Default for Mic {
    fn default() -> Self {
        Self {
            enabled: true,
            gain: 1.0,
            muted: false,
            mono: false,
            balance: 0.0,
            offset_ms: 0,
            tracks: vec![1, 3],
            device: String::new(),
        }
    }
}

/// An app recorded, like Discord.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppTrack {
    /// Executable name, like `Discord.exe`, case-insensitive.
    pub exe: String,
    /// Linear gain, 0 to 4.
    pub gain: f32,
    /// Recorded silent; the track stays in the clip.
    pub muted: bool,
    /// Both channels carry their average.
    pub mono: bool,
    /// -1 (left only) to 1 (right only).
    pub balance: f32,
    /// Held back behind the other sources, ms.
    pub offset_ms: u32,
    /// The clip's tracks it is in, 1 to 6. A newly listed app gets track 1 and a
    /// free one of its own ([`crate::mixer::free_track`]).
    pub tracks: Vec<u8>,
}

impl Default for AppTrack {
    fn default() -> Self {
        Self {
            exe: String::new(),
            gain: 1.0,
            muted: false,
            mono: false,
            balance: 0.0,
            offset_ms: 0,
            tracks: vec![1],
        }
    }
}

/// The camera, in the clip and as a file of its own. Off until turned on: the camera light should mean
/// the user asked for it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Webcam {
    /// The camera is on while a game is captured.
    pub enabled: bool,
    /// Each clip also has the camera's whole picture as a video beside it.
    pub separate: bool,
    /// Camera id; empty uses the first camera.
    pub device: String,
    /// Width, pixels.
    pub width: u32,
    /// Height, pixels.
    pub height: u32,
    /// Frames per second.
    pub fps: u32,
}

impl Default for Webcam {
    fn default() -> Self {
        Self {
            enabled: false,
            separate: true,
            device: String::new(),
            width: 1280,
            height: 720,
            fps: 30,
        }
    }
}

/// Which of the cameras `names` (in Windows' order) `wanted` means: the one so named,
/// without case; else the first whose name holds it; the first when it is empty.
/// The webcam and device sources open cameras by this rule.
pub fn pick_camera(wanted: &str, names: &[String]) -> Option<usize> {
    let wanted = wanted.trim().to_lowercase();
    if wanted.is_empty() {
        return (!names.is_empty()).then_some(0);
    }
    names
        .iter()
        .position(|n| n.to_lowercase() == wanted)
        .or_else(|| {
            names
                .iter()
                .position(|n| n.to_lowercase().contains(&wanted))
        })
}

/// Game detection lists, by executable file name, case-insensitive.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Games {
    /// Always armed when focused, windowed or not.
    pub allow: Vec<String>,
    /// Never armed automatically, added to the built-in list of browsers and launchers.
    pub ignore: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::Panel;
    use super::{Config, Encode, ReducedMotion, Storage, TrackRole, Volume, pick_camera};
    use crate::media::Codec;
    use crate::schema::{Schema, load, to_text};

    #[test]
    fn a_chosen_appearance_goes_over_windows_own() {
        use super::Appearance;
        use crate::tokens::Theme::{Dark, Light};
        let worn = |windows| Appearance::ALL.map(|a| a.theme(windows));
        assert_eq!(worn(Dark), [Dark, Dark, Light]);
        assert_eq!(worn(Light), [Light, Dark, Light]);
    }

    #[test]
    #[ignore = "prints the fixture"]
    fn dump_fixture() {
        print!("{}", to_text(&Config::example()).expect("writes"));
    }

    #[test]
    fn a_v10_config_keeps_each_source_on_its_own_track_and_mixes_all_on_track_one() {
        let v10 = "version = 10
[audio]
[[audio.apps]]
exe = \"Discord.exe\"
                   [[audio.apps]]
exe = \"Spotify.exe\"
[[audio.apps]]
exe = \"A.exe\"
                   [[audio.apps]]
exe = \"B.exe\"
";
        let loaded = load::<Config>(v10).expect("migrates");
        let a = &loaded.value.audio;
        assert_eq!(a.game.tracks, [1, 2]);
        assert_eq!(a.mic.tracks, [1, 3]);
        let apps: Vec<&[u8]> = a.apps.iter().map(|app| app.tracks.as_slice()).collect();
        assert_eq!(apps, [&[1, 4][..], &[1, 5], &[1, 6], &[1]]);
        assert!(!a.mic.mono && a.mic.balance == 0.0 && a.mic.offset_ms == 0);
        assert!(loaded.unknown_keys.is_empty(), "{:?}", loaded.unknown_keys);
    }

    #[test]
    fn a_v11_config_hides_the_sources_only_where_its_layers_and_mixer_both_were() {
        let hidden = |list: &str| {
            let text = format!("version = 11\n[window]\nhidden = [{list}]\n");
            load::<Config>(&text).expect("migrates").value.window.hidden
        };
        assert_eq!(hidden(""), []);
        assert_eq!(hidden("\"inspector\""), []);
        assert_eq!(hidden("\"layers\", \"inspector\""), []);
        assert_eq!(hidden("\"mixer\""), []);
        assert_eq!(hidden("\"layers\", \"mixer\""), [Panel::Sources]);
        assert_eq!(
            hidden("\"layers\", \"inspector\", \"mixer\""),
            [Panel::Sources]
        );
        // A section written since keeps the file's older version, so the step runs
        // again over its own result.
        assert_eq!(hidden("\"sources\""), [Panel::Sources]);
        let old = "version = 2\n[window]\nhidden = [\"sources\"]\n";
        let loaded = load::<Config>(old).expect("migrates");
        assert_eq!(loaded.value.window.hidden, [Panel::Sources]);
    }

    #[test]
    fn the_auto_clean_becomes_a_switch_that_keeps_its_days() {
        let kept = load::<Config>("version = 24\n[storage]\nclean_after_days = 30\n")
            .expect("migrates")
            .value
            .storage;
        assert!(kept.clean);
        assert_eq!((kept.days(), kept.cap_bytes()), (30, 0));
        let off = load::<Config>("version = 24\n[storage]\nclean_after_days = 0\n")
            .expect("migrates")
            .value
            .storage;
        assert!(!off.clean);
        assert_eq!((off.clean_after_days, off.days()), (90, 0));
        // A section written since, under the file's older version, stays as written.
        let written =
            "version = 24\n[storage]\nclean = false\nclean_after_days = 30\nclean_over_gb = 200\n";
        let s = load::<Config>(written).expect("migrates").value.storage;
        assert!(!s.clean);
        assert_eq!((s.days(), s.cap_bytes()), (0, 0));
        let on = Storage { clean: true, ..s };
        assert_eq!((on.days(), on.cap_bytes()), (30, 200 << 30));
    }

    #[test]
    fn overlay_settings_are_clamped_and_events_can_be_hidden() {
        let mut config = Config::default();
        config.overlay.size = 9.0;
        config.overlay.seconds = f32::NAN;
        config.overlay.opacity = 0.0;
        config.overlay.hidden = vec!["Dropped".into()];
        let c = config.sanitized();
        assert_eq!(
            (c.overlay.size, c.overlay.seconds, c.overlay.opacity),
            (2.0, 2.5, 0.2)
        );
        assert!(!c.overlay.shows("dropped"));
        assert!(c.overlay.shows("saved"));
    }

    #[test]
    fn interact_keys_are_modifiers_or_a_hotkey_and_off_when_empty() {
        let mut overlay = super::Overlay::default();
        assert_eq!(overlay.interact_keys(), None);
        overlay.interact = " shift + ctrl ".into();
        let keys = overlay.interact_keys().expect("modifiers");
        let m = keys.modifiers;
        assert!(m.ctrl && m.shift && !m.alt && !m.win && keys.key.is_none());
        assert_eq!(keys.text(), "Ctrl+Shift");
        // A hotkey too.
        overlay.interact = "Ctrl+S".into();
        assert_eq!(
            overlay.interact_keys().map(|k| k.text()),
            Some("Ctrl+S".into())
        );
        overlay.interact = "nonsense".into();
        assert_eq!(overlay.interact_keys(), None);
    }

    #[test]
    fn a_v4_file_gets_the_hud_off_and_no_interact_keys() {
        let loaded = load::<Config>("version = 4\n[overlay]\ncorner = \"top_left\"\n").unwrap();
        assert_eq!(loaded.from_version, 4);
        assert!(!loaded.value.overlay.hud);
        assert!(loaded.value.overlay.interact.is_empty());
        assert_eq!(loaded.value.overlay.corner, super::Corner::TopLeft);
    }

    #[test]
    fn empty_file_is_the_default_config() {
        let loaded = load::<Config>("").unwrap();
        assert_eq!(loaded.value, Config::default());
        assert!(loaded.unknown_keys.is_empty());
    }

    #[test]
    fn partial_file_keeps_other_defaults() {
        let loaded = load::<Config>("[motion]\nreduced = \"always\"").unwrap();
        assert_eq!(loaded.value.motion.reduced, ReducedMotion::Always);
        assert_eq!(loaded.value.sound, Config::default().sound);
    }

    #[test]
    fn volume_is_clamped() {
        let loaded = load::<Config>("[sound]\nmaster_volume = 7.5").unwrap();
        assert_eq!(loaded.value.sound.master_volume, Volume::new(1.0));
        assert_eq!(Volume::new(f32::NAN).get(), 0.0);
        assert_eq!(Volume::new(-1.0).get(), 0.0);
    }

    #[test]
    fn default_round_trips() {
        let text = to_text(&Config::default()).unwrap();
        assert_eq!(load::<Config>(&text).unwrap().value, Config::default());
    }

    #[test]
    fn v1_file_migrates_with_its_values_and_new_defaults() {
        let v1 = "version = 1\n[sound]\nmaster_volume = 0.2\n";
        let loaded = load::<Config>(v1).unwrap();
        assert_eq!(loaded.from_version, 1);
        assert_eq!(loaded.value.sound.master_volume.get(), 0.2);
        assert_eq!(loaded.value.encode, Config::default().encode);
    }

    #[test]
    fn the_encoder_s_depth_is_pulled_into_range_and_its_peak_never_under_the_target() {
        use super::{Encode, limits};
        use crate::media::RateControl;
        let mut c = Config::default();
        c.encode.quality = 0;
        c.encode.max_bitrate_kbps = 5;
        let e = c.clone().sanitized().encode;
        assert_eq!(e.quality, limits::QUALITY.0);
        assert_eq!(e.max_bitrate_kbps, limits::KBPS.0);
        c.encode.quality = 200;
        c.encode.max_bitrate_kbps = 0;
        let e = c.sanitized().encode;
        assert_eq!(e.quality, limits::QUALITY.1);
        assert_eq!(e.max_bitrate_kbps, 0, "0 stays: 1.5 times the target");
        let mut e = Encode {
            rate_control: RateControl::Vbr,
            ..Encode::default()
        };
        assert_eq!(e.peak(10_000_000), 15_000_000);
        e.max_bitrate_kbps = 8_000;
        assert_eq!(e.peak(10_000_000), 10_000_000);
        e.max_bitrate_kbps = 25_000;
        assert_eq!(e.peak(10_000_000), 25_000_000);
        e.rate_control = RateControl::Qvbr;
        assert_eq!(e.peak(10_000_000), 25_000_000);
        // QVBR and look-ahead wait for the encoder to read ahead.
        e.lookahead = true;
        let held = !super::PRE_ANALYSIS;
        assert_eq!(e.rate() == RateControl::Vbr, held);
        assert_eq!(e.reads_ahead(), !held);
        e.rate_control = RateControl::Cbr;
        assert_eq!(e.peak(10_000_000), 10_000_000);
    }

    #[test]
    fn sanitize_pulls_numbers_into_range() {
        let text = "[encode]\nfps = 9000\nqp = 99\nkeyframe_seconds = 0.0\nbitrate_kbps = 5\n\
                    [buffer]\nseconds = 2\nmax_mb = 1\n[save]\nseconds = 600\n";
        let config = load::<Config>(text).unwrap().value.sanitized();
        assert_eq!(config.encode.fps, 360);
        assert_eq!(config.encode.qp, 51);
        assert_eq!(config.encode.keyframe_seconds, 0.25);
        assert_eq!(config.encode.bitrate_kbps, 1000);
        assert_eq!(config.buffer.seconds, 5);
        assert_eq!(config.buffer.max_mb, 64);
        assert_eq!(config.save.seconds, 600, "a save is kept as chosen");
        assert_eq!(
            config.saves().seconds,
            5,
            "a clip cannot outlast the buffer"
        );
    }

    /// A game's own length counts only while games have theirs, and the buffer cuts it
    /// as it does the rest.
    #[test]
    fn a_game_s_own_length_is_the_save_key_s_over_that_game() {
        let mut config = Config::default();
        config.save.set_game("Game.exe", 60);
        assert_eq!(config.save_seconds("Game.exe"), 30, "off");
        config.save.per_game = true;
        assert_eq!(config.save_seconds("game.EXE"), 60);
        assert_eq!(config.save_seconds("Other.exe"), 30);
        config.save.set_game("GAME.exe", 90);
        assert_eq!(config.save.games.len(), 1, "one length each");
        assert_eq!(config.save_seconds("Game.exe"), 90);
        config.buffer.seconds = 45;
        assert_eq!(config.save_seconds("Game.exe"), 45);
        assert_eq!(config.save.game("Game.exe"), Some(90), "kept as chosen");
    }

    #[test]
    fn a_longer_buffer_gives_the_saves_back() {
        let mut config = Config::default();
        config.buffer.seconds = 15;
        assert_eq!(
            (config.saves().seconds, config.saves().secondary_seconds),
            (15, 15)
        );
        config.buffer.seconds = 30;
        let saves = config.saves();
        assert_eq!((saves.seconds, saves.secondary_seconds), (30, 30));
        config.buffer.seconds = 600;
        let saves = config.saves();
        assert_eq!((saves.seconds, saves.secondary_seconds), (30, 120));
    }

    #[test]
    fn tracks_come_in_file_order_with_mute_as_zero_gain() {
        let text = "[audio]\nbitrate_kbps = 150\n[audio.mic]\nmuted = true\ngain = 9.0\n\
                    [[audio.apps]]\nexe = \"Discord.exe\"\ngain = 0.5\n\
                    [[audio.apps]]\nexe = \" \"\n";
        let config = load::<Config>(text).unwrap().value.sanitized();
        assert_eq!(config.audio.bitrate_kbps, 160);
        assert_eq!(config.audio.mic.gain, 4.0);
        let tracks: Vec<_> = config.tracks().collect();
        assert_eq!(
            tracks,
            [
                (TrackRole::Game, None, 1.0),
                (TrackRole::Mic, None, 0.0),
                (TrackRole::App, Some("Discord.exe"), 0.5)
            ]
        );
        assert!(!Config::default().webcam.enabled, "the camera is opt-in");
    }

    #[test]
    fn a_camera_is_picked_by_its_whole_name_before_part_of_one() {
        let names = ["USB Camera 2".to_owned(), "USB Camera".to_owned()];
        assert_eq!(pick_camera("usb camera", &names), Some(1), "the whole name");
        assert_eq!(
            pick_camera("camera", &names),
            Some(0),
            "else the first holding it"
        );
        assert_eq!(pick_camera(" ", &names), Some(0), "nothing: the first");
        assert_eq!(pick_camera("Elgato", &names), None);
        assert_eq!(pick_camera("", &[]), None);
    }

    #[test]
    fn a_v2_file_keeps_its_hotkeys_and_gains_the_marker() {
        let v2 = "version = 2\n[hotkeys]\nsave = \"Ctrl+F5\"\n";
        let loaded = load::<Config>(v2).unwrap();
        assert_eq!(loaded.from_version, 2);
        assert_eq!(loaded.value.hotkeys.save, "Ctrl+F5");
        assert_eq!(loaded.value.hotkeys.marker, "Alt+F9");
        assert!(loaded.value.audio.mic.enabled);
    }

    #[test]
    fn automatic_bitrate_matches_the_measured_hevc_at_1440p60() {
        let encode = Encode {
            codec: Codec::Hevc,
            ..Encode::default()
        };
        let bps = encode.bitrate(2560, 1440, 60);
        assert!((19_000_000..=21_000_000).contains(&bps), "{bps}");
        assert_eq!(encode.gop_frames(60), 60);
    }

    #[test]
    fn clips_are_h264_unless_another_codec_is_chosen() {
        let encode = Config::default().encode;
        assert_eq!(encode.codec, Codec::H264);
        // Half as many bits again as HEVC, for the same picture.
        let bps = encode.bitrate(2560, 1440, 60);
        assert!((29_000_000..=31_000_000).contains(&bps), "{bps}");
        // A file written with HEVC keeps it.
        let loaded = load::<Config>("version = 27\n[encode]\ncodec = \"hevc\"\n").unwrap();
        assert_eq!(loaded.value.encode.codec, Codec::Hevc);
    }

    #[test]
    fn each_gpu_maker_is_known_by_its_vendor_and_a_v21_config_lets_glint_pick() {
        use super::EncoderChoice;
        for choice in EncoderChoice::ORDER {
            match choice.vendor() {
                Some(v) => {
                    assert_eq!(EncoderChoice::of_vendor(v), Some(choice));
                    assert_eq!(EncoderChoice::of_vendor(&v.to_lowercase()), Some(choice));
                }
                None => assert_eq!(choice, EncoderChoice::Software),
            }
        }
        assert_eq!(EncoderChoice::of_vendor("VEN_5143"), None);
        let v21 = "version = 21
[encode]
codec = \"h264\"
";
        let loaded = load::<Config>(v21).expect("loads");
        assert_eq!(loaded.value.encode.encoder, EncoderChoice::Auto);
        assert_eq!(loaded.value.encode.codec, Codec::H264);
    }

    #[test]
    fn x264_is_written_by_its_name_and_a_v22_choice_is_kept() {
        use super::EncoderChoice;
        assert!(!EncoderChoice::ORDER.contains(&EncoderChoice::X264));
        assert_eq!(EncoderChoice::X264.vendor(), None);
        let v22 = "version = 22
[encode]
encoder = \"nvidia\"
";
        let loaded = load::<Config>(v22).expect("loads");
        assert_eq!(loaded.from_version, 22);
        assert_eq!(loaded.value.encode.encoder, EncoderChoice::Nvidia);
        let v23 = "version = 23
[encode]
encoder = \"x264\"
";
        let loaded = load::<Config>(v23).expect("loads");
        assert_eq!(loaded.value.encode.encoder, EncoderChoice::X264);
    }
}
