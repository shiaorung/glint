//! The app's state and decisions, pure: messages from the window and the
//! service go in, commands for the shell come out. Nothing here touches a window,
//! the pipe, a file or a clock; `now` arrives with every message.

use std::time::Duration;

use glint_core::clock::Timestamp;
use glint_core::config::{Config, Corner, Overlay as OverlaySettings, limits};
use glint_core::hotkey::{Hotkey, Key as HotKey, Modifiers};
use glint_core::ipc::{HotkeyAction, Image, Preview, Request, Response, Status};
use glint_core::library::{Index, path_of};
use glint_core::profiles::{Profile, Profiles};
use glint_core::scene::Shape;
use glint_core::tokens::{EasingName, Tokens};
use glint_player::Playback;
use glint_ui::motion::{Glint, GlintKind};
use glint_ui::scene::Picture;

use crate::clips::{Clips, Do, Field, SCROLL_MAX_SHARE, Way};
use crate::coast::Scroller;
use crate::editor::{Editor, Loaded};
use crate::settings::Section;
use crate::studio::{Edit, Look, Studio};
use crate::system::{Pick, SystemState};
use crate::view::{Layout, Target};
use crate::writer::Change;

mod context_menu;
mod editing;
mod fields;
mod intro;
mod library;
mod mixer;
pub mod offer;
mod review;
mod scenes;
mod slides;
mod studio_tab;
mod welcome;

pub use intro::Intro;
pub use scenes::NameDraft;
pub use welcome::Tour;
mod search;
mod system;

pub use editing::{WHEEL_ROWS, us};

/// The three tabs.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum Tab {
    /// How clips look.
    #[default]
    Studio,
    /// The library.
    Clips,
    /// Everything else.
    System,
}

impl Tab {
    /// Left to right.
    pub const ALL: [Tab; 3] = [Tab::Studio, Tab::Clips, Tab::System];

    fn index(self) -> usize {
        Self::ALL.iter().position(|t| *t == self).unwrap_or(0)
    }
}

/// A key, as the app cares about it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    /// Tab.
    Tab,
    /// Arrows.
    Left,
    /// Arrows.
    Right,
    /// Arrows.
    Up,
    /// Arrows.
    Down,
    /// Enter.
    Enter,
    /// Escape.
    Escape,
    /// Delete.
    Delete,
    /// Backspace.
    Backspace,
    /// The space bar.
    Space,
    /// A letter, uppercase.
    Letter(char),
    /// A digit on the main row.
    Digit(u8),
    /// F1 to F24.
    F(u8),
    /// Anything a hotkey may use besides those (Home, Page Up, ...).
    Other(HotKey),
    /// The menu key: the selection's right-click menu.
    Menu,
}

/// Whether `key`, held down, acts again and again: what moves, erases or steps back
/// does; what turns something on or off, plays, opens or takes away acts once.
pub fn repeats(key: Key, mods: Mods) -> bool {
    match key {
        Key::Left | Key::Right | Key::Up | Key::Down | Key::Tab | Key::Backspace => true,
        Key::Other(k) => matches!(k, HotKey::PageUp | HotKey::PageDown),
        Key::Letter(c) => mods.ctrl && matches!(c, 'Z' | 'Y'),
        _ => false,
    }
}

/// The letter of a key: the one its layout prints on it (`printed`), else, where
/// that is of another script, the one at its place on a US keyboard. A key that prints
/// a sign has none: a French comma, where M is on a US one, is a comma.
pub fn letter(printed: Option<&str>, place: Option<char>) -> Option<char> {
    let mut chars = printed.unwrap_or_default().chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) if c.is_ascii() => c.is_ascii_alphabetic().then(|| c.to_ascii_uppercase()),
        _ => place,
    }
}

/// Modifier keys.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    /// Ctrl.
    pub ctrl: bool,
    /// Alt.
    pub alt: bool,
    /// Shift.
    pub shift: bool,
    /// Windows key.
    pub win: bool,
}

/// Something that happened.
#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    /// The pointer moved to `(x, y)` logical px.
    Pointer(f64, f64),
    /// The pointer left the window.
    PointerLeft,
    /// The modifier keys held changed.
    Held(Mods),
    /// The main button went down.
    Press,
    /// The main button came up.
    Release,
    /// The secondary button came up: a right-click's menu.
    Context,
    /// A key went down.
    Key(Key, Mods),
    /// The service is reachable, or not.
    Connected(bool),
    /// The service's state.
    Status(Box<Status>),
    /// Every profile.
    Profiles(Box<Profiles>),
    /// New preview frames.
    Preview(Box<Preview>),
    /// Each running source's levels since the last ask.
    Levels(Vec<glint_core::ipc::SourceLevel>),
    /// A game's reference frame was read (`None`: there is none).
    Reference(String, Option<Picture>),
    /// A picker could not be shown, or what it gave cannot be used.
    PickFailed,
    /// The folder picker closed with a choice, or without.
    FolderPicked(Option<String>),
    /// The image picker closed with a file, or without.
    ImagePicked(Option<String>),
    /// The slideshow folder picker closed with a folder, or without.
    SlidesPicked(Option<String>),
    /// The video picker closed with a file, or without.
    VideoPicked(Option<String>),
    /// A slideshow's folder listed: its pictures, by name, as paths.
    Slides {
        /// The folder.
        folder: String,
        /// Its pictures.
        files: Vec<String>,
    },
    /// A text source's words drawn, by their key and height; `None` when
    /// there was nothing to draw.
    Captioned {
        /// The words' key ([`glint_core::scene::Source::text_key`]).
        key: String,
        /// How tall they were drawn, px.
        px: u32,
        /// The drawing.
        picture: Option<Picture>,
    },
    /// An image source's first frame was read (`None`: it cannot be shown).
    Image(String, Option<Picture>),
    /// The service answered a request the app made.
    Answer(Response),
    /// Changed settings could not be written, and what the settings are without them.
    Unwritten(Vec<Change>, Box<Config>),
    /// A touchpad scrolled: `dy` logical px, positive down; the page follows it.
    Scroll(f64),
    /// The wheel turned by notches: `dy` logical px, positive down; the page glides
    /// there.
    Wheel(f64),
    /// Scrolled sideways, by a wheel or a touchpad: logical px, positive to the
    /// right.
    Sideways(f64),
    /// Text was typed (what the keys made, in the keyboard's layout).
    Text(String),
    /// The library index, from the service.
    Library(Box<Index>),
    /// A thumbnail was read (`None`: it cannot be shown), by its library path.
    Thumb(String, Option<Picture>),
    /// A library game's display name and icon were resolved.
    Identified(Box<crate::identities::Identity>),
    /// The local date today and yesterday, `YYYY-MM-DD`.
    Today(String, String),
    /// Windows' animation effects, read again when its settings changed: whether
    /// motion is reduced now.
    Reduced(bool),
    /// Glint was opened from outside on a place (the tray's Clips): it
    /// goes there as if its tab were pressed.
    Show(Tab),
    /// The open clip's saved edits, peaks and webcam size were read.
    EditorLoaded(Box<Loaded>),
    /// A filmstrip picture from a video file, at a time in it (µs), with its black
    /// bars ([`glint_core::media::Bgra::bars`]).
    Film(std::path::PathBuf, u64, Picture, (f64, f64)),
    /// A moment of a clip for Clips' hover scrub, at a time in it (µs).
    Moment(glint_core::library::ClipId, u64, Picture),
    /// The service answered a request to export this clip.
    ExportAnswer(glint_core::library::ClipId, Response),
    /// `presets.toml` as read (the seed when it is missing or unusable).
    Presets(Box<glint_core::presets::Presets>),
    /// Whether a webhook address is stored.
    Webhook(bool),
    /// These files went on the clipboard, or not.
    Copied(Vec<std::path::PathBuf>, bool),
    /// A clip's edits were kept beside it, or could not be.
    EditsSaved {
        /// The clip.
        id: glint_core::library::ClipId,
        /// Kept.
        saved: bool,
    },
    /// A render's trip to the webhook ended ([`Cmd::Send`]).
    Sent {
        /// The clip it is of.
        clip: glint_core::library::ClipId,
        /// Its file.
        path: std::path::PathBuf,
        /// The webhook took it.
        sent: bool,
    },
    /// The program picker closed with a file, or without.
    ExePicked(Pick, Option<String>),
    /// Whether Glint starts with Windows, as the registry says (`None`: not known).
    Startup(Option<bool>),
    /// What this PC is made of.
    Pc(crate::advice::Pc),
    /// The update check found a newer release.
    Newer {
        /// Its tag.
        tag: String,
        /// It was not answered yet, so it is offered.
        ask: bool,
    },
    /// How the update under way goes.
    Update(offer::Came),
    /// A webhook address was taken from the clipboard, or the clipboard held none.
    Pasted(bool),
    /// The window gained or lost the keyboard focus.
    Focused(bool),
    /// The GPU the window drew on went, and the open clip's player with it: nothing
    /// shows or sounds until there is one again.
    GpuGone,
    /// There is a GPU to draw on again.
    GpuBack,
    /// The window is asked to close, by the taskbar, its keys or the service.
    Closing,
    /// The window's shape, as Windows has it now: maximized, full screen.
    Shape {
        /// Maximized.
        maximized: bool,
        /// Full screen.
        full: bool,
    },
}

/// What the player shell does: the decoders and the sound follow these.
#[derive(Clone, Debug, PartialEq)]
pub enum Playing {
    /// Open this clip for playback.
    Open {
        /// The video file.
        path: std::path::PathBuf,
        /// Its audio tracks.
        tracks: usize,
        /// Another file to take the pictures from (the webcam file).
        pictures: Option<std::path::PathBuf>,
    },
    /// Close it.
    Close,
    /// Be at `position`, playing or not, at `speed`.
    Sync {
        /// Where.
        position: Duration,
        /// Playing.
        playing: bool,
        /// Media time per clock time: the transport's speed, times the piece's.
        speed: f32,
        /// Of `speed`, how much plays as tape, its pitch moving with it: a piece's
        /// speed when it does not keep its pitch, else 1.
        tape: f32,
    },
    /// Each track's gain, in file order.
    Gains(Vec<f32>),
    /// The piece crossing the one playing in a dissolve, on a second
    /// decoder of the same files: be at `position`, playing or not, as `Sync`.
    Other {
        /// Where.
        position: Duration,
        /// Playing.
        playing: bool,
        /// Media time per clock time.
        speed: f32,
        /// Of `speed`, how much plays as tape.
        tape: f32,
    },
    /// The second decoder still and silent.
    OtherOff,
    /// The decoders trade places at a dissolve's cut, each running on: the one
    /// playing the piece after the cut becomes the first.
    Swap,
    /// How loud each decoder plays, 0 to 1, as a dip or a dissolve fades them.
    Fade {
        /// The piece playing.
        this: f32,
        /// The piece crossing it.
        other: f32,
    },
}

/// Where a render is set up: the brief share panel, or the export
/// page in place of the editor. One is open at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Setup {
    /// The share panel under the head row's share button.
    Panel,
    /// The export page.
    Page,
}

/// What makes two presses a double click: how soon, and how near.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DoubleClick {
    /// The longest between the two presses.
    pub time: Duration,
    /// The furthest the second is from the first, across and down, logical px.
    pub reach: (f64, f64),
}

impl Default for DoubleClick {
    /// Windows' own defaults: half a second, within 4 px square.
    fn default() -> Self {
        Self {
            time: Duration::from_millis(500),
            reach: (2.0, 2.0),
        }
    }
}

/// What is full screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Full {
    /// The window, as it is, its tabs and all.
    Window,
    /// The open clip: the window full screen, the clip and its timeline filling it.
    Clip,
}

/// Something for the shell to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Cmd {
    /// Ask the service.
    Ask(Request),
    /// Play a cue.
    Cue(&'static str),
    /// Close the window (the service keeps running).
    Close,
    /// Minimize the window.
    Minimize,
    /// Maximize the window, or restore it if it is.
    Maximize,
    /// Make the window full screen, or leave full screen.
    FullScreen(bool),
    /// Let the OS move the window with the pointer.
    DragWindow,
    /// Open the folder picker.
    PickFolder,
    /// Read a game's reference frame.
    LoadReference(String),
    /// Open the image picker.
    PickImage,
    /// Open the folder picker for a slideshow.
    PickSlides,
    /// Open the video picker.
    PickVideo,
    /// List a slideshow folder's pictures, and say so with [`Msg::Slides`].
    ListSlides(String),
    /// Draw a text source's words `px` tall, and say so with [`Msg::Captioned`].
    Caption {
        /// The words' key.
        key: String,
        /// The words and their look.
        caption: glint_ui::text::Caption,
        /// How tall, px.
        px: u32,
    },
    /// Read an image source's first frame.
    LoadImage(String),
    /// Write the save hotkey into the config.
    SetSaveHotkey(String),
    /// Write the clips folder into the config.
    SetClipsFolder(String),
    /// Write the overlay's settings into the config.
    SetOverlay(Box<OverlaySettings>),
    /// First run is over; remember it.
    FirstRunDone,
    /// Find out what this PC is made of, and say so with [`Msg::Pc`].
    LookAtPc,
    /// Resolve these library games' names and icons, each answered with
    /// [`Msg::Identified`].
    Identify(Vec<crate::identities::Pair>),
    /// Read a library thumbnail: `key` names it back in [`Msg::Thumb`].
    LoadThumb {
        /// Its library path.
        key: String,
        /// Its file.
        path: std::path::PathBuf,
    },
    /// The player.
    Player(Playing),
    /// Read the open clip's edit list, peaks and webcam size ([`Msg::EditorLoaded`]).
    LoadEditor {
        /// The clip.
        id: glint_core::library::ClipId,
        /// Its video file.
        video: std::path::PathBuf,
    },
    /// Read a small picture of each keyframe of a video file ([`Msg::Film`]).
    LoadFilm {
        /// The file.
        video: std::path::PathBuf,
    },
    /// Read a few moments of a clip, spread over it, for Clips' hover scrub
    /// ([`Msg::Moment`]).
    LoadMoments {
        /// The clip.
        id: glint_core::library::ClipId,
        /// Its file.
        video: std::path::PathBuf,
        /// Its card's picture, logical px: each moment is fitted inside it.
        fit: (f64, f64),
    },
    /// Read `presets.toml` ([`Msg::Presets`]).
    LoadPresets,
    /// Set the named preset's size cap in `presets.toml`, keeping the rest of the
    /// file as it is, then read it again ([`Msg::Presets`]); when it
    /// cannot be kept, the app's own choice stands for the session.
    SetCap {
        /// The preset's name.
        preset: String,
        /// Its cap, MB.
        size_mb: f64,
    },
    /// Ask Credential Manager whether a webhook address is stored ([`Msg::Webhook`]).
    LoadWebhook,
    /// Put files on the clipboard, to paste as files ([`Msg::Copied`]).
    CopyFiles(Vec<std::path::PathBuf>),
    /// Hand files to the pointer, to be dropped on another window as copies. The
    /// originals stay.
    DragFiles(Vec<std::path::PathBuf>),
    /// Show a file in Explorer.
    Reveal(std::path::PathBuf),
    /// Send a clip's render to the stored webhook ([`Msg::Sent`]).
    Send {
        /// The clip it is of.
        clip: glint_core::library::ClipId,
        /// Its file.
        path: std::path::PathBuf,
    },
    /// Write a section of the config.
    SetSection(Box<Section>),
    /// Open the program picker ([`Msg::ExePicked`]).
    PickExe(Pick),
    /// Start with Windows, or stop ([`Msg::Startup`] with the result).
    SetStartup(bool),
    /// Open the releases page.
    OpenRelease,
    /// The release of this tag was offered and answered: it is not offered again.
    Offered(String),
    /// Bring the newer Glint's setup ([`Msg::Update`] says how it goes).
    BringUpdate,
    /// Leave the one that is coming.
    LeaveUpdate,
    /// Run the setup that came: it closes this Glint.
    RunUpdate,
    /// Take the clipboard's text into what is being typed ([`Msg::Text`]).
    PasteText,
    /// Take a webhook address from the clipboard and store it ([`Msg::Pasted`]).
    PasteWebhook,
    /// Forget the stored webhook address ([`Msg::Webhook`]).
    ClearWebhook,
    /// Open the logs folder.
    OpenLogs,
}

/// Cue names (tokens `sfx.cue.*`).
pub mod cue {
    /// A tab or a selection changed.
    pub const SELECT: &str = "select";
    /// A switch turned on.
    pub const ON: &str = "on";
    /// A switch turned off.
    pub const OFF: &str = "off";
    /// A change was applied.
    pub const CONFIRM: &str = "confirm";
    /// Something was removed (and can be undone).
    pub const DELETE: &str = "delete";
    /// A marker was set or taken away.
    pub const MARKER: &str = "marker";
    /// Something did not happen (an export failed).
    pub const FAILED: &str = "failed";
    /// The save keys were pressed.
    pub const PRESS: &str = "press";
    /// A clip was saved.
    pub const SAVED: &str = "saved";
    /// The intro's glint pulses.
    pub const INTRO: &str = glint_ui::motions::INTRO_CUE;
}

/// The first-run steps, done by doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FirstRun {
    /// What Glint does.
    Hello,
    /// A few questions.
    Ask,
    /// The settings recommended from the answers and the PC.
    Advice,
    /// Press the key combination to save clips with.
    Hotkey,
    /// Keep or pick the clips folder.
    Folder,
    /// Start with Windows, or not.
    Startup,
    /// How it is used.
    Guide,
}

/// Studio's chooser: the games it offers to edit, in order, and the rows a line
/// is drawn above, parting the groups.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Chooser {
    /// The games, the default profile (an empty exe) last.
    pub games: Vec<glint_core::profiles::Seen>,
    /// The rows a line parts from the one before.
    pub lines: Vec<usize>,
}

/// What Studio's open popover holds: what is chosen once and
/// left, behind a button.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Popover {
    /// The games to edit, from the edited game's name.
    Games,
    /// The kinds of source that can be added.
    Add,
    /// The apps whose window can be added, from Add's Window.
    Windows,
    /// The video capture devices that can be added.
    Devices,
    /// The displays that can be added, from Add's Display while there is more
    /// than one to choose from.
    Displays,
    /// What the selected source can capture, from its lens.
    Captures,
    /// The apps with sound open that can be recorded, from Add's
    /// Sound.
    Sounds,
    /// The selected text source's words and look, from the lens.
    Words,
    /// The selected slideshow's pace and order, from the lens.
    Slides,
    /// The selected color source's picker, from the lens's swatch: the hue
    /// it shows, in degrees, kept while the color is a grey (which has none).
    Color {
        /// Degrees, 0 to 360.
        hue: u16,
    },
    /// The edited game's size and rate, and the live preview's.
    Video,
    /// A mixer strip's settings: whose it is, mono, balance and delay.
    Strip(glint_core::mixer::Source),
    /// The shown scene's name, its place in the row, and remove, from
    /// its segment.
    Scene,
    /// The selected source's transform as numbers, from the lens.
    Transform,
}

/// What the window shows now that the service is asked for again and again.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Wishes {
    /// Studio's live preview, and how.
    pub previews: Option<crate::studio::PreviewPlan>,
    /// The mixer's levels.
    pub levels: bool,
    /// The sources there are to add: Studio's pickers and System's names read them.
    pub sources: bool,
}

/// A tab switch in progress.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wipe {
    /// The tab left.
    pub from: Tab,
    /// Where the selection was along the tabs when it started: a tab's index, or
    /// between two when it was still gliding, so a switch during a switch glides on
    /// from there.
    pub start: f64,
    /// Where the drop's back was then, so it carries on from there too.
    pub back: f64,
    /// When it started.
    pub at: Timestamp,
    /// From the keyboard: faster.
    pub keyboard: bool,
}

/// The app's state.
#[derive(Clone, Debug)]
pub struct App {
    /// The tab shown.
    pub tab: Tab,
    /// The tab switch under way.
    pub wipe: Option<Wipe>,
    /// The service is there and answers: what it last said still holds.
    pub connected: bool,
    /// The service's last state (first paint comes from the cache).
    pub status: Option<Status>,
    /// The service's profiles.
    pub profiles: Option<Profiles>,
    /// Studio.
    pub studio: Studio,
    /// The game's newest frame.
    pub game_frame: Option<Picture>,
    /// The camera's newest frame.
    pub webcam_frame: Option<Picture>,
    /// Each shown display's and window's newest frame, by capture key.
    pub capture_frames: std::collections::BTreeMap<String, Picture>,
    /// A picture of each color the sources show, by `#RRGGBB`.
    pub color_pictures: std::collections::BTreeMap<String, Picture>,
    /// Each text source's words drawn, by key, with how tall they were drawn.
    pub text_pictures: std::collections::BTreeMap<String, (u32, Picture)>,
    /// The words asked to be drawn and not back yet, by key, at their height.
    captions_asked: std::collections::BTreeMap<String, u32>,
    /// A text source's words being typed.
    pub words: Option<WordsDraft>,
    /// The shown scene's name being typed.
    pub scene_name: Option<NameDraft>,
    /// Each slideshow folder's pictures, by folder; `None` while being listed.
    slide_lists: std::collections::BTreeMap<String, Option<Vec<String>>>,
    /// Each slideshow's place in time here, by its key, with the pace it was
    /// placed at.
    show_clocks: std::collections::BTreeMap<
        String,
        (glint_core::scene::ShowClock, glint_core::scene::Slides),
    >,
    /// The edited game's reference frame, and its exe.
    pub reference: Option<(String, Option<Picture>)>,
    /// The overlay's preview as last drawn, by what it was drawn from: a
    /// memo, so a still page does not draw it again each frame.
    pub(crate) overlay_drawn: crate::view::Drawn,
    /// The text runs the frames before shaped, by what each was shaped from:
    /// a memo, so a still page does not shape its words each frame.
    pub(crate) runs: crate::view::Runs,
    /// The fonts this PC has for the app's words, by name, Glint's own first.
    pub faces: Vec<&'static str>,
    /// The theme's colors, on their way when another is chosen.
    worn: crate::worn::Worn,
    /// Image sources' first frames, by path (`None`: loading, or unreadable).
    pub images: std::collections::BTreeMap<String, Option<Picture>>,
    /// First run, while it lasts.
    pub first_run: Option<FirstRun>,
    /// What it holds beside its step.
    pub tour: Tour,
    /// What this PC is made of, once it was looked at.
    pub pc: crate::advice::Pc,
    /// When the current first-run step began.
    pub step_at: Timestamp,
    /// The save hotkey shown (and chosen during first run).
    pub hotkey: String,
    /// The clips folder shown.
    pub folder: String,
    /// The overlay's settings shown and edited on the System tab.
    pub overlay: OverlaySettings,
    /// The config as read at start and changed since on the System tab. The
    /// overlay, the clips folder and the save hotkey are kept above, as first run
    /// and the overlay card use them.
    pub config: Config,
    /// The System tab's own state.
    pub system: SystemState,
    /// The newer Glint found, and its card.
    pub offer: offer::Offer,
    /// A field's menu, open.
    pub menu: Option<crate::field::Menu>,
    /// A right-click's menu, open.
    pub context: Option<crate::context::Context>,
    /// An icon-only control's tip: what the pointer rests on.
    pub tooltip: crate::tooltip::Tooltip,
    /// What is heard of a clip is silenced, its level kept.
    pub listen_muted: bool,
    /// The window is maximized, as Windows last said.
    pub maximized: bool,
    /// What is full screen, if anything.
    pub full: Option<Full>,
    /// How frosted Studio's canvas is, 0 to 1: over while its picture is not live
    /// (Glint or its service away), cleared as it is again. `None`: clear, and never moved.
    pub frost: Option<glint_ui::motion::Tween>,
    /// A value being typed into a field.
    pub typing: Option<crate::field::Typing>,
    /// The Clips tab.
    pub clips: Clips,
    /// Each library game's display name and icon.
    pub games: crate::identities::Identities,
    /// The open clip's playback.
    pub playback: Playback,
    /// The open clip's newest frame, when the player shell has one.
    pub player_frame: Option<Picture>,
    /// When the open clip's first picture came; it comes over the thumbnail from
    /// then on.
    pub pictured: Option<Timestamp>,
    /// The open clip stands at its start, its first picture on its way
    /// ([`crate::opening`]).
    pub opening: bool,
    /// The clip over the library closed: what the hand is over now is not yet found.
    uncovered: bool,
    /// The controls over a clip full screen.
    pub controls: crate::theatre::Controls,
    /// The crossing piece's frame, in a dissolve.
    pub other_frame: Option<Picture>,
    /// The open clip's editor.
    pub editor: Option<Editor>,
    /// An export still running whose clip was closed: heard to its end, and found
    /// again when the clip is opened.
    pub away: Option<(glint_core::library::ClipId, crate::editor::Export)>,
    /// The renders on their way to the webhook, and those the open clip's button shows
    /// how they went.
    pub trips: Vec<crate::editor::Trip>,
    /// Edits on their way to the files beside their clips.
    saving: std::collections::BTreeMap<glint_core::library::ClipId, editing::Saving>,
    /// Where a clip can be shared, as `presets.toml` last said.
    pub presets: glint_core::presets::Presets,
    /// Where the editor's render button sends a clip: `None` for an export as
    /// edited, else the share preset's place. Kept from clip to clip.
    pub render_to: Option<usize>,
    /// How the export page makes the render: the chosen destination's
    /// own until changed there; each destination starts from its own again.
    pub output: glint_core::presets::Output,
    /// A webhook address is stored, so a render can be sent.
    pub webhook: bool,
    /// A copy was pressed for, and the clipboard does not have it yet.
    copying: bool,
    /// The pointer, logical px.
    pub pointer: (f64, f64),
    /// The pointer as a light on the glass: it comes and goes with it.
    pub hand: glint_ui::hand::Hand,
    /// The modifier keys held: Shift turns a source freely, and with Ctrl it picks
    /// several clips.
    pub held: Mods,
    /// The card pressed, until it is let go or dragged.
    grab: Option<Grab>,
    /// The control under the pointer, if it can act: what is lit and
    /// lifted. `Target::None` over a disabled one, which takes no hover.
    pub hover: Target,
    /// What the pointer is over, whether it can act or not: its tip names it.
    under: Target,
    /// The page and how far it was scrolled when the hover was last looked for
    /// under a scroll.
    scroll_seen: Option<(Tab, f64)>,
    /// What the main button went down on.
    pub pressed: Option<Target>,
    /// Keyboard focus, shown with a ring.
    pub focus: Option<Target>,
    /// The panel's glint pass (selection, apply).
    pub glint: Glint,
    /// The last applied change and when, for the apply pulse.
    pub applied: Option<(bool, Timestamp)>,
    /// A dragged source's glide onto the line its snap takes and off it.
    pub magnet: crate::magnet::Magnet,
    /// Each snap guide's light, fading in as its snap takes and out as it lets go.
    pub guides: crate::keyed::Springs<glint_core::studio::Guide>,
    /// Replace travel and overshoot with fades.
    pub reduced: bool,
    /// The game Studio edits, when one was chosen (empty: the default profile);
    /// `None` follows the captured game, else the one last seen.
    pub chosen: Option<String>,
    /// What Studio stays on though its capture ended (empty: the default profile),
    /// until one is chosen, a game starts or Studio is opened again: nothing the
    /// user is editing changes to another game's under their hand.
    stays: Option<String>,
    /// The service said its state itself: before, it is what the last run kept.
    told: bool,
    /// How far Studio's list is scrolled, px.
    pub studio_scroll: f64,
    /// Studio's open popover: the games, the sources to add, the game's
    /// video, or a mixer strip's settings.
    pub popover: Option<Popover>,
    /// What is typed with the chooser open: it narrows the games to those whose
    /// name holds it or whose program starts with it. Empty when the chooser is
    /// closed.
    pub game_filter: String,
    /// What the keyboard opened Studio's popover from: it goes back there.
    opened_from: Option<Target>,
    /// The Clips tab's arrangement popover.
    pub arranger: crate::arrange::Arranger,
    /// The wall clock at one instant of the app's clock, ms since 1970 UTC: the
    /// shell's reading, so a clip's opening is stamped without the app reading a
    /// clock. `None` until the shell gives one.
    pub wall: Option<(Timestamp, i64)>,
    /// Clips saved after this were not under review yet, ms since 1970 UTC; `None`
    /// before the first.
    pub reviewed_ms: Option<i64>,
    /// A review to show once the service has said what there is.
    review: Option<review::Due>,
    /// The Island as the library's search: how grown it is, on the
    /// search's spring, toward [`App::seek_shows`].
    pub seek: crate::reveal::Reveal,
    /// The theme the window is drawn in, as the shell last gave it: where the
    /// sky's lights stand, so each reads the part of a picture nearest it.
    pub theme: glint_core::tokens::Theme,
    /// Where the search was last going, so a change starts its spring.
    seek_open: bool,
    /// Each source's meter, by `mixer::Source::id`.
    pub levels: std::collections::BTreeMap<String, glint_ui::meter::Needles>,
    /// The window has the keyboard focus: the user is here, not in a game.
    pub focused: bool,
    /// The Island: Glint's navigation.
    pub island: crate::island::Island,
    /// Studio's sources on their way in or out.
    pub sources: crate::reveal::Reveal,
    /// The pill over Studio's scenes, gliding to the scene shown.
    pub scene_pill: glint_ui::pill::Pill,
    /// The light on System's list, gliding to the page shown.
    pub page_pill: glint_ui::pill::Pill,
    /// Each segmented control's choice, a drop of glass.
    pub segmented: crate::liquid::Segmented,
    /// Clips' hover scrub: the card rested on and its moments.
    pub scrub: crate::scrub::Scrub,
    /// The Island as a search: one question over everything.
    pub palette: crate::palette::Palette,
    /// The source the pointer points at, on the canvas or by its row:
    /// outlined on the canvas, its row lit.
    pub pointed: Option<usize>,
    /// The picture the sky last read in Clips, by its key: another one is read at
    /// once.
    pub glow_from: Option<u64>,
    /// The color picked last and the saturation it was given: black keeps none to read
    /// back.
    pub(crate) shade: Option<(String, f32)>,
    /// The hues Studio's canvas lends the sky's lights.
    pub glow: crate::glow::Glow,
    /// The light the picture in view casts round it: Studio's canvas,
    /// the open clip; read when the sky's lights are.
    pub backlight: crate::glow::Backlight,
    /// Clips' cards lifting toward the hand.
    pub lift: crate::keyed::Springs<String>,
    /// The light of Clips' one lit card, coming and going.
    pub lit: crate::keyed::Springs<String>,
    /// Clips' chosen card's edge coming and going.
    pub marked: crate::keyed::Springs<String>,
    /// Clips' chosen card's lens coming and going, while no other card under the
    /// hand has it.
    pub chosen_lens: crate::keyed::Springs<String>,
    /// The hand's card's lens, on the lift's spring: it comes with the lift, but on a
    /// card that came under a still hand, where it waits for the hand to move.
    pub(crate) hand_lens: crate::keyed::Springs<String>,
    /// Every control answering the hand: pressed in, lifted, its wash.
    pub touch: crate::touch::Touch,
    /// What comes and goes, both ways: menus and popovers growing from
    /// what opened them, Studio's lens out of its source, its
    /// selection, the tip, a page, the toast; each going from where it last was.
    pub presence: crate::presence::Presence,
    /// Each switch's thumb, gliding when its setting turns.
    pub flips: crate::keyed::Springs<Target>,
    /// An open menu's lit line, its light coming and going.
    pub lines: crate::keyed::Springs<Target>,
    /// The export panel's rows that come and go.
    pub grows: crate::keyed::Grows,
    /// Each slider's bar, grown to the hand.
    pub grips: crate::keyed::Springs<Target>,
    /// What makes two presses a double click, as Windows has it.
    pub double_click: DoubleClick,
    /// The last press on the window's top strip: when and where.
    strip_press: Option<(Timestamp, (f64, f64))>,
    /// The keyboard's ring, gliding from control to control.
    pub ring: crate::ring::Ring,
    /// Pages gliding where the wheel sent them.
    pub coasts: crate::coast::Coasts,
    /// Seconds on the sky's ambient clock: it runs only while
    /// [`App::ambient`], so the sky's lights drift while someone looks and costs nothing
    /// while they play.
    pub sky: f64,
    /// When the ambient clock last advanced.
    sky_at: Option<Timestamp>,
    /// The intro, while it plays.
    pub intro: Option<intro::Intro>,
    serial: u64,
}

/// Words drawn by the shell, as a picture keyed by what they say and how tall.
pub fn caption_picture(key: &str, px: u32, drawn: glint_ui::text::Captioned) -> Picture {
    let id = key
        .bytes()
        .chain(px.to_le_bytes())
        .fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
        });
    Picture {
        key: 0xC3_0000_0000_0000 | (id & 0xFFFF_FFFF_FFFF),
        width: drawn.width,
        height: drawn.height,
        bgra: drawn.bgra.into(),
    }
}

/// A text source's words being typed. The source shows them as they are
/// typed; Enter keeps them as one step, Escape puts back what was there.
#[derive(Clone, Debug, PartialEq)]
pub struct WordsDraft {
    /// The source's place in the scene.
    pub index: usize,
    /// Its words before typing began.
    pub before: String,
    /// Nothing typed yet: the words show chosen, and the first key replaces them.
    pub fresh: bool,
}

/// A color as a picture: one pixel, stretched over its place.
pub(crate) fn color_picture(color: &str) -> Picture {
    let [r, g, b, _] = glint_core::scene::parse_color(color);
    Picture {
        key: 0xC0_0000_0000_0000 | (u64::from(r) << 16) | (u64::from(g) << 8) | u64::from(b),
        width: 1,
        height: 1,
        bgra: std::sync::Arc::from([b, g, r, 255]),
    }
}

/// Texels a side of the picker's square: stretched, the gradient stays smooth.
const SHADE_TEXELS: u32 = 32;
/// Texels along the picker's hue strip.
const HUE_TEXELS: u32 = 64;

/// The color picker's square at `hue` (degrees): saturation across, value up.
pub(crate) fn shade_picture(hue: u16) -> Picture {
    let n = SHADE_TEXELS;
    let last = (n - 1) as f32;
    let mut bgra = Vec::with_capacity((n * n * 4) as usize);
    for y in 0..n {
        for x in 0..n {
            let [r, g, b] = glint_core::scene::rgb_of_hsv(
                f32::from(hue),
                x as f32 / last,
                1.0 - y as f32 / last,
            );
            bgra.extend_from_slice(&[b, g, r, 255]);
        }
    }
    Picture {
        key: 0xC1_0000_0000_0000 | u64::from(hue),
        width: n,
        height: n,
        bgra: bgra.into(),
    }
}

/// The color picker's hue strip: every hue, full and bright, left to right.
pub(crate) fn hue_picture() -> Picture {
    let n = HUE_TEXELS;
    let mut bgra = Vec::with_capacity((n * 4) as usize);
    for x in 0..n {
        let [r, g, b] = glint_core::scene::rgb_of_hsv(360.0 * x as f32 / (n - 1) as f32, 1.0, 1.0);
        bgra.extend_from_slice(&[b, g, r, 255]);
    }
    Picture {
        key: 0xC2_0000_0000_0000,
        width: n,
        height: 1,
        bgra: bgra.into(),
    }
}

fn picture(image: Image, key: u64) -> Picture {
    Picture {
        key,
        width: image.width,
        height: image.height,
        bgra: image.bgra.into(),
    }
}

impl App {
    /// The app as last seen: the cached state if there is one, else first run.
    pub fn new(
        status: Option<Status>,
        profiles: Option<Profiles>,
        first_run: bool,
        now: Timestamp,
    ) -> Self {
        let mut app = Self {
            tab: Tab::Studio,
            wipe: None,
            connected: false,
            status: None,
            profiles: None,
            studio: Studio::new(Profile::default()),
            game_frame: None,
            webcam_frame: None,
            capture_frames: std::collections::BTreeMap::new(),
            color_pictures: std::collections::BTreeMap::new(),
            text_pictures: std::collections::BTreeMap::new(),
            captions_asked: std::collections::BTreeMap::new(),
            words: None,
            scene_name: None,
            slide_lists: std::collections::BTreeMap::new(),
            show_clocks: std::collections::BTreeMap::new(),
            reference: None,
            overlay_drawn: crate::view::Drawn::default(),
            runs: crate::view::Runs::default(),
            faces: vec![glint_ui::text::FAMILY],
            worn: crate::worn::Worn::default(),
            images: std::collections::BTreeMap::new(),
            first_run: first_run.then_some(FirstRun::Hello),
            tour: Tour::new(&Config::default()),
            pc: crate::advice::Pc::default(),
            step_at: now,
            hotkey: "Alt+F10".into(),
            folder: String::new(),
            overlay: OverlaySettings::default(),
            config: Config::default(),
            system: SystemState::default(),
            offer: offer::Offer::default(),
            menu: None,
            context: None,
            tooltip: crate::tooltip::Tooltip::default(),
            listen_muted: false,
            maximized: false,
            full: None,
            frost: None,
            typing: None,
            clips: Clips::default(),
            games: crate::identities::Identities::default(),
            playback: Playback::default(),
            player_frame: None,
            pictured: None,
            opening: false,
            uncovered: false,
            controls: crate::theatre::Controls::default(),
            other_frame: None,
            editor: None,
            away: None,
            trips: Vec::new(),
            saving: std::collections::BTreeMap::new(),
            presets: glint_core::presets::Presets::default(),
            render_to: None,
            output: glint_core::presets::Output::of(None),
            webhook: false,
            copying: false,
            pointer: (0.0, 0.0),
            hand: glint_ui::hand::Hand::default(),
            held: Mods::default(),
            grab: None,
            hover: Target::None,
            under: Target::None,
            scroll_seen: None,
            pressed: None,
            focus: None,
            glint: Glint::default(),
            applied: None,
            magnet: crate::magnet::Magnet::default(),
            guides: crate::keyed::Springs::default(),
            reduced: false,
            chosen: None,
            stays: None,
            told: false,
            studio_scroll: 0.0,
            popover: None,
            game_filter: String::new(),
            opened_from: None,
            arranger: crate::arrange::Arranger::default(),
            wall: None,
            reviewed_ms: None,
            review: None,
            seek: crate::reveal::Reveal::default(),
            theme: glint_core::tokens::Theme::Dark,
            seek_open: false,
            levels: std::collections::BTreeMap::new(),
            focused: true,
            island: crate::island::Island::default(),
            sources: crate::reveal::Reveal::default(),
            scene_pill: glint_ui::pill::Pill::default(),
            page_pill: glint_ui::pill::Pill::default(),
            segmented: crate::liquid::Segmented::default(),
            scrub: crate::scrub::Scrub::default(),
            palette: crate::palette::Palette::default(),
            pointed: None,
            glow_from: None,
            shade: None,
            glow: crate::glow::Glow::default(),
            backlight: crate::glow::Backlight::default(),
            lift: crate::keyed::Springs::default(),
            lit: crate::keyed::Springs::default(),
            marked: crate::keyed::Springs::default(),
            chosen_lens: crate::keyed::Springs::default(),
            hand_lens: crate::keyed::Springs::default(),
            touch: crate::touch::Touch::default(),
            presence: crate::presence::Presence::default(),
            flips: crate::keyed::Springs::default(),
            lines: crate::keyed::Springs::default(),
            grows: crate::keyed::Grows::default(),
            grips: crate::keyed::Springs::default(),
            double_click: DoubleClick::default(),
            strip_press: None,
            ring: crate::ring::Ring::default(),
            coasts: crate::coast::Coasts::default(),
            sky: 0.0,
            sky_at: None,
            intro: None,
            serial: 0,
        };
        if let Some(status) = status {
            app.take_status(status);
        }
        if let Some(profiles) = profiles {
            app.take_profiles(profiles);
        }
        app
    }

    fn take_status(&mut self, status: Status) {
        if let Some(e) = &status.encoder {
            self.studio.config_fps = e.fps.max(1);
        }
        if let Some(save) = status
            .hotkeys
            .iter()
            .find(|h| h.action == HotkeyAction::Save)
            && self.first_run.is_none()
            && self.system.binding.is_none()
        {
            self.hotkey.clone_from(&save.combo);
        }
        if self.folder.is_empty() {
            self.folder.clone_from(&status.clips_root);
        }
        self.studio.displays.clone_from(&status.displays);
        self.studio.windows.clone_from(&status.windows);
        self.studio.devices.clone_from(&status.devices);
        self.studio.sounding.clone_from(&status.sounding);
        self.studio.webcam_camera = status
            .webcam
            .as_ref()
            .filter(|w| w.live)
            .map(|w| w.device.clone());
        self.status = Some(status);
    }

    /// The keys for `action` that another program holds, as the service last said.
    pub(crate) fn taken(&self, action: HotkeyAction) -> Option<&str> {
        let status = self.status.as_ref()?;
        let keys = status.hotkeys.iter().find(|h| h.action == action)?;
        (!keys.registered && !keys.combo.is_empty()).then_some(keys.combo.as_str())
    }

    /// Whether another program holds the save keys the welcome shows: with them no
    /// clip would be saved, so it does not go on.
    pub(crate) fn save_keys_taken(&self) -> bool {
        self.taken(HotkeyAction::Save) == Some(self.hotkey.as_str())
    }

    fn take_profiles(&mut self, profiles: Profiles) {
        // Stored first: which game is edited may depend on the games seen.
        self.profiles = Some(profiles);
        self.show_profile();
    }

    /// Studio is on the profile it edits, as the service has it. Not while a slider of
    /// Studio's is held: what it moved is here alone until it is let go, as with a
    /// source dragged, and goes to the profile it was moved in.
    pub(crate) fn show_profile(&mut self) {
        let held = matches!(
            self.pressed,
            Some(
                Target::Opacity(_)
                    | Target::Shade(..)
                    | Target::Hue(_)
                    | Target::Fader(..)
                    | Target::Balance(_)
            )
        );
        if held {
            return;
        }
        let (exe, name) = (self.editing_exe(), self.editing_name());
        let Some(profiles) = &self.profiles else {
            return;
        };
        let mut profile = profiles.for_exe(&exe).into_owned();
        if profile.exe.is_empty() && !exe.is_empty() {
            // The game follows the default until its first edit makes it its own.
            profile = Profile::for_game(exe, name, &profile);
        }
        self.type_on(&mut profile);
        self.studio.replace(profile);
    }

    fn send_profile(&mut self, edit: Edit, now: Timestamp) -> Vec<Cmd> {
        match edit {
            Edit::None => Vec::new(),
            Edit::Scene | Edit::Output => {
                self.applied = Some((edit == Edit::Output, now));
                vec![Cmd::Ask(Request::SetProfile(Box::new(
                    self.studio.profile.clone(),
                )))]
            }
        }
    }

    /// What is being typed, wherever that is, is kept, as a press elsewhere keeps it.
    fn keep_typed(&mut self, now: Timestamp) -> Vec<Cmd> {
        let mut out = self.commit_typing(now);
        out.extend(self.commit_words(now));
        out.extend(self.commit_name(now));
        out.extend(self.commit_title(now));
        out.extend(self.keep_clip_text(now));
        out
    }

    fn switch(&mut self, tab: Tab, keyboard: bool, now: Timestamp, tokens: &Tokens) -> Vec<Cmd> {
        if tab == self.tab {
            // The place shown, chosen again: the Island closes, nothing more.
            self.island.set_open(false, now, tokens, self.reduced);
            return Vec::new();
        }
        // A drag ends here, as if let go: out of sight nothing follows the hand. What
        // was typed is kept; a menu or a popover closes; the Island sends its comet
        // round.
        let mut out = self.end_held(now);
        out.extend(self.keep_typed(now));
        self.menu = None;
        self.popover = None;
        self.context = None;
        // The open clip's export panel and transition menu are too,
        // at once: their pictures go from where they were.
        if self.editor.as_ref().is_some_and(|e| e.panel) {
            out.extend(self.export_setup(Setup::Panel, false, false, now, tokens));
        }
        if let Some(e) = self.editor.as_mut() {
            e.panel_motion = crate::reveal::Reveal::default();
            e.knob = None;
        }
        self.island.navigated(now, tokens, self.reduced, keyboard);
        // A clip playing pauses where it is: what is not shown is not heard.
        // It stays open there, to go on with on coming back.
        if self.tab == Tab::Clips && self.playback.transport.playing {
            self.playback.transport.pause(now);
            out.push(self.sync(now));
        }
        // A glide turned on its way carries on from where its front and back are.
        let (back, front) = self.tab_span(tokens, now);
        self.wipe = Some(Wipe {
            from: self.tab,
            start: front,
            back,
            at: now,
            keyboard,
        });
        self.tab = tab;
        out.push(Cmd::Cue(cue::SELECT));
        // Opened again, Studio is on what is captured now, or was last.
        if tab == Tab::Studio && self.stays.take().is_some() {
            out.extend(self.follow());
        }
        out
    }

    /// The selection's glide along the tabs at `now`: where it started, where it goes
    /// (tab indices) and how far it has gone, eased, 0 to 1.
    pub fn tab_glide(&self, tokens: &Tokens, now: Timestamp) -> (f64, f64, f64) {
        let to = Tab::ALL.iter().position(|t| *t == self.tab).unwrap_or(0) as f64;
        match self.wipe {
            Some(w) => {
                let length = wipe_length(tokens, w.keyboard).as_secs_f64().max(1e-6);
                let raw = now.saturating_since(w.at).as_secs_f64() / length;
                let k = tokens.ease(EasingName::Standard).ease(raw.clamp(0.0, 1.0));
                (w.start, to, k)
            }
            None => (to, to, 1.0),
        }
    }

    /// Where the tabs' selection's back and front are at `now`, as tab indices:
    /// the front takes `motion.liquid.tween` of the glide's time, the back all
    /// of it, never more than `motion.liquid.reach` behind.
    pub fn tab_span(&self, tokens: &Tokens, now: Timestamp) -> (f64, f64) {
        let to = Tab::ALL.iter().position(|t| *t == self.tab).unwrap_or(0) as f64;
        let Some(w) = self.wipe else {
            return (to, to);
        };
        let length = wipe_length(tokens, w.keyboard).as_secs_f64().max(1e-6);
        let raw = (now.saturating_since(w.at).as_secs_f64() / length).clamp(0.0, 1.0);
        let ease = tokens.ease(EasingName::Standard);
        let q = &tokens.motion.liquid;
        let front = w.start + (to - w.start) * ease.ease((raw / q.tween).min(1.0));
        let back = w.back + (to - w.back) * ease.ease(raw);
        (back.clamp(front - q.reach, front + q.reach), front)
    }

    /// How open Studio's sources are at `now`: 0 closed into their
    /// button, 1 open as the list, a little past either end while they settle.
    pub fn sources_open(&self, now: Timestamp) -> f64 {
        let shown = self.config.window.shows(glint_core::config::Panel::Sources);
        self.sources.value(shown, now)
    }

    /// What the service is asked for now: nothing for a window that is `hidden`
    /// (minimized), however the canvas and the meters are set to run.
    pub fn wishes(&self, layout: &Layout, hidden: bool) -> Wishes {
        if hidden {
            return Wishes::default();
        }
        // Away with the canvas frosted, no preview is asked for.
        let canvas = self.tab == Tab::Studio && self.first_run.is_none() && self.canvas_runs();
        Wishes {
            previews: canvas.then(|| self.preview_plan()),
            levels: self.wants_levels(layout),
            sources: matches!(self.tab, Tab::Studio | Tab::System),
        }
    }

    /// Whether the service should measure levels now: while Studio
    /// shows a sound to meter and someone is here to see it. Alt-tabbed away, nothing
    /// is measured, sent or drawn for the meters.
    pub fn wants_levels(&self, layout: &Layout) -> bool {
        self.tab == Tab::Studio
            && self.first_run.is_none()
            && self.meters_run()
            && !layout.studio.strips.is_empty()
    }

    /// Whether the meters run now: while the window has focus, or in the
    /// background too where the config says so. A minimized window asks for none:
    /// the shell sees to that.
    pub fn meters_run(&self) -> bool {
        self.focused || self.config.studio.meters == glint_core::config::Runs::Always
    }

    /// Whether an open clip is on screen: the Clips tab with one open, and not on
    /// its way out.
    fn clip_shown(&self) -> bool {
        self.tab == Tab::Clips && self.first_run.is_none() && self.clips.showing().is_some()
    }

    /// Whether the window shows no chrome: the clip full screen fills it.
    pub fn bare(&self) -> bool {
        self.full == Some(Full::Clip) && self.clip_shown()
    }

    /// Makes `full` what is full screen, asking Windows only where the window's own
    /// state changes.
    pub(crate) fn set_full(&mut self, full: Option<Full>) -> Vec<Cmd> {
        let was = self.full.is_some();
        // Its controls are there as it begins, and what is not shown there closes.
        if full == Some(Full::Clip) && self.full != full {
            self.controls = crate::theatre::Controls::entering();
            self.menu = None;
            self.focus = self.focus.filter(|f| *f == Target::FullScreen);
            if let Some(e) = self.editor.as_mut() {
                e.panel = false;
                e.panel_motion = crate::reveal::Reveal::default();
                e.knob = None;
            }
        }
        self.full = full;
        if was == full.is_some() {
            Vec::new()
        } else {
            vec![Cmd::FullScreen(full.is_some())]
        }
    }

    /// Whether the export page is open over the clip.
    fn exporting(&self) -> bool {
        self.editor.as_ref().is_some_and(|e| e.page)
    }

    /// Whether the hand is on the controls over a clip full screen.
    fn controls_held(&self) -> bool {
        self.pressed.is_some() || self.menu.is_some() || self.hover != Target::None
    }

    /// The hand's press was the second of a double click.
    fn second_press(&mut self, now: Timestamp) -> bool {
        let ((x, y), d) = (self.pointer, self.double_click);
        let twice = self.strip_press.take().is_some_and(|(at, (px, py))| {
            now.saturating_since(at) <= d.time
                && (x - px).abs() <= d.reach.0
                && (y - py).abs() <= d.reach.1
        });
        if !twice {
            self.strip_press = Some((now, self.pointer));
        }
        twice
    }

    /// A press on the open clip's picture, on none of its controls: twice, as a double
    /// click, it goes full screen and back.
    fn picture_pressed(&mut self, now: Timestamp, layout: &Layout) -> Vec<Cmd> {
        let (x, y) = self.pointer;
        let on = |p: &crate::clips_view::PlayerLayout| {
            let r = if p.theatre.is_some() {
                p.area
            } else {
                p.picture
            };
            layout.hit(x, y) == Target::None
                && r.holds(&glint_ui::scene::Rect::new(x, y, 0.0, 0.0), 0.0)
        };
        let shown = self.clip_shown() && !self.exporting();
        if shown && layout.clips.player.as_ref().is_some_and(on) && self.second_press(now) {
            return self.toggle_full();
        }
        Vec::new()
    }

    /// F11: out of full screen if in it; else the open clip's, or the
    /// window's.
    fn toggle_full(&mut self) -> Vec<Cmd> {
        let to = match self.full {
            Some(_) => None,
            None if self.clip_shown() && !self.exporting() => Some(Full::Clip),
            None => Some(Full::Window),
        };
        self.set_full(to)
    }

    /// Whether the canvas's live preview runs now: while the window has
    /// focus, or in the background too where the config says so. Otherwise none is
    /// asked for, and the last frame stays under the frost.
    pub fn canvas_runs(&self) -> bool {
        self.focused || self.config.studio.canvas == glint_core::config::Runs::Always
    }

    /// Whether what the canvas shows is an old picture, so it is frosted: the preview
    /// rests while the window is away, and stops when the service is gone. Where no
    /// picture of the service's shows there is none to frost.
    fn stale(&self) -> bool {
        let pictured = self.game_frame.is_some()
            || self.webcam_frame.is_some()
            || !self.capture_frames.is_empty();
        !self.canvas_runs() || !self.connected && pictured
    }

    /// The canvas frosts over (`frosted`) or clears, from wherever it is:
    /// in over `studio.frost_in_beats` on the standard curve; out over the longer
    /// `studio.frost_out_beats` on the exit curve, which holds the frost at first and
    /// lets it go at the end, so the canvas sharpens gradually rather than at once.
    /// A fade, so reduced motion keeps it.
    fn frost_to(&mut self, frosted: bool, now: Timestamp, tokens: &Tokens) {
        let to = f64::from(u8::from(frosted));
        if self.frost.map_or(0.0, |t| t.target()) == to {
            return;
        }
        let (beats, ease) = if frosted {
            (tokens.studio.frost_in_beats, EasingName::Standard)
        } else {
            (tokens.studio.frost_out_beats, EasingName::Exit)
        };
        let curve = tokens.ease(ease);
        let mut tween = self
            .frost
            .unwrap_or_else(|| glint_ui::motion::Tween::rest(0.0, curve));
        tween.go(now, to, tokens.beats(beats), curve);
        self.frost = Some(tween);
    }

    /// How frosted the canvas is at `now`, 0 to 1.
    pub fn frost_at(&self, now: Timestamp) -> f64 {
        self.frost.map_or(0.0, |t| t.value(now).clamp(0.0, 1.0))
    }

    /// Whether the sky drifts now: only while the window has focus,
    /// and never with reduced motion. The shell redraws for it at the ambient rate.
    pub fn ambient(&self) -> bool {
        self.focused && !self.reduced
    }

    /// How often the window redraws while nothing a hand started moves: at the
    /// meters' own rate while Studio's still show a level, else the sky's. A meter
    /// falling reads as smooth well under a fast display's rate, and drawing the
    /// window at that for the meters alone keeps the graphics card from the game.
    pub fn quiet_rate(&self, now: Timestamp, tokens: &Tokens) -> Option<f64> {
        // The meters only while the user is here, unless they run in the background
        // too: otherwise, alt-tabbed away, they are neither asked for nor drawn.
        if self.tab == Tab::Studio && self.meters_run() && self.meters_moving(now, tokens) {
            Some(tokens.look.meter_fps)
        } else {
            self.ambient_frames(now, tokens)
                .then_some(tokens.sky.ambient_fps)
        }
    }

    /// Whether the shell redraws at the ambient rate: while the sky drifts, and while
    /// its lights change color with someone here (reduced motion keeps
    /// that fade, as it keeps every fade).
    fn ambient_frames(&self, now: Timestamp, tokens: &Tokens) -> bool {
        self.ambient()
            || self.focused && (self.glow.moving(now, tokens) || self.backlight.moving(now, tokens))
    }

    /// The sky's lights take the hues of the picture in view:
    /// Studio's canvas, the overlay page's, the clip playing, or the lit
    /// card. It is read once in a while with someone here,
    /// at once when another picture takes over in Clips, and the lights are given
    /// back when none shows.
    fn glow_frame(&mut self, now: Timestamp, tokens: &Tokens) {
        if !self.lit_here() {
            if self.glow.lent() {
                self.glow.give_back(now, tokens);
            }
            if self.backlight.lit() {
                self.backlight.give_back(now, tokens);
            }
            self.glow_from = None;
            return;
        }
        let from = self.lit_picture().map(|p| p.key);
        let other =
            self.tab == Tab::Clips && self.clips.showing().is_none() && from != self.glow_from;
        if self.focused && (other || self.glow.due(now, tokens)) {
            // The light round the picture is read with the sky's.
            let read = self.lit_by(now).map(|(seen, frame)| {
                (
                    crate::glow::read(&seen, frame, tokens, self.theme),
                    crate::glow::corners(&seen, frame, tokens),
                )
            });
            if let Some((seen, corners)) = read {
                self.glow.take(seen, now, tokens);
                self.backlight.take(corners, now, tokens);
                self.glow_from = from;
            }
        }
    }

    /// The clip whose card the hand is on in the library, its lens's buttons
    /// included.
    fn card_under_hand(&self) -> Option<String> {
        if self.tab != Tab::Clips || self.clips.showing().is_some() {
            return None;
        }
        self.clip_of(self.hover).or_else(|| self.naming())
    }

    /// The clip whose title is typed on its card, with the hand on what is typed:
    /// the hand is on that card.
    fn naming(&self) -> Option<String> {
        let on = self.hover == Target::Title && self.library_shown();
        on.then(|| self.clips.titled()).flatten()
    }

    /// The clip a card's control is for, if it is one.
    fn clip_of(&self, target: Target) -> Option<String> {
        let i = target.card()?;
        self.clips.index.entries.get(i).map(|e| e.id.clone())
    }

    /// A card's control is the clip's, not its place among the entries, which a
    /// save, a delete or an undo moves: `held`, the hover and the focus
    /// before with their clips, are found again where their clips are now, or let
    /// go of where they are gone. One the message moved itself is left as it is.
    fn keep_cards(&mut self, held: [Option<(Target, String)>; 2]) {
        let [hover, focus] = held;
        let entries = &self.clips.index.entries;
        let again = |now: Target, held: Option<(Target, String)>| -> Option<Target> {
            let Some((was, id)) = held.filter(|(was, _)| *was == now) else {
                return Some(now);
            };
            let i = was.card()?;
            if entries.get(i).is_some_and(|e| e.id == id) {
                return Some(was);
            }
            entries
                .iter()
                .position(|e| e.id == id)
                .map(|j| was.for_card(j))
        };
        self.hover = again(self.hover, hover).unwrap_or(Target::None);
        // A card always can act, so the pointer over one is on its hover.
        if self.under.card().is_some() {
            self.under = self.hover;
        }
        self.focus = self.focus.and_then(|f| again(f, focus));
    }

    /// `target`, if it can act now; else nothing, for a disabled control takes no
    /// hover.
    fn hoverable(&self, target: Target) -> Target {
        if crate::able::can(self, target) {
            target
        } else {
            Target::None
        }
    }

    /// Tab (Shift+Tab `back`) along `order`: the keyboard goes to the next control
    /// that can act, round from one end to the other, passing a disabled one by;
    /// from nowhere, to the first (or the last). Where none can act, it
    /// stays. Smart Scale is stopped at while it is disabled too: its menu still acts.
    fn tab_on(&mut self, order: &[(glint_ui::scene::Rect, Target)], back: bool) {
        let n = order.len();
        let at = self
            .focus
            .and_then(|f| order.iter().position(|(_, t)| t.same(f)));
        let next = (1..=n)
            .map(|k| match (at, back) {
                (None, false) => k - 1,
                (None, true) => n - k,
                (Some(i), false) => (i + k) % n,
                (Some(i), true) => (i + n - k % n) % n,
            })
            .map(|j| order[j].1)
            .find(|t| crate::able::can(self, *t) || *t == Target::Tool(crate::editor::Tool::Scale));
        if next.is_some() {
            self.focus = next;
        }
    }

    /// The control a drag holds, from its press to its release: what the hand
    /// passes on the way is not its own.
    fn held_control(&self) -> Option<Target> {
        let pressed = self.pressed?;
        match pressed {
            // A row carried to another layer, a title past another's start: what is
            // held is wherever it is among them now.
            Target::Source(_) => self.studio.selected.map(Target::Source),
            Target::TitleBar(_) => {
                let title = self.editor.as_ref().and_then(Editor::title_selection);
                title.map(Target::TitleBar)
            }
            Target::Canvas => self.studio.dragging().then_some(pressed),
            Target::Scrub(_)
            | Target::Trim(_)
            | Target::TitleBox(_)
            | Target::Crop
            | Target::Shade(..)
            | Target::Hue(_) => Some(pressed),
            _ => pressed.is_slider().then_some(pressed),
        }
    }

    /// What is dragged is called off: a source, a piece, an edge, a title, the crop
    /// or a track's volume is back as it was taken, still selected, and the rest of
    /// the hand's press does nothing. The playhead stays where it was brought.
    /// `None` when nothing is.
    fn call_off(&mut self, now: Timestamp, tokens: &Tokens) -> Option<Vec<Cmd>> {
        let pressed = self.pressed?;
        let mut out = Vec::new();
        if self.tab == Tab::Studio && (self.studio.dragging() || self.studio.lifting()) {
            if let Some((index, at, home)) = self.studio.call_off() {
                self.magnet
                    .home(index, (at, home), now, tokens, self.reduced);
            }
        } else if self.tab == Tab::Clips
            && let Some(e) = self.editor.as_mut()
            && (e.drag.is_some() || matches!(pressed, Target::Scrub(_)))
        {
            if e.call_off() {
                out = self.edits_changed(now);
            }
        } else {
            return None;
        }
        self.pressed = None;
        self.touch.up(now);
        Some(out)
    }

    /// The pointer is over `under`: it lights and lifts if it can act, and its tip
    /// waits a beat either way.
    fn point_at(&mut self, under: Target, now: Timestamp, tokens: &Tokens) {
        self.under = under;
        self.hover = self.hoverable(under);
        self.touch.point(self.hover, now, tokens);
        let tipped = crate::tooltip::tip(self, under).map(|_| under);
        self.tooltip.point(tipped, now, tokens);
    }

    /// The list moved under a still hand (a save, a delete, an undo, another order,
    /// a search, the clip over it closed: cards set off gliding at `now`): what the hand is over is what is
    /// under it now, so that card lifts and lights and the one that left settles.
    /// Its beads wait for the hand to move, so a second press where a
    /// delete was never deletes the card that took its place.
    fn rehover(&mut self, now: Timestamp, size: (f64, f64), tokens: &Tokens) {
        let moved = |g: &crate::clips::Glide| g.at == now;
        if self.tab != Tab::Clips
            || self.clips.showing().is_some()
            || self.pressed.is_some()
            || !self.hand.inside()
            || !(std::mem::take(&mut self.uncovered)
                || self.clips.glides.values().any(moved)
                || self.clips.heading_glides.values().any(moved))
        {
            return;
        }
        let (x, y) = self.pointer;
        let under = Layout::new(self, size, tokens).hit(x, y);
        self.point_at(under, now, tokens);
        self.came_under(under, now, tokens);
    }

    /// The page shown scrolled since the last frame, under a still hand: what is
    /// under it now lights and what left settles, so what is lit is what a click
    /// takes. Beads and tips wait for the hand to move. True when it looked again:
    /// the layout and the pointer's shape may be others. The shell calls it each
    /// frame, once motion has stepped.
    pub fn scrolled_under_hand(
        &mut self,
        now: Timestamp,
        size: (f64, f64),
        tokens: &Tokens,
    ) -> bool {
        let at = match self.tab {
            Tab::Clips => self.clips.scroll,
            Tab::System => self.system.scroll,
            Tab::Studio => self.studio_scroll,
        };
        let seen = self.scroll_seen.replace((self.tab, at));
        let moved = seen.is_some_and(|(tab, was)| tab == self.tab && was != at);
        if !moved || self.pressed.is_some() || !self.hand.inside() || self.intro.is_some() {
            return false;
        }
        let layout = Layout::new(self, size, tokens);
        let under = layout.hit(self.pointer.0, self.pointer.1);
        self.under = under;
        self.hover = self.hoverable(under);
        self.touch.point(self.hover, now, tokens);
        self.came_under(under, now, tokens);
        self.pointed = self.point_source(&layout, tokens);
        true
    }

    /// `under` came under a still hand: its card lifts, and the beads of the card
    /// that left go.
    fn came_under(&mut self, under: Target, now: Timestamp, tokens: &Tokens) {
        if self.clip_of(under) != self.clips.lensed {
            self.clips.lensed = None;
        }
        let card = self.card_under_hand();
        crate::keyed::lift(&mut self.lift, card.as_deref(), now, tokens, self.reduced);
        self.lens_with_hand(now, tokens);
        self.light_card(now, tokens);
    }

    /// The one card lit: the hand's, its lens included, else the one the keys chose.
    /// One a press chose keeps its edge alone once the hand has gone.
    fn lit_card(&self) -> Option<String> {
        if !self.library_shown() {
            return None;
        }
        self.card_under_hand()
            .or_else(|| self.clips.lensed.clone())
            .or_else(|| self.clips.selected.clone().filter(|_| self.clips.keyed))
    }

    /// Its light comes, and any other's goes.
    fn light_card(&mut self, now: Timestamp, tokens: &Tokens) {
        let card = self.lit_card();
        crate::keyed::glow(&mut self.lit, card.as_deref(), now, tokens);
    }

    /// The beads of the card the hand came to by itself come, and any other's go.
    fn lens_with_hand(&mut self, now: Timestamp, tokens: &Tokens) {
        let on = self.clips.lensed.as_deref();
        crate::keyed::lift(&mut self.hand_lens, on, now, tokens, self.reduced);
    }

    /// A control that turned disabled under a still hand lets go of its hover, and
    /// one that turned able takes it: pressed to its end, a step fades
    /// and its wash goes; an export run out, its places light again.
    fn rehover_able(&mut self, now: Timestamp, tokens: &Tokens) {
        if self.hover != self.under && self.hover != Target::None {
            return;
        }
        let live = self.hoverable(self.under);
        if live != self.hover {
            self.hover = live;
            self.touch.point(live, now, tokens);
        }
    }

    /// Whether a picture that lights the sky shows: Studio's canvas, the overlay
    /// page's, or in Clips the clip playing or the lit card.
    fn lit_here(&self) -> bool {
        if self.first_run.is_some() || self.intro.is_some() {
            return false;
        }
        match self.tab {
            Tab::Studio => true,
            Tab::System => self.system.page == crate::system::Page::Overlay,
            Tab::Clips => self.lit_picture().is_some(),
        }
    }

    /// The one picture that lights the sky outside Studio: the overlay page's
    /// backdrop; in Clips the open clip's newest frame, or its thumbnail while that
    /// has no pixels here (the player's live on the GPU), else the thumbnail of the
    /// lit card.
    fn lit_picture(&self) -> Option<&Picture> {
        match self.tab {
            Tab::Studio => None,
            Tab::System => crate::system_view::overlay_backdrop(self),
            Tab::Clips => {
                let thumb = |entry: Option<&glint_core::library::Entry>| {
                    entry
                        .and_then(|e| e.thumbnail.as_ref())
                        .and_then(|path| self.clips.thumbs.get(path))
                        .and_then(Option::as_ref)
                };
                if let Some(opened) = self.clips.showing() {
                    return self
                        .player_frame
                        .as_ref()
                        .filter(|frame| !frame.bgra.is_empty())
                        .or_else(|| thumb(self.clips.entry(&opened.id)));
                }
                thumb(self.clips.index.get(&self.lit_card()?))
            }
        }
    }

    /// What is in view as the sky reads it: its pictures, back to front, and its
    /// frame's size. Outside Studio it is one picture over all of it, or nothing.
    fn lit_by(&self, now: Timestamp) -> Option<(Vec<crate::glow::Seen<'_>>, (u32, u32))> {
        if self.tab == Tab::Studio {
            Some((self.canvas_seen(now), self.studio.frame()))
        } else {
            let picture = self.lit_picture()?;
            Some((
                vec![crate::glow::whole(picture)],
                (picture.width, picture.height),
            ))
        }
    }

    /// The canvas's sources as they are read for the sky, back to front, with their
    /// pictures as Studio draws them.
    fn canvas_seen(&self, now: Timestamp) -> Vec<crate::glow::Seen<'_>> {
        use glint_core::scene::Kind;
        let live = self.game_frame.as_ref();
        let reference = self.reference.as_ref().and_then(|(_, r)| r.as_ref());
        self.studio
            .all_layers()
            .into_iter()
            .map(|layer| {
                let source = &self.studio.profile.sources()[layer.index];
                let picture = match layer.kind {
                    Kind::Game => live.or(reference),
                    Kind::Webcam => self.webcam_frame.as_ref(),
                    Kind::Image => self.images.get(&source.path).and_then(Option::as_ref),
                    Kind::Display | Kind::Window | Kind::Video | Kind::Device => source
                        .capture_key()
                        .and_then(|key| self.capture_frames.get(&key)),
                    Kind::Color => self.color_pictures.get(&source.color),
                    Kind::Text => source
                        .text_key()
                        .and_then(|key| self.text_pictures.get(&key))
                        .map(|(_, picture)| picture),
                    Kind::Slideshow => self.slide_view(source, now).and_then(|v| v.shown),
                };
                crate::glow::Seen {
                    dest: layer.dest,
                    opacity: if source.visible {
                        f64::from(layer.opacity)
                    } else {
                        0.0
                    },
                    picture,
                }
            })
            .collect()
    }

    /// Whether anything is still moving at `now` (the shell keeps drawing frames).
    pub fn animating(&self, tokens: &Tokens, now: Timestamp) -> bool {
        let rare = tokens.beats(tokens.tiers.rare.max_beats);
        let since = |t: Timestamp| now.saturating_since(t);
        self.wipe
            .is_some_and(|w| since(w.at) < wipe_length(tokens, w.keyboard))
            || self.glint.is_active(tokens, now)
            || self.applied.is_some_and(|(_, t)| since(t) < rare)
            || self.magnet.moving(now)
            || self.guides.moving(now)
            || self.welcome_moving(tokens, now)
            || self.studio.dragging()
            || self.scene_pill.moving(tokens, now)
            || self.tab == Tab::System && self.page_pill.moving(tokens, now)
            || self.tab == Tab::Clips && (self.lift.moving(now) || self.hand_lens.moving(now))
            || self.tab == Tab::Clips && self.lit.moving(now)
            || self.tab == Tab::Clips && (self.marked.moving(now) || self.chosen_lens.moving(now))
            || self.touch.moving(now)
            || self.presence.moving(now, tokens)
            || self.flips.moving(now)
            || self.lines.moving(now)
            || self.grows.moving(now)
            || self.grips.moving(now)
            || self.ring.moving(now)
            || self.coasts.moving(now)
            || self.tab == Tab::System && crate::system_view::arriving(self, now, tokens)
            || (self.tab == Tab::System || self.first_run.is_some())
                && self.segmented.moving(tokens, now)
            || self.clips.animating()
            || self.playback.transport.playing
            || self.opening
            // Until they have gone.
            || self.bare() && (self.controls.moving(now) || self.controls.on() && !self.controls_held())
            || self.pictured.is_some()
                && crate::opening::shown(self.pictured, now, tokens) < 1.0
            || self.editor_animating(tokens, now)
            || self.intro.is_some()
            || self.hand.moving(now, tokens)
            // Until the card rested on has its moments asked for.
            || self.scrub.waiting()
            || self.palette.moving(now, tokens)
            || self.arranger.moving(now)
            || self.seek.moving(now)
            || self.island.animating(tokens, now)
            || self.tooltip.animating(now, tokens)
            || self.worn.moving()
            || self.tab == Tab::Studio && self.sources.moving(now)
            || self.slides_fading(now)
            || self.tab == Tab::Studio && self.frost.is_some_and(|t| !t.is_done(now))
    }

    /// The colors `tokens`, those shown now, are to wear at `now`: the theme's, or on
    /// the way to them. `None` when they are in them.
    pub fn colors(
        &mut self,
        tokens: &Tokens,
        now: Timestamp,
    ) -> Option<glint_core::tokens::Themed> {
        let theme = self.tour.wears().unwrap_or(self.config.look.theme);
        self.worn.frame(theme, self.reduced, tokens, now)
    }

    /// Words are drawn in other fonts from now on; `faces` are those offered.
    pub fn fonts_changed(&mut self, faces: &[&'static str]) {
        self.faces = faces.to_vec();
        self.runs.clear();
    }

    /// Once a frame, before drawing: playback stops at the end, finished motion is
    /// dropped.
    pub fn frame(&mut self, now: Timestamp, tokens: &Tokens) -> Vec<Cmd> {
        self.coast(now);
        // The ambient clock: a frame's worth at most, so a long pause never jumps.
        if self.ambient() {
            if let Some(at) = self.sky_at {
                let step = 1.0 / tokens.sky.ambient_fps;
                self.sky += now.saturating_since(at).as_secs_f64().min(step);
            }
            self.sky_at = Some(now);
        } else {
            self.sky_at = None;
        }
        let mut out = self.intro_tick(now, tokens);
        out.extend(self.welcome_frame(now, tokens));
        out.extend(self.want_slides(now));
        if let Some((id, fit)) = self.scrub.due(now, tokens)
            && let Some(video) = path_of(std::path::Path::new(&self.clips.index.root), &id)
        {
            out.push(Cmd::LoadMoments { id, video, fit });
        }
        self.island.tick(now, tokens, self.reduced);
        self.sources.tick(now);
        self.scene_pill.tick(tokens, now);
        self.page_pill.tick(tokens, now);
        self.segmented.tick(tokens, now);
        self.palette.tick(now, tokens);
        self.seek.tick(now);
        self.glow_frame(now, tokens);
        out.extend(self.set_off(now, tokens));
        self.controls.step(self.controls_held(), now, tokens);
        let was = self.playback.transport.playing;
        self.playback.transport.tick(now);
        let (glide, land, undo) = crate::clips_view::durations(tokens);
        let open = self.clips.opened.is_some();
        let close = tokens.beats(tokens.motion.card_to_player.close_beats);
        self.clips.settle(now, glide, close, land, undo);
        if was && !self.playback.transport.playing {
            out.push(self.sync(now));
        }
        out.extend(self.editor_frame(now, tokens));
        if open && self.clips.opened.is_none() {
            self.player_frame = None;
            out.push(Cmd::Player(Playing::Close));
        }
        if self.clips.opened.is_none() {
            self.drop_editor();
        }
        self.offer_due(now);
        // What time closed (the toast) goes, and what has gone is let go.
        self.watch_presence(now, tokens, false);
        out
    }

    /// What to read for what is on screen: the thumbnails of the cards in view, the
    /// toast's and the open clip's.
    pub fn wants(&mut self, layout: &Layout) -> Vec<Cmd> {
        let mut visible: Vec<usize> = layout.clips.spots.iter().map(|s| s.entry).collect();
        if let Some(i) = self
            .clips
            .opened
            .as_ref()
            .and_then(|o| self.clips.index.entries.iter().position(|e| e.id == o.id))
        {
            visible.push(i);
        }
        let dos = self.clips.want_thumbs(&visible);
        let mut out = self.run(dos);
        out.extend(self.want_captions());
        out
    }

    /// Every caption wanted, by key: the text sources' words at the height they
    /// show at in the frame, and the open edit's titles at the clip's,
    /// the tallest where several say the same.
    fn captions_wanted(
        &self,
    ) -> std::collections::BTreeMap<String, (u32, glint_ui::text::Caption)> {
        let mut wanted: std::collections::BTreeMap<String, (u32, glint_ui::text::Caption)> =
            std::collections::BTreeMap::new();
        let mut want = |key: String, px: u32, caption: &dyn Fn() -> glint_ui::text::Caption| {
            let slot = wanted.entry(key).or_insert_with(|| (px, caption()));
            slot.0 = slot.0.max(px);
        };
        let frame = self.studio.frame();
        for source in self.studio.profile.sources() {
            let Some(key) = source.text_key() else {
                continue;
            };
            let px = glint_core::scene::text_px(source.placement.height, frame.1);
            want(key, px, &|| glint_ui::text::Caption::of(source));
        }
        if let Some(e) = self.editor.as_ref() {
            let height = e.frame().1;
            let drafted = e.drafting.as_ref().map(|d| &d.title);
            for title in e.edits().titles.iter().chain(drafted) {
                if title.words.trim().is_empty() {
                    continue;
                }
                let px = (title.tall() * f64::from(height)).round().max(1.0) as u32;
                let key = crate::editor::title_key(&title.words);
                want(key, px, &|| glint_ui::text::Caption::title(&title.words));
            }
        }
        wanted
    }

    /// The words to draw: each not drawn at the height it shows at, and not asked
    /// for already. Drawings nothing shows go.
    fn want_captions(&mut self) -> Vec<Cmd> {
        let wanted = self.captions_wanted();
        self.text_pictures.retain(|key, _| wanted.contains_key(key));
        self.captions_asked
            .retain(|key, _| wanted.contains_key(key));
        self.studio.texts.retain(|key, _| wanted.contains_key(key));
        let mut out = Vec::new();
        for (key, (px, caption)) in wanted {
            let drawn = self.text_pictures.get(&key).map(|(at, _)| *at);
            // A corner still dragged: its drawing shows scaled, and is made anew at
            // the size it is let go at, not at each on the way.
            let resizing = drawn.is_some() && self.studio.dragging();
            if resizing || drawn == Some(px) || self.captions_asked.get(&key) == Some(&px) {
                continue;
            }
            self.captions_asked.insert(key.clone(), px);
            out.push(Cmd::Caption { key, caption, px });
        }
        out
    }

    /// Words drawn: kept while a source still shows them.
    fn captioned(&mut self, key: String, px: u32, picture: Option<Picture>) {
        if self.captions_asked.get(&key) == Some(&px) {
            self.captions_asked.remove(&key);
        }
        let source = self
            .studio
            .profile
            .sources()
            .iter()
            .any(|s| s.text_key().as_ref() == Some(&key));
        let shown = source || self.captions_wanted().contains_key(&key);
        match picture {
            Some(picture) if shown => {
                if source {
                    self.studio
                        .texts
                        .insert(key.clone(), (picture.width.max(1), picture.height.max(1)));
                }
                self.text_pictures.insert(key, (px, picture));
            }
            _ => {
                self.studio.texts.remove(&key);
                self.text_pictures.remove(&key);
            }
        }
    }

    /// A clip's file put on the clipboard (`CardCopy`, `ClipCopy`), its cue coming
    /// once it is there, or shown in Explorer; nothing without a file.
    fn file_cmds(&mut self, target: Target, id: Option<glint_core::library::ClipId>) -> Vec<Cmd> {
        let Some(id) = id else {
            return Vec::new();
        };
        if matches!(target, Target::CardCopy(_) | Target::ClipCopy) {
            let paths = self.acting_paths(&id);
            self.copying = !paths.is_empty();
            return if paths.is_empty() {
                Vec::new()
            } else {
                vec![Cmd::CopyFiles(paths)]
            };
        }
        let path = self.clip_path(&id).into_iter();
        path.flat_map(|path| [Cmd::Reveal(path), Cmd::Cue(cue::SELECT)])
            .collect()
    }

    /// The files of the clips an act on `id` is for.
    fn acting_paths(&self, id: &str) -> Vec<std::path::PathBuf> {
        let ids = self.clips.acting(id);
        ids.iter().filter_map(|id| self.clip_path(id)).collect()
    }

    /// The card of clip `i` pressed. With Ctrl or Shift it is picked, or no longer;
    /// without, it opens once let go. Moved with the button down, it is dragged out.
    fn card_pressed(&mut self, i: usize, now: Timestamp) -> Vec<Cmd> {
        let mut out = self.keep_clip_text(now);
        let Some(id) = self.clips.index.entries.get(i).map(|e| e.id.clone()) else {
            return out;
        };
        let picks = self.held.ctrl || self.held.shift;
        if picks {
            self.clips.pick(&id, self.held.shift);
            out.push(Cmd::Cue(cue::SELECT));
        }
        self.grab = Some(Grab {
            id,
            at: self.pointer,
            opens: !picks,
        });
        out
    }

    /// The hand moved with a card held: far enough, its file goes with the pointer,
    /// and those of the clips picked with it.
    fn card_dragged(&mut self, tokens: &Tokens) -> Option<Vec<Cmd>> {
        let at = self.grab.as_ref()?.at;
        if (self.pointer.0 - at.0).hypot(self.pointer.1 - at.1) < tokens.layout.drag {
            return None;
        }
        let grab = self.grab.take()?;
        self.pressed = None;
        let paths = self.acting_paths(&grab.id);
        (!paths.is_empty()).then(|| vec![Cmd::DragFiles(paths)])
    }

    /// The card let go where it was pressed, if letting it go opens it.
    fn card_let_go(&mut self, layout: &Layout) -> Option<Target> {
        let grab = self.grab.take().filter(|g| g.opens)?;
        let target = layout.hit(self.pointer.0, self.pointer.1);
        let Target::Card(i) = target else { return None };
        (self.clips.index.entries.get(i)?.id == grab.id).then_some(target)
    }

    /// Carries out what the Clips tab asked for.
    fn run(&self, dos: Vec<Do>) -> Vec<Cmd> {
        let root = std::path::PathBuf::from(&self.clips.index.root);
        dos.into_iter()
            .filter_map(|d| match d {
                Do::Ask(request) => Some(Cmd::Ask(request)),
                Do::Cue(name) => Some(Cmd::Cue(name)),
                Do::Thumb(key) => path_of(&root, &key).map(|path| Cmd::LoadThumb { key, path }),
            })
            .collect()
    }

    /// Where the player should be now. With the editor, the timeline maps into
    /// the clip: in a piece it plays there, in a gap it waits.
    fn sync(&mut self, now: Timestamp) -> Cmd {
        let t = &self.playback.transport;
        let at = t.position(now);
        let runs = t.playing && !self.opening;
        let (position, playing, piece) = match self.editor.as_mut() {
            Some(e) => {
                let feed = e.feed(at);
                e.synced = Some(feed.stretch());
                let piece = match feed {
                    crate::editor::Feed::Piece { index, .. } => {
                        e.edits().pieces.get(index).copied()
                    }
                    _ => None,
                };
                (feed.source(), runs && piece.is_some(), piece)
            }
            None => (at, runs, None),
        };
        // A piece's own speed rides on the transport's.
        let pct = piece.map_or(100, |p| p.speed()) as f32 / 100.0;
        let tape = match piece {
            Some(p) if !p.keep_pitch => pct,
            _ => 1.0,
        };
        Cmd::Player(Playing::Sync {
            position,
            playing,
            speed: t.speed * pct,
            tape,
        })
    }

    fn gains(&self) -> Cmd {
        let mix = &self.playback.mix;
        let listen = self.listening();
        Cmd::Player(Playing::Gains(
            (0..mix.tracks.len())
                .map(|i| mix.gain(i) * listen)
                .collect(),
        ))
    }

    /// The gain on everything heard of a clip: the square of the
    /// listening slider's place, so its middle is a quarter, about 12 dB down; none
    /// while silenced. Only what is heard: the mix, the edits and exports never
    /// see it.
    pub fn listening(&self) -> f32 {
        if self.listen_muted {
            return 0.0;
        }
        let at = self.config.sound.listen.get();
        at * at
    }

    /// The clip opening sets off once it can be seen, and then its film is read, so
    /// nothing slows its first picture.
    fn set_off(&mut self, now: Timestamp, tokens: &Tokens) -> Vec<Cmd> {
        if self.player_frame.is_none() {
            self.pictured = None;
        } else if self.pictured.is_none() {
            self.pictured = Some(now);
        }
        let Some(opened) = self.clips.opened.as_ref().filter(|_| self.opening) else {
            return Vec::new();
        };
        let since = now.saturating_since(opened.at);
        if !crate::opening::sets_off(since, self.pictured.is_some(), tokens) {
            return Vec::new();
        }
        self.opening = false;
        self.playback.transport.let_go(now);
        let film = self.editor.as_ref().and_then(|e| e.film_from.clone());
        let film = film.map(|video| Cmd::LoadFilm { video });
        [self.sync(now)].into_iter().chain(film).collect()
    }

    /// Opens entry `i` in the player, growing from its card at `from`, and plays.
    fn open_clip(
        &mut self,
        i: usize,
        from: glint_ui::scene::Rect,
        keyboard: bool,
        now: Timestamp,
    ) -> Vec<Cmd> {
        let Some(entry) = self.clips.index.entries.get(i).cloned() else {
            return Vec::new();
        };
        let dos = self.clips.open(&entry.id, from, keyboard, now);
        let mut out = self.run(dos);
        // Opened in the player: its opening is kept.
        out.extend(self.viewed(&entry.id, now));
        self.drop_editor();
        let mut editor = Editor::new(&entry);
        editor.export = self.running_export(&entry.id);
        editor.made = self.on_its_way(&entry.id);
        if let Some(saving) = self.saving.get(&entry.id) {
            editor.newer = Some(saving.edits.clone());
            editor.unsaved = (saving.asked == 0).then_some(now);
        }
        self.playback = self.playback.next(editor.duration(), entry.tracks.len());
        for (mix, track) in self.playback.mix.tracks.iter_mut().zip(&entry.tracks) {
            mix.derived = track.derived;
        }
        self.editor = Some(editor);
        self.player_frame = None;
        self.other_frame = None;
        self.pictured = None;
        // Its light is its own: none of the last clip's is left round it.
        self.backlight = crate::glow::Backlight::default();
        self.glow.look_again();
        if let Some(path) = path_of(std::path::Path::new(&self.clips.index.root), &entry.id) {
            out.extend(self.open_editor(&path));
            out.push(Cmd::Player(Playing::Open {
                path,
                tracks: entry.tracks.len(),
                pictures: None,
            }));
            // Opened from a card the hand was running along: at the moment it showed.
            if !keyboard
                && self.hover == Target::Card(i)
                && let Some((at, _)) = self.scrub.moment(
                    &entry.id,
                    crate::scrub::along(self.pointer.0, from.x, from.w, entry.duration_ms).1,
                )
            {
                self.playback
                    .transport
                    .seek(std::time::Duration::from_micros(*at), now);
            }
            // It stands there until its first picture shows.
            self.playback.transport.play(now);
            self.playback.transport.hold(now);
            self.opening = true;
            out.push(self.gains());
            out.push(self.sync(now));
        }
        out
    }

    fn close_clip(&mut self, now: Timestamp) -> Vec<Cmd> {
        // What the clip holds open closes with it, at once; their pictures go from
        // where they were.
        // The export page goes with it: the clip leaves from the
        // editor's stage.
        if let Some(e) = self.editor.as_mut() {
            e.panel = false;
            e.panel_motion = crate::reveal::Reveal::default();
            e.page = false;
            e.page_motion = crate::reveal::Reveal::default();
            e.knob = None;
        }
        self.playback.transport.pause(now);
        self.opening = false;
        self.uncovered = true;
        let dos = self.clips.close(now);
        let mut out = self.run(dos);
        out.push(self.sync(now));
        out
    }

    fn opened_entry(&self) -> Option<glint_core::library::Entry> {
        self.clips
            .opened
            .as_ref()
            .and_then(|o| self.clips.entry(&o.id).cloned())
    }

    fn opened_fps(&self) -> u32 {
        self.opened_entry().map_or(60, |e| e.fps.max(1))
    }

    /// The card lens rides the card under the pointer, and stays on it while the
    /// pointer is on the lens; elsewhere it goes back to the selected card. Whether
    /// the pointer is on the lens.
    fn lens_follows(&mut self, x: f64, y: f64, layout: &Layout) -> bool {
        if self.tab != Tab::Clips {
            self.clips.lensed = None;
            return false;
        }
        let on_lens = layout.clips.lens.is_some_and(|l| {
            x >= l.rect.x && x <= l.rect.x + l.rect.w && y >= l.rect.y && y <= l.rect.y + l.rect.h
        });
        // A bead taken within its reach, off the lens's strip, keeps the lens too.
        self.clips.lensed = match self.clip_of(self.hover).or_else(|| self.naming()) {
            Some(id) => Some(id),
            None if on_lens => self.clips.lensed.clone(),
            None => None,
        };
        on_lens
    }

    /// Where each card and game's name in Clips is on screen, by clip and by game:
    /// what glides when the list changes under them.
    #[expect(clippy::type_complexity, reason = "two plain lists of places")]
    fn shown(
        &self,
        layout: &Layout,
    ) -> (
        Vec<(glint_core::library::ClipId, glint_ui::scene::Rect)>,
        Vec<(String, glint_ui::scene::Rect)>,
    ) {
        let cards = layout
            .clips
            .spots
            .iter()
            .filter_map(|s| {
                self.clips
                    .index
                    .entries
                    .get(s.entry)
                    .map(|e| (e.id.clone(), s.rect))
            })
            .collect();
        let names = layout
            .clips
            .headings
            .iter()
            .map(|(h, r, _)| {
                let crate::clips_view::Heading::Game(game) = h;
                (game.clone(), *r)
            })
            .collect();
        (cards, names)
    }

    /// A click (or Enter) on a Clips tab target.
    fn clips_target(
        &mut self,
        target: Target,
        now: Timestamp,
        layout: &Layout,
        tokens: &Tokens,
    ) -> Vec<Cmd> {
        // A click elsewhere ends typing, keeping what was typed.
        let field = self.clips.field.clone();
        let mut out = Vec::new();
        if field.is_some()
            && !matches!(
                (&field, target),
                (Some(Field::Search), Target::Search | Target::SearchClear)
                    | (Some(Field::Title), Target::Title)
                    | (Some(Field::Tag), Target::AddTag | Target::TagDraft)
                    | (Some(Field::Shape), Target::ShapeDraft)
            )
        {
            out.extend(self.keep_clip_text(now));
        }
        if self.clips.showing().is_some()
            && let Some(cmds) = self.editor_target(target, now, layout, tokens)
        {
            out.extend(cmds);
            return out;
        }
        let card = |i: usize| layout.clips.spot(i).map(|s| s.rect);
        let dos = match target {
            Target::Search => {
                if field != Some(Field::Search) {
                    self.clips.type_in(Field::Search);
                    out.push(Cmd::Cue(cue::SELECT));
                }
                Vec::new()
            }
            Target::Kind(kind) => {
                self.refiltered(now, layout, tokens, |clips| clips.show_kind(kind))
            }
            Target::Starred => self.refiltered(now, layout, tokens, |clips| clips.toggle_starred()),
            Target::Sort => {
                out.extend(self.toggle_arranger(now, tokens));
                Vec::new()
            }
            Target::Sorted(i) => {
                out.extend(self.arrange(i, now, layout, tokens));
                Vec::new()
            }
            Target::SearchClear => {
                out.extend(self.clear_search(now, layout, tokens));
                Vec::new()
            }
            Target::Card(i) => {
                let from = card(i).unwrap_or_default();
                out.extend(self.open_clip(i, from, false, now));
                Vec::new()
            }
            Target::CardStar(i) => match self.clips.index.entries.get(i).map(|e| e.id.clone()) {
                Some(id) if self.clips.reviewing() => {
                    // Starred is kept: one already so stays so.
                    let ids = self.clips.acting(&id);
                    let starred = |id| self.clips.entry(id).is_some_and(|e| e.favorite);
                    let dos = if ids.iter().all(|id| starred(id)) {
                        vec![Do::Cue(cue::SELECT)]
                    } else {
                        self.clips.toggle_star(&id)
                    };
                    self.decide(&ids, now, layout, tokens);
                    dos
                }
                Some(id) => self.clips.toggle_star(&id),
                None => Vec::new(),
            },
            Target::CardKeep(i) => {
                if let Some(id) = self.clips.index.entries.get(i).map(|e| e.id.clone()) {
                    let ids = self.clips.acting(&id);
                    self.decide(&ids, now, layout, tokens);
                }
                vec![Do::Cue(cue::SELECT)]
            }
            Target::ReviewEnd => {
                self.refiltered(now, layout, tokens, |clips| clips.query.among = None);
                vec![Do::Cue(cue::SELECT)]
            }
            // The file on the clipboard, or shown in Explorer.
            Target::CardCopy(i) | Target::CardReveal(i) => {
                let id = self.clips.index.entries.get(i).map(|e| e.id.clone());
                out.extend(self.file_cmds(target, id));
                Vec::new()
            }
            Target::ClipCopy | Target::ClipReveal => {
                let id = self.opened_entry().map(|e| e.id);
                out.extend(self.file_cmds(target, id));
                Vec::new()
            }
            Target::CardTrash(i) => match self.clips.index.entries.get(i).map(|e| e.id.clone()) {
                Some(id) => {
                    // The cards after it close up, and the names with them.
                    let (cards, names) = self.shown(layout);
                    self.clips.glide_from(&cards, &names, now);
                    let ids = self.clips.acting(&id);
                    let dos = self.clips.delete(&id, &cards, now);
                    self.clips.decided(&ids);
                    dos
                }
                None => Vec::new(),
            },
            // The title is typed on the card itself, as a tag is.
            Target::CardRename(i) | Target::CardTag(i) => {
                match self.clips.index.entries.get(i).map(|e| e.id.clone()) {
                    Some(id) => {
                        self.clips.choose(&id, false);
                        self.clips.type_in(if matches!(target, Target::CardTag(_)) {
                            Field::Tag
                        } else {
                            Field::Title
                        });
                        vec![Do::Cue(cue::SELECT)]
                    }
                    None => Vec::new(),
                }
            }
            // Open, with where it goes to be chosen: the export panel is open.
            Target::CardShare(i) => {
                let from = card(i).unwrap_or_default();
                out.extend(self.open_clip(i, from, false, now));
                out.extend(self.export_setup(Setup::Panel, true, false, now, tokens));
                Vec::new()
            }
            Target::Undo => self.clips.undo(),
            Target::PlayerClose => {
                out.extend(self.close_clip(now));
                Vec::new()
            }
            Target::PlayPause => {
                self.playback.transport.toggle(now);
                out.push(self.sync(now));
                Vec::new()
            }
            Target::FullScreen => {
                let to = if self.full == Some(Full::Clip) {
                    None
                } else {
                    Some(Full::Clip)
                };
                out.extend(self.set_full(to));
                Vec::new()
            }
            Target::ListenMute => {
                self.listen_muted = !self.listen_muted;
                out.push(self.gains());
                vec![Do::Cue(cue::SELECT)]
            }
            // It follows the pointer, and is written once, where it is let go.
            Target::Listen(at) => {
                self.listen_muted = false;
                self.config.sound.listen = glint_core::config::Volume::new(at);
                out.push(self.gains());
                Vec::new()
            }
            Target::Seek(at) => {
                out.push(self.seek_along(at, now));
                Vec::new()
            }
            Target::Scrub(at) => {
                let to = self.playback.transport.duration.mul_f32(at);
                self.playback.transport.seek(to, now);
                out.push(self.sync(now));
                Vec::new()
            }
            Target::Speed => {
                out.extend(self.toggle_menu(crate::field::Field::Speed));
                Vec::new()
            }
            // Pressed while typed in, what is typed goes on, from its end.
            Target::Title => {
                if field == Some(Field::Title) {
                    self.clips.draft_fresh = false;
                } else {
                    self.clips.type_in(Field::Title);
                }
                Vec::new()
            }
            Target::AddTag => {
                if field != Some(Field::Tag) {
                    self.clips.type_in(Field::Tag);
                }
                Vec::new()
            }
            Target::ClipStar => match self.opened_entry() {
                Some(e) => self.clips.toggle_star(&e.id),
                None => Vec::new(),
            },
            Target::Tag(i) => match self.opened_entry() {
                Some(e) => self.clips.untag(&e.id, i),
                None => Vec::new(),
            },
            Target::Mute(i) => {
                self.playback.mix.toggle_mute(i);
                out.push(self.gains());
                vec![Do::Cue(cue::SELECT)]
            }
            Target::Solo(i) => {
                self.playback.mix.toggle_solo(i);
                out.push(self.gains());
                vec![Do::Cue(cue::SELECT)]
            }
            Target::Volume(i, v) => {
                self.playback.mix.set_volume(i, v);
                out.push(self.gains());
                Vec::new()
            }
            Target::ClipTrash => match self.opened_entry() {
                Some(e) => {
                    self.playback.transport.pause(now);
                    out.push(Cmd::Player(Playing::Close));
                    self.player_frame = None;
                    self.drop_editor();
                    self.clips.delete(&e.id, &[], now)
                }
                None => Vec::new(),
            },
            _ => Vec::new(),
        };
        out.extend(self.run(dos));
        out
    }

    /// Keys on the Clips tab: everything there works from the keyboard.
    fn clips_key(
        &mut self,
        key: Key,
        mods: Mods,
        now: Timestamp,
        layout: &Layout,
        tokens: &Tokens,
    ) -> Vec<Cmd> {
        if self.clips.field.is_some() {
            match key {
                Key::Enter => return self.keep_clip_text(now),
                Key::Escape => {
                    self.refiltered(now, layout, tokens, |clips| clips.cancel());
                }
                Key::Backspace => {
                    self.refiltered(now, layout, tokens, |clips| clips.backspace());
                }
                _ => {}
            }
            return Vec::new();
        }
        if key == Key::Tab {
            self.tab_on(&layout.order, mods.shift);
            // A card it came to, partly under the list's edge, glides whole into
            // view; the next row then takes its turn.
            if let Some(Target::Card(i)) = self.focus
                && let Some(spot) = layout.clips.spots.iter().find(|s| s.entry == i)
            {
                let (band, max) = (layout.clips.clear, layout.clips.max_scroll());
                let whole = spot.whole();
                self.bring_into_view(Scroller::Clips, whole, band, max, tokens, Some(now));
            }
            return Vec::new();
        }
        // Enter presses the control the keyboard is on; a slider, the timeline and a
        // title's bar take the arrows, not a press at their start. A
        // disabled one refuses it. Space does too, but over the open clip, where it
        // plays.
        if (key == Key::Enter || key == Key::Space && self.clips.showing().is_none())
            && let Some(focus) = self.focus
            && !focus.keyed_only()
        {
            if !crate::able::can(self, focus) {
                return vec![Cmd::Cue(cue::FAILED)];
            }
            return self.clips_target(focus, now, layout, tokens);
        }
        if self.clips.showing().is_some() {
            if !self.bare()
                && let Some(cmds) = self.editor_key(key, mods, now)
            {
                return cmds;
            }
            // On a trim handle the arrows move its edge a frame; its drag is the
            // hand's.
            if let Some(Target::Trim(tail)) = self.focus
                && matches!(key, Key::Left | Key::Right)
            {
                return self.nudge_trim(tail, key == Key::Right, now);
            }
            let fps = self.opened_fps();
            let five = Duration::from_secs(5);
            let t = &mut self.playback.transport;
            let seek = match key {
                Key::Space | Key::Letter('K') => {
                    t.toggle(now);
                    true
                }
                Key::Left if mods.shift => {
                    let at = t.position(now).saturating_sub(five);
                    t.seek(at, now);
                    true
                }
                Key::Right if mods.shift => {
                    let at = t.position(now) + five;
                    t.seek(at, now);
                    true
                }
                Key::Left => {
                    t.step(-1, fps, now);
                    true
                }
                Key::Right => {
                    t.step(1, fps, now);
                    true
                }
                Key::Other(glint_core::hotkey::Key::Home) => {
                    t.seek(Duration::ZERO, now);
                    true
                }
                Key::Other(glint_core::hotkey::Key::End) => {
                    let end = t.duration;
                    t.seek(end, now);
                    true
                }
                Key::Letter('J') => {
                    t.shift_speed(false, now);
                    true
                }
                Key::Letter('L') => {
                    t.shift_speed(true, now);
                    true
                }
                _ => false,
            };
            if seek {
                // Paused, the timeline comes along as it does while playing.
                let at = us(self.playback.transport.position(now));
                if let Some(e) = self.editor.as_mut() {
                    e.follow(at);
                }
                return vec![self.sync(now)];
            }
            // Full screen, only what plays it: nothing of the clip changes unseen.
            if self.bare() {
                return if key == Key::Escape {
                    self.set_full(None)
                } else {
                    Vec::new()
                };
            }
            return match key {
                Key::Digit(n @ 1..=9) => {
                    self.playback.mix.toggle_solo(usize::from(n - 1));
                    vec![self.gains(), Cmd::Cue(cue::SELECT)]
                }
                Key::Letter('F') => self.clips_target(Target::ClipStar, now, layout, tokens),
                Key::F(2) => self.clips_target(Target::Title, now, layout, tokens),
                Key::Letter('T') => self.clips_target(Target::AddTag, now, layout, tokens),
                Key::Escape => self.close_clip(now),
                _ => Vec::new(),
            };
        }
        // A game's name stays at the list's top: a page is what shows under it.
        let (top, bottom) = layout.clips.clear;
        let along = (bottom - top, layout.clips.max_scroll());
        if self.page_key(key, Scroller::Clips, along, now, tokens) {
            return Vec::new();
        }
        let selected = self
            .clips
            .selected
            .as_ref()
            .and_then(|s| self.clips.index.entries.iter().position(|e| e.id == *s));
        let dos = match key {
            Key::Left | Key::Right | Key::Up | Key::Down => {
                let way = match key {
                    Key::Left => Way::Left,
                    Key::Right => Way::Right,
                    Key::Up => Way::Up,
                    _ => Way::Down,
                };
                let from = self.clips.selected.clone();
                let dos = self.clips.select_toward(way, layout.clips.columns);
                // With Shift, what it passes is picked.
                if mods.shift {
                    let to = self.clips.selected.clone();
                    self.clips.picked.extend(from.into_iter().chain(to));
                } else {
                    self.clips.picked.clear();
                }
                // The keyboard's ring on a card goes with the selection, so the
                // card it rings is the one F, Delete and F2 act on.
                if matches!(self.focus, Some(Target::Card(_)))
                    && let Some(i) =
                        self.clips.selected.as_ref().and_then(|id| {
                            self.clips.index.entries.iter().position(|e| e.id == *id)
                        })
                {
                    self.focus = Some(Target::Card(i));
                }
                if !dos.is_empty() {
                    // The lens comes to the new selection with its glint pass,
                    // and the list shows it whole.
                    self.clips.lensed = None;
                    self.glint.trigger(now, GlintKind::Selection, self.reduced);
                    self.clips_show_selected(layout.size, tokens, Some(now));
                }
                dos
            }
            Key::Enter => {
                return match selected {
                    Some(i) => {
                        let from = layout.clips.spot(i).map(|s| s.rect).unwrap_or_default();
                        self.open_clip(i, from, true, now)
                    }
                    None => Vec::new(),
                };
            }
            Key::Letter('F') => match selected {
                Some(i) => return self.clips_target(Target::CardStar(i), now, layout, tokens),
                None => Vec::new(),
            },
            Key::Letter('K') if self.clips.reviewing() => match selected {
                Some(i) => return self.clips_target(Target::CardKeep(i), now, layout, tokens),
                None => Vec::new(),
            },
            Key::Delete => match selected {
                Some(i) => return self.clips_target(Target::CardTrash(i), now, layout, tokens),
                None => Vec::new(),
            },
            Key::F(2) => match selected {
                Some(i) => return self.clips_target(Target::CardRename(i), now, layout, tokens),
                None => Vec::new(),
            },
            Key::Letter('T') => match selected {
                Some(i) => return self.clips_target(Target::CardTag(i), now, layout, tokens),
                None => Vec::new(),
            },
            // Pressed again as a clip leaves, it was meant for the clip.
            Key::Escape if self.clips.opened.is_some() => Vec::new(),
            Key::Escape => {
                if !self.clips.picked.is_empty() {
                    self.clips.picked.clear();
                } else if !self.clips.query.text.is_empty() {
                    self.refiltered(now, layout, tokens, |clips| clips.query.text.clear());
                } else if self.clips.reviewing() {
                    return self.clips_target(Target::ReviewEnd, now, layout, tokens);
                } else {
                    self.clips.selected = None;
                }
                Vec::new()
            }
            _ => Vec::new(),
        };
        self.run(dos)
    }

    /// One message at `now`, with the layout it was shown in. Returns what to do.
    pub fn update(
        &mut self,
        msg: Msg,
        now: Timestamp,
        layout: &Layout,
        tokens: &Tokens,
    ) -> Vec<Cmd> {
        let keys = matches!(msg, Msg::Key(..));
        // What is done in the guide's copy of Glint is done there.
        let (heard, taken) = self.guide_hears(&msg, now, layout, tokens);
        if taken {
            return heard;
        }
        // The pointer finds what it is over itself; anything else may move the
        // cards under it.
        let pointing = matches!(msg, Msg::Pointer(..) | Msg::PointerLeft);
        let held = if pointing {
            [None, None]
        } else {
            [
                self.clip_of(self.hover).map(|id| (self.hover, id)),
                self.focus.and_then(|f| self.clip_of(f).map(|id| (f, id))),
            ]
        };
        let dragged = self.held_control().is_some();
        let on_balance = |app: &Self| matches!(app.pressed, Some(Target::Balance(_)));
        let balance = on_balance(self).then(|| self.selected_strip()).flatten();
        let mut cmds = heard;
        cmds.extend(self.handle(msg, now, layout, tokens));
        // A balance still held as its popover closed (Escape, a scroll) is written
        // where it is: let go later, there is no strip to write.
        if let Some((_, source, _)) = balance
            && on_balance(self)
            && self.selected_strip().is_none()
        {
            self.pressed = None;
            cmds.extend(self.write_strip(&source, now));
        }
        // Let go, the hand is on what is under it.
        if dragged && self.pressed.is_none() && self.hand.inside() {
            self.point_at(layout.hit(self.pointer.0, self.pointer.1), now, tokens);
        }
        // The speed's menu is the open clip's: it goes with the clip, however that
        // closes (deleted with its menu open, say), and never waits unseen.
        if self
            .menu
            .is_some_and(|m| m.field == crate::field::Field::Speed)
            && self.clips.showing().is_none()
        {
            self.menu = None;
        }
        // A lens's popover is its source's: let go of the source any way (a scene
        // stepped, the service's copy without it), and the popover and its menu go
        // with the lens rather than wait for the next one.
        let lensed = matches!(
            self.popover,
            Some(
                Popover::Color { .. }
                    | Popover::Words
                    | Popover::Slides
                    | Popover::Captures
                    | Popover::Transform
            )
        );
        if lensed && self.studio.selected.is_none() {
            self.popover = None;
            if self.tab == Tab::Studio {
                self.menu = None;
            }
        }
        if !pointing {
            self.keep_cards(held);
            self.keep_menu();
            self.rehover(now, layout.size, tokens);
        }
        self.rehover_able(now, tokens);
        self.frost_to(self.stale(), now, tokens);
        // The clip's full screen ends with the clip on screen, however it goes.
        if self.full == Some(Full::Clip) && !self.clip_shown() {
            cmds.extend(self.set_full(None));
        }
        // Words are typed in their popover: closed any way (a scroll, another tab),
        // what was typed is kept.
        if self.words.is_some() && self.popover != Some(Popover::Words) {
            cmds.extend(self.commit_words(now));
        }
        // What narrowed the chooser goes with it, however it closes.
        if self.popover != Some(Popover::Games) && !self.game_filter.is_empty() {
            self.game_filter.clear();
        }
        // So is a scene's name.
        if self.scene_name.is_some() && self.popover != Some(Popover::Scene) {
            cmds.extend(self.commit_name(now));
        }
        // And a title's words, when the editor is left for another tab.
        if self.tab != Tab::Clips && self.editor.as_ref().is_some_and(|e| e.drafting.is_some()) {
            cmds.extend(self.commit_title(now));
        }
        self.sync_colors();
        // The arrangement popover belongs to the library shown.
        if self.tab != Tab::Clips || self.clips.showing().is_some() || self.first_run.is_some() {
            self.close_arranger(now, tokens);
        }
        // The Island grows into the library's search, or back, as it is typed in
        // or left, however that came about.
        let seek = self.seek_shows();
        if seek != self.seek_open {
            self.seek_open = seek;
            let spring = tokens.island.search.seek_spring;
            self.seek.go(seek, now, spring, tokens, false);
        }
        // A snap takes a dragged source onto its line on a tiny spring and lets it go
        // the same way; its guides fade in and out.
        match self.studio.pull() {
            Some((index, snapped, free)) => {
                let reduced = self.reduced;
                self.magnet
                    .step(index, (snapped, free), now, tokens, reduced);
            }
            None => self.magnet.let_go(),
        }
        crate::keyed::guides(
            &mut self.guides,
            &self.studio.guides,
            now,
            tokens,
            self.reduced,
        );
        let line = self.lit_line();
        crate::keyed::line(&mut self.lines, line, now, tokens, keys);
        // What opened comes, what closed goes.
        self.watch_presence(now, tokens, keys);
        let chosen = self.clips.selected.as_deref();
        let marked: Vec<&str> = (self.clips.picked.iter().map(String::as_str))
            .chain(chosen)
            .collect();
        crate::keyed::choose(&mut self.marked, &marked, now, tokens, keys, self.reduced);
        // The lens rides the card under the hand rather than the chosen one, and the
        // chosen one only when the keys chose it.
        let lensed = self.clips.lensed.as_deref();
        let lens = chosen
            .filter(|c| lensed.is_none_or(|l| l == *c))
            .filter(|_| self.clips.keyed);
        let lens = lens.as_slice();
        crate::keyed::choose(&mut self.chosen_lens, lens, now, tokens, keys, self.reduced);
        self.lens_with_hand(now, tokens);
        self.light_card(now, tokens);
        cmds.extend(self.want_slides(now));
        // A switch's setting turned, however: its thumb glides.
        if self.first_run == Some(FirstRun::Startup) {
            let (target, on) = (Target::Startup, self.system.startup == Some(true));
            crate::keyed::flip(&mut self.flips, target, on, now, tokens, self.reduced);
        } else if self.tab == Tab::System {
            for (target, _) in &layout.system.switches {
                let on = crate::system_view::switched(self, *target);
                crate::keyed::flip(&mut self.flips, *target, on, now, tokens, self.reduced);
            }
        }
        if self.tab == Tab::Studio {
            for (target, on) in self.studio_switches() {
                crate::keyed::flip(&mut self.flips, target, on, now, tokens, self.reduced);
            }
        }
        // The export panel's webcam switch.
        if self.tab == Tab::Clips
            && let Some(e) = &self.editor
        {
            let on = e.edits().webcam;
            crate::keyed::flip(
                &mut self.flips,
                Target::Webcam,
                on,
                now,
                tokens,
                self.reduced,
            );
        }
        // The keyboard's ring glides to where the focus went, from the
        // shape it was drawn round.
        let tab = self.tab;
        let drawn = |t| layout.ringed(tab, t, tokens).map(|(r, _)| r);
        self.ring
            .watch(self.focus, drawn, now, tokens, self.reduced);
        // A slider's bar grows to the hand and again when held.
        crate::keyed::grip(
            &mut self.grips,
            self.hover,
            self.pressed,
            now,
            tokens,
            self.reduced,
        );
        // The export panel's rows that come and go grow and shrink; with
        // the panel closed they are simply there or not.
        if let Some(e) = &self.editor {
            use crate::keyed::Row;
            let shows = e.panel_open(now).max(e.page_open(now));
            let at_once = self.reduced || shows <= 0.0;
            let caps = self.destination().filter(|i| {
                self.presets
                    .presets
                    .get(*i)
                    .is_some_and(|p| p.caps.len() > 1)
            });
            let made = e.made.is_some();
            self.grows
                .watch(Row::Caps, caps.is_some(), now, tokens, at_once);
            self.grows.watch(Row::Made, made, now, tokens, at_once);
            let outs = self.outs_shown();
            self.grows.watch_outs(outs, now, tokens, at_once);
            if caps.is_some() {
                self.grows.caps_of = caps;
            }
        }
        // A segmented control's choice changed, however: its drop sets off.
        if let Some(l) = layout.welcome.as_ref().filter(|_| self.first_run.is_some()) {
            for parts in &l.parts {
                let Some((key, _)) = parts.first() else {
                    continue;
                };
                let on = parts.iter().position(|(t, _)| self.chosen_in_welcome(*t));
                self.segmented.watch(*key, on, now, tokens, self.reduced);
            }
        } else if self.tab == Tab::System {
            for parts in &layout.system.segments {
                let Some((key, _)) = parts.first() else {
                    continue;
                };
                let on = parts
                    .iter()
                    .position(|(t, _)| crate::system_view::segment(self, *t).1);
                self.segmented.watch(*key, on, now, tokens, self.reduced);
            }
        }
        // The card the pointer rests on, for the hover scrub.
        let card = match self.hover {
            Target::Card(i) if self.tab == Tab::Clips && self.clips.showing().is_none() => self
                .clips
                .index
                .entries
                .get(i)
                .zip(layout.clips.spots.iter().find(|s| s.entry == i))
                .map(|(e, s)| (e.id.as_str(), (s.rect.w, s.rect.h))),
            _ => None,
        };
        cmds.extend(self.edits_due(now));
        self.scrub.rest(card, now);
        self.edits_sent(&cmds);
        cmds
    }

    /// Studio's switches for what is selected, and whether each is on: the strip's
    /// mono, a slideshow's shuffle, a text's looks, the transform's lock.
    fn studio_switches(&self) -> Vec<(Target, bool)> {
        let mut out = Vec::new();
        if let Some((_, _, strip)) = self.selected_strip() {
            out.push((Target::Mono, strip.mono));
            out.push((Target::DesktopSound, self.config.audio.desktop));
        }
        if let Some(source) = self
            .studio
            .selected
            .and_then(|i| self.studio.profile.sources().get(i))
        {
            out.push((Target::SeparateFile, self.config.webcam.separate));
            out.push((Target::Shuffle, source.slides.shuffle));
            out.push((Target::Lock, source.transform.locked));
            out.push((Target::Look(Look::Bold), source.text.bold));
            out.push((Target::Look(Look::Outline), source.text.outline));
            out.push((Target::Look(Look::Shadow), source.text.shadow));
        }
        out
    }

    /// The strip whose exact gain shows over its fader: only while a fader
    /// is adjusted or looked at, so held, else focused, else under the hand.
    pub fn gain_shown(&self) -> Option<usize> {
        if self.tab != Tab::Studio {
            return None;
        }
        [self.pressed, self.focus, Some(self.hover)]
            .into_iter()
            .flatten()
            .find_map(|t| match t {
                Target::Fader(i, _) => Some(i),
                _ => None,
            })
    }

    /// The lit line of the menu open over everything: the last the hand or the keys
    /// came to, and what Enter takes.
    fn lit_line(&self) -> Option<Target> {
        if let Some(menu) = &self.context {
            return menu.lit.map(Target::Entry);
        }
        if let Some(menu) = &self.menu {
            return Some(Target::Pick(menu.field, menu.at));
        }
        self.arranger
            .open
            .then_some(Target::Sorted(self.arranger.at))
    }

    /// How lit an open menu's line `target` is at `now`, 0 to 1.
    pub fn line_light(&self, target: Target, now: Timestamp) -> f64 {
        let lit = f64::from(u8::from(self.lit_line() == Some(target)));
        self.lines.at(&target, now).unwrap_or(lit).clamp(0.0, 1.0)
    }

    /// Everything open that comes and goes: over the window, a
    /// right-click's menu, a field's menu, the editor's and Studio's popovers, each
    /// apart, so one opened from another leaves the other as it is; Studio's lens
    /// (out of the way while its source is carried), the selected source's box and
    /// the one a press would take; a strip's exact gain; the tip; the settings page;
    /// the toast; a first-run step.
    fn opened(&self) -> [Option<crate::presence::Open>; 16] {
        use crate::presence::Open;
        let selected = self.studio.selected;
        [
            self.context.is_some().then_some(Open::Context),
            self.menu.as_ref().map(|m| Open::Menu(m.field)),
            (self.tab == Tab::Clips
                && (self.clips.field == Some(Field::Shape)
                    || self.editor.as_ref().is_some_and(|e| e.knob.is_some())))
            .then_some(Open::Knob),
            self.export_panel_live().then_some(Open::Export),
            self.dragging_timeline().then_some(Open::Readout),
            self.popover
                .as_ref()
                .map(|p| Open::Popover(std::mem::discriminant(p))),
            selected.filter(|_| !self.studio.carrying()).map(Open::Lens),
            selected.map(Open::Selection),
            self.pointed
                .filter(|i| selected != Some(*i) && !self.studio.dragging())
                .map(Open::Pointed),
            self.gain_shown().map(Open::Gain),
            self.tooltip.tip().map(Open::Tip),
            Some(Open::Page(self.system.page)),
            self.clips.toast.as_ref().map(|t| Open::Toast(t.at)),
            self.first_run.map(|step| {
                let asked = step == FirstRun::Ask;
                Open::Step(step, if asked { self.tour.question } else { 0 })
            }),
            self.tour.walk.as_ref().map(|w| Open::Words(w.at)),
            self.offer.open.is_some().then_some(Open::Offer),
        ]
    }

    /// What opened comes and what closed goes; `keys` when the keyboard
    /// did it. A source moved forward, back or along the list by its row is the
    /// same source: its lens and box stay as they are. Another source
    /// chosen is another, however like the first it looks: its own grow.
    fn watch_presence(&mut self, now: Timestamp, tokens: &Tokens, keys: bool) {
        use crate::presence::Open;
        if let Some((was, is)) = self.studio.take_moved()
            && was != is
        {
            self.presence.rekey(Open::Lens(was), Open::Lens(is));
            self.presence
                .rekey(Open::Selection(was), Open::Selection(is));
        }
        let open = self.opened().into_iter().flatten();
        self.presence
            .watch(open, self.pointer, now, tokens, self.reduced, keys);
    }

    /// Keeps a picture of each color the sources show, and only those.
    pub fn sync_colors(&mut self) {
        let shown: std::collections::BTreeSet<String> = self
            .studio
            .profile
            .sources()
            .iter()
            .filter(|s| s.kind == glint_core::scene::Kind::Color)
            .map(|s| s.color.clone())
            .collect();
        self.color_pictures.retain(|color, _| shown.contains(color));
        for color in shown {
            self.color_pictures
                .entry(color)
                .or_insert_with_key(|c| color_picture(c));
        }
    }

    fn handle(&mut self, msg: Msg, now: Timestamp, layout: &Layout, tokens: &Tokens) -> Vec<Cmd> {
        if self.intro_takes(&msg, now) || self.offer_takes(&msg) {
            return Vec::new();
        }
        match msg {
            Msg::Pointer(x, y) => {
                if self.pointer != (x, y) {
                    self.controls.wake(now, tokens);
                }
                self.pointer = (x, y);
                self.hand.enter(now, tokens);
                // An icon-only control under it: its tip waits a beat. A drag keeps
                // the hand, whatever it passes.
                let under = self.held_control().unwrap_or_else(|| layout.hit(x, y));
                self.point_at(under, now, tokens);
                // On the lens, between its beads too, its card stays lifted and its
                // beads whole.
                let on_lens = self.lens_follows(x, y, layout);
                let card = self
                    .card_under_hand()
                    .or_else(|| on_lens.then(|| self.clips.lensed.clone()).flatten());
                crate::keyed::lift(&mut self.lift, card.as_deref(), now, tokens, self.reduced);
                self.search_pointer(now, tokens);
                self.pointed = self.point_source(layout, tokens);
                if self.first_run.is_none() && !self.palette.open {
                    // What is dragged onto it opens nothing: the hand is its own.
                    let over = self.held_control().is_none() && layout.chrome.over(x, y);
                    self.island.pointer(over, self.config.window.island, now);
                }
                let near = layout.chrome.nearness(x, y, tokens.island.reach);
                self.island.nearness(near, now, tokens, self.reduced);
                // The pointer over a menu's entry takes the keyboard's place there.
                if let (Some(menu), Target::Pick(field, i)) = (&mut self.menu, self.hover)
                    && menu.field == field
                {
                    menu.at = i;
                }
                if let (Some(menu), Target::Entry(i)) = (&mut self.context, self.hover) {
                    menu.lit = Some(i);
                }
                if let (true, Target::Sorted(i)) = (self.arranger.open, self.hover) {
                    self.arranger.at = i;
                }
                if let Some(cmds) = self.card_dragged(tokens) {
                    return cmds;
                }
                if self.tab == Tab::Clips
                    && let Some(pressed) = self.pressed
                    && let Some(cmds) = self.editor_pointer(pressed, now, layout, tokens)
                {
                    return cmds;
                }
                match self.pressed {
                    Some(Target::Scrub(_)) => {
                        let at = layout.clips.scrub_value(x);
                        let to = self.playback.transport.duration.mul_f32(at);
                        self.playback.transport.seek(to, now);
                        return vec![self.sync(now)];
                    }
                    Some(Target::Seek(_)) => {
                        let at = layout.clips.seek_value(x);
                        return vec![self.seek_along(at, now)];
                    }
                    Some(Target::Volume(i, _)) => {
                        self.playback
                            .mix
                            .set_volume(i, layout.clips.volume_value(i, x));
                        return vec![self.gains()];
                    }
                    Some(Target::Listen(_)) => {
                        let at = layout.clips.listen_value(x);
                        self.config.sound.listen = glint_core::config::Volume::new(at);
                        return vec![self.gains()];
                    }
                    Some(Target::OutQuality(_)) => {
                        return self.out_quality(layout.clips.quality_value(x));
                    }
                    _ => {}
                }
                // A fader and the balance follow the pointer; each is written once,
                // where it is let go.
                if let Some(Target::Fader(i, _)) = self.pressed {
                    self.move_fader(i, layout.studio.fader_value(i, x), tokens);
                }
                if let Some(Target::Balance(_)) = self.pressed
                    && let Some((i, ..)) = self.selected_strip()
                {
                    let value = layout.studio.balance_value(x);
                    self.change_strip(i, |s| s.balance = value);
                }
                // The opacity slider follows the pointer; one undo step per drag.
                if let Some(Target::Opacity(_)) = self.pressed
                    && let Some(i) = self.studio.selected
                    && let Some(s) = self.studio.profile.sources_mut().get_mut(i)
                {
                    s.opacity = layout.studio.slider_value(x);
                }
                // So do the color picker's square and strip.
                if let Some(Target::Shade(..) | Target::Hue(_)) = self.pressed {
                    self.pick_color(self.pressed, layout, x, y);
                }
                if let Some(Target::Knob(knob, _)) = self.pressed {
                    knob.set_fraction(&mut self.overlay, layout.system.knob_value(knob, x));
                }
                if let Some(Target::Dial(dial, _)) = self.pressed
                    && dial.live(&self.config)
                {
                    let at = layout.system.dial_value(dial, x);
                    dial.set_fraction(&mut self.config, f64::from(at));
                }
                if let Some(Target::Source(_)) = self.pressed
                    && self.studio.lifting()
                {
                    self.studio_lift_to(y, layout);
                    // Lit where its layer went.
                    if let Some(held) = self.held_control() {
                        (self.hover, self.under) = (held, held);
                        self.pointed = self.studio.selected;
                    }
                }
                if self.studio.dragging() {
                    let p = layout.to_frame(x, y);
                    let snap = (tokens.layout.snap / layout.canvas_scale.max(1e-6)) as f32;
                    // The turn holds to its steps unless Shift is held.
                    let t = &tokens.studio;
                    let steps =
                        (!self.held.shift).then_some((t.turn_step as f32, t.turn_snap as f32));
                    self.studio.drag_to(p, snap, steps);
                }
                Vec::new()
            }
            Msg::Press => {
                self.tooltip.hush(now, tokens);
                // The release before it never came (another window took the mouse): what
                // was held ends first.
                let mut out = self.end_held(now);
                self.controls.wake(now, tokens);
                let open = self.menu.is_some() || self.context.is_some();
                out.extend(self.press(now, layout, tokens));
                // The press that closes a menu is no part of a double click.
                if !open {
                    out.extend(self.picture_pressed(now, layout));
                }
                out
            }
            Msg::Context => {
                self.tooltip.hush(now, tokens);
                self.right_click(now, layout, tokens)
            }
            Msg::Scroll(dy) | Msg::Wheel(dy) => {
                let smooth = matches!(msg, Msg::Wheel(_));
                self.tooltip.hush(now, tokens);
                // Nothing scrolls under the search.
                if self.palette.open {
                    return Vec::new();
                }
                // A menu stays with its field, and a popover with its button:
                // scrolling closes them, and a right-click's menu with them.
                self.menu = None;
                self.popover = None;
                self.context = None;
                self.close_arranger(now, tokens);
                if self.tab == Tab::Clips
                    && self.clips.showing().is_some()
                    && let Some(cmds) = self.editor_scroll(dy, now, layout, tokens)
                {
                    return cmds;
                }
                if self.tab == Tab::Clips && self.clips.showing().is_none() {
                    // One turn moves less than a screen, so nothing is skipped.
                    let view = layout.clips.list.h;
                    let step = dy.clamp(-view * SCROLL_MAX_SHARE, view * SCROLL_MAX_SHARE);
                    let max = layout.clips.max_scroll();
                    self.scroll_to(Scroller::Clips, step, max, smooth, now, tokens);
                }
                if self.tab == Tab::System && self.first_run.is_none() {
                    let max = layout.system.max_scroll();
                    self.scroll_to(Scroller::System, dy, max, smooth, now, tokens);
                }
                if self.tab == Tab::Studio && self.first_run.is_none() {
                    let (x, y) = self.pointer;
                    let l = &layout.studio;
                    if l.list
                        .is_some_and(|r| x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h)
                    {
                        let max = l.max_scroll();
                        self.studio_scroll = self.studio_scroll.min(max);
                        self.scroll_to(Scroller::Studio, dy, max, smooth, now, tokens);
                    }
                }
                Vec::new()
            }
            // Only the timeline goes sideways.
            Msg::Sideways(dx) => {
                if self.clip_shown() {
                    self.tooltip.hush(now, tokens);
                    self.editor_pan(dx, layout);
                }
                Vec::new()
            }
            Msg::Captioned { key, px, picture } => {
                self.captioned(key, px, picture);
                Vec::new()
            }
            Msg::Text(text) => {
                if self.search_typed(&text, tokens) {
                    return Vec::new();
                }
                if self.game_typed(&text) {
                    return Vec::new();
                }
                if self.words_typed(&text) || self.name_typed(&text) || self.title_typed(&text) {
                    return Vec::new();
                }
                if self.field_text(&text) {
                    return Vec::new();
                }
                if self.tab == Tab::Clips {
                    self.refiltered(now, layout, tokens, |clips| clips.typed(&text));
                }
                Vec::new()
            }
            Msg::Library(index) => {
                let (cards, names) = self.shown(layout);
                self.clips.take_index(*index, now, &cards);
                self.keep_measured();
                self.clips.glide_from(&[], &names, now);
                let games = self.games.ask(&self.clips.index);
                let mut out: Vec<Cmd> = games.map(Cmd::Identify).into_iter().collect();
                // Read anew, its drive may be back.
                out.extend(self.read_again());
                if self.review.is_some() {
                    out.extend(self.review_now(now, layout, tokens));
                }
                out
            }
            Msg::Thumb(key, picture) => {
                self.clips.take_thumb(key, picture);
                Vec::new()
            }
            Msg::Identified(identity) => {
                self.games.take(*identity);
                Vec::new()
            }
            Msg::Today(today, yesterday) => {
                self.clips.today = (today, yesterday);
                Vec::new()
            }
            // Every motion started from now on takes the new way; one under way
            // finishes as it began.
            Msg::Reduced(on) => {
                self.reduced = on;
                Vec::new()
            }
            Msg::Show(tab) => self.switch(tab, false, now, tokens),
            Msg::EditorLoaded(loaded) => self.take_loaded(*loaded, now),
            Msg::Film(from, at_us, picture, bars) => {
                self.take_film(&from, at_us, picture, bars);
                Vec::new()
            }
            Msg::Moment(id, at_us, picture) => {
                self.scrub.take(&id, at_us, picture);
                Vec::new()
            }
            Msg::ExportAnswer(id, answer) => self.export_answer(&id, &answer, now),
            Msg::Presets(presets) => {
                self.presets = *presets;
                Vec::new()
            }
            Msg::Webhook(stored) => {
                self.webhook = stored;
                Vec::new()
            }
            Msg::Copied(paths, done) => self.copied(&paths, done, now),
            Msg::EditsSaved { id, saved } => self.edits_saved(&id, saved, now),
            Msg::Sent { clip, path, sent } => self.sent(&clip, &path, sent, now),
            Msg::ExePicked(pick, path) => self.exe_picked(pick, path.as_deref()),
            Msg::Startup(on) => {
                self.system.startup = on;
                Vec::new()
            }
            Msg::Pc(pc) => {
                self.pc = pc;
                self.advise();
                Vec::new()
            }
            Msg::Newer { tag, ask } => {
                self.release_found(tag, ask);
                Vec::new()
            }
            Msg::Update(came) => self.update_came(came, now),
            Msg::Pasted(taken) => {
                vec![Cmd::Cue(if taken { cue::CONFIRM } else { cue::FAILED })]
            }
            Msg::Shape { maximized, full } => {
                self.maximized = maximized;
                // Left another way (Windows' own keys): nothing is full screen.
                if !full {
                    self.full = None;
                } else if self.full.is_none() {
                    self.full = Some(Full::Window);
                }
                Vec::new()
            }
            // The clip holds its place rather than run on unseen and unheard.
            Msg::GpuGone => {
                self.playback.transport.hold(now);
                self.opening = false;
                Vec::new()
            }
            Msg::GpuBack => self.play_anew(now),
            Msg::Closing => self.closing(now),
            Msg::Focused(focused) => {
                self.focused = focused;
                if focused {
                    return Vec::new();
                }
                // A right-click's menu goes with the focus, as Windows' do. So does
                // what is held: the window that takes it may take the release too.
                self.context = None;
                self.released(now)
            }
            Msg::Held(mods) => {
                let was = self.held;
                self.held = mods;
                self.hold_modifiers(was, mods);
                Vec::new()
            }
            Msg::PointerLeft => {
                (self.hover, self.under) = (Target::None, Target::None);
                // The hand gone, its card's beads go with it.
                self.clips.lensed = None;
                self.touch.point(Target::None, now, tokens);
                crate::keyed::lift(&mut self.lift, None, now, tokens, self.reduced);
                self.pointed = None;
                self.controls.leave(now, tokens);
                self.hand.leave(now, tokens);
                self.island.pointer(false, self.config.window.island, now);
                self.island.nearness(0.0, now, tokens, self.reduced);
                self.tooltip.point(None, now, tokens);
                Vec::new()
            }
            Msg::Release => {
                let card = self.card_let_go(layout);
                let mut out = self.released(now);
                if let Some(card) = card {
                    out.extend(self.activate(card, now, layout, tokens));
                }
                out
            }
            Msg::Key(key, mods) => {
                self.tooltip.hush(now, tokens);
                self.controls.wake(now, tokens);
                let was = self.focus;
                let out = self.key(key, mods, now, tokens, layout);
                // The keyboard come to rest on an icon-only control, or on a setting
                // whose name needs knowing its field: its name and key, or its
                // sentence, wait a beat there, as under the pointer.
                let rested = self
                    .focus
                    .filter(|f| Some(*f) != was && crate::tooltip::tip(self, *f).is_some());
                if rested.is_some() {
                    self.tooltip.point(rested, now, tokens);
                }
                out
            }
            Msg::Connected(up) => {
                self.connected = up;
                if up {
                    self.edits_again(now);
                    // One started anew counts from the start: its library may be
                    // another under the number last seen.
                    self.clips.asked = None;
                    vec![
                        Cmd::Ask(Request::Profiles),
                        Cmd::Ask(Request::Status { sources: false }),
                        Cmd::LoadWebhook,
                    ]
                } else {
                    Vec::new()
                }
            }
            Msg::Status(status) => {
                let revision = status.library_revision;
                let before = self.captured_exe().map(str::to_owned);
                let edited = self.editing_exe();
                let mut out = self.export_news(&status, now);
                self.take_status(*status);
                out.extend(self.capture_moved(before.as_deref(), edited));
                self.told = true;
                // The welcome's keys were refused once they were chosen: it is back
                // at them.
                if self.past_keys() && self.save_keys_taken() {
                    self.first_run = Some(FirstRun::Hotkey);
                    self.step_at = now;
                    out.push(Cmd::Cue(cue::FAILED));
                }
                self.advise();
                let dos = self.clips.revision(revision);
                out.extend(self.review_told(!dos.is_empty(), now, layout, tokens));
                out.extend(self.run(dos));
                out.extend(self.keep_drafts(now));
                out.extend(self.follow());
                out.extend(self.borrow_keys(now));
                out
            }
            Msg::Profiles(profiles) => {
                let (exe, was) = (
                    self.studio.profile.exe.clone(),
                    self.studio.profile.shown_index(),
                );
                self.profiles = Some(*profiles);
                let mut out = self.keep_drafts(now);
                self.show_profile();
                self.scene_stepped(&exe, was, now, tokens);
                out.extend(self.follow());
                // The chooser shows the games captured by name and icon.
                let known = self
                    .profiles
                    .as_ref()
                    .map(Profiles::known)
                    .unwrap_or_default();
                out.extend(self.games.ask_seen(&known).map(Cmd::Identify));
                out
            }
            Msg::ImagePicked(path) => {
                let Some(path) = path else {
                    return Vec::new();
                };
                let edit = self.studio.add(glint_core::scene::Source::image(path));
                let mut out = self.send_profile(edit, now);
                out.extend(self.load_images());
                out
            }
            Msg::VideoPicked(path) => {
                let Some(path) = path else {
                    return Vec::new();
                };
                let edit = self.studio.add(glint_core::scene::Source::video(path));
                self.send_profile(edit, now)
            }
            Msg::SlidesPicked(folder) => {
                let Some(folder) = folder else {
                    return Vec::new();
                };
                let edit = self
                    .studio
                    .add(glint_core::scene::Source::slideshow(folder));
                self.send_profile(edit, now)
            }
            Msg::Slides { folder, files } => {
                self.slides_listed(&folder, files);
                Vec::new()
            }
            Msg::Image(path, picture) => {
                match &picture {
                    Some(p) => {
                        self.studio.images.insert(path.clone(), (p.width, p.height));
                    }
                    None => self.slide_unread(&path),
                }
                self.images.insert(path, picture);
                Vec::new()
            }
            Msg::Levels(levels) => {
                self.take_levels(levels, now, tokens);
                Vec::new()
            }
            Msg::Preview(preview) => {
                self.serial += 1;
                let serial = self.serial;
                // The live game shows only while it is the game being edited.
                if let Some(game) = preview.game.filter(|_| self.live()) {
                    self.studio.game = (game.width.max(1), game.height.max(1));
                    self.game_frame = Some(picture(game, 0x6A_0000_0000 + serial));
                }
                self.webcam_frame = preview.webcam.map(|w| {
                    self.studio.webcam = Some((w.width.max(1), w.height.max(1)));
                    picture(w, 0x7C_0000_0000 + serial)
                });
                if self.webcam_frame.is_none() {
                    self.studio.webcam = None;
                }
                // A display or a window looks the same whichever game is edited.
                self.studio.captured = preview
                    .captures
                    .iter()
                    .map(|(key, image)| (key.clone(), (image.width.max(1), image.height.max(1))))
                    .collect();
                self.capture_frames = preview
                    .captures
                    .into_iter()
                    .zip(0u64..)
                    .map(|((key, image), i)| {
                        (key, picture(image, 0x5D_0000_0000_0000 + (serial << 8) + i))
                    })
                    .collect();
                Vec::new()
            }
            Msg::Reference(exe, picture) => {
                // A late answer for a game no longer edited is dropped.
                if exe.eq_ignore_ascii_case(&self.editing_exe()) {
                    self.reference = Some((exe, picture));
                    self.fit_reference();
                }
                Vec::new()
            }
            Msg::PickFailed => vec![Cmd::Cue(cue::FAILED)],
            Msg::FolderPicked(folder) => {
                let mut out = Vec::new();
                // Closed without a choice, first run waits where it was.
                let picked = folder.is_some();
                if let Some(folder) = folder {
                    self.folder.clone_from(&folder);
                    out.push(Cmd::SetClipsFolder(folder));
                    out.push(Cmd::Cue(cue::CONFIRM));
                }
                if picked && self.first_run == Some(FirstRun::Folder) {
                    out.extend(self.step_on(now));
                }
                out
            }
            Msg::Answer(Response::Done) => {
                self.glint.trigger(now, GlintKind::Full, self.reduced);
                vec![Cmd::Cue(cue::CONFIRM)]
            }
            // What the service could not keep is not shown as if it were: Studio is on
            // what it last said again.
            Msg::Answer(Response::Failed(_)) => {
                self.show_profile();
                vec![Cmd::Cue(cue::FAILED)]
            }
            Msg::Answer(_) => Vec::new(),
            Msg::Unwritten(changes, had) => self.unwritten(&changes, &had),
        }
    }

    /// What the hand still holds ends where it is, as if let go.
    fn end_held(&mut self, now: Timestamp) -> Vec<Cmd> {
        let dragged = self.studio.dragging()
            || self.studio.lifting()
            || self.editor.as_ref().is_some_and(|e| e.drag.is_some());
        if dragged || self.held_control().is_some() {
            self.released(now)
        } else {
            Vec::new()
        }
    }

    /// The main button came up: what it held ends where it is, and what that changed is
    /// written once.
    fn released(&mut self, now: Timestamp) -> Vec<Cmd> {
        self.touch.up(now);
        self.grab = None;
        let slider = matches!(
            self.pressed,
            Some(Target::Opacity(_) | Target::Shade(..) | Target::Hue(_))
        );
        // An overlay slider is written once, where it was let go.
        if let Some(Target::Knob(..)) = self.pressed {
            self.pressed = None;
            return self.overlay_changed();
        }
        // So is the listening level.
        if let Some(Target::Listen(_)) = self.pressed {
            self.pressed = None;
            let sound = self.config.sound.clone();
            return system::write(vec![Section::Sound(sound)], cue::SELECT);
        }
        // So is a System slider.
        if let Some(Target::Dial(dial, _)) = self.pressed {
            self.pressed = None;
            return self.dial_released(dial);
        }
        // And a mixer strip's fader or balance.
        let strip = match self.pressed {
            Some(Target::Fader(i, _)) => self.strips().into_iter().nth(i),
            Some(Target::Balance(_)) => self.selected_strip().map(|(_, s, t)| (s, t)),
            _ => None,
        };
        if let Some((source, _)) = strip {
            self.pressed = None;
            return self.write_strip(&source, now);
        }
        self.pressed = None;
        if self.tab == Tab::Clips {
            return self.editor_release(now);
        }
        let mut edit = self.studio.release();
        if slider {
            edit = Edit::Scene;
        }
        self.send_profile(edit, now)
    }

    /// Asks for the first frame of every image source not yet asked for.
    fn load_images(&mut self) -> Vec<Cmd> {
        let wanted: Vec<String> = self
            .studio
            .profile
            .sources()
            .iter()
            .filter(|s| s.kind == glint_core::scene::Kind::Image && !s.path.is_empty())
            .map(|s| s.path.clone())
            .filter(|p| !self.images.contains_key(p))
            .collect();
        wanted
            .into_iter()
            .map(|path| {
                self.images.insert(path.clone(), None);
                Cmd::LoadImage(path)
            })
            .collect()
    }

    fn press(&mut self, now: Timestamp, layout: &Layout, tokens: &Tokens) -> Vec<Cmd> {
        let target = layout.hit(self.pointer.0, self.pointer.1);
        // A disabled control takes the press and refuses it: it does not
        // give, what lies under it never acts, and what it sits on stays open.
        if !crate::able::can(self, target) {
            self.pressed = None;
            return vec![Cmd::Cue(cue::FAILED)];
        }
        self.touch.down(target, now, tokens);
        // The offer takes the press, but for the window's own buttons.
        if self.offer.open.is_some()
            && !matches!(
                target,
                Target::Minimize | Target::Maximize | Target::Close | Target::Drag
            )
        {
            self.pressed = None;
            return self.offer_target(target, now, tokens);
        }
        // A right-click's menu takes the press: an entry is chosen, its glass does
        // nothing, and anywhere else closes it.
        if self.context.is_some() {
            self.pressed = None;
            return match target {
                Target::Entry(i) => self.choose_entry(i, now, layout, tokens),
                Target::None => Vec::new(),
                _ => {
                    self.context = None;
                    Vec::new()
                }
            };
        }
        // The open export panel: its controls, its button and the crop
        // take a press as they do; anywhere else closes it.
        if target == Target::Dismiss
            && self.tab == Tab::Clips
            && self.editor.as_ref().is_some_and(|e| e.panel)
        {
            self.pressed = None;
            return self.export_setup(Setup::Panel, false, false, now, tokens);
        }
        // The transition menu likewise: its blends and length act, a
        // knob opens its own, anywhere else closes it.
        if self.editor.as_ref().is_some_and(|e| e.knob.is_some())
            && !matches!(
                target,
                Target::TransitionBlend(_) | Target::TransitionLength(_) | Target::Transition(_)
            )
        {
            if let Some(e) = self.editor.as_mut() {
                e.knob = None;
            }
            self.pressed = None;
            return Vec::new();
        }
        if self.menu.is_some() {
            self.pressed = None;
            return if let Target::Pick(field, i) = target {
                self.pick(field, i, now)
            } else {
                self.menu = None;
                Vec::new()
            };
        }
        // A press away from the open Island closes it, and still does what it does.
        if self.island.open && !layout.chrome.over(self.pointer.0, self.pointer.1) {
            self.island.set_open(false, now, tokens, self.reduced);
        }
        // A press anywhere but the field being typed in keeps what was typed.
        let mut out = Vec::new();
        if self
            .typing
            .as_ref()
            .is_some_and(|t| target != Target::Field(t.field))
        {
            out = self.commit_typing(now);
        }
        // So do words being typed.
        if self.words.is_some() && target != Target::Words {
            out.extend(self.commit_words(now));
        }
        if self.scene_name.is_some() && target != Target::SceneName {
            out.extend(self.commit_name(now));
        }
        // And a title's, but for its size.
        if self.editor.as_ref().is_some_and(|e| e.drafting.is_some())
            && !matches!(target, Target::TitleSize(_))
        {
            out.extend(self.commit_title(now));
        }
        self.pressed = Some(target);
        self.focus = None;
        self.opened_from = None;
        // A press anywhere else leaves a hotkey being set as it was.
        if let Some((i, _)) = self.system.binding
            && target != Target::Bind(i)
        {
            self.system.binding = None;
        }
        // And the interact keys.
        if target != Target::InteractKeys {
            self.system.holding = None;
        }
        // The ground lets go of those picked, as Explorer's does.
        if target == Target::None {
            self.clips.picked.clear();
        }
        if let Target::Card(i) = target
            && self.library_shown()
        {
            out.extend(self.card_pressed(i, now));
            return out;
        }
        out.extend(self.activate(target, now, layout, tokens));
        out
    }

    /// The overlay's settings changed: write them, and say so.
    fn overlay_changed(&mut self) -> Vec<Cmd> {
        vec![
            Cmd::SetOverlay(Box::new(self.overlay.clone())),
            Cmd::Cue(cue::SELECT),
        ]
    }

    fn change_overlay(&mut self, change: impl FnOnce(&mut OverlaySettings)) -> Vec<Cmd> {
        change(&mut self.overlay);
        self.overlay_changed()
    }

    /// What `target` does when clicked, or chosen from the keyboard.
    fn activate(
        &mut self,
        target: Target,
        now: Timestamp,
        layout: &Layout,
        tokens: &Tokens,
    ) -> Vec<Cmd> {
        // A switch answers with its own latch, on or off, in place of the select
        // tick: pressed, it turns from what it was.
        let was = self.switch_state(target, layout);
        let mut cmds = self.act(target, now, layout, tokens);
        if let Some(was) = was {
            for cmd in &mut cmds {
                if *cmd == Cmd::Cue(cue::SELECT) {
                    *cmd = Cmd::Cue(if was { cue::OFF } else { cue::ON });
                }
            }
        }
        cmds
    }

    /// Where `scroller` is shown.
    fn scroll_of(&self, scroller: Scroller) -> f64 {
        match scroller {
            Scroller::Clips => self.clips.scroll,
            Scroller::System => self.system.scroll,
            Scroller::Studio => self.studio_scroll,
        }
    }

    fn set_scroll(&mut self, scroller: Scroller, at: f64) {
        match scroller {
            Scroller::Clips => self.clips.scroll = at,
            Scroller::System => self.system.scroll = at,
            Scroller::Studio => self.studio_scroll = at,
        }
    }

    /// Scrolls `scroller` by `dy`, within 0 to `max`: a wheel's notch glides there
    /// from where the last was going; a touchpad's step is there at once.
    fn scroll_to(
        &mut self,
        scroller: Scroller,
        dy: f64,
        max: f64,
        smooth: bool,
        now: Timestamp,
        tokens: &Tokens,
    ) {
        let shown = self.scroll_of(scroller);
        let max = max.max(0.0);
        if smooth {
            let to = (self.coasts.base(scroller, shown) + dy).clamp(0.0, max);
            let at = self
                .coasts
                .notch(scroller, shown, to, now, tokens, self.reduced);
            self.set_scroll(scroller, at);
        } else {
            self.coasts.stop(scroller);
            self.set_scroll(scroller, (shown + dy).clamp(0.0, max));
        }
    }

    /// Page Up and Page Down go `view` px along `scroller`, less what the edge of
    /// one screen shows of the next; Home and End to its ends: it glides there as a
    /// wheel's notch does. Whether `key` is one of them.
    fn page_key(
        &mut self,
        key: Key,
        scroller: Scroller,
        (view, max): (f64, f64),
        now: Timestamp,
        tokens: &Tokens,
    ) -> bool {
        use glint_core::hotkey::Key as H;
        let page = (view - tokens.layout.edge).max(tokens.layout.row);
        let by = match key {
            Key::Other(H::PageUp) => -page,
            Key::Other(H::PageDown) => page,
            Key::Other(H::Home) => f64::NEG_INFINITY,
            Key::Other(H::End) => f64::INFINITY,
            _ => return false,
        };
        self.scroll_to(scroller, by, max, true, now, tokens);
        true
    }

    /// Brings the place `r` of `scroller` (laid out as the page is shown now) whole
    /// within `band`, the page reaching `max`. Moved by the keys (`glide` at that
    /// time), the page glides there as a wheel's notch does, from where it is going;
    /// else (a search's find) it is there at once.
    fn bring_into_view(
        &mut self,
        scroller: Scroller,
        r: glint_ui::scene::Rect,
        band: (f64, f64),
        max: f64,
        tokens: &Tokens,
        glide: Option<Timestamp>,
    ) {
        let shown = self.scroll_of(scroller);
        let base = glide.map_or(shown, |_| self.coasts.base(scroller, shown));
        let Some(to) = crate::coast::into_view((r.y, r.h), band, shown, base, max) else {
            return;
        };
        let at = if let Some(now) = glide {
            self.coasts
                .notch(scroller, shown, to, now, tokens, self.reduced)
        } else {
            self.coasts.stop(scroller);
            to
        };
        self.set_scroll(scroller, at);
    }

    /// Moves each page gliding to where it is at `now`.
    fn coast(&mut self, now: Timestamp) {
        let shown = [
            (Scroller::Clips, self.clips.scroll),
            (Scroller::System, self.system.scroll),
            (Scroller::Studio, self.studio_scroll),
        ];
        let moved = self.coasts.advance(now, |s| {
            shown
                .iter()
                .find(|(t, _)| *t == s)
                .map_or(f64::NAN, |(_, v)| *v)
        });
        for (scroller, at) in moved {
            self.set_scroll(scroller, at);
        }
    }

    /// Whether `target` is drawn as a switch here, and if so whether it is on. The
    /// same setting pressed some other way (Studio's handle shows the sources as a
    /// System switch does) keeps its own cue.
    fn switch_state(&self, target: Target, layout: &Layout) -> Option<bool> {
        if self.first_run.is_some() {
            return (target == Target::Startup).then(|| crate::system_view::switched(self, target));
        }
        match self.tab {
            Tab::System if layout.system.switches.iter().any(|(t, _)| *t == target) => {
                Some(crate::system_view::switched(self, target))
            }
            Tab::Studio => self
                .studio_switches()
                .into_iter()
                .find(|(t, _)| *t == target)
                .map(|(_, on)| on),
            Tab::Clips if target == Target::Webcam => {
                self.editor.as_ref().map(|e| e.edits().webcam)
            }
            _ => None,
        }
    }

    fn act(
        &mut self,
        target: Target,
        now: Timestamp,
        layout: &Layout,
        tokens: &Tokens,
    ) -> Vec<Cmd> {
        // The title bar comes before any tab's own controls: a tab that handles its
        // own presses must not swallow these. Typing in a field ends, keeping it.
        // The Island, pressed: open to stay until a place is chosen; pressed open,
        // it closes.
        // The search's finds, and anywhere else closes it.
        if let Target::Hit(i) = target {
            return self.search_pressed(i, now, tokens, layout);
        }
        if target == Target::Dismiss && self.palette.open {
            self.palette.close(now, tokens);
            return Vec::new();
        }
        if target == Target::Island {
            let open = !self.island.open;
            self.island.set_open(open, now, tokens, self.reduced);
            self.island.held = open;
            return vec![Cmd::Cue(cue::SELECT)];
        }
        if matches!(
            target,
            Target::Tab(_)
                | Target::Close
                | Target::Minimize
                | Target::Maximize
                | Target::Drag
                | Target::Ring
        ) {
            let mut out = self.keep_clip_text(now);
            out.extend(match target {
                Target::Tab(tab) => self.switch(tab, false, now, tokens),
                Target::Close => vec![Cmd::Close],
                Target::Minimize => vec![Cmd::Minimize],
                // Full screen is left first: Windows does not maximize a full-screen
                // window.
                Target::Maximize => {
                    let mut out = self.set_full(None);
                    out.push(Cmd::Maximize);
                    out
                }
                // Seconds 0: the save hotkey's own length.
                Target::Ring => vec![Cmd::Ask(Request::Save { seconds: 0 })],
                _ => self.strip_pressed(now),
            });
            return out;
        }
        // A field and its menu work alike on every tab.
        match target {
            Target::Field(field) => return self.field_pressed(field),
            Target::Open(field) => return self.toggle_menu(field),
            Target::Pick(field, i) => return self.pick(field, i, now),
            Target::Dismiss => {
                self.menu = None;
                self.popover = None;
                self.close_arranger(now, tokens);
                return Vec::new();
            }
            _ => {}
        }
        if let Some(cmds) = self.welcome_target(target, now, tokens) {
            return cmds;
        }
        if self.tab == Tab::Clips && self.first_run.is_none() {
            return self.clips_target(target, now, layout, tokens);
        }
        // System's search chip: the Island grows into the one question, System's
        // own first.
        if target == Target::Search && self.tab == Tab::System && !self.palette.open {
            return self.open_search(now, tokens, layout);
        }
        if let Target::Reset(i) = target
            && self.tab == Tab::System
        {
            return self.system_reset(i, now, layout, tokens);
        }
        if let Target::AddGame(list) = target
            && self.tab == Tab::System
            && self.first_run.is_none()
        {
            return self.add_game_pressed(list, now, layout, tokens);
        }
        if self.tab == Tab::System
            && self.first_run.is_none()
            && let Some(cmds) = self.system_target(target, now, tokens)
        {
            return cmds;
        }
        if self.tab == Tab::Studio
            && self.first_run.is_none()
            && let Some(cmds) = self.mixer_target(target, now, tokens)
        {
            return cmds;
        }
        if self.tab == Tab::Studio
            && self.first_run.is_none()
            && let Some(cmds) = self.studio_target(target, now, tokens)
        {
            return cmds;
        }
        match target {
            Target::AddSound(i) => self.add_sound(i, now),
            Target::OverlayOn => self.change_overlay(|o| o.enabled = !o.enabled),
            Target::Hud => self.change_overlay(|o| o.hud = !o.hud),
            Target::Orbit => self.change_overlay(|o| o.orbit = !o.orbit),
            Target::Convergence => self.change_overlay(|o| o.convergence = !o.convergence),
            // Set by pressing the keys, as a hotkey is.
            Target::InteractKeys => {
                self.system.holding = Some(self.overlay.interact.clone());
                Vec::new()
            }
            Target::Corner(corner) if corner != self.overlay.corner => {
                self.change_overlay(|o| o.corner = corner)
            }
            // The overlay's own press cue is the first heard, as the ring's save
            // plays none of the app's.
            Target::PlayOverlay => vec![Cmd::Ask(Request::PreviewOverlay)],
            Target::Knob(knob, at) => {
                knob.set_fraction(&mut self.overlay, at);
                Vec::new()
            }
            Target::Event(i) => self.change_overlay(|o| toggle_event(o, i)),
            Target::Canvas => {
                let p = layout.to_frame(self.pointer.0, self.pointer.1);
                if self.studio.press(p, Self::reach(layout, tokens)) {
                    self.glint.trigger(now, GlintKind::Selection, self.reduced);
                    vec![Cmd::Cue(cue::SELECT)]
                } else {
                    Vec::new()
                }
            }
            Target::Folder => vec![Cmd::PickFolder],
            Target::Startup => system::turn_startup(self.system.startup),
            _ => Vec::new(),
        }
    }

    /// The window moved: the press that moves it is the first of no double click.
    pub fn window_moved(&mut self) {
        self.strip_press = None;
        if let Some(walk) = &mut self.tour.walk {
            walk.practice.app.window_moved();
        }
    }

    /// The strip along the window's top, pressed: the window moves with the hand;
    /// twice, as a double click, it is maximized or restored, as by any title bar.
    /// Full screen, it stays on its screen.
    fn strip_pressed(&mut self, now: Timestamp) -> Vec<Cmd> {
        if self.full.is_some() {
            self.strip_press = None;
            return Vec::new();
        }
        if self.second_press(now) {
            return vec![Cmd::Maximize];
        }
        vec![Cmd::DragWindow]
    }

    fn confirm_hotkey(&mut self, now: Timestamp) -> Vec<Cmd> {
        self.config.hotkeys.save.clone_from(&self.hotkey);
        let mut out = vec![
            Cmd::SetSaveHotkey(self.hotkey.clone()),
            Cmd::Cue(cue::CONFIRM),
        ];
        if self.first_run == Some(FirstRun::Hotkey) {
            out.extend(self.step_on(now));
        }
        out
    }

    /// A key combination as a hotkey, if it is one (it needs a modifier unless it is
    /// a function key).
    fn as_hotkey(key: Key, mods: Mods) -> Option<String> {
        let key = match key {
            Key::F(n) => HotKey::F(n),
            Key::Letter(c) => HotKey::Letter(c),
            Key::Digit(d) => HotKey::Digit(d),
            Key::Delete => HotKey::Delete,
            Key::Other(k) => k,
            _ => return None,
        };
        let hotkey = Hotkey {
            modifiers: Modifiers {
                ctrl: mods.ctrl,
                alt: mods.alt,
                shift: mods.shift,
                win: mods.win,
            },
            key,
        };
        let text = hotkey.to_string();
        Hotkey::parse(&text).ok().map(|_| text)
    }

    /// Keys on the System tab: Tab walks its controls, Enter acts on the
    /// focused one, arrows move a slider or the corner.
    fn system_key(
        &mut self,
        key: Key,
        mods: Mods,
        now: Timestamp,
        layout: &Layout,
        tokens: &Tokens,
    ) -> Vec<Cmd> {
        let along = (layout.system.view.h, layout.system.max_scroll());
        if self.page_key(key, Scroller::System, along, now, tokens) {
            return Vec::new();
        }
        // A control that turned disabled under the keyboard refuses what would
        // change it.
        let refused = self.focus.is_some_and(|f| !crate::able::can(self, f));
        match key {
            Key::Tab => {
                self.tab_on(&layout.order, mods.shift);
                self.system_show_focus(layout, now, tokens);
                Vec::new()
            }
            Key::Escape => {
                self.focus = None;
                Vec::new()
            }
            Key::Enter | Key::Space | Key::Left | Key::Right | Key::Up | Key::Down if refused => {
                vec![Cmd::Cue(cue::FAILED)]
            }
            Key::Enter | Key::Space => match self.focus {
                Some(target) if !target.keyed_only() => {
                    self.touch.tap(target, now, tokens);
                    self.activate(target, now, layout, tokens)
                }
                _ => Vec::new(),
            },
            // Up and down the list of pages, the focus going along.
            Key::Up | Key::Down if matches!(self.focus, Some(Target::Page(_))) => {
                let Some(Target::Page(page)) = self.focus else {
                    return Vec::new();
                };
                let next = page.next(key == Key::Down);
                self.focus = Some(Target::Page(next));
                self.system_page(next, now, tokens, true)
            }
            Key::Left | Key::Right | Key::Up | Key::Down => match self.focus {
                Some(Target::Dial(..) | Target::Length(_)) => {
                    self.system_arrow(key).unwrap_or_default()
                }
                Some(Target::Knob(knob, _)) => {
                    knob.nudge(&mut self.overlay, matches!(key, Key::Right | Key::Up));
                    self.overlay_changed()
                }
                Some(Target::Corner(_)) => {
                    let (mut right, mut bottom) = sides(self.overlay.corner);
                    match key {
                        Key::Left => right = false,
                        Key::Right => right = true,
                        Key::Up => bottom = false,
                        _ => bottom = true,
                    }
                    let corner = corner_of(right, bottom);
                    self.focus = Some(Target::Corner(corner));
                    if corner == self.overlay.corner {
                        Vec::new()
                    } else {
                        self.change_overlay(|o| o.corner = corner)
                    }
                }
                _ => Vec::new(),
            },
            _ => Vec::new(),
        }
    }

    fn key(
        &mut self,
        key: Key,
        mods: Mods,
        now: Timestamp,
        tokens: &Tokens,
        layout: &Layout,
    ) -> Vec<Cmd> {
        // The keyboard is only ever on a control shown: one that
        // went (its clip deleted, its toast run out, the clip or the tab it was on
        // left) lets go of it, so a key never acts on what cannot be seen.
        if let Some(focus) = self.focus
            && !layout.order.iter().any(|(_, t)| t.same(focus))
        {
            self.focus = None;
        }
        let dragging = |app: &Self| app.editor.as_ref().is_some_and(|e| e.drag.is_some());
        let dragged = dragging(self);
        let popover = self.popover.clone();
        // Tab leaves a field keeping what was typed, and closes a menu, then moves on.
        let out = if key == Key::Tab && (self.typing.is_some() || self.menu.is_some()) {
            self.menu = None;
            let mut out = self.commit_typing(now);
            out.extend(self.key_on(key, mods, now, tokens, layout));
            out
        } else {
            self.key_on(key, mods, now, tokens, layout)
        };
        // A key that changed the edits ended the drag it came in: the hand does
        // nothing more until it presses again.
        if dragged && !dragging(self) {
            self.pressed = None;
        }
        if self.tab == Tab::Studio {
            self.follow_popover(popover.as_ref(), layout, tokens);
        }
        // A drag is the hand's, from its press to its release, and so is the view it
        // moves: no key leaves one begun for a later press to carry out.
        if self.pressed.is_none()
            && let Some(e) = self.editor.as_mut()
        {
            (e.drag, e.pan) = (None, None);
        }
        out
    }

    fn key_on(
        &mut self,
        key: Key,
        mods: Mods,
        now: Timestamp,
        tokens: &Tokens,
        layout: &Layout,
    ) -> Vec<Cmd> {
        // The offer takes every key while it shows.
        if self.offer.open.is_some() {
            return self.offer_key(key, mods, now, &layout.order, tokens);
        }
        // Setting a hotkey takes every key, before any shortcut.
        if let Some(cmds) = self.binding_key(key, mods) {
            return cmds;
        }
        // Escape calls off what is dragged, before it closes anything.
        if key == Key::Escape
            && let Some(cmds) = self.call_off(now, tokens)
        {
            return cmds;
        }
        // Wherever text is typed, the keys that edit any of it.
        if let Some(cmds) = self.draft_key(key, mods, now, layout, tokens) {
            return cmds;
        }
        // The search, open, takes every key.
        if self.palette.open {
            return self.search_key(key, mods, now, tokens, layout);
        }
        // A right-click's menu, open, takes every key; Shift+F10 or the menu key
        // opens one on the selection.
        if let Some(cmds) = self.context_key(key, mods, now, tokens, layout) {
            return cmds;
        }
        // So does the arrangement popover.
        if self.arranger.open {
            return self.arranger_key(key, now, layout, tokens);
        }
        // Escape closes the open Island before anything else, at once (a keyboard
        // path).
        if key == Key::Escape && self.island.open {
            self.island.set_open(false, now, tokens, true);
            return Vec::new();
        }
        // Words being typed take the keys that edit them, and hold the rest.
        if let Some(cmds) = self.words_key(key, mods, now) {
            return cmds;
        }
        if let Some(cmds) = self.name_key(key, mods, now) {
            return cmds;
        }
        // So do a title's words.
        if self.tab == Tab::Clips
            && let Some(cmds) = self.title_key(key, mods, now)
        {
            return cmds;
        }
        // So does a menu, or a value being typed.
        if self.first_run.is_none()
            && let Some(cmds) = self.field_key(key, mods, now)
        {
            return cmds;
        }
        if !self.bare()
            && let Some(cmds) = self.export_panel_key(key, mods, now, tokens, layout)
        {
            return cmds;
        }
        // F11: full screen, and out of it.
        if key == Key::F(11) && !mods.ctrl && !mods.alt && self.first_run.is_none() {
            return self.toggle_full();
        }
        // Ctrl+K or Ctrl+F over the library: the Island becomes its search, or
        // goes back with what was typed kept.
        if matches!(key, Key::Letter('K' | 'F')) && mods.ctrl && !mods.alt && self.library_shown() {
            return self.seek_key(now);
        }
        // Ctrl+K, nothing being typed: one question over everything.
        if key == Key::Letter('K') && mods.ctrl && !mods.alt && self.first_run.is_none() {
            return self.open_search(now, tokens, layout);
        }
        // Then an open popover: Escape closes it, and Studio's own keys wait, so
        // nothing under it moves or goes.
        if self.tab == Tab::Studio && self.popover.is_some() && !mods.ctrl {
            return self.popover_key(key, mods, now, layout, tokens);
        }
        if let Some(step) = self.first_run {
            return self.welcome_key(step, key, mods, now, layout, tokens);
        }
        if self.tab == Tab::Clips && mods.ctrl && self.clips.field.is_none() {
            if self.clips.showing().is_some()
                && let Some(cmds) = self.editor_key(key, mods, now)
            {
                return cmds;
            }
            match key {
                Key::Letter('Z') if !mods.shift => {
                    let dos = self.clips.undo();
                    return self.run(dos);
                }
                Key::Letter('A') if self.library_shown() => {
                    self.clips.pick_all();
                    return Vec::new();
                }
                Key::Letter('C') if self.library_shown() => {
                    let selected = self.clips.selected.clone();
                    return self.file_cmds(Target::CardCopy(0), selected);
                }
                _ => {}
            }
        }
        if mods.ctrl {
            // Studio's undo and layers are Studio's: elsewhere they wait, so a key
            // never changes a scene out of sight.
            let studio = self.tab == Tab::Studio && self.first_run.is_none();
            return match key {
                Key::Digit(n @ 1..=3) => {
                    self.switch(Tab::ALL[usize::from(n - 1)], true, now, tokens)
                }
                Key::Letter('Z') if studio && !mods.shift => {
                    let edit = self.studio.undo();
                    self.send_profile(edit, now)
                }
                Key::Letter('Z' | 'Y') if studio => {
                    let edit = self.studio.redo();
                    self.send_profile(edit, now)
                }
                Key::Tab => {
                    let next = (self.tab.index() + if mods.shift { 2 } else { 1 }) % 3;
                    self.switch(Tab::ALL[next], true, now, tokens)
                }
                // The selected layer forward or back, as its row's arrows (up the
                // layers panel is forward).
                Key::Up | Key::Down if studio => {
                    let edit = self.studio.reorder(key == Key::Up);
                    self.send_profile(edit, now)
                }
                _ => Vec::new(),
            };
        }
        if self.tab == Tab::System {
            return self.system_key(key, mods, now, layout, tokens);
        }
        if self.tab == Tab::Clips {
            return self.clips_key(key, mods, now, layout, tokens);
        }
        if self.tab != Tab::Studio {
            return Vec::new();
        }
        self.studio_key(key, mods, now, layout, tokens)
    }
}

/// A card held down.
#[derive(Clone, Debug)]
struct Grab {
    /// Its clip.
    id: glint_core::library::ClipId,
    /// Where it was pressed.
    at: (f64, f64),
    /// Let go there, it opens.
    opens: bool,
}

/// How long a tab wipe lasts: one common beat fraction, faster from the keyboard.
pub fn wipe_length(tokens: &Tokens, keyboard: bool) -> Duration {
    let beats = if keyboard {
        tokens.tiers.common.min_beats
    } else {
        tokens.tiers.common.max_beats * 2.0 / 3.0
    };
    tokens.beats(beats)
}

/// The masks Studio offers, in order.
pub const SHAPES: [Shape; 4] = [Shape::Rect, Shape::Rounded, Shape::Circle, Shape::Chamfer];

/// A slider on the System tab's overlay card.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Knob {
    /// Size, times the default.
    Size,
    /// Seconds an event stays.
    Seconds,
    /// Strength.
    Opacity,
}

impl Knob {
    /// Top to bottom.
    pub const ALL: [Knob; 3] = [Knob::Size, Knob::Seconds, Knob::Opacity];

    /// Lowest, highest, and the step a value snaps to (so the file holds tidy
    /// numbers and the keyboard moves by a step a person can count).
    fn range(self) -> (f32, f32, f32) {
        match self {
            Knob::Size => (limits::OVERLAY_SIZE.0, limits::OVERLAY_SIZE.1, 0.05),
            Knob::Seconds => (limits::OVERLAY_SECONDS.0, limits::OVERLAY_SECONDS.1, 0.5),
            Knob::Opacity => (limits::OVERLAY_OPACITY.0, limits::OVERLAY_OPACITY.1, 0.05),
        }
    }

    /// Its value in `overlay`.
    pub fn get(self, overlay: &OverlaySettings) -> f32 {
        match self {
            Knob::Size => overlay.size,
            Knob::Seconds => overlay.seconds,
            Knob::Opacity => overlay.opacity,
        }
    }

    fn put(self, overlay: &mut OverlaySettings, value: f32) {
        let (lo, hi, step) = self.range();
        let value = ((value / step).round() * step).clamp(lo, hi);
        match self {
            Knob::Size => overlay.size = value,
            Knob::Seconds => overlay.seconds = value,
            Knob::Opacity => overlay.opacity = value,
        }
    }

    /// Where its value sits along the slider, 0 to 1.
    pub fn fraction(self, overlay: &OverlaySettings) -> f32 {
        let (lo, hi, _) = self.range();
        ((self.get(overlay) - lo) / (hi - lo)).clamp(0.0, 1.0)
    }

    /// Sets it from a place along the slider, 0 to 1, snapped to its step.
    pub fn set_fraction(self, overlay: &mut OverlaySettings, at: f32) {
        let (lo, hi, _) = self.range();
        self.put(overlay, lo + (hi - lo) * at.clamp(0.0, 1.0));
    }

    /// One step up or down.
    pub fn nudge(self, overlay: &mut OverlaySettings, up: bool) {
        let (_, _, step) = self.range();
        let value = self.get(overlay) + if up { step } else { -step };
        self.put(overlay, value);
    }
}

/// The overlay events the card lists (`glint_core::events::NAMES`): a save's own
/// first, then capture's, then sound and trouble.
pub const OVERLAY_EVENTS: [&str; 16] = [
    "pressed",
    "saved",
    "failed",
    "screenshot",
    "armed",
    "retarget",
    "wrong_target",
    "display",
    "ready",
    "reset",
    "mic",
    "webcam",
    "silent",
    "low_disk",
    "dropped",
    "stalled",
];

/// Whether the event called `name` shows in `overlay`.
pub fn shows(overlay: &OverlaySettings, name: &str) -> bool {
    !overlay.hidden.iter().any(|h| h.eq_ignore_ascii_case(name))
}

fn toggle_event(overlay: &mut OverlaySettings, i: usize) {
    let Some(name) = OVERLAY_EVENTS.get(i) else {
        return;
    };
    match overlay
        .hidden
        .iter()
        .position(|h| h.eq_ignore_ascii_case(name))
    {
        Some(at) => {
            overlay.hidden.remove(at);
        }
        None => overlay.hidden.push((*name).to_owned()),
    }
}

/// A corner as its sides: right, bottom.
pub fn sides(corner: Corner) -> (bool, bool) {
    match corner {
        Corner::TopLeft => (false, false),
        Corner::TopRight => (true, false),
        Corner::BottomLeft => (false, true),
        Corner::BottomRight => (true, true),
    }
}

/// The corner on these sides.
pub fn corner_of(right: bool, bottom: bool) -> Corner {
    match (right, bottom) {
        (false, false) => Corner::TopLeft,
        (true, false) => Corner::TopRight,
        (false, true) => Corner::BottomLeft,
        (true, true) => Corner::BottomRight,
    }
}
