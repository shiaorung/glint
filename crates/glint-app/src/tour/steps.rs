//! The guide's steps: what each says, where it is tried, what the hand does there, and
//! how it is known to be done. Data, and the few questions asked of the app.

use glint_ui::scene::Rect;
use glint_ui::strings as s;

use super::practice::Practice;
use crate::app::{App, Key, Mods, Tab};
use crate::editor::Tool;
use crate::field::Field;
use crate::system::Page;
use crate::view::{Layout, Target};

/// The guide's chapters, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chapter {
    /// The game, and the keys that save it.
    Catch,
    /// The library.
    Clips,
    /// The editor.
    Edit,
    /// Exporting and sending.
    Share,
    /// Studio.
    Studio,
    /// The settings.
    System,
    /// The window closed.
    Away,
}

impl Chapter {
    /// Every chapter.
    pub const ALL: [Chapter; 7] = [
        Self::Catch,
        Self::Clips,
        Self::Edit,
        Self::Share,
        Self::Studio,
        Self::System,
        Self::Away,
    ];

    /// Its name.
    pub fn name(self) -> &'static str {
        match self {
            Self::Catch => s::TOUR_CATCH,
            Self::Clips => s::CLIPS,
            Self::Edit => s::EDIT,
            Self::Share => s::TOUR_SHARE,
            Self::Studio => s::STUDIO,
            Self::System => s::SYSTEM,
            Self::Away => s::TOUR_AWAY,
        }
    }

    /// The first of its steps.
    pub fn first(self) -> usize {
        STEPS.iter().position(|s| s.chapter == self).unwrap_or(0)
    }
}

/// Where a step is tried.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Setting {
    /// Over the game.
    Game,
    /// The keys, over the game.
    Keys,
    /// The library, no clip open.
    Clips,
    /// A clip open.
    Editor,
    /// A clip open, and its export panel.
    Panel,
    /// Studio.
    Studio,
    /// The settings.
    System,
    /// The guide is over.
    End,
}

impl Setting {
    /// Whether the app shows.
    pub fn in_app(self) -> bool {
        !matches!(self, Self::Game | Self::Keys | Self::End)
    }
}

/// A place in the app.
#[derive(Clone, Copy, Debug)]
pub enum Spot {
    /// A control.
    At(Target),
    /// Where along a control, shares of its width and height.
    On(Target, f64, f64),
    /// Studio's camera, on the canvas.
    Camera,
    /// The open clip on its timeline, this share along.
    Film(f64),
}

impl Spot {
    /// The control's box, where it shows.
    pub fn rect(self, app: &App, layout: &Layout) -> Option<Rect> {
        match self {
            Self::At(target) | Self::On(target, ..) => layout
                .regions()
                .iter()
                .rev()
                .find(|(_, t)| t.same(target))
                .map(|(r, _)| *r),
            Self::Camera => app
                .studio
                .all_layers()
                .iter()
                .find(|l| {
                    let source = app.studio.profile.sources().get(l.index);
                    source.is_some_and(|s| s.kind == glint_core::scene::Kind::Webcam)
                })
                .map(|l| layout.to_screen(l.drawn())),
            Self::Film(_) => layout.clips.player.as_ref().map(|p| p.film),
        }
    }

    /// Where in it the hand goes.
    pub fn point(self, r: Rect) -> (f64, f64) {
        let (u, v) = match self {
            Self::On(_, u, v) => (u, v),
            Self::Film(u) => (u, 0.5),
            Self::At(_) | Self::Camera => (0.5, 0.5),
        };
        (r.x + r.w * u, r.y + r.h * v)
    }
}

/// Something the hand does.
#[derive(Clone, Copy, Debug)]
pub enum Do {
    /// The save keys.
    Press,
    /// A press on a place.
    Click(Spot),
    /// The same, with Ctrl held.
    Pick(Spot),
    /// Along a place without a press, from one side to the other.
    Rest(Spot),
    /// A press on a place, carried so far: shares of the slider where it is taken along
    /// one, else of the window.
    Drag(Spot, f64, f64),
    /// A press on a place, carried out of the window.
    Out(Spot),
    /// Words typed.
    Type(&'static str),
    /// A key.
    Key(Key, Mods),
}

impl Do {
    /// The place it is done at.
    pub fn spot(self) -> Option<Spot> {
        match self {
            Self::Click(s) | Self::Pick(s) | Self::Rest(s) | Self::Drag(s, ..) | Self::Out(s) => {
                Some(s)
            }
            Self::Press | Self::Type(_) | Self::Key(..) => None,
        }
    }
}

/// One step of the guide.
pub struct Step {
    /// The chapter it is in.
    pub chapter: Chapter,
    /// Where it is tried.
    pub setting: Setting,
    /// Its words.
    pub words: &'static str,
    /// The sentence under them.
    pub says: &'static str,
    /// What is done in it, in order; nothing where it is only read.
    pub acts: &'static [Do],
    /// Whether it is done, by the app as it is and as it was when the step began.
    pub done: fn(&Practice, &App) -> bool,
}

/// Never: it is only read.
fn read(_: &Practice, _: &App) -> bool {
    false
}

const CTRL: Mods = Mods { ctrl: true, ..NONE };

use Do::{Click, Drag, Out, Pick, Press, Rest, Type};
use Setting::{Clips, Editor, End, Game, Keys, Panel, Studio, System};
use Spot::{At, Camera, Film, On};

/// A step, in the order its parts are read.
macro_rules! step {
    ($chapter:ident, $setting:expr, $words:ident, $says:ident, [$($act:expr),*], $done:expr) => {
        Step {
            chapter: Chapter::$chapter,
            setting: $setting,
            words: s::$words,
            says: s::$says,
            acts: &[$($act),*],
            done: $done,
        }
    };
}

/// How many clips are starred.
fn stars(app: &App) -> usize {
    app.clips
        .index
        .entries
        .iter()
        .filter(|e| e.favorite)
        .count()
}

/// The open clip's edits.
fn edits(app: &App) -> Option<&glint_core::edits::EditList> {
    app.editor.as_ref().map(crate::editor::Editor::edits)
}

/// The guide.
pub const STEPS: [Step; 29] = [
    step!(Catch, Game, TOUR_KEEPS, TOUR_KEEPS_SAYS, [], read),
    step!(Catch, Game, TOUR_PRESS, TOUR_PRESS_SAYS, [Press], |p, _| {
        p.caught.is_some()
    }),
    step!(Catch, Game, TOUR_TELLS, TOUR_TELLS_SAYS, [], read),
    step!(Catch, Keys, TOUR_KEYS, TOUR_KEYS_SAYS, [], read),
    step!(
        Clips,
        Clips,
        TOUR_LIBRARY,
        TOUR_LIBRARY_SAYS,
        [Rest(At(Target::Card(0)))],
        |p, _| p.swept()
    ),
    step!(
        Clips,
        Clips,
        TOUR_STAR,
        TOUR_STAR_SAYS,
        [
            Rest(On(Target::Card(0), 0.5, 0.5)),
            Click(At(Target::CardStar(0)))
        ],
        |p, was| stars(&p.app) > stars(was)
    ),
    step!(
        Clips,
        Clips,
        TOUR_PICK,
        TOUR_PICK_SAYS,
        [Pick(At(Target::Card(1))), Pick(At(Target::Card(2)))],
        |p, _| p.app.clips.picked.len() > 1
    ),
    step!(
        Clips,
        Clips,
        TOUR_DRAG,
        TOUR_DRAG_SAYS,
        [Out(At(Target::Card(0)))],
        |p, _| p.sent.is_some()
    ),
    step!(
        Clips,
        Clips,
        TOUR_FIND,
        TOUR_FIND_SAYS,
        [Click(At(Target::Search)), Type("ember")],
        |p, _| p.app.clips.query.text.len() > 2
    ),
    step!(
        Clips,
        Clips,
        TOUR_DELETE,
        TOUR_DELETE_SAYS,
        [Rest(At(Target::Card(2))), Click(At(Target::CardTrash(2)))],
        |p, _| p.app.clips.toast.is_some()
    ),
    step!(
        Clips,
        Clips,
        TOUR_UNDO,
        TOUR_UNDO_SAYS,
        [Click(At(Target::Undo))],
        |p, _| p.app.clips.toast.is_none()
    ),
    step!(
        Edit,
        Clips,
        TOUR_OPEN,
        TOUR_OPEN_SAYS,
        [Click(At(Target::Card(0)))],
        |p, _| p.app.clips.opened.is_some()
    ),
    step!(
        Edit,
        Editor,
        TOUR_TRIM,
        TOUR_TRIM_SAYS,
        [Click(Film(0.4)), Drag(At(Target::Trim(false)), 0.16, 0.0)],
        |p, was| {
            let start = |app| edits(app).and_then(|e| e.pieces.first()).map(|p| p.from_us);
            start(&p.app) != start(was)
        }
    ),
    step!(
        Edit,
        Editor,
        TOUR_SPLIT,
        TOUR_SPLIT_SAYS,
        [Click(At(Target::Tool(Tool::Razor)))],
        |p, was| {
            let pieces = |app| edits(app).map_or(0, |e| e.pieces.len());
            pieces(&p.app) > pieces(was)
        }
    ),
    step!(
        Edit,
        Editor,
        TOUR_SLOW,
        TOUR_SLOW_SAYS,
        [Click(Film(0.7)), Click(At(Target::PieceSpeed(false)))],
        |p, was| {
            let speeds =
                |app| edits(app).map(|e| e.pieces.iter().map(|p| p.speed_pct).collect::<Vec<_>>());
            speeds(&p.app) != speeds(was)
        }
    ),
    step!(
        Edit,
        Editor,
        TOUR_WORDS,
        TOUR_WORDS_SAYS,
        [
            Click(At(Target::Tool(Tool::Title))),
            Type("What a run"),
            Do::Key(Key::Enter, NONE)
        ],
        |p, was| {
            let titles = |app| edits(app).map_or(0, |e| e.titles.len());
            titles(&p.app) > titles(was) && !p.writing()
        }
    ),
    step!(
        Edit,
        Editor,
        TOUR_MIX,
        TOUR_MIX_SAYS,
        [Drag(On(Target::Volume(1, 0.0), 0.98, 0.5), -0.45, 0.0)],
        |p, was| {
            let gains =
                |app| edits(app).map(|e| e.tracks.iter().map(|t| t.volume).collect::<Vec<_>>());
            gains(&p.app) != gains(was)
        }
    ),
    step!(
        Share,
        Editor,
        TOUR_EXPORT,
        TOUR_EXPORT_SAYS,
        [Click(At(Target::ExportPanel))],
        |p, _| p.app.editor.as_ref().is_some_and(|e| e.panel)
    ),
    step!(
        Share,
        Panel,
        TOUR_SEND,
        TOUR_SEND_SAYS,
        [Click(At(Target::Export))],
        |p, _| p.exported
    ),
    step!(
        Studio,
        Clips,
        TOUR_TO_STUDIO,
        TOUR_TO_STUDIO_SAYS,
        [
            Click(At(Target::Island)),
            Click(At(Target::Tab(Tab::Studio)))
        ],
        |p, _| p.app.tab == Tab::Studio
    ),
    step!(
        Studio,
        Studio,
        TOUR_STUDIO,
        TOUR_STUDIO_SAYS,
        [Drag(Camera, -0.36, -0.3)],
        |p, was| p.app.studio.profile != was.studio.profile
    ),
    step!(
        Studio,
        Studio,
        TOUR_ADD,
        TOUR_ADD_SAYS,
        [Click(At(Target::Plus))],
        |p, _| p.app.popover.is_some()
    ),
    step!(
        Studio,
        Studio,
        TOUR_FADER,
        TOUR_FADER_SAYS,
        [Drag(On(Target::Fader(1, 0.0), 0.83, 0.5), -0.3, 0.0)],
        |p, was| {
            p.app.config.audio != was.config.audio
                || p.app.studio.profile.mixer != was.studio.profile.mixer
        }
    ),
    step!(
        System,
        Studio,
        TOUR_TO_SYSTEM,
        TOUR_TO_SYSTEM_SAYS,
        [
            Click(At(Target::Island)),
            Click(At(Target::Tab(Tab::System)))
        ],
        |p, _| p.app.tab == Tab::System
    ),
    step!(
        System,
        System,
        TOUR_THEME,
        TOUR_THEME_SAYS,
        [
            Click(At(Target::Page(Page::Window))),
            Click(At(Target::Field(Field::Theme))),
            Click(At(Target::Pick(Field::Theme, 2)))
        ],
        |p, was| p.app.config.look.theme != was.config.look.theme
    ),
    step!(
        System,
        System,
        TOUR_ROOM,
        TOUR_ROOM_SAYS,
        [
            Click(At(Target::Page(Page::Storage))),
            Rest(At(Target::CleanUp))
        ],
        |p, _| p.app.hover == Target::CleanUp
    ),
    step!(
        System,
        System,
        TOUR_SEARCH,
        TOUR_SEARCH_SAYS,
        [Do::Key(Key::Letter('K'), CTRL), Type("mic")],
        |p, _| p.app.palette.open && p.app.palette.query.len() > 2
    ),
    step!(
        Away,
        Clips,
        TOUR_CLOSE,
        TOUR_CLOSE_SAYS,
        [Click(At(Target::Close))],
        |p, _| p.closed.is_some()
    ),
    step!(Away, End, TOUR_END, TOUR_END_SAYS, [], read),
];

const NONE: Mods = Mods {
    ctrl: false,
    shift: false,
    alt: false,
    win: false,
};
