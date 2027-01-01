//! What the window shows, as a pure function of the app's state: [`Layout`] places
//! every control (and answers hit tests from the same rectangles), [`view`] draws
//! them into a [`Scene`]. Sizes, colors and timing come from the tokens.

use glint_core::clock::Timestamp;
use glint_core::config::Corner;
use glint_core::library::Kind as ClipKind;
use glint_core::scene::{Kind, Layer, Shape};
use glint_core::studio::Guide;
use glint_core::tokens::{EasingName, Theme, Tokens};
use glint_ui::icons::{self, Icon};
use glint_ui::motion::{GlintSample, bell};
use glint_ui::motions::intro_frames;
use glint_ui::scene::{Clip, Edge, Fade, Ink, Item, Picture, Rect, Scene, Surface, Turn, WHOLE};
use glint_ui::sheet::raster::ink;
use glint_ui::strings;
use glint_ui::text::{Fonts, TextRun, Weight};

use crate::able::Reads;
use crate::app::{App, FirstRun, Knob, Tab, corner_of, wipe_length};
use crate::chrome::{self, Chrome};
use crate::clips_view::{self, ClipsLayout};
use crate::field::Field;
use crate::presence::{Open, Slot};
use crate::studio_view::{self, StudioLayout};
use crate::system_view::{self, SystemLayout};
use crate::tour::stage;
use crate::widgets::{self, MenuLayout};

/// What a point on the window is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Target {
    /// Nothing.
    None,
    /// One of what the search found, by its place in the list.
    Hit(usize),
    /// A changed setting's mark, by its place in the page's marks: puts the
    /// setting back to its default.
    Reset(usize),
    /// A tab.
    Tab(Tab),
    /// Minimize.
    Minimize,
    /// Maximize the window, or restore it.
    Maximize,
    /// The open clip full screen, or out of it.
    FullScreen,
    /// Close.
    Close,
    /// Empty title bar: moves the window.
    Drag,
    /// The buffer ring: saves, as the save hotkey does.
    Ring,
    /// The Island, idle (opens it) or between its places.
    Island,
    /// Studio's canvas.
    Canvas,
    /// The edited game's name: opens the games Studio can edit.
    Chooser,
    /// The button to the edited game's video: its size and rate, and the live
    /// preview's.
    Video,
    /// Edit this game (an index into `App::studio_games`).
    Choose(usize),
    /// A picture source's glyph and name in Studio's list: selects it, and lifts it.
    Source(usize),
    /// A source's show/hide button.
    Eye(usize),
    /// The lens's button: the selected source a layer forward (`true`) or back.
    Reorder(bool),
    /// The lens's button: remove the selected source.
    Remove,
    /// The button that offers the sources that can be added.
    Plus,
    /// Add a source of this kind (an image asks for its file, a window for its app).
    Add(Kind),
    /// Add the window of this app (an index into `Studio::addable_windows`).
    AddWindow(usize),
    /// A video capture device to add, by its place among those that can be.
    AddDevice(usize),
    /// A display to add (an index into `Studio::addable_displays`).
    AddDisplay(usize),
    /// What the selected source captures: opens what it can.
    Captures,
    /// One it can capture (an index into `Studio::captures`).
    Capture(usize),
    /// Whether the camera is also a video of its own: turned on or off.
    SeparateFile,
    /// The add popover's Sound: offers the apps with sound open.
    Sounds,
    /// Record this app's sound on a track of its own (an index into
    /// `App::addable_sounds`).
    AddSound(usize),
    /// A scene's segment in the sources' handle, by its place in the profile:
    /// shows it.
    Scene(usize),
    /// The button after the scenes: adds one, a copy of the scene shown.
    AddScene,
    /// The shown scene's name, in its popover: typed over.
    SceneName,
    /// The shown scene a place later (`true`) or earlier in the row.
    MoveScene(bool),
    /// Remove the shown scene.
    RemoveScene,
    /// A mask shape, in the lens.
    Mask(Shape),
    /// The lens's opacity slider, at this value.
    Opacity(f32),
    /// The lens's swatch, for a color or text source: opens its picker.
    Swatch,
    /// The lens's letters, for a text source: opens its words and looks.
    Letters,
    /// The lens's transform button: opens the selection's numbers.
    Transform,
    /// A mirror in the transform popover: left for right (`true`) or upside down.
    Mirror(bool),
    /// Where the selection's picture is held in its box: chosen.
    Align(glint_core::scene::Anchor),
    /// The selection's lock: turned on or off.
    Lock,
    /// A text source's words, in their popover: typed into.
    Words,
    /// One of a text source's looks: turned on or off.
    Look(crate::studio::Look),
    /// The lens's pace, for a slideshow: opens its pace and order.
    Slides,
    /// How long each of a slideshow's pictures shows, ms: chosen.
    Pace(u32),
    /// A slideshow's shuffled order: turned on or off.
    Shuffle,
    /// The color picker's square, at this saturation and value.
    Shade(f32, f32),
    /// The color picker's hue strip, at this hue in degrees.
    Hue(f32),
    /// One of Studio's live preview choices (`studio::PREVIEWS`).
    Preview(usize),
    /// A mixer strip's settings button: opens them, by its place
    /// in `App::strips`.
    Strip(usize),
    /// A strip's fader, at this place along its axis, 0 to 1.
    Fader(usize, f32),
    /// A strip's mute.
    StripMute(usize),
    /// A strip's button for one of the clip's tracks, 1 to 6.
    Route(usize, u8),
    /// The open strip's mono switch.
    Mono,
    /// The game's strip, with no game's own settings open: whether the desktop
    /// records everything the PC plays.
    DesktopSound,
    /// The open strip's balance, at this value, -1 to 1.
    Balance(f32),
    /// The open strip follows the shared mixer (`false`) or is the game's own.
    Link(bool),
    /// The clips folder.
    Folder,
    /// Finish a first-run step.
    Confirm,
    /// Past what the welcome only says and asks.
    Skip,
    /// Back to what the welcome showed before.
    Back,
    /// A chapter of the guide.
    Chapter(crate::tour::steps::Chapter),
    /// The guide's save keys.
    Press,
    /// The copy of Glint in the guide: what is done on it is done there.
    Practice,
    /// The welcome's recommendations as controls, or as a list again.
    Edit,
    /// An answer to one of the welcome's questions, by its place.
    Answer(crate::advice::Question, usize),
    /// What a recommended setting becomes, by its place in what it is offered at.
    Become(crate::advice::Topic, usize),
    /// The welcome's pages, opened again.
    Guide,
    /// The overlay on or off.
    OverlayOn,
    /// The mini HUD on or off.
    Hud,
    /// Saved clips round an orbit, on or off.
    Orbit,
    /// A save as Convergence, on or off; always on with the orbit.
    Convergence,
    /// The overlay's interact keys, set by pressing them.
    InteractKeys,
    /// A corner of the preview screen: where the overlay goes.
    Corner(Corner),
    /// The canvas's play button: the overlay plays its sample live.
    PlayOverlay,
    /// An overlay slider, at this place along it (0 to 1).
    Knob(Knob, f32),
    /// An overlay event's toggle (`app::OVERLAY_EVENTS`).
    Event(usize),
    /// The library's search field.
    Search,
    /// Show clips or exports.
    Kind(ClipKind),
    /// Starred only.
    Starred,
    /// The library's arrangement: opens its popover.
    Sort,
    /// A line of the arrangement popover, by its place among `arrange::choices`.
    Sorted(usize),
    /// The search's clear action, in the Island while a query is kept.
    SearchClear,
    /// The review ended: the clips left in it are kept.
    ReviewEnd,
    /// A clip's card (an index into the library's entries).
    Card(usize),
    /// A card's star.
    CardStar(usize),
    /// A card's clip under review, kept.
    CardKeep(usize),
    /// A card's delete.
    CardTrash(usize),
    /// A card's title, typed in place.
    CardRename(usize),
    /// A tag for a card's clip, typed in place.
    CardTag(usize),
    /// A card's clip, opened with where it goes chosen.
    CardShare(usize),
    /// A card's file on the clipboard: from its right-click menu.
    CardCopy(usize),
    /// A card's file shown in Explorer: from its right-click menu.
    CardReveal(usize),
    /// The open clip's file on the clipboard: from its right-click menu.
    ClipCopy,
    /// The open clip's file shown in Explorer: from its right-click menu.
    ClipReveal,
    /// An entry of the open right-click menu, by its place.
    Entry(usize),
    /// Take back the last delete.
    Undo,
    /// Close the player.
    PlayerClose,
    /// Play or pause.
    PlayPause,
    /// The scrub bar, at this place along it (0 to 1).
    Scrub(f32),
    /// The selected piece's trim handle on the timeline: its head (`false`) or
    /// its tail.
    Trim(bool),
    /// Playback speed.
    Speed,
    /// The selected piece a step slower (`false`) or faster.
    PieceSpeed(bool),
    /// The selected piece back to recorded speed: its speed, pressed.
    PieceSpeedReset,
    /// The selected piece's sound keeps its pitch, or moves with its speed.
    PiecePitch,
    /// A transition's knob on the timeline: its menu opens, or closes.
    Transition(crate::editor::Knob),
    /// The open transition menu's blend.
    TransitionBlend(glint_core::edits::Blend),
    /// The open transition a step longer (`true`) or shorter.
    TransitionLength(bool),
    /// A title's stretch on the timeline: pressed, it is selected, and
    /// carried or its ends moved.
    TitleBar(usize),
    /// A title's words on the picture: pressed, it is selected and moved; pressed
    /// again where it was, its words are typed.
    TitleBox(usize),
    /// The selected title's words a step bigger (`true`) or smaller.
    TitleSize(bool),
    /// The open clip's title.
    Title,
    /// The open clip's star.
    ClipStar,
    /// One of the open clip's tags (a click takes it off).
    Tag(usize),
    /// Add a tag.
    AddTag,
    /// The tag being typed, as a chip among the others.
    TagDraft,
    /// Smart Scale's menu: this shape, or one typed.
    ScaleTo(Option<glint_core::edits::Fill>),
    /// The shape or size being typed, over Smart Scale.
    ShapeDraft,
    /// Mute a track.
    Mute(usize),
    /// Solo a track.
    Solo(usize),
    /// A track's volume, at this place along its slider.
    Volume(usize, f32),
    /// What is heard of the clip, silenced or back.
    ListenMute,
    /// How loud the clip is heard, at this place along its slider.
    Listen(f32),
    /// Delete the open clip.
    ClipTrash,
    /// An editing tool.
    Tool(crate::editor::Tool),
    /// A crop shape.
    Aspect(glint_core::edits::Aspect),
    /// The whole picture, uncropped.
    Uncrop,
    /// The crop on the picture, to move it.
    Crop,
    /// The clip's or its webcam file's pictures.
    Webcam,
    /// Render to where the render goes, or stop it: the export panel's
    /// action.
    Export,
    /// The head row's share button: opens the share panel, or closes it.
    ExportPanel,
    /// The head row's export button: opens the export page; the page's back
    /// button closes it.
    ExportPage,
    /// A destination: 0 a file, `n + 1` the `n`th share preset. The share
    /// panel offers the presets; the export page all of them.
    RenderTo(usize),
    /// One of the chosen destination's size caps, by its place.
    Cap(usize),
    /// The export page's format: `None` the clip's own.
    OutFormat(Option<glint_core::media::Codec>),
    /// The export page's picture size: its shorter side, px; 0 the edits' own.
    OutSize(u32),
    /// The export page's frame rate; 0 the clip's own.
    OutRate(u32),
    /// The export page's video bitrate, at this place along its slider.
    OutQuality(f32),
    /// Put the last render on the clipboard.
    Copy,
    /// Show the last render in Explorer.
    Reveal,
    /// Send the last render to the webhook.
    Send,
    /// A hotkey's keycap, to set it: its index in `system::HOTKEYS`.
    Bind(usize),
    /// A save length, to step it: 0 the primary hotkey's, 1 the secondary's, then
    /// [`crate::system::AFTER_LENGTH`] and each known game's own.
    Length(usize),
    /// Whether a clip goes on after its press.
    After,
    /// Whether each game has its own save length.
    PerGame,
    /// Whether a saved clip goes on the clipboard.
    CopySaved,
    /// The game's (0) or the mic's (1) track, on or off.
    TrackOn(usize),
    /// A System slider, at this place along it.
    Dial(crate::system::Dial, f32),
    /// Take an app's track away, by its place among the tracks.
    DropApp(usize),
    /// Add an app's track (the program picker).
    AddApp,
    /// Add a program to a game list (0 always armed, 1 never, 2 by display): its
    /// menu of the games seen, or the program picker when there are none.
    AddGame(usize),
    /// Add the `k`th program a game list's open menu offers to game list `list`.
    AddSeenGame(usize, usize),
    /// Add a program to game list `list` from the program picker.
    BrowseGame(usize),
    /// Take a program off a game list: the list, its place.
    DropGame(usize, usize),
    /// Take the `k`th game a chooser row's open menu offers off the chooser.
    ForgetGame(usize),
    /// Put the `k`th game a chooser row's open menu offers on the Ignore list.
    IgnoreGame(usize),
    /// Start with Windows.
    Startup,
    /// The update check, on or off.
    UpdateCheck,
    /// Whether Glint opens on the clips of the game played.
    Review,
    /// The clean-up of old clips, on or off.
    CleanUp,
    /// Show what offers the newer release.
    Release,
    /// The offer's: the release's page, which says what is new.
    News,
    /// The offer's: not now.
    Later,
    /// The offer's: update, or leave the update that is coming.
    Update,
    /// Take a webhook address from the clipboard.
    PasteWebhook,
    /// Forget the webhook address.
    ClearWebhook,
    /// Open the logs folder.
    Logs,
    /// Lay the window out this way.
    Arrange(glint_core::config::Arrangement),
    /// Dark, light, or as Windows is.
    Appearance(glint_core::config::Appearance),
    /// How the Island opens: on a press or on hover.
    IslandOpens(glint_core::config::IslandOpens),
    /// When Studio's meters run: with focus, or always.
    Meters(glint_core::config::Runs),
    /// Whether the open clip's picture has rounded corners.
    Rounded,
    /// The clip full screen's place, 0 to 1 along the whole of it.
    Seek(f32),
    /// When Studio's canvas preview runs: with focus, or always.
    CanvasRuns(glint_core::config::Runs),
    /// Show or hide a panel: System's switch, and in Studio the button its
    /// sources fold into and the glyph on their list that folds them back.
    Shown(glint_core::config::Panel),
    /// A settings page.
    Page(crate::system::Page),
    /// A field: typed into, or its menu opened.
    Field(Field),
    /// A typed field's chevron: its menu.
    Open(Field),
    /// An entry in a field's menu.
    Pick(Field, usize),
    /// Anywhere outside an open menu or popover: closes it.
    Dismiss,
    /// Record the cursor, on or off.
    Cursor,
    /// Capture the desktop when no game runs, on or off.
    Desktop,
    /// Capture the window or the monitor.
    Mode(glint_core::config::CaptureMode),
    /// Rate control.
    Rate(glint_core::media::RateControl),
    /// The encoder's look-ahead, on or off.
    Lookahead,
    /// The encoder's psycho-visual tuning, on or off.
    PsychoVisual,
    /// A setting's name whose sentence a rest there shows: not
    /// a control, it takes no press.
    About(crate::about::About),
}

impl Target {
    /// The same control, whatever value the pointer would give it (focus).
    pub fn same(self, other: Target) -> bool {
        match (self, other) {
            (Target::Knob(a, _), Target::Knob(b, _)) => a == b,
            (Target::Dial(a, _), Target::Dial(b, _)) => a == b,
            (Target::Volume(a, _), Target::Volume(b, _))
            | (Target::Fader(a, _), Target::Fader(b, _)) => a == b,
            (Target::Corner(_), Target::Corner(_))
            | (Target::Scrub(_), Target::Scrub(_))
            | (Target::Listen(_), Target::Listen(_))
            | (Target::Seek(_), Target::Seek(_))
            | (Target::OutQuality(_), Target::OutQuality(_))
            | (Target::Balance(_), Target::Balance(_))
            | (Target::Opacity(_), Target::Opacity(_)) => true,
            (a, b) => a == b,
        }
    }

    /// Whether this is a slider's (its value rides in the target).
    pub fn is_slider(self) -> bool {
        matches!(
            self,
            Target::Volume(..)
                | Target::Listen(_)
                | Target::Seek(_)
                | Target::OutQuality(_)
                | Target::Balance(_)
                | Target::Opacity(_)
                | Target::Dial(..)
                | Target::Knob(..)
                | Target::Fader(..)
        )
    }

    /// Whether the keys move this control and Enter does not press it: a slider,
    /// the timeline, a title's bar, the color picker's square and strip, whose press
    /// is the pointer's place on it;
    /// a trim handle, whose press begins the hand's drag; Studio's
    /// selected source, which the arrows move.
    pub fn keyed_only(self) -> bool {
        self.is_slider()
            || matches!(
                self,
                Target::Scrub(_)
                    | Target::TitleBar(_)
                    | Target::Shade(..)
                    | Target::Hue(_)
                    | Target::Trim(_)
                    | Target::Canvas
            )
    }

    /// The library entry a card's control is for: the card, a bead of its lens, a
    /// file action of its menu.
    pub fn card(self) -> Option<usize> {
        match self {
            Target::Card(i)
            | Target::CardStar(i)
            | Target::CardKeep(i)
            | Target::CardTrash(i)
            | Target::CardRename(i)
            | Target::CardTag(i)
            | Target::CardShare(i)
            | Target::CardCopy(i)
            | Target::CardReveal(i) => Some(i),
            _ => None,
        }
    }

    /// The same control of entry `i`'s card; any other target as it is.
    pub fn for_card(self, i: usize) -> Target {
        match self {
            Target::Card(_) => Target::Card(i),
            Target::CardStar(_) => Target::CardStar(i),
            Target::CardKeep(_) => Target::CardKeep(i),
            Target::CardTrash(_) => Target::CardTrash(i),
            Target::CardRename(_) => Target::CardRename(i),
            Target::CardTag(_) => Target::CardTag(i),
            Target::CardShare(_) => Target::CardShare(i),
            Target::CardCopy(_) => Target::CardCopy(i),
            Target::CardReveal(_) => Target::CardReveal(i),
            other => other,
        }
    }
}

/// Where everything is, in logical px.
#[derive(Clone, Debug, Default)]
pub struct Layout {
    /// Window size.
    pub size: (f64, f64),
    regions: Vec<(Rect, Target)>,
    /// The least a control takes the pointer across, either way.
    reach: f64,
    /// The tabs, the window buttons and the buffer ring, for the arrangement.
    pub chrome: Chrome,
    /// Studio's panels.
    pub studio: StudioLayout,
    /// The area the canvas sits in.
    pub area: Rect,
    /// The clip's frame on screen.
    pub canvas: Rect,
    /// Screen px per frame px.
    pub canvas_scale: f64,
    /// The canvas and its scale with Studio's sources closed and open:
    /// it moves between the two as they come and go.
    pub stages: [(Rect, f64); 2],
    /// What a step that sets Glint up is about: the keys, the folder or the switch.
    pub card: Rect,
    /// The button that goes on.
    pub confirm: Rect,
    /// The welcome's page that is read or answered, while one shows.
    pub welcome: Option<stage::WelcomeLayout>,
    /// A field's menu, open over everything.
    pub menu: Option<MenuLayout>,
    /// A right-click's menu, open over everything.
    pub context: Option<crate::context::ContextLayout>,
    /// The tab's controls in keyboard order, with what they are.
    pub order: Vec<(Rect, Target)>,
    /// The Clips tab.
    pub clips: ClipsLayout,
    /// The Island as a search, while it is open.
    pub palette: Option<crate::palette_view::PaletteLayout>,
    /// The card that offers a newer Glint, while it shows.
    pub offer: Option<crate::offer::OfferLayout>,
    /// The System tab's settings pages.
    pub system: SystemLayout,
}

impl Layout {
    /// The layout of `app` in a window of `size`.
    pub fn new(app: &App, size: (f64, f64), tokens: &Tokens) -> Self {
        let (w, h) = size;
        let t = &tokens.layout;
        let mut l = Layout {
            size,
            reach: t.hit,
            ..Layout::default()
        };
        l.chrome = Chrome::new(app.config.window.arrangement, app.island.open, size, tokens);
        // The clip full screen has the whole window, and no chrome.
        if app.bare() {
            l.chrome.content = Rect::new(0.0, 0.0, w, h);
        } else {
            l.regions.push((l.chrome.strip, Target::Drag));
        }
        let content = l.chrome.content;

        // Studio: the canvas in the room its panels leave, its sources closed and
        // open.
        l.studio = studio_view::layout(app, content, tokens);
        l.area = l.studio.area;
        let frame = app.studio.frame();
        l.stages = l.studio.areas.map(|area| fit(area, frame));
        (l.canvas, l.canvas_scale) = fit(l.area, frame);
        // The lens beside the selected source, out of the way while it
        // is carried (pressed and held still, it stays).
        if let Some(index) = app.studio.selected
            && !app.studio.carrying()
            && let Some(layer) = app
                .studio
                .all_layers()
                .into_iter()
                .find(|layer| layer.index == index)
        {
            // Its box as drawn, its corner handles and its turn handle, so the lens
            // covers none of them.
            let half = t.handle / 2.0;
            let drawn = l.to_screen(layer.drawn());
            let mut around = Rect::new(
                drawn.x - half,
                drawn.y - half,
                drawn.w + 2.0 * half,
                drawn.h + 2.0 * half,
            );
            if !app.studio.locked(index) {
                let k = l.canvas_scale.max(1e-6);
                let reach = (tokens.studio.turn_reach / k) as f32;
                let (hx, hy) = crate::studio::Studio::turn_handle(&layer, reach);
                let at = l.to_screen(glint_core::scene::PxRect::new(hx, hy, 0.0, 0.0));
                let (x0, y0) = (around.x.min(at.x - half), around.y.min(at.y - half));
                let x1 = (around.x + around.w).max(at.x + half);
                let y1 = (around.y + around.h).max(at.y + half);
                around = Rect::new(x0, y0, x1 - x0, y1 - y0);
            }
            // Beyond the canvas, the room over the list, or the whole content while
            // the sources are closed.
            let window = if l.studio.list.is_some() {
                l.studio.area
            } else {
                content
            };
            let kind = app.studio.profile.sources().get(index).map(|s| s.kind);
            studio_view::lens(&mut l.studio, around, (l.canvas, window), tokens, kind);
            l.studio.tools_live = studio_view::tools_live(app);
        }
        // The color picker and the words open from the lens, so they are placed
        // after it.
        if matches!(
            app.popover,
            Some(
                crate::app::Popover::Color { .. }
                    | crate::app::Popover::Words
                    | crate::app::Popover::Slides
                    | crate::app::Popover::Captures
                    | crate::app::Popover::Transform
            )
        ) {
            l.studio.popover = studio_view::popover(app, &l.studio, content, tokens);
        }

        l.system = system_view::layout(app, content, tokens);
        if let Some(page) = stage::layout(app, (w, h), tokens) {
            l.regions.extend(page.at.regions(app.tour.asked()));
            (l.welcome, l.card, l.confirm) = (Some(page.at), page.card, page.confirm);
        }

        l.clips = clips_view::layout(app, content, tokens);

        match (app.first_run, app.tab) {
            (Some(step), _) => {
                l.regions.push((l.confirm, Target::Confirm));
                match step {
                    FirstRun::Hotkey
                    | FirstRun::Hello
                    | FirstRun::Ask
                    | FirstRun::Advice
                    | FirstRun::Guide => {}
                    FirstRun::Folder => l.regions.push((l.card, Target::Folder)),
                    FirstRun::Startup => l.regions.push((l.card, Target::Startup)),
                }
            }
            (None, Tab::Studio) => {
                l.regions.push((l.area, Target::Canvas));
                let panels = l.studio.regions();
                l.regions.extend(panels);
                // An open popover is over everything: the keys walk it alone.
                l.order = match &l.studio.popover {
                    Some(pop) if app.popover.is_some() => pop.order(),
                    _ => l.studio.order(),
                };
            }
            (None, Tab::System) => {
                for (page, r) in &l.system.pages {
                    l.regions.push((*r, Target::Page(*page)));
                }
                l.order = l.system.order.clone();
                // Only what shows of the page takes the pointer, cut to it; what
                // stays put as it scrolls takes it where it is.
                let view = l.system.view;
                // Names under every control, so a reset mark over one keeps its press.
                let names = l.system.abouts.iter().map(|(r, a)| (*r, Target::About(*a)));
                let names: Vec<(Rect, Target)> = names.collect();
                let page = names.iter().chain(&l.system.order).chain(&l.system.extra);
                for (r, target) in page.filter(|(_, t)| !matches!(t, Target::Page(_))) {
                    if system_view::pinned(*target) {
                        l.regions.push((*r, *target));
                        continue;
                    }
                    let y0 = r.y.max(view.y);
                    let y1 = (r.y + r.h).min(view.y + view.h);
                    if y1 > y0 {
                        l.regions.push((Rect::new(r.x, y0, r.w, y1 - y0), *target));
                    }
                }
            }
            (None, Tab::Clips) => {
                // The crop is moved with the pointer; the keyboard has the shapes.
                if let Some(crop) = l.clips.player.as_ref().and_then(|p| p.crop) {
                    l.regions.push((crop, Target::Crop));
                }
                l.order = l.clips.targets(&app.clips);
                l.regions.extend(l.clips.regions(&app.clips));
            }
        }
        // The chrome, over everything, where it shows. The app the guide is tried in has
        // its own, over all of the window.
        let lent = l.welcome.as_ref().is_some_and(|page| page.live);
        if !app.bare() && !lent {
            let chrome = l.chrome.regions(app);
            l.regions.extend(chrome);
        }
        // The Island grown into the library's search, over it.
        if app.seek_shows() {
            let seek = crate::palette_view::seek_layout(size, tokens);
            l.regions.extend(seek.regions(app));
        }
        // Studio's open popover over that: its controls; a press on its
        // glass does nothing, and anywhere else closes it.
        if app.tab == Tab::Studio
            && app.first_run.is_none()
            && let Some(pop) = &l.studio.popover
        {
            l.regions.push((Rect::new(0.0, 0.0, w, h), Target::Dismiss));
            l.regions.push((pop.rect, Target::None));
            l.regions.extend(pop.regions());
        }
        // The arrangement popover over that: its lines; its glass takes
        // a press and does nothing; anywhere else closes it.
        if app.tab == Tab::Clips
            && app.arranger.open
            && let Some(a) = &l.clips.arranger
        {
            l.regions.push((Rect::new(0.0, 0.0, w, h), Target::Dismiss));
            l.regions.push((a.rect, Target::None));
            l.regions.push((l.clips.arrange, Target::Sort));
            for (i, r) in a.rows.iter().enumerate() {
                l.regions.push((*r, Target::Sorted(i)));
            }
        }
        // An open menu over that: its entries, and anywhere else closes it.
        if let Some(menu) = app.menu {
            let under = match app.tab {
                Tab::System => l.system.field(menu.field),
                Tab::Studio => l.studio.field(menu.field),
                // The speed, over the timeline.
                Tab::Clips => l
                    .clips
                    .player
                    .as_ref()
                    .filter(|_| menu.field == Field::Speed)
                    .map(|p| p.speed),
            };
            if let Some(under) = under {
                let rise = match app.tab {
                    Tab::Studio => l.studio.rises(),
                    Tab::Clips => true,
                    Tab::System => false,
                };
                let m = widgets::menu_layout(menu, under, (size, rise), tokens);
                l.regions.push((Rect::new(0.0, 0.0, w, h), Target::Dismiss));
                for (i, r) in m.items.iter().enumerate() {
                    l.regions.push((*r, Target::Pick(menu.field, i)));
                }
                l.menu = Some(m);
            }
        }
        // The open clip's export panel over that: its controls, the crop
        // on the picture, and its button, which closes it; its glass takes a press
        // and does nothing; anywhere else closes it. With a crop, the whole picture
        // takes hold of it, so a press just off its frame moves it rather than
        // closing the panel it is shown for.
        if app.tab == Tab::Clips {
            let over: Vec<(Rect, Target)> = l
                .clips
                .player
                .as_ref()
                .filter(|p| p.panel_open)
                .and_then(|p| {
                    let panel = p.panel.as_ref()?;
                    let mut over = vec![(Rect::new(0.0, 0.0, w, h), Target::Dismiss)];
                    over.extend(p.crop.map(|_| (p.picture, Target::Crop)));
                    over.push((p.share, Target::ExportPanel));
                    over.push((panel.rect, Target::None));
                    over.extend(panel.targets());
                    Some(over)
                })
                .unwrap_or_default();
            l.regions.extend(over);
        }
        // A right-click's menu over that: its entries; its glass takes a press and
        // does nothing; anywhere else closes it.
        if let Some(menu) = &app.context {
            let m = crate::context::layout(menu, size, tokens);
            l.regions.push((Rect::new(0.0, 0.0, w, h), Target::Dismiss));
            l.regions.push((m.rect, Target::None));
            for (i, r) in m.items.iter().enumerate() {
                l.regions.push((*r, Target::Entry(i)));
            }
            l.context = Some(m);
        }
        // The search over everything: its finds, and anywhere else
        // closes it.
        if app.palette.open {
            let pl = crate::palette_view::layout(app, size, tokens);
            l.regions.push((Rect::new(0.0, 0.0, w, h), Target::Dismiss));
            l.regions.extend(pl.regions());
            l.palette = Some(pl);
        }
        // The offer of a newer Glint over all of that: its buttons and the window's own
        // alone take a press, and the keyboard.
        if app.offer.open.is_some() {
            let offer = crate::offer::OfferLayout::new(app.offer.update, size, tokens);
            let c = &l.chrome;
            l.regions.extend([
                (Rect::new(0.0, 0.0, w, h), Target::None),
                (c.strip, Target::Drag),
                (c.minimize, Target::Minimize),
                (c.maximize, Target::Maximize),
                (c.close, Target::Close),
                (offer.card, Target::None),
            ]);
            l.regions.extend(offer.buttons());
            l.order = offer.buttons();
            l.offer = Some(offer);
        }
        l
    }

    /// The control under the point: where it is drawn to take the pointer.
    pub fn region_at(&self, x: f64, y: f64) -> Option<Rect> {
        self.under(x, y).map(|(r, _)| *r)
    }

    /// Where the hand can take each thing, back to front.
    pub fn regions(&self) -> &[(Rect, Target)] {
        &self.regions
    }

    /// The region that takes a press at `(x, y)`: the topmost drawn
    /// there, unless a control drawn smaller than `layout.hit` lies over it within
    /// its reach (the hit size about its middle) and what is drawn there is no
    /// control of its size (a surface's glass, a dismissal, or a control larger
    /// than the hit size both ways, a card or a lane): then the nearest such takes
    /// it. So a small control is easy to take, never from a control of its kind
    /// drawn where the pointer is, and never through what lies over it (a popover,
    /// a menu's dismissal). One walk from the top, as before.
    fn under(&self, x: f64, y: f64) -> Option<&(Rect, Target)> {
        let mut near: Option<(f64, &(Rect, Target))> = None;
        for region in self.regions.iter().rev() {
            let (r, target) = region;
            if x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h {
                let ground = matches!(target, Target::None | Target::Dismiss | Target::Drag)
                    || (r.w > self.reach && r.h > self.reach);
                return Some(match near {
                    Some((_, n)) if ground => n,
                    _ => region,
                });
            }
            if let Some(d) = reached(*r, *target, (x, y), self.reach)
                && near.is_none_or(|(best, _)| d < best)
            {
                near = Some((d, region));
            }
        }
        near.map(|(_, n)| n)
    }

    /// What the keyboard's ring goes round for `target` on `tab`: the control as it
    /// is drawn and its corners, as each page draws its ring. `None`
    /// for one not in the keyboard's order.
    pub fn ringed(&self, tab: Tab, target: Target, tokens: &Tokens) -> Option<(Rect, f64)> {
        let &(r, t) = self.order.iter().find(|(_, t)| t.same(target))?;
        if self.offer.is_some() {
            return Some((r, r.h / 2.0));
        }
        Some(match tab {
            Tab::System => self.system.ringed(t, r, tokens),
            Tab::Clips => (r, clips_view::ring_round(t, r, tokens)),
            Tab::Studio => self.studio.ringed(t, r, tokens),
        })
    }

    /// What is at `(x, y)`.
    pub fn hit(&self, x: f64, y: f64) -> Target {
        match self.under(x, y) {
            Some((_, Target::Opacity(_))) => Target::Opacity(self.studio.slider_value(x)),
            Some((_, Target::Shade(..))) => {
                let (s, v) = self.studio.shade_value(x, y);
                Target::Shade(s, v)
            }
            Some((_, Target::Hue(_))) => Target::Hue(self.studio.hue_value(x)),
            Some((_, Target::Fader(i, _))) => Target::Fader(*i, self.studio.fader_value(*i, x)),
            Some((_, Target::Balance(_))) => Target::Balance(self.studio.balance_value(x)),
            Some((_, Target::Scrub(_))) => Target::Scrub(self.clips.scrub_value(x)),
            Some((_, Target::Volume(i, _))) => Target::Volume(*i, self.clips.volume_value(*i, x)),
            Some((_, Target::Listen(_))) => Target::Listen(self.clips.listen_value(x)),
            Some((_, Target::Seek(_))) => Target::Seek(self.clips.seek_value(x)),
            Some((_, Target::OutQuality(_))) => Target::OutQuality(self.clips.quality_value(x)),
            Some((_, Target::Knob(knob, _))) => {
                Target::Knob(*knob, self.system.knob_value(*knob, x))
            }
            Some((_, Target::Dial(dial, _))) => {
                Target::Dial(*dial, self.system.dial_value(*dial, x))
            }
            Some((_, Target::Corner(_))) => {
                let (cx, cy) = self.system.overlay.preview.center();
                Target::Corner(corner_of(x >= cx, y >= cy))
            }
            Some((_, target)) => *target,
            None => Target::None,
        }
    }

    /// A window point in frame px.
    pub fn to_frame(&self, x: f64, y: f64) -> (f32, f32) {
        let k = self.canvas_scale.max(1e-9);
        (
            ((x - self.canvas.x) / k) as f32,
            ((y - self.canvas.y) / k) as f32,
        )
    }

    /// A frame rectangle on screen.
    pub fn to_screen(&self, r: glint_core::scene::PxRect) -> Rect {
        let k = self.canvas_scale;
        Rect::new(
            self.canvas.x + f64::from(r.x) * k,
            self.canvas.y + f64::from(r.y) * k,
            f64::from(r.w) * k,
            f64::from(r.h) * k,
        )
    }
}

/// How far `point`, outside the control `r` takes the pointer at, is from it, if
/// it is within its reach: a control drawn narrower or shorter than
/// `hit` reaches `hit` across that way, about its middle. `None` beyond its reach,
/// for one drawn whole at `hit`, for what is no control (a surface's glass, a
/// dismissal, the window's strip, an empty place), and for a card, which is large
/// and only ever cut short where it fades under its game's name, which keeps the
/// pointer.
fn reached(r: Rect, target: Target, (x, y): (f64, f64), hit: f64) -> Option<f64> {
    if matches!(
        target,
        Target::None | Target::Dismiss | Target::Drag | Target::Card(_)
    ) || r.w <= 0.0
        || r.h <= 0.0
        || (r.w >= hit && r.h >= hit)
    {
        return None;
    }
    let (gx, gy) = ((hit - r.w).max(0.0) / 2.0, (hit - r.h).max(0.0) / 2.0);
    let dx = (r.x - x).max(x - (r.x + r.w)).max(0.0);
    let dy = (r.y - y).max(y - (r.y + r.h)).max(0.0);
    (dx <= gx && dy <= gy).then(|| dx.hypot(dy))
}

/// The largest canvas of `frame`'s shape in the middle of `area`, and its screen px
/// per frame px.
pub(crate) fn fit(area: Rect, frame: (u32, u32)) -> (Rect, f64) {
    let (fw, fh) = (f64::from(frame.0.max(1)), f64::from(frame.1.max(1)));
    let k = (area.w / fw).min(area.h / fh);
    let (w, h) = (fw * k, fh * k);
    (
        Rect::new(
            area.x + (area.w - w) / 2.0,
            area.y + (area.h - h) / 2.0,
            w,
            h,
        ),
        k,
    )
}

/// `r` with its edges on whole device pixels at `scale` (physical px per px), so a
/// line drawn along it is crisp.
fn on_pixels(r: Rect, scale: f64) -> Rect {
    let k = scale.max(1e-6);
    let whole = |v: f64| (v * k).round() / k;
    let (x, y) = (whole(r.x), whole(r.y));
    Rect::new(x, y, whole(r.x + r.w) - x, whole(r.y + r.h) - y)
}

/// Draws into item lists, offset and faded as a whole (a tab during its wipe).
pub(crate) struct Painter<'a> {
    pub(crate) tokens: &'a Tokens,
    pub(crate) theme: Theme,
    scale: f32,
    fonts: &'a mut Fonts,
    /// The runs shaped for the frames before.
    runs: &'a Runs,
    pub(crate) backdrop: Vec<Item>,
    pub(crate) items: Vec<Item>,
    /// Runs of `items` that fade toward a soft edge.
    fades: Vec<Fade>,
    /// How far what is drawn is moved: across (a tab during its wipe) and down
    /// (Studio's sources while they come and go).
    pub(crate) dx: f64,
    pub(crate) dy: f64,
    pub(crate) alpha: f64,
    /// The frame pictures are also cut to: Studio's canvas while its sources are
    /// drawn.
    pub(crate) clip: Option<Clip>,
    /// What fills and pictures are turned by, before `dx` and `dy`: a Studio
    /// source's turn while it and its selection are drawn.
    pub(crate) turn: Option<Turn>,
    /// The part of each picture shown: a Studio source's crop, mirror and box.
    pub(crate) uv: [f64; 4],
}

impl Painter<'_> {
    /// The Island's rim over the lens `r`.
    #[expect(clippy::too_many_arguments, reason = "one rim's lights and comet")]
    pub(crate) fn rim(
        &mut self,
        id: &'static str,
        r: Rect,
        radius: f64,
        turn: f64,
        strength: f64,
        comet: f64,
        comet_intensity: f64,
    ) {
        self.items.push(Item::Rim {
            id,
            rect: self.at(r),
            radius,
            turn,
            strength,
            comet,
            comet_intensity,
            opacity: self.alpha,
        });
    }

    /// Glint's glint (the mark's four-point star), `side` px tall, in `which` ink.
    pub(crate) fn glint_mark(
        &mut self,
        id: &'static str,
        center: (f64, f64),
        side: f64,
        which: Ink,
        opacity: f64,
    ) {
        let (a, strength) = ink(self.tokens, self.theme, which);
        let px = (side * f64::from(self.scale)).ceil() as u32;
        if let Some(picture) = glint_ui::identity::glint_picture(px, [a.r, a.g, a.b, 255]) {
            let r = Rect::centered(center.0, center.1, side, side);
            self.picture(false, id, r, 0.0, 0.0, &picture, opacity * strength);
        }
    }

    /// A picture's edge as light: the room's two lights along it, as the
    /// Island's rim carries them, still, the warm one low on the left and the cool
    /// high on the right where the sky's are, at `studio.edge_light` of the rim's
    /// light. Its line lies just outside `r`.
    pub(crate) fn lit_edge(&mut self, id: &'static str, r: Rect, radius: f64) {
        let line = self.tokens.island.rim;
        let r = Rect::new(r.x - line / 2.0, r.y - line / 2.0, r.w + line, r.h + line);
        let outline = glint_ui::rim::Outline::new(r.w, r.h, radius + line / 2.0);
        let warm = outline.turn_of((-r.w / 2.0, r.h / 2.0));
        self.rim(
            id,
            r,
            radius + line / 2.0,
            warm,
            self.tokens.studio.edge_light,
            0.0,
            0.0,
        );
    }

    /// A failed export's ember: the warm gold along the edge of the pill
    /// or panel `r` and a halo round it, as the overlay lights trouble,
    /// with no body, so what is under it shows.
    pub(crate) fn ember(&mut self, id: &'static str, r: Rect, radius: f64, edge: f64, glow: f64) {
        self.items.push(Item::Light {
            id,
            light: glint_ui::scene::Light::Lens {
                rect: self.at(r),
                radius,
                scale: 1.0,
                body: 0.0,
                edge,
                glow,
                fill: 0.0,
                brightness: 1.0,
                tone: glint_ui::scene::Tone::Warm,
                glint: None,
            },
            opacity: self.alpha,
        });
    }

    /// A glass panel.
    pub(crate) fn glass_item(&mut self, id: &'static str, r: Rect, radius: f64, surface: Surface) {
        self.glass(id, r, radius, surface, None);
    }

    /// A glass panel with a glint pass and a brightness.
    pub(crate) fn glass_glint(
        &mut self,
        id: &'static str,
        r: Rect,
        radius: f64,
        surface: Surface,
        glint: Option<GlintSample>,
        brightness: f64,
    ) {
        self.items.push(Item::Glass {
            id,
            rect: self.at(r),
            radius,
            surface,
            opacity: self.alpha,
            scale: 1.0,
            brightness,
            glint,
        });
    }

    /// A chip's ground: chosen, or nothing but a wash under the pointer.
    pub(crate) fn chip(&mut self, r: Rect, on: bool, hover: bool) {
        chip_background(self, r, on, hover);
    }

    /// A control's ground (a field, a keycap, a track): its well, a shade sunk into
    /// the translucent surface under a hairline, never a lighter slab;
    /// the fill's wash lights it while the pointer is on it, named a wash so
    /// it comes and goes with the hand rather than blinking.
    pub(crate) fn ground(&mut self, id: &'static str, r: Rect, radius: f64, hover: bool) {
        self.fill(id, r, radius, Ink::Well, 1.0);
        if hover {
            self.fill("ground hover", r, radius, Ink::Fill, 1.0);
        }
        let hairline = self.tokens.layout.hairline;
        self.outline(id, r, radius, Ink::Line, 1.0, hairline);
    }

    /// A chosen control's ground: a faint accent tint under an accent
    /// hairline. What sits on it is drawn in the accent.
    pub(crate) fn chosen(&mut self, id: &'static str, r: Rect, radius: f64, opacity: f64) {
        let (look, t) = (&self.tokens.look, &self.tokens.layout);
        let (tint, edge, width) = (look.chosen, look.chosen_edge, t.hairline);
        self.fill(id, r, radius, Ink::Accent, tint * opacity);
        self.outline(id, r, radius, Ink::Accent, edge * opacity, width);
    }

    /// The keyboard's ring round `r`: glacier light, `space.xs`
    /// out from the control and following its corners, so it reads apart from a
    /// selection, which lies on the control's own edge in the accent.
    pub(crate) fn focus_ring(&mut self, r: Rect, radius: f64) {
        let (s, w) = (self.tokens.space.xs, self.tokens.layout.focus);
        let out = Rect::new(r.x - s, r.y - s, r.w + 2.0 * s, r.h + 2.0 * s);
        self.outline("focus", out, radius + s, Ink::Glacier, 1.0, w);
    }

    /// Text `size` px centered in `r`.
    pub(crate) fn centered_sized(
        &mut self,
        id: &'static str,
        text: &str,
        r: Rect,
        size: f64,
        which: Ink,
    ) {
        let width = self.text_width(text, size, Weight::Medium);
        self.text(
            id,
            text,
            size,
            Weight::Medium,
            r.x + (r.w - width) / 2.0,
            r.y + r.h / 2.0,
            which,
            1.0,
        );
    }

    /// Text centered in `r`.
    pub(crate) fn centered(&mut self, id: &'static str, text: &str, r: Rect, which: Ink) {
        self.centered_sized(id, text, r, self.tokens.type_.body, which);
    }

    /// A slider, held or under the hand as `grip` says, reading as `reads` does:
    /// inactive, its value in secondary ink; disabled, faded whole.
    pub(crate) fn slider(&mut self, r: Rect, value: f64, reads: Reads, grip: Grip) {
        slider(self, r, value, reads, grip);
    }

    /// Part of a ring, in the accent, from 12 o'clock clockwise.
    pub(crate) fn arc(
        &mut self,
        id: &'static str,
        center: (f64, f64),
        radius: f64,
        width: f64,
        sweep: f64,
        opacity: f64,
    ) {
        self.items.push(Item::Arc {
            id,
            cx: center.0 + self.dx,
            cy: center.1 + self.dy,
            radius,
            width,
            start_turn: 0.0,
            sweep_turn: sweep.clamp(0.0, 1.0),
            opacity: opacity * self.alpha,
        });
    }

    /// How many items are drawn so far: where a surface about to be drawn starts.
    pub(crate) fn len(&self) -> usize {
        self.items.len()
    }

    /// Ends a place that may show something that comes and goes: what
    /// was drawn there since `start`, if anything, is `drawn`. It is kept for when
    /// it goes and moved to where its way in has it at `now`; whatever of `slot` is
    /// going is drawn under it, where it last was, taking no input.
    pub(crate) fn present(
        &mut self,
        start: usize,
        slot: crate::presence::Slot,
        drawn: Option<crate::presence::Open>,
        presence: &crate::presence::Presence,
        now: Timestamp,
    ) {
        let tokens = self.tokens;
        let offset = (self.dx, self.dy);
        if let Some(what) = drawn
            && let Some(items) = self.items.get_mut(start..)
        {
            presence.keep(what, items, self.alpha, offset);
            presence.enter(what, items, now, tokens);
        }
        let leaving = presence.leaving(slot, self.alpha, offset, now, tokens);
        if leaving.is_empty() {
            return;
        }
        let n = leaving.len();
        let start = start.min(self.items.len());
        self.items.splice(start..start, leaving);
        for fade in &mut self.fades {
            if fade.from >= start {
                fade.from += n;
            }
            if fade.to > start {
                fade.to += n;
            }
        }
    }

    fn at(&self, r: Rect) -> Rect {
        Rect::new(r.x + self.dx, r.y + self.dy, r.w, r.h)
    }

    /// Where the next item will go, for [`Self::cut_outside`] and
    /// [`Self::cut_above`].
    pub(crate) fn mark(&self) -> usize {
        self.items.len()
    }

    /// Moves each item drawn since `mark` down by its band's `dy` and fades it to its
    /// band's strength, for parts of a page that arrive one after another.
    /// `bands` are `(top, (dy, strength))` from the top: an item is in the last band
    /// whose top is over its middle, else in the first.
    pub(crate) fn arrive(&mut self, mark: usize, bands: &[(f64, (f64, f64))]) {
        if bands.is_empty() {
            return;
        }
        let from = mark.min(self.items.len());
        for item in &mut self.items[from..] {
            let Some(y) = middle_y(item) else {
                continue;
            };
            let (dy, k) = bands
                .iter()
                .rev()
                .find(|(top, _)| *top <= y)
                .unwrap_or(&bands[0])
                .1;
            shift_down(item, dy);
            item.fade(k);
        }
    }

    /// Scales what was drawn since `mark` by `k` about `origin` (a lens growing out
    /// of its corner).
    pub(crate) fn scale_since(&mut self, mark: usize, origin: (f64, f64), k: f64) {
        let from = mark.min(self.items.len());
        for item in &mut self.items[from..] {
            item.scale_about(origin, k);
        }
    }

    /// Moves what was drawn since `mark` down by `dy`.
    pub(crate) fn shift_since(&mut self, mark: usize, dy: f64) {
        let from = mark.min(self.items.len());
        for item in &mut self.items[from..] {
            item.shift(0.0, dy);
        }
    }

    /// Fades what was drawn since `mark` toward `edge`: a list that
    /// scrolls up under a bar. Nothing while the edge has no strength. Called once
    /// the run is drawn, and never before a cut from an earlier mark, which would
    /// move the run.
    pub(crate) fn fade_toward(&mut self, mark: usize, edge: Edge) {
        let to = self.items.len();
        if edge.strength <= 0.0 || mark >= to {
            return;
        }
        self.fades.push(Fade {
            from: mark,
            to,
            edge: Edge {
                top: edge.top + self.dy,
                bottom: edge.bottom + self.dy,
                ..edge
            },
        });
    }

    /// Of the items drawn since `mark`, keeps those wholly between `top` and
    /// `bottom`, and cuts glass at both, for content that scrolls inside a frame.
    /// A control is whole or not drawn: what sits on a fill that is cut (a chip's
    /// label, a slider's knob) goes with it.
    pub(crate) fn cut_outside(&mut self, mark: usize, top: f64, bottom: f64) {
        self.keep_within(mark, (f64::NEG_INFINITY, f64::INFINITY), (top, bottom));
    }

    /// Of the items drawn since `mark`, keeps those wholly within `across` (left,
    /// right) and `down` (top, bottom), and cuts glass and pictures to them, for
    /// content inside a frame that scrolls or moves: a picture
    /// passes under the frame's edge as glass does, rather than vanishing whole the
    /// moment its edge reaches it. A control is whole or not drawn: what sits on a
    /// fill that is cut (a chip's label, a slider's knob) goes with it.
    pub(crate) fn keep_within(&mut self, mark: usize, across: (f64, f64), down: (f64, f64)) {
        let ((left, right), (top, bottom)) = (across, down);
        let later = self.items.split_off(mark.min(self.items.len()));
        let out = |r: &Rect| r.x < left || r.x + r.w > right || r.y < top || r.y + r.h > bottom;
        // A picture taller than a control's row is a surface, cut as glass is; a
        // smaller one (a glyph, a row's thumbnail) is part of a control, whole or gone.
        let row = self.tokens.layout.row;
        let surface = |r: &Rect| r.h > row;
        let gone: Vec<Rect> = later
            .iter()
            .filter_map(|item| match item {
                Item::Fill { rect, .. } | Item::Thumb { rect, .. } if out(rect) => Some(*rect),
                Item::Image { rect, .. } if out(rect) && !surface(rect) => Some(*rect),
                _ => None,
            })
            .collect();
        let on_gone = |(x, y): (f64, f64)| {
            gone.iter()
                .any(|r| x >= r.x && x <= r.x + r.w && y >= r.y && y <= r.y + r.h)
        };
        for mut item in later {
            let middle = match &item {
                Item::Glass { .. } => None,
                Item::Fill { rect, .. }
                | Item::Image { rect, .. }
                | Item::Shadow { rect, .. }
                | Item::Bloom { rect, .. }
                | Item::Thumb { rect, .. }
                | Item::Frost { rect, .. }
                | Item::Rim { rect, .. } => Some(rect.center()),
                Item::Light { light, .. } => Some(light.bounds().center()),
                Item::Intro { part, .. } => Some(part.bounds().center()),
                Item::Text { x, y, run, .. } => Some((
                    *x + f64::from(run.width) / 2.0,
                    *y + f64::from(run.height) / 2.0,
                )),
                Item::Line { x0, y0, x1, y1, .. } => Some(((x0 + x1) / 2.0, (y0 + y1) / 2.0)),
                Item::Arc { cx, cy, .. } | Item::Ring { cx, cy, .. } => Some((*cx, *cy)),
            };
            if middle.is_some_and(on_gone) {
                continue;
            }
            // Each item's extent: (left, right, top, bottom).
            let (x0, x1, y0, y1) = match &mut item {
                Item::Glass { rect, .. } => {
                    let (x0, x1) = (rect.x.max(left), (rect.x + rect.w).min(right));
                    let (y0, y1) = (rect.y.max(top), (rect.y + rect.h).min(bottom));
                    if x1 <= x0 || y1 <= y0 {
                        continue;
                    }
                    *rect = Rect::new(x0, y0, x1 - x0, y1 - y0);
                    (x0, x1, y0, y1)
                }
                Item::Image { rect, clip, .. } if surface(rect) => {
                    let within = clip.map_or(*rect, |c| c.rect);
                    let (x0, x1) = (
                        within.x.max(rect.x).max(left),
                        (within.x + within.w).min(rect.x + rect.w).min(right),
                    );
                    let (y0, y1) = (
                        within.y.max(rect.y).max(top),
                        (within.y + within.h).min(rect.y + rect.h).min(bottom),
                    );
                    if x1 <= x0 || y1 <= y0 {
                        continue;
                    }
                    let cut = Rect::new(x0, y0, x1 - x0, y1 - y0);
                    if cut != *rect {
                        let radius = clip.map_or(0.0, |c| c.radius);
                        *clip = Some(glint_ui::scene::Clip { rect: cut, radius });
                    }
                    (x0, x1, y0, y1)
                }
                Item::Fill { rect, .. }
                | Item::Image { rect, .. }
                | Item::Shadow { rect, .. }
                | Item::Bloom { rect, .. }
                | Item::Thumb { rect, .. }
                | Item::Frost { rect, .. }
                | Item::Rim { rect, .. } => (rect.x, rect.x + rect.w, rect.y, rect.y + rect.h),
                Item::Light { light, .. } => {
                    let r = light.bounds();
                    (r.x, r.x + r.w, r.y, r.y + r.h)
                }
                Item::Intro { part, .. } => {
                    let r = part.bounds();
                    (r.x, r.x + r.w, r.y, r.y + r.h)
                }
                Item::Text { x, y, run, .. } => (
                    *x,
                    *x + f64::from(run.width),
                    *y,
                    *y + f64::from(run.height),
                ),
                Item::Line {
                    x0,
                    y0,
                    x1,
                    y1,
                    width,
                    ..
                } => (
                    x0.min(*x1) - *width / 2.0,
                    x0.max(*x1) + *width / 2.0,
                    y0.min(*y1) - *width / 2.0,
                    y0.max(*y1) + *width / 2.0,
                ),
                Item::Arc {
                    cx,
                    cy,
                    radius,
                    width,
                    ..
                }
                | Item::Ring {
                    cx,
                    cy,
                    radius,
                    width,
                    ..
                } => {
                    let reach = *radius + *width / 2.0;
                    (*cx - reach, *cx + reach, *cy - reach, *cy + reach)
                }
            };
            if x0 >= left && x1 <= right && y0 >= top && y1 <= bottom {
                self.items.push(item);
            }
        }
    }

    pub(crate) fn fill(&mut self, id: &'static str, r: Rect, radius: f64, ink: Ink, opacity: f64) {
        self.items.push(Item::Fill {
            id,
            rect: self.at(r),
            radius,
            ink,
            opacity: opacity * self.alpha,
            stroke: 0.0,
            turn: self.turning(),
        });
    }

    /// The turn as drawn: moved as everything else is.
    pub(crate) fn turning(&self) -> Option<Turn> {
        self.turn.map(|t| t.moved(self.dx, self.dy))
    }

    pub(crate) fn outline(
        &mut self,
        id: &'static str,
        r: Rect,
        radius: f64,
        ink: Ink,
        opacity: f64,
        width: f64,
    ) {
        self.items.push(Item::Fill {
            id,
            rect: self.at(r),
            radius,
            ink,
            opacity: opacity * self.alpha,
            stroke: width,
            turn: self.turning(),
        });
    }

    pub(crate) fn line(
        &mut self,
        id: &'static str,
        from: (f64, f64),
        to: (f64, f64),
        ink: Ink,
        opacity: f64,
    ) {
        self.items.push(Item::Line {
            id,
            x0: from.0 + self.dx,
            y0: from.1 + self.dy,
            x1: to.0 + self.dx,
            y1: to.1 + self.dy,
            width: 1.0,
            ink,
            opacity: opacity * self.alpha,
        });
    }

    pub(crate) fn icon(
        &mut self,
        id: &'static str,
        icon: Icon,
        center: (f64, f64),
        which: Ink,
        opacity: f64,
    ) {
        self.icon_sized(id, icon, center, self.tokens.layout.icon, which, opacity);
    }

    /// An icon `size` px across: a picture of something drawn to its own scale
    /// (System's overlay on its canvas).
    pub(crate) fn icon_sized(
        &mut self,
        id: &'static str,
        icon: Icon,
        center: (f64, f64),
        size: f64,
        which: Ink,
        opacity: f64,
    ) {
        let (c, strength) = ink(self.tokens, self.theme, which);
        let px = (size * f64::from(self.scale)).round() as u32;
        let alpha = (strength.clamp(0.0, 1.0) * 255.0).round() as u8;
        let Some(picture) = icons::picture(icon, px, [c.r, c.g, c.b, alpha]) else {
            return;
        };
        let r = Rect::centered(center.0, center.1, size, size);
        self.items.push(Item::Image {
            id,
            rect: self.at(r),
            chamfer: 0.0,
            radius: 0.0,
            picture,
            opacity: opacity * self.alpha,
            blur: 0.0,
            clip: None,
            uv: glint_ui::scene::WHOLE,
            turn: None,
            on_picture: false,
        });
    }

    #[expect(clippy::too_many_arguments, reason = "one run's look and place")]
    pub(crate) fn text(
        &mut self,
        id: &'static str,
        text: &str,
        size: f64,
        weight: Weight,
        x: f64,
        center_y: f64,
        which: Ink,
        opacity: f64,
    ) -> f64 {
        let run = self.shape(text, size, weight, 0.0);
        self.centered_run(id, run, x, center_y, which, opacity)
    }

    /// `run` drawn with its left at `x`, centered on `center_y`. Returns its width.
    fn centered_run(
        &mut self,
        id: &'static str,
        run: TextRun,
        x: f64,
        center_y: f64,
        which: Ink,
        opacity: f64,
    ) -> f64 {
        let width = f64::from(run.width);
        let y = center_y - f64::from(run.height) / 2.0;
        self.put(id, run, (x, y), which, opacity);
        width
    }

    /// `run` drawn with its top left at `(x, y)`, moved and faded as all that is
    /// drawn now is.
    fn put(&mut self, id: &'static str, run: TextRun, (x, y): (f64, f64), ink: Ink, opacity: f64) {
        self.items.push(Item::Text {
            id,
            x: x + self.dx,
            y: y + self.dy,
            run,
            ink,
            opacity: opacity * self.alpha,
        });
    }

    /// `text` drawn at most `room` wide: a run that would reach what follows it is
    /// cut short and ends in an ellipsis (a device's long name beside its buttons).
    /// With no room for even a letter, nothing is drawn. Returns the width drawn.
    #[expect(clippy::too_many_arguments, reason = "one run's look, place and room")]
    pub(crate) fn text_within(
        &mut self,
        id: &'static str,
        text: &str,
        size: f64,
        weight: Weight,
        x: f64,
        center_y: f64,
        room: f64,
        which: Ink,
        opacity: f64,
    ) -> f64 {
        if self.text_width(text, size, weight) <= room {
            return self.text(id, text, size, weight, x, center_y, which, opacity);
        }
        let chars: Vec<char> = text.chars().collect();
        let cut = |n: usize| {
            chars[..n].iter().collect::<String>().trim_end().to_owned() + strings::ELLIPSIS
        };
        // The longest start that fits with its ellipsis.
        let (mut lo, mut hi) = (0, chars.len());
        while lo < hi {
            let mid = (lo + hi).div_ceil(2);
            if self.text_width(&cut(mid), size, weight) <= room {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        if lo == 0 {
            return 0.0;
        }
        self.text(id, &cut(lo), size, weight, x, center_y, which, opacity)
    }

    /// The wash over a draft that shows chosen, `width` of it from `x`: the next key
    /// replaces it.
    pub(crate) fn chosen_text(&mut self, id: &'static str, x: f64, cy: f64, width: f64, size: f64) {
        let (s, ty) = (&self.tokens.space, &self.tokens.type_);
        let line = size * ty.line;
        let r = Rect::new(x - s.xs / 2.0, cy - line / 2.0, width + s.xs, line);
        self.chosen(id, r, self.tokens.shape.radius_xs, 1.0);
    }

    /// A draft drawn at most `room` wide: one longer shows its end, an ellipsis
    /// before it, so what is being typed stays in view by the caret. With no room at
    /// all (a field still opening), nothing is drawn. Returns the width drawn.
    #[expect(clippy::too_many_arguments, reason = "one run's look, place and room")]
    pub(crate) fn text_tail(
        &mut self,
        id: &'static str,
        text: &str,
        size: f64,
        weight: Weight,
        x: f64,
        center_y: f64,
        room: f64,
        which: Ink,
    ) -> f64 {
        if text.is_empty() || room <= 0.0 {
            return 0.0;
        }
        if self.text_width(text, size, weight) <= room {
            return self.text(id, text, size, weight, x, center_y, which, 1.0);
        }
        let chars: Vec<char> = text.chars().collect();
        let cut = |n: usize| strings::ELLIPSIS.to_owned() + &chars[n..].iter().collect::<String>();
        // The longest end that fits after its ellipsis.
        let (mut lo, mut hi) = (1, chars.len());
        while lo < hi {
            let mid = lo.midpoint(hi);
            if self.text_width(&cut(mid), size, weight) <= room {
                hi = mid;
            } else {
                lo = mid + 1;
            }
        }
        self.text(id, &cut(lo), size, weight, x, center_y, which, 1.0)
    }

    pub(crate) fn text_width(&mut self, text: &str, size: f64, weight: Weight) -> f64 {
        f64::from(self.shape(text, size, weight, 0.0).width)
    }

    /// How wide and tall `text`'s ink is at `size` and `weight`, logical px: what its
    /// glyphs cover, not its advance or its line.
    pub(crate) fn ink_size(&mut self, text: &str, size: f64, weight: Weight) -> (f64, f64) {
        let run = self.shape(text, size, weight, 0.0);
        let (mut left, mut right, mut top, mut bottom) = (i32::MAX, i32::MIN, i32::MAX, i32::MIN);
        for glyph in &run.glyphs {
            let Some(mask) = self.fonts.mask(glyph.key) else {
                continue;
            };
            let (w, h) = (
                i32::try_from(mask.width).unwrap_or(0),
                i32::try_from(mask.height).unwrap_or(0),
            );
            left = left.min(glyph.x + mask.left);
            right = right.max(glyph.x + mask.left + w);
            top = top.min(glyph.y - mask.top);
            bottom = bottom.max(glyph.y - mask.top + h);
        }
        if left >= right || top >= bottom {
            return (0.0, 0.0);
        }
        let scale = f64::from(run.scale);
        (
            f64::from(right - left) / scale,
            f64::from(bottom - top) / scale,
        )
    }

    /// `text` shaped at `size` and `weight`, `tracking` em between letters: as the
    /// frame before shaped it, else anew.
    fn shape(&mut self, text: &str, size: f64, weight: Weight, tracking: f64) -> TextRun {
        let (size, tracking) = (size as f32, tracking as f32);
        let line = self.tokens.type_.line as f32;
        let key = {
            use std::hash::{Hash, Hasher};
            let mut h = std::hash::DefaultHasher::new();
            (
                text,
                weight,
                [size, tracking, line, self.scale].map(f32::to_bits),
            )
                .hash(&mut h);
            h.finish()
        };
        let scale = self.scale;
        let same = |(t, l, run): &(f32, f32, TextRun)| {
            run.text == text
                && run.size == size
                && run.weight == weight
                && run.scale == scale
                && *t == tracking
                && *l == line
        };
        let mut memo = self.runs.0.borrow_mut();
        let RunMemo { now, last } = &mut *memo;
        if let Some(kept) = now.get(&key).filter(|k| same(k)) {
            return kept.2.clone();
        }
        let kept = match last.remove(&key).filter(same) {
            Some(kept) => kept,
            None => (
                tracking,
                line,
                self.fonts
                    .layout_tracked(text, size, weight, line, scale, tracking),
            ),
        };
        let run = kept.2.clone();
        now.insert(key, kept);
        run
    }

    /// A picture's light round it: `lit`'s corners' colors and strength
    /// ([`crate::glow::lit`]), reaching a screen's `glass.bloom.reach` past its edge
    /// unless Studio's canvas gives its own. `under`, into the backdrop,
    /// so the glass over it bends it as it bends the sky.
    pub(crate) fn bloom(
        &mut self,
        under: bool,
        id: &'static str,
        (r, radius): (Rect, f64),
        lit: ([[f64; 3]; 4], f64),
        reach: Option<f64>,
    ) {
        let item = Item::Bloom {
            id,
            rect: self.at(r),
            radius,
            reach: reach.unwrap_or(self.tokens.glass.bloom.reach),
            colors: lit.0,
            opacity: lit.1 * self.alpha,
        };
        if under {
            self.backdrop.push(item);
        } else {
            self.items.push(item);
        }
    }

    /// A scene drawn on the CPU exactly as the overlay window draws it (items only,
    /// the dark look) and shown over `r`, only as far as it lies within `frame`, cut
    /// to its corners, as a display cuts a window. `size` is the scene's
    /// own size; `scene` makes it at a scale, physical px per its px, so its glyphs
    /// are crisp.
    pub(crate) fn rastered(
        &mut self,
        id: &'static str,
        (r, frame): (Rect, Clip),
        (size, made_of): ((f64, f64), u64),
        memo: &Drawn,
        scene: impl FnOnce(f32, &mut Fonts) -> Option<Scene>,
    ) {
        let scale = f64::from(self.scale);
        let k = r.w / size.0.max(1e-6) * scale;
        // The part within the frame, in whole physical px from the scene's corner,
        // rounded inward so it never pokes past the frame. A part cut there loses
        // under a px.
        let f = frame.rect;
        let x0 = ((f.x - r.x).max(0.0) * scale).ceil();
        let y0 = ((f.y - r.y).max(0.0) * scale).ceil();
        let x1 = (((f.x + f.w).min(r.x + r.w) - r.x) * scale).floor();
        let y1 = (((f.y + f.h).min(r.y + r.h) - r.y) * scale).floor();
        let (w, h) = (x1 - x0, y1 - y0);
        if !(w >= 1.0 && h >= 1.0) {
            return;
        }
        // The same scene at the same scale and cut is the same picture.
        let key = [k, x0, y0, w, h].iter().fold(made_of, |key, v| {
            (key ^ v.to_bits()).wrapping_mul(FNV_PRIME)
        });
        let kept = memo
            .0
            .borrow()
            .as_ref()
            .filter(|(made, _)| *made == key)
            .map(|(_, picture)| picture.clone());
        let picture = if let Some(picture) = kept {
            picture
        } else {
            let Some(drawn) = scene(k as f32, self.fonts) else {
                return;
            };
            let Some(mut pixmap) = tiny_skia::Pixmap::new(w as u32, h as u32) else {
                return;
            };
            let place = tiny_skia::Transform::from_row(
                k as f32, 0.0, 0.0, k as f32, -x0 as f32, -y0 as f32,
            );
            glint_ui::sheet::raster::draw_items_with_text(
                &mut pixmap,
                &drawn,
                self.tokens,
                Theme::Dark,
                place,
                self.fonts,
            );
            let picture = picture_of(&pixmap);
            *memo.0.borrow_mut() = Some((key, picture.clone()));
            picture
        };
        let shown = Rect::new(r.x + x0 / scale, r.y + y0 / scale, w / scale, h / scale);
        let was = self.clip.replace(frame);
        self.picture(false, id, shown, 0.0, 0.0, &picture, 1.0);
        self.clip = was;
    }

    #[expect(clippy::too_many_arguments, reason = "one picture's look and place")]
    pub(crate) fn picture(
        &mut self,
        under: bool,
        id: &'static str,
        r: Rect,
        chamfer: f64,
        radius: f64,
        picture: &Picture,
        opacity: f64,
    ) {
        let item = Item::Image {
            id,
            rect: self.at(r),
            chamfer,
            radius,
            picture: picture.clone(),
            opacity: opacity * self.alpha,
            blur: 0.0,
            clip: self.clip.map(|c| Clip {
                rect: self.at(c.rect),
                ..c
            }),
            uv: self.uv,
            turn: self.turning(),
            on_picture: false,
        };
        if under {
            self.backdrop.push(item);
        } else {
            self.items.push(item);
        }
    }

    /// The glass's shadow under a rounded rectangle laid over other things (a
    /// canvas on a page).
    pub(crate) fn shadow(&mut self, id: &'static str, r: Rect, radius: f64) {
        let rect = self.at(r);
        self.items.push(Item::Shadow {
            id,
            rect,
            radius,
            opacity: self.alpha,
        });
    }

    fn under_fill(&mut self, id: &'static str, r: Rect, radius: f64, ink: Ink, opacity: f64) {
        let rect = self.at(r);
        self.backdrop.push(Item::Fill {
            id,
            rect,
            radius,
            ink,
            opacity: opacity * self.alpha,
            stroke: 0.0,
            turn: self.turning(),
        });
    }

    fn glass(
        &mut self,
        id: &'static str,
        r: Rect,
        radius: f64,
        surface: Surface,
        glint: Option<GlintSample>,
    ) {
        self.items.push(Item::Glass {
            id,
            rect: self.at(r),
            radius,
            surface,
            opacity: self.alpha,
            scale: 1.0,
            brightness: 1.0,
            glint,
        });
    }
}

/// The text runs shaped for the frames drawn last, each by what it was shaped from:
/// a memo, as [`Drawn`] is. The same words at the same size, weight,
/// tracking, line and scale shape the same run, so a frame shapes only what the
/// frame before did not show; what a frame does not show is let go after it.
#[derive(Clone, Debug, Default)]
pub struct Runs(std::cell::RefCell<RunMemo>);

/// The runs shaped this frame and the frame before, by a hash of what each was
/// shaped from, with its tracking and line.
#[derive(Clone, Debug, Default)]
struct RunMemo {
    now: std::collections::HashMap<u64, (f32, f32, TextRun)>,
    last: std::collections::HashMap<u64, (f32, f32, TextRun)>,
}

impl Runs {
    /// A frame begins: the runs of the frame before are kept only if it shows
    /// them again.
    fn turn(&self) {
        let mut memo = self.0.borrow_mut();
        memo.last = std::mem::take(&mut memo.now);
    }

    /// Lets every run go: they were shaped in fonts no longer used.
    pub(crate) fn clear(&self) {
        self.0.take();
    }
}

/// A picture drawn on the CPU, kept with what it was drawn from: the
/// view draws it again only when that changes. A memo: the same inputs give the
/// same picture whether it is kept or not.
#[derive(Clone, Debug, Default)]
pub struct Drawn(std::cell::RefCell<Option<(u64, Picture)>>);

/// FNV-1a's prime, for folding what a drawing is made of into one key.
pub(crate) const FNV_PRIME: u64 = 0x0100_0000_01B3;
/// FNV-1a's start.
pub(crate) const FNV_START: u64 = 0xCBF2_9CE4_8422_2325;

/// A drawn pixmap as a picture: straight BGRA, keyed by its pixels, so the same
/// drawing is the same picture and the GPU keeps it.
fn picture_of(pixmap: &tiny_skia::Pixmap) -> Picture {
    let mut key = FNV_START ^ (u64::from(pixmap.width()) << 32);
    let bgra: Vec<u8> = pixmap
        .pixels()
        .iter()
        .flat_map(|p| {
            let c = p.demultiply();
            [c.blue(), c.green(), c.red(), c.alpha()]
        })
        .collect();
    for chunk in bgra.as_chunks::<8>().0 {
        key = (key ^ u64::from_le_bytes(*chunk)).wrapping_mul(FNV_PRIME);
    }
    Picture {
        key,
        width: pixmap.width(),
        height: pixmap.height(),
        bgra: std::sync::Arc::from(bgra),
    }
}

/// The scene for `app` at `now`, in a window laid out as `layout`. `scale` is the
/// display's physical px per logical px (text and icons are made at it).
pub fn view(
    app: &App,
    layout: &Layout,
    now: Timestamp,
    tokens: &Tokens,
    theme: Theme,
    scale: f32,
    fonts: &mut Fonts,
) -> Scene {
    let (w, h) = layout.size;
    let covered = app.covered(tokens, now);
    let insets = crate::tour::guide::insets(app, now, tokens, theme, scale, fonts);
    app.runs.turn();
    app.presence.begin();
    let mut p = Painter {
        tokens,
        theme,
        scale,
        fonts,
        runs: &app.runs,
        backdrop: Vec::new(),
        items: Vec::new(),
        fades: Vec::new(),
        dx: 0.0,
        dy: 0.0,
        alpha: 1.0,
        clip: None,
        turn: None,
        uv: WHOLE,
    };

    // Tab content: during a wipe both tabs, offset against each other.
    let parallax = tokens.space.xl;
    match app.wipe {
        Some(wipe) if now.saturating_since(wipe.at) < wipe_length(tokens, wipe.keyboard) => {
            let length = wipe_length(tokens, wipe.keyboard).as_secs_f64().max(1e-6);
            let raw = now.saturating_since(wipe.at).as_secs_f64() / length;
            let t = tokens.ease(EasingName::Standard).ease(raw.clamp(0.0, 1.0));
            let travel = if app.reduced { 0.0 } else { parallax };
            let forward = Tab::ALL.iter().position(|x| *x == app.tab)
                > Tab::ALL.iter().position(|x| *x == wipe.from);
            let dir = if forward { 1.0 } else { -1.0 };
            p.dx = -dir * travel * t;
            p.alpha = 1.0 - t;
            tab_content(&mut p, app, layout, wipe.from, now);
            p.dx = dir * travel * (1.0 - t);
            p.alpha = t;
            tab_content(&mut p, app, layout, app.tab, now);
            p.dx = 0.0;
            p.alpha = 1.0;
        }
        // The welcome's lights cover it all.
        _ if covered => {}
        _ => tab_content(&mut p, app, layout, app.tab, now),
    }

    // The chrome, over everything, where it shows; an open menu over that.
    if !app.bare() && !covered {
        chrome::draw(&mut p, app, &layout.chrome, now);
    }
    // An open menu grows from what opened it, and goes back.
    let start = p.len();
    let drawn = layout.menu.as_ref().and_then(|menu| {
        widgets::menu(&mut p, app, menu, now);
        app.menu.as_ref().map(|m| Open::Menu(m.field))
    });
    p.present(start, Slot::Menu, drawn, &app.presence, now);
    // The panel has its own spring from its button, not the unfold; it
    // goes from where it was when its clip closes or the page changes.
    let start = p.len();
    let mut drawn = None;
    if app.export_panel_live()
        && let (Some(l), Some(e)) = (layout.clips.player.as_ref(), app.editor.as_ref())
        && let Some(panel) = l.panel.as_ref()
    {
        crate::editor_view::export_panel(&mut p, app, e, l.share, panel, now);
        drawn = Some(Open::Export);
    }
    p.present(start, Slot::Export, drawn, &app.presence, now);
    let start = p.len();
    let drawn = layout
        .clips
        .player
        .as_ref()
        .filter(|_| app.tab == Tab::Clips)
        .and_then(|l| {
            if let Some(r) = l.shape_draft {
                crate::clips_view::shape_draft(&mut p, app, r);
            } else {
                crate::editor_view::transition_menu(&mut p, app, l.transition.as_ref()?);
            }
            Some(Open::Knob)
        });
    p.present(start, Slot::Knob, drawn, &app.presence, now);
    let start = p.len();
    let drawn = app
        .context
        .as_ref()
        .zip(layout.context.as_ref())
        .map(|(menu, m)| {
            crate::context::draw(&mut p, app, menu, m, now);
            Open::Context
        });
    p.present(start, Slot::Context, drawn, &app.presence, now);

    welcome(&mut p, app, layout, covered, now);
    // The search, over everything; as it closes it is drawn where it last was.
    let search = layout
        .palette
        .clone()
        .unwrap_or_else(|| crate::palette_view::layout(app, layout.size, tokens));
    crate::palette_view::draw(&mut p, app, &layout.chrome, &search, now);
    if !app.bare() {
        let seek = crate::palette_view::seek_layout(layout.size, tokens);
        crate::palette_view::seek(&mut p, app, &layout.chrome, &seek, now);
    }
    offer(&mut p, app, layout, now);
    // An icon-only control's name and key, over all of it.
    crate::tooltip::draw(&mut p, app, layout, now);
    // Every control answers the hand: what lies on it gives, lifts and lights.
    app.touch.apply(
        &mut p.items,
        &layout.regions,
        app.hover,
        now,
        tokens,
        app.reduced,
    );
    // The keyboard's ring, on its way to where the focus went.
    app.ring.apply(&mut p.items, &mut p.fades, now);
    app.presence.end();

    let mut scene = Scene {
        pointer: app.hand.light(app.pointer, now, tokens),
        width: w,
        height: h,
        backdrop: p.backdrop,
        insets,
        items: p.items,
        fades: p.fades,
        sky: glint_ui::sky::Sky {
            // In the ambient clock's own steps, so what is behind the glass is drawn
            // again only when it moved.
            time: (app.sky * tokens.sky.ambient_fps).floor() / tokens.sky.ambient_fps,
            colors: app.glow.colors(now, tokens, theme),
        },
    };
    intro(&mut scene, app, now, tokens, scale);
    scene
}

/// The card that offers a newer Glint, over the window dimmed under it.
fn offer(p: &mut Painter<'_>, app: &App, layout: &Layout, now: Timestamp) {
    let (w, h) = layout.size;
    let level = app.presence.level(Open::Offer, now);
    if let Some(shown) = level.or(layout.offer.map(|_| 1.0)) {
        let dim = p.tokens.look.offer_dim * shown.clamp(0.0, 1.0);
        p.fill(
            "offer dim",
            Rect::new(0.0, 0.0, w, h),
            0.0,
            Ink::Background,
            dim,
        );
    }
    let start = p.len();
    let drawn = layout.offer.as_ref().map(|l| {
        crate::offer::draw(p, app, l, now);
        Open::Offer
    });
    p.present(start, Slot::Offer, drawn, &app.presence, now);
}

/// The intro over the window: the night, the mark written in
/// light and the greeting, whose last stroke draws the Island as the app comes in.
fn intro(scene: &mut Scene, app: &App, now: Timestamp, tokens: &Tokens, scale: f32) {
    let f = app.intro_frame(tokens, now);
    if f.done {
        return;
    }
    // The Island: the greeting's last stroke goes to it and draws it round.
    let island = scene
        .items
        .iter()
        .find(|i| i.id() == "island")
        .map(Item::bounds);
    let shown = app.intro_shown(tokens, now);
    if f.covers() && shown >= 1.0 {
        // The night covers it all: nothing of the app shows yet.
        scene.backdrop.clear();
        scene.items.clear();
        scene.fades.clear();
    }
    let place = intro_frames::Place {
        size: (scene.width, scene.height),
        scale: f64::from(scale),
        island,
    };
    let mut items = intro_frames::items(tokens, &f, &place);
    items.iter_mut().for_each(|i| i.fade(shown));
    scene.items.extend(items);
}

/// The welcome: its lights over the window, or in its place while they cover it; the
/// page shown, the one done going from where it was; and the star that leads.
fn welcome(p: &mut Painter<'_>, app: &App, layout: &Layout, covered: bool, now: Timestamp) {
    let shown = 1.0 - app.content_shown(p.tokens, now);
    if shown > 0.0 {
        let lights = Item::Intro {
            id: "lights",
            part: glint_ui::scene::IntroPart::Aurora(stage::lights(
                app,
                layout.size,
                now,
                p.tokens,
            )),
            opacity: shown,
        };
        if covered {
            p.backdrop.insert(0, lights);
            crate::tour::guide::ground(p, app, now);
        } else {
            p.items.push(lights);
        }
        // The app the guide is tried in brings the same ones.
        let [theirs, _] = crate::tour::guide::shown(app, now, p.tokens);
        let whole = p.alpha;
        p.alpha = whole * (1.0 - theirs);
        chrome::window_buttons(p, app, &layout.chrome);
        p.alpha = whole;
    }
    let start = p.len();
    let drawn = app
        .first_run
        .zip(layout.welcome.as_ref())
        .map(|(step, page)| {
            stage::draw(p, app, page, (layout.card, layout.confirm), step, now);
            let asked = step == FirstRun::Ask;
            Open::Step(step, if asked { app.tour.question } else { 0 })
        });
    p.present(start, Slot::Step, drawn, &app.presence, now);
    if shown > 0.0 && app.intro.is_none_or(|i| i.skipped.is_some()) {
        // Over the last page it goes with the lights.
        let whole = p.alpha;
        p.alpha = whole * shown;
        stage::star(p, app, now);
        p.alpha = whole;
    }
}

fn tab_content(p: &mut Painter<'_>, app: &App, layout: &Layout, tab: Tab, now: Timestamp) {
    match tab {
        Tab::Studio => studio(p, app, layout, now),
        Tab::Clips => clips_view::draw(p, app, &layout.clips, now),
        Tab::System => system_view::draw(p, app, &layout.system, now),
    }
}

fn layer_radius(layer: &Layer, k: f64) -> (f64, f64) {
    let r = f64::from(layer.radius) * k;
    match layer.shape {
        Shape::Rect => (0.0, 0.0),
        Shape::Rounded | Shape::Circle => (0.0, r),
        Shape::Chamfer => (r, 0.0),
    }
}

/// The canvas where it is drawn: between its closed and open places while Studio's
/// sources come and go, on the same spring as their glass.
struct Stage {
    canvas: Rect,
    scale: f64,
}

impl Stage {
    /// The canvas `open` of the way from its closed place to its open one.
    fn at(layout: &Layout, open: f64) -> Self {
        let [(a, ka), (b, kb)] = layout.stages;
        let mix = |x: f64, y: f64| x + (y - x) * open;
        Stage {
            canvas: Rect::new(mix(a.x, b.x), mix(a.y, b.y), mix(a.w, b.w), mix(a.h, b.h)),
            scale: mix(ka, kb),
        }
    }

    /// A frame rectangle on screen.
    fn to_screen(&self, r: glint_core::scene::PxRect) -> Rect {
        let k = self.scale;
        Rect::new(
            self.canvas.x + f64::from(r.x) * k,
            self.canvas.y + f64::from(r.y) * k,
            f64::from(r.w) * k,
            f64::from(r.h) * k,
        )
    }

    /// Frame point `p` on the screen.
    fn point(&self, p: (f32, f32)) -> (f64, f64) {
        (
            self.canvas.x + f64::from(p.0) * self.scale,
            self.canvas.y + f64::from(p.1) * self.scale,
        )
    }

    /// The layer's turn on the screen, if it turns.
    fn turn(&self, layer: &Layer) -> Option<Turn> {
        (layer.rotation != 0.0).then(|| Turn {
            degrees: f64::from(layer.rotation),
            pivot: self.point(layer.pivot()),
        })
    }

    /// How far a point on `layout`'s canvas has been carried to this one.
    fn carried(&self, layout: &Layout, (x, y): (f64, f64)) -> (f64, f64) {
        let k = self.scale / layout.canvas_scale.max(1e-9);
        let (c, d) = (layout.canvas, self.canvas);
        (d.x + (x - c.x) * k - x, d.y + (y - c.y) * k - y)
    }
}

/// The largest `picture`-shaped rect inside `r`, centered.
fn contain(r: Rect, picture: &Picture) -> Rect {
    let (pw, ph) = (
        f64::from(picture.width.max(1)),
        f64::from(picture.height.max(1)),
    );
    let scale = (r.w / pw).min(r.h / ph);
    let (w, h) = (pw * scale, ph * scale);
    Rect::new(r.x + (r.w - w) / 2.0, r.y + (r.h - h) / 2.0, w, h)
}

fn studio(p: &mut Painter<'_>, app: &App, layout: &Layout, now: Timestamp) {
    let tokens = p.tokens;
    let t = &tokens.layout;
    let s = &tokens.space;
    // At rest the canvas is the layout's; moving, it is drawn where the spring is.
    let stage = if app.sources.moving(now) {
        Stage::at(layout, app.sources_open(now))
    } else {
        Stage {
            canvas: layout.canvas,
            scale: layout.canvas_scale,
        }
    };
    let k = stage.scale;

    // The canvas, in the backdrop: the clip as it will look. It sits in the light
    // with the glass's shadow under it, and every source is cut to it.
    // Its corners are the recording's own: square.
    let round = tokens.shape.radius_canvas;
    // It lights the room round it as a screen does, quieter and wider
    // than a screen, between the Island and the sources.
    if let Some((colors, strength)) = app.backlight.bloom(now, tokens) {
        let lit = (colors, strength * tokens.studio.light);
        let reach = Some(tokens.studio.light_reach);
        p.bloom(true, "canvas light", (stage.canvas, round), lit, reach);
    }
    // No shadow: a screen lights the wall behind it and casts none on it, and a
    // dark ring under its light only muddied it.
    p.under_fill("canvas", stage.canvas, round, Ink::Background, 1.0);
    p.clip = Some(Clip {
        rect: stage.canvas,
        radius: round,
    });
    // A stand-in that covers the canvas rounds with it.
    let c = stage.canvas;
    let corners = |r: Rect| {
        let covers = r.x <= c.x && r.y <= c.y && r.x + r.w >= c.x + c.w && r.y + r.h >= c.y + c.h;
        if covers { round } else { 0.0 }
    };
    let live = app.game_frame.as_ref();
    let reference = app.reference.as_ref().and_then(|(_, r)| r.as_ref());
    // A source the snap takes is drawn gliding onto its line.
    for layer in app.studio.all_layers() {
        let layer = app.magnet.drawn(layer, now);
        let r = stage.to_screen(layer.dest);
        let source = &app.studio.profile.sources()[layer.index];
        // Drawn as the recording shows it: the part of its picture its crop, mirror
        // and box leave, turned about its box's middle.
        p.turn = stage.turn(&layer);
        p.uv = [layer.uv.u0, layer.uv.v0, layer.uv.u1, layer.uv.v1].map(f64::from);
        let shown = if source.visible { layer.opacity } else { 0.0 };
        let faint = f64::from(shown).max(tokens.look.hidden);
        let (chamfer, radius) = layer_radius(&layer, k);
        match layer.kind {
            Kind::Game => match live.or(reference) {
                Some(frame) => p.picture(true, "game", r, chamfer, radius, frame, faint),
                None => p.under_fill("game", r, corners(r), Ink::Fill, faint),
            },
            Kind::Webcam => {
                if let Some(frame) = &app.webcam_frame {
                    p.picture(true, "camera", r, chamfer, radius, frame, faint);
                } else {
                    // The background, nearly whole, so the glyph reads on any frame.
                    let rect = p.at(r);
                    p.backdrop.push(Item::Fill {
                        id: "camera off",
                        rect,
                        // A placeholder: a chamfered mask shows rounded here.
                        radius: radius.max(chamfer * 0.5),
                        ink: Ink::Background,
                        opacity: tokens.look.scrim * faint * p.alpha,
                        stroke: 0.0,
                        turn: p.turning(),
                    });
                    // Its glyph upright, in the middle of its place as drawn.
                    let mid = p.turn.map_or(r.center(), |t| t.apply(r.center()));
                    p.icon("camera off icon", Icon::Camera, mid, Ink::Secondary, faint);
                }
            }
            Kind::Image => {
                if let Some(picture) = app.images.get(&source.path).and_then(Option::as_ref) {
                    p.picture(true, "image", r, chamfer, radius, picture, faint);
                }
            }
            // Each picture as large as fits its canvas. Over the fade's first half the
            // next rises under the one shown; over its second, the one shown leaves:
            // nothing pops, and where they overlap nothing shows through. (The
            // recording's fade is exact.)
            Kind::Slideshow => {
                // Each slide is its own picture in the slideshow's place: only its
                // mirrors carry to it.
                let t = &source.transform;
                let (u, v) = (f64::from(u8::from(t.flip_x)), f64::from(u8::from(t.flip_y)));
                p.uv = [u, v, 1.0 - u, 1.0 - v];
                if let Some(view) = app.slide_view(source, now) {
                    let t = f64::from(view.fade);
                    if t > 0.0
                        && let Some(next) = view.next
                    {
                        let rising = faint * (2.0 * t).min(1.0);
                        let at = contain(r, next);
                        p.picture(true, "next slide", at, chamfer, radius, next, rising);
                    }
                    if let Some(shown) = view.shown {
                        let leaving = faint * (2.0 * (1.0 - t)).min(1.0);
                        let at = contain(r, shown);
                        p.picture(true, "slide", at, chamfer, radius, shown, leaving);
                        // Over the next it mixes with it as light, so the fade reads
                        // alike in both themes and both renderers.
                        if t > 0.0
                            && view.next.is_some()
                            && let Some(Item::Image { on_picture, .. }) = p.backdrop.last_mut()
                        {
                            *on_picture = true;
                        }
                    }
                }
            }
            Kind::Text => {
                if let Some((_, picture)) = source
                    .text_key()
                    .and_then(|key| app.text_pictures.get(&key))
                {
                    p.picture(true, "text", r, chamfer, radius, picture, faint);
                }
            }
            Kind::Color => {
                let made;
                let picture = if let Some(picture) = app.color_pictures.get(&source.color) {
                    picture
                } else {
                    made = crate::app::color_picture(&source.color);
                    &made
                };
                p.picture(true, "color", r, chamfer, radius, picture, faint);
            }
            Kind::Display | Kind::Window | Kind::Video | Kind::Device => {
                if let Some(frame) = source
                    .capture_key()
                    .and_then(|key| app.capture_frames.get(&key))
                {
                    p.picture(true, "capture", r, chamfer, radius, frame, faint);
                } else {
                    // Not captured now (no game runs, or the app is closed): its
                    // place, and its glyph.
                    let rect = p.at(r);
                    p.backdrop.push(Item::Fill {
                        id: "capture off",
                        rect,
                        radius: radius.max(chamfer * 0.5),
                        ink: Ink::Background,
                        opacity: tokens.look.scrim * faint * p.alpha,
                        stroke: 0.0,
                        turn: p.turning(),
                    });
                    let glyph = match source.kind {
                        Kind::Window => Icon::Window,
                        Kind::Video => Icon::Video,
                        Kind::Device => Icon::Device,
                        _ => Icon::Display,
                    };
                    let mid = p.turn.map_or(r.center(), |t| t.apply(r.center()));
                    p.icon("capture off icon", glyph, mid, Ink::Secondary, faint);
                }
            }
        }
    }
    p.turn = None;
    p.uv = WHOLE;

    p.clip = None;
    // The recording's edge is light, not a line: the room's two lights
    // along it, just outside it, so it marks where the clip ends and covers none
    // of it.
    p.lit_edge("canvas edge", stage.canvas, round);
    // Away, the canvas frosts over: its last frame, blurred as glass blurs it.
    // What is drawn on it after (the selection) stays sharp.
    let frost = app.frost_at(now);
    if frost > 0.0 {
        p.items.push(Item::Frost {
            id: "canvas frost",
            rect: p.at(stage.canvas),
            radius: round,
            opacity: frost * p.alpha,
        });
    }

    // Selection, hover, guides.
    let pulse = app
        .applied
        .filter(|(cold, _)| !cold)
        .map(|(_, at)| {
            let length = tokens.beats(tokens.tiers.common.max_beats).as_secs_f64();
            let t = now.saturating_since(at).as_secs_f64() / length.max(1e-6);
            if t < 1.0 { bell(t) } else { 0.0 }
        })
        .unwrap_or(0.0);
    // The selected source's box, turned with it: its corners' handles and,
    // on a stem above its top edge, the turn handle. A locked source is outlined
    // and has none. It settles onto its source as hover does, and lets go of it
    // the same way.
    let start = p.len();
    let mut drawn = None;
    if let Some(layer) = app
        .studio
        .selected
        .and_then(|index| app.studio.layer_of(index))
        .map(|layer| app.magnet.drawn(layer, now))
    {
        // On whole device pixels while it is upright, so its line and handles are
        // crisp, not smeared across two.
        let r = stage.to_screen(layer.boxed);
        let r = if layer.rotation == 0.0 {
            on_pixels(r, f64::from(p.scale))
        } else {
            r
        };
        p.turn = stage.turn(&layer);
        let grow = if app.reduced { 0.0 } else { pulse * s.xs };
        let outer = Rect::new(r.x - grow, r.y - grow, r.w + 2.0 * grow, r.h + 2.0 * grow);
        // Each mark on a line of the accent's own ink a pixel wider each side, so the
        // accent reads on a bright picture as on a dark one.
        let (key, rim) = (tokens.look.keyline, t.hairline);
        p.outline(
            "selection keyline",
            outer,
            0.0,
            Ink::OnAccent,
            key,
            t.focus + 2.0 * rim,
        );
        p.outline("selection", outer, 0.0, Ink::Accent, 1.0, t.focus);
        if !app.studio.locked(layer.index) {
            let reach = tokens.studio.turn_reach;
            let top = (r.x + r.w / 2.0, r.y - reach);
            let marks = [
                // The stem, the turn handle, then the corners'.
                (Rect::new(top.0 - rim / 2.0, top.1, rim, reach), 0.0),
                (
                    Rect::centered(top.0, top.1, t.handle, t.handle),
                    t.handle / 2.0,
                ),
            ]
            .into_iter()
            .chain(
                [
                    (r.x, r.y),
                    (r.x + r.w, r.y),
                    (r.x, r.y + r.h),
                    (r.x + r.w, r.y + r.h),
                ]
                .map(|(cx, cy)| {
                    let corner = tokens.shape.radius_xs * 0.5;
                    (Rect::centered(cx, cy, t.handle, t.handle), corner)
                }),
            );
            for (i, (m, radius)) in marks.enumerate() {
                let wide = Rect::new(m.x - rim, m.y, m.w + 2.0 * rim, m.h);
                let around = Rect::new(m.x - rim, m.y - rim, m.w + 2.0 * rim, m.h + 2.0 * rim);
                // The stem's keyline runs to the turn handle's and the box's.
                let (under, id) = match i {
                    0 => (wide, "turn stem"),
                    1 => (around, "turn handle"),
                    _ => (around, "handle"),
                };
                p.fill("handle keyline", under, radius + rim, Ink::OnAccent, key);
                p.fill(id, m, radius, Ink::Accent, 1.0);
            }
        }
        // The keyboard's ring round the selection as drawn, its handles within it,
        // turned with it.
        if app.focus == Some(Target::Canvas) {
            let around = if app.studio.locked(layer.index) {
                outer
            } else {
                let (half, reach) = (t.handle / 2.0, tokens.studio.turn_reach);
                Rect::new(
                    r.x - half,
                    r.y - reach - half,
                    r.w + 2.0 * half,
                    r.h + reach + 2.0 * half,
                )
            };
            p.focus_ring(around, studio_view::ring_round(Target::Canvas, tokens));
        }
        p.turn = None;
        drawn = Some(Open::Selection(layer.index));
    }
    p.present(start, Slot::Selection, drawn, &app.presence, now);
    // What a press would take (the canvas answers the hand): the source
    // under the pointer, or the one whose row it is on, outlined in fainter light,
    // turned with it. The selected one has its box instead. Its light comes and
    // goes as hover's does.
    let start = p.len();
    let mut drawn = None;
    if let Some(layer) = app
        .pointed
        .filter(|i| app.studio.selected != Some(*i) && !app.studio.dragging())
        .and_then(|i| app.studio.layer_of(i))
    {
        p.turn = stage.turn(&layer);
        p.outline(
            "pointed",
            stage.to_screen(layer.boxed),
            0.0,
            Ink::Glacier,
            tokens.look.chosen_edge,
            t.focus,
        );
        p.turn = None;
        drawn = Some(Open::Pointed(layer.index));
    }
    p.present(start, Slot::Pointed, drawn, &app.presence, now);
    // Each snap guide fades in as its snap takes and out as it lets go or the drag
    // ends, from wherever it is.
    let c = stage.canvas;
    for (guide, opacity) in app.guides.each(now) {
        match guide {
            Guide::Vertical(x) => {
                let x = c.x + f64::from(*x) * k;
                p.line("guide", (x, c.y), (x, c.y + c.h), Ink::Accent, opacity);
            }
            Guide::Horizontal(y) => {
                let y = c.y + f64::from(*y) * k;
                p.line("guide", (c.x, y), (c.x + c.w, y), Ink::Accent, opacity);
            }
        }
    }

    // The lens rides with its source while the canvas moves.
    let carried = layout
        .studio
        .lens
        .map_or((0.0, 0.0), |lens| stage.carried(layout, lens.center()));
    studio_view::panels(p, app, &layout.studio, now, carried);
}

fn chip_background(p: &mut Painter<'_>, r: Rect, on: bool, hover: bool) {
    let radius = p.tokens.shape.radius_sm;
    if on {
        p.chosen("chip on", r, radius, 1.0);
    } else if hover {
        // A ghost button: at rest only its glyph shows, so a row of choices reads
        // as glyphs on glass rather than a grid of boxes; light, not lines.
        p.fill("chip hover", r, radius, Ink::Fill, 1.0);
    }
}

/// The clips folder's glyph and its path, across `r`.
pub(crate) fn folder_row(p: &mut Painter<'_>, app: &App, r: Rect) {
    let tokens = p.tokens;
    let row = tokens.layout.row;
    p.icon(
        "folder",
        Icon::Folder,
        (r.x + row / 2.0, r.y + r.h / 2.0),
        Ink::Secondary,
        1.0,
    );
    p.text_within(
        "folder path",
        &app.folder,
        tokens.type_.body,
        Weight::Regular,
        r.x + row,
        r.y + r.h / 2.0,
        r.w - row - tokens.space.sm,
        Ink::Primary,
        1.0,
    );
}

/// A slider's track, value and knob, `enabled` strong.
/// A slider: a rounded track, the accent up to the value, and the slim
/// bar every slider and fader share, standing taller under the hand and taller
/// still held.
fn slider(p: &mut Painter<'_>, sl: Rect, value: f64, reads: Reads, grip: Grip) {
    let tokens = p.tokens;
    let s = &tokens.space;
    let look = &tokens.slider;
    let track = Rect::new(sl.x, sl.y + sl.h / 2.0 - s.xs / 2.0, sl.w, s.xs);
    let round = track.h / 2.0;
    let (_, enabled) = reads.ink(Ink::Line, tokens);
    p.fill("slider track", track, round, Ink::Line, enabled);
    let x = sl.x + sl.w * value.clamp(0.0, 1.0);
    let (ink, strength) = reads.ink(Ink::Accent, tokens);
    p.fill(
        "slider value",
        Rect::new(track.x, track.y, x - track.x, track.h),
        round,
        ink,
        strength,
    );
    let tall = grip.tall(look);
    p.fill(
        "slider knob",
        Rect::centered(x, sl.y + sl.h / 2.0, look.bar_width, tall),
        look.bar_width / 2.0,
        Ink::Primary,
        enabled,
    );
}

/// How a slider is held, grown on a spring.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Grip {
    /// 0 at rest, 1 under the hand, 2 held; between on the way.
    pub grown: f64,
}

impl Grip {
    /// The bar's height: grown 0 to 1 toward the hover size, then 1 to 2 toward
    /// the held one.
    pub(crate) fn tall(self, look: &glint_core::tokens::SliderLook) -> f64 {
        let g = self.grown;
        look.bar
            + (look.bar_hover - look.bar) * g.min(1.0)
            + (look.bar_held - look.bar_hover) * (g - 1.0).max(0.0)
    }

    /// How `target` is held in `app` at `now`.
    pub(crate) fn of(app: &App, target: Target, now: Timestamp) -> Self {
        Self {
            grown: app.grips.at(&target, now).unwrap_or(0.0),
        }
    }
}

/// How far down an item's middle is, px.
fn middle_y(item: &Item) -> Option<f64> {
    match item {
        Item::Glass { rect, .. }
        | Item::Fill { rect, .. }
        | Item::Image { rect, .. }
        | Item::Shadow { rect, .. }
        | Item::Bloom { rect, .. }
        | Item::Thumb { rect, .. }
        | Item::Frost { rect, .. }
        | Item::Rim { rect, .. } => Some(rect.y + rect.h / 2.0),
        Item::Light { light, .. } => Some(light.bounds().center().1),
        Item::Intro { part, .. } => Some(part.bounds().center().1),
        Item::Text { y, run, .. } => Some(*y + f64::from(run.height) / 2.0),
        Item::Line { y0, y1, .. } => Some((y0 + y1) / 2.0),
        Item::Arc { cy, .. } | Item::Ring { cy, .. } => Some(*cy),
    }
}

/// Moves an item `dy` down, with what cuts or turns it.
fn shift_down(item: &mut Item, dy: f64) {
    if dy == 0.0 {
        return;
    }
    let down = |r: &mut Rect| r.y += dy;
    match item {
        Item::Glass { rect, .. }
        | Item::Shadow { rect, .. }
        | Item::Bloom { rect, .. }
        | Item::Thumb { rect, .. }
        | Item::Frost { rect, .. }
        | Item::Rim { rect, .. } => down(rect),
        Item::Fill { rect, turn, .. } => {
            down(rect);
            if let Some(t) = turn {
                t.pivot.1 += dy;
            }
        }
        Item::Image {
            rect, clip, turn, ..
        } => {
            down(rect);
            if let Some(c) = clip {
                down(&mut c.rect);
            }
            if let Some(t) = turn {
                t.pivot.1 += dy;
            }
        }
        Item::Text { y, .. } => *y += dy,
        Item::Line { y0, y1, .. } => {
            *y0 += dy;
            *y1 += dy;
        }
        Item::Arc { cy, .. } | Item::Ring { cy, .. } => *cy += dy,
        Item::Light { light, .. } => light.shift(0.0, dy),
        Item::Intro { .. } => item.shift(0.0, dy),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A layout holding `regions`, back to front, with controls reaching `hit`.
    fn held(regions: Vec<(Rect, Target)>, hit: f64) -> Layout {
        Layout {
            regions,
            reach: hit,
            ..Layout::default()
        }
    }

    /// a control drawn smaller than the hit size takes the pointer within
    /// its reach, about its middle; never from a control drawn where the pointer
    /// is, nor through what lies over it; the nearest of two takes it; and a gap
    /// wider than both reaches stays the surface's.
    #[test]
    fn a_small_control_takes_the_pointer_within_its_reach() {
        let star = Rect::new(100.0, 100.0, 26.0, 26.0);
        let rename = Rect::new(134.0, 100.0, 26.0, 26.0);
        let card = Rect::new(0.0, 0.0, 400.0, 300.0);
        let mut l = held(
            vec![
                (card, Target::Card(0)),
                (Rect::new(100.0, 100.0, 60.0, 26.0), Target::None),
                (star, Target::CardStar(0)),
                (rename, Target::CardRename(0)),
            ],
            32.0,
        );
        // Drawn there: itself.
        assert_eq!(l.hit(113.0, 113.0), Target::CardStar(0));
        // Within 3 px of its edge, over the card under it: still it.
        assert_eq!(l.hit(113.0, 97.5), Target::CardStar(0));
        assert_eq!(l.hit(98.0, 113.0), Target::CardStar(0));
        assert_eq!(l.region_at(98.0, 113.0), Some(star), "where it is drawn");
        // Beyond its reach: the card.
        assert_eq!(l.hit(113.0, 96.0), Target::Card(0));
        // In the gap, nearer one than the other: the nearer.
        assert_eq!(l.hit(127.5, 113.0), Target::CardStar(0));
        assert_eq!(l.hit(132.5, 113.0), Target::CardRename(0));
        // Mid-gap, out of both reaches: the lens's glass.
        assert_eq!(l.hit(130.0, 113.0), Target::None);
        // Where another control is drawn, that control, however near the small one
        // is: a 22 px mute 2 px from a solo reaches over the solo's edge.
        l.regions = vec![
            (Rect::new(0.0, 0.0, 22.0, 22.0), Target::Mute(0)),
            (Rect::new(24.0, 0.0, 22.0, 22.0), Target::Solo(0)),
        ];
        assert_eq!(l.hit(25.0, 11.0), Target::Solo(0));
        assert_eq!(l.hit(22.5, 11.0), Target::Mute(0), "nearer the mute");
        // Whichever is on top: the mute's reach never takes the solo drawn under it.
        l.regions.reverse();
        assert_eq!(l.hit(25.0, 11.0), Target::Solo(0));
        assert_eq!(l.hit(22.5, 11.0), Target::Mute(0));
        l.regions.reverse();
        // What lies over it takes the pointer first: a popover's dismissal.
        l.regions
            .push((Rect::new(0.0, 0.0, 500.0, 500.0), Target::Dismiss));
        assert_eq!(l.hit(22.5, 11.0), Target::Dismiss);
        assert_eq!(l.hit(11.0, 11.0), Target::Dismiss);
        // A control drawn whole at the hit size, or nothing at all, reaches nowhere.
        l.regions = vec![
            (Rect::new(0.0, 0.0, 32.0, 32.0), Target::Search),
            (Rect::default(), Target::Undo),
        ];
        assert_eq!(l.hit(33.0, 16.0), Target::None);
        assert_eq!(l.hit(-1.0, -1.0), Target::None);
        // Reach only the way it is small: a wide, short slider reaches up and down.
        l.regions = vec![(Rect::new(0.0, 100.0, 200.0, 22.0), Target::Volume(0, 0.0))];
        assert!(matches!(l.hit(100.0, 97.0), Target::Volume(0, _)));
        assert_eq!(l.hit(-2.0, 110.0), Target::None);
        // With no hit size (a layout made by hand), nothing reaches.
        let none = held(vec![(star, Target::CardStar(0))], 0.0);
        assert_eq!(none.hit(113.0, 97.5), Target::None);
    }
}
