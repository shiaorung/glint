//! Per-game profiles: `profiles.toml`, a versioned schema.
//!
//! A profile is a collection of scenes, one of them shown, an output size
//! and frame rate, and the mixer's strips the game keeps its own. The default profile applies to every game without
//! its own. The service is the only writer: the app sends a whole profile over IPC,
//! and the service applies it and writes the file atomically. Hand edits are picked
//! up like `config.toml`.
//!
//! Version history:
//! - v2: `seen`, the games captured.
//! - v3: `mixer`, each game's own strips. A new key only: every source
//!   follows the shared mixer until a game unlinks it.
//! - v4: the display source and each source's `target`, what it captures.
//!   A new kind and a new key only: every v3 source keeps what it shows.
//! - v5: `display`, the games captured by their display. A new key
//!   only: every game is captured by its window until its overlay offer is taken.
//! - v6: the window source, an app's window by its executable in
//!   `target`. A new kind only.
//! - v7 to v11: the color, text, slideshow, video and device sources. New
//!   kinds and keys only.
//! - v12: scenes. Each profile's `sources` become its first
//!   scene's, and that scene shows.

use std::borrow::Cow;

use serde::{Deserialize, Serialize};

use crate::calendar::DAY_MS;
use crate::config::limits::FPS;
use crate::mixer::{Own, Strip};
use crate::scene::{Anchor, Border, Bounds, Crop, Kind, Mask, Placement, Shape, Source, Transform};
use crate::schema::{Format, Migration, Schema, adds_only};
use serde_json::{Map, Value};

/// Output size and rate. Zero means "the size of the display the game is on" and
/// "the config's frame rate". The size never follows the game's window, so every game
/// on a display, and every size its window takes, records one stream and the buffer
/// carries on from one to the next.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Output {
    /// Width in pixels, or 0.
    pub width: u32,
    /// Height in pixels, or 0.
    pub height: u32,
    /// Frames per second, or 0.
    pub fps: u32,
}

/// Smallest output side the encoders accept.
pub const MIN_SIDE: u32 = 128;
/// Largest output side (8K).
pub const MAX_SIDE: u32 = 7680;

impl Output {
    /// This output with what it leaves open taken from the config: a size set on
    /// neither axis takes `height` (0: the display's own size), a rate of 0 takes
    /// `fps`.
    pub fn with_defaults(self, height: u32, fps: u32) -> Output {
        let open = self.width == 0 && self.height == 0;
        Output {
            width: self.width,
            height: if open { height } else { self.height },
            fps: if self.fps == 0 { fps } else { self.fps },
        }
    }

    /// The size and rate to encode at, given the size of the display the game is on
    /// and the config's rate. Sizes are even (the encoders need it) and within range,
    /// and the rate is within the one the settings allow; a size given on one axis
    /// only keeps the display's aspect. The scene fits the game into it.
    pub fn resolve(&self, display: (u32, u32), config_fps: u32) -> (u32, u32, u32) {
        let (ww, wh) = (display.0.max(2), display.1.max(2));
        let (w, h) = match (self.width, self.height) {
            (0, 0) => (ww, wh),
            (w, 0) => (w, scale(wh, w, ww)),
            (0, h) => (scale(ww, h, wh), h),
            (w, h) => (w, h),
        };
        let even = |v: u32| (v.clamp(MIN_SIDE, MAX_SIDE)) & !1;
        (even(w), even(h), self.rate(config_fps))
    }

    /// The rate to encode at, whatever the size: within the one the settings allow.
    pub fn rate(&self, config_fps: u32) -> u32 {
        let fps = if self.fps == 0 { config_fps } else { self.fps };
        fps.clamp(FPS.0, FPS.1)
    }
}

/// The size every game records against, before its output is applied: the main
/// display's, whichever display the game is on, so the clip's frame never changes
/// with the game or its window and the buffer carries on. `None` without
/// a display, when the game's own size stands in.
pub fn canvas(displays: &[crate::ipc::Display]) -> Option<(u32, u32)> {
    displays
        .iter()
        .find(|d| d.primary)
        .or_else(|| displays.first())
        .map(|d| (d.width, d.height))
        .filter(|&(w, h)| w > 0 && h > 0)
}

/// The size a capture records against, before its output is applied:
/// the main display's ([`canvas`]); without one, the frame the buffer
/// already holds, so a pipeline started again (after a failure, or for the next
/// game) carries the buffer on whatever its window's size is now; only with an empty
/// buffer, the game's own size.
pub fn recording_canvas(
    display: Option<(u32, u32)>,
    held: Option<(u32, u32)>,
    game: (u32, u32),
) -> (u32, u32) {
    display.or(held).unwrap_or(game)
}

/// The rate a capture records at: the buffer's, `held`, where the capture carries it
/// on, as a stream of another rate would empty it; else the one `asked` for, but never
/// above the display's `refresh`, whose pictures would only repeat. Windows says 59
/// for a display at 59.94 Hz, so one above what it says is the display's own rate.
pub fn recording_rate(asked: u32, refresh: Option<u32>, held: Option<u32>) -> u32 {
    let shown = refresh.filter(|hz| asked > hz.saturating_add(1));
    held.or(shown).unwrap_or(asked)
}

fn scale(value: u32, num: u32, den: u32) -> u32 {
    u32::try_from(u64::from(value) * u64::from(num) / u64::from(den.max(1))).unwrap_or(u32::MAX)
}

/// One game's look, or the default.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    /// The game's executable, like `Game.exe`; empty for the default profile.
    pub exe: String,
    /// The game's name as shown, from detection.
    pub name: String,
    /// Output size and rate.
    pub output: Output,
    /// The scenes, in the order they are listed; there is always one.
    pub scenes: Vec<Scene>,
    /// The scene that shows, which clips record, by its id.
    pub scene: u32,
    /// The mixer's sources this game mixes its own way; the rest follow
    /// the shared mixer in `config.toml`.
    pub mixer: Vec<Own>,
}

impl Default for Profile {
    /// The game filling the frame, and the camera in the bottom-right corner (shown
    /// only while the camera is on).
    fn default() -> Self {
        Self {
            exe: String::new(),
            name: String::new(),
            output: Output::default(),
            scenes: vec![Scene::default()],
            scene: FIRST_SCENE,
            mixer: Vec::new(),
        }
    }
}

/// The first scene's id.
pub const FIRST_SCENE: u32 = 1;

/// Most sources a scene keeps; the service drops more.
pub const MAX_SOURCES: usize = 16;

/// Most scenes a profile keeps; the service drops more, and Studio adds no
/// more.
pub const MAX_SCENES: usize = 32;

/// One scene: sources, back to front, under a name.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Scene {
    /// Kept while the scene is renamed or moved.
    pub id: u32,
    /// As it was named; empty, it is shown by its place in the list.
    pub name: String,
    /// Sources, back to front.
    pub sources: Vec<Source>,
}

impl Default for Scene {
    /// The default look: the game filling the frame, and the camera in the
    /// bottom-right corner.
    fn default() -> Self {
        Self {
            id: FIRST_SCENE,
            name: String::new(),
            sources: vec![Source::game(), Source::webcam()],
        }
    }
}

/// How a profile change takes effect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    /// Nothing that matters changed.
    Same,
    /// Swaps in on the next frame.
    Hot,
    /// Restarts the encoder; the new stream clears the buffer.
    Cold,
}

impl Profile {
    /// This profile with every number finite: one that is not (a client sent it
    /// so) takes its default, so the file it is saved in loads again.
    pub fn finite(mut self) -> Profile {
        self.scenes
            .iter_mut()
            .flat_map(|scene| scene.sources.iter_mut())
            .for_each(crate::scene::Source::make_finite);
        self.mixer
            .iter_mut()
            .for_each(|own| own.strip.make_finite());
        self
    }

    /// A game's profile, starting from the default's look.
    pub fn for_game(exe: impl Into<String>, name: impl Into<String>, from: &Profile) -> Self {
        Self {
            exe: exe.into(),
            name: name.into(),
            ..from.clone()
        }
    }

    /// How going from `self` to `next` takes effect. Another scene showing is hot:
    /// the frame after it shows it, and the buffer keeps every frame.
    pub fn change(&self, next: &Profile) -> Change {
        if self.output != next.output {
            Change::Cold
        } else if self.scenes != next.scenes
            || self.shown_index() != next.shown_index()
            || self.mixer != next.mixer
        {
            Change::Hot
        } else {
            Change::Same
        }
    }

    /// Where the scene that shows is in the list: the one with `scene`'s id, else
    /// the first; `None` only when there are none.
    pub fn shown_index(&self) -> Option<usize> {
        self.scenes
            .iter()
            .position(|s| s.id == self.scene)
            .or_else(|| (!self.scenes.is_empty()).then_some(0))
    }

    /// The scene that shows.
    pub fn shown(&self) -> Option<&Scene> {
        self.scenes.get(self.shown_index()?)
    }

    /// The sources of the scene that shows, back to front.
    pub fn sources(&self) -> &[Source] {
        self.shown().map_or(&[], |s| &s.sources)
    }

    /// The sources of the scene that shows, to change; a profile without a scene
    /// gets one.
    pub fn sources_mut(&mut self) -> &mut Vec<Source> {
        if self.scenes.is_empty() {
            self.scenes.push(Scene {
                sources: Vec::new(),
                ..Scene::default()
            });
        }
        let index = self.shown_index().unwrap_or(0);
        &mut self.scenes[index].sources
    }

    /// Shows the scene with `id`, if there is one. Returns whether it changed.
    pub fn show(&mut self, id: u32) -> bool {
        let known = self.scenes.iter().any(|s| s.id == id);
        let changed = known && self.shown().is_none_or(|s| s.id != id);
        if changed {
            self.scene = id;
        }
        changed
    }

    /// An id no scene has yet.
    pub fn next_scene_id(&self) -> u32 {
        self.scenes.iter().map(|s| s.id).max().unwrap_or(0) + 1
    }
}

/// A game the service has captured: what Studio offers to edit, and the
/// game it edits when none runs.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Seen {
    /// The game's executable, like `Game.exe`.
    pub exe: String,
    /// The game's name as shown, from detection.
    pub name: String,
    /// When it was last captured, ms since 1970 UTC: 0 until the service next
    /// dates it (each capture leaves it undated; see [`Profiles::age`]).
    pub last: i64,
}

/// Every profile.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profiles {
    /// For every game without its own.
    pub default: Profile,
    /// One per game, by exe.
    pub games: Vec<Profile>,
    /// Games captured, the most recent first (at most [`Profiles::SEEN_MAX`]).
    pub seen: Vec<Seen>,
    /// Games captured by the display they are on, not their window: their window
    /// could not be captured and the overlay's offer was taken. By exe.
    pub display: Vec<String>,
    /// Games with their own profile taken off the games Studio offers. Each
    /// comes back, its profile intact, when it is captured again. By exe.
    pub hidden: Vec<String>,
}

impl Profiles {
    /// The most games [`Profiles::seen`] remembers.
    pub const SEEN_MAX: usize = 16;

    /// How long a game seen without its own profile stays after its last
    /// capture: 30 days.
    pub const SEEN_FOR_MS: i64 = 30 * DAY_MS;

    /// Whether `exe` (compared without case) has its own profile.
    pub fn laid_out(&self, exe: &str) -> bool {
        self.games.iter().any(|p| p.exe.eq_ignore_ascii_case(exe))
    }

    /// Whether `exe` (compared without case) is captured by its display.
    pub fn by_display(&self, exe: &str) -> bool {
        self.display.iter().any(|e| e.eq_ignore_ascii_case(exe))
    }

    /// From now on `exe` is captured by its display (`true`) or its window. Returns
    /// whether anything changed, so the file is written only then.
    pub fn capture_by_display(&mut self, exe: &str, display: bool) -> bool {
        if exe.is_empty() || self.by_display(exe) == display {
            return false;
        }
        if display {
            self.display.push(exe.to_owned());
        } else {
            self.display.retain(|e| !e.eq_ignore_ascii_case(exe));
        }
        true
    }

    /// `exe` (named `name`) was just captured: it moves to the front of
    /// [`Profiles::seen`], undated until [`Profiles::age`] dates it, and is no
    /// longer hidden. Returns whether anything changed, so the file is written only
    /// then: a game captured again, already first and undated, changes nothing.
    pub fn saw(&mut self, exe: &str, name: &str) -> bool {
        if exe.is_empty() {
            return false;
        }
        let shown = self.unhide(exe);
        let first = self.seen.first();
        if first.is_some_and(|s| s.exe.eq_ignore_ascii_case(exe) && s.name == name && s.last == 0) {
            return shown;
        }
        self.seen.retain(|s| !s.exe.eq_ignore_ascii_case(exe));
        self.seen.insert(
            0,
            Seen {
                exe: exe.to_owned(),
                name: name.to_owned(),
                last: 0,
            },
        );
        self.seen.truncate(Self::SEEN_MAX);
        true
    }

    /// Takes `exe` off the games Studio offers: it leaves [`Profiles::seen`] and,
    /// with its own profile, is hidden, the profile kept. Returns whether
    /// anything changed.
    pub fn forget(&mut self, exe: &str) -> bool {
        let before = self.seen.len();
        self.seen.retain(|s| !s.exe.eq_ignore_ascii_case(exe));
        let mut changed = self.seen.len() != before;
        if self.laid_out(exe) && !self.hidden.iter().any(|e| e.eq_ignore_ascii_case(exe)) {
            self.hidden.push(exe.to_owned());
            changed = true;
        }
        changed
    }

    /// Dates the games seen at `now_unix_ms` and lets the old go. An undated game
    /// is dated now. The game being captured (`playing`) is dated again once a day
    /// of its date has passed. A game without its own profile, not captured for
    /// [`Profiles::SEEN_FOR_MS`], leaves [`Profiles::seen`]. A game with its own
    /// profile, or the one being captured, always stays. Returns whether anything
    /// changed, so the file is written only then. While the clock is not `believed`
    /// (it just jumped), nothing leaves; a date from a clock that was ahead is put
    /// right once it is.
    pub fn age(&mut self, now_unix_ms: i64, believed: bool, playing: Option<&str>) -> bool {
        let mut changed = false;
        for seen in &mut self.seen {
            let live = playing.is_some_and(|p| p.eq_ignore_ascii_case(&seen.exe));
            let ahead = believed && seen.last > now_unix_ms;
            let dated = now_unix_ms.saturating_sub(seen.last) < DAY_MS;
            if seen.last == 0 || ahead || (live && !dated) {
                seen.last = now_unix_ms;
                changed = true;
            }
        }
        let before = self.seen.len();
        let games = std::mem::take(&mut self.seen);
        self.seen = games
            .into_iter()
            .filter(|s| {
                !believed
                    || self.laid_out(&s.exe)
                    || now_unix_ms.saturating_sub(s.last) < Self::SEEN_FOR_MS
            })
            .collect();
        changed || self.seen.len() != before
    }

    /// `exe` is offered again; whether it was hidden.
    fn unhide(&mut self, exe: &str) -> bool {
        let before = self.hidden.len();
        self.hidden.retain(|e| !e.eq_ignore_ascii_case(exe));
        self.hidden.len() != before
    }

    /// Every game Studio can edit, the most recently captured first: those seen,
    /// then any other with its own profile, but not those hidden. Each once (exe
    /// compared without case).
    pub fn known(&self) -> Vec<Seen> {
        let mut out: Vec<Seen> = Vec::new();
        let others = self.games.iter().map(|p| Seen {
            exe: p.exe.clone(),
            name: p.name.clone(),
            last: 0,
        });
        for game in self.seen.iter().cloned().chain(others) {
            let hidden = self
                .hidden
                .iter()
                .any(|e| e.eq_ignore_ascii_case(&game.exe));
            if !game.exe.is_empty()
                && !hidden
                && !out.iter().any(|o| o.exe.eq_ignore_ascii_case(&game.exe))
            {
                out.push(game);
            }
        }
        out
    }

    /// The profile for a game's exe (compared without case), else the default.
    ///
    /// A game following a default none of whose scenes holds a game source still
    /// shows itself, filling the frame behind the rest of the scene that shows:
    /// a default that lost its game would otherwise record every new game
    /// as black. A default with the game in any scene was built that way, and is
    /// left as it is (a "Break" scene shows no game on purpose); so is the default
    /// itself (`exe` empty).
    pub fn for_exe(&self, exe: &str) -> Cow<'_, Profile> {
        if let Some(own) = self
            .games
            .iter()
            .find(|p| !exe.is_empty() && p.exe.eq_ignore_ascii_case(exe))
        {
            return Cow::Borrowed(own);
        }
        let holds_game = self
            .default
            .scenes
            .iter()
            .any(|scene| scene.sources.iter().any(|s| s.kind == Kind::Game));
        if exe.is_empty() || holds_game {
            return Cow::Borrowed(&self.default);
        }
        let mut look = self.default.clone();
        look.sources_mut().insert(0, Source::game());
        Cow::Owned(look)
    }

    /// Replaces the profile with `profile`'s exe (the default when it is empty), or
    /// adds it. Returns the profile that applied to that game before.
    pub fn set(&mut self, mut profile: Profile) -> Profile {
        if profile.exe.is_empty() {
            profile.name.clear();
            return std::mem::replace(&mut self.default, profile);
        }
        if let Some(slot) = self
            .games
            .iter_mut()
            .find(|p| p.exe.eq_ignore_ascii_case(&profile.exe))
        {
            std::mem::replace(slot, profile)
        } else {
            let previous = self.for_exe(&profile.exe).into_owned();
            self.games.push(profile);
            previous
        }
    }

    /// Drops a game's own profile, so it follows the default again.
    pub fn remove(&mut self, exe: &str) -> Option<Profile> {
        let index = self
            .games
            .iter()
            .position(|p| p.exe.eq_ignore_ascii_case(exe))?;
        Some(self.games.remove(index))
    }
}

impl Schema for Profiles {
    const NAME: &'static str = "profiles";
    const VERSION: u32 = 14;
    const FORMAT: Format = Format::Toml;
    const MIGRATIONS: &'static [Migration] = &[
        adds_only,  // v2: `seen`, the games captured; none in a v1 file
        adds_only,  // v3: each game's own strips; v2 games follow the shared mixer
        adds_only,  // v4: the display source and each source's `target`, empty
        adds_only,  // v5: the games captured by their display; v4 games by their window
        adds_only,  // v6: the window source
        adds_only,  // v7: the color source and each source's `color`, empty
        adds_only,  // v8: the text source and each source's `text`, empty
        adds_only,  // v9: the slideshow and each source's `slides`, the default pace
        adds_only,  // v10: the video source
        adds_only,  // v11: the video capture device source
        v11_to_v12, // v12
        // v13: every source's transform, centered and free, and
        // its placement's box width, unused until it has a bounding box.
        adds_only,
        // v14: when each game seen was last captured, undated (dated at the
        // service's next tick, so a v13 game stays 30 days from then); no game
        // hidden.
        adds_only,
    ];

    fn example() -> Self {
        let mut trip = Source::slideshow(r"C:\Users\me\Pictures\Trip");
        trip.slides = crate::scene::Slides {
            every_ms: 8000,
            shuffle: true,
        };
        let mut overlay = Source::image("C:\\Users\\me\\Pictures\\frame.png");
        overlay.crop = Crop {
            left: 0.0,
            top: 0.1,
            right: 0.0,
            bottom: 0.1,
        };
        overlay.mask = Mask {
            shape: Shape::Chamfer,
            radius: 0.1,
        };
        overlay.border = Border {
            width: 0.004,
            color: "#C6FF3D".into(),
        };
        overlay.placement = Placement {
            height: 0.2,
            ..Placement::default()
        };
        overlay.opacity = 0.9;
        // A camera mirrored, as a person sees themselves in it.
        let mut cam = Source::device("Cam Link 4K");
        cam.transform.flip_x = true;
        // A title tilted, fitted to a wide box from its left, and held still.
        let mut title = Source::text("Back soon");
        title.placement.width = 0.9;
        title.transform = Transform {
            rotation: -8.0,
            flip_x: false,
            flip_y: false,
            bounds: Bounds::Fit,
            align: Anchor::Left,
            locked: true,
        };
        Self {
            default: Profile::default(),
            games: vec![Profile {
                exe: "Game.exe".into(),
                name: "Game".into(),
                output: Output {
                    width: 1920,
                    height: 1080,
                    fps: 60,
                },
                scenes: vec![
                    Scene {
                        id: FIRST_SCENE,
                        name: "Play".into(),
                        sources: vec![
                            Source::game(),
                            Source::webcam(),
                            overlay,
                            Source::display(r"\\.\DISPLAY2"),
                            Source::color("#1F6FEB"),
                            Source::text("Good game"),
                            trip,
                            Source::video(r"C:\Users\me\Videos\Intro.mp4"),
                            cam,
                        ],
                    },
                    Scene {
                        id: 3,
                        name: "Break".into(),
                        sources: vec![Source::color("#101820"), title],
                    },
                ],
                scene: FIRST_SCENE,
                mixer: vec![Own {
                    source: "mic".into(),
                    strip: Strip {
                        gain: 1.5,
                        mono: true,
                        balance: 0.0,
                        offset_ms: 20,
                        tracks: vec![1, 3],
                        muted: false,
                    },
                }],
            }],
            seen: vec![
                Seen {
                    exe: "Other.exe".into(),
                    name: "Other".into(),
                    last: 1_766_000_000_000,
                },
                Seen {
                    exe: "Game.exe".into(),
                    name: "Game".into(),
                    last: 0,
                },
            ],
            display: vec!["Fortress.exe".into()],
            hidden: vec!["Retired.exe".into()],
        }
    }
}

/// v12 holds each profile's sources in its first scene, which shows.
/// A profile without sources gets the default look in it, as before.
fn v11_to_v12(doc: &mut Map<String, Value>) -> Result<(), String> {
    fn in_a_scene(profile: &mut Value) {
        let Some(profile) = profile.as_object_mut() else {
            return;
        };
        let sources = profile.remove("sources");
        if profile.contains_key("scenes") {
            return;
        }
        let mut scene = Map::new();
        scene.insert("id".into(), Value::from(FIRST_SCENE));
        scene.insert("name".into(), Value::from(""));
        if let Some(sources) = sources {
            scene.insert("sources".into(), sources);
        }
        profile.insert("scenes".into(), Value::Array(vec![Value::Object(scene)]));
        profile.insert("scene".into(), Value::from(FIRST_SCENE));
    }
    if let Some(default) = doc.get_mut("default") {
        in_a_scene(default);
    }
    if let Some(Value::Array(games)) = doc.get_mut("games") {
        games.iter_mut().for_each(in_a_scene);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::Kind;
    use crate::schema::{load, to_text};

    impl Profile {
        /// Whether this profile shows the camera.
        fn shows_webcam(&self) -> bool {
            self.sources()
                .iter()
                .any(|s| s.kind == Kind::Webcam && s.visible && s.opacity > 0.0)
        }
    }

    #[test]
    fn every_transform_round_trips_through_the_profile() {
        let mut sources = Vec::new();
        for (i, bounds) in Bounds::ALL.into_iter().enumerate() {
            for (j, align) in Anchor::ALL.into_iter().enumerate() {
                let mut source = Source::color("#808080");
                source.placement.width = 0.25 + i as f32 / 8.0;
                source.transform = Transform {
                    rotation: -170.0 + (i * 9 + j) as f32 * 6.25,
                    flip_x: j % 2 == 0,
                    flip_y: j % 3 == 0,
                    bounds,
                    align,
                    locked: (i + j) % 2 == 1,
                };
                sources.push(source);
            }
        }
        let mut profiles = Profiles::default();
        profiles.default.sources_mut().clone_from(&sources);
        let text = to_text(&profiles).expect("written");
        let back = load::<Profiles>(&text).expect("read").value;
        assert_eq!(back.default.sources(), sources.as_slice());
    }

    #[test]
    fn a_v12_profile_s_sources_are_untransformed() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../fixtures/schemas/profiles/v12.toml"),
        )
        .expect("the v12 fixture");
        let loaded = load::<Profiles>(&text).expect("migrates");
        let game = loaded.value.for_exe("Game.exe");
        for scene in &game.scenes {
            for source in &scene.sources {
                assert_eq!(source.transform, Transform::default());
                assert_eq!(source.placement.width, 0.0);
            }
        }
    }

    #[test]
    fn a_game_taken_to_its_display_stays_there_until_taken_back() {
        let mut profiles = Profiles::default();
        assert!(!profiles.by_display("Game.exe"));
        assert!(profiles.capture_by_display("Game.exe", true));
        assert!(profiles.by_display("game.EXE"), "compared without case");
        assert!(!profiles.capture_by_display("GAME.exe", true), "already");
        assert!(
            !profiles.capture_by_display("", true),
            "the desktop has no exe"
        );
        assert!(profiles.capture_by_display("game.exe", false));
        assert!(profiles.display.is_empty());
    }

    #[test]
    #[ignore = "prints the fixture"]
    fn dump_fixture() {
        print!("{}", to_text(&Profiles::example()).expect("writes"));
    }

    #[test]
    fn an_empty_file_is_the_default_profile() {
        let loaded = load::<Profiles>("").expect("loads");
        assert_eq!(loaded.value, Profiles::default());
        let kinds: Vec<_> = loaded
            .value
            .default
            .sources()
            .iter()
            .map(|s| s.kind)
            .collect();
        assert_eq!(kinds, [Kind::Game, Kind::Webcam]);
    }

    #[test]
    fn profiles_round_trip_and_select_by_exe() {
        let profiles = Profiles::example();
        let text = to_text(&profiles).expect("writes");
        let back = load::<Profiles>(&text).expect("loads").value;
        assert_eq!(back, profiles);
        assert_eq!(back.for_exe("game.EXE").name, "Game");
        assert_eq!(back.for_exe("Other.exe").exe, "");
        assert_eq!(back.for_exe("").exe, "");
    }

    #[test]
    fn a_game_seen_moves_to_the_front_once() {
        let mut profiles = Profiles::default();
        assert!(profiles.saw("A.exe", "A"));
        assert!(profiles.saw("B.exe", "B"));
        assert!(
            !profiles.saw("B.exe", "B"),
            "the same game again writes nothing"
        );
        assert!(profiles.saw("a.EXE", "A"));
        let exes: Vec<_> = profiles.seen.iter().map(|s| s.exe.as_str()).collect();
        assert_eq!(exes, ["a.EXE", "B.exe"]);
        assert!(!profiles.saw("", "Nothing"));
        for i in 0..40 {
            profiles.saw(&format!("{i}.exe"), "x");
        }
        assert_eq!(profiles.seen.len(), Profiles::SEEN_MAX);
        assert_eq!(profiles.seen[0].exe, "39.exe");
    }

    #[test]
    fn known_games_are_the_seen_then_the_rest_with_profiles() {
        let mut profiles = Profiles::example();
        profiles.games.push(Profile::for_game(
            "Third.exe",
            "Third",
            &profiles.default.clone(),
        ));
        profiles.seen.push(Seen {
            exe: "GAME.exe".into(),
            name: "Again".into(),
            last: 0,
        });
        let names: Vec<_> = profiles.known().into_iter().map(|s| s.name).collect();
        assert_eq!(names, ["Other", "Game", "Third"]);
    }

    #[test]
    fn a_game_seen_is_dated_and_leaves_after_30_days_unless_laid_out_or_playing() {
        let now = 1_766_000_000_000;
        let mut profiles = Profiles::default();
        profiles.saw("plain.exe", "Plain");
        profiles.saw("laid.exe", "Laid");
        profiles.saw("live.exe", "Live");
        let laid = Profile::for_game("laid.exe", "Laid", &profiles.default);
        profiles.games.push(laid);
        assert!(
            profiles.seen.iter().all(|s| s.last == 0),
            "undated when seen"
        );
        assert!(profiles.age(now, true, Some("live.exe")));
        assert!(
            profiles.seen.iter().all(|s| s.last == now),
            "dated at the tick"
        );
        assert!(
            !profiles.age(now + 1, true, Some("live.exe")),
            "nothing to write"
        );
        // A day on, the live game is dated again; the rest keep their date.
        assert!(profiles.age(now + DAY_MS, true, Some("LIVE.exe")));
        assert_eq!(profiles.seen[0].last, now + DAY_MS);
        assert_eq!(profiles.seen[2].last, now);
        // 30 days after its capture, the plain game goes; the laid out stays,
        // and so does a game being captured, however old its date.
        let later = now + Profiles::SEEN_FOR_MS;
        profiles.seen[0].last = now;
        // A clock that just jumped makes nothing leave.
        profiles.age(later, false, None);
        assert_eq!(profiles.seen.len(), 3);
        assert!(profiles.age(later, true, Some("live.exe")));
        let left: Vec<_> = profiles.seen.iter().map(|s| s.exe.as_str()).collect();
        assert_eq!(left, ["live.exe", "laid.exe"]);
        // The clock was a year ahead when this was dated: put right with it.
        assert!(profiles.age(now, true, None));
        assert!(profiles.seen.iter().all(|s| s.last == now));
        // Captured again: undated, so the next tick dates it from then.
        assert!(profiles.saw("laid.exe", "Laid"));
        assert_eq!(profiles.seen[0].last, 0);
        assert!(!profiles.saw("laid.exe", "Laid"), "already first, undated");
    }

    #[test]
    fn a_v13_file_is_dated_at_the_first_tick_and_nothing_leaves() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/schemas/profiles/v13.toml");
        let text = std::fs::read_to_string(path).expect("fixture");
        let mut profiles = crate::schema::load::<Profiles>(&text).expect("loads").value;
        let seen = profiles.seen.len();
        assert!(seen > 0 && profiles.seen.iter().all(|s| s.last == 0));
        assert!(profiles.hidden.is_empty());
        assert!(profiles.age(1_766_000_000_000, true, None));
        assert_eq!(
            profiles.seen.len(),
            seen,
            "a year's clock does not empty it"
        );
    }

    #[test]
    fn a_forgotten_game_leaves_and_one_laid_out_hides_until_captured() {
        let mut profiles = Profiles::default();
        profiles.saw("plain.exe", "Plain");
        profiles.saw("laid.exe", "Laid");
        let laid = Profile::for_game("laid.exe", "Laid", &profiles.default);
        profiles.games.push(laid);
        assert!(profiles.forget("PLAIN.exe"));
        assert!(profiles.forget("laid.exe"));
        assert!(!profiles.forget("laid.exe"), "once");
        assert!(profiles.known().is_empty());
        assert!(profiles.laid_out("laid.exe"), "its profile kept");
        assert!(profiles.saw("laid.exe", "Laid"));
        let names: Vec<_> = profiles.known().into_iter().map(|s| s.name).collect();
        assert_eq!(names, ["Laid"], "back when captured");
        assert!(profiles.hidden.is_empty());
    }

    #[test]
    fn set_replaces_or_adds_and_remove_falls_back() {
        let mut profiles = Profiles::default();
        let mut game = Profile::for_game("Game.exe", "Game", &profiles.default);
        game.sources_mut().pop();
        profiles.set(game.clone());
        assert_eq!(profiles.games.len(), 1);
        game.output.fps = 120;
        let before = profiles.set(game);
        assert_eq!(before.output.fps, 0);
        assert_eq!(profiles.games.len(), 1);
        assert!(!profiles.for_exe("Game.exe").shows_webcam());
        assert!(profiles.remove("GAME.exe").is_some());
        assert!(profiles.for_exe("Game.exe").shows_webcam());
    }

    #[test]
    fn scene_edits_are_hot_and_output_edits_are_cold() {
        let a = Profile::default();
        let mut b = a.clone();
        assert_eq!(a.change(&b), Change::Same);
        b.sources_mut()[1].placement.x = 0.1;
        assert_eq!(a.change(&b), Change::Hot);
        b.output.fps = 30;
        assert_eq!(a.change(&b), Change::Cold);
    }

    /// a default that lost its game still records each game that
    /// follows it: the game fills the frame behind what the default shows. The
    /// default itself, and a game's own profile, stay as they were edited.
    #[test]
    fn a_game_following_a_default_without_the_game_still_shows_itself() {
        let mut profiles = Profiles::default();
        profiles.default.sources_mut().clear();
        let look = profiles.for_exe("Pal.exe");
        assert!(matches!(look, Cow::Owned(_)));
        assert_eq!(look.sources(), [Source::game()]);
        assert_eq!(look.exe, "", "still the default's look");
        assert!(profiles.for_exe("").sources().is_empty());
        // Behind what the default shows.
        profiles
            .default
            .sources_mut()
            .push(Source::color("#101820"));
        let kinds: Vec<Kind> = profiles
            .for_exe("Pal.exe")
            .sources()
            .iter()
            .map(|s| s.kind)
            .collect();
        assert_eq!(kinds, [Kind::Game, Kind::Color]);
        // A default showing the game, hidden or not, is left as it is.
        let mut hidden = Source::game();
        hidden.visible = false;
        profiles.default.sources_mut().push(hidden);
        assert!(matches!(profiles.for_exe("Pal.exe"), Cow::Borrowed(_)));
        // So is one with the game in another scene: a break shows none on purpose.
        let id = profiles.default.next_scene_id();
        profiles.default.scenes.push(Scene {
            id,
            name: "Break".into(),
            sources: vec![Source::color("#000000")],
        });
        assert!(profiles.default.show(id));
        assert!(matches!(profiles.for_exe("Pal.exe"), Cow::Borrowed(_)));
        profiles.default = Profile::default();
        // A game's own profile without the game is the user's choice.
        let mut own = Profile::for_game("Break.exe", "Break", &Profile::default());
        own.sources_mut().clear();
        own.sources_mut().push(Source::color("#000000"));
        profiles.set(own.clone());
        assert_eq!(*profiles.for_exe("break.exe"), own);
        // Set over a game that followed the default gives back the look it had.
        profiles.default.scenes.truncate(1);
        profiles.default.sources_mut().clear();
        let before = profiles.set(Profile::for_game("Pal.exe", "Pal", &Profile::default()));
        assert_eq!(before.sources(), [Source::game()]);
    }

    #[test]
    fn another_scene_showing_is_hot_and_an_unknown_one_shows_nothing_new() {
        let mut a = Profile::default();
        let id = a.next_scene_id();
        a.scenes.push(Scene {
            id,
            name: "Break".into(),
            sources: vec![Source::color("#000000")],
        });
        let mut b = a.clone();
        assert_eq!(b.sources(), a.scenes[0].sources);
        assert!(b.show(id));
        assert!(!b.show(id), "already showing");
        assert!(!b.show(99), "no such scene");
        assert_eq!(b.sources()[0].kind, Kind::Color);
        assert_eq!(a.change(&b), Change::Hot);
        // An id that names no scene shows the first.
        b.scene = 99;
        assert_eq!(b.shown_index(), Some(0));
        assert_eq!(a.change(&b), Change::Same);
        // No scenes at all: nothing shows, and a change makes one.
        let mut empty = Profile {
            scenes: Vec::new(),
            ..Profile::default()
        };
        assert!(empty.sources().is_empty());
        empty.sources_mut().push(Source::game());
        assert_eq!(empty.scenes.len(), 1);
    }

    #[test]
    fn a_v11_profile_s_sources_become_its_first_scene_which_shows() {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../fixtures/schemas/profiles/v11.toml"),
        )
        .expect("the v11 fixture");
        let loaded = load::<Profiles>(&text).expect("migrates");
        let game = loaded.value.for_exe("Game.exe");
        assert_eq!(game.scenes.len(), 1);
        assert_eq!(game.scene, FIRST_SCENE);
        assert_eq!(game.sources().len(), 9);
        assert_eq!(game.sources()[8].kind, Kind::Device);
        assert_eq!(
            loaded.value.default.sources(),
            Profile::default().sources(),
            "the default look, kept"
        );
    }

    #[test]
    fn what_a_profile_leaves_open_comes_from_the_config() {
        let display = (2560, 1080);
        // Nothing set: the config's height, keeping the display's aspect, and its rate.
        let open = Output::default().with_defaults(720, 144);
        assert_eq!(open.resolve(display, 60), (1706, 720, 144));
        // Nothing set anywhere: the display's own size.
        let native = Output::default().with_defaults(0, 60);
        assert_eq!(native.resolve(display, 60), (2560, 1080, 60));
        // The profile's own size and rate win.
        let own = Output {
            width: 1280,
            height: 0,
            fps: 30,
        }
        .with_defaults(720, 144);
        assert_eq!(own.resolve(display, 60), (1280, 540, 30));
    }

    #[test]
    fn a_rate_typed_into_the_file_stays_in_the_settings_range() {
        let rate = |fps| {
            Output {
                fps,
                ..Output::default()
            }
            .resolve((1920, 1080), 60)
            .2
        };
        assert_eq!(rate(u32::MAX), 360);
        assert_eq!(rate(100_000), 360);
        assert_eq!(rate(1), 10);
        assert_eq!(rate(0), 60);
        assert_eq!(rate(240), 240);
    }

    #[test]
    fn every_game_records_against_the_main_display() {
        use crate::ipc::Display;
        let display = |name: &str, width, height, primary| Display {
            name: name.into(),
            width,
            height,
            primary,
            ..Display::default()
        };
        let two = [
            display("2", 1920, 1080, false),
            display("1", 2560, 1440, true),
        ];
        assert_eq!(canvas(&two), Some((2560, 1440)));
        assert_eq!(canvas(&two[..1]), Some((1920, 1080)), "else the first");
        assert_eq!(canvas(&[]), None);
        assert_eq!(canvas(&[display("0", 0, 0, true)]), None);
    }

    /// without a display, the frame the buffer holds stands in, so a
    /// window a pixel shorter than when capture started never starts it over.
    #[test]
    fn without_a_display_the_buffer_s_frame_stands_in() {
        let (qhd, flapped) = ((2560, 1440), (2560, 1439));
        assert_eq!(recording_canvas(Some(qhd), Some((64, 48)), flapped), qhd);
        assert_eq!(recording_canvas(None, Some(qhd), flapped), qhd);
        assert_eq!(recording_canvas(None, None, flapped), flapped);
        // Resolved against the frame it made, an output makes that frame again.
        let held = Output::default()
            .with_defaults(1080, 60)
            .resolve(recording_canvas(None, None, (2546, 1433)), 60);
        let again = Output::default()
            .with_defaults(1080, 60)
            .resolve(recording_canvas(None, Some((held.0, held.1)), flapped), 60);
        assert_eq!(held, again);
    }

    #[test]
    fn a_rate_is_the_buffer_s_else_as_asked_up_to_the_display_s() {
        assert_eq!(recording_rate(120, Some(144), None), 120);
        assert_eq!(recording_rate(120, Some(60), None), 60);
        assert_eq!(recording_rate(120, None, None), 120);
        // A display at 59.94 or 119.88 Hz shows 60 or 120.
        assert_eq!(recording_rate(60, Some(59), None), 60);
        assert_eq!(recording_rate(120, Some(119), None), 120);
        assert_eq!(recording_rate(60, Some(58), None), 58);
        // The buffer goes on, on a slower display and on a faster one.
        assert_eq!(recording_rate(120, Some(60), Some(120)), 120);
        assert_eq!(recording_rate(120, Some(144), Some(60)), 60);
    }

    #[test]
    fn output_resolves_against_the_display() {
        let display = (2560, 1440);
        assert_eq!(Output::default().resolve(display, 60), (2560, 1440, 60));
        let half = Output {
            width: 1280,
            ..Output::default()
        };
        assert_eq!(half.resolve(display, 60), (1280, 720, 60));
        let odd = Output {
            width: 1279,
            height: 99_999,
            fps: 144,
        };
        assert_eq!(odd.resolve(display, 60), (1278, MAX_SIDE, 144));
        assert_eq!(
            Output::default().resolve((1, 1), 0),
            (MIN_SIDE, MIN_SIDE, FPS.0)
        );
    }
}
