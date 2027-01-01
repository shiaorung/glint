//! Screen goldens: each screen is drawn headlessly on the CPU, with
//! the embedded face, and compared with `design/screens/<name>.png`. An unintended
//! change fails here. An intended one: run with `GLINT_BLESS_SCREENS=1`, look at the
//! new PNG, commit it.
#![expect(
    clippy::too_many_lines,
    reason = "the screens are listed in one long table, read top to bottom"
)]

use std::path::PathBuf;
use std::sync::Arc;

use glint_app::app::offer::Update;
use glint_app::app::{App, Cmd, FirstRun, Msg, Tab};
use glint_app::field::{Field, Menu, Typing};
use glint_app::system::Page;
use glint_app::view::{Layout, Target as Control, view};
use glint_core::clock::Timestamp;
use glint_core::config::{Arrangement, EncoderChoice, Panel};
use glint_core::ipc::{BufferStatus, EncoderOffer, HotkeyAction, HotkeyStatus, Status, Target};
use glint_core::media::Codec;
use glint_core::profiles::Profiles;
use glint_core::tokens::{Theme, Tokens};
use glint_ui::scene::{Item, Picture, Rect};
use glint_ui::sheet::raster::draw_scene_with_text;
use glint_ui::strings as s;
use glint_ui::text::Fonts;
use tiny_skia::{Pixmap, Transform};

const SIZE: (u32, u32) = (1344, 840);
/// The smallest window the app allows (`layout.window_min`).
const SMALL: (u32, u32) = (960, 600);
const CHANNEL_TOLERANCE: u8 = 2;
const PIXEL_SHARE: f64 = 0.001;

fn golden_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../design/screens")
}

/// A game frame stand-in: a dusk gradient with a bright horizon band.
fn game_frame() -> Picture {
    let (w, h) = (320u32, 180u32);
    let mut bgra = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let t = y as f32 / h as f32;
            let band = if (y as i32 - 120).abs() < 6 {
                90.0
            } else {
                0.0
            };
            let r = (40.0 + 120.0 * t + band).min(255.0) as u8;
            let g = (30.0 + 60.0 * t + band * 0.6) as u8;
            let b = (90.0 - 40.0 * t + (x % 64) as f32 * 0.2) as u8;
            bgra.extend_from_slice(&[b, g, r, 255]);
        }
    }
    Picture {
        key: 1,
        width: w,
        height: h,
        bgra: Arc::from(bgra),
    }
}

/// A thumbnail stand-in: a gradient of its own hue, so cards tell apart.
fn thumb(hue: u8) -> Picture {
    thumb_of(hue, 160, 90)
}

fn thumb_of(hue: u8, w: u32, h: u32) -> Picture {
    let mut bgra = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let t = y as f32 / h as f32;
            let r = (hue as f32 * 0.8 + 60.0 * t) as u8;
            let g = (50.0 + 80.0 * (1.0 - t) + (x % 40) as f32) as u8;
            let b = 255 - hue / 2;
            bgra.extend_from_slice(&[b, g, r, 255]);
        }
    }
    Picture {
        key: 100 + u64::from(hue) + u64::from(w * h) * 1000,
        width: w,
        height: h,
        bgra: Arc::from(bgra),
    }
}

/// A game icon stand-in, as big as the app keeps them: a rounded square,
/// warm to deep, with a pale diamond, premultiplied BGRA, its edge smoothed.
fn game_icon() -> Picture {
    let n = 64u32;
    let mut bgra = Vec::with_capacity((n * n * 4) as usize);
    for y in 0..n {
        for x in 0..n {
            let (px, py) = (x as f32 + 0.5 - 32.0, y as f32 + 0.5 - 32.0);
            // Outside a rounded square of half-side 30 and radius 12, by this much.
            let (qx, qy) = (px.abs() - 18.0, py.abs() - 18.0);
            let outside = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - 12.0;
            let a = (0.5 - outside).clamp(0.0, 1.0);
            let t = (x + y) as f32 / (2 * n) as f32;
            let [r, g, b] = if px.abs() + py.abs() < 14.0 {
                [250.0, 236.0, 222.0]
            } else {
                [232.0 - 90.0 * t, 72.0 - 30.0 * t, 74.0 - 15.0 * t]
            };
            bgra.extend_from_slice(&[
                (b * a) as u8,
                (g * a) as u8,
                (r * a) as u8,
                (255.0 * a) as u8,
            ]);
        }
    }
    Picture {
        key: 9_001,
        width: n,
        height: n,
        bgra: Arc::from(bgra),
    }
}

/// A library: two games over three days, with stars, a title, tags and tracks.
fn library(app: &mut App) {
    use glint_core::config::TrackRole;
    use glint_core::library::{Entry, Index, Track};
    let track = |role, name: &str| Track {
        role,
        name: name.into(),
        derived: false,
    };
    let mut index = Index::new("C:/Users/me/Videos/Glint");
    let days = [
        "2026-12-06",
        "2026-12-06",
        "2026-12-06",
        "2026-12-05",
        "2026-12-05",
        "2026-12-01",
    ];
    for (i, day) in days.iter().enumerate() {
        let game = if i == 4 { "Halo Infinite" } else { "Roblox" };
        let id = format!("Clips/{game}/{day}_1{i}-00-00.mp4");
        let mut tracks = vec![track(TrackRole::Game, game)];
        if i % 2 == 0 {
            // A device's own long name: it must give way to its buttons.
            tracks.push(track(
                TrackRole::Mic,
                "Microphone (Realtek High Definition Audio)",
            ));
        }
        if i == 0 {
            tracks.push(track(TrackRole::App, "Discord"));
        }
        index.entries.push(Entry {
            id: id.clone(),
            game: game.into(),
            started_unix_ms: 1_796_000_000_000 - i as i64 * 3_600_000,
            started_local: format!("{day}T1{i}:00:00"),
            duration_ms: 30_000 + i as u64 * 7_000,
            width: 2560,
            height: 1440,
            fps: 60,
            tracks,
            webcam: i == 1,
            thumbnail: Some(format!("{id}.thumb.png")),
            favorite: i == 1 || i == 4,
            title: if i == 1 {
                "The clutch".into()
            } else {
                String::new()
            },
            tags: if i == 1 {
                vec!["ranked".into(), "win".into()]
            } else {
                Vec::new()
            },
            markers: if i == 1 {
                vec![8_000, 21_000]
            } else {
                Vec::new()
            },
            ..Entry::default()
        });
    }
    index.sort();
    for (i, e) in index.entries.iter().enumerate() {
        let path = e.thumbnail.clone().expect("thumbnail");
        app.clips.thumbs.insert(path, Some(thumb(40 * i as u8)));
    }
    app.clips.index = index;
    app.clips.fresh = true;
    app.clips.today = ("2026-12-06".into(), "2026-12-05".into());
}

/// The editor as the app has it once a clip's companions are read: waveform peaks
/// that rise and fall per track, and a filmstrip picture a second.
fn editor_for(app: &mut App, entry: &glint_core::library::Entry) {
    let mut e = glint_app::editor::Editor::new(entry);
    e.loaded = true;
    let buckets = entry.duration_ms / 100;
    e.peaks = Some(glint_core::peaks::Peaks {
        bucket_frames: 4800,
        rate: 48_000,
        tracks: entry
            .tracks
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let peaks = (0..buckets)
                    .map(|k| {
                        let beat = (k * 7 + i as u64 * 13) % 40;
                        let swell = (k / 25 + i as u64) % 4 + 1;
                        (beat * swell * 400).min(60_000) as u16
                    })
                    .collect();
                (t.role, peaks)
            })
            .collect(),
    });
    e.film = (0..entry.duration_ms / 1000)
        .map(|second| (second * 1_000_000, thumb((second * 23 % 200) as u8 + 30)))
        .collect();
    app.playback = glint_player::Playback::new(e.duration(), entry.tracks.len());
    app.editor = Some(e);
}

/// A clip open in the editor: the one with the most tracks, the playhead at 12 s.
fn editing(app: &mut App) -> glint_core::library::Entry {
    app.tab = Tab::Clips;
    library(app);
    let entry = app
        .clips
        .index
        .entries
        .iter()
        .max_by_key(|e| e.tracks.len())
        .cloned()
        .expect("entries");
    app.clips.open(
        &entry.id,
        glint_ui::scene::Rect::new(0.0, 0.0, 10.0, 10.0),
        true,
        Timestamp::ZERO,
    );
    editor_for(app, &entry);
    entry
}

fn status() -> Status {
    Status {
        target: Some(Target {
            name: "Roblox".into(),
            exe: "RobloxPlayerBeta.exe".into(),
            pid: 1,
        }),
        buffer: BufferStatus {
            span_ms: 74_000,
            bytes: 0,
            gops: 74,
            max_seconds: 120,
            max_mb: 1024,
        },
        hotkeys: vec![HotkeyStatus {
            action: HotkeyAction::Save,
            combo: "Alt+F10".into(),
            registered: true,
        }],
        clips_root: r"C:\Users\me\Videos\Glint".into(),
        // A laptop's: its two GPUs' encoders, the processor, and an x264 installed
        // by hand.
        encoders: vec![
            EncoderOffer {
                choice: EncoderChoice::Nvidia,
                codecs: vec![Codec::H264, Codec::Hevc, Codec::Av1],
            },
            EncoderOffer {
                choice: EncoderChoice::Intel,
                codecs: vec![Codec::H264, Codec::Hevc],
            },
            EncoderOffer {
                choice: EncoderChoice::Software,
                codecs: vec![Codec::H264],
            },
            EncoderOffer {
                choice: EncoderChoice::X264,
                codecs: vec![Codec::H264],
            },
        ],
        ..Status::default()
    }
}

/// The welcome at `step`, on a PC with a card that encodes and `memory_gb`.
fn welcome(step: FirstRun, memory_gb: u32) -> App {
    let mut a = app(true);
    let (tokens, size) = (Tokens::builtin(), (f64::from(SIZE.0), f64::from(SIZE.1)));
    let mut tell = |msg| {
        let layout = Layout::new(&a, size, &tokens);
        a.update(msg, Timestamp::ZERO, &layout, &tokens);
    };
    let mut said = status();
    said.displays = vec![glint_core::ipc::Display {
        width: 2560,
        height: 1440,
        primary: true,
        ..glint_core::ipc::Display::default()
    }];
    tell(Msg::Status(Box::new(said)));
    tell(Msg::Pc(glint_app::advice::Pc {
        graphics: "AMD Radeon RX 9070 XT".into(),
        processor: "AMD Ryzen 7 9800X3D 8-Core Processor".into(),
        memory_gb,
    }));
    // Past the opening and every question, where the step is after them.
    let questions = glint_app::advice::Question::ALL.len();
    let past = match step {
        FirstRun::Hello => 0,
        FirstRun::Ask => 1,
        FirstRun::Advice
        | FirstRun::Hotkey
        | FirstRun::Folder
        | FirstRun::Startup
        | FirstRun::Guide => 1 + questions,
    };
    for _ in 0..past {
        let next = Msg::Key(glint_app::app::Key::Enter, glint_app::app::Mods::default());
        tell(next);
    }
    a.first_run = Some(step);
    a.step_at = Timestamp::ZERO;
    a.tour.size = size;
    a
}

/// A page of it in a window `size`, once it has settled.
fn settled(a: &App, size: (u32, u32)) -> Shot {
    let mut a = a.clone();
    a.tour.size = (f64::from(size.0), f64::from(size.1));
    a.step_at = Timestamp::from_nanos(LATER.as_nanos() - 5_000_000_000);
    let from = a.step_at;
    played(&mut a, from, &[5000]);
    shot_at(&a, Theme::Dark, size)
}

/// `a` as the window runs it, a frame every 16 ms from `from`, and as it was at each of
/// `at`, milliseconds after.
fn played(a: &mut App, from: Timestamp, at: &[u64]) -> Vec<(App, Timestamp)> {
    let tokens = Tokens::builtin();
    a.focused = true;
    let mut seen = Vec::new();
    for t in 0..=at.last().copied().unwrap_or(0) {
        let now = from + std::time::Duration::from_millis(t);
        if t % 16 == 0 || at.contains(&t) {
            a.frame(now, &tokens);
        }
        if at.contains(&t) {
            // Drawn, so what leaves next goes from where it was.
            let layout = Layout::new(a, a.tour.size, &tokens);
            let mut fonts = Fonts::embedded();
            view(a, &layout, now, &tokens, Theme::Dark, 1.0, &mut fonts);
            seen.push((a.clone(), now));
        }
    }
    seen
}

/// The guide at the step called `title` from `from` on, in a window `size`.
fn guide(title: &str, from: Timestamp, size: (u32, u32)) -> App {
    use glint_app::tour::steps::STEPS;
    let tokens = Tokens::builtin();
    let mut a = welcome(FirstRun::Guide, 32);
    a.tour.size = (f64::from(size.0), f64::from(size.1));
    a.step_at = from;
    a.frame(from, &tokens);
    let at = STEPS.iter().position(|s| s.words == title);
    let walk = a.tour.walk.as_mut().expect("the guide's walk");
    walk.go(at.expect("a step"), from, &tokens);
    a
}

/// One of its screens, once it has settled.
fn guide_shot(title: &str, size: (u32, u32)) -> Shot {
    let from = Timestamp::from_nanos(LATER.as_nanos() - 5_000_000_000);
    settled(&guide(title, from, size), size)
}

/// The welcome's pages: what Glint does, the questions, what is recommended, that as
/// controls with the keyboard on them, nothing to recommend, and the guide. They are
/// dark, whatever the window wears.
fn welcome_screens() -> Vec<(&'static str, Shot)> {
    let mut edited = welcome(FirstRun::Advice, 8);
    // An old PC: the processor encodes, and every setting has a change.
    if let Some(status) = edited.status.as_mut() {
        status
            .encoders
            .retain(|e| e.choice == glint_core::config::EncoderChoice::X264);
    }
    edited.config.encode.codec = glint_core::media::Codec::Hevc;
    edited
        .tour
        .answers
        .choose(glint_app::advice::Question::Moment, 3);
    edited
        .tour
        .answers
        .choose(glint_app::advice::Question::Voice, 1);
    let facts = glint_app::advice::Facts::of(&edited.pc, edited.status.as_ref());
    edited.tour.changes = glint_app::advice::recommend(&edited.config, &facts, edited.tour.answers);
    (edited.tour.editing, edited.tour.keyed) = (true, true);
    let mut suits = welcome(FirstRun::Advice, 32);
    suits.tour.changes.clear();
    let [hello, ask, advice] =
        [FirstRun::Hello, FirstRun::Ask, FirstRun::Advice].map(|step| welcome(step, 32));
    vec![
        ("welcome-hello-dark", settled(&hello, SIZE)),
        ("welcome-ask-dark", settled(&ask, SIZE)),
        ("welcome-advice-dark", settled(&advice, SIZE)),
        ("welcome-edit-dark", settled(&edited, SIZE)),
        ("welcome-suits-dark", settled(&suits, SIZE)),
        ("welcome-press-dark", guide_shot(s::TOUR_PRESS, SIZE)),
        ("welcome-trim-dark", guide_shot(s::TOUR_TRIM, SIZE)),
        ("welcome-play-dark", guide_shot(s::TOUR_END, SIZE)),
        ("small-welcome-hello-dark", settled(&hello, SMALL)),
        ("small-welcome-edit-dark", settled(&edited, SMALL)),
        ("small-welcome-trim-dark", guide_shot(s::TOUR_TRIM, SMALL)),
    ]
}

fn app(first_run: bool) -> App {
    let mut app = App::new(
        Some(status()),
        Some(Profiles::default()),
        first_run,
        Timestamp::ZERO,
    );
    app.connected = true;
    let reference = Msg::Reference("RobloxPlayerBeta.exe".into(), Some(game_frame()));
    let tokens = Tokens::builtin();
    let layout = Layout::new(&app, (1344.0, 840.0), &tokens);
    app.update(reference, Timestamp::ZERO, &layout, &tokens);
    app
}

/// Long after any motion has settled.
const LATER: Timestamp = Timestamp::from_nanos(60_000_000_000);

/// Draws every text the app asks for, as the shell does, with the embedded face.
fn draw_captions(app: &mut App) {
    let tokens = Tokens::builtin();
    let layout = Layout::new(app, (f64::from(SIZE.0), f64::from(SIZE.1)), &tokens);
    let mut fonts = glint_ui::text::Fonts::embedded();
    for cmd in app.wants(&layout) {
        if let Cmd::Caption { key, caption, px } = cmd {
            let picture = fonts
                .caption(&caption, px)
                .map(|drawn| glint_app::app::caption_picture(&key, px, drawn));
            let msg = Msg::Captioned { key, px, picture };
            app.update(msg, Timestamp::from_nanos(0), &layout, &tokens);
        }
    }
}

/// A picture `w` by `h` shading from `top` to `bottom`, BGRA.
fn shaded(w: u32, h: u32, top: [u8; 3], bottom: [u8; 3]) -> glint_ui::scene::Picture {
    let mut bgra = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        let t = f64::from(y) / f64::from(h.max(2) - 1);
        let mix = |a: u8, b: u8| (f64::from(a) + (f64::from(b) - f64::from(a)) * t).round() as u8;
        let [r, g, b] = [0, 1, 2].map(|c| mix(top[c], bottom[c]));
        for _ in 0..w {
            bgra.extend_from_slice(&[b, g, r, 255]);
        }
    }
    glint_ui::scene::Picture {
        key: u64::from(top[0]) << 16 | u64::from(w),
        width: w,
        height: h,
        bgra: std::sync::Arc::from(bgra),
    }
}

/// A screen golden's state, as data: both renderers draw it, the CPU raster for the
/// golden and the GPU, on demand, for the look the app shows.
struct Shot {
    // Boxed: a hundred apps in the table would overflow the test thread's stack.
    app: Box<App>,
    theme: Theme,
    size: (u32, u32),
}

/// `app` opened after a game: its clips alone and large.
fn reviewing(app: &App) -> App {
    let mut app = app.clone();
    let old = &app.clips.index.entries[4];
    let since = old.started_unix_ms + old.duration_ms as i64;
    app.clips.lensed = None;
    assert!(app.clips.review(since).is_some());
    app
}

/// An idle Glint offering a newer one, its update as far as `update`.
fn offering(update: Update) -> App {
    let mut app = app(false);
    app.status = Some(Status::default());
    app.offer.tag = Some("v1.3.0".into());
    app.offer.open = Some(Timestamp::ZERO);
    app.offer.update = update;
    app
}

/// `app` in the theme at `place` of those offered.
fn themed(app: &App, place: usize) -> App {
    let mut app = app.clone();
    app.config.look.theme = glint_core::config::ThemeName::ALL[place];
    app
}

fn shot(app: &App, theme: Theme) -> Shot {
    shot_at(app, theme, SIZE)
}

fn shot_at(app: &App, theme: Theme, size: (u32, u32)) -> Shot {
    // What comes and goes as it rests: the setups' last message lands at the moment
    // they are drawn, which would catch Studio's lens and selection just starting
    // to come (`motion-studio-lens` films that).
    let mut app = Box::new(app.clone());
    app.presence = glint_app::presence::Presence::default();
    Shot { app, theme, size }
}

impl Shot {
    /// The scene both renderers draw, long after any motion has settled.
    fn scene(&self, tokens: &Tokens, fonts: &mut Fonts) -> glint_ui::scene::Scene {
        let size = (f64::from(self.size.0), f64::from(self.size.1));
        let layout = Layout::new(&self.app, size, tokens);
        view(&self.app, &layout, LATER, tokens, self.theme, 1.0, fonts)
    }

    /// The CPU raster's drawing, as the goldens hold it.
    fn raster(&self, tokens: &Tokens) -> Pixmap {
        let mut fonts = Fonts::embedded();
        let scene = self.scene(tokens, &mut fonts);
        let mut pixmap = Pixmap::new(self.size.0, self.size.1).expect("pixmap");
        draw_scene_with_text(
            &mut pixmap,
            &scene,
            tokens,
            self.theme,
            Transform::identity(),
            &mut fonts,
        );
        pixmap
    }

    fn png(&self) -> Vec<u8> {
        let tokens = Tokens::of(&self.app.config.look);
        self.raster(&tokens).encode_png().expect("png")
    }
}

/// Apps with sound open, as the service lists them: Discord, a browser and music.
fn sounding() -> Vec<glint_core::ipc::AppWindow> {
    [
        ("Discord.exe", "Discord"),
        ("firefox.exe", "Firefox"),
        ("Spotify.exe", "Spotify"),
    ]
    .iter()
    .map(|(exe, name)| glint_core::ipc::AppWindow {
        exe: (*exe).into(),
        name: (*name).into(),
    })
    .collect()
}

/// The System tab with everything in use: a voice app's track, both game lists,
/// clean-up on, start with Windows on, a newer release found, a webhook stored, the
/// marker's keys held by another app, and what capture costs right now.
fn system_in_use() -> App {
    use glint_core::config::{AppTrack, TrackRole};
    use glint_core::ipc::{Perf, TrackStatus};
    let mut app = app(false);
    app.tab = Tab::System;
    let c = &mut app.config;
    c.audio.game.gain = 1.21;
    c.audio.mic.gain = 0.64;
    c.audio.apps.push(AppTrack {
        exe: "Discord.exe".into(),
        gain: 0.81,
        ..AppTrack::default()
    });
    // Two more apps with sound open, offered faintly under it.
    app.studio.sounding = sounding();
    let c = &mut app.config;
    c.games.allow.push("Minecraft.Windows.exe".into());
    c.games.ignore.push("EpicGamesLauncher.exe".into());
    c.storage.clean = true;
    c.storage.clean_after_days = 90;
    app.system.startup = Some(true);
    app.offer.tag = Some("v0.9.0".into());
    app.webhook = true;
    let status = app.status.as_mut().expect("status");
    status.hotkeys.push(HotkeyStatus {
        action: HotkeyAction::Marker,
        combo: "Alt+F9".into(),
        registered: false,
    });
    let track = |role, name: &str, busy| TrackStatus {
        role,
        name: name.into(),
        backend: "wasapi".into(),
        codec: glint_core::media::AudioCodec::Aac,
        gain: 1.0,
        live: true,
        silent: false,
        buffered_ms: 74_000,
        busy_permille: busy,
    };
    status.audio = vec![
        track(TrackRole::Game, "Roblox", 4),
        track(TrackRole::Mic, "Microphone (USB Audio)", 3),
        track(TrackRole::App, "Discord", 2),
    ];
    status.perf = Perf {
        picture_us: 410,
        encode_us: 1_250,
        encoder_percent: Some(18),
        dropped: 2,
        cpu_permille: 21,
        memory_mb: 1_480,
    };
    // The encoder at work, as the service reports it while capturing.
    status.encoder = Some(glint_core::ipc::EncoderStatus {
        backend: "AMF 1.5.2".into(),
        codec: glint_core::media::Codec::H264,
        rate_control: glint_core::media::RateControl::Vbr,
        width: 2560,
        height: 1440,
        fps: 60,
        bitrate_kbps: 20_000,
        frames: 4_440,
    });
    app
}

fn offer_screens() -> [(&'static str, Shot); 3] {
    [
        ("offer-dark", shot(&offering(Update::Not), Theme::Dark)),
        ("offer-light", shot(&offering(Update::Not), Theme::Light)),
        (
            "offer-coming-light",
            shot_at(&offering(Update::Coming(0.42)), Theme::Light, SMALL),
        ),
    ]
}

/// Every screen: the welcome's pages, then the window's. Apart, as a test's thread has
/// no room for all of them at once.
fn screens() -> Vec<(&'static str, Shot)> {
    let mut all = welcome_screens();
    all.extend(offer_screens());
    all.extend(window_screens());
    all
}

fn window_screens() -> Vec<(&'static str, Shot)> {
    // Studio with its sources open; `stage`, below, as it starts.
    let mut studio = app(false);
    studio.config.window.hidden.clear();
    studio.studio.selected = Some(1);
    // The mixer: an app listed besides the game and the mic, its fader
    // down and its sound clipping; the mic a little quiet, on its own delay.
    studio.config.audio.apps.push(glint_core::config::AppTrack {
        exe: "Discord.exe".into(),
        gain: 0.5,
        tracks: vec![1, 4],
        ..Default::default()
    });
    studio.config.audio.mic.gain = 1.4;
    {
        use glint_core::ipc::SourceLevel;
        use glint_core::mixer::Level;
        let tokens = Tokens::builtin();
        let layout = Layout::new(&studio, (1344.0, 840.0), &tokens);
        let level = |source: &str, peak: [f32; 2], rms: [f32; 2]| SourceLevel {
            source: source.into(),
            level: Level { peak, rms },
        };
        let levels = vec![
            level("game", [0.71, 0.63], [0.26, 0.22]),
            level("mic", [0.32, 0.32], [0.09, 0.09]),
            level("discord.exe", [1.18, 0.9], [0.41, 0.33]),
        ];
        studio.update(Msg::Levels(levels), LATER, &layout, &tokens);
    }
    // A strip's settings open over Studio, the game's own.
    let mut strip = studio.clone();
    strip.studio.selected = None;
    strip.popover = Some(glint_app::app::Popover::Strip(
        glint_core::mixer::Source::Mic,
    ));
    strip.studio.profile.mixer.push(glint_core::mixer::Own {
        source: "mic".into(),
        strip: glint_core::mixer::Strip {
            gain: 1.4,
            balance: -0.35,
            offset_ms: 120,
            tracks: vec![1, 3],
            ..Default::default()
        },
    });
    // No game edited: the game's strip is the desktop's, its settings holding
    // whether everything the PC plays is recorded with it.
    let mut desktop = studio.clone();
    desktop.studio.selected = None;
    desktop.status = None;
    desktop.chosen = Some(String::new());
    desktop.studio.profile = glint_core::profiles::Profile::default();
    desktop.config.audio.desktop = true;
    desktop.popover = Some(glint_app::app::Popover::Strip(
        glint_core::mixer::Source::Game,
    ));
    // A fader grabbed: its bar stands tall and its gain shows over it.
    let mut grabbed = studio.clone();
    grabbed.studio.selected = None;
    {
        let tokens = Tokens::builtin();
        let size = (f64::from(SIZE.0), f64::from(SIZE.1));
        let layout = Layout::new(&grabbed, size, &tokens);
        let axis = layout.studio.strips[1].axis;
        let (x, y) = (axis.x + axis.w * 0.6, axis.center().1);
        // Held a second before it is drawn, so its bar has grown.
        let before = Timestamp::from_nanos(LATER.as_nanos() - 1_000_000_000);
        grabbed.update(Msg::Pointer(x, y), before, &layout, &tokens);
        grabbed.update(Msg::Press, before, &layout, &tokens);
        assert_eq!(grabbed.tab, Tab::Studio);
        assert!(
            matches!(grabbed.pressed, Some(Control::Fader(1, _))),
            "{:?}",
            grabbed.pressed
        );
    }
    // The keyboard on the mic's fader: the ring round its axis, its exact
    // gain over it as under the hand.
    let mut keyed_fader = studio.clone();
    keyed_fader.studio.selected = None;
    keyed_fader.focus = Some(Control::Fader(1, 0.0));
    // The keyboard on the selected source: the ring round its box and
    // handles, the lens beside them.
    let mut keyed_canvas = studio.clone();
    keyed_canvas.focus = Some(Control::Canvas);
    // The sources to add open from the list's end, nothing selected.
    // Apps with a window open, so Add offers Window.
    let mut adding = studio.clone();
    adding.studio.selected = None;
    adding.studio.windows = ["Discord", "OBS Studio", "Spotify", "Visual Studio Code"]
        .iter()
        .map(|name| glint_core::ipc::AppWindow {
            exe: format!("{}.exe", name.replace(' ', "")),
            name: (*name).into(),
        })
        .collect();
    // Video capture devices connected, so Add offers Device.
    adding.studio.devices = vec!["Cam Link 4K".into(), "HD Webcam".into(), "USB Video".into()];
    // Two displays, so Display offers a choice.
    let display = |name: &str, primary| glint_core::ipc::Display {
        name: name.into(),
        width: 2560,
        height: 1440,
        primary,
        ..glint_core::ipc::Display::default()
    };
    adding.studio.displays = vec![
        display(r"\\.\DISPLAY1", true),
        display(r"\\.\DISPLAY2", false),
    ];
    // Apps with sound open, so Add ends with Sound. Discord is
    // recorded already, so it is not offered again.
    adding.studio.sounding = sounding();
    adding.popover = Some(glint_app::app::Popover::Add);
    // The keyboard gone in to it, on its second kind.
    let mut adding_keys = adding.clone();
    adding_keys.focus = Some(Control::Add(glint_core::scene::Kind::Slideshow));
    // A color as a rounded panel, its picker open from the lens's swatch.
    let mut coloring = studio.clone();
    let mut panel = glint_core::scene::Source::color("#2F6FD8");
    panel.placement = glint_core::scene::Placement {
        anchor: glint_core::scene::Anchor::TopLeft,
        x: 0.04,
        y: 0.06,
        height: 0.3,
        width: 0.0,
    };
    panel.mask = glint_core::scene::Mask {
        shape: glint_core::scene::Shape::Rounded,
        radius: 0.1,
    };
    coloring.studio.profile.sources_mut().push(panel);
    coloring.studio.selected = Some(coloring.studio.profile.sources().len() - 1);
    let (hue, ..) = glint_core::scene::hsv_of("#2F6FD8");
    coloring.popover = Some(glint_app::app::Popover::Color {
        hue: hue.round() as u16,
    });
    coloring.sync_colors();
    // A bold title with a shadow, its words being typed.
    // A slideshow three quarters through its fade, a wide picture into a square one,
    // its pace and order open.
    let mut sliding = studio.clone();
    let mut show = glint_core::scene::Source::slideshow("Trip");
    show.placement = glint_core::scene::Placement {
        anchor: glint_core::scene::Anchor::TopLeft,
        x: 0.05,
        y: 0.08,
        height: 0.4,
        width: 0.0,
    };
    sliding.studio.profile.sources_mut().push(show);
    sliding.studio.selected = Some(sliding.studio.profile.sources().len() - 1);
    sliding.popover = Some(glint_app::app::Popover::Slides);
    {
        let tokens = Tokens::builtin();
        let layout = Layout::new(&sliding, (f64::from(SIZE.0), f64::from(SIZE.1)), &tokens);
        let begun = Timestamp::from_nanos(LATER.as_nanos() - 4_850_000_000);
        let files = vec!["Trip/a.png".to_owned(), "Trip/b.png".to_owned()];
        let pictures = [
            shaded(320, 180, [32, 178, 170], [18, 40, 92]),
            shaded(180, 180, [250, 176, 90], [214, 76, 120]),
        ];
        // The app asks for the folder's list on its first look.
        let asked = sliding.update(Msg::Pointer(1.0, 1.0), begun, &layout, &tokens);
        assert!(asked.contains(&Cmd::ListSlides("Trip".into())));
        let listed = Msg::Slides {
            folder: "Trip".into(),
            files: files.clone(),
        };
        sliding.update(listed, begun, &layout, &tokens);
        for (path, picture) in files.into_iter().zip(pictures) {
            sliding.update(Msg::Image(path, Some(picture)), begun, &layout, &tokens);
        }
    }
    let mut texting = studio.clone();
    let mut title = glint_core::scene::Source::text("Good game");
    title.text.bold = true;
    title.placement = glint_core::scene::Placement {
        anchor: glint_core::scene::Anchor::BottomLeft,
        x: 0.04,
        y: 0.06,
        height: 0.12,
        width: 0.0,
    };
    texting.studio.profile.sources_mut().push(title);
    let index = texting.studio.profile.sources().len() - 1;
    texting.studio.selected = Some(index);
    texting.popover = Some(glint_app::app::Popover::Words);
    texting.words = Some(glint_app::app::WordsDraft {
        index,
        before: "Good game".into(),
        fresh: false,
    });
    draw_captions(&mut texting);
    // A title turned a little and selected, its turn handle above it; under it, a
    // word mirrored across and cut to a box held from its left.
    let mut turning = studio.clone();
    let mut tilted = glint_core::scene::Source::text("Good game");
    tilted.text.bold = true;
    tilted.placement = glint_core::scene::Placement {
        anchor: glint_core::scene::Anchor::TopLeft,
        x: 0.1,
        y: 0.12,
        height: 0.14,
        width: 0.0,
    };
    tilted.transform.rotation = -12.0;
    let mut mirrored = glint_core::scene::Source::text("Mirror");
    mirrored.placement = glint_core::scene::Placement {
        anchor: glint_core::scene::Anchor::BottomLeft,
        x: 0.1,
        y: 0.1,
        height: 0.12,
        width: 0.25,
    };
    mirrored.transform.flip_x = true;
    mirrored.transform.bounds = glint_core::scene::Bounds::Fill;
    mirrored.transform.align = glint_core::scene::Anchor::Left;
    turning.studio.profile.sources_mut().push(mirrored);
    turning.studio.profile.sources_mut().push(tilted);
    turning.studio.selected = Some(turning.studio.profile.sources().len() - 1);
    draw_captions(&mut turning);
    // The camera's transform as numbers: fitted to a wide box from its
    // left, so where it is held shows; then its turn being typed.
    let mut transforming = studio.clone();
    {
        let cam = &mut transforming.studio.profile.sources_mut()[1];
        cam.placement.width = 0.7;
        cam.transform.bounds = glint_core::scene::Bounds::Fit;
        cam.transform.align = glint_core::scene::Anchor::Left;
    }
    transforming.studio.selected = Some(1);
    transforming.popover = Some(glint_app::app::Popover::Transform);
    // The keyboard on its turn: the ring round the whole field, its chevron with it.
    let mut transform_keys = transforming.clone();
    transform_keys.focus = Some(Control::Field(glint_app::field::Field::Turn));
    let mut turning_typed = transforming.clone();
    turning_typed.typing = Some(glint_app::field::Typing {
        field: glint_app::field::Field::Turn,
        text: "-8".into(),
        fresh: false,
    });
    // Add's Window: the apps with a window, by name.
    let mut windows = adding.clone();
    windows.popover = Some(glint_app::app::Popover::Windows);
    // Add's Device: the video capture devices, by name.
    let mut devices = adding.clone();
    devices.popover = Some(glint_app::app::Popover::Devices);
    // Add's Display: the displays to choose from, by number.
    let mut displays = adding.clone();
    displays.popover = Some(glint_app::app::Popover::Displays);
    // The camera's lens open on which camera records.
    let mut cameras = adding.clone();
    cameras.studio.devices = vec!["Elgato Facecam MK.2".into(), "Cam Link 4K".into()];
    cameras.config.webcam.enabled = true;
    let camera = |s: &glint_core::scene::Source| s.kind == glint_core::scene::Kind::Webcam;
    cameras.studio.selected = cameras.studio.profile.sources().iter().position(camera);
    cameras.popover = Some(glint_app::app::Popover::Captures);
    cameras.hover = glint_app::view::Target::Capture(2);
    // Its switch for a video of its own under the hand, long enough for the tip.
    let mut separate = cameras.clone();
    {
        let tokens = Tokens::builtin();
        let size = (f64::from(SIZE.0), f64::from(SIZE.1));
        let layout = Layout::new(&separate, size, &tokens);
        let r = layout.studio.popover.as_ref().and_then(|p| p.separate);
        let (x, y) = r.expect("offered").center();
        separate.update(Msg::Pointer(x, y), ms(1000), &layout, &tokens);
    }
    // Add's Sound: the apps with sound open, by name, the first under the pointer.
    let mut sounds = adding.clone();
    sounds.popover = Some(glint_app::app::Popover::Sounds);
    sounds.hover = glint_app::view::Target::AddSound(0);
    // The game's video open from beside its name, at a rate of its own.
    let mut video = studio.clone();
    video.popover = Some(glint_app::app::Popover::Video);
    video.studio.profile.output.fps = 30;
    // The chooser open over games seen before, the live game edited.
    let mut choosing = app(false);
    choosing.config.window.hidden.clear();
    let mut seen = Profiles::default();
    seen.saw("RobloxPlayerBeta.exe", "Roblox");
    seen.saw("HaloInfinite.exe", "Halo Infinite");
    seen.saw("Aniimo.exe", "Aniimo");
    // Halo has a layout of its own: it comes before Aniimo, a line between.
    let halo =
        glint_core::profiles::Profile::for_game("HaloInfinite.exe", "Halo Infinite", &seen.default);
    seen.games.push(halo);
    {
        let tokens = Tokens::builtin();
        let layout = Layout::new(&choosing, (1344.0, 840.0), &tokens);
        choosing.update(
            Msg::Profiles(Box::new(seen)),
            Timestamp::ZERO,
            &layout,
            &tokens,
        );
    }
    choosing.popover = Some(glint_app::app::Popover::Games);
    // Narrowed by what is typed: the button shows it, a caret after.
    let mut narrowed = choosing.clone();
    narrowed.game_filter = "ha".into();
    let mut system = app(false);
    system.tab = Tab::System;
    // Each settings page with everything in use.
    let page = |page: Page| {
        let mut a = system_in_use();
        a.system.page = page;
        a
    };
    let in_use = page(Page::Audio);
    // Every way to save in use, and each game's room.
    let mut saving = page(Page::Hotkeys);
    saving.profiles = Some(Profiles {
        seen: [("RobloxPlayerBeta.exe", "Roblox"), ("Aniimo.exe", "Aniimo")]
            .map(|(exe, name)| glint_core::profiles::Seen {
                exe: exe.into(),
                name: name.into(),
                last: 0,
            })
            .to_vec(),
        ..Profiles::default()
    });
    saving.config.save.after = true;
    saving.config.save.per_game = true;
    saving.config.save.set_game("Aniimo.exe", 60);
    let mut room = page(Page::Storage);
    library(&mut room);
    for (i, entry) in room.clips.index.entries.iter_mut().enumerate() {
        entry.bytes = 900_000_000 / (i as u64 + 1);
    }
    room.system.scroll = f64::MAX;
    // The always-armed list's add, pressed: the games seen it does not hold, then
    // Browse.
    let mut adding_game = page(Page::Games);
    adding_game.profiles = Some(Profiles {
        seen: [
            ("VALORANT-Win64-Shipping.exe", "VALORANT"),
            ("RobloxPlayerBeta.exe", "Roblox"),
            ("ReadyOrNot-Win64-Shipping.exe", "Ready Or Not"),
        ]
        .map(|(exe, name)| glint_core::profiles::Seen {
            exe: exe.into(),
            name: name.into(),
            last: 0,
        })
        .to_vec(),
        ..Profiles::default()
    });
    {
        let tokens = Tokens::builtin();
        let size = (f64::from(SIZE.0), f64::from(SIZE.1));
        let layout = Layout::new(&adding_game, size, &tokens);
        let add = layout
            .regions()
            .iter()
            .rev()
            .find(|(_, t)| *t == Control::AddGame(0))
            .map(|(r, _)| r.center())
            .expect("the add");
        adding_game.update(Msg::Pointer(add.0, add.1), LATER, &layout, &tokens);
        adding_game.update(Msg::Press, LATER, &layout, &tokens);
        let layout = Layout::new(&adding_game, size, &tokens);
        adding_game.update(Msg::Release, LATER, &layout, &tokens);
        assert!(adding_game.context.is_some(), "its menu");
    }
    // Performance with nothing captured: capture's readouts faint with a
    // dash, the service's share still read, the tracks off.
    let mut idle = page(Page::Performance);
    if let Some(status) = idle.status.as_mut() {
        status.target = None;
        status.encoder = None;
        for track in &mut status.audio {
            track.live = false;
        }
    }
    // The smallest window: the longest page, scrolled to the end.
    let mut narrow = page(Page::Overlay);
    narrow.system.scroll = f64::MAX;
    // A field's menu open, and a value being typed.
    let mut menu = page(Page::Video);
    let height = menu.field_value(Field::Height);
    // The pointer on the fourth, which brings the menu's lit line with it.
    menu.menu = Some(Menu {
        at: 3,
        ..Menu::new(Field::Height, height)
    });
    menu.hover = glint_app::view::Target::Pick(Field::Height, 3);
    // The encoder's menu: Glint's pick, then the laptop's own.
    let mut encoders = page(Page::Encoder);
    let chosen = encoders.field_value(Field::Encoder);
    encoders.menu = Some(Menu::showing(
        Field::Encoder,
        chosen,
        encoders.menu_shown(Field::Encoder),
    ));
    // The mic's inputs, the one its track names chosen, its menu open.
    let mut inputs = page(Page::Audio);
    if let Some(status) = inputs.status.as_mut() {
        status.inputs = vec![
            "Headset Microphone".into(),
            "Microphone (USB Audio)".into(),
            "Microphone Array".into(),
        ];
    }
    inputs.config.audio.mic.device = "Microphone (USB Audio)".into();
    let chosen = inputs.field_value(Field::Input);
    inputs.menu = Some(Menu::showing(
        Field::Input,
        chosen,
        inputs.menu_shown(Field::Input),
    ));
    // Priority's menu, raised above normal.
    let mut priority = page(Page::Performance);
    priority.config.system.priority = glint_core::config::Priority::AboveNormal;
    let chosen = priority.field_value(Field::Priority);
    priority.menu = Some(Menu::new(Field::Priority, chosen));
    let look = page(Page::Window);
    let mut typing = page(Page::Encoder);
    typing.config.encode.rate_control = glint_core::media::RateControl::Cqp;
    let mut typed = Typing::new(Field::Keyframe, typing.config.encode.keyframe_seconds);
    typed.typed("1.");
    typed.typed("5");
    typing.typing = Some(typed);
    // The encoder at depth: H.264 under VBR shows its profile, max
    // bitrate and psycho-visual tuning. HEVC has no profile; a config holding QVBR
    // and look-ahead shows, as it runs, VBR without.
    // On a laptop's NVENC, chosen over Glint's pick.
    let mut deep = page(Page::Encoder);
    deep.config.encode.encoder = EncoderChoice::Nvidia;
    deep.config.encode.codec = glint_core::media::Codec::H264;
    deep.config.encode.rate_control = glint_core::media::RateControl::Vbr;
    deep.config.encode.preset = glint_core::config::Preset::Quality;
    deep.config.encode.profile = glint_core::config::Profile::High;
    deep.config.encode.lookahead = true;
    // Settings changed from their defaults are marked, the pointer on
    // one mark turning it into the glyph that puts it back.
    let mut changed = deep.clone();
    changed.config.encode.bitrate_kbps = 24_000;
    {
        let tokens = Tokens::builtin();
        let size = (f64::from(SIZE.0), f64::from(SIZE.1));
        let layout = Layout::new(&changed, size, &tokens);
        let (x, y) = layout.system.marks.first().expect("marked").rect.center();
        changed.update(Msg::Pointer(x, y), ms(1000), &layout, &tokens);
    }
    // The output at 1080p, resampled with Lanczos.
    let mut scaled = page(Page::Video);
    scaled.config.encode.height = 1080;
    scaled.config.encode.filter = glint_core::config::ScaleFilter::Lanczos;
    let mut held = page(Page::Encoder);
    held.config.encode.codec = glint_core::media::Codec::Hevc;
    held.config.encode.rate_control = glint_core::media::RateControl::Qvbr;
    held.config.encode.lookahead = true;
    // The overlay page set away from its defaults: HUD on, top left, bigger and
    // fainter, two events hidden, Ctrl+Shift to interact.
    let mut tuned = app(false);
    tuned.tab = Tab::System;
    tuned.system.page = Page::Overlay;
    tuned.overlay.hud = true;
    tuned.overlay.corner = glint_core::config::Corner::TopLeft;
    tuned.overlay.size = 1.5;
    tuned.overlay.opacity = 0.6;
    tuned.overlay.interact = "Ctrl+Shift".into();
    tuned.overlay.hidden = vec!["dropped".into(), "mic".into()];
    // Reaching the service, so its play button can act.
    tuned.connected = true;
    // Its canvas lends the sky its hues, settled.
    tuned.frame(Timestamp::from_nanos(1_000_000_000), &Tokens::builtin());
    let mut off = app(false);
    off.tab = Tab::System;
    off.system.page = Page::Overlay;
    off.overlay.enabled = false;
    // The play button faded with the rest, though the service is there.
    off.connected = true;
    // The canvas answers the hand: the pointer on a source not
    // selected outlines it, and lights its row.
    let pointing = {
        let tokens = Tokens::builtin();
        let size = (f64::from(SIZE.0), f64::from(SIZE.1));
        let mut a = studio.clone();
        let layout = Layout::new(&a, size, &tokens);
        let layers = a.studio.layers();
        let selected = a.studio.selected;
        let mut over = None;
        for layer in layers.iter().rev().filter(|l| Some(l.index) != selected) {
            let (x, y) = layout.to_screen(layer.dest).center();
            let layout = Layout::new(&a, size, &tokens);
            a.update(Msg::Pointer(x, y), ms(1000), &layout, &tokens);
            if a.pointed == Some(layer.index) {
                over = Some(layer.index);
                break;
            }
        }
        assert!(over.is_some(), "a source to point at");
        a
    };
    let mut clips = app(false);
    clips.tab = Tab::Clips;
    library(&mut clips);
    // Chosen with the keys: its card carries its lens.
    let chosen = clips.clips.index.entries[1].id.clone();
    clips.clips.choose(&chosen, true);
    // And its light, come long since.
    let start = Timestamp::from_nanos(0);
    glint_app::keyed::glow(&mut clips.lit, Some(&chosen), start, &Tokens::builtin());
    // The selected card lends the sky its hues, settled.
    clips.frame(Timestamp::from_nanos(1_000_000_000), &Tokens::builtin());
    // A card whose picture cannot be read, one with none made, and one still being
    // read: Glint's mark on the first two, the quiet well on the third.
    let review = reviewing(&clips);
    let mut unread = clips.clone();
    for (k, i) in unread.clips.order().into_iter().take(3).enumerate() {
        let path = unread.clips.index.entries[i].thumbnail.clone();
        match (k, path) {
            (0, Some(path)) => unread.clips.take_thumb(path, None),
            (1, _) => unread.clips.index.entries[i].thumbnail = None,
            (_, Some(path)) => {
                unread.clips.thumbs.insert(path, None);
            }
            _ => {}
        }
    }
    // The Island as a search: "rate" finds settings on several pages,
    // each with its page's glyph; "roblox" finds the clips by their game, each by
    // its picture. Over the library Ctrl+K is the library's search, so
    // this one is asked from System.
    let mut elsewhere = clips.clone();
    elsewhere.tab = Tab::System;
    let search_settings = searching(&elsewhere, "rate", false);
    let search_clips = searching(&elsewhere, "roblox", false);
    // The library's search kept in the Island after Enter.
    let mut kept = clips.clone();
    kept.clips.type_in(glint_app::clips::Field::Search);
    kept.clips.typed("roblox");
    let _ = kept.clips.commit();
    // At rest, one game with its own icon beside its name and one with none, shown
    // by its initial.
    let mut icons = clips.clone();
    icons.clips.selected = None;
    {
        let tokens = Tokens::builtin();
        let layout = Layout::new(&icons, (f64::from(SIZE.0), f64::from(SIZE.1)), &tokens);
        let found = Msg::Identified(Box::new(glint_app::identities::Identity {
            game: "Roblox".into(),
            exe: "RobloxPlayerBeta.exe".into(),
            name: "Roblox".into(),
            evidence: glint_core::identity::Evidence::Version,
            icon: Some(game_icon()),
        }));
        icons.update(found, Timestamp::ZERO, &layout, &tokens);
    }
    // Tab come to the star filter, and to a card that is not the selected one: each
    // shows the keyboard's ring.
    let mut chip_focus = clips.clone();
    chip_focus.focus = Some(Control::Starred);
    // The arrangement popover open, the keyboard on the games' order.
    let mut sorting = clips.clone();
    sorting.arranger.set_open(
        true,
        &sorting.clips.prefs,
        Timestamp::ZERO,
        &Tokens::builtin(),
    );
    // Tab come to the chosen card's star bead: its ring.
    let mut bead_focus = clips.clone();
    bead_focus.focus = Some(Control::CardStar(1));
    let mut card_focus = clips.clone();
    card_focus.clips.selected = None;
    card_focus.focus = Some(Control::Card(3));
    // Scrolled in the smallest window: the first row passes under the toolbar,
    // fading toward it.
    let mut scrolled = clips.clone();
    scrolled.clips.scroll = 120.0;
    // The hand resting three fifths along an unselected card, its moments read:
    // the moment there instead of the thumbnail, the line as far as the
    // hand, its time on the chip, and the pointer's light on the glass about it.
    let mut scrubbing = clips.clone();
    {
        let tokens = Tokens::builtin();
        let size = (f64::from(SIZE.0), f64::from(SIZE.1));
        let layout = Layout::new(&scrubbing, size, &tokens);
        let spot = layout
            .clips
            .spots
            .iter()
            .find(|s| s.entry == 2)
            .expect("the third card")
            .clone();
        let r = spot.rect;
        let came = Timestamp::from_nanos(LATER.as_nanos() - 2_000_000_000);
        scrubbing.update(
            Msg::Pointer(r.x + r.w * 0.6, r.y + r.h * 0.55),
            came,
            &layout,
            &tokens,
        );
        let _ = scrubbing.frame(
            Timestamp::from_nanos(LATER.as_nanos() - 1_000_000_000),
            &tokens,
        );
        let id = scrubbing.clips.index.entries[2].id.clone();
        let duration_us = scrubbing.clips.index.entries[2].duration_ms * 1000;
        for k in 0..12u64 {
            let mut moment = thumb(20 * k as u8);
            moment.key = 900 + k;
            scrubbing.scrub.take(&id, duration_us * k / 12, moment);
        }
    }
    // A title typed on the card itself, from its lens.
    let mut rename = app(false);
    rename.tab = Tab::Clips;
    library(&mut rename);
    let renamed = rename.clips.index.entries[0].id.clone();
    rename.clips.choose(&renamed, true);
    rename.clips.type_in(glint_app::clips::Field::Title);
    rename.clips.typed("Triple");
    let mut search = app(false);
    search.tab = Tab::Clips;
    library(&mut search);
    search.clips.type_in(glint_app::clips::Field::Search);
    search.clips.typed("roblox");
    search.clips.toggle_starred();
    // Three cards picked together, and the toast after several were deleted.
    let mut picks = app(false);
    picks.tab = Tab::Clips;
    library(&mut picks);
    let few: Vec<String> = (picks.clips.index.entries.iter().take(3))
        .map(|e| e.id.clone())
        .collect();
    few.iter().for_each(|id| picks.clips.pick(id, false));
    let mut several = picks.clone();
    several.clips.delete(&few[0], &[], Timestamp::ZERO);
    several.clips.toast.as_mut().expect("toast").at = Timestamp::from_nanos(58_000_000_000);
    let mut toast = app(false);
    toast.tab = Tab::Clips;
    library(&mut toast);
    let gone = toast.clips.index.entries[2].id.clone();
    toast.clips.delete(&gone, &[], Timestamp::ZERO);
    toast.clips.toast.as_mut().expect("toast").at = Timestamp::from_nanos(58_000_000_000);
    let mut player = app(false);
    player.tab = Tab::Clips;
    library(&mut player);
    let opened = player.clips.index.entries[1].clone();
    player.clips.open(
        &opened.id,
        glint_ui::scene::Rect::new(0.0, 0.0, 10.0, 10.0),
        true,
        Timestamp::ZERO,
    );
    editor_for(&mut player, &opened);
    player
        .playback
        .transport
        .seek(std::time::Duration::from_millis(12_000), Timestamp::ZERO);
    player.playback.mix.toggle_mute(1);
    // The sky reads the picture a moment before, so its light has settled round
    // it.
    player.frame(Timestamp::from_nanos(58_000_000_000), &Tokens::builtin());
    // With square corners.
    let mut square = player.clone();
    square.config.window.rounded = false;
    // Its speeds, over the timeline, one and a half chosen.
    let mut speeds = player.clone();
    speeds
        .playback
        .transport
        .set_speed(1.5, Timestamp::from_nanos(58_000_000_000));
    speeds.menu = Some(Menu::new(Field::Speed, 1.5));
    // An edit: two cuts, a piece lifted (a gap), the mic off, a marker, a 9:16
    // crop, zoomed in a little, and an export under way.
    let mut cut = app(false);
    editing(&mut cut);
    {
        use glint_core::edits::{Aspect, TrackEdit};
        let e = cut.editor.as_mut().expect("editor");
        e.change(|l, g| l.razor(6_000_000, g));
        e.change(|l, g| l.razor(14_000_000, g));
        e.change(|l, g| l.razor(24_000_000, g));
        e.change(|l, _| l.lift(2));
        e.change(|l, g| l.trim_in(1_500_000, g));
        e.change(|l, _| {
            l.set_track(
                1,
                TrackEdit {
                    on: false,
                    volume: 1.0,
                },
            )
        });
        e.change(|l, g| l.toggle_marker(8_000_000, g));
        e.toggle_aspect(Aspect::Tall);
        e.export = Some(glint_app::editor::Export {
            after: None,
            job: Some(3),
            share: 0.4,
            done_at: None,
            failed: false,
            preset: None,
            attempt: 0,
        });
    }
    let duration = cut.editor.as_ref().expect("editor").duration();
    cut.playback.transport.duration = duration;
    cut.playback
        .transport
        .seek(std::time::Duration::from_millis(9_000), Timestamp::ZERO);
    // Its second piece carried past the last: lifted over the place it
    // will land, its own place dimmed.
    let mut carry = cut.clone();
    {
        let e = carry.editor.as_mut().expect("editor");
        e.selected = Some(1);
        e.drag = Some((
            glint_app::editor::Drag::Move {
                piece: 1,
                press_x: 0.0,
                press_us: 8_000_000,
                at_us: 27_000_000,
                carried: true,
            },
            false,
        ));
    }
    // The cut clip's second piece selected at one and a half times, its pitch
    // kept: its speed on its strip and at the film's head.
    let mut faster = cut.clone();
    {
        let e = faster.editor.as_mut().expect("editor");
        e.change(|l, _| l.set_speed(1, 150));
        e.selected = Some(1);
    }
    // The cut clip's second piece selected, its tail's trim handle held and drawn
    // out to the last piece across the gap: the handle grown, the edge's time on
    // the ruler and the guide where it holds.
    let mut trimming = cut.clone();
    {
        let tokens = Tokens::builtin();
        let size = (f64::from(SIZE.0), f64::from(SIZE.1));
        let e = trimming.editor.as_mut().expect("editor");
        e.export = None;
        e.selected = Some(1);
        let next = e.edits().spans()[2].start;
        let layout = Layout::new(&trimming, size, &tokens);
        let player = layout.clips.player.as_ref().expect("player");
        let (_, tail) = *player.trims.iter().find(|(t, _)| *t).expect("tail");
        let e = trimming.editor.as_ref().expect("editor");
        let to = e.x_of(next, player.film) - tokens.layout.snap / 2.0;
        let (x, y) = tail.center();
        // Held a second before it is drawn, so its handle has grown.
        let before = Timestamp::from_nanos(LATER.as_nanos() - 1_000_000_000);
        trimming.update(Msg::Pointer(x, y), before, &layout, &tokens);
        trimming.update(Msg::Press, before, &layout, &tokens);
        let layout = Layout::new(&trimming, size, &tokens);
        trimming.update(Msg::Pointer(to, y), before, &layout, &tokens);
        assert_eq!(trimming.pressed, Some(Control::Trim(true)));
        let e = trimming.editor.as_ref().expect("editor");
        assert_eq!(
            e.edits().spans()[1].end,
            next,
            "the tail holds to the next piece"
        );
    }
    // Two titles on the cut clip, the first selected at the playhead: its words
    // over the picture, outlined, its size at the lane's head; both on the
    // titles' lane.
    let mut titled = cut.clone();
    {
        use glint_core::edits::{TITLE_SIZES, Title};
        let e = titled.editor.as_mut().expect("editor");
        e.export = None;
        e.change(|l, _| {
            l.titles = vec![
                Title {
                    words: "GG\nwell played".into(),
                    from_us: 7_000_000,
                    to_us: 12_000_000,
                    ..Title::default()
                },
                Title {
                    words: "Round 2".into(),
                    from_us: 20_000_000,
                    to_us: 24_000_000,
                    y: 0.15,
                    size: TITLE_SIZES[3],
                    ..Title::default()
                },
            ];
            true
        });
        e.title = Some(0);
        e.at_us = 9_000_000;
    }
    draw_captions(&mut titled);
    // Light: a dissolve at the first cut with its menu open, a fade out at the
    // end; the pointer on the timeline, so the plain cuts' knobs show.
    let mut crossing = app(false);
    editing(&mut crossing);
    {
        use glint_core::edits::{Blend, Transition};
        let e = crossing.editor.as_mut().expect("editor");
        e.change(|l, g| l.razor(10_000_000, g));
        e.change(|l, g| l.razor(20_000_000, g));
        e.change(|l, _| {
            l.set_into(
                1,
                Transition {
                    blend: Blend::Dissolve,
                    us: 1_000_000,
                },
            )
        });
        e.change(|l, _| {
            l.set_out(
                2,
                Transition {
                    blend: Blend::Dip,
                    us: 1_500_000,
                },
            )
        });
        e.knob = Some(glint_app::editor::Knob {
            piece: 1,
            out: false,
        });
    }
    {
        let tokens = Tokens::builtin();
        let size = (f64::from(SIZE.0), f64::from(SIZE.1));
        let film = Layout::new(&crossing, size, &tokens)
            .clips
            .player
            .expect("player")
            .film;
        crossing.pointer = (film.x + film.w * 0.15, film.y + film.h / 2.0);
    }
    // Light, square, a share to the first preset done and settled (copy, reveal
    // and send beside export), the timeline zoomed in.
    let mut done = app(false);
    editing(&mut done);
    {
        use glint_core::edits::Aspect;
        let e = done.editor.as_mut().expect("editor");
        e.change(|l, g| l.razor(10_000_000, g));
        e.toggle_aspect(Aspect::Square);
        e.snapping = false;
        // The second piece selected: its edges carry their handles.
        e.selected = Some(1);
        let lane = glint_ui::scene::Rect::new(0.0, 0.0, 1000.0, 40.0);
        e.zoom_by(3.0, 10_000_000, lane);
        e.export = Some(glint_app::editor::Export {
            after: None,
            job: Some(4),
            share: 1.0,
            done_at: Some(Timestamp::from_nanos(50_000_000_000)),
            failed: false,
            preset: Some(0),
            attempt: 2,
        });
        e.made = Some("Exports/Roblox/2026-12-06_10-00-00-discord.mp4".into());
    }
    done.webhook = true;
    done.render_to = Some(0);
    // The export panel open on it: copy, reveal and send under export.
    done.editor.as_mut().expect("editor").panel = true;
    // Under it a render copied, and refused by the webhook; the next one stopped by
    // a full disk: both warm, the disk named where it is tried again.
    let mut trouble = done.clone();
    {
        let before = Timestamp::from_nanos(50_000_000_000);
        let e = trouble.editor.as_mut().expect("editor");
        e.export = None;
        (e.ember, e.disk_full, e.copied) = (Some(before), true, true);
        let (clip, made) = (e.id.clone(), e.made.clone().expect("made"));
        trouble.trips.push(glint_app::editor::Trip {
            clip,
            made,
            path: "C:/Videos/Glint/Exports/Roblox/2026-12-06_10-00-00-discord.mp4".into(),
            state: glint_app::editor::Sending::Failed(before),
        });
    }
    // The export panel open: Shorts chosen, which holds the picture
    // upright, its crop on the picture; X dimmed, this clip too long for it; the
    // clip has a webcam file, so its row shows.
    let mut options = app(false);
    editing(&mut options);
    options.presets.presets[2].max_seconds = 10.0;
    options.render_to = Some(1);
    {
        use glint_core::edits::Aspect;
        if let Some(id) = options.clips.opened.as_ref().map(|o| o.id.clone())
            && let Some(entry) = options.clips.index.entries.iter_mut().find(|e| e.id == id)
        {
            entry.webcam = true;
        }
        let e = options.editor.as_mut().expect("editor");
        e.webcam_frame = Some((1280, 720));
        e.toggle_aspect(Aspect::Tall);
        e.panel = true;
    }
    // The same from the keyboard: its ring on the chosen destination.
    let mut keyboard = options.clone();
    keyboard.focus = Some(Control::RenderTo(2));
    // The cut clip's export under way with the share panel open on Discord: its
    // progress there too, and the crop shown on the picture.
    let mut exporting = cut.clone();
    exporting.render_to = Some(0);
    exporting.editor.as_mut().expect("editor").panel = true;
    // The export page: a file, made in HEVC at 720p and 30 fps, on
    // the picture's square crop; the clip has a webcam file, so its row shows.
    let mut export_page = app(false);
    editing(&mut export_page);
    export_page
        .status
        .get_or_insert_with(Status::default)
        .encoders = vec![EncoderOffer {
        choice: EncoderChoice::Nvidia,
        codecs: vec![Codec::H264, Codec::Hevc, Codec::Av1],
    }];
    export_page.output = glint_core::presets::Output {
        codec: Some(Codec::Hevc),
        max_size: 720,
        max_fps: 30,
        bitrate_kbps: 12_000,
    };
    {
        use glint_core::edits::Aspect;
        if let Some(id) = export_page.clips.opened.as_ref().map(|o| o.id.clone())
            && let Some(entry) = export_page
                .clips
                .index
                .entries
                .iter_mut()
                .find(|e| e.id == id)
        {
            entry.webcam = true;
        }
        let e = export_page.editor.as_mut().expect("editor");
        e.webcam_frame = Some((1280, 720));
        e.toggle_aspect(Aspect::Square);
        e.page = true;
    }
    // The page with Discord chosen, from the keyboard: its cap rows in place of
    // the quality, its ring on the format.
    let mut page_place = export_page.clone();
    page_place.render_to = Some(0);
    page_place.output = glint_core::presets::Output::of(page_place.presets.presets.first());
    page_place.focus = Some(Control::OutFormat(Some(Codec::H264)));
    // The title under the pointer: its well and its line in the accent; then
    // typed in place.
    let mut rename_hover = player.clone();
    rename_hover.hover = Control::Title;
    // A tag typed, longer than its chip, beside one under the pointer.
    let mut tagging = player.clone();
    tagging.clips.type_in(glint_app::clips::Field::Tag);
    tagging.clips.typed("late friday night with Sam");
    tagging.hover = Control::Tag(1);
    // The title typed in place: chosen at first, then a letter at a time.
    let mut retitling = player.clone();
    retitling.clips.type_in(glint_app::clips::Field::Title);
    let mut renaming = player.clone();
    renaming.clips.type_in(glint_app::clips::Field::Title);
    renaming.clips.typed("The clutch 1v3");
    done.playback
        .transport
        .seek(std::time::Duration::from_millis(10_000), Timestamp::ZERO);
    // Right-click menus: a card's, a source's on the canvas, a piece's
    // on the timeline, each opened at the hand.
    let right_click = |base: &App, at: &dyn Fn(&Layout) -> (f64, f64)| {
        let tokens = Tokens::builtin();
        let size = (f64::from(SIZE.0), f64::from(SIZE.1));
        let mut a = base.clone();
        let (x, y) = at(&Layout::new(&a, size, &tokens));
        let layout = Layout::new(&a, size, &tokens);
        a.update(Msg::Pointer(x, y), ms(1000), &layout, &tokens);
        let layout = Layout::new(&a, size, &tokens);
        a.update(Msg::Context, ms(1000), &layout, &tokens);
        assert!(a.context.is_some(), "a menu at {x}, {y}");
        a
    };
    // Smart Scale's menu, and a size typed for it.
    let mut scale = app(false);
    editing(&mut scale);
    let scale_menu = right_click(&scale, &|l| {
        let tools = &l.clips.player.as_ref().expect("player").tools;
        let scale = glint_app::editor::Tool::Scale;
        let of = |(t, _): &&(glint_app::editor::Tool, Rect)| *t == scale;
        tools.iter().find(of).expect("there").1.center()
    });
    scale.clips.type_in(glint_app::clips::Field::Shape);
    scale.clips.draft = "2560x1080".into();
    // Tooltips: the editor's razor, named with its key; the window's
    // close, named only.
    let tipped = |base: &App, target: Control| {
        let tokens = Tokens::builtin();
        let size = (f64::from(SIZE.0), f64::from(SIZE.1));
        let mut a = base.clone();
        let layout = Layout::new(&a, size, &tokens);
        let mut at = None;
        'find: for y in (0..SIZE.1).step_by(2) {
            for x in (0..SIZE.0).step_by(2) {
                let (x, y) = (f64::from(x), f64::from(y));
                if layout.hit(x, y).same(target) {
                    at = layout.region_at(x, y).map(|r| r.center());
                    break 'find;
                }
            }
        }
        let (x, y) = at.expect("shown");
        a.update(Msg::Pointer(x, y), ms(0), &layout, &tokens);
        a
    };
    let razor_tip = tipped(&cut, Control::Tool(glint_app::editor::Tool::Razor));
    // The clip full screen: its picture, and its controls over that.
    let full = {
        let tokens = Tokens::builtin();
        let mut a = cut.clone();
        let layout = Layout::new(&a, (1344.0, 840.0), &tokens);
        a.update(
            Msg::Key(glint_app::app::Key::F(11), glint_app::app::Mods::default()),
            ms(0),
            &layout,
            &tokens,
        );
        a
    };
    // And its speeds, over its bar.
    let mut full_speeds = full.clone();
    full_speeds.menu = Some(Menu::new(Field::Speed, 1.0));
    let close_tip = tipped(&clips, Control::Close);
    // A setting's sentence, wrapped: on look-ahead's name, on
    // VBR's segment, and on a source's bounds in Studio's transform.
    let about_tip = tipped(&deep, Control::About(glint_app::about::About::LookAhead));
    let rate_tip = tipped(&deep, Control::Rate(glint_core::media::RateControl::Vbr));
    // The overlay canvas's play button under the hand, named.
    let play_tip = {
        let mut a = page(Page::Overlay);
        a.connected = true;
        tipped(&a, Control::PlayOverlay)
    };
    let bounds_tip = tipped(
        &transforming,
        Control::About(glint_app::about::About::Bounds),
    );
    let card_menu = right_click(&clips, &|l: &Layout| {
        l.clips.spot(1).expect("shown").rect.center()
    });
    // Away: the canvas frosted over, its last frame under it.
    let away = {
        let tokens = Tokens::builtin();
        let mut a = studio.clone();
        let layout = Layout::new(&a, (1344.0, 840.0), &tokens);
        a.update(Msg::Focused(false), ms(0), &layout, &tokens);
        a
    };
    let source_menu = right_click(&studio, &|l: &Layout| {
        let layer = studio
            .studio
            .layers()
            .into_iter()
            .find(|layer| Some(layer.index) == studio.studio.selected)
            .expect("a selected source");
        l.to_screen(layer.dest).center()
    });
    // A game's menu over the open chooser: Remove and Ignore, the list kept.
    let game_menu = right_click(&choosing, &|l: &Layout| {
        let rows = &l.studio.popover.as_ref().expect("the chooser").games;
        rows[1].1.center()
    });
    let piece_menu = right_click(&cut, &|l: &Layout| {
        let film = l.clips.player.as_ref().expect("open").film;
        (film.x + film.w * 0.1, film.y + film.h / 2.0)
    });
    // Empty states: no clips yet; and Studio before any game was seen, with no
    // service at all.
    let mut empty = app(false);
    empty.tab = Tab::Clips;
    empty.clips.fresh = true;
    // Clips, but no export asked for among them yet.
    // Exports: an upright and a square one whole on their cards, each with its
    // picture's and its file's size, the hand on one's copy.
    let mut exports = app(false);
    exports.tab = Tab::Clips;
    library(&mut exports);
    for (i, e) in exports.clips.index.entries.iter_mut().enumerate() {
        e.kind = glint_core::library::Kind::Export;
        (e.width, e.height, e.bytes) = [
            (1080, 1920, 48_200_000),
            (2560, 1440, 1_240_000_000),
            (720, 720, 9_800_000),
            (1920, 1080, 124_000_000),
        ][i % 4];
        let picture = thumb_of(40 * i as u8, e.width / 8, e.height / 8);
        if let Some(path) = e.thumbnail.clone() {
            exports.clips.thumbs.insert(path, Some(picture));
        }
    }
    exports.clips.query.kind = glint_core::library::Kind::Export;
    exports.clips.selected = None;
    {
        let tokens = Tokens::builtin();
        let size = (f64::from(SIZE.0), f64::from(SIZE.1));
        exports.frame(ms(500), &tokens);
        let hand = |exports: &mut App, (x, y): (f64, f64)| {
            let layout = Layout::new(exports, size, &tokens);
            exports.update(Msg::Pointer(x, y), ms(1000), &layout, &tokens);
        };
        let card = Layout::new(&exports, size, &tokens).clips.spots[0].rect;
        hand(&mut exports, card.center());
        let lens = Layout::new(&exports, size, &tokens).clips.lens;
        hand(&mut exports, lens.expect("under the hand").star.center());
    }
    let mut no_exports = app(false);
    no_exports.tab = Tab::Clips;
    library(&mut no_exports);
    no_exports.clips.query.kind = glint_core::library::Kind::Export;
    let unseen = App::new(None, None, false, Timestamp::ZERO);
    let hotkey = welcome(FirstRun::Hotkey, 32);
    // And with the keys another program holds.
    let mut taken = welcome(FirstRun::Hotkey, 32);
    if let Some(status) = taken.status.as_mut() {
        status.hotkeys[0].registered = false;
    }
    let mut folder = app(true);
    folder.first_run = Some(FirstRun::Folder);
    let mut startup = app(true);
    startup.first_run = Some(FirstRun::Startup);
    startup.system.startup = Some(false);
    let mut started = startup.clone();
    started.system.startup = Some(true);
    // The other arrangements; and Studio as it starts, on its stage, its
    // sources folded into their button with the meter of what the clip hears.
    let arranged = |a: &App, arrangement: Arrangement| {
        let mut a = a.clone();
        a.config.window.arrangement = arrangement;
        a
    };
    let rail = arranged(&studio, Arrangement::Rail);
    let docks = arranged(&studio, Arrangement::Docks);
    let clips_rail = arranged(&clips, Arrangement::Rail);
    let system_docks = arranged(&system, Arrangement::Docks);
    let mut stage = studio.clone();
    stage.config.window.hidden.push(Panel::Sources);
    let stage_docks = arranged(&stage, Arrangement::Docks);
    // Three scenes in the handle, the second shown: two named, one numbered;
    // and on the open list's first line.
    let scened = |from: &App| {
        let mut app = from.clone();
        let profile = &mut app.studio.profile;
        profile.scenes[0].name = "Play".into();
        let first = profile.scenes[0].clone();
        for (id, name) in [(2, "Break"), (3, "")] {
            profile.scenes.push(glint_core::profiles::Scene {
                id,
                name: name.into(),
                ..first.clone()
            });
        }
        profile.scene = 2;
        app.studio.selected = None;
        app
    };
    let scenes_closed = scened(&stage);
    let scenes_open = scened(&studio);
    // The shown scene's popover over the handle, its name chosen to type over.
    let mut naming = scenes_closed.clone();
    naming.popover = Some(glint_app::app::Popover::Scene);
    naming.scene_name = Some(glint_app::app::NameDraft {
        id: 2,
        before: "Break".into(),
        fresh: true,
    });
    // The sky's lights in the canvas's hues, settled.
    let mut ambient = stage.clone();
    ambient.frame(Timestamp::from_nanos(1_000_000_000), &Tokens::builtin());
    // And with the sources open, as Studio is used: the canvas's light round it,
    // under the list and the Island.
    let mut lit = studio.clone();
    lit.frame(Timestamp::from_nanos(1_000_000_000), &Tokens::builtin());
    // The mic muted by its button: its sound still measured, drawn inactive, not
    // faded as disabled; the pointer gone again.
    let mut muted = studio.clone();
    {
        let tokens = Tokens::builtin();
        let size = (f64::from(SIZE.0), f64::from(SIZE.1));
        let mute = Layout::new(&muted, size, &tokens).studio.strips[1].mute;
        let (x, y) = mute.center();
        for msg in [
            Msg::Pointer(x, y),
            Msg::Press,
            Msg::Release,
            Msg::PointerLeft,
        ] {
            let layout = Layout::new(&muted, size, &tokens);
            muted.update(msg, Timestamp::from_nanos(1_000_000_000), &layout, &tokens);
        }
    }
    // The Island open over Clips, a newer Glint out.
    let mut island = clips.clone();
    island
        .island
        .set_open(true, Timestamp::ZERO, &Tokens::builtin(), true);
    island.offer.tag = Some("v0.9.0".into());
    // The pointer on close: Windows' red.
    let mut closing = studio.clone();
    closing.hover = glint_app::view::Target::Close;
    vec![
        ("island-open-dark", shot(&island, Theme::Dark)),
        ("window-close-hover-light", shot(&closing, Theme::Light)),
        ("island-open-light", shot(&island, Theme::Light)),
        ("studio-rail-dark", shot(&rail, Theme::Dark)),
        ("studio-docks-light", shot(&docks, Theme::Light)),
        ("studio-stage-dark", shot(&stage, Theme::Dark)),
        ("studio-scenes-dark", shot(&scenes_closed, Theme::Dark)),
        ("studio-scenes-light", shot(&scenes_open, Theme::Light)),
        ("studio-scene-name-dark", shot(&naming, Theme::Dark)),
        ("studio-stage-light", shot(&stage, Theme::Light)),
        ("studio-ambient-dark", shot(&ambient, Theme::Dark)),
        ("studio-ambient-light", shot(&ambient, Theme::Light)),
        ("studio-lit-dark", shot(&lit, Theme::Dark)),
        ("studio-muted-dark", shot(&muted, Theme::Dark)),
        (
            "small-studio-stage-dark",
            shot_at(&stage, Theme::Dark, SMALL),
        ),
        ("studio-stage-docks-light", shot(&stage_docks, Theme::Light)),
        (
            "small-studio-docks-dark",
            shot_at(&docks, Theme::Dark, SMALL),
        ),
        (
            "small-studio-rail-light",
            shot_at(&rail, Theme::Light, SMALL),
        ),
        ("clips-rail-dark", shot(&clips_rail, Theme::Dark)),
        ("system-docks-light", shot(&system_docks, Theme::Light)),
        ("studio-dark", shot(&studio, Theme::Dark)),
        ("studio-away-dark", shot(&away, Theme::Dark)),
        ("studio-away-light", shot(&away, Theme::Light)),
        ("studio-pointed-dark", shot(&pointing, Theme::Dark)),
        ("studio-mixer-dark", shot(&strip, Theme::Dark)),
        ("studio-mixer-light", shot(&strip, Theme::Light)),
        ("studio-sound-desktop-dark", shot(&desktop, Theme::Dark)),
        ("studio-fader-held-dark", shot(&grabbed, Theme::Dark)),
        ("studio-focus-fader-dark", shot(&keyed_fader, Theme::Dark)),
        (
            "studio-focus-canvas-light",
            shot(&keyed_canvas, Theme::Light),
        ),
        (
            "small-studio-mixer-dark",
            shot_at(&strip, Theme::Dark, SMALL),
        ),
        ("studio-video-dark", shot(&video, Theme::Dark)),
        ("studio-add-light", shot(&adding, Theme::Light)),
        ("studio-add-keys-dark", shot(&adding_keys, Theme::Dark)),
        ("studio-windows-dark", shot(&windows, Theme::Dark)),
        ("studio-sounds-light", shot(&sounds, Theme::Light)),
        ("studio-devices-light", shot(&devices, Theme::Light)),
        ("studio-cameras-dark", shot(&cameras, Theme::Dark)),
        ("studio-separate-light", shot(&separate, Theme::Light)),
        ("studio-displays-dark", shot(&displays, Theme::Dark)),
        ("studio-color-dark", shot(&coloring, Theme::Dark)),
        ("studio-color-light", shot(&coloring, Theme::Light)),
        ("studio-text-dark", shot(&texting, Theme::Dark)),
        ("studio-turned-dark", shot(&turning, Theme::Dark)),
        ("studio-turned-light", shot(&turning, Theme::Light)),
        ("studio-transform-dark", shot(&transforming, Theme::Dark)),
        (
            "studio-transform-keys-dark",
            shot(&transform_keys, Theme::Dark),
        ),
        (
            "studio-transform-typing-light",
            shot(&turning_typed, Theme::Light),
        ),
        ("studio-text-light", shot(&texting, Theme::Light)),
        ("studio-slides-dark", shot(&sliding, Theme::Dark)),
        ("studio-slides-light", shot(&sliding, Theme::Light)),
        (
            "small-studio-video-light",
            shot_at(&video, Theme::Light, SMALL),
        ),
        ("studio-light", shot(&studio, Theme::Light)),
        ("studio-choose-dark", shot(&choosing, Theme::Dark)),
        ("studio-choose-typed-dark", shot(&narrowed, Theme::Dark)),
        ("system-dark", shot(&system, Theme::Dark)),
        ("system-overlay-light", shot(&tuned, Theme::Light)),
        ("system-overlay-off-dark", shot(&off, Theme::Dark)),
        ("system-in-use-light", shot(&in_use, Theme::Light)),
        ("system-narrow-dark", shot_at(&narrow, Theme::Dark, SMALL)),
        (
            "system-general-light",
            shot(&page(Page::General), Theme::Light),
        ),
        ("system-video-menu-dark", shot(&menu, Theme::Dark)),
        ("system-encoder-typing-light", shot(&typing, Theme::Light)),
        ("system-encoder-dark", shot(&deep, Theme::Dark)),
        ("system-encoder-menu-light", shot(&encoders, Theme::Light)),
        ("system-audio-input-dark", shot(&inputs, Theme::Dark)),
        (
            "system-performance-priority-light",
            shot(&priority, Theme::Light),
        ),
        ("system-changed-dark", shot(&changed, Theme::Dark)),
        ("system-encoder-hevc-light", shot(&held, Theme::Light)),
        ("system-video-light", shot(&scaled, Theme::Light)),
        (
            "system-hotkeys-dark",
            shot(&page(Page::Hotkeys), Theme::Dark),
        ),
        ("system-saving-light", shot(&saving, Theme::Light)),
        ("system-space-dark", shot(&room, Theme::Dark)),
        (
            "system-storage-light",
            shot(&page(Page::Storage), Theme::Light),
        ),
        ("system-games-dark", shot(&page(Page::Games), Theme::Dark)),
        ("system-games-add-dark", shot(&adding_game, Theme::Dark)),
        (
            "system-window-light",
            shot(&page(Page::Window), Theme::Light),
        ),
        ("theme-ice-dark", shot(&themed(&clips, 1), Theme::Dark)),
        ("theme-violet-dark", shot(&themed(&clips, 2), Theme::Dark)),
        ("theme-rose-dark", shot(&themed(&clips, 3), Theme::Dark)),
        ("theme-ember-dark", shot(&themed(&clips, 4), Theme::Dark)),
        ("theme-graphite-dark", shot(&themed(&clips, 5), Theme::Dark)),
        ("theme-ice-light", shot(&themed(&look, 1), Theme::Light)),
        ("theme-violet-light", shot(&themed(&look, 2), Theme::Light)),
        ("theme-rose-light", shot(&themed(&look, 3), Theme::Light)),
        ("theme-ember-light", shot(&themed(&look, 4), Theme::Light)),
        (
            "theme-graphite-light",
            shot(&themed(&look, 5), Theme::Light),
        ),
        (
            "system-performance-dark",
            shot(&page(Page::Performance), Theme::Dark),
        ),
        ("system-performance-idle-light", shot(&idle, Theme::Light)),
        ("clips-dark", shot(&clips, Theme::Dark)),
        ("clips-review-dark", shot(&review, Theme::Dark)),
        ("clips-review-light", shot_at(&review, Theme::Light, SMALL)),
        ("clips-unread-dark", shot(&unread, Theme::Dark)),
        ("clips-unread-light", shot(&unread, Theme::Light)),
        ("clips-focus-chip-dark", shot(&chip_focus, Theme::Dark)),
        ("clips-sort-dark", shot(&sorting, Theme::Dark)),
        ("clips-focus-card-light", shot(&card_focus, Theme::Light)),
        ("clips-focus-bead-dark", shot(&bead_focus, Theme::Dark)),
        ("clips-menu-dark", shot(&card_menu, Theme::Dark)),
        ("clips-menu-light", shot(&card_menu, Theme::Light)),
        ("studio-menu-light", shot(&source_menu, Theme::Light)),
        ("studio-choose-menu-dark", shot(&game_menu, Theme::Dark)),
        ("editor-menu-dark", shot(&piece_menu, Theme::Dark)),
        ("editor-tip-dark", shot(&razor_tip, Theme::Dark)),
        ("clips-tip-light", shot(&close_tip, Theme::Light)),
        ("system-tip-light", shot(&about_tip, Theme::Light)),
        ("system-rate-tip-dark", shot(&rate_tip, Theme::Dark)),
        ("system-overlay-play-dark", shot(&play_tip, Theme::Dark)),
        ("studio-bounds-tip-dark", shot(&bounds_tip, Theme::Dark)),
        ("search-dark", shot(&search_settings, Theme::Dark)),
        ("search-clips-light", shot(&search_clips, Theme::Light)),
        ("clips-scrub-dark", shot(&scrubbing, Theme::Dark)),
        ("clips-search-light", shot(&search, Theme::Light)),
        ("clips-kept-dark", shot(&kept, Theme::Dark)),
        ("clips-icons-dark", shot(&icons, Theme::Dark)),
        ("clips-rename-light", shot(&rename, Theme::Light)),
        ("clips-toast-dark", shot(&toast, Theme::Dark)),
        ("clips-picked-dark", shot(&picks, Theme::Dark)),
        ("clips-picked-light", shot(&picks, Theme::Light)),
        ("clips-several-dark", shot(&several, Theme::Dark)),
        ("player-dark", shot(&player, Theme::Dark)),
        ("player-square-dark", shot(&square, Theme::Dark)),
        ("player-speed-dark", shot(&speeds, Theme::Dark)),
        ("editor-dark", shot(&cut, Theme::Dark)),
        ("editor-scale-menu-dark", shot(&scale_menu, Theme::Dark)),
        ("editor-scale-typed-dark", shot(&scale, Theme::Dark)),
        ("editor-full-dark", shot(&full, Theme::Dark)),
        ("editor-full-speed-light", shot(&full_speeds, Theme::Light)),
        ("editor-carry-dark", shot(&carry, Theme::Dark)),
        ("editor-speed-dark", shot(&faster, Theme::Dark)),
        ("editor-trim-dark", shot(&trimming, Theme::Dark)),
        ("editor-transition-light", shot(&crossing, Theme::Light)),
        ("editor-title-dark", shot(&titled, Theme::Dark)),
        ("editor-done-light", shot(&done, Theme::Light)),
        ("editor-disk-full-dark", shot(&trouble, Theme::Dark)),
        ("editor-panel-dark", shot(&options, Theme::Dark)),
        ("editor-panel-keyboard-dark", shot(&keyboard, Theme::Dark)),
        ("editor-exporting-dark", shot(&exporting, Theme::Dark)),
        ("export-page-dark", shot(&export_page, Theme::Dark)),
        ("export-page-light", shot(&export_page, Theme::Light)),
        ("export-page-place-dark", shot(&page_place, Theme::Dark)),
        ("player-rename-dark", shot(&rename_hover, Theme::Dark)),
        ("player-rename-chosen-dark", shot(&retitling, Theme::Dark)),
        ("player-renaming-dark", shot(&renaming, Theme::Dark)),
        ("player-tagging-dark", shot(&tagging, Theme::Dark)),
        ("first-run-hotkey-dark", settled(&hotkey, SIZE)),
        ("first-run-taken-dark", settled(&taken, SIZE)),
        ("first-run-folder-dark", settled(&folder, SIZE)),
        ("first-run-startup-dark", settled(&startup, SIZE)),
        ("first-run-startup-on-dark", settled(&started, SIZE)),
        // The smallest window (layout.window_min) on every tab: nothing may overlap,
        // spill or be cut off.
        ("small-studio-dark", shot_at(&studio, Theme::Dark, SMALL)),
        ("small-clips-light", shot_at(&clips, Theme::Light, SMALL)),
        (
            "small-search-dark",
            shot_at(&search_settings, Theme::Dark, SMALL),
        ),
        (
            "small-clips-scrolled-dark",
            shot_at(&scrolled, Theme::Dark, SMALL),
        ),
        ("small-player-dark", shot_at(&player, Theme::Dark, SMALL)),
        ("small-editor-dark", shot_at(&cut, Theme::Dark, SMALL)),
        (
            "small-editor-panel-dark",
            shot_at(&options, Theme::Dark, SMALL),
        ),
        (
            "small-export-page-dark",
            shot_at(&export_page, Theme::Dark, SMALL),
        ),
        ("small-first-run-dark", settled(&folder, SMALL)),
        ("empty-clips-dark", shot(&empty, Theme::Dark)),
        ("exports-dark", shot(&exports, Theme::Dark)),
        ("exports-light", shot(&exports, Theme::Light)),
        ("empty-exports-light", shot(&no_exports, Theme::Light)),
        ("empty-studio-light", shot(&unseen, Theme::Light)),
    ]
}

/// The whole window at each frame, each drawn on a thread of its own.
fn films<'a>(frames: impl Iterator<Item = (&'a App, Timestamp)>, theme: Theme) -> Vec<Pixmap> {
    let tokens = Tokens::builtin();
    let mut fonts = Fonts::embedded();
    let size = (f64::from(SIZE.0), f64::from(SIZE.1));
    let scenes: Vec<_> = frames
        .map(|(app, now)| {
            let layout = Layout::new(app, size, &tokens);
            // Dark while the welcome covers it, as the window is.
            let covered = app.covered(&tokens, now);
            let theme = if covered { Theme::Dark } else { theme };
            let scene = view(app, &layout, now, &tokens, theme, 1.0, &mut fonts);
            (scene, theme)
        })
        .collect();
    let draw = |(scene, theme): &(glint_ui::scene::Scene, Theme)| {
        let mut frame = Pixmap::new(SIZE.0, SIZE.1).expect("frame");
        let still = Transform::identity();
        let mut fonts = Fonts::embedded();
        draw_scene_with_text(&mut frame, scene, &tokens, *theme, still, &mut fonts);
        frame
    };
    std::thread::scope(|threads| {
        let films: Vec<_> = (scenes.iter())
            .map(|scene| threads.spawn(move || draw(scene)))
            .collect();
        films
            .into_iter()
            .map(|t| t.join().expect("drawn"))
            .collect()
    })
}

/// Frames across the window's motions, as filmstrips: each frame a quarter size,
/// left to right at even times from start to settle.
fn strip(frames: &[(App, Timestamp)]) -> Vec<u8> {
    strip_in(frames, Theme::Dark)
}

fn strip_in(frames: &[(App, Timestamp)], theme: Theme) -> Vec<u8> {
    let frames = frames.iter().map(|(app, now)| (app, *now));
    quarters(&films(frames, theme))
}

/// Whole windows at a quarter of their size, left to right.
fn quarters(frames: &[Pixmap]) -> Vec<u8> {
    let (fw, fh) = (SIZE.0 / 4, SIZE.1 / 4);
    let gap = 4;
    let width = frames.len() as u32 * (fw + gap) - gap;
    let mut sheet = Pixmap::new(width, fh).expect("sheet");
    for (i, frame) in frames.iter().enumerate() {
        sheet.draw_pixmap(
            0,
            0,
            frame.as_ref(),
            &tiny_skia::PixmapPaint {
                quality: tiny_skia::FilterQuality::Bilinear,
                ..tiny_skia::PixmapPaint::default()
            },
            Transform::from_row(0.25, 0.0, 0.0, 0.25, (i as u32 * (fw + gap)) as f32, 0.0),
            None,
        );
    }
    sheet.encode_png().expect("png")
}

/// Ember chosen in Midnight: every color on its way, from the choice to the end.
fn theme_glide() -> Vec<u8> {
    let mut app = app(false);
    app.tab = Tab::System;
    app.system.page = Page::Window;
    let mut tokens = Tokens::builtin();
    app.colors(&tokens, LATER);
    let mut app = themed(&app, 4);
    let whole = tokens.beats(tokens.motion.look.glide_beats).as_micros() as u64;
    let frames: Vec<Pixmap> = (0..6)
        .map(|i| {
            let now = LATER + std::time::Duration::from_micros(whole * i / 5);
            if let Some(colors) = app.colors(&tokens, now) {
                tokens.wear(&colors);
            }
            shot(&app, Theme::Dark).raster(&tokens)
        })
        .collect();
    assert!(!app.animating(&tokens, LATER + std::time::Duration::from_secs(9)));
    quarters(&frames)
}

/// Frames of the Island's motions: the strip along the window's top at
/// full size, as wide as the Island may open, one frame under another, at even times.
fn island_strip(frames: &[(App, Timestamp)], theme: Theme) -> Vec<u8> {
    let tokens = Tokens::builtin();
    band_strip(frames, theme, 560, tokens.island.strip() as u32)
}

/// `app` with Ctrl+K pressed at 1 s and `query` typed; `reduced`, with
/// reduced motion.
fn searching(app: &App, query: &str, reduced: bool) -> App {
    use glint_app::app::{Key, Mods};
    let tokens = Tokens::builtin();
    let size = (f64::from(SIZE.0), f64::from(SIZE.1));
    let mut a = app.clone();
    a.reduced = reduced;
    let ctrl = Mods {
        ctrl: true,
        ..Mods::default()
    };
    let layout = Layout::new(&a, size, &tokens);
    a.update(Msg::Key(Key::Letter('K'), ctrl), ms(1000), &layout, &tokens);
    if !query.is_empty() {
        let layout = Layout::new(&a, size, &tokens);
        a.update(Msg::Text(query.into()), ms(1000), &layout, &tokens);
    }
    a
}

/// The window's top middle, `fw` by `fh` px, at each frame, one under another.
fn band_strip(frames: &[(App, Timestamp)], theme: Theme, fw: u32, fh: u32) -> Vec<u8> {
    let gap = 4;
    let height = frames.len() as u32 * (fh + gap) - gap;
    let mut sheet = Pixmap::new(fw, height).expect("sheet");
    let x0 = (SIZE.0 - fw) / 2;
    let frames = frames.iter().map(|(app, now)| (app, *now));
    for (i, frame) in films(frames, theme).iter().enumerate() {
        let band = tiny_skia::IntRect::from_xywh(x0 as i32, 0, fw, fh).expect("band");
        let cut = frame.clone_rect(band).expect("cut");
        sheet.draw_pixmap(
            0,
            (i as u32 * (fh + gap)) as i32,
            cut.as_ref(),
            &tiny_skia::PixmapPaint::default(),
            Transform::identity(),
            None,
        );
    }
    sheet.encode_png().expect("png")
}

/// The part `r` of the window at each frame, `zoom` times its size, left to right.
fn crop_strip(frames: &[(App, Timestamp)], theme: Theme, r: Rect, zoom: u32) -> Vec<u8> {
    let cuts: Vec<(App, Timestamp, Rect)> = frames
        .iter()
        .map(|(app, now)| (app.clone(), *now, r))
        .collect();
    crop_sheet(&cuts, theme, zoom)
}

/// Each frame's own part of the window, `zoom` times its size, left to right, top
/// aligned.
fn crop_sheet(frames: &[(App, Timestamp, Rect)], theme: Theme, zoom: u32) -> Vec<u8> {
    let gap = 4;
    let sized = |r: &Rect| (r.w.ceil() as u32, r.h.ceil() as u32);
    let width = frames
        .iter()
        .map(|(.., r)| sized(r).0 * zoom + gap)
        .sum::<u32>()
        - gap;
    let height = frames.iter().map(|(.., r)| sized(r).1 * zoom).max();
    let mut sheet = Pixmap::new(width, height.unwrap_or(1)).expect("sheet");
    let mut x = 0;
    let films = films(frames.iter().map(|(app, now, _)| (app, *now)), theme);
    for ((.., r), frame) in frames.iter().zip(&films) {
        let (cw, ch) = sized(r);
        let cut = tiny_skia::IntRect::from_xywh(r.x as i32, r.y as i32, cw, ch).expect("cut");
        let cut = frame.clone_rect(cut).expect("cut");
        let z = zoom as f32;
        sheet.draw_pixmap(
            0,
            0,
            cut.as_ref(),
            &tiny_skia::PixmapPaint {
                quality: tiny_skia::FilterQuality::Nearest,
                ..tiny_skia::PixmapPaint::default()
            },
            Transform::from_row(z, 0.0, 0.0, z, x as f32, 0.0),
            None,
        );
        x += cw * zoom + gap;
    }
    sheet.encode_png().expect("png")
}

/// Where `target` is on `app`'s window.
fn place(app: &App, target: glint_app::view::Target) -> Rect {
    let tokens = Tokens::builtin();
    let layout = Layout::new(app, (f64::from(SIZE.0), f64::from(SIZE.1)), &tokens);
    layout
        .regions()
        .iter()
        .rev()
        .find(|(_, t)| *t == target)
        .map(|(r, _)| *r)
        .expect("placed")
}

/// A switch pressed and let go: the hand comes onto System's cursor
/// switch (on), presses at 1 s, which turns it off, and lets go 100 ms later; twice
/// its size. Its thumb stretches toward off while pressed and glides there.
fn touch_press() -> Vec<u8> {
    use glint_app::view::Target;
    let tokens = Tokens::builtin();
    let mut a = system_in_use();
    a.system.page = Page::Video;
    let r = place(&a, Target::Cursor);
    let size = (f64::from(SIZE.0), f64::from(SIZE.1));
    let layout = Layout::new(&a, size, &tokens);
    a.update(
        Msg::Pointer(r.center().0, r.center().1),
        ms(900),
        &layout,
        &tokens,
    );
    a.update(Msg::Press, ms(1000), &layout, &tokens);
    let pressed = a.clone();
    a.update(Msg::Release, ms(1100), &layout, &tokens);
    let mut frames = vec![(pressed.clone(), ms(1000))];
    frames.extend([1040, 1090].map(|t| (pressed.clone(), ms(t))));
    frames.extend([1130, 1180, 1250, 1400].map(|t| (a.clone(), ms(t))));
    let pad = tokens.space.md;
    crop_strip(
        &frames,
        Theme::Dark,
        Rect::new(r.x - pad, r.y - pad, r.w + 2.0 * pad, r.h + 2.0 * pad),
        2,
    )
}

/// Clips' starred filter chosen, then let go: its chosen ground fades in
/// and out on the touch spring, the shell's keep step run each frame as it is live.
fn chip_lit() -> Vec<u8> {
    use glint_app::view::Target;
    let tokens = Tokens::builtin();
    let mut a = app(false);
    a.tab = Tab::Clips;
    library(&mut a);
    a.frame(ms(500), &tokens);
    let size = (f64::from(SIZE.0), f64::from(SIZE.1));
    let mut fonts = Fonts::embedded();
    let mut kept = |a: &mut App, t: Timestamp| {
        let layout = Layout::new(a, size, &tokens);
        let scene = view(a, &layout, t, &tokens, Theme::Dark, 1.0, &mut fonts);
        a.touch
            .keep(&scene.items, layout.regions(), a.hover, t, &tokens);
    };
    let layout = Layout::new(&a, size, &tokens);
    let chip = layout
        .regions()
        .iter()
        .find(|(_, t)| *t == Target::Starred)
        .map(|(r, _)| *r)
        .expect("the starred chip");
    kept(&mut a, ms(900));
    // Pressed from the keyboard, so the hand's lift does not cover the fade.
    a.focus = Some(Target::Starred);
    let mut frames = Vec::new();
    let press = |a: &mut App, t: u64| {
        let layout = Layout::new(a, size, &tokens);
        let enter = Msg::Key(glint_app::app::Key::Enter, glint_app::app::Mods::default());
        a.update(enter, ms(t), &layout, &tokens);
    };
    press(&mut a, 1000);
    for t in [1000, 1030, 1060, 1100, 1200] {
        kept(&mut a, ms(t));
        frames.push((a.clone(), ms(t)));
    }
    press(&mut a, 1300);
    for t in [1300, 1330, 1360, 1400, 1500] {
        kept(&mut a, ms(t));
        frames.push((a.clone(), ms(t)));
    }
    let pad = tokens.space.sm;
    crop_strip(
        &frames,
        Theme::Dark,
        Rect::new(
            chip.x - pad,
            chip.y - pad,
            chip.w + 2.0 * pad,
            chip.h + 2.0 * pad,
        ),
        3,
    )
}

/// The arrangement popover fading in as it grows from
/// `motion.library.arrange_from` about the sort control's corner, then out, at 0,
/// 40, 80, 120 and 200 ms each way.
fn sort_popover() -> Vec<u8> {
    let tokens = Tokens::builtin();
    let mut a = app(false);
    a.tab = Tab::Clips;
    library(&mut a);
    a.frame(ms(500), &tokens);
    let size = (f64::from(SIZE.0), f64::from(SIZE.1));
    let layout = Layout::new(&a, size, &tokens);
    let pop = layout.clips.arranger.expect("laid out").rect;
    let sort = layout.clips.arrange;
    let mut frames = Vec::new();
    a.arranger
        .set_open(true, &a.clips.prefs.clone(), ms(1000), &tokens);
    for t in [1000, 1040, 1080, 1120, 1200] {
        frames.push((a.clone(), ms(t)));
    }
    a.arranger
        .set_open(false, &a.clips.prefs.clone(), ms(1300), &tokens);
    for t in [1300, 1340, 1380, 1420, 1500] {
        frames.push((a.clone(), ms(t)));
    }
    let pad = tokens.space.sm;
    let x = pop.x - pad;
    crop_strip(
        &frames,
        Theme::Dark,
        Rect::new(
            x,
            sort.y - pad,
            sort.x + sort.w + pad - x,
            pop.y + pop.h + pad - sort.y + pad,
        ),
        1,
    )
}

/// The export panel growing to Discord's caps and shrinking from them:
/// MP4 to Discord, then Discord to X, chosen from the keyboard; frames at 0, 40,
/// 80, 140, 250 and 500 ms each way.
fn panel_grow() -> Vec<u8> {
    use glint_app::view::Target;
    let tokens = Tokens::builtin();
    let mut a = app(false);
    editing(&mut a);
    a.render_to = Some(2);
    a.editor.as_mut().expect("editor").panel = true;
    let size = (f64::from(SIZE.0), f64::from(SIZE.1));
    let choose = |a: &mut App, n: usize, t: u64| {
        a.focus = Some(Target::RenderTo(n));
        let layout = Layout::new(a, size, &tokens);
        let enter = Msg::Key(glint_app::app::Key::Enter, glint_app::app::Mods::default());
        a.update(enter, ms(t), &layout, &tokens);
    };
    // Seen first without caps: X offers one.
    choose(&mut a, 3, 500);
    let mut frames = Vec::new();
    choose(&mut a, 1, 1000);
    let tall = Layout::new(&a, size, &tokens)
        .clips
        .player
        .as_ref()
        .and_then(|p| p.panel.clone())
        .expect("the panel")
        .rect;
    for t in [1000, 1040, 1080, 1140, 1250, 1500] {
        frames.push((a.clone(), ms(t)));
    }
    choose(&mut a, 3, 2000);
    for t in [2000, 2040, 2080, 2140, 2250, 2500] {
        frames.push((a.clone(), ms(t)));
    }
    let pad = tokens.space.md;
    crop_strip(
        &frames,
        Theme::Dark,
        Rect::new(
            tall.x - pad,
            tall.y - pad,
            tall.w + 2.0 * pad,
            tall.h + 2.0 * pad,
        ),
        1,
    )
}

/// The export panel open as the page changes: closed at once, its picture
/// goes from where it was, settling a little into itself as it fades, while Studio
/// comes in under it; frames at 0, 20, 40, 70, 110 and 200 ms.
/// the export page comes in over the editor on its spring, the picture
/// carried to its stage as the editor's chrome leaves and the columns come in from
/// their sides; then Escape takes it back the same way.
fn export_page_motion() -> Vec<u8> {
    use glint_app::app::{Key, Mods};
    let tokens = Tokens::builtin();
    let mut a = app(false);
    editing(&mut a);
    let size = (f64::from(SIZE.0), f64::from(SIZE.1));
    a.focus = Some(Control::ExportPage);
    let layout = Layout::new(&a, size, &tokens);
    let enter = Msg::Key(Key::Enter, Mods::default());
    a.update(enter, ms(1000), &layout, &tokens);
    assert!(a.editor.as_ref().expect("editor").page, "it opened");
    let mut frames: Vec<(App, Timestamp)> = [1000, 1040, 1080, 1140, 1250, 1500]
        .into_iter()
        .map(|t| (a.clone(), ms(t)))
        .collect();
    let layout = Layout::new(&a, size, &tokens);
    a.update(
        Msg::Key(Key::Escape, Mods::default()),
        ms(2000),
        &layout,
        &tokens,
    );
    assert!(!a.editor.as_ref().expect("editor").page, "it closed");
    frames.extend(
        [2000, 2040, 2080, 2140, 2250, 2500]
            .into_iter()
            .map(|t| (a.clone(), ms(t))),
    );
    strip(&frames)
}

/// A 4:3 game's picture, squeezed: a ball in it is an egg until it is stretched. In the
/// middle of a 16:9 clip, black beside it, or the whole of a clip its own shape.
fn squeezed(plain: bool) -> Picture {
    let (w, h, bar) = if plain { (240, 180, 0) } else { (320, 180, 40) };
    let data = (0..w * h).flat_map(|i| {
        let (x, y) = ((i % w) as i32 - bar, (i / w) as i32);
        let ball = (f64::from(x - 120) / 45.0).powi(2) + (f64::from(y - 90) / 60.0).powi(2);
        match x {
            _ if !(0..240).contains(&x) => [0, 0, 0, 255],
            _ if ball < 1.0 => [90, 190, 250, 255],
            _ if (x / 20 + y / 20) % 2 == 0 => [120, 90, 50, 255],
            _ => [150, 115, 70, 255],
        }
    });
    Picture {
        key: 0x5ca1e + u64::from(plain),
        width: w,
        height: h,
        bgra: data.collect::<Vec<u8>>().into(),
    }
}

/// Smart Scale: a squeezed picture goes out to the frame's edges on its spring as
/// its button is pressed, and back at the next press; `plain`, a clip with no bars
/// widens instead. Frames at 0, 40, 80, 140, 250 and 500 ms, each way.
fn smart_scale(plain: bool) -> Vec<u8> {
    use glint_app::app::{Key, Mods};
    let tokens = Tokens::builtin();
    let mut a = app(false);
    editing(&mut a);
    let picture = squeezed(plain);
    a.player_frame = Some(picture.clone());
    a.pictured = Some(Timestamp::ZERO);
    let e = a.editor.as_mut().expect("editor");
    e.clip_frame = if plain { (1280, 960) } else { (2560, 1440) };
    e.bars = Some(if plain { (0.0, 0.0) } else { (0.125, 0.0) });
    for (_, film) in &mut e.film {
        *film = picture.clone();
    }
    a.frame(ms(900), &tokens);
    let size = (f64::from(SIZE.0), f64::from(SIZE.1));
    let mut frames = Vec::new();
    for from in [1000, 2000] {
        let layout = Layout::new(&a, size, &tokens);
        let press = Msg::Key(Key::Letter('W'), Mods::default());
        a.update(press, ms(from), &layout, &tokens);
        for t in [0, 40, 80, 140, 250, 500] {
            a.frame(ms(from + t), &tokens);
            frames.push((a.clone(), ms(from + t)));
        }
    }
    strip(&frames)
}

/// The offer of a newer Glint: it comes over the window by itself (0 to 300 ms), its
/// update is begun and comes, fails with an ember, and it goes (0 to 300 ms).
fn offer_motion(reduced: bool) -> Vec<u8> {
    use glint_app::app::offer::Came;
    use glint_app::app::{Key, Mods};
    use glint_app::view::Target;
    let tokens = Tokens::builtin();
    let mut a = offering(Update::Not);
    a.reduced = reduced;
    a.offer.open = None;
    a.frame(ms(900), &tokens);
    let size = (f64::from(SIZE.0), f64::from(SIZE.1));
    let mut frames = Vec::new();
    let mut fonts = Fonts::embedded();
    let mut go = |a: &mut App, from: u64, msgs: &[Msg], over: &[u64]| {
        for msg in msgs {
            let layout = Layout::new(a, size, &tokens);
            a.update(msg.clone(), ms(from), &layout, &tokens);
        }
        for t in over {
            let now = ms(from + t);
            a.frame(now, &tokens);
            // What is drawn is what goes, once it is closed.
            let layout = Layout::new(a, size, &tokens);
            view(a, &layout, now, &tokens, Theme::Dark, 1.0, &mut fonts);
            frames.push((a.clone(), now));
        }
    };
    let found = Msg::Newer {
        tag: "v1.3.0".into(),
        ask: true,
    };
    go(&mut a, 1000, &[found], &[0, 40, 80, 150, 300]);
    let card = Layout::new(&a, size, &tokens).offer.expect("offered").card;
    let order = Layout::new(&a, size, &tokens).order;
    let (r, _) = order
        .iter()
        .find(|(_, t)| *t == Target::Update)
        .expect("shown");
    let (x, y) = r.center();
    go(
        &mut a,
        2000,
        &[Msg::Pointer(x, y), Msg::Press, Msg::Release],
        &[100],
    );
    let came = |came| [Msg::Update(came)];
    go(&mut a, 2400, &came(Came::Share(0.6)), &[100]);
    go(&mut a, 3000, &came(Came::Failed), &[0, 100, 300, 900]);
    let escape = Msg::Key(Key::Escape, Mods::default());
    go(&mut a, 5000, &[escape], &[0, 40, 80, 150, 300]);
    let pad = tokens.space.xl;
    let around = Rect::new(
        card.x - pad,
        card.y - pad,
        card.w + 2.0 * pad,
        card.h + 2.0 * pad,
    );
    crop_strip(&frames, Theme::Dark, around, 1)
}

/// The export page's settings as they start and stop mattering: H.264 chosen for a
/// file, at 0, 30, 60, 100, 160 and 250 ms, then its own format again, as long.
fn export_outs() -> Vec<u8> {
    let tokens = Tokens::builtin();
    let mut a = app(false);
    editing(&mut a);
    a.editor.as_mut().expect("editor").page = true;
    a.frame(ms(500), &tokens);
    let size = (f64::from(SIZE.0), f64::from(SIZE.1));
    let mut frames = Vec::new();
    let mut whole = Rect::default();
    for (i, codec) in [Some(Codec::H264), None].into_iter().enumerate() {
        let t = 1000 * (i as u64 + 1);
        let layout = Layout::new(&a, size, &tokens);
        let r = layout.clips.player.as_ref().and_then(|p| p.page.as_ref());
        let r = r.expect("the page").panel.formats.clone();
        let (x, y) = r
            .iter()
            .find(|(c, _)| *c == codec)
            .expect("offered")
            .1
            .center();
        a.update(Msg::Pointer(x, y), ms(t - 300), &layout, &tokens);
        a.update(Msg::Press, ms(t), &layout, &tokens);
        a.update(Msg::Release, ms(t), &layout, &tokens);
        assert_eq!(a.output.codec, codec);
        let now = Layout::new(&a, size, &tokens);
        let panel = now
            .clips
            .player
            .and_then(|p| p.page)
            .expect("the page")
            .panel
            .rect;
        if panel.h > whole.h {
            whole = panel;
        }
        for d in [0, 30, 60, 100, 160, 250] {
            frames.push((a.clone(), ms(t + d)));
        }
    }
    crop_strip(&frames, Theme::Dark, whole, 1)
}

fn panel_away() -> Vec<u8> {
    use glint_app::app::{Key, Mods};
    let tokens = Tokens::builtin();
    let mut a = app(false);
    editing(&mut a);
    a.editor.as_mut().expect("editor").panel = true;
    let size = (f64::from(SIZE.0), f64::from(SIZE.1));
    let rect = Layout::new(&a, size, &tokens)
        .clips
        .player
        .as_ref()
        .and_then(|p| p.panel.clone())
        .expect("the panel")
        .rect;
    // Drawn once, as the window would, so what it showed is kept.
    let mut fonts = Fonts::embedded();
    let layout = Layout::new(&a, size, &tokens);
    let _ = view(&a, &layout, ms(1000), &tokens, Theme::Dark, 1.0, &mut fonts);
    let ctrl = Mods {
        ctrl: true,
        ..Mods::default()
    };
    a.update(Msg::Key(Key::Digit(1), ctrl), ms(1000), &layout, &tokens);
    let frames: Vec<(App, Timestamp)> = [1000, 1020, 1040, 1070, 1110, 1200]
        .into_iter()
        .map(|t| (a.clone(), ms(t)))
        .collect();
    let pad = tokens.space.md;
    crop_strip(
        &frames,
        Theme::Dark,
        Rect::new(
            rect.x - pad,
            rect.y - pad,
            rect.w + 2.0 * pad,
            rect.h + 2.0 * pad,
        ),
        1,
    )
}

/// A failed export's ember: the service refuses an export with the panel
/// open; frames at 0, 100, 200, 400, 750 and 1500 ms. The panel's export and the
/// head row's button warm, flare, and rest warm.
fn export_ember(theme: Theme) -> Vec<u8> {
    use glint_core::ipc::{Failure, Response};
    let tokens = Tokens::builtin();
    let mut a = app(false);
    editing(&mut a);
    let size = (f64::from(SIZE.0), f64::from(SIZE.1));
    {
        let e = a.editor.as_mut().expect("editor");
        e.panel = true;
        let _ = e.export_request(None);
    }
    let layout = Layout::new(&a, size, &tokens);
    let player = layout.clips.player.as_ref().expect("player");
    let panel = player.panel.clone().expect("the panel").rect;
    let button = player.export_button;
    let id = a.editor.as_ref().expect("editor").id.clone();
    let failed = Msg::ExportAnswer(id, Response::Failed(Failure::Busy));
    a.update(failed, ms(1000), &layout, &tokens);
    let mut frames = Vec::new();
    for t in [1000, 1100, 1200, 1400, 1750, 2500] {
        frames.push((a.clone(), ms(t)));
    }
    let pad = tokens.space.lg;
    let (left, top) = (button.x.min(panel.x) - pad, button.y - pad);
    crop_strip(
        &frames,
        theme,
        Rect::new(
            left,
            top,
            panel.x + panel.w + pad - left,
            panel.y + panel.h + pad - top,
        ),
        1,
    )
}

/// A slider's bar growing to the hand and again when held: the hand
/// comes onto the overlay page's first slider at 0 ms, presses at 300 and lets go
/// and leaves at 600; frames at 0, 30, 60, 300, 330, 360, 600, 640 and 700 ms.
fn slider_grip() -> Vec<u8> {
    let tokens = Tokens::builtin();
    let mut a = system_in_use();
    a.system.page = Page::Overlay;
    let size = (f64::from(SIZE.0), f64::from(SIZE.1));
    let layout = Layout::new(&a, size, &tokens);
    let (r, slider) = layout
        .regions()
        .iter()
        .find(|(_, t)| t.is_slider())
        .copied()
        .expect("a slider");
    let mut frames = Vec::new();
    let mut at = |a: &mut App, hover: Control, pressed: Option<Control>, t: u64, shots: &[u64]| {
        a.hover = hover;
        a.pressed = pressed;
        glint_app::keyed::grip(&mut a.grips, hover, pressed, ms(t), &tokens, false);
        for s in shots {
            frames.push((a.clone(), ms(*s)));
        }
    };
    at(&mut a, slider, None, 1000, &[1000, 1030, 1060]);
    at(&mut a, slider, Some(slider), 1300, &[1300, 1330, 1360]);
    at(&mut a, Control::None, None, 1600, &[1600, 1640, 1700]);
    let pad = tokens.space.md;
    crop_strip(
        &frames,
        Theme::Dark,
        Rect::new(r.x - pad, r.y - pad, r.w + 2.0 * pad, r.h + 2.0 * pad),
        2,
    )
}

/// A selected piece's trim handle, as a slider's bar grows:
/// the hand comes onto the head's handle at 0 ms, holds it at 300 and leaves at
/// 600; frames at 0, 30 and 60 ms after each. Zoomed twice.
fn trim_grip() -> Vec<u8> {
    let tokens = Tokens::builtin();
    let mut a = app(false);
    editing(&mut a);
    {
        let e = a.editor.as_mut().expect("editor");
        e.change(|l, g| l.razor(6_000_000, g));
        e.change(|l, g| l.razor(14_000_000, g));
        e.selected = Some(1);
    }
    let size = (f64::from(SIZE.0), f64::from(SIZE.1));
    let layout = Layout::new(&a, size, &tokens);
    let player = layout.clips.player.as_ref().expect("player");
    let (_, r) = *player.trims.iter().find(|(t, _)| !*t).expect("the head's");
    let film = player.film;
    let handle = Control::Trim(false);
    let mut frames = Vec::new();
    let mut at = |a: &mut App, hover: Control, pressed: Option<Control>, t: u64, shots: &[u64]| {
        a.hover = hover;
        a.pressed = pressed;
        glint_app::keyed::grip(&mut a.grips, hover, pressed, ms(t), &tokens, false);
        for s in shots {
            frames.push((a.clone(), ms(*s)));
        }
    };
    at(&mut a, handle, None, 1000, &[1000, 1030, 1060]);
    at(&mut a, handle, Some(handle), 1300, &[1300, 1330, 1360]);
    at(&mut a, Control::None, None, 1600, &[1600, 1640, 1700]);
    let pad = tokens.space.md;
    crop_strip(
        &frames,
        Theme::Dark,
        Rect::new(
            r.x - 2.0 * pad,
            film.y - pad,
            r.w + 4.0 * pad,
            film.h + 2.0 * pad,
        ),
        2,
    )
}

/// The keyboard's ring gliding: Tab from the star filter to the first
/// card at 0 ms, then on to the next at 300; frames at 0, 25, 50, 100 and 200 ms
/// after each.
fn focus_glide() -> Vec<u8> {
    use glint_app::app::{Key, Mods};
    let tokens = Tokens::builtin();
    let mut a = app(false);
    a.tab = Tab::Clips;
    library(&mut a);
    a.frame(ms(500), &tokens);
    let size = (f64::from(SIZE.0), f64::from(SIZE.1));
    let layout = Layout::new(&a, size, &tokens);
    a.focus = Some(Control::Starred);
    a.ring.watch(
        a.focus,
        |t| layout.ringed(Tab::Clips, t, &tokens).map(|(r, _)| r),
        ms(900),
        &tokens,
        false,
    );
    let mut frames = Vec::new();
    for t in [1000, 1300] {
        let layout = Layout::new(&a, size, &tokens);
        a.update(Msg::Key(Key::Tab, Mods::default()), ms(t), &layout, &tokens);
        for d in [0, 25, 50, 100, 200] {
            frames.push((a.clone(), ms(t + d)));
        }
    }
    let top = layout
        .order
        .iter()
        .find(|(_, t)| *t == Control::Starred)
        .map(|(r, _)| r.y)
        .expect("the star filter");
    let pad = tokens.space.md;
    crop_strip(
        &frames,
        Theme::Dark,
        Rect::new(0.0, top - pad, size.0, size.1 * 0.42),
        1,
    )
}

/// The keyboard's ring round System's controls as they are drawn: a
/// switch's pill, a typed field whole with its chevron, a changed setting's mark
/// round its glyph, the overlay's canvas at its own corners, and its play button
/// round.
fn focus_shapes() -> Vec<u8> {
    let tokens = Tokens::builtin();
    let size = (f64::from(SIZE.0), f64::from(SIZE.1));
    let pad = tokens.space.lg;
    let around = |r: Rect| Rect::new(r.x - pad, r.y - pad, r.w + 2.0 * pad, r.h + 2.0 * pad);
    let mut a = app(false);
    a.tab = Tab::System;
    a.connected = true;
    a.config.encode.bitrate_kbps = 24_000;
    let on = |a: &App, page: Page, target: Control| {
        let mut a = a.clone();
        a.system.page = page;
        a.focus = Some(target);
        let layout = Layout::new(&a, size, &tokens);
        let (r, _) = layout
            .ringed(Tab::System, target, &tokens)
            .expect("on the page");
        (a, ms(5_000), around(r))
    };
    let switch = Page::ALL
        .into_iter()
        .find_map(|page| {
            let mut b = a.clone();
            b.system.page = page;
            let l = Layout::new(&b, size, &tokens);
            l.system.switches.first().map(|(t, _)| (page, *t))
        })
        .expect("a switch");
    let bitrate = Control::Field(Field::Bitrate);
    let page = Page::ALL
        .into_iter()
        .find(|page| {
            let mut b = a.clone();
            b.system.page = *page;
            Layout::new(&b, size, &tokens)
                .system
                .field(Field::Bitrate)
                .is_some()
        })
        .expect("bitrate's page");
    let mut b = a.clone();
    b.system.page = page;
    let mark = Layout::new(&b, size, &tokens)
        .system
        .marks
        .iter()
        .position(|m| m.targets.contains(&bitrate))
        .expect("marked");
    let frames = [
        on(&a, switch.0, switch.1),
        on(&a, page, bitrate),
        on(&a, page, Control::Reset(mark)),
        on(&a, Page::Overlay, Control::Corner(a.overlay.corner)),
        on(&a, Page::Overlay, Control::PlayOverlay),
    ];
    crop_sheet(&frames, Theme::Dark, 1)
}

/// A card's beads coming with its lift: the hand comes onto the first
/// card at 0 ms and moves to the second at 400; frames at 0, 30, 60, 100 and 200 ms
/// after each.
fn card_lens() -> Vec<u8> {
    let tokens = Tokens::builtin();
    let mut a = app(false);
    a.tab = Tab::Clips;
    library(&mut a);
    a.clips.selected = None;
    a.frame(ms(500), &tokens);
    let size = (f64::from(SIZE.0), f64::from(SIZE.1));
    let layout = Layout::new(&a, size, &tokens);
    let cards: Vec<Rect> = layout
        .regions()
        .iter()
        .filter(|(_, t)| matches!(t, Control::Card(_)))
        .map(|(r, _)| *r)
        .collect();
    let (first, second) = (cards[0], cards[1]);
    let mut frames = Vec::new();
    for (card, t) in [(first, 1000), (second, 1400)] {
        let layout = Layout::new(&a, size, &tokens);
        let (x, y) = card.center();
        a.update(Msg::Pointer(x, y), ms(t), &layout, &tokens);
        for d in [0, 30, 60, 100, 200] {
            frames.push((a.clone(), ms(t + d)));
        }
    }
    let pad = tokens.space.md;
    crop_strip(
        &frames,
        Theme::Dark,
        Rect::new(
            first.x - pad,
            first.y - pad,
            second.x + second.w - first.x + 2.0 * pad,
            first.h * 0.5,
        ),
        1,
    )
}

/// A clip closed: its controls and timeline go down and out, and its picture back to its
/// card. At 0, 40, 80, 120, 180, 220 and 260 ms.
fn clip_closing(reduced: bool) -> Vec<u8> {
    let tokens = Tokens::builtin();
    let mut a = app(false);
    a.tab = Tab::Clips;
    a.reduced = reduced;
    library(&mut a);
    let size = (f64::from(SIZE.0), f64::from(SIZE.1));
    let entry = a.clips.index.entries[1].clone();
    a.clips.open(&entry.id, Rect::default(), false, ms(0));
    editor_for(&mut a, &entry);
    let layout = Layout::new(&a, size, &tokens);
    let escape = Msg::Key(glint_app::app::Key::Escape, glint_app::app::Mods::default());
    a.update(escape, ms(5000), &layout, &tokens);
    let mut frames = Vec::new();
    for t in [0, 40, 80, 120, 180, 220, 260] {
        a.frame(ms(5000 + t), &tokens);
        frames.push((a.clone(), ms(5000 + t)));
    }
    strip(&frames)
}

/// The hand along a card's beads: on each of the four from the card, at 0, 40, 100
/// and 250 ms, and 40 and 250 ms after the last let go.
fn card_beads(theme: Theme, exports: bool) -> Vec<u8> {
    let tokens = Tokens::builtin();
    let mut a = app(false);
    a.tab = Tab::Clips;
    library(&mut a);
    if exports {
        a.clips.query.kind = glint_core::library::Kind::Export;
        for e in &mut a.clips.index.entries {
            e.kind = glint_core::library::Kind::Export;
        }
    }
    a.clips.selected = None;
    a.frame(ms(500), &tokens);
    let size = (f64::from(SIZE.0), f64::from(SIZE.1));
    let card = Layout::new(&a, size, &tokens).clips.spots[1].rect;
    let go = |a: &mut App, (x, y): (f64, f64), t: u64| {
        let layout = Layout::new(a, size, &tokens);
        a.update(Msg::Pointer(x, y), ms(t), &layout, &tokens);
    };
    go(&mut a, card.center(), 1000);
    let lens = Layout::new(&a, size, &tokens)
        .clips
        .lens
        .expect("under the hand");
    let mut frames = Vec::new();
    for (i, (r, _)) in lens.buttons().into_iter().enumerate() {
        let t = 2000 + 1000 * i as u64;
        go(&mut a, r.center(), t);
        for d in [0, 40, 100, 250] {
            frames.push((a.clone(), ms(t + d)));
        }
    }
    go(&mut a, card.center(), 6000);
    for d in [40, 250] {
        frames.push((a.clone(), ms(6000 + d)));
    }
    let pad = tokens.space.sm;
    let r = lens.rect;
    let r = Rect::new(r.x - pad, r.y - pad, r.w + 2.0 * pad, r.h + 2.0 * pad);
    crop_strip(&frames, theme, r, 1)
}

/// Studio's selection lens growing out of the source chosen: a source
/// pressed on the canvas at 0 ms; frames at 0, 30, 60, 100 and 200 ms.
fn studio_lens() -> Vec<u8> {
    use glint_app::presence::Open;
    let tokens = Tokens::builtin();
    let mut a = app(false);
    a.config.window.hidden.clear();
    a.studio.selected = None;
    let size = (f64::from(SIZE.0), f64::from(SIZE.1));
    let layout = Layout::new(&a, size, &tokens);
    let source = layout
        .regions()
        .iter()
        .find(|(_, t)| *t == Control::Source(1))
        .map(|(r, _)| *r)
        .expect("the source on the canvas");
    a.pointer = source.center();
    a.studio.selected = Some(1);
    a.presence.watch(
        [Open::Lens(1), Open::Selection(1)],
        a.pointer,
        ms(1000),
        &tokens,
        false,
        false,
    );
    let lens = Layout::new(&a, size, &tokens)
        .studio
        .lens
        .expect("the lens");
    let mut frames = Vec::new();
    for d in [0, 30, 60, 100, 200] {
        frames.push((a.clone(), ms(1000 + d)));
    }
    let pad = tokens.space.lg;
    let (x0, y0) = (source.x.min(lens.x) - pad, source.y.min(lens.y) - pad);
    let (x1, y1) = (
        (source.x + source.w).max(lens.x + lens.w) + pad,
        (source.y + source.h).max(lens.y + lens.h) + pad,
    );
    crop_strip(
        &frames,
        Theme::Dark,
        Rect::new(x0, y0, x1 - x0, (y1 - y0).min(size.1 * 0.5)),
        1,
    )
}

/// the hand comes onto the game's fader and its exact gain comes over the
/// bar; then the hand leaves and it goes. Frames 0 to 125 ms after each.
fn studio_gain() -> Vec<u8> {
    let tokens = Tokens::builtin();
    let mut a = app(false);
    a.config.window.hidden.clear();
    let size = (f64::from(SIZE.0), f64::from(SIZE.1));
    let mut fonts = Fonts::embedded();
    let l = Layout::new(&a, size, &tokens);
    let axis = l.studio.strips[0].axis;
    let away = (l.canvas.x + 10.0, l.canvas.y + 10.0);
    let mut frames = Vec::new();
    for (at, (x, y)) in [(1000, axis.center()), (2000, away)] {
        // Drawn as the window would, so what it showed is kept for its way out.
        let layout = Layout::new(&a, size, &tokens);
        let _ = view(&a, &layout, ms(at), &tokens, Theme::Dark, 1.0, &mut fonts);
        a.update(Msg::Pointer(x, y), ms(at), &layout, &tokens);
        frames.extend([0, 20, 40, 60, 90, 125].map(|d| (a.clone(), ms(at + d))));
    }
    // Around the tag where it settles, and the fader under it.
    let (shown, at) = &frames[5];
    let layout = Layout::new(shown, size, &tokens);
    let scene = view(shown, &layout, *at, &tokens, Theme::Dark, 1.0, &mut fonts);
    let tag = scene
        .items
        .iter()
        .find(|item| matches!(item, Item::Glass { .. }) && item.id() == "gain tag")
        .map(Item::bounds)
        .expect("the tag");
    let pad = tokens.space.md;
    crop_strip(
        &frames,
        Theme::Dark,
        Rect::new(
            tag.x - pad,
            tag.y - pad,
            tag.w + 2.0 * pad,
            axis.y + axis.h - tag.y + 2.0 * pad,
        ),
        2,
    )
}

/// the game's strip put in a track and taken out of it: the chip's chosen
/// ground and its number come and go together on the hand's spring, from the frame
/// of the click. Each frame is kept as the window keeps it (the hand's springs see
/// every scene); frames 0 to 125 ms after each click.
fn studio_route() -> Vec<u8> {
    let tokens = Tokens::builtin();
    let mut a = app(false);
    a.config.window.hidden.clear();
    let size = (f64::from(SIZE.0), f64::from(SIZE.1));
    let mut fonts = Fonts::embedded();
    let mut keep = |a: &mut App, t: u64| {
        let layout = Layout::new(a, size, &tokens);
        let scene = view(a, &layout, ms(t), &tokens, Theme::Dark, 1.0, &mut fonts);
        a.touch
            .keep(&scene.items, layout.regions(), a.hover, ms(t), &tokens);
    };
    let click = |a: &mut App, at: (f64, f64), t: u64| {
        for msg in [Msg::Pointer(at.0, at.1), Msg::Press, Msg::Release] {
            let layout = Layout::new(a, size, &tokens);
            a.update(msg, ms(t), &layout, &tokens);
        }
    };
    let strip = Layout::new(&a, size, &tokens).studio.strips[0];
    let k = (1..=4)
        .find(|k| !a.strips()[0].1.routes(*k))
        .expect("a track");
    let chip = strip.tracks[usize::from(k) - 1];
    keep(&mut a, 100);
    let mut frames = Vec::new();
    for at in [1000, 2000] {
        click(&mut a, chip.center(), at);
        for d in [0, 20, 40, 60, 90, 125] {
            keep(&mut a, at + d);
            frames.push((a.clone(), ms(at + d)));
        }
    }
    let pad = tokens.space.sm;
    let last = strip
        .tracks
        .iter()
        .rfind(|r| r.w > 0.0)
        .expect("a track shown");
    let row = Rect::new(
        strip.tracks[0].x - pad,
        chip.y - pad,
        last.x + last.w - strip.tracks[0].x + 2.0 * pad,
        chip.h + 2.0 * pad,
    );
    crop_strip(&frames, Theme::Dark, row, 2)
}

/// the camera dragged to 5 px left of the canvas's middle; the snap takes
/// it and it glides onto the line as the guide fades in; then, let go, the guide
/// fades out. Frames 0 to 125 ms after the snap takes, then 0 to 125 ms after it is
/// let go.
fn studio_snap() -> Vec<u8> {
    let tokens = Tokens::builtin();
    let mut a = app(false);
    a.config.window.hidden.clear();
    a.studio.selected = Some(1);
    let size = (f64::from(SIZE.0), f64::from(SIZE.1));
    let step = |a: &mut App, msg: Msg, t: u64| {
        let layout = Layout::new(a, size, &tokens);
        a.update(msg, ms(t), &layout, &tokens);
    };
    let state = |a: &App| Layout::new(a, size, &tokens).to_screen(a.studio.layers()[1].dest);
    let canvas = Layout::new(&a, size, &tokens).canvas;
    let middle = canvas.x + canvas.w / 2.0;
    let (x0, y0) = state(&a).center();
    step(&mut a, Msg::Pointer(x0, y0), 100);
    step(&mut a, Msg::Press, 100);
    step(&mut a, Msg::Pointer(x0 - 200.0, y0 - 37.0), 200);
    let free = state(&a);
    let x = x0 - 200.0 + (middle - 5.0) - free.center().0;
    step(&mut a, Msg::Pointer(x, y0 - 37.0), 1000);
    let mut frames: Vec<(App, Timestamp)> = [0, 20, 40, 60, 90, 125]
        .into_iter()
        .map(|d| (a.clone(), ms(1000 + d)))
        .collect();
    step(&mut a, Msg::Release, 2000);
    frames.extend([0, 20, 40, 60, 90, 125].map(|d| (a.clone(), ms(2000 + d))));
    let on = state(&a);
    let pad = tokens.space.xl;
    crop_strip(
        &frames,
        Theme::Dark,
        Rect::new(on.x - pad, on.y - pad, on.w + 2.0 * pad, on.h + 2.0 * pad),
        1,
    )
}

/// Studio's selection let go: the lens goes back into its source and the
/// box lets go of it, from where they were drawn, while the press is already
/// Studio's; frames at 0, 20, 40, 60, 90 and 125 ms.
fn studio_deselect() -> Vec<u8> {
    let tokens = Tokens::builtin();
    let mut a = app(false);
    a.config.window.hidden.clear();
    a.studio.selected = Some(1);
    let size = (f64::from(SIZE.0), f64::from(SIZE.1));
    let layout = Layout::new(&a, size, &tokens);
    let source = layout
        .regions()
        .iter()
        .find(|(_, t)| *t == Control::Source(1))
        .map(|(r, _)| *r)
        .expect("the source on the canvas");
    let lens = layout.studio.lens.expect("the lens");
    a.pointer = source.center();
    let mut fonts = Fonts::embedded();
    // Drawn whole, as it rests.
    view(&a, &layout, ms(900), &tokens, Theme::Dark, 1.0, &mut fonts);
    a.studio.selected = None;
    a.update(
        Msg::Pointer(a.pointer.0, a.pointer.1),
        ms(1000),
        &layout,
        &tokens,
    );
    let frames: Vec<(App, Timestamp)> = [0, 20, 40, 60, 90, 125]
        .into_iter()
        .map(|d| (a.clone(), ms(1000 + d)))
        .collect();
    let pad = tokens.space.lg;
    let (x0, y0) = (source.x.min(lens.x) - pad, source.y.min(lens.y) - pad);
    let (x1, y1) = (
        (source.x + source.w).max(lens.x + lens.w) + pad,
        (source.y + source.h).max(lens.y + lens.h) + pad,
    );
    crop_strip(
        &frames,
        Theme::Dark,
        Rect::new(x0, y0, x1 - x0, (y1 - y0).min(size.1 * 0.5)),
        1,
    )
}

/// The first start: the intro's mark goes as the welcome comes, and its glint flies on
/// as the star that leads.
fn welcome_enter(reduced: bool) -> Vec<u8> {
    let tokens = Tokens::builtin();
    let mut a = welcome(FirstRun::Hello, 32);
    a.reduced = reduced;
    a.begin_intro();
    let from = ms(1000);
    a.frame(from, &tokens);
    let layout = Layout::new(&a, a.tour.size, &tokens);
    a.update(Msg::Status(Box::new(status())), from, &layout, &tokens);
    let whole = glint_ui::motions::intro_frames::settled(&tokens, reduced).as_millis() as u64;
    let at: Vec<u64> = [0, 120, 240, 360, 480, 720, 1000, 1600]
        .map(|t| whole + t)
        .into();
    let seen = played(&mut a, from, &at);
    assert!(a.intro.is_none(), "the welcome has taken over");
    strip(&seen)
}

/// Enter pressed on `a` at a second, and what it does by `at`, milliseconds after.
fn welcome_next(mut a: App, at: &[u64], theme: Theme) -> (App, Vec<u8>) {
    use glint_app::app::{Key, Mods};
    let tokens = Tokens::builtin();
    let layout = Layout::new(&a, a.tour.size, &tokens);
    a.update(
        Msg::Key(Key::Enter, Mods::default()),
        ms(9000),
        &layout,
        &tokens,
    );
    let seen = played(&mut a, ms(9000), at);
    let sheet = strip_in(&seen, theme);
    (a, sheet)
}

/// One question goes as the next comes, and the ring is answered further.
fn welcome_question() -> Vec<u8> {
    let mut a = welcome(FirstRun::Ask, 32);
    a.step_at = ms(5000);
    played(&mut a, ms(5000), &[3990]);
    let (a, sheet) = welcome_next(a, &[0, 120, 240, 360, 500, 700, 1000], Theme::Dark);
    assert_eq!(a.tour.question, 1);
    sheet
}

/// The star does what a step of the guide asks for.
fn welcome_act(title: &str, at: &[u64]) -> Vec<u8> {
    let mut a = guide(title, ms(5000), SIZE);
    played(&mut a, ms(5000), &[3990]);
    let (a, sheet) = welcome_next(a, at, Theme::Dark);
    let done = a.tour.walk.as_ref().is_some_and(|w| w.done.is_some());
    assert!(done, "{title} is done");
    sheet
}

/// The lights stand alone between two chapters, the next one's name on them.
fn welcome_chapter(reduced: bool) -> Vec<u8> {
    let tokens = Tokens::builtin();
    let mut a = guide(s::TOUR_FIND, ms(5000), SIZE);
    a.reduced = reduced;
    played(&mut a, ms(5000), &[3990]);
    let edit = glint_app::tour::steps::Chapter::Edit.first();
    let walk = a.tour.walk.as_mut().expect("the guide's walk");
    walk.practice.app.reduced = reduced;
    walk.go(edit, ms(9000), &tokens);
    let seen = played(&mut a, ms(9000), &[0, 150, 300, 450, 700, 1050, 1250, 1600]);
    strip(&seen)
}

/// The welcome ends: its last page goes as the window under it comes.
fn welcome_end(theme: Theme) -> Vec<u8> {
    let mut a = guide(s::TOUR_END, ms(5000), SIZE);
    a.tab = Tab::Clips;
    library(&mut a);
    played(&mut a, ms(5000), &[3990]);
    let (a, sheet) = welcome_next(a, &[0, 80, 160, 240, 320, 420, 560, 750], theme);
    assert_eq!(a.first_run, None, "it is over");
    sheet
}

/// The welcome opened again from General, over a window that is light.
fn welcome_again() -> Vec<u8> {
    let tokens = Tokens::builtin();
    let mut a = app(false);
    a.tab = Tab::System;
    a.system.page = Page::General;
    let size = (f64::from(SIZE.0), f64::from(SIZE.1));
    a.tour.size = size;
    played(&mut a, ms(5000), &[990]);
    let layout = Layout::new(&a, size, &tokens);
    let guide = layout.regions().iter().find(|(_, t)| *t == Control::Guide);
    let (x, y) = guide.expect("on General").0.center();
    for msg in [Msg::Pointer(x, y), Msg::Press, Msg::Release] {
        a.update(msg, ms(6000), &layout, &tokens);
    }
    assert_eq!(a.first_run, Some(FirstRun::Hello));
    let seen = played(&mut a, ms(6000), &[0, 100, 200, 300, 400, 500, 700, 1000]);
    strip_in(&seen, Theme::Light)
}

/// A field's menu put away with Escape: it shrinks back toward its field
/// and fades, from where it was drawn, faster than it came; frames over the constant
/// tier.
fn menu_close() -> Vec<u8> {
    use glint_app::app::{Key, Mods};
    use glint_app::view::Target;
    let tokens = Tokens::builtin();
    let mut a = system_in_use();
    a.system.page = Page::Encoder;
    let field = place(&a, Target::Field(Field::Encoder));
    let size = (f64::from(SIZE.0), f64::from(SIZE.1));
    let layout = Layout::new(&a, size, &tokens);
    let (x, y) = field.center();
    a.update(Msg::Pointer(x, y), ms(500), &layout, &tokens);
    a.update(Msg::Press, ms(1000), &layout, &tokens);
    let layout = Layout::new(&a, size, &tokens);
    a.update(Msg::Release, ms(1000), &layout, &tokens);
    let open = Layout::new(&a, size, &tokens);
    let menu = open.menu.as_ref().map(|m| m.rect).expect("menu");
    let mut fonts = Fonts::embedded();
    view(&a, &open, ms(1500), &tokens, Theme::Dark, 1.0, &mut fonts);
    a.update(
        Msg::Key(Key::Escape, Mods::default()),
        ms(1500),
        &open,
        &tokens,
    );
    assert!(a.menu.is_none(), "the menu closed");
    let pad = tokens.space.md;
    let x0 = menu.x.min(field.x) - pad;
    let y0 = menu.y.min(field.y) - pad;
    let x1 = (menu.x + menu.w).max(field.x + field.w) + pad;
    let y1 = (menu.y + menu.h).max(field.y + field.h) + pad;
    let length = tokens.beats(tokens.tiers.constant.max_beats);
    let frames: Vec<(App, Timestamp)> = times(1500, length)
        .into_iter()
        .map(|t| (a.clone(), t))
        .collect();
    crop_strip(&frames, Theme::Dark, Rect::new(x0, y0, x1 - x0, y1 - y0), 1)
}

/// A changed setting's dot growing into the glyph that puts it back: the
/// hand comes onto it at 0 ms and leaves at 300; frames at 0, 30, 60 and 120 ms
/// after each.
fn reset_mark() -> Vec<u8> {
    let tokens = Tokens::builtin();
    let mut a = system_in_use();
    a.config.buffer.seconds += 30;
    let size = (f64::from(SIZE.0), f64::from(SIZE.1));
    // The first page with a changed setting.
    let mark = Page::ALL
        .into_iter()
        .find_map(|page| {
            a.system.page = page;
            Layout::new(&a, size, &tokens)
                .regions()
                .iter()
                .find(|(_, t)| matches!(t, Control::Reset(_)))
                .map(|(r, _)| *r)
        })
        .expect("a changed setting");
    let mut frames = Vec::new();
    for ((x, y), t) in [(mark.center(), 1000), ((0.0, 0.0), 1300)] {
        let layout = Layout::new(&a, size, &tokens);
        a.update(Msg::Pointer(x, y), ms(t), &layout, &tokens);
        for d in [0, 30, 60, 120] {
            frames.push((a.clone(), ms(t + d)));
        }
    }
    let pad = tokens.space.sm;
    crop_strip(
        &frames,
        Theme::Dark,
        Rect::new(
            mark.x - pad,
            mark.y - pad,
            mark.w + 2.0 * pad,
            mark.h + 2.0 * pad,
        ),
        4,
    )
}

/// Two notches of the wheel gliding System's overlay page down: the second
/// turned while the first is on its way, over twice the constant tier.
fn wheel_glide() -> Vec<u8> {
    let tokens = Tokens::builtin();
    let mut a = system_in_use();
    a.system.page = Page::Overlay;
    let size = (f64::from(SIZE.0), f64::from(SIZE.1));
    let layout = Layout::new(&a, size, &tokens);
    assert!(layout.system.max_scroll() > 0.0, "the page scrolls");
    let view = layout.system.view;
    let (x, y) = view.center();
    a.update(Msg::Pointer(x, y), ms(900), &layout, &tokens);
    let notch = tokens.layout.row * glint_app::app::WHEEL_ROWS;
    a.update(Msg::Wheel(notch), ms(1000), &layout, &tokens);
    let mut frames = Vec::new();
    for t in [1000, 1016, 1033, 1050, 1066, 1100, 1150, 1250] {
        a.frame(ms(t), &tokens);
        if t == 1033 {
            let layout = Layout::new(&a, size, &tokens);
            a.update(Msg::Wheel(notch), ms(t), &layout, &tokens);
        }
        frames.push((a.clone(), ms(t)));
    }
    // The page's top: the preview passing under its edge.
    let band = Rect::new(view.x, view.y, view.w.min(400.0), view.h.min(240.0));
    crop_strip(&frames, Theme::Dark, band, 1)
}

/// The encoder's menu opening from its field, over twice the constant
/// tier; `reduced`, with reduced motion.
fn menu_open(reduced: bool) -> Vec<u8> {
    use glint_app::view::Target;
    let tokens = Tokens::builtin();
    let mut a = system_in_use();
    a.reduced = reduced;
    a.system.page = Page::Encoder;
    let field = place(&a, Target::Field(Field::Encoder));
    let size = (f64::from(SIZE.0), f64::from(SIZE.1));
    let layout = Layout::new(&a, size, &tokens);
    let (x, y) = field.center();
    a.update(Msg::Pointer(x, y), ms(500), &layout, &tokens);
    a.update(Msg::Press, ms(1000), &layout, &tokens);
    let layout = Layout::new(&a, size, &tokens);
    a.update(Msg::Release, ms(1000), &layout, &tokens);
    assert!(a.menu.is_some(), "the menu opened");
    let open = Layout::new(&a, size, &tokens);
    let menu = open.menu.as_ref().map(|m| m.rect).expect("menu");
    let pad = tokens.space.md;
    let x0 = menu.x.min(field.x) - pad;
    let y0 = menu.y.min(field.y) - pad;
    let x1 = (menu.x + menu.w).max(field.x + field.w) + pad;
    let y1 = (menu.y + menu.h).max(field.y + field.h) + pad;
    let length = tokens.beats(tokens.tiers.constant.max_beats * 2.0);
    let frames: Vec<(App, Timestamp)> = times(1000, length)
        .into_iter()
        .map(|t| (a.clone(), t))
        .collect();
    crop_strip(&frames, Theme::Dark, Rect::new(x0, y0, x1 - x0, y1 - y0), 1)
}

fn ms(n: u64) -> Timestamp {
    Timestamp::from_nanos(n * 1_000_000)
}

/// Six times from `start` to `start + length`.
/// The library refound as a query is typed: Ctrl+K grows the Island into
/// the search, then "halo" is typed, and Halo's card rises from the second game's
/// row to the first, gliding from where it was drawn while Roblox's go; frames over
/// the glide.
fn search_glide() -> Vec<u8> {
    use glint_app::app::{Key, Mods};
    let tokens = Tokens::builtin();
    let mut a = app(false);
    a.tab = Tab::Clips;
    library(&mut a);
    let size = (f64::from(SIZE.0), f64::from(SIZE.1));
    let ctrl = Mods {
        ctrl: true,
        ..Mods::default()
    };
    let layout = Layout::new(&a, size, &tokens);
    a.update(Msg::Key(Key::Letter('K'), ctrl), ms(200), &layout, &tokens);
    let layout = Layout::new(&a, size, &tokens);
    a.update(Msg::Text("halo".into()), ms(1000), &layout, &tokens);
    let length = tokens.beats(tokens.motion.library.collapse_beats);
    let frames: Vec<(App, Timestamp)> = times(1000, length)
        .into_iter()
        .map(|t| (a.clone(), t))
        .collect();
    strip(&frames)
}

fn times(start: u64, length: std::time::Duration) -> Vec<Timestamp> {
    let len = length.as_millis() as u64;
    (0..6).map(|i| ms(start + len * i / 5)).collect()
}

fn motions() -> Vec<(&'static str, Vec<u8>)> {
    let tokens = Tokens::builtin();
    // The Island opening (the pointer rested on it), over its spring.
    let island_open = {
        let mut a = app(false);
        a.island.set_open(true, ms(1000), &tokens, false);
        let frames: Vec<(App, Timestamp)> = times(1000, std::time::Duration::from_millis(400))
            .into_iter()
            .map(|t| (a.clone(), t))
            .collect();
        island_strip(&frames, Theme::Dark)
    };
    // The rim lights as the pointer nears: settled at a reach, three
    // quarters, a half, a quarter and on it; then the pointer leaves the window
    // and the light fades on its spring, over the constant tier.
    let island_near = {
        let frames: Vec<(App, Timestamp)> = [1.0, 0.75, 0.5, 0.25, 0.0]
            .into_iter()
            .map(|d: f64| {
                let mut a = app(false);
                let t = d.clamp(0.0, 1.0);
                let near = 1.0 - t * t * (3.0 - 2.0 * t);
                a.island.nearness(near, ms(1000), &tokens, true);
                (a, ms(1000))
            })
            .collect();
        island_strip(&frames, Theme::Dark)
    };
    // The canvas frosting over as Glint goes to the background, and clearing as it
    // comes back.
    let frost = |back: bool| {
        let mut a = app(false);
        let layout = Layout::new(&a, (1344.0, 840.0), &tokens);
        a.update(Msg::Focused(false), ms(0), &layout, &tokens);
        let (start, beats) = if back {
            a.update(Msg::Focused(true), ms(1000), &layout, &tokens);
            (1000, tokens.studio.frost_out_beats)
        } else {
            (0, tokens.studio.frost_in_beats)
        };
        let frames: Vec<(App, Timestamp)> = times(start, tokens.beats(beats))
            .into_iter()
            .map(|t| (a.clone(), t))
            .collect();
        strip(&frames)
    };
    let island_fade = {
        let mut a = app(false);
        a.island.nearness(1.0, ms(0), &tokens, true);
        a.island.nearness(0.0, ms(1000), &tokens, false);
        let frames: Vec<(App, Timestamp)> = times(1000, std::time::Duration::from_millis(200))
            .into_iter()
            .map(|t| (a.clone(), t))
            .collect();
        island_strip(&frames, Theme::Dark)
    };
    // Ctrl+K: the Island grows into the search and its finds come down from it,
    // over the common tier; Escape, "rate" typed: back into the Island. With
    // reduced motion it fades in place.
    let search = |reduced: bool, closing: bool| {
        use glint_app::app::{Key, Mods};
        let mut a = app(false);
        a.tab = Tab::System;
        let mut a = if closing {
            let mut a = searching(&a, "rate", reduced);
            let size = (f64::from(SIZE.0), f64::from(SIZE.1));
            let layout = Layout::new(&a, size, &tokens);
            a.update(
                Msg::Key(Key::Escape, Mods::default()),
                ms(3000),
                &layout,
                &tokens,
            );
            a
        } else {
            a.reduced = reduced;
            searching(&a, "", reduced)
        };
        a.frame(ms(1000), &tokens);
        let start = if closing { 3000 } else { 1000 };
        let length = tokens.beats(tokens.tiers.common.max_beats);
        let (t, s, k) = (&tokens.layout, &tokens.space, &tokens.island);
        let fh = k.top + k.height + s.sm + k.search.rows as f64 * t.row + 2.0 * s.xs + s.md;
        let frames: Vec<(App, Timestamp)> = times(start, length)
            .into_iter()
            .map(|t| (a.clone(), t))
            .collect();
        band_strip(&frames, Theme::Dark, 600, fh.ceil() as u32)
    };
    // The library's kept query pressed in the Island: the Island grows into the
    // library's search over the common tier, the query gliding from its place to
    // the capsule's start; Enter: back, the query gliding home. With
    // reduced motion it fades in place.
    let seek = |reduced: bool, closing: bool| {
        use glint_app::app::{Key, Mods};
        let size = (f64::from(SIZE.0), f64::from(SIZE.1));
        let mut a = app(false);
        a.tab = Tab::Clips;
        a.reduced = reduced;
        library(&mut a);
        a.clips.type_in(glint_app::clips::Field::Search);
        a.clips.typed("roblox");
        let _ = a.clips.commit();
        a.frame(ms(900), &tokens);
        let go = |a: &mut App, msg: Msg, t: u64| {
            let layout = Layout::new(a, size, &tokens);
            a.update(msg, ms(t), &layout, &tokens);
        };
        let place = Layout::new(&a, size, &tokens).chrome.place.center();
        go(&mut a, Msg::Pointer(place.0, place.1), 1000);
        go(&mut a, Msg::Press, 1000);
        go(&mut a, Msg::Release, 1000);
        go(&mut a, Msg::Pointer(place.0, 400.0), 1000);
        if closing {
            go(&mut a, Msg::Key(Key::Enter, Mods::default()), 3000);
        }
        let start = if closing { 3000 } else { 1000 };
        let length = tokens.beats(tokens.tiers.common.max_beats);
        let frames: Vec<(App, Timestamp)> = times(start, length)
            .into_iter()
            .map(|t| (a.clone(), t))
            .collect();
        island_strip(&frames, Theme::Dark)
    };
    // System chosen in the open Island: it closes, the comet runs round once, the
    // name inks in; and with reduced motion, the rim's light swells in place.
    let island_comet = |reduced: bool, theme: Theme| {
        let mut a = app(false);
        a.reduced = reduced;
        a.island.set_open(true, ms(0), &tokens, true);
        a.island.held = true;
        a.island.navigated(ms(1000), &tokens, reduced, false);
        a.wipe = Some(glint_app::app::Wipe {
            from: Tab::Studio,
            start: 0.0,
            back: 0.0,
            at: ms(1000),
            keyboard: false,
        });
        a.tab = Tab::System;
        let length = glint_ui::rim::Comet::duration(&tokens, reduced);
        let frames: Vec<(App, Timestamp)> = times(1000, length)
            .into_iter()
            .map(|t| (a.clone(), t))
            .collect();
        island_strip(&frames, theme)
    };
    let wipe = |keyboard: bool, reduced: bool| {
        let mut a = app(false);
        a.reduced = reduced;
        a.wipe = Some(glint_app::app::Wipe {
            from: Tab::Studio,
            start: 0.0,
            back: 0.0,
            at: ms(1000),
            keyboard,
        });
        a.tab = Tab::System;
        let length = glint_app::app::wipe_length(&tokens, keyboard);
        let frames: Vec<(App, Timestamp)> = times(1000, length)
            .into_iter()
            .map(|t| (a.clone(), t))
            .collect();
        strip(&frames)
    };
    let reveal = {
        let mut a = welcome(FirstRun::Hotkey, 32);
        a.step_at = ms(1000);
        let length = tokens.beats(tokens.tiers.rare.max_beats);
        let frames: Vec<(App, Timestamp)> = times(1000, length)
            .into_iter()
            .map(|t| (a.clone(), t))
            .collect();
        strip(&frames)
    };
    let pulse = {
        let mut a = app(false);
        a.studio.selected = Some(1);
        a.applied = Some((false, ms(1000)));
        let length = tokens.beats(tokens.tiers.common.max_beats);
        let frames: Vec<(App, Timestamp)> = times(1000, length)
            .into_iter()
            .map(|t| (a.clone(), t))
            .collect();
        strip(&frames)
    };
    // Open a clip: the card grows into the player, the rest steps back.
    let open = |keyboard: bool| {
        let mut a = app(false);
        a.tab = Tab::Clips;
        library(&mut a);
        let layout = Layout::new(&a, (f64::from(SIZE.0), f64::from(SIZE.1)), &tokens);
        let spot = layout.clips.spots[1].clone();
        let entry = a.clips.index.entries[spot.entry].clone();
        a.clips.open(&entry.id, spot.rect, keyboard, ms(1000));
        editor_for(&mut a, &entry);
        let length = tokens.beats(tokens.tiers.common.max_beats * 2.0);
        let frames: Vec<(App, Timestamp)> = times(1000, length)
            .into_iter()
            .map(|t| (a.clone(), t))
            .collect();
        strip(&frames)
    };
    // A clip slow to open: the ring over its thumbnail, until its first picture comes
    // over that.
    let wait = |reduced: bool| {
        let mut a = app(false);
        a.tab = Tab::Clips;
        a.reduced = reduced;
        library(&mut a);
        let size = (f64::from(SIZE.0), f64::from(SIZE.1));
        let spot = Layout::new(&a, size, &tokens).clips.spots[1].clone();
        let entry = a.clips.index.entries[spot.entry].clone();
        a.clips.open(&entry.id, spot.rect, false, ms(1000));
        editor_for(&mut a, &entry);
        a.opening = true;
        let mut frames = Vec::new();
        for t in [1300, 1420, 1700, 2000, 2200, 2260, 2340] {
            if t == 2200 {
                a.player_frame = Some(thumb(20));
            }
            a.frame(ms(t), &tokens);
            frames.push((a.clone(), ms(t)));
        }
        let player = Layout::new(&a, size, &tokens).clips.player.expect("player");
        let (x, y) = player.rest_video.center();
        let side = tokens.layout.row * 4.0;
        crop_strip(&frames, Theme::Dark, Rect::centered(x, y, side, side), 1)
    };
    // A clip full screen: its controls going once the hand rests, and coming back.
    let full_controls = {
        let mut a = app(false);
        a.tab = Tab::Clips;
        library(&mut a);
        let size = (f64::from(SIZE.0), f64::from(SIZE.1));
        let entry = a.clips.index.entries[1].clone();
        a.clips.open(&entry.id, Rect::default(), true, ms(0));
        editor_for(&mut a, &entry);
        a.full = Some(glint_app::app::Full::Clip);
        let mut frames = Vec::new();
        let gone = 5000 + tokens.beats(tokens.motion.theatre.idle_beats).as_millis() as u64;
        a.controls.wake(ms(5000), &tokens);
        for t in [0, 40, 80, 140, 400] {
            a.controls.step(false, ms(gone + t), &tokens);
            frames.push((a.clone(), ms(gone + t)));
        }
        a.controls.wake(ms(gone + 1000), &tokens);
        for t in [40, 80, 140, 400] {
            frames.push((a.clone(), ms(gone + 1000 + t)));
        }
        let bar = Layout::new(&a, size, &tokens).clips.player.expect("open");
        crop_strip(&frames, Theme::Dark, bar.handle, 1)
    };
    // A new clip lands at the top of today, the others glide aside.
    let arrival = {
        let mut a = app(false);
        a.tab = Tab::Clips;
        library(&mut a);
        let layout = Layout::new(&a, (f64::from(SIZE.0), f64::from(SIZE.1)), &tokens);
        let mut index = a.clips.index.clone();
        let mut new = index.entries[0].clone();
        new.id = "Clips/Roblox/2026-12-06_18-00-00.mp4".into();
        new.started_unix_ms += 3_600_000;
        new.title = String::new();
        new.thumbnail = Some(format!("{}.thumb.png", new.id));
        a.clips
            .thumbs
            .insert(new.thumbnail.clone().expect("t"), Some(thumb(230)));
        index.entries.push(new);
        // As the app takes it: the cards and the names glide.
        a.update(Msg::Library(Box::new(index)), ms(1000), &layout, &tokens);
        let length = tokens.beats(tokens.tiers.common.max_beats * 2.0);
        let frames: Vec<(App, Timestamp)> = times(1000, length)
            .into_iter()
            .map(|t| (a.clone(), t))
            .collect();
        strip(&frames)
    };
    // Delete: the card collapses, the rest close up, the toast rises.
    let delete = {
        let mut a = app(false);
        a.tab = Tab::Clips;
        library(&mut a);
        let layout = Layout::new(&a, (f64::from(SIZE.0), f64::from(SIZE.1)), &tokens);
        let shown: Vec<(String, glint_ui::scene::Rect)> = layout
            .clips
            .spots
            .iter()
            .map(|s| (a.clips.index.entries[s.entry].id.clone(), s.rect))
            .collect();
        let names: Vec<(String, glint_ui::scene::Rect)> = layout
            .clips
            .headings
            .iter()
            .map(|(h, r, _)| {
                let glint_app::clips_view::Heading::Game(game) = h;
                (game.clone(), *r)
            })
            .collect();
        let spot = layout.clips.spots[0].clone();
        let id = a.clips.index.entries[spot.entry].id.clone();
        // As the app does on the lens's delete: the cards and names glide.
        a.clips.glide_from(&shown, &names, ms(1000));
        a.clips.delete(&id, &[(id.clone(), spot.rect)], ms(1000));
        let length = tokens.beats(tokens.motion.library.collapse_beats);
        let frames: Vec<(App, Timestamp)> = times(1000, length)
            .into_iter()
            .map(|t| (a.clone(), t))
            .collect();
        strip(&frames)
    };
    // Export complete (rare): the button is kicked and lands, the ring lets go,
    // the glint crosses the panel.
    let settle = {
        let mut a = app(false);
        editing(&mut a);
        a.editor.as_mut().expect("editor").export = Some(glint_app::editor::Export {
            after: None,
            job: Some(1),
            share: 1.0,
            done_at: Some(ms(1000)),
            failed: false,
            preset: None,
            attempt: 0,
        });
        a.glint
            .trigger(ms(1000), glint_ui::motion::GlintKind::Full, false);
        let length = glint_ui::motions::export_settle::length(&tokens);
        let frames: Vec<(App, Timestamp)> = times(1000, length)
            .into_iter()
            .map(|t| (a.clone(), t))
            .collect();
        strip(&frames)
    };
    // The intro, the service answering at once: the mark goes as soon as
    // it has settled.
    let intro = {
        use glint_ui::motions::intro_frames;
        let mut a = app(false);
        let start = ms(1000);
        a.intro = Some(glint_app::app::Intro {
            start: Some(start),
            cued: Some(start + intro_frames::cue_start(&tokens, false)),
            ready: Some(start),
            skipped: None,
        });
        let length = intro_frames::length(&tokens, false, std::time::Duration::ZERO);
        let frames: Vec<(App, Timestamp)> = times(1000, length)
            .into_iter()
            .map(|t| (a.clone(), t))
            .collect();
        strip(&frames)
    };
    // Skipped as the mark holds: all of it fades out over the app.
    let intro_skip = {
        let mut a = app(false);
        let (start, skipped) = (ms(1000), ms(3200));
        a.intro = Some(glint_app::app::Intro {
            start: Some(start),
            cued: Some(start + glint_ui::motions::intro_frames::cue_start(&tokens, false)),
            ready: None,
            skipped: Some(skipped),
        });
        let length = tokens.beats(tokens.motion.intro.skip_beats);
        let frames: Vec<(App, Timestamp)> = times(3200, length)
            .into_iter()
            .map(|t| (a.clone(), t))
            .collect();
        strip(&frames)
    };
    // Studio's sources open from their button as the canvas makes room, and fold
    // back into it, the camera selected so its lens rides along.
    let sources = |open: bool| {
        let mut a = app(false);
        a.studio.selected = Some(1);
        if open {
            a.config.window.hidden.clear();
        }
        a.sources
            .go(open, ms(1000), tokens.motion.sources.spring, &tokens, false);
        let length = tokens.beats(tokens.tiers.common.max_beats);
        let frames: Vec<(App, Timestamp)> = times(1000, length)
            .into_iter()
            .map(|t| (a.clone(), t))
            .collect();
        strip(&frames)
    };
    // A card lifting toward the hand, over twice its tier.
    let lift = {
        let mut a = app(false);
        a.tab = Tab::Clips;
        library(&mut a);
        let size = (f64::from(SIZE.0), f64::from(SIZE.1));
        let layout = Layout::new(&a, size, &tokens);
        let r = layout.clips.spots[0].rect;
        a.update(
            Msg::Pointer(r.x + r.w / 2.0, r.y + r.h / 2.0),
            ms(1000),
            &layout,
            &tokens,
        );
        let length = tokens.beats(tokens.tiers.constant.max_beats * 2.0);
        let frames: Vec<(App, Timestamp)> = times(1000, length)
            .into_iter()
            .map(|t| (a.clone(), t))
            .collect();
        strip(&frames)
    };
    // A settings page's cards coming in one after another, and with
    // reduced motion only fading, on the same timing.
    let entry = |reduced: bool| {
        let mut a = system_in_use();
        a.reduced = reduced;
        a.system.page = glint_app::system::Page::Audio;
        a.system.entered = Some((ms(1000), false));
        let length =
            tokens.beats(tokens.motion.pages.entry_beats + tokens.stagger.item_beats * 3.0);
        let frames: Vec<(App, Timestamp)> = times(1000, length)
            .into_iter()
            .map(|t| (a.clone(), t))
            .collect();
        strip(&frames)
    };
    // A page stepped to from another: the page left, its name
    // with it, fades from where it was as the page come rises in, its name with its
    // first card; the list's bead glides between them.
    let step = {
        let mut a = system_in_use();
        a.system.page = glint_app::system::Page::General;
        let size = (f64::from(SIZE.0), f64::from(SIZE.1));
        let layout = Layout::new(&a, size, &tokens);
        let video = layout
            .system
            .pages
            .iter()
            .find(|(p, _)| *p == glint_app::system::Page::Video)
            .map(|(_, r)| r.center())
            .expect("listed");
        // Drawn once as it was, so the page left has a picture to leave from.
        let mut fonts = Fonts::embedded();
        view(&a, &layout, ms(999), &tokens, Theme::Dark, 1.0, &mut fonts);
        for msg in [Msg::Pointer(video.0, video.1), Msg::Press, Msg::Release] {
            let layout = Layout::new(&a, size, &tokens);
            a.update(msg, ms(1000), &layout, &tokens);
        }
        let length =
            tokens.beats(tokens.motion.pages.entry_beats + tokens.stagger.item_beats * 3.0);
        let frames: Vec<(App, Timestamp)> = times(1000, length)
            .into_iter()
            .map(|t| (a.clone(), t))
            .collect();
        strip(&frames)
    };
    // The open clip's light coming in round it, over its fade.
    let light = {
        let mut a = app(false);
        editing(&mut a);
        a.frame(ms(1000), &tokens);
        let length = tokens.beats(tokens.glass.bloom.fade_beats);
        let frames: Vec<(App, Timestamp)> = times(1000, length)
            .into_iter()
            .map(|t| (a.clone(), t))
            .collect();
        strip(&frames)
    };
    // The sky's lights turning to the canvas's hues, over their fade.
    let ambient = {
        let mut a = app(false);
        a.config.window.hidden = vec![glint_core::config::Panel::Sources];
        a.frame(ms(1000), &tokens);
        let length = tokens.beats(tokens.sky.ambient.fade_beats);
        let frames: Vec<(App, Timestamp)> = times(1000, length)
            .into_iter()
            .map(|t| (a.clone(), t))
            .collect();
        strip(&frames)
    };
    vec![
        ("motion-studio-ambient", ambient),
        ("motion-player-light", light),
        ("motion-card-lift", lift),
        ("motion-page-entry", entry(false)),
        ("motion-page-entry-reduced", entry(true)),
        ("motion-page-step", step),
        ("motion-studio-sources-open", sources(true)),
        ("motion-studio-sources-close", sources(false)),
        ("motion-intro", intro),
        ("motion-intro-skip", intro_skip),
        ("motion-export-settle", settle),
        ("motion-clip-open", open(false)),
        ("motion-clip-open-keyboard", open(true)),
        ("motion-clip-wait", wait(false)),
        ("motion-clip-wait-reduced", wait(true)),
        ("motion-full-controls", full_controls),
        ("motion-clip-arrival", arrival),
        ("motion-clip-delete", delete),
        ("motion-island-open", island_open),
        ("motion-island-near", island_near),
        ("motion-island-glow-fade", island_fade),
        ("motion-canvas-frost", frost(false)),
        ("motion-canvas-clear", frost(true)),
        ("motion-search-open", search(false, false)),
        ("motion-seek-open", seek(false, false)),
        ("motion-seek-close", seek(false, true)),
        ("motion-seek-open-reduced", seek(true, false)),
        ("motion-search-close", search(false, true)),
        ("motion-search-open-reduced", search(true, false)),
        ("motion-island-comet", island_comet(false, Theme::Dark)),
        (
            "motion-island-comet-light",
            island_comet(false, Theme::Light),
        ),
        (
            "motion-island-comet-reduced",
            island_comet(true, Theme::Dark),
        ),
        ("motion-theme-glide", theme_glide()),
        ("motion-tab-wipe", wipe(false, false)),
        ("motion-tab-wipe-reduced", wipe(false, true)),
        ("motion-first-run-reveal", reveal),
        ("motion-welcome-enter", welcome_enter(false)),
        ("motion-welcome-enter-reduced", welcome_enter(true)),
        ("motion-welcome-question", welcome_question()),
        (
            "motion-welcome-press",
            welcome_act(s::TOUR_PRESS, &[0, 150, 300, 450, 600, 900, 1300, 1800]),
        ),
        (
            "motion-welcome-drag",
            welcome_act(s::TOUR_DRAG, &[0, 300, 600, 900, 1200, 1500, 1900, 2400]),
        ),
        ("motion-welcome-chapter", welcome_chapter(false)),
        ("motion-welcome-chapter-reduced", welcome_chapter(true)),
        ("motion-welcome-end", welcome_end(Theme::Dark)),
        ("motion-welcome-end-light", welcome_end(Theme::Light)),
        ("motion-welcome-again-light", welcome_again()),
        ("motion-apply-pulse", pulse),
        ("motion-touch-press", touch_press()),
        ("motion-menu-open", menu_open(false)),
        ("motion-wheel-glide", wheel_glide()),
        ("motion-chip-lit", chip_lit()),
        ("motion-sort-popover", sort_popover()),
        ("motion-search-glide", search_glide()),
        ("motion-panel-grow", panel_grow()),
        ("motion-panel-away", panel_away()),
        ("motion-export-page", export_page_motion()),
        ("motion-smart-scale", smart_scale(false)),
        ("motion-smart-scale-plain", smart_scale(true)),
        ("motion-export-outs", export_outs()),
        ("motion-offer", offer_motion(false)),
        ("motion-offer-reduced", offer_motion(true)),
        ("motion-export-ember", export_ember(Theme::Dark)),
        ("motion-export-ember-light", export_ember(Theme::Light)),
        ("motion-slider-grip", slider_grip()),
        ("motion-trim-grip", trim_grip()),
        ("motion-focus-glide", focus_glide()),
        ("system-focus-shapes-dark", focus_shapes()),
        ("motion-card-lens", card_lens()),
        ("motion-clip-close", clip_closing(false)),
        ("motion-clip-close-reduced", clip_closing(true)),
        ("motion-card-beads", card_beads(Theme::Dark, false)),
        ("motion-export-beads", card_beads(Theme::Dark, true)),
        ("motion-card-beads-light", card_beads(Theme::Light, false)),
        ("motion-studio-lens", studio_lens()),
        ("motion-studio-deselect", studio_deselect()),
        ("motion-studio-snap", studio_snap()),
        ("motion-studio-route", studio_route()),
        ("motion-studio-gain", studio_gain()),
        ("motion-menu-close", menu_close()),
        ("motion-reset-mark", reset_mark()),
        ("motion-menu-open-reduced", menu_open(true)),
    ]
}

/// The share of pixels where `a` and `b` differ by more than `tolerance` in a channel.
fn changed(a: &[u8], b: &[u8], tolerance: u8) -> f64 {
    let over = a
        .chunks(4)
        .zip(b.chunks(4))
        .filter(|(a, b)| {
            a.iter()
                .zip(b.iter())
                .any(|(x, y)| x.abs_diff(*y) > tolerance)
        })
        .count();
    over as f64 / (a.len() / 4).max(1) as f64
}

/// Every screen and motion sheet, drawn: a few threads take the screens in turn, and
/// one the sheets.
fn drawn() -> Vec<(&'static str, Vec<u8>)> {
    let screens = std::sync::Mutex::new(screens().into_iter());
    let next = || screens.lock().expect("taken in turn").next();
    let some = || {
        std::iter::from_fn(next)
            .map(|(name, shot)| (name, shot.png()))
            .collect()
    };
    std::thread::scope(|threads| {
        let mut all = vec![threads.spawn(motions)];
        all.extend((0..6).map(|_| threads.spawn(some)));
        let drawn = all.into_iter().map(|t| t.join().expect("drawn"));
        drawn.collect::<Vec<Vec<_>>>().concat()
    })
}

#[test]
fn every_screen_matches_its_golden() {
    let bless = std::env::var_os("GLINT_BLESS_SCREENS").is_some();
    let mut failures = Vec::new();
    for (name, png) in drawn() {
        let path = golden_dir().join(format!("{name}.png"));
        if bless {
            std::fs::create_dir_all(golden_dir()).expect("dir");
            std::fs::write(&path, &png).expect("written");
            continue;
        }
        let Some(golden) = std::fs::read(&path)
            .ok()
            .and_then(|bytes| Pixmap::decode_png(&bytes).ok())
        else {
            failures.push(format!("{name}: missing {}", path.display()));
            continue;
        };
        let fresh = Pixmap::decode_png(&png).expect("decodes");
        let share = changed(golden.data(), fresh.data(), CHANNEL_TOLERANCE);
        if share > PIXEL_SHARE {
            failures.push(format!("{name}: {:.2}% of pixels changed", share * 100.0));
        }
    }
    assert!(
        failures.is_empty(),
        "screens differ from their goldens:\n  {}\nIf intended: GLINT_BLESS_SCREENS=1, look, commit.",
        failures.join("\n  ")
    );
}

/// A backdrop kept from the frame before draws what a fresh one would: screens drawn
/// in turn, some twice, on one renderer that keeps it, against each drawn alone on a
/// renderer that has nothing to keep. On demand only, on the real GPU, offscreen.
#[test]
#[ignore = "draws on the real GPU; run on demand"]
fn a_kept_backdrop_draws_as_a_fresh_one() {
    use glint_ui::gpu::{FrameInput, Gpu, Renderer, Viewport};
    let gpu = Gpu::new(Gpu::instance(), None).expect("a GPU");
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let mut keeping = Renderer::new(&gpu, format);
    let mut fresh = Renderer::new(&gpu, format);
    let tokens = Tokens::builtin();
    let mut fonts = Fonts::embedded();
    let mut seen = 0;
    for (name, shot) in screens() {
        let scene = shot.scene(&tokens, &mut fonts);
        let sky = scene.sky;
        let viewport = Viewport {
            x: 0.0,
            y: 0.0,
            scale: 1.0,
        };
        let scenes = [(scene, viewport)];
        let input = FrameInput {
            scenes: &scenes,
            overlay: &[],
            sky,
            scale: 1.0,
            now: Timestamp::ZERO,
            stand_ins: false,
        };
        let mut draw = |renderer: &mut Renderer| {
            renderer
                .render_to_rgba(
                    &gpu,
                    shot.size,
                    &tokens,
                    shot.theme,
                    &input,
                    Some(&mut fonts),
                )
                .expect("read back")
        };
        fresh.repainted();
        let wanted = draw(&mut fresh);
        for again in 0..2 {
            assert!(draw(&mut keeping) == wanted, "{name}, drawn {again}");
        }
        seen += 1;
    }
    println!("{seen} screens on {}", gpu.describe());
    // What a frame costs the card with and without the backdrop drawn again.
    for (what, renderer) in [("fresh", &mut fresh), ("kept", &mut keeping)] {
        if let Some(timer) = &mut renderer.timer {
            let ms: Vec<f64> = timer.take().map(|t| t.ms).collect();
            let total: f64 = ms.iter().sum();
            println!(
                "{what}: {} frames, {:.3} ms a frame",
                ms.len(),
                total / ms.len() as f64
            );
        }
    }
}

/// Every screen golden's state drawn on the real GPU, offscreen (one frame each, no
/// window), with the CPU raster's drawing beside it, so the look the app shows
/// (`glass.wgsl`'s gloss, bezel and bloom) can be looked at and compared.
/// On demand only:
///
/// `cargo test -p glint-app --test screens -- --ignored --exact every_screen_on_the_gpu`
///
/// Writes `<name>.png` (GPU) and `<name>.cpu.png` into `GLINT_GPU_SCREENS` (default
/// `out/gpu-screens`); `GLINT_GPU_ONLY=<part>` draws only the screens whose name has
/// it; `GLINT_GPU_TOKENS=<file>` draws both with that tokens file, so a look can be
/// tuned without a rebuild. Prints, per screen, the share of pixels the two differ on
/// visibly, and fails where a part of one is another picture: something the window
/// does not draw.
#[test]
#[ignore = "draws on the real GPU; run on demand"]
fn every_screen_on_the_gpu() {
    use glint_ui::gpu::{FrameInput, Gpu, Renderer, Viewport};
    /// Past the GPU's dither (one level) and the blurs' differences in rounding.
    const VISIBLE: u8 = 6;
    /// Past how the two blur a frosted canvas's edge, the furthest they are meant to be.
    const UNLIKE: f64 = 32.0;
    let dir = std::env::var_os("GLINT_GPU_SCREENS").map_or_else(
        || PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../out/gpu-screens"),
        PathBuf::from,
    );
    let only = std::env::var("GLINT_GPU_ONLY").unwrap_or_default();
    std::fs::create_dir_all(&dir).expect("dir");
    let gpu = Gpu::new(Gpu::instance(), None).expect("a GPU");
    let mut renderer = Renderer::new(&gpu, wgpu::TextureFormat::Rgba8UnormSrgb);
    let tokens = std::env::var_os("GLINT_GPU_TOKENS").map_or_else(Tokens::builtin, |file| {
        Tokens::load(std::path::Path::new(&file)).expect("tokens")
    });
    let mut drawn = 0;
    let mut unlike = Vec::new();
    for (name, shot) in screens() {
        if !name.contains(only.as_str()) {
            continue;
        }
        let colors = tokens.themed(shot.app.config.look.theme);
        let mut tokens = tokens.clone();
        tokens.wear(&colors);
        let mut fonts = Fonts::embedded();
        let scene = shot.scene(&tokens, &mut fonts);
        let sky = scene.sky;
        let scenes = [(
            scene,
            Viewport {
                x: 0.0,
                y: 0.0,
                scale: 1.0,
            },
        )];
        let input = FrameInput {
            scenes: &scenes,
            overlay: &[],
            sky,
            scale: 1.0,
            now: Timestamp::ZERO,
            stand_ins: false,
        };
        let rgba = renderer
            .render_to_rgba(
                &gpu,
                shot.size,
                &tokens,
                shot.theme,
                &input,
                Some(&mut fonts),
            )
            .expect("read back");
        let size = tiny_skia::IntSize::from_wh(shot.size.0, shot.size.1).expect("size");
        let on_gpu = Pixmap::from_vec(rgba, size).expect("pixmap");
        let raster = shot.raster(&tokens);
        let differ = changed(raster.data(), on_gpu.data(), VISIBLE);
        for (file, pixmap) in [
            (format!("{name}.png"), &on_gpu),
            (format!("{name}.cpu.png"), &raster),
        ] {
            std::fs::write(dir.join(file), pixmap.encode_png().expect("png")).expect("written");
        }
        let (off, at) = furthest(raster.data(), on_gpu.data(), shot.size);
        println!(
            "{name:<36} {:>6.2}% differ, {off:.0} levels near {at:?}",
            differ * 100.0
        );
        if off > UNLIKE {
            unlike.push(format!("{name}: {off:.0} levels off near {at:?}"));
        }
        drawn += 1;
    }
    println!(
        "{drawn} screens on {} into {}",
        gpu.describe(),
        dir.display()
    );
    // What the frames cost the GPU, one frame each, so a shader's change can be
    // weighed.
    if let Some(timer) = &mut renderer.timer {
        let mut ms: Vec<f64> = timer.take().map(|t| t.ms).collect();
        ms.sort_by(f64::total_cmp);
        if let Some(mid) = ms.get(ms.len() / 2) {
            let total: f64 = ms.iter().sum();
            println!(
                "GPU: {} frames, median {mid:.3} ms, total {total:.1} ms",
                ms.len()
            );
        }
    }
    assert!(unlike.is_empty(), "not as the reference: {unlike:#?}");
}

/// How far apart two pictures are, 0 to 255, on average over the 16 px square where
/// they are furthest, and where that is.
fn furthest(a: &[u8], b: &[u8], (w, h): (u32, u32)) -> (f64, (u32, u32)) {
    const SIDE: u32 = 16;
    let across = w.div_ceil(SIDE) as usize;
    let mut sums = vec![0u64; across * h.div_ceil(SIDE) as usize];
    let pixels = a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0);
    for (i, (a, b)) in pixels.enumerate() {
        let (x, y) = (i as u32 % w / SIDE, i as u32 / w / SIDE);
        let off: u64 = (0..3).map(|c| u64::from(a[c].abs_diff(b[c]))).sum();
        sums[y as usize * across + x as usize] += off;
    }
    let (at, most) = sums
        .iter()
        .enumerate()
        .max_by_key(|(_, sum)| **sum)
        .expect("a picture");
    let place = ((at % across) as u32 * SIDE, (at / across) as u32 * SIDE);
    (*most as f64 / f64::from(3 * SIDE * SIDE), place)
}
