//! Settings' tips: a setting whose standard name needs knowing
//! its field says, in one plain sentence, what it changes. The sentence shows, as
//! every tip does, after a rest on the setting's name or its control, or
//! the keyboard's focus coming to rest on the control. A name anyone can read has
//! none.
//!
//! Decisions only: what a target is about, and what that says.

use glint_core::config::EncoderChoice;
use glint_core::ipc::HotkeyAction;
use glint_core::media::RateControl;
use glint_ui::strings as s;

use crate::field::Field;
use crate::system::{Dial, HOTKEYS};
use crate::view::Target;

/// A setting, or a readout, whose name needs knowing its field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum About {
    /// General: the Discord webhook.
    Webhook,
    /// Video: how a picture is resized.
    Filter,
    /// Video: the color standard declared.
    ColorSpace,
    /// Video: the code values used.
    ColorRange,
    /// Video: the window or the monitor.
    Capture,
    /// Video: the desktop while no game runs.
    Desktop,
    /// Encoder: which one.
    Encoder,
    /// Encoder: the codec.
    Codec,
    /// Encoder: rate control, as a whole.
    RateControl,
    /// Encoder: one rate control.
    Rate(RateControl),
    /// Encoder: the target bitrate.
    Bitrate,
    /// Encoder: the peak bitrate.
    MaxBitrate,
    /// Encoder: CQP's quantizer.
    Qp,
    /// Encoder: QVBR's quality level.
    Quality,
    /// Encoder: seconds between keyframes.
    Keyframe,
    /// Encoder: its effort.
    Preset,
    /// Encoder: the H.264 profile.
    Profile,
    /// Encoder: look-ahead.
    LookAhead,
    /// Encoder: psycho-visual tuning.
    PsychoVisual,
    /// Audio: the sound's bitrate.
    AudioBitrate,
    /// Hotkeys: the marker.
    Marker,
    /// Hotkeys: retarget.
    Retarget,
    /// Overlay: the HUD.
    Hud,
    /// Overlay: the orbit.
    Orbit,
    /// Overlay: Convergence.
    Convergence,
    /// Overlay: the keys that let it take clicks.
    Interact,
    /// Storage: old clips cleaned, on or off.
    CleanUp,
    /// Storage: the clean-up's age limit.
    CleanAge,
    /// Storage: the clean-up's size limit.
    CleanSize,
    /// Storage: the buffer's length.
    Buffer,
    /// Storage: the buffer's memory cap.
    Memory,
    /// Storage: how long the buffer is kept once capture stops.
    Keep,
    /// Games: captured by their display.
    Display,
    /// Window: the arrangement.
    Layout,
    /// Window: Studio's meters away.
    Meters,
    /// Window: Studio's preview away.
    Canvas,
    /// Window: the open clip's rounded corners.
    Rounded,
    /// Hotkeys: a clip goes on after its press.
    After,
    /// Hotkeys: a save length for each game.
    PerGame,
    /// General: the review after a game.
    Review,
    /// Hotkeys: a saved clip goes on the clipboard.
    CopySaved,
    /// Performance: a frame's picture.
    Render,
    /// Performance: a frame's hand-off to the encoder.
    Encode,
    /// Performance: the encoder's load.
    Load,
    /// Performance: frames skipped.
    Dropped,
    /// Performance: the service's priority.
    Priority,
    /// Studio: a source's box.
    Bounds,
    /// Studio: a sound in both ears.
    Mono,
    /// Studio: the camera as a file of its own.
    SeparateFile,
    /// Studio: the PC's sound with the desktop.
    DesktopSound,
    /// Studio: a sound held back.
    Delay,
    /// Studio: the tracks a sound is in.
    Tracks,
}

/// Every one, for the tests that read them all.
#[cfg(test)]
pub(crate) const ALL: [About; 55] = [
    About::Webhook,
    About::Filter,
    About::ColorSpace,
    About::ColorRange,
    About::Capture,
    About::Desktop,
    About::Encoder,
    About::Codec,
    About::RateControl,
    About::Rate(RateControl::Cbr),
    About::Rate(RateControl::Vbr),
    About::Rate(RateControl::Cqp),
    About::Rate(RateControl::Qvbr),
    About::Bitrate,
    About::MaxBitrate,
    About::Qp,
    About::Quality,
    About::Keyframe,
    About::Preset,
    About::Profile,
    About::LookAhead,
    About::PsychoVisual,
    About::AudioBitrate,
    About::Marker,
    About::Retarget,
    About::Hud,
    About::Orbit,
    About::Convergence,
    About::Interact,
    About::CleanUp,
    About::CleanAge,
    About::CleanSize,
    About::Buffer,
    About::Memory,
    About::Keep,
    About::Display,
    About::Layout,
    About::Meters,
    About::Canvas,
    About::Rounded,
    About::After,
    About::PerGame,
    About::Review,
    About::CopySaved,
    About::Render,
    About::Encode,
    About::Load,
    About::Dropped,
    About::Priority,
    About::Bounds,
    About::Mono,
    About::SeparateFile,
    About::DesktopSound,
    About::Delay,
    About::Tracks,
];

impl About {
    /// What `target` is about: its setting, where its name needs knowing its field.
    pub(crate) fn of(target: Target) -> Option<Self> {
        Some(match target {
            Target::About(about) => about,
            Target::Field(field) | Target::Open(field) => match field {
                Field::Filter => Self::Filter,
                Field::ColorSpace => Self::ColorSpace,
                Field::ColorRange => Self::ColorRange,
                Field::Encoder => Self::Encoder,
                Field::Codec => Self::Codec,
                Field::Bitrate => Self::Bitrate,
                Field::MaxBitrate => Self::MaxBitrate,
                Field::Qp => Self::Qp,
                Field::Quality => Self::Quality,
                Field::Keyframe => Self::Keyframe,
                Field::Preset => Self::Preset,
                Field::Profile => Self::Profile,
                Field::AudioBitrate => Self::AudioBitrate,
                Field::Clean => Self::CleanAge,
                Field::CleanSize => Self::CleanSize,
                Field::Bounds => Self::Bounds,
                Field::Delay => Self::Delay,
                Field::Priority => Self::Priority,
                _ => return None,
            },
            Target::Mode(_) => Self::Capture,
            Target::Desktop => Self::Desktop,
            Target::Rate(rate) => Self::Rate(rate),
            Target::Lookahead => Self::LookAhead,
            Target::PsychoVisual => Self::PsychoVisual,
            Target::Bind(i) => match HOTKEYS.get(i).map(|(action, _)| *action) {
                Some(HotkeyAction::Marker) => Self::Marker,
                Some(HotkeyAction::Retarget) => Self::Retarget,
                _ => return None,
            },
            Target::Hud => Self::Hud,
            Target::Orbit => Self::Orbit,
            Target::Convergence => Self::Convergence,
            Target::InteractKeys => Self::Interact,
            Target::Dial(Dial::Buffer, _) => Self::Buffer,
            Target::Dial(Dial::Memory, _) => Self::Memory,
            Target::Dial(Dial::Keep, _) => Self::Keep,
            Target::Arrange(_) => Self::Layout,
            Target::Meters(_) => Self::Meters,
            Target::CanvasRuns(_) => Self::Canvas,
            Target::Rounded => Self::Rounded,
            Target::After | Target::Length(crate::system::AFTER_LENGTH) => Self::After,
            Target::PerGame => Self::PerGame,
            Target::Review => Self::Review,
            Target::CopySaved => Self::CopySaved,
            Target::Mono => Self::Mono,
            Target::SeparateFile => Self::SeparateFile,
            Target::DesktopSound => Self::DesktopSound,
            Target::Route(..) => Self::Tracks,
            _ => return None,
        })
    }

    /// What it says with `encoder` chosen: the quality level's sentence names which
    /// way is better on that encoder's scale, which runs the other way on x264;
    /// every other sentence is [`Self::says`].
    pub(crate) fn says_with(self, encoder: EncoderChoice) -> &'static str {
        match self {
            Self::Quality if encoder == EncoderChoice::X264 => s::ABOUT_QUALITY_X264,
            other => other.says(),
        }
    }

    /// What it says: one sentence (`strings`, its own section).
    pub(crate) fn says(self) -> &'static str {
        match self {
            Self::Webhook => s::ABOUT_WEBHOOK,
            Self::Filter => s::ABOUT_FILTER,
            Self::ColorSpace => s::ABOUT_COLOR_SPACE,
            Self::ColorRange => s::ABOUT_COLOR_RANGE,
            Self::Capture => s::ABOUT_CAPTURE,
            Self::Desktop => s::ABOUT_DESKTOP,
            Self::Encoder => s::ABOUT_ENCODER,
            Self::Codec => s::ABOUT_CODEC,
            Self::RateControl => s::ABOUT_RATE_CONTROL,
            Self::Rate(RateControl::Cbr) => s::ABOUT_CBR,
            Self::Rate(RateControl::Vbr) => s::ABOUT_VBR,
            Self::Rate(RateControl::Cqp) => s::ABOUT_CQP,
            Self::Rate(RateControl::Qvbr) => s::ABOUT_QVBR,
            Self::Bitrate => s::ABOUT_BITRATE,
            Self::MaxBitrate => s::ABOUT_MAX_BITRATE,
            Self::Qp => s::ABOUT_QP,
            Self::Quality => s::ABOUT_QUALITY,
            Self::Keyframe => s::ABOUT_KEYFRAME,
            Self::Preset => s::ABOUT_PRESET,
            Self::Profile => s::ABOUT_PROFILE,
            Self::LookAhead => s::ABOUT_LOOK_AHEAD,
            Self::PsychoVisual => s::ABOUT_PSYCHO_VISUAL,
            Self::AudioBitrate => s::ABOUT_AUDIO_BITRATE,
            Self::Marker => s::ABOUT_MARKER,
            Self::Retarget => s::ABOUT_RETARGET,
            Self::Hud => s::ABOUT_HUD,
            Self::Orbit => s::ABOUT_ORBIT,
            Self::Convergence => s::ABOUT_CONVERGENCE,
            Self::Interact => s::ABOUT_INTERACT,
            Self::CleanUp => s::ABOUT_CLEAN_UP,
            Self::CleanAge => s::ABOUT_CLEAN_AGE,
            Self::CleanSize => s::ABOUT_CLEAN_SIZE,
            Self::Buffer => s::ABOUT_BUFFER,
            Self::Memory => s::ABOUT_MEMORY,
            Self::Keep => s::ABOUT_KEEP,
            Self::Display => s::ABOUT_DISPLAY,
            Self::Layout => s::ABOUT_LAYOUT,
            Self::Meters => s::ABOUT_METERS,
            Self::Canvas => s::ABOUT_CANVAS,
            Self::Rounded => s::ABOUT_ROUNDED,
            Self::After => s::ABOUT_AFTER,
            Self::PerGame => s::ABOUT_PER_GAME,
            Self::Review => s::ABOUT_REVIEW,
            Self::CopySaved => s::ABOUT_COPY_SAVED,
            Self::Render => s::ABOUT_RENDER,
            Self::Encode => s::ABOUT_ENCODE,
            Self::Load => s::ABOUT_LOAD,
            Self::Dropped => s::ABOUT_DROPPED,
            Self::Priority => s::ABOUT_PRIORITY,
            Self::Bounds => s::ABOUT_BOUNDS,
            Self::Mono => s::ABOUT_MONO,
            Self::SeparateFile => s::ABOUT_SEPARATE_FILE,
            Self::DesktopSound => s::ABOUT_DESKTOP_SOUND,
            Self::Delay => s::ABOUT_DELAY,
            Self::Tracks => s::ABOUT_TRACKS,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::ALL;

    #[test]
    fn each_says_its_own_sentence() {
        let mut said: Vec<&str> = ALL.iter().map(|a| a.says()).collect();
        said.sort_unstable();
        said.dedup();
        assert_eq!(said.len(), ALL.len());
    }

    /// the quality level says which way is better on the encoder's own
    /// scale: higher on AMD's (and with Glint's pick), lower on x264's.
    #[test]
    fn the_quality_level_says_which_way_is_better_for_the_encoder() {
        use super::{About, EncoderChoice};
        let up = About::Quality.says_with(EncoderChoice::Auto);
        assert!(up.contains("higher numbers look better"), "{up}");
        assert_eq!(About::Quality.says_with(EncoderChoice::Amd), up);
        let down = About::Quality.says_with(EncoderChoice::X264);
        assert!(down.contains("lower numbers look better"), "{down}");
        // Nothing else turns with the encoder.
        for about in ALL.into_iter().filter(|a| *a != About::Quality) {
            assert_eq!(about.says_with(EncoderChoice::X264), about.says());
        }
    }
}
