//! The System tab's settings as values: which hotkey is which, the
//! dials and the scales they move on, the save lengths and clean-up ages offered,
//! and what the tab remembers between frames. Pure.

use glint_core::clock::Timestamp;
use glint_core::config::{AppTrack, Config, Hotkeys, limits};
use glint_core::ipc::HotkeyAction;
use glint_ui::icons::Icon;

use crate::settings::Section;

/// The hotkeys in the order the tab lists them, with their glyphs.
pub const HOTKEYS: [(HotkeyAction, Icon); 7] = [
    (HotkeyAction::Save, Icon::Press),
    (HotkeyAction::SaveSecondary, Icon::PressLong),
    (HotkeyAction::Screenshot, Icon::Image),
    (HotkeyAction::Marker, Icon::Marker),
    (HotkeyAction::Retarget, Icon::Retarget),
    (HotkeyAction::NextScene, Icon::SceneNext),
    (HotkeyAction::PreviousScene, Icon::ScenePrevious),
];

/// Lists the app `exe` to record, once (names compare without case): in the mix on
/// track 1, and on a track of its own while one is free. Whether it was listed.
pub(crate) fn list_app(config: &mut Config, exe: String) -> bool {
    let listed = |a: &AppTrack| a.exe.trim().eq_ignore_ascii_case(&exe);
    if config.audio.apps.iter().any(listed) {
        return false;
    }
    let own = glint_core::mixer::free_track(config);
    config.audio.apps.push(AppTrack {
        exe,
        tracks: std::iter::once(1).chain(own).collect(),
        ..AppTrack::default()
    });
    true
}

/// The `i`th hotkey's combination as the config holds it (empty: off).
pub fn combo(hotkeys: &Hotkeys, i: usize) -> &str {
    match HOTKEYS.get(i).map(|(a, _)| *a) {
        Some(HotkeyAction::Save) => &hotkeys.save,
        Some(HotkeyAction::SaveSecondary) => &hotkeys.save_secondary,
        Some(HotkeyAction::Screenshot) => &hotkeys.screenshot,
        Some(HotkeyAction::Marker) => &hotkeys.marker,
        Some(HotkeyAction::Retarget) => &hotkeys.retarget,
        Some(HotkeyAction::NextScene) => &hotkeys.next_scene,
        Some(HotkeyAction::PreviousScene) => &hotkeys.previous_scene,
        None => "",
    }
}

/// Sets the `i`th hotkey's combination.
pub fn set_combo(hotkeys: &mut Hotkeys, i: usize, text: &str) {
    let slot = match HOTKEYS.get(i).map(|(a, _)| *a) {
        Some(HotkeyAction::Save) => &mut hotkeys.save,
        Some(HotkeyAction::SaveSecondary) => &mut hotkeys.save_secondary,
        Some(HotkeyAction::Screenshot) => &mut hotkeys.screenshot,
        Some(HotkeyAction::Marker) => &mut hotkeys.marker,
        Some(HotkeyAction::Retarget) => &mut hotkeys.retarget,
        Some(HotkeyAction::NextScene) => &mut hotkeys.next_scene,
        Some(HotkeyAction::PreviousScene) => &mut hotkeys.previous_scene,
        None => return,
    };
    text.clone_into(slot);
}

/// The save lengths a save hotkey offers, seconds.
pub const LENGTHS: [u32; 11] = [5, 10, 15, 20, 30, 45, 60, 90, 120, 180, 300];

/// Which length ([`crate::view::Target::Length`]) is how long a clip goes on after its
/// press; those from the next on are the games' own.
pub const AFTER_LENGTH: usize = 2;

/// The length after `current` (or before it), among [`LENGTHS`] that fit a buffer of
/// `buffer` seconds. Going on from the longest comes round to the shortest, so a
/// click always moves; going back stops at the shortest.
pub fn step_length(current: u32, buffer: u32, forward: bool) -> u32 {
    let fits: Vec<u32> = LENGTHS.iter().copied().filter(|l| *l <= buffer).collect();
    let Some(&first) = fits.first() else {
        return buffer.max(1);
    };
    if forward {
        fits.iter().copied().find(|l| *l > current).unwrap_or(first)
    } else {
        fits.iter()
            .rev()
            .copied()
            .find(|l| *l < current)
            .unwrap_or(first)
    }
}

/// The tab's sliders.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dial {
    /// A track's gain: 0 the game, 1 the mic, then each app.
    Gain(usize),
    /// How long the buffer is.
    Buffer,
    /// The buffer's memory cap.
    Memory,
    /// How long the buffer is kept once capture stops.
    Keep,
    /// The cues' master volume.
    Volume,
}

/// The step a value snaps to at `value`, on a scale whose steps widen as it grows:
/// `(below, step)` pairs, the last step for the rest.
fn step_at(value: f64, steps: &[(f64, f64)], last: f64) -> f64 {
    steps
        .iter()
        .find(|(below, _)| value < *below)
        .map_or(last, |(_, step)| *step)
}

/// Seconds of buffer: 5 s steps under a minute, then 15 s, 30 s, then minutes.
const BUFFER_STEPS: [(f64, f64); 3] = [(60.0, 5.0), (300.0, 15.0), (600.0, 30.0)];
/// MB of buffer memory: 32 MB steps, then 128, 512, then 1 GB.
const MEMORY_STEPS: [(f64, f64); 3] = [(512.0, 32.0), (2048.0, 128.0), (8192.0, 512.0)];
/// Seconds the buffer is kept: 30 s steps under five minutes, then minutes, then
/// five minutes.
const KEEP_STEPS: [(f64, f64); 2] = [(300.0, 30.0), (600.0, 60.0)];
/// A gain or volume slider moves in twentieths, as do a fader and the opacity
/// from the keys.
pub(crate) const FRACTION_STEP: f64 = 0.05;

impl Dial {
    /// Where its value sits along the slider, 0 to 1. Gain is on a square-law
    /// scale, so unity sits in the middle and the top is +12 dB; the buffer's two
    /// are logarithmic, since a minute more matters at one minute and not at thirty.
    pub fn fraction(self, config: &Config) -> f64 {
        let log = |v: f64, (lo, hi): (f64, f64)| (v / lo).ln() / (hi / lo).ln();
        let f = match self {
            Dial::Gain(i) => match gain(config, i) {
                Some(g) => (f64::from(g) / f64::from(limits::GAIN_MAX)).sqrt(),
                None => 0.0,
            },
            Dial::Buffer => log(f64::from(config.buffer.seconds), buffer_range()),
            Dial::Memory => log(f64::from(config.buffer.max_mb), memory_range()),
            Dial::Keep => log(f64::from(config.buffer.keep_seconds), keep_range()),
            Dial::Volume => f64::from(config.sound.master_volume.get()),
        };
        if f.is_finite() {
            f.clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    /// Sets it from a place along the slider, 0 to 1, snapped to its step.
    pub fn set_fraction(self, config: &mut Config, at: f64) {
        let at = if at.is_finite() {
            at.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let exp = |(lo, hi): (f64, f64)| lo * (hi / lo).powf(at);
        match self {
            Dial::Gain(i) => {
                let f = (at / FRACTION_STEP).round() * FRACTION_STEP;
                let g = f64::from(limits::GAIN_MAX) * f * f;
                set_gain(config, i, ((g * 100.0).round() / 100.0) as f32);
            }
            Dial::Buffer => {
                config.buffer.seconds = snap_buffer(exp(buffer_range()));
            }
            Dial::Memory => config.buffer.max_mb = snap_memory(exp(memory_range())),
            Dial::Keep => config.buffer.keep_seconds = snap_keep(exp(keep_range())),
            Dial::Volume => {
                let v = (at / FRACTION_STEP).round() * FRACTION_STEP;
                config.sound.master_volume = glint_core::config::Volume::new(v as f32);
            }
        }
    }

    /// One step up or down from where it is.
    pub fn nudge(self, config: &mut Config, up: bool) {
        let sign = if up { 1.0 } else { -1.0 };
        match self {
            Dial::Gain(_) | Dial::Volume => {
                let at = self.fraction(config) + sign * FRACTION_STEP;
                self.set_fraction(config, at);
            }
            Dial::Buffer => {
                let s = f64::from(config.buffer.seconds);
                let step = step_at(if up { s } else { s - 1.0 }, &BUFFER_STEPS, 60.0);
                config.buffer.seconds = snap_buffer(s + sign * step);
            }
            Dial::Memory => {
                let mb = f64::from(config.buffer.max_mb);
                let step = step_at(if up { mb } else { mb - 1.0 }, &MEMORY_STEPS, 1024.0);
                config.buffer.max_mb = snap_memory(mb + sign * step);
            }
            Dial::Keep => {
                let s = f64::from(config.buffer.keep_seconds);
                let step = step_at(if up { s } else { s - 1.0 }, &KEEP_STEPS, 300.0);
                config.buffer.keep_seconds = snap_keep(s + sign * step);
            }
        }
    }

    /// Whether it can be moved now: a track's gain only while the track is on.
    pub fn live(self, config: &Config) -> bool {
        match self {
            Dial::Gain(i) => track_on(config, i).unwrap_or(false),
            _ => true,
        }
    }

    /// The sections a change to it is written in. The buffer caps the save lengths
    /// where they are used and never rewrites them.
    pub fn sections(self, config: &Config) -> Vec<Section> {
        match self {
            Dial::Gain(_) => vec![Section::Audio(config.audio.clone())],
            Dial::Buffer | Dial::Memory | Dial::Keep => {
                vec![Section::Buffer(config.buffer.clone())]
            }
            Dial::Volume => vec![Section::Sound(config.sound.clone())],
        }
    }
}

fn buffer_range() -> (f64, f64) {
    (f64::from(limits::BUFFER_S.0), f64::from(limits::BUFFER_S.1))
}

fn memory_range() -> (f64, f64) {
    (
        f64::from(limits::BUFFER_MB.0),
        f64::from(limits::BUFFER_MB.1),
    )
}

fn snap(value: f64, steps: &[(f64, f64)], last: f64, (lo, hi): (f64, f64)) -> u32 {
    let step = step_at(value, steps, last);
    ((value / step).round() * step).clamp(lo, hi) as u32
}

fn snap_buffer(seconds: f64) -> u32 {
    snap(seconds, &BUFFER_STEPS, 60.0, buffer_range())
}

fn snap_memory(mb: f64) -> u32 {
    snap(mb, &MEMORY_STEPS, 1024.0, memory_range())
}

fn keep_range() -> (f64, f64) {
    (f64::from(limits::KEEP_S.0), f64::from(limits::KEEP_S.1))
}

fn snap_keep(seconds: f64) -> u32 {
    snap(seconds, &KEEP_STEPS, 300.0, keep_range())
}

/// Track `i`'s gain: 0 the game, 1 the mic, then each app.
pub fn gain(config: &Config, i: usize) -> Option<f32> {
    let a = &config.audio;
    match i {
        0 => Some(a.game.gain),
        1 => Some(a.mic.gain),
        _ => a.apps.get(i - 2).map(|t| t.gain),
    }
}

fn set_gain(config: &mut Config, i: usize, value: f32) {
    let a = &mut config.audio;
    match i {
        0 => a.game.gain = value,
        1 => a.mic.gain = value,
        _ => {
            if let Some(t) = a.apps.get_mut(i - 2) {
                t.gain = value;
            }
        }
    }
}

/// Whether track `i` is recorded. App tracks are recorded while they are listed.
pub fn track_on(config: &Config, i: usize) -> Option<bool> {
    let a = &config.audio;
    match i {
        0 => Some(a.game.enabled),
        1 => Some(a.mic.enabled),
        _ => a.apps.get(i - 2).map(|_| true),
    }
}

/// Switches the game's or the mic's track on or off.
pub fn toggle_track(config: &mut Config, i: usize) {
    let a = &mut config.audio;
    match i {
        0 => a.game.enabled = !a.game.enabled,
        1 => a.mic.enabled = !a.mic.enabled,
        _ => {}
    }
}

/// The buffer's memory cap as shown: MB under a gigabyte, GB with a decimal above.
pub fn memory_text(mb: u32) -> String {
    if mb >= 1024 {
        format!(
            "{:.1} {}",
            f64::from(mb) / 1024.0,
            glint_ui::strings::GIGABYTES
        )
    } else {
        format!("{mb} {}", glint_ui::strings::MEGABYTES)
    }
}

/// A program picked for a track or a list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    /// A new app track.
    AppTrack,
    /// A game list: 0 always armed, 1 never, 2 captured by display.
    Games(usize),
}

/// The game lists in the order shown, with their glyphs.
pub const GAME_LISTS: [Icon; 2] = [Icon::Target, Icon::Ignore];

/// The third game list, after the config's two: the games captured by their
/// display. The service keeps it, with the profiles.
pub const DISPLAY_LIST: usize = 2;

/// The `list`th game list.
pub fn games(config: &Config, list: usize) -> &[String] {
    if list == 0 {
        &config.games.allow
    } else {
        &config.games.ignore
    }
}

/// The `list`th game list, to change.
pub fn games_mut(config: &mut Config, list: usize) -> &mut Vec<String> {
    if list == 0 {
        &mut config.games.allow
    } else {
        &mut config.games.ignore
    }
}

/// A settings page, in the list's order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Page {
    /// Starting with Windows, updates, the cues' volume, the webhook, the logs.
    #[default]
    General,
    /// The recorded size and rate, and what is captured.
    Video,
    /// Codec, rate control, bitrate and keyframes.
    Encoder,
    /// The audio bitrate and the tracks.
    Audio,
    /// The hotkeys and the save lengths.
    Hotkeys,
    /// The overlay.
    Overlay,
    /// The clips folder, the buffer and clean-up.
    Storage,
    /// The games always and never recorded.
    Games,
    /// The window's arrangement and Studio's panels.
    Window,
    /// The service's priority, and what capture costs.
    Performance,
}

impl Page {
    /// The list's order.
    pub const ALL: [Page; 10] = [
        Page::General,
        Page::Video,
        Page::Encoder,
        Page::Audio,
        Page::Hotkeys,
        Page::Overlay,
        Page::Storage,
        Page::Games,
        Page::Window,
        Page::Performance,
    ];

    /// Its glyph in the list.
    pub fn icon(self) -> Icon {
        match self {
            Page::General => Icon::System,
            Page::Video => Icon::Studio,
            Page::Encoder => Icon::Processor,
            Page::Audio => Icon::Speaker,
            Page::Hotkeys => Icon::Press,
            Page::Overlay => Icon::Overlay,
            Page::Storage => Icon::Disk,
            Page::Games => Icon::Gamepad,
            Page::Window => Icon::Island,
            Page::Performance => Icon::Gauge,
        }
    }

    /// Its name in the list.
    pub fn name(self) -> &'static str {
        use glint_ui::strings as s;
        match self {
            Page::General => s::PAGE_GENERAL,
            Page::Video => s::PAGE_VIDEO,
            Page::Encoder => s::PAGE_ENCODER,
            Page::Audio => s::PAGE_AUDIO,
            Page::Hotkeys => s::PAGE_HOTKEYS,
            Page::Overlay => s::PAGE_OVERLAY,
            Page::Storage => s::PAGE_STORAGE,
            Page::Games => s::PAGE_GAMES,
            Page::Window => s::PAGE_WINDOW,
            Page::Performance => s::PAGE_PERFORMANCE,
        }
    }

    /// The page after this one in the list (or before it); it stops at the ends.
    pub fn next(self, down: bool) -> Page {
        let i = Page::ALL.iter().position(|p| *p == self).unwrap_or(0);
        let j = if down {
            (i + 1).min(Page::ALL.len() - 1)
        } else {
            i.saturating_sub(1)
        };
        Page::ALL[j]
    }
}

/// What the System tab keeps between frames.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SystemState {
    /// The settings page shown.
    pub page: Page,
    /// How far the page is scrolled, logical px.
    pub scroll: f64,
    /// A hotkey being set: its index in [`HOTKEYS`], and what was pressed so far.
    pub binding: Option<(usize, String)>,
    /// The overlay's interact keys being set: what was pressed so far.
    pub holding: Option<String>,
    /// Whether Glint starts with Windows, as the registry says (`None`: not known).
    pub startup: Option<bool>,
    /// A newer Glint's version, when the update check found one.
    pub release: Option<String>,
    /// When the page shown came in, and whether by the keyboard: its cards
    /// arrive one after another.
    pub entered: Option<(Timestamp, bool)>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths_step_within_the_buffer_and_come_round() {
        assert_eq!(step_length(30, 120, true), 45);
        assert_eq!(step_length(120, 120, true), 5, "round to the shortest");
        assert_eq!(step_length(30, 120, false), 20);
        assert_eq!(step_length(5, 120, false), 5, "stops at the shortest");
        // A length that is not offered steps to its neighbours.
        assert_eq!(step_length(25, 120, true), 30);
        assert_eq!(step_length(25, 120, false), 20);
    }

    #[test]
    fn gain_has_unity_in_the_middle_and_snaps_to_twentieths() {
        let mut c = Config::default();
        assert!((Dial::Gain(0).fraction(&c) - 0.5).abs() < 1e-9);
        Dial::Gain(0).set_fraction(&mut c, 1.0);
        assert!((c.audio.game.gain - limits::GAIN_MAX).abs() < 1e-6);
        Dial::Gain(1).set_fraction(&mut c, 0.26);
        assert!(
            (c.audio.mic.gain - 0.25).abs() < 1e-6,
            "{}",
            c.audio.mic.gain
        );
        Dial::Gain(1).nudge(&mut c, true);
        assert!(
            (c.audio.mic.gain - 0.36).abs() < 1e-6,
            "{}",
            c.audio.mic.gain
        );
        Dial::Gain(1).set_fraction(&mut c, 0.0);
        Dial::Gain(1).nudge(&mut c, true);
        assert!(c.audio.mic.gain > 0.0, "a step up from silence is heard");
    }

    #[test]
    fn the_buffer_moves_in_steps_that_widen_and_stays_in_its_limits() {
        let mut c = Config::default();
        c.buffer.seconds = 60;
        Dial::Buffer.nudge(&mut c, false);
        assert_eq!(c.buffer.seconds, 55);
        Dial::Buffer.nudge(&mut c, true);
        Dial::Buffer.nudge(&mut c, true);
        assert_eq!(c.buffer.seconds, 75);
        Dial::Buffer.set_fraction(&mut c, 1.0);
        assert_eq!(c.buffer.seconds, limits::BUFFER_S.1);
        Dial::Buffer.set_fraction(&mut c, 0.0);
        assert_eq!(c.buffer.seconds, limits::BUFFER_S.0);
        let saves = c.saves();
        assert_eq!(
            (saves.seconds, saves.secondary_seconds),
            (limits::BUFFER_S.0, limits::BUFFER_S.0),
            "the buffer caps the saves"
        );
        assert_eq!(
            (c.save.seconds, c.save.secondary_seconds),
            (30, 120),
            "and keeps them as chosen"
        );
        Dial::Buffer.nudge(&mut c, false);
        assert_eq!(c.buffer.seconds, limits::BUFFER_S.0);
        c.buffer.max_mb = 1024;
        Dial::Memory.nudge(&mut c, true);
        assert_eq!(c.buffer.max_mb, 1152);
        Dial::Memory.nudge(&mut c, false);
        Dial::Memory.nudge(&mut c, false);
        assert_eq!(c.buffer.max_mb, 896);
        for at in [0.0, 0.3, 0.77, 1.0] {
            Dial::Memory.set_fraction(&mut c, at);
            let back = Dial::Memory.fraction(&c);
            assert!((back - at).abs() < 0.05, "{at} came back as {back}");
        }
    }

    /// the time the buffer is kept steps by half minutes, then minutes,
    /// then five, and stays between one minute and an hour.
    #[test]
    fn the_keep_time_steps_and_stays_in_its_limits() {
        let mut c = Config::default();
        assert_eq!(c.buffer.keep_seconds, 180);
        Dial::Keep.nudge(&mut c, true);
        assert_eq!(c.buffer.keep_seconds, 210);
        c.buffer.keep_seconds = 300;
        Dial::Keep.nudge(&mut c, true);
        assert_eq!(c.buffer.keep_seconds, 360);
        Dial::Keep.nudge(&mut c, false);
        Dial::Keep.nudge(&mut c, false);
        assert_eq!(c.buffer.keep_seconds, 270);
        c.buffer.keep_seconds = 600;
        Dial::Keep.nudge(&mut c, true);
        assert_eq!(c.buffer.keep_seconds, 900);
        Dial::Keep.set_fraction(&mut c, 1.0);
        assert_eq!(c.buffer.keep_seconds, limits::KEEP_S.1);
        Dial::Keep.nudge(&mut c, true);
        assert_eq!(c.buffer.keep_seconds, limits::KEEP_S.1);
        Dial::Keep.set_fraction(&mut c, 0.0);
        assert_eq!(c.buffer.keep_seconds, limits::KEEP_S.0);
        Dial::Keep.nudge(&mut c, false);
        assert_eq!(c.buffer.keep_seconds, limits::KEEP_S.0);
        assert!(matches!(
            Dial::Keep.sections(&c).as_slice(),
            [Section::Buffer(b)] if b.keep_seconds == limits::KEEP_S.0
        ));
    }

    #[test]
    fn memory_reads_in_megabytes_then_gigabytes() {
        assert_eq!(memory_text(512), "512 MB");
        assert_eq!(memory_text(1536), "1.5 GB");
    }

    #[test]
    fn each_hotkey_reads_and_writes_its_own_slot() {
        let mut h = Hotkeys::default();
        for i in 0..HOTKEYS.len() {
            set_combo(&mut h, i, &format!("F{}", i + 1));
        }
        assert_eq!(
            (
                h.save.as_str(),
                h.save_secondary.as_str(),
                h.screenshot.as_str(),
                h.marker.as_str()
            ),
            ("F1", "F2", "F3", "F4")
        );
        assert_eq!(combo(&h, 4), "F5");
        assert_eq!(
            (h.next_scene.as_str(), h.previous_scene.as_str()),
            ("F6", "F7")
        );
        assert_eq!(combo(&h, 9), "");
    }
}
