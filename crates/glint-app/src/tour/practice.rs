//! The Glint the guide is tried in: the app itself, as large as the window and set as
//! the user has it, over a made-up library and a made-up game. What it asks for is
//! answered here, from nothing but code, so nothing done in it reaches the recorder, a
//! file or the clipboard: only its cues leave it, and what it asks of its window. Pure.

use std::collections::VecDeque;
use std::path::PathBuf;

use glint_core::clock::Timestamp;
use glint_core::config::{AppTrack, Audio, Config, Library, Overlay, TrackRole, Webcam};
use glint_core::events::OverlayEvent;
use glint_core::ipc::{
    BufferStatus, ExportState, ExportStatus, Request, SourceLevel, Status, Target as Game_,
};
use glint_core::library::{Entry, Index, Track};
use glint_core::mixer::Level;
use glint_core::peaks::Peaks;
use glint_core::profiles::Profiles;
use glint_core::tokens::{Theme, Tokens};
use glint_overlay::board::Board;
use glint_ui::scene::Picture;
use glint_ui::world::{self, Game};

use super::steps::Setting;
use crate::app::{App, Cmd, Key, Mods, Msg, Tab, cue};
use crate::editor::Loaded;
use crate::view::{Layout, Target};

/// Where its clips would be.
const ROOT: &str = r"C:\Videos\Glint";
/// Its days: today and the day before.
const TODAY: (&str, &str) = ("2026-01-02", "2026-01-01");
/// A clip's thumbnail, the player's picture and Studio's, lines high.
const THUMB: u32 = 216;
const PLAYER: u32 = 540;
/// The game on the stage, and the past seconds kept from it.
const STAGE: u32 = 432;
const PAST: u32 = 108;
/// How many past seconds show.
pub const KEPT: usize = 9;
/// How far apart they are, seconds.
pub const APART: f64 = 1.0;
/// Where the game stands, seconds, with reduced motion.
const STILL: f64 = 1.4;
/// Moments along a clip its card shows under the hand.
const MOMENTS: u64 = 24;
/// Pictures drawn a frame, so the window never waits for them.
const DRAWN: usize = 2;
/// Studio's sounds, measured this often, seconds.
const MEASURED: f64 = 1.0 / 15.0;

/// One of its clips: the game, when in it, seconds, its day and time, its length,
/// seconds, and its name.
struct Shot(Game, f64, &'static str, u64, &'static str);

impl Shot {
    /// How long its clip is, seconds, where the save keys keep `caught` of them.
    fn length(&self, caught: u64) -> u64 {
        if self.3 == 0 { caught } else { self.3 }
    }
}

/// Newest first. The first is caught in the guide itself: it is as long as the save
/// keys make it.
const SHOTS: [Shot; 9] = [
    Shot(Game::Skylark, 1.4, "2026-01-02T20:41:12", 0, ""),
    Shot(
        Game::Skylark,
        21.7,
        "2026-01-02T20:12:30",
        24,
        "Threaded it",
    ),
    Shot(Game::Emberline, 2.5, "2026-01-02T19:36:57", 40, ""),
    Shot(
        Game::Deepglass,
        9.7,
        "2026-01-02T19:02:03",
        30,
        "One more ring",
    ),
    Shot(Game::Emberline, 26.5, "2026-01-01T22:40:50", 30, ""),
    Shot(Game::Skylark, 40.9, "2026-01-01T22:06:36", 60, "Clean run"),
    Shot(Game::Deepglass, 31.3, "2026-01-01T21:48:31", 45, ""),
    Shot(Game::Emberline, 48.1, "2026-01-01T21:14:09", 30, "So close"),
    Shot(Game::Deepglass, 52.9, "2026-01-01T20:31:12", 30, ""),
];

fn shot_id(shot: &Shot) -> String {
    let when = shot.2.replace('T', "_").replace(':', "-");
    format!("Clips/{}/{when}.mp4", shot.0.name())
}

/// The shot whose clip `id` is.
fn shot(id: &str) -> Option<&'static Shot> {
    SHOTS.iter().find(|s| shot_id(s) == id)
}

/// The clips from the `from`th on, as the service lists them; the one caught is
/// `caught` seconds long.
fn shelf(from: usize, caught: u64) -> Index {
    let mut index = Index::new(ROOT);
    for (i, s) in SHOTS.iter().enumerate().skip(from) {
        let track = |role, name: &str| Track {
            role,
            name: name.into(),
            derived: false,
        };
        let id = shot_id(s);
        index.entries.push(Entry {
            thumbnail: Some(format!("{id}.thumb.png")),
            id,
            game: s.0.name().into(),
            exe: format!("{}.exe", s.0.name()),
            started_unix_ms: 1_767_386_472_000 - i as i64 * 2_400_000,
            started_local: s.2.into(),
            duration_ms: s.length(caught) * 1000,
            width: 2560,
            height: 1440,
            fps: 60,
            tracks: vec![
                track(TrackRole::Game, s.0.name()),
                track(TrackRole::Mic, "Microphone"),
                track(TrackRole::App, "Discord"),
            ],
            favorite: i == 5,
            title: s.4.into(),
            ..Entry::default()
        });
    }
    index.sort();
    index
}

/// A clip's waveform: the game rings with its rings, a voice answers, a friend's too.
fn peaks(shot: &Shot, length: u64) -> Peaks {
    let buckets = length * 40;
    let track = |loud: &dyn Fn(f64) -> f64| -> Vec<u16> {
        (0..buckets)
            .map(|b| {
                let t = b as f64 / 40.0;
                let grain = 0.55 + 0.45 * (t * 61.0).sin() * (t * 23.0).cos();
                (loud(t) * grain * 52_000.0).clamp(0.0, 65_535.0) as u16
            })
            .collect()
    };
    let talks = |t: f64, every: f64, at: f64| {
        let since = (t + at).rem_euclid(every);
        if since < every * 0.35 {
            0.5 * (since * 9.0).sin().abs() + 0.08
        } else {
            0.0
        }
    };
    Peaks {
        bucket_frames: 1200,
        rate: 48_000,
        tracks: vec![
            (TrackRole::Game, track(&|t| world::loudness(shot.1 + t))),
            (TrackRole::Mic, track(&|t| talks(t, 7.0, 4.0))),
            (TrackRole::App, track(&|t| talks(t, 9.5, 1.0))),
        ],
    }
}

/// A picture to draw when there is time for it.
#[derive(Clone, Debug)]
enum Work {
    /// A card's thumbnail, by its key.
    Thumb(String),
    /// The clip's picture at a moment of it, microseconds, for its card.
    Moment(String, u64),
    /// The same, for the editor's strip.
    Film(PathBuf, u64),
}

/// The copy.
#[derive(Clone, Debug)]
pub struct Practice {
    /// The app itself.
    pub app: App,
    /// Its window, px.
    pub size: (f64, f64),
    /// What it asked of the window: to be moved, sized or closed.
    pub window: Vec<Cmd>,
    /// Its window's close button is what is tried: it is closed here alone.
    pub closes: bool,
    /// The files a drag took out of it, until they are let go.
    pub carried: Vec<PathBuf>,
    /// The game being played, as it shows now.
    pub game: Option<Picture>,
    /// The seconds kept from it, by which second each is of, oldest first.
    pub past: VecDeque<(i64, Picture)>,
    /// The overlay over it.
    pub board: Board,
    /// When the save keys were last pressed over it.
    pub caught: Option<Timestamp>,
    /// The clip caught is written, and told of.
    written: bool,
    /// When a clip was let go over the chat.
    pub sent: Option<Timestamp>,
    /// An export has been made.
    pub exported: bool,
    /// When its window was closed.
    pub closed: Option<Timestamp>,
    /// How far along a card the hand has been since the step began: least and most.
    swept: Option<(f64, f64)>,
    work: VecDeque<Work>,
    /// The clip being exported, and since when.
    export: Option<(String, Timestamp)>,
    job: u64,
    began: Timestamp,
    measured: Timestamp,
}

impl Practice {
    /// It, looking and answering its keys as `host` does, at `now`.
    pub fn new(host: &App, size: (f64, f64), now: Timestamp) -> Self {
        let mut status = Status {
            target: Some(Game_ {
                name: Game::Skylark.name().into(),
                exe: format!("{}.exe", Game::Skylark.name()),
                pid: 1,
            }),
            buffer: BufferStatus {
                span_ms: 120_000,
                bytes: 0,
                gops: 120,
                max_seconds: 120,
                max_mb: 1024,
            },
            clips_root: ROOT.into(),
            ..Status::default()
        };
        // What this PC has, for the settings' pages.
        if let Some(own) = &host.status {
            status.version.clone_from(&own.version);
            status.encoders.clone_from(&own.encoders);
            status.inputs.clone_from(&own.inputs);
            status.displays.clone_from(&own.displays);
        }
        let mut app = App::new(Some(status), Some(Profiles::default()), false, now);
        // Set as the user has it, but for what the made-up clips and scene need.
        app.config = Config {
            audio: Audio::default(),
            webcam: Webcam::default(),
            library: Library::default(),
            ..host.config.clone()
        };
        app.system.startup = host.system.startup;
        app.config.webcam.enabled = true;
        app.config.audio.apps.push(AppTrack {
            exe: "Discord.exe".into(),
            ..AppTrack::default()
        });
        app.config.window.hidden.clear();
        (app.connected, app.focused, app.reduced) = (true, true, host.reduced);
        (app.tab, app.theme, app.faces) = (Tab::Clips, Theme::Dark, host.faces.clone());
        app.clips.index = shelf(1, 0);
        app.clips.fresh = true;
        app.clips.today = (TODAY.0.into(), TODAY.1.into());
        Self {
            app,
            size,
            window: Vec::new(),
            closes: false,
            carried: Vec::new(),
            game: None,
            past: VecDeque::new(),
            board: Board::new(),
            caught: None,
            written: false,
            sent: None,
            exported: false,
            closed: None,
            swept: None,
            work: VecDeque::new(),
            export: None,
            job: 0,
            began: now,
            measured: Timestamp::ZERO,
        }
    }

    /// Its window, laid out as it stands.
    pub fn layout(&self, tokens: &Tokens) -> Layout {
        Layout::new(&self.app, self.size, tokens)
    }

    /// The save keys, pressed over the game.
    pub fn press(&mut self, now: Timestamp, tokens: &Tokens) -> Vec<&'static str> {
        (self.caught, self.written) = (Some(now), false);
        let event = OverlayEvent::SavePressed {
            requested_ms: 30_000,
            held_ms: 120_000,
        };
        let (settings, reduced) = (Overlay::default(), self.app.reduced);
        self.board
            .push(event, None, now, tokens, &settings, reduced);
        vec![cue::PRESS]
    }

    /// The clip caught is written a moment after the keys, and the overlay says so.
    fn write(&mut self, now: Timestamp, tokens: &Tokens) -> Vec<&'static str> {
        let after = tokens.beats(tokens.tour.written_beats);
        let due = |at: Timestamp| now.saturating_since(at) >= after;
        if self.written || !self.caught.is_some_and(due) {
            return Vec::new();
        }
        self.written = true;
        let length = self.app.config.save.seconds.saturating_mul(1000);
        let event = OverlayEvent::Saved {
            duration_ms: length.into(),
            requested_ms: length.into(),
            thumbnail: String::new(),
            clip: String::new(),
            game: Game::Skylark.name().into(),
        };
        let (settings, reduced) = (Overlay::default(), self.app.reduced);
        let picture = Some(world::frame(SHOTS[0].0, SHOTS[0].1, THUMB));
        self.board
            .push(event, picture, now, tokens, &settings, reduced);
        vec![cue::SAVED]
    }

    /// How long the clip caught in the guide is, seconds.
    fn caught_length(&self) -> u64 {
        self.app.config.save.seconds.into()
    }

    /// Whether the clip caught in the guide is in its library.
    fn holds_catch(&self) -> bool {
        self.app.clips.index.entries.len() == SHOTS.len()
    }

    /// Forgets what the step before asked of it.
    pub fn begin(&mut self) {
        (self.sent, self.exported, self.swept) = (None, false, None);
        self.carried.clear();
        self.app.full = None;
    }

    /// Whether the hand has been most of the way along a card since the step began.
    pub fn swept(&self) -> bool {
        self.swept.is_some_and(|(a, b)| b - a > 0.55)
    }

    /// Whether words are being typed in it, or a hotkey pressed, so every key is its own.
    pub fn writing(&self) -> bool {
        let a = &self.app;
        a.typing.is_some()
            || a.words.is_some()
            || a.scene_name.is_some()
            || a.system.binding.is_some()
            || a.palette.open
            || a.clips.field.is_some()
            || a.editor.as_ref().is_some_and(|e| e.drafting.is_some())
    }

    /// Whether something is open over its page, or its clip fills the window.
    pub fn covered(&self) -> bool {
        let a = &self.app;
        let panel = a.editor.as_ref().is_some_and(|e| e.panel);
        let over = a.menu.is_some() || a.popover.is_some() || a.context.is_some();
        let island = a.island.open || a.arranger.open;
        self.writing() || panel || over || island || a.full.is_some()
    }

    /// Goes to where a step is tried, whatever it was left at.
    pub fn go(&mut self, to: Setting, now: Timestamp, tokens: &Tokens) {
        if to.in_app() {
            self.closed = None;
            if !self.holds_catch() {
                let shelf = shelf(0, self.caught_length());
                self.tell(Msg::Library(Box::new(shelf)), now, tokens);
            }
        }
        let escape = Msg::Key(Key::Escape, Mods::default());
        let keeps = to == Setting::Panel;
        for _ in 0..8 {
            if keeps || !self.covered() {
                break;
            }
            self.tell(escape.clone(), now, tokens);
        }
        (self.app.popover, self.app.full) = (None, None);
        match to {
            Setting::Game | Setting::Keys => {}
            Setting::Clips | Setting::End => {
                self.show(Tab::Clips, now, tokens);
                if self.app.clips.opened.is_some() {
                    self.click(Target::PlayerClose, now, tokens);
                }
                if !self.app.clips.query.text.is_empty() {
                    self.app.clips.query.text.clear();
                }
                self.app.clips.picked.clear();
                self.app.clips.scroll = 0.0;
                if to == Setting::End {
                    let index = &self.app.clips.index.entries;
                    let all = index.iter().filter_map(|e| e.thumbnail.clone());
                    let held =
                        |key: &String| matches!(self.app.clips.thumbs.get(key), Some(Some(_)));
                    let left: Vec<Work> = all.filter(|k| !held(k)).map(Work::Thumb).collect();
                    self.work.extend(left);
                }
            }
            Setting::Editor | Setting::Panel => {
                self.show(Tab::Clips, now, tokens);
                if self.app.clips.opened.is_none() {
                    self.app.clips.scroll = 0.0;
                    self.click(Target::Card(0), now, tokens);
                }
                let open = self.app.editor.as_ref().is_some_and(|e| e.panel);
                if keeps && !open {
                    self.click(Target::ExportPanel, now, tokens);
                }
            }
            Setting::Studio => self.show(Tab::Studio, now, tokens),
            Setting::System => self.show(Tab::System, now, tokens),
        }
    }

    fn show(&mut self, tab: Tab, now: Timestamp, tokens: &Tokens) {
        if self.app.tab != tab {
            self.tell(Msg::Show(tab), now, tokens);
        }
    }

    /// A press on a control of its own, unheard.
    fn click(&mut self, target: Target, now: Timestamp, tokens: &Tokens) {
        let layout = self.layout(tokens);
        let found = layout.regions().iter().rev().find(|(_, t)| *t == target);
        let Some((x, y)) = found.map(|(r, _)| r.center()) else {
            return;
        };
        for msg in [
            Msg::Pointer(x, y),
            Msg::Press,
            Msg::Release,
            Msg::PointerLeft,
        ] {
            self.tell(msg, now, tokens);
        }
    }

    /// Tells it something, and answers what it asks for. What is left is what it plays.
    pub fn tell(&mut self, msg: Msg, now: Timestamp, tokens: &Tokens) -> Vec<&'static str> {
        let layout = self.layout(tokens);
        if let Msg::Pointer(x, y) = msg
            && let Some(r) = layout.region_at(x, y)
            && matches!(layout.hit(x, y), Target::Card(_))
        {
            let u = (x - r.x) / r.w.max(1.0);
            let (a, b) = self.swept.unwrap_or((u, u));
            self.swept = Some((a.min(u), b.max(u)));
        }
        let asked = self.app.update(msg, now, &layout, tokens);
        self.answer(asked, now, tokens)
    }

    /// Once a frame: its pictures are drawn and its clock runs on.
    pub fn frame(&mut self, at: Setting, now: Timestamp, tokens: &Tokens) -> Vec<&'static str> {
        if matches!(at, Setting::Game | Setting::Keys) {
            self.play(now, tokens);
            self.board.prune(now, tokens);
            return self.write(now, tokens);
        }
        let mut asked = self.app.frame(now, tokens);
        asked.extend(self.app.wants(&self.layout(tokens)));
        let mut cues = self.answer(asked, now, tokens);
        for work in (0..DRAWN)
            .map_while(|_| self.work.pop_front())
            .collect::<Vec<_>>()
        {
            if let Some(msg) = drawn(work) {
                cues.extend(self.tell(msg, now, tokens));
            }
        }
        cues.extend(self.exporting(now, tokens));
        self.see(now);
        cues.extend(self.hear(now, tokens));
        cues
    }

    /// Whether it has pictures left to draw, or an export under way.
    pub fn busy(&self) -> bool {
        !self.work.is_empty() || self.export.is_some()
    }

    /// Whether the game goes on at `now`: with reduced motion it stands still, once its
    /// last seconds show.
    pub fn plays(&self, now: Timestamp, tokens: &Tokens) -> bool {
        !self.app.reduced || self.past.len() < KEPT || !self.board.idle(now, tokens)
    }

    /// Seconds the game has been played by `now`.
    pub fn played(&self, now: Timestamp) -> f64 {
        if self.app.reduced {
            STILL
        } else {
            now.saturating_since(self.began).as_secs_f64()
        }
    }

    /// The game plays on, and its last seconds are kept; the keys hold them still.
    fn play(&mut self, now: Timestamp, tokens: &Tokens) {
        let t = self.played(now);
        let game = Game::Skylark;
        if self.game.as_ref().map(|p| p.key) != Some(world::key(game, t, STAGE)) {
            self.game = Some(world::frame(game, t, STAGE));
        }
        let last = (t / APART).floor() as i64;
        let held = tokens.beats(tokens.tour.held_beats);
        if (self.caught).is_some_and(|at| now.saturating_since(at) < held) {
            return;
        }
        let from = last - KEPT as i64;
        self.past.retain(|(s, _)| *s >= from);
        // One a frame, so the window never waits for them.
        let next = self.past.back().map_or(from, |(s, _)| s + 1).max(from);
        if next <= last {
            // Before it began, it had been played a while already.
            let at = (next as f64 * APART).rem_euclid(world::RING * 40.0);
            self.past.push_back((next, world::frame(game, at, PAST)));
        }
    }

    /// What its player and its Studio show now.
    fn see(&mut self, now: Timestamp) {
        let opened = self.app.clips.opened.as_ref();
        let playing = opened.and_then(|o| shot(&o.id));
        if let Some(shot) = playing {
            let t = shot.1 + self.app.source_position(now).as_secs_f64();
            let held = self.app.player_frame.as_ref().map(|p| p.key);
            if held != Some(world::key(shot.0, t, PLAYER)) {
                self.app.player_frame = Some(world::frame(shot.0, t, PLAYER));
            }
        }
        if self.app.tab == Tab::Studio {
            // Every other frame of it: it is a preview.
            let t = (self.played(now) * world::FPS / 2.0).floor() * 2.0 / world::FPS;
            let held = self.app.game_frame.as_ref().map(|p| p.key);
            if held != Some(world::key(Game::Skylark, t, PLAYER)) {
                self.app.game_frame = Some(world::frame(Game::Skylark, t, PLAYER));
                self.app.webcam_frame = Some(world::player(t));
            }
        }
    }

    /// Its Studio's sounds, as loud as they are now.
    fn hear(&mut self, now: Timestamp, tokens: &Tokens) -> Vec<&'static str> {
        let due = now.saturating_since(self.measured).as_secs_f64() >= MEASURED;
        if self.app.tab != Tab::Studio || !due {
            return Vec::new();
        }
        self.measured = now;
        let t = self.played(now);
        let level = |source: &str, loud: f64| SourceLevel {
            source: source.into(),
            level: Level {
                peak: [loud as f32; 2],
                rms: [loud as f32 * 0.4; 2],
            },
        };
        let voice = |pace: f64| (0.32 * (t * pace).sin() * (t * 7.3).cos()).max(0.0);
        let levels = vec![
            level("game", 0.7 * world::loudness(t)),
            level("mic", voice(1.3)),
            level("discord.exe", voice(0.9)),
        ];
        self.tell(Msg::Levels(levels), now, tokens)
    }

    /// The export under way, told as the service tells it.
    fn exporting(&mut self, now: Timestamp, tokens: &Tokens) -> Vec<&'static str> {
        let Some((clip, since)) = self.export.clone() else {
            return Vec::new();
        };
        let length = tokens.beats(tokens.tour.export_beats).as_secs_f64();
        let share = now.saturating_since(since).as_secs_f64() / length.max(1e-6);
        let state = if share < 1.0 {
            ExportState::Running(share as f32)
        } else {
            (self.export, self.exported) = (None, true);
            let out = clip.replace("Clips/", "Exports/");
            ExportState::Done(out.replace(".mp4", "-discord.mp4"))
        };
        let mut status = self.app.status.clone().unwrap_or_default();
        status.export = Some(ExportStatus {
            job: self.job,
            clip,
            state,
            preset: "Discord".into(),
            attempt: 1,
        });
        self.tell(Msg::Status(Box::new(status)), now, tokens)
    }

    /// Answers what the copy asked for. Its cues are all that is passed on.
    fn answer(&mut self, asked: Vec<Cmd>, now: Timestamp, tokens: &Tokens) -> Vec<&'static str> {
        let mut cues = Vec::new();
        for cmd in asked {
            let msg = match cmd {
                Cmd::Cue(name) => {
                    cues.push(name);
                    continue;
                }
                Cmd::LoadThumb { key, .. } => {
                    self.work.push_front(Work::Thumb(key));
                    continue;
                }
                Cmd::LoadMoments { id, .. } => {
                    let caught = self.caught_length();
                    let length = shot(&id).map_or(0, |s| s.length(caught) * 1_000_000);
                    let at = (0..MOMENTS).map(|k| k * length / MOMENTS);
                    self.work.extend(at.map(|at| Work::Moment(id.clone(), at)));
                    continue;
                }
                Cmd::LoadFilm { video } => {
                    let caught = self.caught_length();
                    let length = shot_of(&video).map_or(0, |s| s.length(caught));
                    let at = (0..length).step_by(2).map(|s| s * 1_000_000);
                    self.work.extend(at.map(|at| Work::Film(video.clone(), at)));
                    continue;
                }
                Cmd::DragFiles(paths) => {
                    self.carried = paths;
                    continue;
                }
                Cmd::Close if self.closes => {
                    self.closed = Some(now);
                    continue;
                }
                Cmd::Close | Cmd::DragWindow | Cmd::Minimize | Cmd::Maximize => {
                    self.window.push(cmd);
                    continue;
                }
                Cmd::Ask(Request::Share { id, .. } | Request::Export { id, .. }) => {
                    self.job += 1;
                    self.export = Some((id, now));
                    continue;
                }
                Cmd::LoadEditor { id, .. } => Msg::EditorLoaded(Box::new(Loaded {
                    edits: Ok(None),
                    peaks: shot(&id).map(|s| peaks(s, s.length(self.caught_length()))),
                    webcam: None,
                    measured: None,
                    id,
                })),
                Cmd::CopyFiles(paths) => Msg::Copied(paths, true),
                Cmd::LoadPresets => Msg::Presets(Box::default()),
                // What would be written is already as it is shown.
                _ => continue,
            };
            cues.extend(self.tell(msg, now, tokens));
        }
        cues
    }
}

/// The shot whose clip is the file `video`.
fn shot_of(video: &std::path::Path) -> Option<&'static Shot> {
    let id = video.strip_prefix(ROOT).ok()?;
    shot(&id.to_string_lossy().replace('\\', "/"))
}

/// A picture asked for, drawn.
fn drawn(work: Work) -> Option<Msg> {
    let at = |s: &Shot, us: u64| world::frame(s.0, s.1 + us as f64 / 1e6, THUMB);
    Some(match work {
        Work::Thumb(key) => {
            let picture = shot(key.trim_end_matches(".thumb.png")).map(|s| at(s, 0));
            Msg::Thumb(key, picture)
        }
        Work::Moment(id, us) => {
            let picture = at(shot(&id)?, us);
            Msg::Moment(id, us, picture)
        }
        Work::Film(video, us) => {
            let picture = at(shot_of(&video)?, us);
            Msg::Film(video, us, picture, (0.0, 0.0))
        }
    })
}
